//! #846: the sequence-diagram query.
//!
//! Classifies a handler body's calls into runtime-participant lifelines —
//! consumed capabilities, calls into consumed contexts, and agents (including
//! same-context agents) — for the "Show Sequence Diagram" VS Code feature.
//! Everything else (methods, constructors, a function passed by name) folds into
//! the entry participant's own activation: no message is emitted for the call.
//! #4768 amends the original Tier-1 limitation (ADR 0259): a call to a project
//! helper `fn`, a commons or a context-local one, is walked into, and the calls
//! in its body are drawn in an [`AltKind::Call`] frame (`Builder::walk_helper`).
//!
//! A pure, read-only IDE query: it never touches the checker's hot path
//! (`bynk_check::checker::check_handler_body`) and is built on the exhaustive
//! `expr_children`/`statement_exprs` walkers only insofar as this module's own
//! statement dispatch mirrors their coverage of [`Statement`] — a new
//! `Statement` variant is a compile error here, in `Builder::walk_block`'s
//! `match`, not a silent gap.
//!
//! #2194: in an agent's own handler, a write to the agent's state — a `:=`
//! or a mutating store operation on one of its `store` fields — is not a
//! lifeline either, but it is not folded away: it is a
//! [`MessageKind::StateWrite`] from the entry to itself, rendered as a note.
//!
//! Cross-context/agent calls are boundary-stop (Decision C): one `Call` +
//! one `Return` message: the callee's own body is never walked, even where
//! reachable (an agent's handlers are visible via [`ContextSequenceInfo::agents`]).
//! Model-diagrams slice 3 names the callee instead ([`Message::callee`]), so a
//! client can open the callee's own diagram (a UML `ref`).
//!
//! #3791: the closure of an effectful `List`/`Query` traversal (`foldEff`, `forEach`, `traverse`
//! and the `par…` forms) runs once per element, and each lifeline call in it is a subrequest, so a
//! handler's subrequest count grows with its data. The walk descends into such a closure written at
//! the call, inside an [`AltKind::Loop`] block, and marks each message with a [`Repetition`] (the
//! innermost traversal, when they nest). It is syntactic and conservative: the count is never
//! bounded, a traversal given a function by name has no body to see, and a call inside a
//! self-recursive helper is marked by #4768's helper walk. The closure's
//! value is awaited by the traversal, so the tails of the `if`/`match` branches that make it up are
//! walked as awaited; a `?` in it returns from the closure, not the handler, and is not drawn.
//!
//! Model-diagrams slice 3 (ADR 0858): the model is complete. Nesting is
//! walked to [`MAX_BLOCK_DEPTH`], a safety cap far beyond real code, and each
//! block carries its [`AltBlock::depth`]; how much to show is the client's
//! call. A `?` at the top of a statement's value is an early return, modelled
//! as an [`AltKind::Break`] block, and the model names its [`Trigger`].

use std::collections::HashMap;
use std::path::PathBuf;

use bynk_check::analysis::{ContextSequenceInfo, HelperFn};
use bynk_check::ast_text::{branch_outcome, pattern_summary, peel_paren};
use bynk_syntax::ast::*;
use bynk_syntax::span::Span;

/// Which declaration owns the handler being diagrammed.
#[derive(Debug, Clone, Copy)]
pub enum HandlerOwner<'a> {
    Service(&'a str),
    Agent(&'a str),
}

/// A safety cap on `if`/`match` nesting, not a presentation choice (ADR 0858,
/// model-diagrams slice 3): the model is complete to this depth and the client
/// decides how much to show. It bounds the work and the payload for a
/// pathological handler; real code never comes near it. Beyond it the walk
/// emits a single [`AltKind::Collapsed`] marker instead of recursing further.
/// (It was 2, a presentation cut, until slice 3.)
pub const MAX_BLOCK_DEPTH: u32 = 16;

/// #4768: how many helper functions deep the walk goes, a fixed cap and not a presentation
/// choice (the helper-walk ADR, #4768): past it the call is a [`AltKind::Collapsed`] block naming the helper.
pub const MAX_HELPER_DEPTH: usize = 8;

/// #4768: how many helper frames one model holds in all. A helper's body is walked again at
/// each call to it, so helpers that each call the next several times grow with the depth to
/// the power of the fan-out; this bounds the work and the document. Past it a call is a
/// [`AltKind::Collapsed`] block naming the helper, as past [`MAX_HELPER_DEPTH`].
pub const MAX_HELPER_FRAMES: usize = 256;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SequenceModel {
    pub participants: Vec<Participant>,
    pub messages: Vec<Message>,
    pub blocks: Vec<AltBlock>,
    /// Model-diagrams slice 3: what starts the handler. With a principal the
    /// actor's inbound message already says so; without one (an `on call`,
    /// `on cron`, `on event` …) a client draws a found message labelled by it.
    pub trigger: Trigger,
}

/// What starts a handler (model-diagrams slice 3).
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub kind: TriggerKind,
    /// The handler's request descriptor: `GET /check/:client`, `hit`,
    /// `cron "0 * * * *"`, `event` …
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TriggerKind {
    /// An HTTP request (`from http`).
    Request,
    /// An `on call` handler, called by another handler or context.
    #[default]
    Call,
    /// An `on cron` schedule.
    Schedule,
    /// An `on event` subscription.
    Event,
    /// An `on message`: off a queue or a WebSocket (the service's protocol
    /// says which; the model does not).
    Message,
    /// A WebSocket `on open` or `on close`.
    Connection,
    /// An `on rejected` handler.
    Rejected,
}

impl Default for Trigger {
    fn default() -> Self {
        Trigger {
            kind: TriggerKind::Call,
            label: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Participant {
    pub id: u32,
    pub kind: ParticipantKind,
    pub name: String,
    /// `None` for `Entry` — it has no single declaration site to jump to
    /// (it *is* the handler).
    pub span: Option<Span>,
    /// Model-diagrams slice 3: an agent's key expression as written at the
    /// call (`client` in `Limiter(client).hit(…)`), for a lifeline drawn
    /// `Limiter[client]`. `None` for other kinds; [`MIXED_KEYS`] when calls in
    /// one handler key the same agent differently.
    pub key: Option<String>,
}

/// An agent participant's key when the handler's calls key it differently.
pub const MIXED_KEYS: &str = "…";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticipantKind {
    Entry,
    Capability,
    Context,
    Agent,
    /// The handler's **principal** — the `by <Actor>` role (v0.45) that
    /// originates the request. Rendered leftmost, as the sender of the initial
    /// inbound message into the entry, and the recipient of the handler's
    /// replies. Present only for a handler that declares (or inherits) a `by`
    /// clause — HTTP/WebSocket service handlers; agents have no principal.
    Actor,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub from: u32,
    pub to: u32,
    pub kind: MessageKind,
    pub label: String,
    /// The call or constructor name, when this message represents an
    /// expression rather than a route, state write, or paired return.
    pub head: Option<String>,
    /// Source arguments for a call or constructor. `None` means this message
    /// has no structured arguments; an empty vector represents a zero-arg call.
    pub args: Option<Vec<MessageArgument>>,
    pub span: Span,
    pub block: Option<u32>,
    /// Model-diagrams slice 3: the handler a boundary call reaches, for a
    /// `Call` or `Send` to an agent or a consumed context — what a client
    /// needs to open the callee's own diagram. `None` for every other message.
    pub callee: Option<Callee>,
    /// #3791: set when the call sits inside an effectful traversal's closure,
    /// so it may run once per element: the traversal that repeats it (the
    /// innermost, when they nest). `None` for a call that runs once.
    pub repeated: Option<Repetition>,
    /// #4768: the project-relative file `span` is in, for a call made inside a helper function's
    /// body, reached through a [`AltKind::Call`] frame, whether or not that is the handler's own
    /// file (the walk does not know which file the handler is in). `None` for the handler's own
    /// calls.
    pub file: Option<PathBuf>,
}

/// Why a message may run many times (#3791): which traversal repeats it, over
/// what, and where that traversal is. Syntactic and conservative (ADR 0156's
/// tooling-only scope): the model does not bound the count, so a client says
/// "may make one subrequest per item of `targets()`", never how many.
#[derive(Debug, Clone, PartialEq)]
pub struct Repetition {
    pub kind: RepeatKind,
    /// The traversed collection as written (`targets()`).
    pub over: String,
    /// The whole traversal call (`targets().forEach(…)`); for [`RepeatKind::Recursion`], the
    /// call that re-enters the helper.
    pub span: Span,
    /// #4768: the file `span` is in, when it is in a helper's body.
    pub file: Option<PathBuf>,
}

/// How a traversal, or a recursive helper, repeats the calls inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatKind {
    /// `foldEff`: the step runs once per element, threading an accumulator.
    Fold,
    /// `traverse`, `traverseAll`, `traverseTry` and the `par…` forms: the
    /// closure runs once per element and the results are collected.
    Map,
    /// A helper function that calls itself, directly or through another helper (#4768): the
    /// walk stops where it re-enters, and its calls may run once per level. `over` is the helper.
    Recursion,
    /// `forEach`, `parForEach`: the closure runs once per element for its effect.
    Loop,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MessageArgument {
    pub text: String,
    pub param: Option<String>,
    pub simple: bool,
}

/// The handler a boundary-stop call reaches, named rather than walked
/// (Decision C). The LSP layer resolves it to a location.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Callee {
    /// The consumed context's qualified name; `None` for an agent of the
    /// handler's own context.
    pub unit: Option<String>,
    /// The agent or service declaring the handler.
    pub owner: String,
    /// The handler's method name (`hit` in `on call hit`); `None` for a
    /// service's unnamed `on call`, which is what `platform.Pinger(n)` reaches.
    pub method: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Call,
    Return,
    /// `e.detach()` fire-and-forget — no paired `Return`.
    Send,
    /// #2194: an agent handler's write to its own state — a `:=` or a
    /// mutating store operation (`items.put(…)`, `count.update(…)`). Not a
    /// message across a boundary (the store is the agent's own storage, not an
    /// ADR 0258 lifeline): `from == to ==` the entry, and a renderer draws it
    /// as a note over the entry lifeline, in source order within its branch.
    StateWrite,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AltBlock {
    pub id: u32,
    pub kind: AltKind,
    /// Empty for `Collapsed`.
    pub branches: Vec<Branch>,
    pub span: Span,
    pub parent: Option<u32>,
    /// Which of `parent`'s branches this block is nested under — `None` iff
    /// `parent` is `None`. Needed to render nesting correctly: a parent
    /// branch can be entirely empty of messages (the rate-limiter's `if`/
    /// `else` gating only a return, for one), so a renderer walking
    /// `Message.block` alone would have no way to place a nested block whose
    /// own branches are also message-free.
    pub parent_branch: Option<u32>,
    /// Model-diagrams slice 3: the block's nesting depth, 0 at the top level,
    /// so a client can fold by depth (ADR 0858).
    pub depth: u32,
    /// #4768: the project-relative file the block's source ranges (`span` and its branches')
    /// are in, for an `if` or `match` inside a helper's body (even a helper in the handler's own
    /// file). `None` for the handler's own blocks. A [`AltKind::Call`] block's own `span` is the
    /// call, in the caller's file.
    pub file: Option<PathBuf>,
    /// #4768: the helper a [`AltKind::Call`] block is for.
    pub helper: Option<HelperRef>,
}

impl AltBlock {
    /// #5683: for a [`AltKind::Loop`], the traversed collection as written: its one branch is
    /// labelled `each of xs` or `fold over xs`.
    pub(crate) fn loop_over(&self) -> Option<&str> {
        let label = &self.branches.first()?.label;
        (self.kind == AltKind::Loop).then_some(())?;
        label
            .strip_prefix("each of ")
            .or_else(|| label.strip_prefix("fold over "))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AltKind {
    If,
    Match,
    Collapsed,
    /// Model-diagrams slice 3: a `?` — UML `break`. Its one branch is the
    /// early return when the operand is `None` or `Err`, labelled by the
    /// operand (`stored?`); the walk carries on after it, as the code does.
    Break,
    /// #3791: an effectful traversal (`foldEff`, `forEach`, `traverse` …) — UML
    /// `loop`. Its one branch holds the closure's calls, which each carry a
    /// [`Message::repeated`] naming the traversal.
    Loop,
    /// #4768: a call to a project helper function, whose body the walk descends into: its
    /// lifeline calls are the block's messages, and [`AltBlock::helper`] names it. As
    /// [`AltKind::Collapsed`] it is a helper the walk did not enter, past [`MAX_HELPER_DEPTH`].
    Call,
    /// #5540: a `par { … }` statement — UML `par`. One branch per binding, labelled by the
    /// binding's text, holding that binding's messages: the branches run concurrently.
    Par,
    /// #5540: an `a.race(b)` call — one branch per operand, labelled by the operand's text. The
    /// first to succeed wins; the others still run to completion (handed to `waitUntil`, not
    /// cancelled).
    Race,
}

/// #4768: the helper function a [`AltKind::Call`] (or capped [`AltKind::Collapsed`]) block is
/// for.
#[derive(Debug, Clone, PartialEq)]
pub struct HelperRef {
    pub name: String,
    /// The unit that declares it.
    pub unit: String,
    /// The project-relative file it is declared in.
    pub file: PathBuf,
    /// Its declaration, in `file`.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Branch {
    pub label: String,
    pub message_ids: Vec<usize>,
    /// The value the handler yields on this branch — its rendered tail
    /// expression (`Ok(view)`, `TooManyRequests(...)`). This is the "reply to
    /// its own caller" ADR 0260 names as always present, but which the
    /// original model never actually emitted: a return-gating `if`/`match`
    /// whose branches call no lifeline produced two empty branches, and an
    /// empty `alt` renders as a mangled zero-width box (issue: rate-limiter's
    /// `GET /check/:client`). Carrying the outcome here gives the block real
    /// content to render as a note over the entry lifeline.
    ///
    /// `None` when the tail carries no distinguishable signal: a unit `()`
    /// tail (an else-less `if`'s synthesised branch), or control flow
    /// (`if`/`match`/block) that is itself already rendered as nested
    /// structure — a note duplicating it would be noise.
    pub reply: Option<String>,
    /// #3584: the source extent of the arm this branch came from, so a client
    /// can link a branch to its source or project coverage onto it. For an
    /// `if`, the `then` branch runs from the `if` keyword to the end of its
    /// body, and the `else` branch is its block (the AST records no `else`
    /// keyword span). For a `match`, the arm from its pattern to its end. An
    /// else-less `if` emits only the `then` branch (an `opt`), so there is no
    /// synthesised branch to span.
    ///
    /// #3599: in an `else if` chain the `else` branch's span starts at the
    /// inner `if` keyword and covers the rest of the chain, because the parser
    /// desugars `else if` into a block that reuses the inner `if`'s span. The
    /// inner `if` is its own nested `AltBlock` with its own branch spans, so
    /// the outer `else` range contains those.
    pub span: Span,
}

/// Whether an expression sits directly under an effect operator
/// (`<-`/`do`) — only then can it be a lifeline call, since a bare
/// (pure) `let` cannot bind an `Effect[_]` value in this language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrow {
    /// `let x <- expr` / `do expr` — awaited; a Call+Return pair.
    Awaited,
    /// `expr.detach()` — fire-and-forget; a Send only.
    FireAndForget,
}

/// #3791: how the effectful traversal spelt `method` repeats its closure, or `None` for any other
/// method. By spelling, as everything in this walk is (it has no types); the spellings are
/// `bynk_check::kernel_op`'s, which a test pins.
fn traversal_kind(method: &str) -> Option<RepeatKind> {
    match method {
        "foldEff" => Some(RepeatKind::Fold),
        "forEach" | "parForEach" | "parForEachWith" => Some(RepeatKind::Loop),
        "traverse" | "traverseAll" | "traverseTry" | "parTraverse" | "parTraverseAll"
        | "parTraverseTry" | "parTraverseWith" | "parTraverseAllWith" | "parTraverseTryWith" => {
            Some(RepeatKind::Map)
        }
        _ => None,
    }
}

const ENTRY_ID: u32 = 0;

/// The block/branch a walk is currently nested inside — `None` at the
/// handler-body top level. Threaded through every walk method so a nested
/// block can record `parent_branch` and a message can record its `block`.
#[derive(Debug, Clone, Copy)]
struct BlockCtx {
    id: u32,
    branch: u32,
}

/// `default_given` is the owning service's service-level `given` default
/// (v0.155, `ServiceDecl.default_given`) — a handler that declares no `given`
/// of its own inherits it. This classifier walks a freshly-parsed AST that
/// has *not* been through `bynk-emit`'s `inject_service_defaults`
/// normalization pass (which is what mutates `handler.given` in the compile
/// pipeline), so the fallback has to be applied here or a handler relying on
/// the service default would drop every capability lifeline. Pass `&[]` when
/// there is no default (always the case for `HandlerOwner::Agent` — agents
/// have no service-level `given`).
/// `default_by` is the owning service's service-level `by` default (v0.155,
/// `ServiceDecl.default_by`) — a handler that declares no `by` of its own
/// inherits it, exactly as it does the `given` default. Pass `None` for an
/// agent (agents have no principal).
pub fn sequence_model(
    handler: &Handler,
    owner: HandlerOwner<'_>,
    default_given: &[CapRef],
    default_by: Option<&ByClause>,
    info: Option<&ContextSequenceInfo>,
) -> SequenceModel {
    let given = if handler.given.is_empty() {
        default_given
    } else {
        &handler.given
    };
    let by = handler.by_clause.as_ref().or(default_by);
    let mut b = Builder::new(
        entry_label(handler, owner, by.is_some()),
        given,
        info,
        &handler.return_type,
    );
    b.scope_unit = info
        .and_then(|i| i.cross_context.self_context.clone())
        .unwrap_or_default();
    if let HandlerOwner::Agent(name) = owner
        && let Some(agent) = info.and_then(|i| i.agents.get(name))
    {
        b.store = bynk_check::store_write::store_kinds(agent);
    }
    // A parameter named like a store field, or like a helper function (#4768), shadows it for
    // the whole body.
    b.bound = handler.params.iter().map(|p| p.name.name.clone()).collect();
    if let Some(by) = by {
        // The principal originates the request: a leftmost actor lifeline that
        // sends the initial inbound message (the route/method) into the entry.
        // The entry label is bare (`api`) in this case — the request descriptor
        // rides on the message rather than doubling into the entry box.
        b.add_actor(actor_name(by), by.span);
        b.emit_request(discriminator(handler), handler.span);
    }
    // The whole body is in the handler's return position: its tail (and each
    // return-gating branch's tail) is what the handler replies to the actor.
    b.walk_block(&handler.body, None, 0, true);
    let mut model = b.finish();
    model.trigger = trigger(handler);
    model
}

/// #5683: the model of a provider's operation body (`provides Cap = Impl { fn op(…) { … } }`),
/// which is what a call to that capability runs. `given` is the provider's own.
pub(crate) fn provider_op_model(
    provider: &ProviderDecl,
    op: &ProviderOp,
    info: &ContextSequenceInfo,
) -> SequenceModel {
    let label = format!("{}.{}", provider.capability.name, op.name.name);
    let mut b = Builder::new(label, &provider.given, Some(info), &op.return_type);
    b.scope_unit = info.cross_context.self_context.clone().unwrap_or_default();
    b.bound = op.params.iter().map(|p| p.name.name.clone()).collect();
    b.walk_block(&op.body, None, 0, true);
    b.finish()
}

/// What starts `handler` (model-diagrams slice 3).
fn trigger(handler: &Handler) -> Trigger {
    use bynk_model::IrHandlerKind;
    let kind = match bynk_model::lower_handler_kind_ir(&handler.kind) {
        IrHandlerKind::Call => TriggerKind::Call,
        IrHandlerKind::Http { .. } => TriggerKind::Request,
        IrHandlerKind::Cron { .. } => TriggerKind::Schedule,
        // #5733: a timer the instance scheduled for itself.
        IrHandlerKind::Timer => TriggerKind::Schedule,
        // #3517: a batch of trace events the platform hands a `from tail` service, as an event is.
        IrHandlerKind::Event | IrHandlerKind::Trace => TriggerKind::Event,
        IrHandlerKind::Message | IrHandlerKind::Batch => TriggerKind::Message,
        IrHandlerKind::Open | IrHandlerKind::Close => TriggerKind::Connection,
        IrHandlerKind::Rejected => TriggerKind::Rejected,
    };
    Trigger {
        kind,
        label: discriminator(handler),
    }
}

/// The handler's request descriptor — its method + path (`GET /check/:client`),
/// method name, or lifecycle kind. Labels the initial actor→entry message, and
/// (when there is no actor) the entry box's own discriminator suffix. Read from
/// the system model's [`bynk_model::IrHandlerKind`] (M-1, crate-hygiene B1, #2939).
fn discriminator(handler: &Handler) -> String {
    use bynk_model::IrHandlerKind;
    match bynk_model::lower_handler_kind_ir(&handler.kind) {
        IrHandlerKind::Call => match handler.method_name.as_ref() {
            Some(m) => m.name.clone(),
            None => "call".to_string(),
        },
        IrHandlerKind::Http { method, path, .. } => format!("{} {}", method.as_str(), path),
        IrHandlerKind::Cron { expr } => format!("cron \"{expr}\""),
        IrHandlerKind::Message => "message".to_string(),
        IrHandlerKind::Batch => "batch".to_string(),
        IrHandlerKind::Open => "open".to_string(),
        IrHandlerKind::Close => "close".to_string(),
        IrHandlerKind::Event => "event".to_string(),
        IrHandlerKind::Rejected => "rejected".to_string(),
        IrHandlerKind::Trace => "trace".to_string(),
        IrHandlerKind::Timer => match handler.method_name.as_ref() {
            Some(m) => format!("timer {}", m.name),
            None => "timer".to_string(),
        },
    }
}

/// The actor participant's name — the referenced actor contract(s). More than
/// one (`by who: A | B`, an ordered sum of peer actors) joins with `|`.
fn actor_name(by: &ByClause) -> String {
    by.actors
        .iter()
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// The entry lifeline's label. With an actor present the request descriptor
/// moves onto the initial message, so the entry is just its owner name
/// (`api`); without one it keeps the self-describing combined form
/// (`api GET /check/:client`, `Limiter.hit`).
fn entry_label(handler: &Handler, owner: HandlerOwner<'_>, has_actor: bool) -> String {
    match owner {
        HandlerOwner::Service(name) if has_actor => name.to_string(),
        HandlerOwner::Agent(name) if has_actor => name.to_string(),
        HandlerOwner::Service(name) => format!("{name} {}", discriminator(handler)),
        HandlerOwner::Agent(name) => format!("{name}.{}", discriminator(handler)),
    }
}

/// #4768: a helper function the walk is inside.
struct Frame {
    unit: String,
    name: String,
    /// The first call that re-entered it, and the file that call is in: the helper recurs, and
    /// every call it makes may run once per level.
    recursive: Option<(Span, Option<PathBuf>)>,
}

/// #5681: an agent instance a call is made on: `Limiter(client)`, or a name bound to one.
#[derive(Debug, Clone)]
struct AgentInstance {
    agent: String,
    /// The key as written where the instance was made; `None` in a file mid-edit.
    key: Option<String>,
}

/// A call that crosses to another participant, read once by [`Builder::lifeline_call`] for the
/// message's target, label, arguments and callee, so that they cannot disagree.
struct LifelineCall<'e> {
    target: CallTarget,
    /// The operation or service the call reaches.
    op: &'e str,
    /// #5681: whether it is the `.outcome(…)` form, whose failure is a value.
    outcome: bool,
    args: &'e [Expr],
    /// The receiver's name in the source, where a new lifeline is placed.
    span: Span,
}

enum CallTarget {
    Agent(AgentInstance),
    /// A capability, by the name the walk was given it as.
    Capability(String),
    /// A consumed context, by its qualified name.
    Context(String),
}

impl LifelineCall<'_> {
    /// The operation as the call names it: `hit`, or `hit.outcome`.
    fn head(&self) -> String {
        if self.outcome {
            format!("{}.outcome", self.op)
        } else {
            self.op.to_string()
        }
    }

    /// The key of the call's parameter names in [`ContextSequenceInfo::argument_names`].
    fn signature(&self) -> String {
        match &self.target {
            CallTarget::Agent(instance) => format!("agent:{}.{}", instance.agent, self.op),
            CallTarget::Capability(cap) => format!("capability:{cap}.{}", self.op),
            CallTarget::Context(unit) => format!("service:{unit}.{}", self.op),
        }
    }

    /// Model-diagrams slice 3: the handler a boundary call reaches, by name: an agent's
    /// `on call`, or a consumed service's. `None` for a capability operation.
    fn callee(&self) -> Option<Callee> {
        match &self.target {
            CallTarget::Agent(instance) => Some(Callee {
                unit: None,
                owner: instance.agent.clone(),
                method: Some(self.op.to_string()),
            }),
            CallTarget::Context(unit) => Some(Callee {
                unit: Some(unit.clone()),
                owner: self.op.to_string(),
                method: None,
            }),
            CallTarget::Capability(_) => None,
        }
    }
}

/// `a`, or `a.b.c` for a chain of field accesses, with the span of its first name.
fn dotted_path(expr: &Expr) -> Option<(String, Span)> {
    match &expr.kind {
        ExprKind::Ident(id) => Some((id.name.clone(), id.span)),
        ExprKind::FieldAccess { receiver, field } => {
            let (head, span) = dotted_path(receiver)?;
            Some((format!("{head}.{}", field.name), span))
        }
        _ => None,
    }
}

struct Builder<'a> {
    given: &'a [CapRef],
    info: Option<&'a ContextSequenceInfo>,
    return_type: &'a TypeRef,
    participants: Vec<Participant>,
    messages: Vec<Message>,
    blocks: Vec<AltBlock>,
    /// The principal's participant id, once [`Builder::add_actor`] has run.
    /// Its presence is also the switch for reply routing: with an actor, a
    /// return-position outcome is emitted as a `Return` message *to the actor*;
    /// without one it stays a note on the branch (`Branch::reply`).
    actor: Option<u32>,
    /// #2194: the owning agent's store fields (name → kind head, `"Map"`,
    /// `"Cell"`, …). Empty for a service, which emits no state writes.
    store: HashMap<String, String>,
    /// #2194: names bound in scope (handler parameters, `let`s, match-arm
    /// bindings) — a store field shadowed by one is not a store operation.
    bound: Vec<String>,
    /// #5681: the names in [`Builder::bound`] that hold an agent instance (`let r = Limiter(id)`),
    /// each with its place there. A later binding of the same name shadows it.
    instances: Vec<(usize, AgentInstance)>,
    /// #3791: how many traversal closures and helper bodies the walk is inside. A `?` there
    /// returns from the closure or helper, not the handler, so it is not drawn as the handler's
    /// early return.
    in_callee: u32,
    /// #4768: the unit whose scope a call in the code being walked resolves a helper in: the
    /// handler's context, then the unit of each helper the walk is inside.
    scope_unit: String,
    /// #4768: the helper functions the walk is inside, outermost first, for the recursion
    /// check and the depth cap.
    frames: Vec<Frame>,
    /// #4768: how many helper frames the walk has entered, against [`MAX_HELPER_FRAMES`].
    frame_count: usize,
    /// #4768: inside a helper, the capability a capability parameter (`given Store: Kv`) is
    /// bound to at the call that entered it, `Store` to the caller's `Sessions`.
    cap_alias: HashMap<String, String>,
    /// #4768: the call in the handler's own file that led into the helpers being walked, which
    /// a participant first met inside one is placed at (its own span is in another file).
    anchor: Option<Span>,
    /// #4768: the file the code being walked is in, `None` for the handler's.
    cur_file: Option<PathBuf>,
    /// #3791: how the effect the value position being walked yields is run, if it is: awaited for a
    /// traversal closure's value and a helper's, and (#5681) as the statement runs it for
    /// `let r <- if … { … } else { … }`. The tails of the `if`/`match` branches and blocks that
    /// make the value up are run the same way. Reset for a block's statements, which are walked
    /// as in a handler.
    tail_arrow: Option<Arrow>,
}

impl<'a> Builder<'a> {
    fn new(
        entry_label: String,
        given: &'a [CapRef],
        info: Option<&'a ContextSequenceInfo>,
        return_type: &'a TypeRef,
    ) -> Self {
        Builder {
            given,
            info,
            return_type,
            participants: vec![Participant {
                id: ENTRY_ID,
                kind: ParticipantKind::Entry,
                name: entry_label,
                span: None,
                key: None,
            }],
            messages: Vec::new(),
            blocks: Vec::new(),
            actor: None,
            store: HashMap::new(),
            bound: Vec::new(),
            instances: Vec::new(),
            in_callee: 0,
            scope_unit: String::new(),
            frames: Vec::new(),
            frame_count: 0,
            cap_alias: HashMap::new(),
            anchor: None,
            cur_file: None,
            tail_arrow: None,
        }
    }

    /// Add the principal as the leftmost participant. Inserted at index 0 so it
    /// renders left of the entry, while the entry keeps [`ENTRY_ID`] (`0`) —
    /// participant ids are stable labels, independent of array position, so
    /// every `from: ENTRY_ID` reference stays correct.
    fn add_actor(&mut self, name: String, span: Span) {
        let id = self.participants.len() as u32;
        self.participants.insert(
            0,
            Participant {
                id,
                kind: ParticipantKind::Actor,
                name,
                span: Some(span),
                key: None,
            },
        );
        self.actor = Some(id);
    }

    /// The initial inbound request: a lone `Call` from the actor to the entry
    /// (no paired `Return` — the handler's replies are the branch outcomes).
    /// Spanned at the handler declaration so it sorts ahead of every body
    /// message and click-navigates to the handler.
    fn emit_request(&mut self, label: String, handler_span: Span) {
        let Some(actor) = self.actor else { return };
        self.messages.push(Message {
            from: actor,
            to: ENTRY_ID,
            kind: MessageKind::Call,
            label,
            head: None,
            args: None,
            span: handler_span,
            block: None,
            callee: None,
            repeated: None,
            file: None,
        });
    }

    /// A return-position outcome replied to the principal — a `Return` message
    /// from the entry to the actor. A no-op when there is no actor (the outcome
    /// stays a branch note instead).
    fn emit_reply(
        &mut self,
        outcome: String,
        head: Option<String>,
        args: Option<Vec<MessageArgument>>,
        span: Span,
        current_block: Option<BlockCtx>,
    ) {
        let Some(actor) = self.actor else { return };
        self.messages.push(Message {
            from: ENTRY_ID,
            to: actor,
            kind: MessageKind::Return,
            label: outcome,
            head,
            args,
            span,
            block: current_block.map(|c| c.id),
            callee: None,
            repeated: None,
            file: None,
        });
    }

    fn finish(self) -> SequenceModel {
        SequenceModel {
            participants: self.participants,
            messages: self.messages,
            blocks: self.blocks,
            trigger: Trigger::default(),
        }
    }

    fn participant_id(&mut self, kind: ParticipantKind, name: &str, span: Span) -> u32 {
        if let Some(p) = self
            .participants
            .iter()
            .find(|p| p.kind == kind && p.name == name)
        {
            return p.id;
        }
        let id = self.participants.len() as u32;
        self.participants.push(Participant {
            id,
            kind,
            name: name.to_string(),
            span: Some(self.anchor.unwrap_or(span)),
            key: None,
        });
        id
    }

    /// Record the key an agent participant was called with: the first one
    /// seen, or [`MIXED_KEYS`] once two calls disagree.
    fn note_key(&mut self, id: u32, key: String) {
        if let Some(p) = self.participants.iter_mut().find(|p| p.id == id) {
            p.key = match p.key.take() {
                None => Some(key),
                Some(k) if k == key => Some(k),
                Some(_) => Some(MIXED_KEYS.to_string()),
            };
        }
    }

    /// Walk a block's statements, then its tail — the traversal spine every
    /// call site (top-level body, `if`/`match` branch) shares. `ret` is whether
    /// this block sits in the handler's **return position**: only then is its
    /// tail a value the handler replies to the caller. Statements are never in
    /// return position (their values are bound or discarded); only the tail
    /// inherits the block's `ret`.
    fn walk_block(
        &mut self,
        block: &Block,
        current_block: Option<BlockCtx>,
        depth: u32,
        ret: bool,
    ) {
        // A `let` binds for the rest of its own block only.
        let scope = self.bound.len();
        let tail_arrow = self.tail_arrow.take();
        for stmt in &block.statements {
            self.walk_stmt(stmt, current_block, depth);
        }
        self.tail_arrow = tail_arrow;
        self.walk_value(&block.tail, current_block, depth, tail_arrow, ret);
        self.leave_scope(scope);
    }

    /// Bind `name` for the rest of the scope, to the agent instance it holds when it holds one.
    fn bind(&mut self, name: &str, instance: Option<AgentInstance>) {
        if let Some(instance) = instance {
            self.instances.push((self.bound.len(), instance));
        }
        self.bound.push(name.to_string());
    }

    /// Drop the names bound since [`Builder::bound`] was `scope` long.
    fn leave_scope(&mut self, scope: usize) {
        self.bound.truncate(scope);
        self.instances.retain(|(at, _)| *at < scope);
    }

    /// #5681: the agent instance `expr` is: `Limiter(client)`, or a name bound to one.
    fn agent_instance(&self, expr: &Expr) -> Option<AgentInstance> {
        match &peel_paren(expr).kind {
            ExprKind::Call { name, args, .. } if self.info?.agents.contains_key(&name.name) => {
                let key: Vec<String> = args.iter().map(bynk_fmt::expr_to_string).collect();
                Some(AgentInstance {
                    agent: name.name.clone(),
                    // No key arguments (a file mid-edit): no key, not `""`.
                    key: (!key.is_empty()).then(|| key.join(", ")),
                })
            }
            ExprKind::Ident(id) => {
                let at = self.bound.iter().rposition(|b| *b == id.name)?;
                self.instances
                    .iter()
                    .find(|(i, _)| *i == at)
                    .map(|(_, instance)| instance.clone())
            }
            _ => None,
        }
    }

    /// One statement of a block. A `par` block (#2640) walks its bindings in
    /// source order, the order their effects are issued in.
    fn walk_stmt(&mut self, stmt: &Statement, current_block: Option<BlockCtx>, depth: u32) {
        match stmt {
            Statement::EffectLet(l) => {
                self.walk_value(&l.value, current_block, depth, Some(Arrow::Awaited), false);
                self.bound.push(l.name.name.clone());
            }
            Statement::Do(d) => {
                self.walk_value(&d.value, current_block, depth, Some(Arrow::Awaited), false)
            }
            Statement::Let(l) => {
                self.walk_value(&l.value, current_block, depth, None, false);
                let instance = self.agent_instance(&l.value);
                self.bind(&l.name.name, instance);
            }
            Statement::Expect(e) => self.walk_value(&e.value, current_block, depth, None, false),
            Statement::Assign(a) => {
                self.walk_value(&a.value, current_block, depth, None, false);
                self.emit_assign(a, current_block);
            }
            Statement::Advance(a) => self.walk_value(&a.amount, current_block, depth, None, false),
            Statement::Fire(f) => self.walk_value(&f.call, current_block, depth, None, false),
            Statement::Seed(s) => {
                self.walk_value(&s.instance, current_block, depth, None, false);
                for e in s.body.exprs() {
                    self.walk_value(e, current_block, depth, None, false);
                }
            }
            Statement::Par(p) => {
                if depth >= MAX_BLOCK_DEPTH {
                    for inner in &p.statements {
                        self.walk_stmt(inner, current_block, depth);
                    }
                    return;
                }
                let id = self.open_block(AltKind::Par, p.span, current_block, depth);
                let mut branches = Vec::new();
                for (i, inner) in p.statements.iter().enumerate() {
                    let start = self.messages.len();
                    let ctx = Some(BlockCtx {
                        id,
                        branch: i as u32,
                    });
                    self.walk_stmt(inner, ctx, depth + 1);
                    branches.push(Branch {
                        label: statement_label(inner),
                        message_ids: (start..self.messages.len()).collect(),
                        reply: None,
                        span: statement_span(inner, p.span),
                    });
                }
                self.blocks[id as usize].branches = branches;
            }
        }
    }

    /// Classify one expression reached directly under a statement (or a
    /// block's tail): a lifeline call (only possible when `arrow.is_some()`,
    /// a plain `let` runs no effect; the handler's own tail is run, #5681), or `if`/`match`
    /// control flow to recurse into. Anything else — plain computation,
    /// constructors, nested calls buried in argument expressions — folds into
    /// the current activation with no further descent (Tier-1 scope: only
    /// handler-body-level control flow is diagrammed, not arbitrary
    /// expression-level branching).
    fn walk_value(
        &mut self,
        expr: &Expr,
        current_block: Option<BlockCtx>,
        depth: u32,
        arrow: Option<Arrow>,
        ret: bool,
    ) {
        let inner = peel_paren(expr);
        // #3437: `e.detach()` is the asynchronous arrow, as the removed `~> e` was: the call it
        // wraps is drawn without a return. Read from the shape (the walk has no
        // types), and only under `do` or `<-`, where an effect is awaited.
        if arrow == Some(Arrow::Awaited)
            && let ExprKind::MethodCall {
                receiver,
                method,
                args,
                ..
            } = &inner.kind
            && method.name == "detach"
            && args.is_empty()
        {
            self.walk_value(
                receiver,
                current_block,
                depth,
                Some(Arrow::FireAndForget),
                false,
            );
            return;
        }
        match &inner.kind {
            // Control flow in return position keeps the `ret` flag: each
            // branch's own tail is what the handler ultimately returns.
            // So does the arrow: the effect a branch yields is the one the
            // statement runs.
            ExprKind::If { .. } | ExprKind::Match { .. } | ExprKind::Block(_) => {
                let saved = std::mem::replace(&mut self.tail_arrow, arrow);
                match &inner.kind {
                    ExprKind::Match { arms, .. } => {
                        self.walk_match(inner.span, arms, current_block, depth, ret)
                    }
                    ExprKind::Block(b) => self.walk_block(b, current_block, depth, ret),
                    _ => self.walk_if(inner, current_block, depth, ret),
                }
                self.tail_arrow = saved;
            }
            // Model-diagrams slice 3: `x?` returns early when `x` is `None` or
            // `Err`. Only a `?` at the top of a statement's value (or a tail)
            // is seen, as for calls. One inside a lambda returns from the lambda: lambdas are
            // not walked, except a traversal's closure (#3791), where it is not the handler's
            // early return and is not drawn.
            ExprKind::Question(operand) => {
                self.walk_value(operand, current_block, depth, arrow, false);
                if self.in_callee == 0 {
                    self.push_break(inner, peel_paren(operand), current_block, depth);
                    self.maybe_reply(inner, current_block, ret);
                }
            }
            ExprKind::Call { .. } | ExprKind::MethodCall { .. } => {
                // A write to the agent's own store is a note, not a lifeline —
                // under `<-`/`do`, or as a tail (`balance.update(…)` as a
                // handler's last expression, `Ok(a) => items.put(a, n)`). Its
                // value is `()`, so it is not also a reply.
                if self.emit_store_op(inner, current_block) {
                    return;
                }
                // #3791: an effectful traversal's closure runs once per element, so its
                // calls are walked, inside a `loop` block.
                // As a handler's last expression it is the handler's own effect, so it counts
                // without a `do`.
                // #5681: as is any effect there: `Limiter(client).hit(now)` as the last
                // expression is run and its result is the reply.
                let arrow = arrow.or(ret.then_some(Arrow::Awaited));
                if arrow.is_some() && self.walk_traversal(inner, current_block, depth) {
                    self.maybe_reply(inner, current_block, ret);
                    return;
                }
                let lifeline = arrow.is_some_and(|a| self.classify_call(inner, a, current_block));
                // #4768: a call to a project helper function is walked into, its lifeline calls
                // drawn in a frame; as a tail it is the handler's own effect.
                let walked = !lifeline && arrow.is_some() && {
                    self.walk_helper(inner, current_block, depth)
                };
                // #5540: an `Effect` method (`.race(…)`, `.within(…)`, `.map(…)`) runs the effect
                // it is called on, and `.race` the effect it is given: their calls are the
                // handler's own.
                if !lifeline && !walked && arrow.is_some() {
                    self.walk_effect_method(inner, current_block, depth, arrow);
                }
                self.maybe_reply(inner, current_block, ret);
            }
            _ => self.maybe_reply(inner, current_block, ret),
        }
    }

    /// #5540: a method call that is not itself a lifeline call or a helper, such as
    /// `Prices.get(…).race(other)` or `Couriers.estimate(sku).within(budget)`. The receiver is an
    /// effect the method runs, so it is walked as the call is (under the same arrow); `race`
    /// runs its argument too. Another method's arguments are values, not effects the method runs,
    /// and are not walked.
    fn walk_effect_method(
        &mut self,
        expr: &Expr,
        current_block: Option<BlockCtx>,
        depth: u32,
        arrow: Option<Arrow>,
    ) {
        let ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } = &expr.kind
        else {
            return;
        };
        if method.name != "race" || depth >= MAX_BLOCK_DEPTH {
            self.walk_value(receiver, current_block, depth, arrow, false);
            if method.name == "race" {
                for arg in args {
                    self.walk_value(arg, current_block, depth, arrow, false);
                }
            }
            return;
        }
        let id = self.open_block(AltKind::Race, expr.span, current_block, depth);
        let mut branches = Vec::new();
        for (i, operand) in std::iter::once(&**receiver).chain(args.iter()).enumerate() {
            let start = self.messages.len();
            let ctx = Some(BlockCtx {
                id,
                branch: i as u32,
            });
            self.walk_value(operand, ctx, depth + 1, arrow, false);
            branches.push(Branch {
                label: bynk_fmt::expr_to_string(operand),
                message_ids: (start..self.messages.len()).collect(),
                reply: None,
                span: operand.span,
            });
        }
        self.blocks[id as usize].branches = branches;
    }

    /// Open an empty block of `kind` under `current_block`; the caller fills in its branches.
    fn open_block(
        &mut self,
        kind: AltKind,
        span: Span,
        current_block: Option<BlockCtx>,
        depth: u32,
    ) -> u32 {
        let id = self.blocks.len() as u32;
        self.blocks.push(AltBlock {
            id,
            kind,
            branches: Vec::new(),
            span,
            parent: current_block.map(|c| c.id),
            parent_branch: current_block.map(|c| c.branch),
            depth,
            file: None,
            helper: None,
        });
        id
    }

    /// A value tail in return position is the handler's reply to the actor.
    /// A no-op off the return path, on a signal-free outcome (unit), or with
    /// no actor (`emit_reply` itself then does nothing).
    fn maybe_reply(&mut self, expr: &Expr, current_block: Option<BlockCtx>, ret: bool) {
        if !ret {
            return;
        }
        if let Some(outcome) = branch_outcome(expr) {
            let (head, args) = self.structured_outcome(expr);
            self.emit_reply(outcome, head, args, expr.span, current_block);
        }
    }

    fn structured_outcome(&self, expr: &Expr) -> (Option<String>, Option<Vec<MessageArgument>>) {
        match &peel_paren(expr).kind {
            ExprKind::Call { name, args, .. } => (
                Some(name.name.clone()),
                Some(self.message_arguments(args, &self.variant_signature(&name.name))),
            ),
            ExprKind::Ok(value) => (
                Some("Ok".to_string()),
                Some(self.message_arguments(
                    std::slice::from_ref(value.as_ref()),
                    &self.variant_signature("Ok"),
                )),
            ),
            ExprKind::Err(value) => (
                Some("Err".to_string()),
                Some(self.message_arguments(
                    std::slice::from_ref(value.as_ref()),
                    &self.variant_signature("Err"),
                )),
            ),
            ExprKind::Some(value) => (
                Some("Some".to_string()),
                Some(self.message_arguments(
                    std::slice::from_ref(value.as_ref()),
                    &self.variant_signature("Some"),
                )),
            ),
            ExprKind::None => (Some("None".to_string()), Some(Vec::new())),
            ExprKind::Ident(name) => {
                let signature = self.variant_signature(&name.name);
                let is_nullary_variant = self
                    .info
                    .and_then(|info| info.argument_names.get(&signature))
                    .is_some_and(Vec::is_empty);
                if is_nullary_variant {
                    (Some(name.name.clone()), Some(Vec::new()))
                } else {
                    (None, None)
                }
            }
            ExprKind::MethodCall { method, args, .. } => {
                let call = self.lifeline_call(peel_paren(expr));
                let signature = call.as_ref().map(LifelineCall::signature);
                (
                    Some(call.map_or_else(|| method.name.clone(), |c| c.head())),
                    Some(self.message_arguments(args, &signature.unwrap_or_default())),
                )
            }
            ExprKind::RecordConstruction {
                type_name, fields, ..
            } => (
                Some(type_name.name.clone()),
                Some(
                    fields
                        .iter()
                        .map(|field| {
                            let text = field
                                .value
                                .as_ref()
                                .map(bynk_fmt::expr_to_string)
                                .unwrap_or_else(|| field.name.name.clone());
                            let simple = field.value.as_ref().is_none_or(is_simple_argument);
                            MessageArgument {
                                text,
                                param: Some(field.name.name.clone()),
                                simple,
                            }
                        })
                        .collect(),
                ),
            ),
            _ => (None, None),
        }
    }

    fn message_arguments(&self, args: &[Expr], signature: &str) -> Vec<MessageArgument> {
        let names = self
            .info
            .and_then(|info| info.argument_names.get(signature));
        args.iter()
            .enumerate()
            .map(|(index, arg)| MessageArgument {
                text: bynk_fmt::expr_to_string(arg),
                param: names.and_then(|names| names.get(index)).cloned(),
                simple: is_simple_argument(arg),
            })
            .collect()
    }

    fn variant_signature(&self, variant: &str) -> String {
        let Some(info) = self.info else {
            return format!("variant:{variant}");
        };
        let Some(type_name) = constructor_type_name(self.return_type) else {
            return format!("variant:{variant}");
        };
        let typed = format!("variant:{type_name}:{variant}");
        if info.argument_names.contains_key(&typed) {
            typed
        } else {
            format!("variant:{variant}")
        }
    }

    /// `if_expr` is the (paren-peeled) `ExprKind::If` — destructured here rather
    /// than in the caller to keep the argument list small.
    fn walk_if(&mut self, if_expr: &Expr, current_block: Option<BlockCtx>, depth: u32, ret: bool) {
        let ExprKind::If {
            cond,
            then_block,
            else_block,
        } = &if_expr.kind
        else {
            return;
        };
        let span = if_expr.span;
        if depth >= MAX_BLOCK_DEPTH {
            self.push_collapsed(span, current_block, depth);
            return;
        }
        let id = self.blocks.len() as u32;
        self.blocks.push(AltBlock {
            id,
            kind: AltKind::If,
            branches: Vec::new(),
            span,
            parent: current_block.map(|c| c.id),
            parent_branch: current_block.map(|c| c.branch),
            depth,
            file: None,
            helper: None,
        });
        let then_start = self.messages.len();
        self.walk_block(then_block, Some(BlockCtx { id, branch: 0 }), depth + 1, ret);
        let then_ids = (then_start..self.messages.len()).collect();
        // The condition itself labels the `then` branch (`alt view.allowed`)
        // rather than a bare "then" — the branch predicate is the signal.
        let mut branches = vec![Branch {
            label: bynk_fmt::expr_to_string(cond),
            message_ids: then_ids,
            reply: self.branch_reply(&then_block.tail),
            span: Span {
                end: then_block.span.end,
                ..span
            },
        }];
        // An else-less `if` has a synthesised `()` else block: no messages, no
        // nested blocks, no outcome. Rendering it as a second (empty) branch
        // gains nothing — a single-branch block renders as an `opt`, which is
        // exactly the right shape for a guard with no alternative. A written
        // `else` is always walked and always contributes its branch.
        if !else_block.is_synth_unit() {
            let else_start = self.messages.len();
            self.walk_block(else_block, Some(BlockCtx { id, branch: 1 }), depth + 1, ret);
            branches.push(Branch {
                label: "otherwise".to_string(),
                message_ids: (else_start..self.messages.len()).collect(),
                reply: self.branch_reply(&else_block.tail),
                span: else_block.span,
            });
        }
        self.blocks[id as usize].branches = branches;
    }

    /// A branch's `reply` note — its outcome, but only when there is no actor.
    /// With an actor the outcome is instead emitted as a `Return` message to it
    /// (by the return-position walk of the branch tail), so a note would double
    /// it.
    fn branch_reply(&self, tail: &Expr) -> Option<String> {
        if self.actor.is_some() || self.store_op_label(peel_paren(tail)).is_some() {
            // A tail store write is already a state-write note.
            None
        } else {
            branch_outcome(tail)
        }
    }

    fn walk_match(
        &mut self,
        span: Span,
        arms: &[MatchArm],
        current_block: Option<BlockCtx>,
        depth: u32,
        ret: bool,
    ) {
        if depth >= MAX_BLOCK_DEPTH {
            self.push_collapsed(span, current_block, depth);
            return;
        }
        let id = self.blocks.len() as u32;
        self.blocks.push(AltBlock {
            id,
            kind: AltKind::Match,
            branches: Vec::new(),
            span,
            parent: current_block.map(|c| c.id),
            parent_branch: current_block.map(|c| c.branch),
            depth,
            file: None,
            helper: None,
        });
        let mut branches = Vec::with_capacity(arms.len());
        for (arm_index, arm) in arms.iter().enumerate() {
            let start = self.messages.len();
            let branch_ctx = Some(BlockCtx {
                id,
                branch: arm_index as u32,
            });
            // The arm's tail — the value it yields — is its outcome, whether
            // the body is a bare expression or a block. It is in the match's
            // own return position, so a return-position arm replies to the actor.
            let scope = self.bound.len();
            self.bound.extend(
                arm.pattern
                    .bound_names()
                    .into_iter()
                    .map(|n| n.name.clone()),
            );
            let reply = match &arm.body {
                MatchBody::Expr(e) => {
                    self.walk_value(e, branch_ctx, depth + 1, self.tail_arrow, ret);
                    self.branch_reply(e)
                }
                MatchBody::Block(b) => {
                    self.walk_block(b, branch_ctx, depth + 1, ret);
                    self.branch_reply(&b.tail)
                }
            };
            self.leave_scope(scope);
            branches.push(Branch {
                label: pattern_summary(&arm.pattern),
                message_ids: (start..self.messages.len()).collect(),
                reply,
                span: arm.span,
            });
        }
        self.blocks[id as usize].branches = branches;
    }

    /// #4768: a call to a project helper function (a commons or context-local `fn`) is walked
    /// into: its body's lifeline calls are drawn in an [`AltKind::Call`] frame, in the file the
    /// body is in. A helper already on the walk is not entered again: its calls are marked
    /// [`RepeatKind::Recursion`] and the walk stops there. Past [`MAX_HELPER_DEPTH`] it is not
    /// entered either, and a [`AltKind::Collapsed`] block names it. A function passed by name,
    /// a method (whose receiver's type the walk does not have) and a std or package function
    /// have no body here. Returns whether `expr` was a call to one.
    fn walk_helper(&mut self, expr: &Expr, current_block: Option<BlockCtx>, depth: u32) -> bool {
        let Some(info) = self.info else {
            return false;
        };
        let (spelling, args, bindings) = match &expr.kind {
            ExprKind::Call {
                name,
                args,
                bindings,
                ..
            } => {
                // A qualified call (`lib.chain.f`) is written with its path as the name.
                let root = name.name.split('.').next().unwrap_or_default();
                if self.bound.iter().any(|b| b == root) {
                    return false;
                }
                (name.name.clone(), args, bindings.as_deref())
            }
            ExprKind::MethodCall {
                receiver,
                method,
                args,
                ..
            } => {
                let path = bynk_fmt::expr_to_string(receiver);
                let root = path.split('.').next().unwrap_or_default();
                if path.is_empty()
                    || self.bound.iter().any(|b| b == root)
                    || !path
                        .chars()
                        .all(|c| c.is_alphanumeric() || "_.".contains(c))
                {
                    return false;
                }
                (format!("{path}.{}", method.name), args, None)
            }
            _ => return false,
        };
        let Some(helper) = info
            .helpers
            .get(&self.scope_unit)
            .and_then(|scope| scope.get(&spelling))
        else {
            return false;
        };
        let helper: &'a HelperFn = helper;
        let name = helper.decl.name.ident().name.clone();
        let helper_ref = HelperRef {
            name: name.clone(),
            unit: helper.unit.clone(),
            file: helper.file.clone(),
            span: helper.decl.span,
        };
        if let Some(frame) = self
            .frames
            .iter_mut()
            .find(|f| f.unit == helper.unit && f.name == name)
        {
            frame
                .recursive
                .get_or_insert((expr.span, self.cur_file.clone()));
            return true;
        }
        if self.frames.len() >= MAX_HELPER_DEPTH
            || self.frame_count >= MAX_HELPER_FRAMES
            || depth >= MAX_BLOCK_DEPTH
        {
            let id = self.blocks.len() as u32;
            self.push_collapsed(expr.span, current_block, depth);
            self.blocks[id as usize].helper = Some(helper_ref);
            return true;
        }
        let id = self.blocks.len() as u32;
        self.blocks.push(AltBlock {
            id,
            kind: AltKind::Call,
            branches: Vec::new(),
            span: expr.span,
            parent: current_block.map(|c| c.id),
            parent_branch: current_block.map(|c| c.branch),
            depth,
            file: None,
            helper: Some(helper_ref),
        });
        let message_start = self.messages.len();
        let block_start = self.blocks.len();
        // The helper sees its own parameters, its own `given` and its own scope: not the
        // handler's locals, agent state or capabilities.
        let new_alias: HashMap<String, String> = bindings
            .into_iter()
            .flatten()
            .map(|b| {
                let value = b.value.key();
                let shown = self.cap_alias.get(value).map_or(value, String::as_str);
                (b.param.name.clone(), shown.to_string())
            })
            .collect();
        let saved_given = std::mem::replace(&mut self.given, &helper.decl.given);
        let saved_store = std::mem::take(&mut self.store);
        let saved_bound = std::mem::replace(
            &mut self.bound,
            helper
                .decl
                .params
                .iter()
                .map(|p| p.name.name.clone())
                .collect(),
        );
        // An agent instance is not a value a function takes.
        let saved_instances = std::mem::take(&mut self.instances);
        let saved_scope = std::mem::replace(&mut self.scope_unit, helper.unit.clone());
        let saved_alias = std::mem::replace(&mut self.cap_alias, new_alias);
        let saved_file = self.cur_file.replace(helper.file.clone());
        let anchored = self.anchor.is_none();
        if anchored {
            self.anchor = Some(expr.span);
        }
        self.frame_count += 1;
        self.frames.push(Frame {
            unit: helper.unit.clone(),
            name: name.clone(),
            recursive: None,
        });
        self.in_callee += 1;
        // The helper's value is the effect its caller awaits, as a closure's is.
        let saved_tail = self.tail_arrow.replace(Arrow::Awaited);
        self.walk_block(
            &helper.decl.body,
            Some(BlockCtx { id, branch: 0 }),
            depth + 1,
            false,
        );
        self.tail_arrow = saved_tail;
        self.in_callee -= 1;
        let frame = self.frames.pop();
        if anchored {
            self.anchor = None;
        }
        self.cur_file = saved_file;
        self.cap_alias = saved_alias;
        self.scope_unit = saved_scope;
        self.bound = saved_bound;
        self.instances = saved_instances;
        self.store = saved_store;
        self.given = saved_given;
        // A frame with no lifeline call in it (a pure helper, even one that branches, or one
        // whose calls are all local) is noise: take it back out, with the blocks inside it,
        // unless a helper under it was not entered, which may hide calls.
        let unentered = self.blocks[block_start..]
            .iter()
            .any(|b| b.kind == AltKind::Collapsed && b.helper.is_some());
        if self.messages.len() == message_start && !unentered {
            self.blocks.truncate(id as usize);
            return true;
        }
        for m in &mut self.messages[message_start..] {
            m.file.get_or_insert_with(|| helper.file.clone());
            if let Some((span, file)) = frame.as_ref().and_then(|f| f.recursive.clone()) {
                m.repeated.get_or_insert_with(|| Repetition {
                    kind: RepeatKind::Recursion,
                    over: name.clone(),
                    span,
                    file,
                });
            }
        }
        for b in &mut self.blocks[block_start..] {
            b.file.get_or_insert_with(|| helper.file.clone());
        }
        self.blocks[id as usize].branches = vec![Branch {
            label: call_label(&name, args),
            message_ids: (message_start..self.messages.len()).collect(),
            reply: None,
            span: expr.span,
        }];
        true
    }

    /// #3791: `xs.forEach(f)`, `xs.foldEff(init, step)`, `xs.traverse(f)` and the other effectful
    /// traversals of a `List` or `Query` run their closure once per element, and each call in it is
    /// a subrequest, so a handler's subrequest count grows with its data. The walk descends into
    /// the closure, inside a [`AltKind::Loop`] block, and marks each message it emits with the
    /// traversal that repeats it. Returns whether `expr` was such a traversal with a closure to
    /// walk; a traversal given a function by name has no body to see, and is drawn as any call.
    fn walk_traversal(&mut self, expr: &Expr, current_block: Option<BlockCtx>, depth: u32) -> bool {
        let ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } = &expr.kind
        else {
            return false;
        };
        let Some(kind) = traversal_kind(&method.name) else {
            return false;
        };
        let Some(lambda) = args.iter().find_map(|a| match &peel_paren(a).kind {
            ExprKind::Lambda(l) => Some(l),
            _ => None,
        }) else {
            return false;
        };
        if depth >= MAX_BLOCK_DEPTH {
            self.push_collapsed(expr.span, current_block, depth);
            return true;
        }
        let over = bynk_fmt::expr_to_string(receiver);
        let repetition = Repetition {
            kind,
            over: over.clone(),
            span: expr.span,
            file: self.cur_file.clone(),
        };
        let id = self.blocks.len() as u32;
        self.blocks.push(AltBlock {
            id,
            kind: AltKind::Loop,
            branches: Vec::new(),
            span: expr.span,
            parent: current_block.map(|c| c.id),
            parent_branch: current_block.map(|c| c.branch),
            depth,
            file: None,
            helper: None,
        });
        let start = self.messages.len();
        let scope = self.bound.len();
        self.bound
            .extend(lambda.params.iter().map(|p| p.name.name.clone()));
        self.in_callee += 1;
        self.walk_closure_body(&lambda.body, Some(BlockCtx { id, branch: 0 }), depth + 1);
        self.in_callee -= 1;
        self.leave_scope(scope);
        for m in &mut self.messages[start..] {
            // An inner traversal marked its own messages first: the innermost wins.
            m.repeated.get_or_insert_with(|| repetition.clone());
        }
        self.blocks[id as usize].branches = vec![Branch {
            label: match kind {
                RepeatKind::Fold => format!("fold over {over}"),
                _ => format!("each of {over}"),
            },
            message_ids: (start..self.messages.len()).collect(),
            reply: None,
            span: lambda.span,
        }];
        true
    }

    /// A traversal closure's body. Its value is the effect the traversal runs for each element, so
    /// a value that is a call is awaited, as under `do`, and so is the tail of each `if` or `match`
    /// branch and block that makes it up; a block's own `<-` and `do` statements are walked as in
    /// a handler.
    fn walk_closure_body(&mut self, body: &Expr, current_block: Option<BlockCtx>, depth: u32) {
        let saved = self.tail_arrow.replace(Arrow::Awaited);
        match &peel_paren(body).kind {
            ExprKind::Block(b) => self.walk_block(b, current_block, depth, false),
            _ => self.walk_value(body, current_block, depth, Some(Arrow::Awaited), false),
        }
        self.tail_arrow = saved;
    }

    /// #2194: a `:=` in an agent handler is a state write. The checker only
    /// admits `:=` against a `store Cell` (`bynk.cell.invalid_target`), so the
    /// target needs no resolution here.
    fn emit_assign(&mut self, a: &AssignStmt, current_block: Option<BlockCtx>) {
        // Only a known store field — the checker guarantees this for checked
        // code, but a file with errors could carry any `:=`.
        if !self.store.contains_key(&a.target.name) {
            return;
        }
        let label = format!(
            "{} := {}",
            a.target.name,
            truncate(&bynk_fmt::expr_to_string(&a.value))
        );
        self.push_state_write(label, a.span, current_block);
    }

    /// #2194: emit a state write for a mutating store operation on one of the
    /// agent's own fields (`items.put(id, …)`) — a bare-name receiver that is
    /// a store field, not shadowed, calling an op the registry marks as
    /// mutating for that field's kind. Returns whether `expr` was one.
    fn emit_store_op(&mut self, expr: &Expr, current_block: Option<BlockCtx>) -> bool {
        let Some(label) = self.store_op_label(expr) else {
            return false;
        };
        self.push_state_write(label, expr.span, current_block);
        true
    }

    /// The state-write label for `expr` when it is a mutating store operation
    /// on one of the agent's own, unshadowed fields; `None` otherwise.
    fn store_op_label(&self, expr: &Expr) -> Option<String> {
        let w = bynk_check::store_write::store_write(&self.store, &self.bound, expr)?;
        Some(format!(
            "{}.{}",
            w.field.name,
            op_call_label(&w.method.name, w.args)
        ))
    }

    fn push_state_write(&mut self, label: String, span: Span, current_block: Option<BlockCtx>) {
        self.messages.push(Message {
            from: ENTRY_ID,
            to: ENTRY_ID,
            kind: MessageKind::StateWrite,
            label,
            head: None,
            args: None,
            span,
            block: current_block.map(|c| c.id),
            callee: None,
            repeated: None,
            file: None,
        });
    }

    fn push_collapsed(&mut self, span: Span, current_block: Option<BlockCtx>, depth: u32) {
        let id = self.blocks.len() as u32;
        self.blocks.push(AltBlock {
            id,
            kind: AltKind::Collapsed,
            branches: Vec::new(),
            span,
            parent: current_block.map(|c| c.id),
            parent_branch: current_block.map(|c| c.branch),
            depth,
            file: None,
            helper: None,
        });
    }

    /// Model-diagrams slice 3: a `?` is an early return — a UML `break`
    /// whose one branch, labelled by the operand (`stored?`), replies an
    /// early return: a `Return` to the principal when there is one, else the
    /// branch's reply note. The operand is walked first (it is evaluated
    /// first); the walk carries on after the block, as the code does.
    fn push_break(
        &mut self,
        question: &Expr,
        operand: &Expr,
        current_block: Option<BlockCtx>,
        depth: u32,
    ) {
        if depth >= MAX_BLOCK_DEPTH {
            self.push_collapsed(question.span, current_block, depth);
            return;
        }
        let id = self.blocks.len() as u32;
        self.blocks.push(AltBlock {
            id,
            kind: AltKind::Break,
            branches: Vec::new(),
            span: question.span,
            parent: current_block.map(|c| c.id),
            parent_branch: current_block.map(|c| c.branch),
            depth,
            file: None,
            helper: None,
        });
        let start = self.messages.len();
        self.emit_reply(
            EARLY_RETURN.to_string(),
            None,
            None,
            question.span,
            Some(BlockCtx { id, branch: 0 }),
        );
        let reply = self.actor.is_none().then(|| EARLY_RETURN.to_string());
        self.blocks[id as usize].branches = vec![Branch {
            label: format!("{}?", bynk_fmt::expr_to_string(operand)),
            message_ids: (start..self.messages.len()).collect(),
            reply,
            span: question.span,
        }];
    }

    fn classify_call(
        &mut self,
        expr: &Expr,
        arrow: Arrow,
        current_block: Option<BlockCtx>,
    ) -> bool {
        let Some(call) = self.lifeline_call(expr) else {
            // Local computation (a plain method, a constructor) — folds into the entry
            // activation, no message. A call to a project helper function is walked into by
            // the caller (#4768).
            return false;
        };
        let target = self.target_participant(&call);
        let head = call.head();
        let label = call_label(&head, call.args);
        let args = self.message_arguments(call.args, &call.signature());
        let callee = call.callee();
        let block = current_block.map(|c| c.id);
        match arrow {
            Arrow::FireAndForget => {
                self.messages.push(Message {
                    from: ENTRY_ID,
                    to: target,
                    kind: MessageKind::Send,
                    label,
                    head: Some(head),
                    args: Some(args),
                    span: expr.span,
                    block,
                    callee,
                    repeated: None,
                    file: None,
                });
            }
            Arrow::Awaited => {
                self.messages.push(Message {
                    from: ENTRY_ID,
                    to: target,
                    kind: MessageKind::Call,
                    label,
                    head: Some(head),
                    args: Some(args),
                    span: expr.span,
                    block,
                    callee,
                    repeated: None,
                    file: None,
                });
                self.messages.push(Message {
                    from: target,
                    to: ENTRY_ID,
                    kind: MessageKind::Return,
                    label: String::new(),
                    head: None,
                    args: None,
                    span: expr.span,
                    block,
                    callee: None,
                    repeated: None,
                    file: None,
                });
            }
        }
        true
    }

    /// The participant a lifeline call reaches, added at its first call.
    fn target_participant(&mut self, call: &LifelineCall<'_>) -> u32 {
        match &call.target {
            CallTarget::Agent(instance) => {
                let id = self.participant_id(ParticipantKind::Agent, &instance.agent, call.span);
                if let Some(key) = &instance.key {
                    self.note_key(id, key.clone());
                }
                id
            }
            CallTarget::Capability(cap) => {
                self.participant_id(ParticipantKind::Capability, cap, call.span)
            }
            CallTarget::Context(unit) => {
                self.participant_id(ParticipantKind::Context, unit, call.span)
            }
        }
    }

    /// Read a call expression as a lifeline call, per Decision A:
    /// consumed Capability > Agent > consumed Context, or `None` when the
    /// call is local computation (a value's method, a static method on an
    /// ordinary type, a sum-type variant constructor).
    ///
    /// `Clock.now()` (a local capability op) and `Consumed.service(args)` (a
    /// cross-context call) are syntactically identical to an ordinary
    /// instance method call — the parser has no static-vs-instance
    /// distinction at the receiver, so *every* qualified call parses
    /// uniformly as `ExprKind::MethodCall` (the resolver/checker make the
    /// static-vs-instance call from context, which this classifier
    /// reimplements against `given`/`agents`/`cross_context` instead). An
    /// agent operation's receiver is an instance: `Agent(key)` itself, or a
    /// name bound to one.
    ///
    /// #5681: `<operation>.outcome(args)` (#3894, #3933) is the same call with
    /// its failure as a value: the receiver is then the operation reference.
    /// As in the checker, an operation or service itself named `outcome`
    /// keeps its plain call, so the plain reading is tried first.
    fn lifeline_call<'e>(&self, expr: &'e Expr) -> Option<LifelineCall<'e>> {
        let ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } = &expr.kind
        else {
            return None;
        };
        if let Some((target, span)) = self.call_target(receiver) {
            return Some(LifelineCall {
                target,
                op: &method.name,
                outcome: false,
                args,
                span,
            });
        }
        let ExprKind::FieldAccess {
            receiver: owner,
            field: op,
        } = &receiver.kind
        else {
            return None;
        };
        if method.name != "outcome" {
            return None;
        }
        match self.call_target(owner)? {
            // A capability operation has no `.outcome` form.
            (CallTarget::Capability(_), _) => None,
            (target, span) => Some(LifelineCall {
                target,
                op: &op.name,
                outcome: true,
                args,
                span,
            }),
        }
    }

    /// What a call's receiver is, when it is a participant: a capability in the effective
    /// `given`, an agent instance, or a consumed context by its name (`ops.billing`) or alias.
    fn call_target(&self, receiver: &Expr) -> Option<(CallTarget, Span)> {
        if let ExprKind::Ident(id) = &receiver.kind
            && self.given.iter().any(|c| c.key() == id.name)
        {
            // #4768: in a helper, a capability parameter stands for the caller's capability.
            let shown = self.cap_alias.get(&id.name).unwrap_or(&id.name);
            return Some((CallTarget::Capability(shown.clone()), id.span));
        }
        if let Some(instance) = self.agent_instance(receiver) {
            let span = match &peel_paren(receiver).kind {
                ExprKind::Call { name, .. } => name.span,
                _ => receiver.span,
            };
            return Some((CallTarget::Agent(instance), span));
        }
        let (path, span) = dotted_path(receiver)?;
        let root = path.split('.').next().unwrap_or_default();
        if self.bound.iter().any(|b| b == root) {
            return None;
        }
        // `ops.billing.Ledger.post(…)`, for `given ops.billing.Ledger`.
        if let Some(cap) = self
            .given
            .iter()
            .find(|c| c.is_cross_context() && c.display_name() == path)
        {
            return Some((CallTarget::Capability(cap.key().to_string()), span));
        }
        let unit = self.info?.cross_context.resolve_prefix(&path)?;
        Some((CallTarget::Context(unit), span))
    }
}

fn is_simple_argument(expr: &Expr) -> bool {
    fn field_path(expr: &Expr) -> bool {
        match &peel_paren(expr).kind {
            ExprKind::Ident(_) => true,
            ExprKind::FieldAccess { receiver, .. } => field_path(receiver),
            _ => false,
        }
    }
    matches!(
        &peel_paren(expr).kind,
        ExprKind::IntLit { .. }
            | ExprKind::FloatLit { .. }
            | ExprKind::DecimalLit { .. }
            | ExprKind::DurationLit { .. }
            | ExprKind::StrLit(..)
            | ExprKind::BoolLit(_)
    ) || field_path(expr)
}

fn constructor_type_name(type_ref: &TypeRef) -> Option<&str> {
    match type_ref {
        TypeRef::Effect(inner, _) => constructor_type_name(inner),
        TypeRef::Result(..) => Some("Result"),
        TypeRef::Option(..) => Some("Option"),
        TypeRef::HttpResult(..) => Some("HttpResult"),
        TypeRef::Named(name) => Some(&name.name),
        _ => None,
    }
}

/// The reply a `break` block (a `?`) gives: the handler returns early with the
/// operand's `None` or `Err` (a 404 under `HttpResult`, the error otherwise).
pub const EARLY_RETURN: &str = "early return";

/// The longest rendered value a state-write note shows before eliding.
const WRITE_LABEL_MAX: usize = 32;

/// Shorten a rendered value to [`WRITE_LABEL_MAX`] characters, ending in `…`.
fn truncate(text: &str) -> String {
    if text.chars().count() <= WRITE_LABEL_MAX {
        text.to_string()
    } else {
        let kept: String = text.chars().take(WRITE_LABEL_MAX - 1).collect();
        format!("{kept}…")
    }
}

/// A store operation's label (#2194, DECISION B): the first argument when it
/// is a plain name or literal — usually the key (`put(id, …)`) or the item
/// (`add(x)`) — and every other argument elided to `…`, since values and
/// combiner lambdas are long and the note only has to say *what* is written.
fn op_call_label(method: &str, args: &[Expr]) -> String {
    let mut rendered = Vec::with_capacity(args.len());
    for (i, arg) in args.iter().enumerate() {
        let simple = matches!(
            peel_paren(arg).kind,
            ExprKind::Ident(_)
                | ExprKind::IntLit { .. }
                | ExprKind::StrLit(..)
                | ExprKind::BoolLit(_)
        );
        if i == 0 && simple {
            rendered.push(truncate(&bynk_fmt::expr_to_string(arg)));
        } else {
            rendered.push("…".to_string());
            break;
        }
    }
    format!("{method}({})", rendered.join(", "))
}

fn call_label(method: &str, args: &[Expr]) -> String {
    let rendered: Vec<String> = args.iter().map(bynk_fmt::expr_to_string).collect();
    format!("{method}({})", rendered.join(", "))
}

/// The text a `par` branch is labelled with: the binding as written.
fn statement_label(stmt: &Statement) -> String {
    match stmt {
        Statement::EffectLet(l) => format!(
            "let {} <- {}",
            l.name.name,
            bynk_fmt::expr_to_string(&l.value)
        ),
        Statement::Let(l) => format!(
            "let {} = {}",
            l.name.name,
            bynk_fmt::expr_to_string(&l.value)
        ),
        Statement::Do(d) => format!("do {}", bynk_fmt::expr_to_string(&d.value)),
        _ => String::new(),
    }
}

fn statement_span(stmt: &Statement, fallback: Span) -> Span {
    match stmt {
        Statement::EffectLet(l) | Statement::Let(l) => l.span,
        Statement::Do(d) => d.span,
        _ => fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// Same convention as `symbols.rs`'s `setup_project`: a temp dir unique to
    /// the test name, populated with `(relative_path, contents)` files.
    /// Self-contained fixtures only (never `examples/`) — `bynk-ide` is
    /// published standalone, and a test reaching outside the crate would fail
    /// a `cargo test` on the released tarball.
    fn setup_project(test_name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "bynk-ide-sequence-test-{test_name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create test root");
        for (rel, contents) in files {
            let p = root.join(rel);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(&p, contents).expect("write file");
        }
        root
    }

    fn parse_context(text: &str) -> Context {
        let tokens = bynk_syntax::lexer::tokenize(text).expect("tokenize");
        let (unit, errs) = bynk_syntax::parser::parse_unit_with_recovery(&tokens, text);
        assert!(errs.is_empty(), "parse errors: {errs:?}");
        match unit.expect("parsed unit") {
            SourceUnit::Context(c) => c,
            _ => panic!("expected a context"),
        }
    }

    fn find_service<'a>(ctx: &'a Context, name: &str) -> &'a ServiceDecl {
        ctx.items
            .iter()
            .find_map(|i| match i {
                CommonsItem::Service(s) if s.name.name == name => Some(s),
                _ => None,
            })
            .unwrap_or_else(|| panic!("service {name} not found"))
    }

    // -- Fixture 1: examples/rate-limiter's `GET /check/:client`, reproduced
    // -- self-contained (not read from `examples/` — see `setup_project`).
    // -- Capability (Clock) + Agent (Limiter) + a return-gating `if` whose
    // -- branches call nothing lifeline-worthy — the regression fixture for
    // -- the corrected AltBlock rule (see the plan's "Corrected extractor
    // -- rule" note): the issue's own worked example renders this block.
    const RATELIMIT_SRC: &str = r#"context ratelimit

consumes bynk { Clock }

type ClientId = String where NonEmpty

type RateView = {
  allowed:   Bool,
  remaining: Int,
  resetAt:   Int,
}

agent Limiter {
  key client: ClientId

  store count: Cell[Int]

  on call hit(now: Int) -> Effect[RateView] {
    let _ <- count.update((c) => c + 1)
    RateView { allowed: count < 10, remaining: 10 - count, resetAt: now }
  }
}

service api from http {
  on GET("/check/:client") (client: ClientId) -> Effect[HttpResult[RateView]] by Visitor given Clock {
    let now  <- Clock.now()
    let view <- Limiter(client).hit(now.toEpochMillis())
    if view.allowed {
      Ok(view)
    } else {
      TooManyRequests("rate limit exceeded")
    }
  }
}
"#;

    #[test]
    fn rate_limiter_get_check_client_classifies_capability_and_agent_and_gates_the_return() {
        let root = setup_project("ratelimit", &[("ratelimit.bynk", RATELIMIT_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag
            .sequence_info
            .get("ratelimit")
            .expect("sequence_info entry for ratelimit");

        let ctx = parse_context(RATELIMIT_SRC);
        let svc = find_service(&ctx, "api");
        let handler = &svc.handlers[0];

        let model = sequence_model(
            handler,
            HandlerOwner::Service("api"),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(info),
        );

        // The handler's `by Visitor` principal is the leftmost participant and
        // originates the request; the entry box drops to the bare owner name
        // (`api`) since the route now rides on the inbound message.
        let kinds: Vec<(ParticipantKind, &str)> = model
            .participants
            .iter()
            .map(|p| (p.kind, p.name.as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (ParticipantKind::Actor, "Visitor"),
                (ParticipantKind::Entry, "api"),
                (ParticipantKind::Capability, "Clock"),
                (ParticipantKind::Agent, "Limiter"),
            ]
        );
        let actor_id = model.participants[0].id;

        // The initial inbound request: Visitor -> api, labelled by the route.
        let req = &model.messages[0];
        assert_eq!(req.kind, MessageKind::Call);
        assert_eq!((req.from, req.to), (actor_id, ENTRY_ID));
        assert_eq!(req.label, "GET /check/:client");

        // now() + reply, hit(...) + reply, then a reply-to-actor per branch.
        assert_eq!(
            model.messages.len(),
            7,
            "request + Clock Call/Return + Limiter Call/Return + a reply-to-actor per branch"
        );

        assert_eq!(model.blocks.len(), 1);
        assert_eq!(model.blocks[0].kind, AltKind::If);
        assert_eq!(model.blocks[0].branches.len(), 2);
        // With an actor, each branch carries no *note* (`reply` is None) — its
        // outcome is instead a `Return` message back to the actor, which the
        // `then`/`else` branches own via their `message_ids`.
        let labels: Vec<&str> = model.blocks[0]
            .branches
            .iter()
            .map(|b| b.label.as_str())
            .collect();
        assert_eq!(labels, vec!["view.allowed", "otherwise"]);
        assert!(
            model.blocks[0].branches.iter().all(|b| b.reply.is_none()),
            "with an actor the outcome is a message, not a note"
        );
        let branch_replies: Vec<(MessageKind, u32, u32, &str)> = model.blocks[0]
            .branches
            .iter()
            .flat_map(|b| &b.message_ids)
            .map(|&i| {
                let m = &model.messages[i];
                (m.kind, m.from, m.to, m.label.as_str())
            })
            .collect();
        assert_eq!(
            branch_replies,
            vec![
                (MessageKind::Return, ENTRY_ID, actor_id, "Ok(view)"),
                (
                    MessageKind::Return,
                    ENTRY_ID,
                    actor_id,
                    "TooManyRequests(\"rate limit exceeded\")",
                ),
            ],
            "each branch replies its outcome to the actor"
        );
    }

    // -- Fixture 2: a consumed-context call — boundary-stop (Decision C).
    const PLATFORM_SRC: &str = r#"context platform

service Pinger {
  on call(n: Int) -> Effect[Int] {
    n
  }
}
"#;
    const CONSUMER_SRC: &str = r#"context consumer

consumes platform

service api {
  on call(n: Int) -> Effect[Int] {
    let v <- platform.Pinger(n)
    v
  }
}
"#;

    #[test]
    fn cross_context_call_is_boundary_stop() {
        let root = setup_project(
            "crossctx",
            &[
                ("platform.bynk", PLATFORM_SRC),
                ("consumer.bynk", CONSUMER_SRC),
            ],
        );
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag
            .sequence_info
            .get("consumer")
            .expect("sequence_info entry for consumer");

        let ctx = parse_context(CONSUMER_SRC);
        let svc = find_service(&ctx, "api");
        let handler = &svc.handlers[0];
        let model = sequence_model(
            handler,
            HandlerOwner::Service("api"),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(info),
        );

        assert_eq!(model.participants.len(), 2, "Entry + the consumed context");
        assert_eq!(model.participants[1].kind, ParticipantKind::Context);
        assert_eq!(model.participants[1].name, "platform");
        assert_eq!(
            model.messages.len(),
            2,
            "one Call + one Return — the consumed service's own body is never walked"
        );
        assert_eq!(model.messages[0].kind, MessageKind::Call);
        assert_eq!(model.messages[1].kind, MessageKind::Return);
    }

    // -- Fixtures 3-5: fire-and-forget send, a degenerate (local-only)
    // -- handler, and 3-level-nested `if` past the depth budget.
    const MISC_SRC: &str = r#"context misc

consumes bynk { Clock, Logger }

fn double(x: Int) -> Int {
  x * 2
}

service fireService {
  on call(n: Int) -> Effect[()] given Logger {
    do Logger.info("hi").detach()
    Effect.pure(())
  }
}

service localService {
  on call(n: Int) -> Effect[Int] {
    double(n)
  }
}

service nestedService {
  on call(n: Int) -> Effect[Int] given Clock {
    let now <- Clock.now()
    if n > 0 {
      if n > 10 {
        if n > 100 {
          now.toEpochMillis()
        } else {
          1
        }
      } else {
        2
      }
    } else {
      3
    }
  }
}
"#;

    fn misc_info(diag: &crate::ProjectDiagnostics) -> bynk_check::analysis::ContextSequenceInfo {
        diag.sequence_info
            .get("misc")
            .cloned()
            .expect("sequence_info entry for misc")
    }

    /// #3437: `do e.detach()` is the asynchronous arrow.
    #[test]
    fn fire_and_forget_send_has_no_paired_return() {
        let root = setup_project("misc-send", &[("misc.bynk", MISC_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = misc_info(&diag);

        let ctx = parse_context(MISC_SRC);
        let svc = find_service(&ctx, "fireService");
        let handler = &svc.handlers[0];
        let model = sequence_model(
            handler,
            HandlerOwner::Service("fireService"),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(&info),
        );

        assert_eq!(model.participants.len(), 2);
        assert_eq!(model.participants[1].kind, ParticipantKind::Capability);
        assert_eq!(model.participants[1].name, "Logger");
        assert_eq!(model.messages.len(), 1, "a Send has no paired Return");
        assert_eq!(model.messages[0].kind, MessageKind::Send);
    }

    #[test]
    fn degenerate_handler_with_only_local_calls_has_no_lifelines() {
        let root = setup_project("misc-local", &[("misc.bynk", MISC_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = misc_info(&diag);

        let ctx = parse_context(MISC_SRC);
        let svc = find_service(&ctx, "localService");
        let handler = &svc.handlers[0];
        let model = sequence_model(
            handler,
            HandlerOwner::Service("localService"),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(&info),
        );

        assert_eq!(model.participants.len(), 1);
        assert_eq!(model.participants[0].kind, ParticipantKind::Entry);
        assert!(model.messages.is_empty());
        assert!(model.blocks.is_empty());
    }

    #[test]
    fn nested_if_is_walked_in_full_with_depths() {
        let root = setup_project("misc-nested", &[("misc.bynk", MISC_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = misc_info(&diag);

        let ctx = parse_context(MISC_SRC);
        let svc = find_service(&ctx, "nestedService");
        let handler = &svc.handlers[0];
        let model = sequence_model(
            handler,
            HandlerOwner::Service("nestedService"),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(&info),
        );

        // Model-diagrams slice 3 (ADR 0858): all three levels are real blocks
        // — the old presentation cut at depth 2 is gone, and each block says
        // how deep it is so the client can fold by depth.
        let kinds: Vec<(AltKind, u32)> = model.blocks.iter().map(|b| (b.kind, b.depth)).collect();
        assert_eq!(
            kinds,
            vec![(AltKind::If, 0), (AltKind::If, 1), (AltKind::If, 2)]
        );
        // Regression: each nested block must record which branch of its
        // parent it sits under, not just the parent id — both the middle
        // and innermost `if` are nested in their parent's *first* ("then")
        // branch, and a renderer needs that even when the branch itself
        // carries no messages of its own (only the nested block does).
        assert_eq!(model.blocks[0].parent, None);
        assert_eq!(model.blocks[0].parent_branch, None);
        assert_eq!(model.blocks[1].parent, Some(0));
        assert_eq!(model.blocks[1].parent_branch, Some(0));
        assert_eq!(model.blocks[2].parent, Some(1));
        assert_eq!(model.blocks[2].parent_branch, Some(0));
    }

    /// A handler whose body is `depth` nested `if`s around one value.
    fn deeply_nested_src(depth: usize) -> String {
        let mut body = String::from("n");
        for i in (0..depth).rev() {
            body = format!("if n > {i} {{ {body} }} else {{ 0 }}");
        }
        format!(
            "context deep\n\nservice api {{\n  on call(n: Int) -> Effect[Int] {{\n    {body}\n  }}\n}}\n"
        )
    }

    #[test]
    fn nesting_past_the_safety_cap_collapses() {
        let src = deeply_nested_src(MAX_BLOCK_DEPTH as usize + 2);
        let ctx = parse_context(&src);
        let svc = find_service(&ctx, "api");
        let model = sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service("api"),
            &[],
            None,
            None,
        );
        let ifs = model
            .blocks
            .iter()
            .filter(|b| b.kind == AltKind::If)
            .count();
        assert_eq!(
            ifs, MAX_BLOCK_DEPTH as usize,
            "walked in full up to the cap"
        );
        let collapsed: Vec<&AltBlock> = model
            .blocks
            .iter()
            .filter(|b| b.kind == AltKind::Collapsed)
            .collect();
        assert_eq!(collapsed.len(), 1, "one marker for everything past the cap");
        assert_eq!(collapsed[0].depth, MAX_BLOCK_DEPTH);
        assert!(collapsed[0].branches.is_empty());
    }

    // -- Fixture 6 (#861 review): a service declares a service-level `given`
    // -- default (v0.155) and the handler omits its own `given`, inheriting it.
    // -- The classifier walks a freshly-parsed AST that never ran
    // -- `inject_service_defaults`, so it must apply the fallback itself — or
    // -- the Clock capability lifeline is silently dropped.
    const SERVICE_GIVEN_SRC: &str = r#"context svcgiven

consumes bynk { Clock }

service api from http by Visitor given Clock {
  on GET("/now") () -> Effect[HttpResult[Int]] {
    let now <- Clock.now()
    Ok(now.toEpochMillis())
  }
}
"#;

    #[test]
    fn service_level_given_default_is_inherited_by_a_handler_without_its_own() {
        let root = setup_project("svcgiven", &[("svcgiven.bynk", SERVICE_GIVEN_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag
            .sequence_info
            .get("svcgiven")
            .expect("sequence_info entry for svcgiven");

        let ctx = parse_context(SERVICE_GIVEN_SRC);
        let svc = find_service(&ctx, "api");
        let handler = &svc.handlers[0];
        // Precondition: the freshly-parsed handler carries no `given` of its
        // own — it relies entirely on the service-level default.
        assert!(
            handler.given.is_empty(),
            "fixture handler must omit its own `given`"
        );
        assert_eq!(svc.default_given.len(), 1, "service-level `given Clock`");
        assert!(
            handler.by_clause.is_none() && svc.default_by.is_some(),
            "fixture handler must inherit the service-level `by Visitor`"
        );

        let model = sequence_model(
            handler,
            HandlerOwner::Service("api"),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(info),
        );

        let kinds: Vec<(ParticipantKind, &str)> = model
            .participants
            .iter()
            .map(|p| (p.kind, p.name.as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                // Both service-level defaults are inherited: `by Visitor` (the
                // actor) and `given Clock` (the capability lifeline).
                (ParticipantKind::Actor, "Visitor"),
                (ParticipantKind::Entry, "api"),
                (ParticipantKind::Capability, "Clock"),
            ],
            "Clock must classify via the inherited `given`, and Visitor via the \
             inherited `by` — with only `handler.given`/`handler.by_clause` both \
             would be dropped"
        );

        // A non-branching handler tail still replies to the actor: the last
        // message is the `Ok(...)` return, entry -> Visitor.
        let actor_id = model.participants[0].id;
        let last = model.messages.last().expect("at least one message");
        assert_eq!(last.kind, MessageKind::Return);
        assert_eq!((last.from, last.to), (ENTRY_ID, actor_id));
        assert_eq!(last.label, "Ok(now.toEpochMillis())");
    }

    // -- Fixture 7 (issue): branch outcomes + else-less-if shape. An else-less
    // -- `if` renders as an `opt` (one branch, not an empty second branch), and
    // -- a `match` captures each arm's yielded value as its reply — the content
    // -- that keeps a return-gating block from rendering as an empty box.
    const OUTCOME_SRC: &str = r#"context outcome

consumes bynk { Logger }

service guardSvc {
  on call(flag: Bool) -> Effect[()] given Logger {
    if flag {
      do Logger.info("hi").detach()
    }
  }
}

service routeSvc {
  on call(x: Int) -> Effect[Int] {
    match x {
      0 => 100
      _ => x
    }
  }
}
"#;

    #[test]
    fn else_less_if_is_a_single_branch_opt_and_match_arms_capture_replies() {
        // `info` is `None` here: this fixture references only a capability
        // (`given Logger`) and control flow — no agent or cross-context call —
        // so classification needs no project table, and this stays a pure
        // parse-only test (the full project wouldn't type-check anyway).
        let ctx = parse_context(OUTCOME_SRC);
        let guard_svc = find_service(&ctx, "guardSvc");
        let route_svc = find_service(&ctx, "routeSvc");

        // `guard`: an else-less `if` — one branch (an `opt`), labelled by its
        // condition. Its `then` carries the Send but its tail is unit, so it
        // has no reply of its own.
        let guard = &guard_svc.handlers[0];
        let gm = sequence_model(
            guard,
            HandlerOwner::Service("guardSvc"),
            &guard_svc.default_given,
            guard_svc.default_by.as_ref(),
            None,
        );
        assert_eq!(gm.blocks.len(), 1);
        assert_eq!(gm.blocks[0].kind, AltKind::If);
        assert_eq!(
            gm.blocks[0].branches.len(),
            1,
            "an else-less `if` renders as an `opt`, not an `alt` with an empty second branch"
        );
        assert_eq!(gm.blocks[0].branches[0].label, "flag");
        assert_eq!(
            gm.blocks[0].branches[0].reply, None,
            "a unit tail has no reply"
        );
        assert_eq!(
            gm.blocks[0].branches[0].message_ids.len(),
            1,
            "the `detach` Send"
        );

        // `route`: a `match` whose arms yield distinct values — each captured
        // as that branch's reply.
        let route = &route_svc.handlers[0];
        let rm = sequence_model(
            route,
            HandlerOwner::Service("routeSvc"),
            &route_svc.default_given,
            route_svc.default_by.as_ref(),
            None,
        );
        assert_eq!(rm.blocks.len(), 1);
        assert_eq!(rm.blocks[0].kind, AltKind::Match);
        let replies: Vec<Option<&str>> = rm.blocks[0]
            .branches
            .iter()
            .map(|b| b.reply.as_deref())
            .collect();
        assert_eq!(replies, vec![Some("100"), Some("x")]);
    }

    // -- #3584: each branch carries the source extent of its arm.
    const SPAN_SRC: &str = r#"context spans

service spanSvc {
  on call(x: Int) -> Effect[Int] {
    if x > 0 {
      1
    } else {
      2
    }
  }

  on call(y: Int) -> Effect[Int] {
    match y {
      0 => 100
      n if n > 5 => {
        n
      }
      _ => {}
    }
  }

  on call(z: Bool) -> Effect[()] {
    if z {
      ()
    }
  }

  on call(a: Bool, b: Bool) -> Effect[Int] {
    if a {
      1
    } else if b {
      2
    } else {
      3
    }
  }
}
"#;

    fn branch_texts(src: &str, handler: usize) -> Vec<String> {
        let ctx = parse_context(src);
        let svc = find_service(&ctx, "spanSvc");
        let model = sequence_model(
            &svc.handlers[handler],
            HandlerOwner::Service("spanSvc"),
            &svc.default_given,
            svc.default_by.as_ref(),
            None,
        );
        model.blocks[0]
            .branches
            .iter()
            .map(|b| src[b.span.start..b.span.end].to_string())
            .collect()
    }

    #[test]
    fn if_else_branches_span_their_arms() {
        let t = branch_texts(SPAN_SRC, 0);
        assert_eq!(t.len(), 2);
        assert!(
            t[0].starts_with("if x > 0 {") && t[0].ends_with('}'),
            "{t:?}"
        );
        assert!(t[0].contains('1') && !t[0].contains("else"), "{t:?}");
        assert!(t[1].starts_with('{') && t[1].contains('2'), "{t:?}");
    }

    #[test]
    fn else_if_branch_spans_the_rest_of_the_chain() {
        // #3599: the outer `else` branch reuses the inner `if`'s span, so it
        // starts at the inner `if` keyword and covers the rest of the chain.
        let ctx = parse_context(SPAN_SRC);
        let svc = find_service(&ctx, "spanSvc");
        let model = sequence_model(
            &svc.handlers[3],
            HandlerOwner::Service("spanSvc"),
            &svc.default_given,
            svc.default_by.as_ref(),
            None,
        );
        let text = |b: &Branch| SPAN_SRC[b.span.start..b.span.end].to_string();
        let outer = &model.blocks[0];
        assert_eq!(outer.branches.len(), 2);
        assert!(
            text(&outer.branches[0]).starts_with("if a {")
                && !text(&outer.branches[0]).contains("else"),
            "{:?}",
            text(&outer.branches[0])
        );
        let else_text = text(&outer.branches[1]);
        assert!(
            else_text.starts_with("if b {") && else_text.ends_with('}'),
            "{else_text:?}"
        );
        assert!(
            else_text.contains("else") && else_text.contains('3'),
            "{else_text:?}"
        );
        // The nested `if` is its own block, whose branches sit inside that range.
        assert_eq!(model.blocks.len(), 2);
        let inner = &model.blocks[1];
        assert_eq!(inner.parent, Some(outer.id));
        assert_eq!(inner.parent_branch, Some(1));
        let inner_texts: Vec<String> = inner.branches.iter().map(text).collect();
        assert_eq!(inner_texts.len(), 2);
        assert!(
            inner_texts[0].starts_with("if b {") && !inner_texts[0].contains("else"),
            "{inner_texts:?}"
        );
        assert!(
            inner_texts[1].starts_with('{') && inner_texts[1].contains('3'),
            "{inner_texts:?}"
        );
        for b in &inner.branches {
            let o = &outer.branches[1];
            assert!(b.span.start >= o.span.start && b.span.end <= o.span.end);
        }
    }

    #[test]
    fn match_arms_span_pattern_through_body() {
        let t = branch_texts(SPAN_SRC, 1);
        assert_eq!(t.len(), 3);
        assert_eq!(t[0], "0 => 100");
        assert!(
            t[1].starts_with("n if n > 5 => {") && t[1].ends_with('}'),
            "{t:?}"
        );
        // An empty arm still has a span, covering its pattern.
        assert_eq!(t[2], "_ => {}");
    }

    #[test]
    fn else_less_if_has_one_branch_spanning_the_then_arm() {
        let t = branch_texts(SPAN_SRC, 2);
        assert_eq!(t.len(), 1, "no synthesised else branch is emitted");
        assert!(t[0].starts_with("if z {") && t[0].ends_with('}'), "{t:?}");
    }

    // -- #2194: an agent's *own* handler — state writes as notes.
    const ORDER_SRC: &str = r#"context orders

type OrderStatus = enum { Pending, Placed, Cancelled }
type OrderError  = enum { AlreadyPlaced, AlreadyCancelled }

agent Counter {
  key id: String

  store total: Cell[Int]

  on call bump() -> Effect[Int] {
    total := total + 1
    total
  }
}

agent Order {
  key id: String

  store status: Cell[OrderStatus] = Pending
  store items:  Map[String, Int]
  store tally:  Cell[Int]

  on call place() -> Effect[Result[(), OrderError]] {
    match status {
      Pending => {
        status := Placed
        Ok(())
      }
      Placed    => Err(AlreadyPlaced)
      Cancelled => Err(AlreadyCancelled)
    }
  }

  on call add(sku: String, qty: Int) -> Effect[Bool] {
    let n <- Counter(sku).bump()
    let _ <- items.put(sku, qty + n)
    let _ <- tally.update((t) => t + qty)
    let known <- items.contains(sku)
    known
  }

  on call bumpTally(n: Int) -> Effect[()] {
    tally.update((t) => t + n)
  }

  on call putIfSome(k: String, found: Option[Int]) -> Effect[()] {
    match found {
      Some(v) => items.put(k, v),
      None    => Effect.pure(()),
    }
  }
}
"#;

    fn find_agent<'a>(ctx: &'a Context, name: &str) -> &'a AgentDecl {
        ctx.items
            .iter()
            .find_map(|i| match i {
                CommonsItem::Agent(a) if a.name.name == name => Some(a),
                _ => None,
            })
            .unwrap_or_else(|| panic!("agent {name} not found"))
    }

    fn agent_model(test_name: &str, handler_src: &str, agent: &str, method: &str) -> SequenceModel {
        let root = setup_project(test_name, &[("orders.bynk", ORDER_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag
            .sequence_info
            .get("orders")
            .expect("sequence_info for orders");
        let ctx = parse_context(handler_src);
        let a = find_agent(&ctx, agent);
        let h = a
            .handlers
            .iter()
            .find(|h| h.method_name.as_ref().is_some_and(|m| m.name == method))
            .expect("handler");
        sequence_model(h, HandlerOwner::Agent(agent), &[], None, Some(info))
    }

    fn writes(model: &SequenceModel) -> Vec<(&str, Option<u32>)> {
        model
            .messages
            .iter()
            .filter(|m| m.kind == MessageKind::StateWrite)
            .map(|m| (m.label.as_str(), m.block))
            .collect()
    }

    #[test]
    fn an_assignment_in_an_agent_handler_is_a_state_write_inside_its_branch() {
        let model = agent_model("assign", ORDER_SRC, "Order", "place");
        assert_eq!(writes(&model), [("status := Placed", Some(0))]);
        let w = &model.messages[0];
        assert_eq!((w.from, w.to), (ENTRY_ID, ENTRY_ID));
        // The write is a member of the `Pending` branch, ahead of its reply.
        let pending = &model.blocks[0].branches[0];
        assert_eq!(pending.label, "Pending");
        assert_eq!(pending.message_ids, [0]);
        assert_eq!(pending.reply.as_deref(), Some("Ok(())"));
        // The refusing branches write nothing.
        assert!(model.blocks[0].branches[1].message_ids.is_empty());
    }

    #[test]
    fn mutating_store_ops_are_state_writes_in_order_and_reads_are_not() {
        let model = agent_model("storeops", ORDER_SRC, "Order", "add");
        let kinds: Vec<(MessageKind, &str)> = model
            .messages
            .iter()
            .map(|m| (m.kind, m.label.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                (MessageKind::Call, "bump()"),
                (MessageKind::Return, ""),
                (MessageKind::StateWrite, "items.put(sku, …)"),
                (MessageKind::StateWrite, "tally.update(…)"),
            ],
            "the agent call keeps its lifeline; `contains` is a read and shows nothing"
        );
    }

    #[test]
    fn an_assignment_in_another_agent_is_still_a_write_of_its_own() {
        let model = agent_model("counter", ORDER_SRC, "Counter", "bump");
        assert_eq!(writes(&model), [("total := total + 1", None)]);
    }

    #[test]
    fn a_store_field_shadowed_by_a_parameter_or_let_is_not_a_store_op() {
        // Parsed only — the store fields come from ORDER_SRC's checked `Order`.
        let shadowing = r#"context orders
agent Order {
  key id: String
  store items: Map[String, Int]
  on call byParam(items: List[Int]) -> Effect[()] {
    let _ <- items.put("a", 1)
    ()
  }
  on call byLet() -> Effect[()] {
    let tally = Thing()
    let _ <- tally.update((t) => t)
    let _ <- items.remove("a")
    ()
  }
}
"#;
        assert!(writes(&agent_model("shadow-param", shadowing, "Order", "byParam")).is_empty());
        assert_eq!(
            writes(&agent_model("shadow-let", shadowing, "Order", "byLet")),
            [("items.remove(\"a\")", None)],
            "only the unshadowed field's write is a note"
        );
    }

    #[test]
    fn a_long_right_hand_side_is_truncated() {
        assert_eq!(truncate("short"), "short");
        let long = "a".repeat(40);
        let t = truncate(&long);
        assert_eq!(t.chars().count(), WRITE_LABEL_MAX);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn a_service_handler_emits_no_state_writes() {
        let root = setup_project("svc-nowrites", &[("ratelimit.bynk", RATELIMIT_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag.sequence_info.get("ratelimit").expect("info");
        let ctx = parse_context(RATELIMIT_SRC);
        let svc = find_service(&ctx, "api");
        let model = sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service("api"),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(info),
        );
        assert!(writes(&model).is_empty());
    }

    #[test]
    fn the_rate_limiters_own_hit_handler_shows_its_cell_update() {
        let root = setup_project("limiter-hit", &[("ratelimit.bynk", RATELIMIT_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag.sequence_info.get("ratelimit").expect("info");
        let ctx = parse_context(RATELIMIT_SRC);
        let a = find_agent(&ctx, "Limiter");
        let model = sequence_model(
            &a.handlers[0],
            HandlerOwner::Agent("Limiter"),
            &[],
            None,
            Some(info),
        );
        assert_eq!(writes(&model), [("count.update(…)", None)]);
    }

    #[test]
    fn a_store_write_in_tail_position_is_a_note_and_not_also_a_reply() {
        // `Wallet.topUp`'s shape: the write is the handler's last expression.
        let model = agent_model("tail-write", ORDER_SRC, "Order", "bumpTally");
        assert_eq!(writes(&model), [("tally.update(…)", None)]);
        assert_eq!(model.messages.len(), 1, "no reply duplicating the write");
    }

    #[test]
    fn a_store_write_as_an_expression_match_arm_is_a_note_in_that_arm() {
        // `Ledger.open`'s shape: `Ok(acct) => balances.put(acct, n)`.
        let model = agent_model("arm-write", ORDER_SRC, "Order", "putIfSome");
        assert_eq!(writes(&model), [("items.put(k, …)", Some(0))]);
        let arms = &model.blocks[0].branches;
        assert_eq!(arms[0].message_ids, [0]);
        assert_eq!(
            arms[0].reply, None,
            "the write is the arm's note, not its reply"
        );
        assert!(arms[1].message_ids.is_empty());
        assert_eq!(arms[1].reply.as_deref(), Some("Effect.pure(())"));
    }

    #[test]
    fn an_assignment_to_a_name_that_is_not_a_store_field_is_not_labelled() {
        // Parsed only: a file with errors can carry a `:=` the checker refuses.
        let src = r#"context orders
agent Order {
  key id: String
  store items: Map[String, Int]
  on call bad() -> Effect[()] {
    nope := 1
    ()
  }
}
"#;
        assert!(writes(&agent_model("bad-assign", src, "Order", "bad")).is_empty());
    }

    // -- Model-diagrams slice 3: `?` as `break`, triggers, agent keys, callees.

    const QUESTION_SRC: &str = r#"context q

service web from http by Visitor {
  on GET("/links/:code") (code: String) -> Effect[HttpResult[String]] {
    let stored = lookup(code)
    let raw = stored?
    Ok(raw)
  }
}

service calls {
  on call(n: Int) -> Effect[Int] {
    let v = parse(n)?
    v
  }
}
"#;

    #[test]
    fn a_question_mark_is_a_break_that_returns_early_to_the_principal() {
        let ctx = parse_context(QUESTION_SRC);
        let svc = find_service(&ctx, "web");
        let model = sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service("web"),
            &svc.default_given,
            svc.default_by.as_ref(),
            None,
        );
        assert_eq!(model.blocks.len(), 1);
        let brk = &model.blocks[0];
        assert_eq!((brk.kind, brk.depth, brk.parent), (AltKind::Break, 0, None));
        assert_eq!(brk.branches.len(), 1);
        assert_eq!(brk.branches[0].label, "stored?");
        // With a principal the early return is a `Return` to the actor, inside
        // the block, and not also a note.
        assert_eq!(brk.branches[0].reply, None);
        let early: Vec<&Message> = brk.branches[0]
            .message_ids
            .iter()
            .map(|&i| &model.messages[i])
            .collect();
        assert_eq!(early.len(), 1);
        assert_eq!(early[0].kind, MessageKind::Return);
        assert_eq!(early[0].label, EARLY_RETURN);
        assert_eq!(early[0].block, Some(0));
        // The walk carries on after the `?`: the handler's own reply follows.
        let last = model.messages.last().expect("a final reply");
        assert_eq!(
            (last.kind, last.label.as_str(), last.block),
            (MessageKind::Return, "Ok(raw)", None)
        );
    }

    #[test]
    fn a_question_mark_without_a_principal_replies_with_a_note() {
        let ctx = parse_context(QUESTION_SRC);
        let svc = find_service(&ctx, "calls");
        let model = sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service("calls"),
            &[],
            None,
            None,
        );
        assert_eq!(model.blocks.len(), 1);
        assert_eq!(model.blocks[0].kind, AltKind::Break);
        assert_eq!(model.blocks[0].branches[0].label, "parse(n)?");
        assert_eq!(
            model.blocks[0].branches[0].reply.as_deref(),
            Some(EARLY_RETURN)
        );
        assert!(model.blocks[0].branches[0].message_ids.is_empty());
    }

    #[test]
    fn the_model_names_its_trigger() {
        let ctx = parse_context(QUESTION_SRC);
        let web = find_service(&ctx, "web");
        let model = sequence_model(
            &web.handlers[0],
            HandlerOwner::Service("web"),
            &web.default_given,
            web.default_by.as_ref(),
            None,
        );
        assert_eq!(
            model.trigger,
            Trigger {
                kind: TriggerKind::Request,
                label: "GET /links/:code".to_string()
            }
        );
        let calls = find_service(&ctx, "calls");
        let model = sequence_model(
            &calls.handlers[0],
            HandlerOwner::Service("calls"),
            &[],
            None,
            None,
        );
        assert_eq!(
            model.trigger,
            Trigger {
                kind: TriggerKind::Call,
                label: "call".to_string()
            }
        );
    }

    #[test]
    fn an_agent_call_carries_its_key_and_names_its_callee() {
        let root = setup_project("ratelimit-callee", &[("ratelimit.bynk", RATELIMIT_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag.sequence_info.get("ratelimit").expect("sequence_info");
        let ctx = parse_context(RATELIMIT_SRC);
        let svc = find_service(&ctx, "api");
        let model = sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service("api"),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(info),
        );
        let limiter = model
            .participants
            .iter()
            .find(|p| p.kind == ParticipantKind::Agent)
            .expect("the agent lifeline");
        assert_eq!(limiter.key.as_deref(), Some("client"));
        let hit = model
            .messages
            .iter()
            .find(|m| m.kind == MessageKind::Call && m.to == limiter.id)
            .expect("the agent call");
        assert_eq!(
            hit.callee,
            Some(Callee {
                unit: None,
                owner: "Limiter".to_string(),
                method: Some("hit".to_string())
            })
        );
        // A capability op is not a boundary call: no callee.
        let now = model
            .messages
            .iter()
            .find(|m| m.kind == MessageKind::Call && m.label.starts_with("now"))
            .expect("the Clock call");
        assert_eq!(now.callee, None);
        // Returns never name a callee.
        assert!(
            model
                .messages
                .iter()
                .filter(|m| m.kind == MessageKind::Return)
                .all(|m| m.callee.is_none())
        );
    }

    #[test]
    fn an_agent_called_with_different_keys_has_mixed_keys() {
        const SRC: &str = r#"context mixed

agent Book {
  key channel: String

  store count: Cell[Int]

  on call add() -> Effect[Int] {
    1
  }
}

service api {
  on call(a: String, b: String) -> Effect[Int] {
    let x <- Book(a).add()
    let y <- Book(b).add()
    x
  }
}
"#;
        let root = setup_project("mixed-keys", &[("mixed.bynk", SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag.sequence_info.get("mixed").expect("sequence_info");
        let ctx = parse_context(SRC);
        let svc = find_service(&ctx, "api");
        let model = sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service("api"),
            &[],
            None,
            Some(info),
        );
        let book = model
            .participants
            .iter()
            .find(|p| p.kind == ParticipantKind::Agent)
            .expect("the agent lifeline");
        assert_eq!(book.key.as_deref(), Some(MIXED_KEYS));
    }

    #[test]
    fn a_cross_context_call_names_the_consumed_service() {
        let root = setup_project(
            "crossctx-callee",
            &[
                ("platform.bynk", PLATFORM_SRC),
                ("consumer.bynk", CONSUMER_SRC),
            ],
        );
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag.sequence_info.get("consumer").expect("sequence_info");
        let ctx = parse_context(CONSUMER_SRC);
        let svc = find_service(&ctx, "api");
        let model = sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service("api"),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(info),
        );
        assert_eq!(
            model.messages[0].callee,
            Some(Callee {
                unit: Some("platform".to_string()),
                owner: "Pinger".to_string(),
                method: None
            })
        );
    }

    // -- Review follow-ups (#3651): `?` inside a branch, a boundary call as a
    // -- `?` operand, and a `?` past the depth cap.

    const QUESTION_EDGES_SRC: &str = r#"context qe

agent Limiter {
  key client: String

  store count: Cell[Int]

  on call hit(n: Int) -> Effect[Result[Int, String]] {
    Ok(n)
  }
}

service api {
  on call(c: String, n: Int) -> Effect[Int] {
    if n > 0 {
      let v = parse(n)?
      v
    } else {
      0
    }
  }

  on call(c: String, n: Int) -> Effect[Int] {
    let x <- Limiter(c).hit(n)?
    x
  }
}
"#;

    #[test]
    fn a_question_mark_inside_a_branch_nests_under_it() {
        let ctx = parse_context(QUESTION_EDGES_SRC);
        let svc = find_service(&ctx, "api");
        let model = sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service("api"),
            &[],
            None,
            None,
        );
        let kinds: Vec<(AltKind, Option<u32>, Option<u32>, u32)> = model
            .blocks
            .iter()
            .map(|b| (b.kind, b.parent, b.parent_branch, b.depth))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (AltKind::If, None, None, 0),
                (AltKind::Break, Some(0), Some(0), 1)
            ]
        );
    }

    #[test]
    fn a_boundary_call_under_a_question_mark_comes_before_its_break() {
        let root = setup_project("question-edges", &[("qe.bynk", QUESTION_EDGES_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag.sequence_info.get("qe").expect("sequence_info");
        let ctx = parse_context(QUESTION_EDGES_SRC);
        let svc = find_service(&ctx, "api");
        let model = sequence_model(
            &svc.handlers[1],
            HandlerOwner::Service("api"),
            &[],
            None,
            Some(info),
        );
        assert_eq!(model.messages[0].kind, MessageKind::Call);
        assert_eq!(
            model.messages[0].block, None,
            "the call is evaluated before the `?`"
        );
        assert_eq!(
            model.messages[0].callee,
            Some(Callee {
                unit: None,
                owner: "Limiter".to_string(),
                method: Some("hit".to_string())
            })
        );
        assert_eq!(model.messages[1].kind, MessageKind::Return);
        assert_eq!(model.blocks.len(), 1);
        assert_eq!(model.blocks[0].kind, AltKind::Break);
        assert_eq!(model.blocks[0].branches[0].label, "Limiter(c).hit(n)?");
    }

    #[test]
    fn a_question_mark_past_the_cap_collapses() {
        let mut body = String::from("let v = parse(n)?\n v");
        for i in (0..MAX_BLOCK_DEPTH as usize).rev() {
            body = format!("if n > {i} {{ {body} }} else {{ 0 }}");
        }
        let src = format!(
            "context deepq\n\nservice api {{\n  on call(n: Int) -> Effect[Int] {{\n    {body}\n  }}\n}}\n"
        );
        let ctx = parse_context(&src);
        let svc = find_service(&ctx, "api");
        let model = sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service("api"),
            &[],
            None,
            None,
        );
        assert!(
            model.blocks.iter().all(|b| b.kind != AltKind::Break),
            "no break past the cap"
        );
        let last = model.blocks.last().expect("a marker");
        assert_eq!(
            (last.kind, last.depth),
            (AltKind::Collapsed, MAX_BLOCK_DEPTH)
        );
    }

    // -- #3791: calls inside an effectful traversal's closure run once per element.
    const LOOPS_SRC: &str = r#"context loops

consumes bynk { Clock, Logger }

fn notify(n: Int) -> Effect[()] {
  Effect.pure(())
}

service each {
  on call(ns: List[Int]) -> Effect[()] given Logger {
    do Logger.info("start")
    do ns.forEach((n) => Logger.info("item"))
    do Logger.info("done")
    Effect.pure(())
  }
}

service folded {
  on call(ns: List[Int]) -> Effect[Int] given Clock {
    let total <- ns.foldEff(0, (acc, n) => {
      let at <- Clock.now()
      Effect.pure(acc + n)
    })
    total
  }
}

service mapped {
  on call(names: List[String]) -> Effect[List[Instant]] given Clock {
    let stamped <- names.traverse((name) => Clock.now())
    stamped
  }
}

service nested {
  on call(rows: List[List[Int]]) -> Effect[()] given Logger {
    do rows.forEach((row) => row.forEach((n) => Logger.info("cell")))
    Effect.pure(())
  }
}

service byName {
  on call(ns: List[Int]) -> Effect[()] {
    do ns.forEach(notify)
    Effect.pure(())
  }
}

fn parse(n: Int) -> Result[Int, String] {
  Ok(n)
}

service tried {
  on call(ns: List[Int]) -> Effect[Result[List[Instant], String]] by Visitor given Clock {
    let out <- ns.traverseTry((n) => {
      let v = parse(n)?
      let at <- Clock.now()
      Effect.pure(Ok(at))
    })
    out
  }
}

service branchy {
  on call(ns: List[Int]) -> Effect[()] given Logger {
    do ns.forEach((n) => if n > 0 { Logger.info("pos") } else { Logger.info("neg") })
    do ns.forEach((n) => match n {
      0 => Logger.info("zero"),
      _ => Logger.info("other"),
    })
    Effect.pure(())
  }
}
"#;

    fn loops_model(test: &str, service: &str) -> SequenceModel {
        let root = setup_project(test, &[("loops.bynk", LOOPS_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag
            .sequence_info
            .get("loops")
            .cloned()
            .expect("sequence_info entry for loops");
        let ctx = parse_context(LOOPS_SRC);
        let svc = find_service(&ctx, service);
        sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service(service),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(&info),
        )
    }

    fn calls(model: &SequenceModel) -> Vec<&Message> {
        model
            .messages
            .iter()
            .filter(|m| m.kind == MessageKind::Call)
            .collect()
    }

    /// A call inside `forEach` is marked, inside a `loop` block; a call beside it is not.
    #[test]
    fn a_call_in_a_for_each_closure_is_repeated_inside_a_loop_block() {
        let model = loops_model("loops-each", "each");
        let calls = calls(&model);
        assert_eq!(calls.len(), 3, "start, the one in the closure, done");
        assert!(calls[0].repeated.is_none() && calls[0].block.is_none());
        assert!(calls[2].repeated.is_none() && calls[2].block.is_none());
        let repeated = calls[1].repeated.as_ref().expect("marked");
        assert_eq!(repeated.kind, RepeatKind::Loop);
        assert_eq!(repeated.over, "ns");
        // The traversal call, not just the closure.
        let text = LOOPS_SRC;
        assert!(
            text[repeated.span.start..repeated.span.end].starts_with("ns.forEach("),
            "{:?}",
            &text[repeated.span.start..repeated.span.end]
        );
        let block = &model.blocks[calls[1].block.expect("in a block") as usize];
        assert_eq!(block.kind, AltKind::Loop);
        assert_eq!(block.branches.len(), 1);
        assert_eq!(block.branches[0].label, "each of ns");
        // The call and its return are both in the loop.
        assert_eq!(block.branches[0].message_ids.len(), 2);
        assert!(
            model.messages[block.branches[0].message_ids[1]]
                .repeated
                .is_some(),
            "the return is repeated too"
        );
    }

    /// `foldEff` is a fold, its block body's `<-` calls are walked, and the label says so.
    #[test]
    fn a_call_in_a_fold_eff_step_is_a_fold() {
        let model = loops_model("loops-fold", "folded");
        let call = calls(&model)[0].clone();
        let repeated = call.repeated.as_ref().expect("marked");
        assert_eq!(repeated.kind, RepeatKind::Fold);
        assert_eq!(repeated.over, "ns");
        let block = &model.blocks[call.block.expect("in a block") as usize];
        assert_eq!(block.kind, AltKind::Loop);
        assert_eq!(block.branches[0].label, "fold over ns");
    }

    /// `traverse` is a map, and an expression body is the awaited effect.
    #[test]
    fn a_call_in_a_traverse_closure_is_a_map() {
        let model = loops_model("loops-map", "mapped");
        let call = calls(&model)[0].clone();
        assert_eq!(
            call.repeated.as_ref().expect("marked").kind,
            RepeatKind::Map
        );
        assert_eq!(call.repeated.as_ref().unwrap().over, "names");
    }

    /// Traversals nest: the innermost marks the call, and its block sits in the outer's.
    #[test]
    fn nested_traversals_nest_their_loop_blocks_and_the_innermost_marks() {
        let model = loops_model("loops-nested", "nested");
        let call = calls(&model)[0].clone();
        assert_eq!(call.repeated.as_ref().expect("marked").over, "row");
        assert_eq!(model.blocks.len(), 2);
        assert!(model.blocks.iter().all(|b| b.kind == AltKind::Loop));
        let inner = &model.blocks[call.block.unwrap() as usize];
        assert_eq!(inner.depth, 1);
        let outer = &model.blocks[inner.parent.expect("nested") as usize];
        assert_eq!(outer.depth, 0);
        assert_eq!(outer.branches[0].label, "each of rows");
        assert_eq!(inner.parent_branch, Some(0));
    }

    /// A traversal given a function by name has no closure to see: no block, no marker.
    #[test]
    fn a_traversal_given_a_function_by_name_is_not_a_loop() {
        let model = loops_model("loops-byname", "byName");
        assert!(model.blocks.is_empty());
        assert!(model.messages.iter().all(|m| m.repeated.is_none()));
    }

    /// The spellings the walk matches are the kernel's own: every effectful traversal of a `List`
    /// or `Query` is one of them, so a new operation cannot be missed silently.
    #[test]
    fn every_effectful_list_traversal_is_a_known_repetition() {
        use bynk_check::kernel_op::ListOp;
        let effectful = [
            ListOp::FoldEff,
            ListOp::ForEach,
            ListOp::ParForEach,
            ListOp::ParForEachWith,
            ListOp::Traverse,
            ListOp::TraverseAll,
            ListOp::TraverseTry,
            ListOp::ParTraverse,
            ListOp::ParTraverseAll,
            ListOp::ParTraverseTry,
            ListOp::ParTraverseWith,
            ListOp::ParTraverseAllWith,
            ListOp::ParTraverseTryWith,
        ];
        for op in effectful {
            assert!(
                ListOp::from_name(op.name()).is_some() && traversal_kind(op.name()).is_some(),
                "{}",
                op.name()
            );
        }
        // And nothing else a `List` or `Query` has takes an effectful closure: the signature says
        // so (the closure is in the parameters, so a `Query.fold` that only returns an `Effect`
        // over a pure step does not count).
        let takes_effect = |signature: &str| {
            let params = signature
                .rsplit_once(") -> ")
                .map_or(signature, |(params, _)| params);
            params.contains("-> Effect[")
        };
        let methods = ListOp::TABLE.iter().map(|m| ("List", m)).chain(
            bynk_check::kernel_op::QueryOp::TABLE
                .iter()
                .map(|m| ("Query", m)),
        );
        for (receiver, m) in methods {
            assert_eq!(
                takes_effect(m.signature),
                traversal_kind(m.name).is_some(),
                "{receiver}.{}: {}",
                m.name,
                m.signature
            );
        }
    }

    /// A `?` in a traversal closure returns from the closure, not the handler: it is not drawn
    /// as the handler's early return to its caller, and the calls around it are still marked.
    #[test]
    fn a_question_mark_in_a_traversal_closure_is_not_the_handlers_early_return() {
        let model = loops_model("loops-question", "tried");
        assert!(
            model.blocks.iter().all(|b| b.kind == AltKind::Loop),
            "{:?}",
            model.blocks.iter().map(|b| b.kind).collect::<Vec<_>>()
        );
        assert!(
            model.messages.iter().all(|m| m.label != EARLY_RETURN),
            "no early-return reply to the actor"
        );
        let call = calls(&model)
            .into_iter()
            .find(|m| m.label.contains("now"))
            .expect("Clock.now");
        assert_eq!(
            call.repeated.as_ref().expect("marked").kind,
            RepeatKind::Map
        );
    }

    /// The tails of the `if` and `match` branches that make up a closure's value are awaited too,
    /// so the calls in them are in the model, each inside its branch block inside the loop.
    #[test]
    fn calls_in_an_if_or_match_in_a_closure_are_walked_inside_the_loop() {
        let model = loops_model("loops-branchy", "branchy");
        let calls = calls(&model);
        assert_eq!(
            calls.len(),
            4,
            "{:?}",
            calls.iter().map(|m| &m.label).collect::<Vec<_>>()
        );
        for call in &calls {
            assert_eq!(
                call.repeated.as_ref().expect("marked").kind,
                RepeatKind::Loop
            );
            let branch = &model.blocks[call.block.expect("in a block") as usize];
            assert!(
                matches!(branch.kind, AltKind::If | AltKind::Match),
                "{:?}",
                branch.kind
            );
            let outer = &model.blocks[branch.parent.expect("nested in the loop") as usize];
            assert_eq!(outer.kind, AltKind::Loop);
        }
    }

    /// A traversal as an agent handler's last expression (no `do`) is walked, and a store write
    /// in its closure is a state write repeated per element.
    #[test]
    fn a_tail_traversal_and_a_store_write_in_its_closure_are_repeated() {
        const BULK_SRC: &str = r#"context bulk

type Order = { id: String, total: Int }

agent Orders {
  key shopId: String
  store orders: Map[String, Order]

  on call bulkAdd(items: List[Order]) -> Effect[()] {
    items.forEach((o: Order) => orders.put(o.id, o))
  }
}
"#;
        let root = setup_project("bulk", &[("bulk.bynk", BULK_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag.sequence_info.get("bulk").expect("sequence_info");
        let ctx = parse_context(BULK_SRC);
        let a = find_agent(&ctx, "Orders");
        let model = sequence_model(
            &a.handlers[0],
            HandlerOwner::Agent("Orders"),
            &[],
            None,
            Some(info),
        );
        let write = model
            .messages
            .iter()
            .find(|m| m.kind == MessageKind::StateWrite)
            .expect("the put is a state write");
        let repeated = write.repeated.as_ref().expect("marked");
        assert_eq!(
            (repeated.kind, repeated.over.as_str()),
            (RepeatKind::Loop, "items")
        );
        assert_eq!(
            model.blocks[write.block.unwrap() as usize].kind,
            AltKind::Loop
        );
    }

    // -- #4768: calls inside helper functions. Reuses the capability-parameter fixtures'
    // -- shapes (#3959): a commons helper whose `Store: Kv` is the caller's `Sessions`.
    const HELPER_TOML: &str = "[project]\nname = \"helpers\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n\n[unstable]\nallow = [\"bynk.given.parameters\"]\n";

    const CACHE_SRC: &str = r#"commons lib.cache

consumes bynk { Logger }
consumes bynk.cloudflare { Kv }

fn remember(key: String, value: String) -> Effect[String] given Store: Kv, Logger {
  let hit <- Store.get(key)
  match hit {
    Some(text) => Effect.pure(text),
    None => {
      let _ <- Store.put(key, value)
      let _ <- Logger.info("stored \(key)")
      Effect.pure(value)
    },
  }
}
"#;

    const CHAIN_SRC: &str = r#"commons lib.chain

consumes bynk.cloudflare { Kv }

fn bottom(key: String) -> Effect[Int] given Inner: Kv {
  let _ <- Inner.put(key, "seen")
  Effect.pure(1)
}

fn middle(key: String) -> Effect[Int] given Mid: Kv {
  bottom(key, given Inner = Mid)
}

fn top(key: String) -> Effect[Int] given Store: Kv {
  middle(key, given Mid = Store)
}

fn swap(n: Int) -> Effect[Bool] given A: Kv, B: Kv {
  if n <= 0 {
    let v <- A.get("k")
    Effect.pure(v.isSome())
  } else {
    swap(n - 1, given A = B, B = A)
  }
}

fn evict(key: String) -> Effect[()] given Inner: Kv {
  Inner.delete(key)
}

fn evictAll(keys: List[String]) -> Effect[()] given Store: Kv {
  keys.forEach((k) => evict(k, given Inner = Store))
}
"#;

    const SHOP_SRC: &str = r#"context shop

uses lib.cache
uses lib.chain
consumes bynk { Logger }
consumes bynk.cloudflare { Kv }

capability Sessions = Kv

capability Archive = Kv

service api {
  on call(key: String) -> Effect[String] by Caller given Sessions, Logger {
    remember(key, "fresh", given Store = Sessions)
  }
}

service deep {
  on call(key: String) -> Effect[Int] by Caller given Sessions {
    top(key, given Store = Sessions)
  }
}

service swapper {
  on call(n: Int) -> Effect[Bool] by Caller given Sessions, Archive {
    let _ <- Sessions.put("k", "x")
    swap(n, given A = Sessions, B = Archive)
  }
}

service cleaner {
  on call(keys: List[String]) -> Effect[()] by Caller given Sessions {
    evictAll(keys, given Store = Sessions)
  }
}
"#;

    fn shop_model(test: &str, service: &str) -> SequenceModel {
        let root = setup_project(
            test,
            &[
                ("bynk.toml", HELPER_TOML),
                ("src/lib/cache.bynk", CACHE_SRC),
                ("src/lib/chain.bynk", CHAIN_SRC),
                ("src/shop.bynk", SHOP_SRC),
            ],
        );
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag
            .sequence_info
            .get("shop")
            .cloned()
            .expect("sequence_info entry for shop");
        let ctx = parse_context(SHOP_SRC);
        let svc = find_service(&ctx, service);
        sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service(service),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(&info),
        )
    }

    fn lifeline_calls(model: &SequenceModel) -> Vec<(String, String)> {
        model
            .messages
            .iter()
            .filter(|m| m.kind == MessageKind::Call && m.head.is_some())
            .map(|m| {
                let to = &model.participants[model
                    .participants
                    .iter()
                    .position(|p| p.id == m.to)
                    .unwrap()];
                (to.name.clone(), m.label.clone())
            })
            .collect()
    }

    /// A call to a commons helper is walked into: its calls are in a frame naming it, in its own
    /// file, and its capability parameter is the caller's capability.
    #[test]
    fn a_commons_helpers_calls_are_drawn_in_a_frame_with_the_callers_capability() {
        let model = shop_model("helpers-direct", "api");
        let frames: Vec<_> = model
            .blocks
            .iter()
            .filter(|b| b.kind == AltKind::Call)
            .collect();
        assert_eq!(frames.len(), 1);
        let helper = frames[0].helper.as_ref().expect("names the helper");
        assert_eq!(
            (helper.name.as_str(), helper.unit.as_str()),
            ("remember", "lib.cache")
        );
        assert_eq!(helper.file, PathBuf::from("src/lib/cache.bynk"));
        assert_eq!(frames[0].branches[0].label, "remember(key, \"fresh\")");
        // `Store` is `Sessions`; `Logger` is the shared capability: the lifelines are the caller's.
        let calls = lifeline_calls(&model);
        let names: Vec<&str> = calls.iter().map(|(to, _)| to.as_str()).collect();
        assert_eq!(names, ["Sessions", "Sessions", "Logger"], "{calls:?}");
        assert!(model.participants.iter().all(|p| p.name != "Store"));
        // Each message is in the helper's file, inside a branch of the helper's `match`.
        for m in model
            .messages
            .iter()
            .filter(|m| m.head.is_some() && m.kind != MessageKind::Return)
        {
            if m.label.starts_with("get(")
                || m.label.starts_with("put(")
                || m.label.starts_with("info(")
            {
                assert_eq!(
                    m.file.as_deref(),
                    Some(std::path::Path::new("src/lib/cache.bynk")),
                    "{}",
                    m.label
                );
            }
        }
        // The participant sits at the call in the handler's file, not in the helper's.
        let sessions = model
            .participants
            .iter()
            .find(|p| p.name == "Sessions")
            .unwrap();
        assert_eq!(sessions.span, Some(frames[0].span));
    }

    /// Helpers calling helpers nest their frames, and a capability parameter is forwarded
    /// through each to the caller's own.
    #[test]
    fn nested_helpers_nest_their_frames_and_forward_the_capability() {
        let model = shop_model("helpers-nested", "deep");
        let names: Vec<&str> = model
            .blocks
            .iter()
            .filter_map(|b| b.helper.as_ref().map(|h| h.name.as_str()))
            .collect();
        assert_eq!(names, ["top", "middle", "bottom"]);
        assert_eq!(model.blocks[1].parent, Some(0));
        assert_eq!(model.blocks[2].parent, Some(1));
        assert_eq!(
            model.blocks.iter().map(|b| b.depth).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert_eq!(
            lifeline_calls(&model),
            [("Sessions".to_string(), "put(key, \"seen\")".to_string())]
        );
        // Nothing is repeated.
        assert!(model.messages.iter().all(|m| m.repeated.is_none()));
    }

    /// A helper that calls itself is entered once and its calls are marked recursion; the
    /// swapped bindings on the way round are not followed.
    #[test]
    fn a_self_recursive_helper_is_entered_once_and_its_calls_are_marked_recursion() {
        let model = shop_model("helpers-recursion", "swapper");
        let frames: Vec<_> = model
            .blocks
            .iter()
            .filter(|b| b.kind == AltKind::Call)
            .collect();
        assert_eq!(frames.len(), 1, "entered once");
        let marked: Vec<_> = model
            .messages
            .iter()
            .filter(|m| m.repeated.is_some())
            .collect();
        assert!(!marked.is_empty());
        for m in &marked {
            let r = m.repeated.as_ref().unwrap();
            assert_eq!((r.kind, r.over.as_str()), (RepeatKind::Recursion, "swap"));
            // The re-entering call is the helper's own, in its own file.
            assert_eq!(
                r.file.as_deref(),
                Some(std::path::Path::new("src/lib/chain.bynk"))
            );
        }
        // The handler's own call before it is not marked.
        let first = &model.messages[model
            .messages
            .iter()
            .position(|m| m.label.starts_with("put("))
            .unwrap()];
        assert!(first.repeated.is_none());
        // `A` is the caller's `Sessions` on the first level.
        assert!(
            lifeline_calls(&model).contains(&("Sessions".to_string(), "get(\"k\")".to_string()))
        );
    }

    /// A helper in a traversal closure: the loop and the frame nest, and the call in it is
    /// repeated by the traversal.
    #[test]
    fn a_helper_in_a_traversal_closure_nests_inside_the_loop() {
        let model = shop_model("helpers-loop", "cleaner");
        let kinds: Vec<AltKind> = model.blocks.iter().map(|b| b.kind).collect();
        assert_eq!(kinds, [AltKind::Call, AltKind::Loop, AltKind::Call]);
        assert_eq!(model.blocks[1].parent, Some(0));
        assert_eq!(model.blocks[2].parent, Some(1));
        assert_eq!(model.blocks[2].helper.as_ref().unwrap().name, "evict");
        let call = model
            .messages
            .iter()
            .find(|m| m.label.starts_with("delete("))
            .expect("the delete");
        assert_eq!(call.block, Some(2));
        let r = call.repeated.as_ref().expect("repeated by the forEach");
        assert_eq!((r.kind, r.over.as_str()), (RepeatKind::Loop, "keys"));
        assert_eq!(
            r.file.as_deref(),
            Some(std::path::Path::new("src/lib/chain.bynk"))
        );
    }

    const LOCAL_SRC: &str = r#"context local

consumes bynk { Logger }

fn ping(n: Int) -> Effect[()] given Logger {
  do Logger.info("ping")
  if n > 0 { pong(n - 1) } else { Effect.pure(()) }
}

fn pong(n: Int) -> Effect[()] given Logger {
  do Logger.info("pong")
  if n > 0 { ping(n - 1) } else { Effect.pure(()) }
}

fn chain0() -> Effect[()] given Logger { Logger.info("leaf") }
fn chain1() -> Effect[()] given Logger { chain0() }
fn chain2() -> Effect[()] given Logger { chain1() }
fn chain3() -> Effect[()] given Logger { chain2() }
fn chain4() -> Effect[()] given Logger { chain3() }
fn chain5() -> Effect[()] given Logger { chain4() }
fn chain6() -> Effect[()] given Logger { chain5() }
fn chain7() -> Effect[()] given Logger { chain6() }
fn chain8() -> Effect[()] given Logger { chain7() }
fn chain9() -> Effect[()] given Logger { chain8() }

service mutual {
  on call(n: Int) -> Effect[()] given Logger {
    do Logger.info("start")
    ping(n)
  }
}

service capped {
  on call() -> Effect[()] given Logger {
    chain9()
  }
}

service shadowed {
  on call(n: Int) -> Effect[()] given Logger {
    let ping = (k: Int) => Logger.info("closure")
    do ping(n)
    Effect.pure(())
  }
}

fn pick(n: Int) -> Effect[Int] {
  if n > 0 { Effect.pure(1) } else { Effect.pure(0) }
}

service purebranch {
  on call(n: Int) -> Effect[Int] {
    let x <- pick(n)
    Effect.pure(x)
  }
}

fn fan5() -> Effect[()] given Logger { Logger.info("leaf") }
fn fan4() -> Effect[()] given Logger {
  do fan5()
  do fan5()
  do fan5()
  do fan5()
  do fan5()
  fan5()
}
fn fan3() -> Effect[()] given Logger {
  do fan4()
  do fan4()
  do fan4()
  do fan4()
  do fan4()
  fan4()
}
fn fan2() -> Effect[()] given Logger {
  do fan3()
  do fan3()
  do fan3()
  do fan3()
  do fan3()
  fan3()
}
fn fan1() -> Effect[()] given Logger {
  do fan2()
  do fan2()
  do fan2()
  do fan2()
  do fan2()
  fan2()
}
fn fan0() -> Effect[()] given Logger {
  do fan1()
  do fan1()
  do fan1()
  do fan1()
  do fan1()
  fan1()
}

service fanout {
  on call() -> Effect[()] given Logger {
    fan0()
  }
}
"#;

    fn local_model(test: &str, service: &str) -> SequenceModel {
        let root = setup_project(test, &[("local.bynk", LOCAL_SRC)]);
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag
            .sequence_info
            .get("local")
            .cloned()
            .expect("sequence_info entry for local");
        let ctx = parse_context(LOCAL_SRC);
        let svc = find_service(&ctx, service);
        sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service(service),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(&info),
        )
    }

    /// Mutual recursion: `ping` and `pong` each enter once; the walk stops at the re-entry of
    /// `ping`, and every call in the cycle is recursion over `ping`. A call before it is not.
    #[test]
    fn mutually_recursive_helpers_stop_at_the_re_entry() {
        let model = local_model("helpers-mutual", "mutual");
        let names: Vec<&str> = model
            .blocks
            .iter()
            .filter_map(|b| b.helper.as_ref().map(|h| h.name.as_str()))
            .collect();
        assert_eq!(names, ["ping", "pong"]);
        let infos: Vec<(&str, Option<&str>)> = model
            .messages
            .iter()
            .filter(|m| m.kind == MessageKind::Call)
            .map(|m| {
                (
                    m.label.as_str(),
                    m.repeated.as_ref().map(|r| r.over.as_str()),
                )
            })
            .collect();
        assert_eq!(
            infos,
            [
                ("info(\"start\")", None),
                ("info(\"ping\")", Some("ping")),
                ("info(\"pong\")", Some("ping")),
            ]
        );
        // A context-local helper is in the handler's own file, named as the file's own.
        assert!(
            model
                .blocks
                .iter()
                .all(|b| b.helper.as_ref().is_none_or(|h| h.unit == "local"))
        );
    }

    /// Past the depth cap the walk stops, and a collapsed block names the helper it did not enter.
    #[test]
    fn helpers_past_the_depth_cap_are_not_entered() {
        let model = local_model("helpers-cap", "capped");
        let frames = model
            .blocks
            .iter()
            .filter(|b| b.kind == AltKind::Call)
            .count();
        assert_eq!(
            frames, MAX_HELPER_DEPTH,
            "chain9 down to chain2 are entered"
        );
        let capped = model
            .blocks
            .iter()
            .find(|b| b.kind == AltKind::Collapsed)
            .expect("the first helper past the cap");
        assert_eq!(capped.helper.as_ref().unwrap().name, "chain1");
        assert!(capped.branches.is_empty());
        assert!(
            model.messages.iter().all(|m| m.label != "info(\"leaf\")"),
            "chain0's call is below the cap"
        );
    }

    /// A local that is named like a helper is the local, not a call to the helper: the closure
    /// bound to `ping` is called, and the helper `ping` is not walked.
    #[test]
    fn a_local_binding_that_shadows_a_helper_is_not_a_call() {
        let model = local_model("helpers-shadow", "shadowed");
        assert!(model.blocks.iter().all(|b| b.kind != AltKind::Call));
        assert!(
            model.messages.iter().all(|m| m.label != "info(\"ping\")"),
            "the helper's own call is not drawn"
        );
    }

    /// A pure helper draws no frame, even when its body branches.
    #[test]
    fn a_pure_helper_that_branches_draws_no_frame() {
        let model = local_model("helpers-pure", "purebranch");
        assert!(
            model.blocks.is_empty(),
            "{:?}",
            model.blocks.iter().map(|b| b.kind).collect::<Vec<_>>()
        );
        assert!(model.messages.is_empty());
    }

    /// Helpers that each call the next six times would be 6^5 frames; the walk holds
    /// `MAX_HELPER_FRAMES` and a collapsed block names the helper it stopped at.
    #[test]
    fn a_fan_out_of_helpers_is_bounded_by_the_frame_budget() {
        let model = local_model("helpers-fanout", "fanout");
        let frames = model
            .blocks
            .iter()
            .filter(|b| b.kind == AltKind::Call)
            .count();
        assert_eq!(frames, MAX_HELPER_FRAMES);
        assert!(
            model
                .blocks
                .iter()
                .any(|b| b.kind == AltKind::Collapsed && b.helper.is_some()),
            "the calls past the budget are named"
        );
        assert!(model.messages.len() < 2000, "{}", model.messages.len());
    }

    const SPELLINGS_SRC: &str = r#"context spell

uses lib.cache as C
uses lib.chain { top as climb }
consumes bynk { Logger }
consumes bynk.cloudflare { Kv }

capability Sessions = Kv

service aliased {
  on call(key: String) -> Effect[String] by Caller given Sessions, Logger {
    C.remember(key, "fresh", given Store = Sessions)
  }
}

service renamed {
  on call(key: String) -> Effect[Int] by Caller given Sessions {
    climb(key, given Store = Sessions)
  }
}

service dotted {
  on call(key: String) -> Effect[Int] by Caller given Sessions {
    lib.chain.top(key, given Store = Sessions)
  }
}

service shadowedpath {
  on call(lib: String) -> Effect[Int] by Caller given Sessions {
    lib.chain.top(lib, given Store = Sessions)
  }
}
"#;

    /// A helper is found under the spelling the `uses` clause gives it: an alias, a renamed
    /// selection, or the commons' own path.
    #[test]
    fn helpers_are_found_under_the_spelling_a_uses_clause_gives_them() {
        let root = setup_project(
            "helpers-spellings",
            &[
                ("bynk.toml", HELPER_TOML),
                ("src/lib/cache.bynk", CACHE_SRC),
                ("src/lib/chain.bynk", CHAIN_SRC),
                ("src/spell.bynk", SPELLINGS_SRC),
            ],
        );
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag
            .sequence_info
            .get("spell")
            .cloned()
            .expect("sequence_info");
        let ctx = parse_context(SPELLINGS_SRC);
        let helper_of = |service: &str| {
            let svc = find_service(&ctx, service);
            let model = sequence_model(
                &svc.handlers[0],
                HandlerOwner::Service(service),
                &svc.default_given,
                svc.default_by.as_ref(),
                Some(&info),
            );
            model
                .blocks
                .iter()
                .find_map(|b| b.helper.as_ref().map(|h| h.name.clone()))
        };
        assert_eq!(helper_of("aliased").as_deref(), Some("remember"));
        assert_eq!(helper_of("renamed").as_deref(), Some("top"));
        assert_eq!(helper_of("dotted").as_deref(), Some("top"));
        // A parameter named like the path's first segment is the parameter.
        assert_eq!(helper_of("shadowedpath"), None);
    }

    // ---- #5540: calls made through an `Effect` method, and `par`.

    const CONCURRENCY_TOML: &str =
        "[project]\nname = \"concurrency\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n";

    const CONCURRENCY_SRC: &str = r#"context shop.product

consumes bynk

capability Stock {
  fn level(sku: Int) -> Effect[Int]
}

capability Prices {
  fn get(region: String, sku: Int) -> Effect[Int]
}

capability Couriers {
  fn estimate(sku: Int) -> Effect[Int]
}

provides Stock = FixedStock {
  fn level(sku: Int) -> Effect[Int] { sku }
}

provides Prices = FixedPrices {
  fn get(region: String, sku: Int) -> Effect[Int] { sku }
}

provides Couriers = FixedCouriers {
  fn estimate(sku: Int) -> Effect[Int] { sku }
}

const EstimateBudget: Duration = 2.seconds

fn fastestPrice(sku: Int) -> Effect[Int] given Prices {
  Prices.get("east", sku).race(Prices.get("west", sku))
}

fn deliveryNote(sku: Int) -> Effect[String] given Couriers {
  let r <- Couriers.estimate(sku).within(EstimateBudget)
  Effect.pure("estimated")
}

service page {
  on call(sku: Int) -> Effect[String] by Caller given Stock, Prices, Couriers {
    par {
      let stock <- Stock.level(sku)
      let price <- fastestPrice(sku)
      let delivery <- deliveryNote(sku)
    }
    Effect.pure("done")
  }
}
"#;

    fn concurrency_model(test: &str) -> SequenceModel {
        let root = setup_project(
            test,
            &[
                ("bynk.toml", CONCURRENCY_TOML),
                ("src/shop/product.bynk", CONCURRENCY_SRC),
            ],
        );
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag
            .sequence_info
            .get("shop.product")
            .cloned()
            .expect("sequence_info entry for shop.product");
        let ctx = parse_context(CONCURRENCY_SRC);
        let svc = find_service(&ctx, "page");
        sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service("page"),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(&info),
        )
    }

    /// The calls inside `.race(…)` and `.within(…)` are the handler's: both capabilities are
    /// lifelines, and each helper is a frame holding its calls.
    #[test]
    fn calls_through_an_effect_method_are_drawn() {
        let model = concurrency_model("concurrency-calls");
        let names: Vec<&str> = model.participants.iter().map(|p| p.name.as_str()).collect();
        for want in ["Stock", "Prices", "Couriers"] {
            assert!(names.contains(&want), "{want} in {names:?}");
        }
        assert_eq!(
            lifeline_calls(&model),
            [
                ("Stock".to_string(), "level(sku)".to_string()),
                ("Prices".to_string(), "get(\"east\", sku)".to_string()),
                ("Prices".to_string(), "get(\"west\", sku)".to_string()),
                ("Couriers".to_string(), "estimate(sku)".to_string()),
            ],
            "{names:?}"
        );
        let frames: Vec<&str> = model
            .blocks
            .iter()
            .filter(|b| b.kind == AltKind::Call)
            .filter_map(|b| b.helper.as_ref().map(|h| h.name.as_str()))
            .collect();
        assert_eq!(frames, ["fastestPrice", "deliveryNote"]);
    }

    #[test]
    fn par_and_race_are_drawn_as_blocks_with_a_branch_each() {
        let model = concurrency_model("concurrency-blocks");
        let labels = |kind: AltKind| -> Vec<Vec<String>> {
            model
                .blocks
                .iter()
                .filter(|b| b.kind == kind)
                .map(|b| b.branches.iter().map(|br| br.label.clone()).collect())
                .collect()
        };
        assert_eq!(
            labels(AltKind::Par),
            [[
                "let stock <- Stock.level(sku)".to_string(),
                "let price <- fastestPrice(sku)".to_string(),
                "let delivery <- deliveryNote(sku)".to_string(),
            ]]
        );
        assert_eq!(
            labels(AltKind::Race),
            [[
                "Prices.get(\"east\", sku)".to_string(),
                "Prices.get(\"west\", sku)".to_string()
            ]]
        );
        let race = model
            .blocks
            .iter()
            .find(|b| b.kind == AltKind::Race)
            .unwrap();
        for branch in &race.branches {
            assert_eq!(branch.message_ids.len(), 2, "call and return: {branch:?}");
        }
        // The race sits inside the `fastestPrice` call frame, which sits in a `par` branch.
        let call = &model.blocks[race.parent.unwrap() as usize];
        assert_eq!(call.kind, AltKind::Call);
        assert_eq!(
            model.blocks[call.parent.unwrap() as usize].kind,
            AltKind::Par
        );
    }

    // -- #5681: the call shapes the walk used to leave out.

    const BILLING_SRC: &str = r#"context ops.billing

exports capability { Ledger }

capability Ledger {
  fn post(amount: Int) -> Effect[Int]
}

provides Ledger = MemoryLedger {
  fn post(amount: Int) -> Effect[Int] {
    amount
  }
}

service refund {
  on call(amount: Int) -> Effect[Int] by Caller {
    amount
  }
}
"#;

    const GATE_SRC: &str = r#"context gate

consumes bynk { CallOutcome, CallFailure }
consumes ops.billing

agent Limiter {
  key client: String

  store hits: Cell[Int]

  on call hit(n: Int) -> Effect[Int] {
    do hits.update((h) => h + n)
    n
  }
}

agent Audit {
  key client: String

  store seen: Cell[Int]

  on call hit(n: Int) -> Effect[Int] {
    n
  }
}

service viaVariable {
  on call(client: String) -> Effect[Int] by Caller {
    let limiter = Limiter(client)
    let again = limiter
    let _ <- limiter.hit(1)
    let n <- again.hit(2)
    n
  }
}

service shadowed {
  on call(client: String, n: Int) -> Effect[Int] by Caller {
    let gate = Limiter(client)
    let _ <- if n > 0 {
      let gate = Audit(client)
      gate.hit(1)
    } else {
      Effect.pure(n)
    }
    let _ <- gate.hit(2)
    n
  }
}

service viaOutcome {
  on call(client: String) -> Effect[Int] by Caller {
    let limiter = Limiter(client)
    let a <- Limiter(client).hit.outcome(1)
    let b <- limiter.hit.outcome(2)
    let c <- ops.billing.refund.outcome(3)
    0
  }
}

service viaTail {
  on call(client: String, n: Int) -> Effect[Int] by Caller {
    if n > 0 {
      Limiter(client).hit(1)
    } else {
      ops.billing.refund(2)
    }
  }
}

service viaPath given ops.billing.Ledger {
  on call(n: Int) -> Effect[Int] by Caller {
    let a <- ops.billing.refund(n)
    let b <- ops.billing.Ledger.post(n)
    a
  }
}
"#;

    fn gate_model(test_name: &str, service: &str) -> SequenceModel {
        let root = setup_project(
            test_name,
            &[("ops/billing.bynk", BILLING_SRC), ("gate.bynk", GATE_SRC)],
        );
        let diag = crate::testkit::diagnose_project(&root);
        let info = diag.sequence_info.get("gate").expect("sequence_info");
        let ctx = parse_context(GATE_SRC);
        let svc = find_service(&ctx, service);
        sequence_model(
            &svc.handlers[0],
            HandlerOwner::Service(service),
            &svc.default_given,
            svc.default_by.as_ref(),
            Some(info),
        )
    }

    /// Each call as `target.head`, with the first argument's parameter name: a call whose
    /// callee's signature is found has one.
    fn call_heads(model: &SequenceModel) -> Vec<(String, Option<String>)> {
        model
            .messages
            .iter()
            .filter(|m| m.kind == MessageKind::Call && m.to != ENTRY_ID)
            .map(|m| {
                let to = model.participants.iter().find(|p| p.id == m.to).unwrap();
                let param = m.args.as_ref().and_then(|a| a[0].param.clone());
                (
                    format!("{}.{}", to.name, m.head.as_deref().unwrap_or_default()),
                    param,
                )
            })
            .collect()
    }

    fn heads(model: &SequenceModel) -> Vec<String> {
        call_heads(model).into_iter().map(|(h, _)| h).collect()
    }

    /// The fixture's own promise: the shapes below are ones the compiler accepts.
    #[test]
    fn the_gate_fixture_checks() {
        let root = setup_project(
            "gate-checks",
            &[("ops/billing.bynk", BILLING_SRC), ("gate.bynk", GATE_SRC)],
        );
        let diag = crate::testkit::diagnose_project(&root);
        let errors: Vec<_> = diag
            .files
            .iter()
            .flat_map(|f| &f.diagnostics)
            .filter(|e| e.severity == bynk_syntax::error::Severity::Error)
            .map(|e| format!("{}: {}", e.error.category, e.error.message))
            .collect();
        assert!(errors.is_empty(), "{errors:#?}");
    }

    #[test]
    fn an_agent_call_through_a_variable_is_drawn() {
        let model = gate_model("gate-variable", "viaVariable");
        assert_eq!(
            call_heads(&model),
            [
                ("Limiter.hit".to_string(), Some("n".to_string())),
                ("Limiter.hit".to_string(), Some("n".to_string())),
            ]
        );
        let limiter = model
            .participants
            .iter()
            .find(|p| p.kind == ParticipantKind::Agent)
            .expect("the agent lifeline");
        assert_eq!(limiter.key.as_deref(), Some("client"));
        assert_eq!(
            model.messages[1].callee,
            Some(Callee {
                unit: None,
                owner: "Limiter".to_string(),
                method: Some("hit".to_string())
            })
        );
    }

    #[test]
    fn an_inner_binding_shadows_an_agent_variable_for_its_own_block() {
        let model = gate_model("gate-shadow", "shadowed");
        assert_eq!(heads(&model), ["Audit.hit", "Limiter.hit"]);
    }

    #[test]
    fn an_outcome_call_is_the_call_it_wraps() {
        let model = gate_model("gate-outcome", "viaOutcome");
        assert_eq!(
            call_heads(&model),
            [
                ("Limiter.hit.outcome".to_string(), Some("n".to_string())),
                ("Limiter.hit.outcome".to_string(), Some("n".to_string())),
                (
                    "ops.billing.refund.outcome".to_string(),
                    Some("amount".to_string())
                ),
            ]
        );
        let callees: Vec<_> = model
            .messages
            .iter()
            .filter_map(|m| m.callee.clone())
            .map(|c| (c.owner, c.method))
            .collect();
        assert_eq!(
            callees,
            [
                ("Limiter".to_string(), Some("hit".to_string())),
                ("Limiter".to_string(), Some("hit".to_string())),
                ("refund".to_string(), None),
            ]
        );
    }

    #[test]
    fn a_call_as_the_handlers_last_expression_is_drawn_in_its_branch() {
        let model = gate_model("gate-tail", "viaTail");
        assert_eq!(heads(&model), ["Limiter.hit", "ops.billing.refund"]);
        let branches: Vec<usize> = model.blocks[0]
            .branches
            .iter()
            .map(|b| b.message_ids.len())
            .collect();
        assert_eq!(
            branches,
            [3, 3],
            "a call, its return and the reply in each branch"
        );
    }

    #[test]
    fn a_dotted_context_and_its_capability_are_drawn() {
        let model = gate_model("gate-path", "viaPath");
        assert_eq!(heads(&model), ["ops.billing.refund", "Ledger.post"]);
    }
}
