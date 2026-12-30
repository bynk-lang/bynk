//! #5733: an agent's timers, `design/tracks/agent-alarms.md`.
//!
//! `self.timers.<name>(<payload>)` names one timer of the instance the handler runs in, and `.after(d)`,
//! `.at(t)` and `.cancel()` act on it. The three links are one form: `self.timers` is no value, and
//! nor is a timer without its operation. A `case` runs one directly with `fire Agent(key).<name>(…)`.
//!
//! What a declaration must be (`check_timer_declarations`) is checked with the agent's other rules.

use super::calls::check_arg;
use super::*;

/// The `[unstable] allow` entry that lets an agent declare a timer. Built in: no unit exports it.
pub const GATE: &str = "bynk.agent.timers";

/// The word between `self` and a timer's name.
pub const TIMERS: &str = "timers";

/// What a scheduling expression does to the timer it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerOp {
    /// `.after(d)`: due `d` from now.
    After,
    /// `.at(t)`: due at `t`.
    At,
    /// `.cancel()`: no longer pending.
    Cancel,
}

impl TimerOp {
    /// Every operation, in the order the reference lists them.
    pub const ALL: [TimerOp; 3] = [TimerOp::After, TimerOp::At, TimerOp::Cancel];

    /// The operation's name in source.
    pub fn name(self) -> &'static str {
        match self {
            TimerOp::After => "after",
            TimerOp::At => "at",
            TimerOp::Cancel => "cancel",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|op| op.name() == name)
    }
}

/// What a `bundle` build that would be deployed refuses: an agent with timers, which nothing there wakes.
pub fn bundle_refusals(items: &[CommonsItem]) -> Vec<CompileError> {
    items
        .iter()
        .filter_map(CommonsItem::as_agent)
        .filter_map(|a| {
            let timer = a.timers().next()?;
            Some(
                CompileError::new(
                    "bynk.timer.bundle_unsupported",
                    timer.span,
                    format!(
                        "agent `{}` has a timer, and a `bundle` build doesn't run timers yet",
                        a.name.name
                    ),
                )
                .with_note(
                    "build for `--target workers`; `bynk test` runs timers for either target",
                ),
            )
        })
        .collect()
}

/// The timer `name` of `agent`.
fn timer_of<'a>(agent: &'a AgentDecl, name: &str) -> Option<&'a Handler> {
    agent
        .handlers
        .iter()
        .find(|h| h.is_timer() && h.method_name.as_ref().is_some_and(|n| n.name == name))
}

/// What `agent` declares, for a note under an unknown timer.
fn declared_timers(agent: &AgentDecl) -> String {
    let names: Vec<String> = agent
        .handlers
        .iter()
        .filter(|h| h.is_timer())
        .filter_map(|h| h.method_name.as_ref())
        .map(|n| format!("`{}`", n.name))
        .collect();
    if names.is_empty() {
        format!(
            "`{}` declares no timer; declare one with `on timer <name>(…) -> Effect[()]`",
            agent.name.name
        )
    } else {
        format!("the timers of `{}`: {}", agent.name.name, names.join(", "))
    }
}

/// Whether `e` is `self.timers`, with `self` the synthetic record of an agent: the agent's name.
fn own_timers(e: &Expr, ctx: &Ctx) -> Option<String> {
    let ExprKind::FieldAccess { receiver, field } = &e.kind else {
        return None;
    };
    if field.name != TIMERS || !matches!(&receiver.kind, ExprKind::Ident(id) if id.name == "self") {
        return None;
    }
    let own = ctx.lookup("self")?;
    match &*ctx.tys.get(own) {
        Ty::Named { name, .. } => super::expressions::self_record_agent(name).map(str::to_string),
        _ => None,
    }
}

/// The arguments of a scheduling form written where there is no `self`: an invariant, a `migrate` step, a
/// function, a service. `None` for any other call. Without this the form reads as a call of a context
/// named `self.timers`.
fn timers_without_an_agent<'a>(
    receiver: &'a Expr,
    args: &'a [Expr],
    ctx: &Ctx,
) -> Option<Vec<&'a Expr>> {
    let names_timers = |e: &Expr| {
        matches!(&e.kind, ExprKind::FieldAccess { receiver, field }
            if field.name == TIMERS && matches!(&receiver.kind, ExprKind::Ident(id) if id.name == "self"))
    };
    if ctx.lookup("self").is_some() {
        return None;
    }
    match &receiver.kind {
        _ if names_timers(receiver) => Some(args.iter().collect()),
        ExprKind::MethodCall {
            receiver: root,
            args: payload,
            ..
        } if names_timers(root) => Some(payload.iter().chain(args).collect()),
        _ => None,
    }
}

fn outside_handler(span: Span) -> CompileError {
    CompileError::new(
        "bynk.timer.schedule_outside_handler",
        span,
        "a timer can only be scheduled in an agent's `on call` or `on timer` handler",
    )
    .with_note("a schedule is stored when the handler commits; an invariant, a `transition`, a `migrate` step and a function have no commit of their own")
}

/// Type `self.timers.<name>(…).<op>(…)`. `None` when the call is no part of that form.
pub(crate) fn check_timer_call(
    receiver: &Expr,
    method: &Ident,
    args: &[Expr],
    span: Span,
    expr_id: ExprId,
    ctx: &mut Ctx,
) -> Option<Option<TyId>> {
    if let Some(payload) = timers_without_an_agent(receiver, args, ctx) {
        ctx.errors.push(outside_handler(span));
        for a in payload {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    }
    // `self.timers.<name>(…)` with nothing after it.
    if own_timers(receiver, ctx).is_some() {
        ctx.errors.push(
            CompileError::new(
                "bynk.timer.no_operation",
                span,
                format!(
                    "`self.timers.{}(…)` names a timer and does nothing with it",
                    method.name
                ),
            )
            .with_note("schedule it with `.after(<Duration>)` or `.at(<Instant>)`, or stop it with `.cancel()`"),
        );
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    }
    let ExprKind::MethodCall {
        receiver: root,
        method: timer,
        args: payload,
        ..
    } = &receiver.kind
    else {
        return None;
    };
    let agent_name = own_timers(root, ctx)?;
    let tys = ctx.tys;
    let unit = tys.intern(Ty::Unit);
    let result = Some(Some(tys.intern(Ty::Effect(unit))));

    if !ctx.in_agent_handler {
        ctx.errors.push(outside_handler(span));
    } else if !ctx.effectful {
        ctx.errors.push(CompileError::new(
            "bynk.effect.capability_in_pure_context",
            span,
            "scheduling a timer changes stored state, so it can only be done inside an effectful body (one returning `Effect[T]`)",
        ));
    }

    let agent = ctx.input.agents.get(&agent_name).cloned();
    match agent.as_ref().and_then(|a| timer_of(a, &timer.name)) {
        Some(handler) => {
            ctx.refs.record(
                timer.span,
                SymbolKind::Handler,
                &format!("{agent_name}.{}", timer.name),
            );
            check_payload(&agent_name, handler, timer, payload, ctx);
        }
        None => {
            let mut error = CompileError::new(
                "bynk.timer.unknown",
                timer.span,
                format!("agent `{agent_name}` has no timer named `{}`", timer.name),
            );
            if let Some(a) = &agent {
                error = error.with_note(declared_timers(a));
            }
            ctx.errors.push(error);
            for a in payload {
                let _ = type_of(a, None, ctx);
            }
        }
    }

    let Some(op) = TimerOp::from_name(&method.name) else {
        ctx.errors.push(
            CompileError::new(
                "bynk.types.method_not_found",
                method.span,
                format!("a timer has no operation named `{}`", method.name),
            )
            .with_note("the operations are `.after(<Duration>)`, `.at(<Instant>)` and `.cancel()`"),
        );
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return Some(None);
    };
    let (want, given) = (usize::from(op != TimerOp::Cancel), args.len());
    if want != given {
        ctx.errors.push(CompileError::new(
            "bynk.types.method_arity",
            method.span,
            format!(
                "`.{}` takes {want} argument{}, got {given}",
                op.name(),
                if want == 1 { "" } else { "s" }
            ),
        ));
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return result;
    }
    match op {
        TimerOp::After => {
            let duration = tys.intern(Ty::Base(BaseType::Duration));
            check_arg(&args[0], duration, "`.after`", ctx);
        }
        TimerOp::At => {
            let instant = tys.intern(Ty::Base(BaseType::Instant));
            check_arg(&args[0], instant, "`.at`", ctx);
        }
        TimerOp::Cancel => {}
    }
    ctx.callees.insert(
        expr_id,
        Callee::AgentTimer {
            agent: agent_name,
            timer: timer.name.clone(),
            op,
        },
    );
    result
}

/// `self.timers` read as a value, or `self.timers.<name>` without its payload.
pub(crate) fn check_timers_field(e: &Expr, ctx: &mut Ctx) -> bool {
    let bare = own_timers(e, ctx).is_some();
    let uncalled = matches!(&e.kind, ExprKind::FieldAccess { receiver, .. } if own_timers(receiver, ctx).is_some());
    if !bare && !uncalled {
        return false;
    }
    ctx.errors.push(
        CompileError::new(
            "bynk.timer.no_operation",
            e.span,
            if bare {
                "`self.timers` is not a value"
            } else {
                "a timer is named with its payload, and is not a value"
            },
        )
        .with_note("name a timer and what to do with it, as in `self.timers.expire(order).after(30.minutes)`"),
    );
    true
}

/// The payload against the timer's parameters: how many, and each one's type.
fn check_payload(agent: &str, handler: &Handler, timer: &Ident, payload: &[Expr], ctx: &mut Ctx) {
    if handler.params.len() != payload.len() {
        ctx.errors.push(CompileError::new(
            "bynk.agent.handler_arity",
            timer.span,
            format!(
                "timer `{agent}.{}` expects {} argument(s), but {} given",
                timer.name,
                handler.params.len(),
                crate::arity_text::count_given(payload.len())
            ),
        ));
        for a in payload {
            let _ = type_of(a, None, ctx);
        }
        return;
    }
    for (p, arg) in handler.params.iter().zip(payload) {
        match resolve_type_ref(&p.type_ref, &ctx.input.types, ctx.tys) {
            Some(ty) => check_arg(arg, ty, &format!("`{agent}.{}`", timer.name), ctx),
            None => {
                let _ = type_of(arg, None, ctx);
            }
        }
    }
}

/// Check one `fire <instance>.<timer>(<payload>)`.
pub(super) fn check_fire(f: &FireStmt, ctx: &mut Ctx) {
    if !ctx.in_test_body {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.fire_outside_case",
                f.keyword,
                "`fire` is only valid inside a `case` body",
            )
            .with_note(
                "`fire` runs a timer's handler for a test; in a program only the runtime runs one, when it is due",
            ),
        );
    }
    let not_an_instance = |span: Span| {
        CompileError::new(
            "bynk.test.fire_not_a_timer",
            span,
            "`fire` runs a timer of one agent instance, written `Agent(key).<timer>(…)`",
        )
        .with_note(
            "name the agent, the key and the timer, as in `fire Basket(\"b1\").expire(\"o1\")`",
        )
    };
    let ExprKind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = &f.call.kind
    else {
        ctx.errors.push(not_an_instance(f.call.span));
        let _ = type_of(&f.call, None, ctx);
        return;
    };
    // A `system` case reaches a participant's instance, `<participant>.Agent(key)`.
    if let Some(target) = super::seed::check_qualified_instance(receiver, "fire", ctx) {
        let Some(target) = target else {
            for a in args {
                let _ = type_of(a, None, ctx);
            }
            return;
        };
        check_fired_timer(&target.agent, Some(&target.types), method, args, f, ctx);
        return;
    }
    let ty = type_of(receiver, None, ctx);
    let agent = ty.and_then(|t| match &*ctx.tys.get(t) {
        Ty::Named { name, .. } => ctx.input.agents.get(name).cloned(),
        _ => None,
    });
    let Some(agent) = agent else {
        if ty.is_some() {
            ctx.errors.push(not_an_instance(receiver.span));
        }
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return;
    };
    check_fired_timer(&agent, None, method, args, f, ctx);
}

/// The timer a `fire` names, and its payload. `types` is the table that names the agent's types when it
/// is a participant's rather than the suite's own.
fn check_fired_timer(
    agent: &AgentDecl,
    types: Option<&HashMap<String, Arc<TypeDecl>>>,
    timer: &Ident,
    args: &[Expr],
    f: &FireStmt,
    ctx: &mut Ctx,
) {
    let name = &agent.name.name;
    let Some(handler) = timer_of(agent, &timer.name) else {
        let is_call = agent
            .handlers
            .iter()
            .any(|h| h.method_name.as_ref().is_some_and(|n| n.name == timer.name));
        let note = if is_call {
            format!(
                "`{}` is an `on call` handler: call it, `do {name}(key).{}(…)`",
                timer.name, timer.name
            )
        } else {
            declared_timers(agent)
        };
        ctx.errors.push(
            CompileError::new(
                "bynk.timer.unknown",
                timer.span,
                format!("agent `{name}` has no timer named `{}`", timer.name),
            )
            .with_note(note),
        );
        for a in args {
            let _ = type_of(a, None, ctx);
        }
        return;
    };
    match types {
        None => {
            ctx.refs.record(
                timer.span,
                SymbolKind::Handler,
                &format!("{name}.{}", timer.name),
            );
            check_payload(name, handler, timer, args, ctx);
        }
        Some(types) if handler.params.len() == args.len() => {
            for (p, arg) in handler.params.iter().zip(args) {
                match resolve_type_ref(&p.type_ref, types, ctx.tys) {
                    Some(ty) => check_arg(arg, ty, &format!("`{name}.{}`", timer.name), ctx),
                    None => {
                        let _ = type_of(arg, None, ctx);
                    }
                }
            }
        }
        // The arity error, reported as the unqualified form's is.
        Some(_) => check_payload(name, handler, timer, args, ctx),
    }
    ctx.callees.insert(
        f.call.id,
        Callee::TimerFire {
            agent: name.clone(),
            timer: timer.name.clone(),
        },
    );
}

/// The error for calling a timer's handler, `Basket(id).expire(order)`.
pub(super) fn not_callable(agent: &str, timer: &Ident, in_test: bool) -> CompileError {
    CompileError::new(
        "bynk.timer.not_callable",
        timer.span,
        format!(
            "`{agent}.{}` is a timer: the runtime runs it when it is due, and nothing can call it",
            timer.name
        ),
    )
    .with_note(if in_test {
        format!(
            "run it in a case with `fire {agent}(key).{}(…)`, or let `advance Clock by` reach it",
            timer.name
        )
    } else {
        format!(
            "in the agent, schedule it with `self.timers.{}(…).after(…)`; put logic it shares with another handler in a function",
            timer.name
        )
    })
}

/// The rules of an agent's `on timer` declarations, for a unit whose stability policy is `policy`.
pub fn check_timer_declarations(
    agent: &AgentDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    policy: &crate::stability::StabilityPolicy,
    errors: &mut Vec<CompileError>,
) {
    let mut any = false;
    for (i, h) in agent.handlers.iter().enumerate() {
        let (true, Some(name)) = (h.is_timer(), h.method_name.as_ref()) else {
            continue;
        };
        any = true;
        errors.extend(policy.check(GATE, name.span));
        if !matches!(&h.return_type, TypeRef::Effect(inner, _) if matches!(**inner, TypeRef::Unit(_)))
        {
            errors.push(
                CompileError::new(
                    "bynk.timer.return_not_unit",
                    h.return_type.span(),
                    format!(
                        "a timer handler returns `Effect[()]`, but `{}` returns `{}`",
                        name.name,
                        crate::context_checks::ts_type_ref_display(&h.return_type)
                    ),
                )
                .with_note("no caller waits for its answer; record what it found in a `store` field or an event"),
            );
        }
        for p in &h.params {
            if let Some(blocker) = keying::typeref_not_key(&p.type_ref, &[], types) {
                errors.push(
                    CompileError::new(
                        "bynk.timer.param_not_key",
                        p.type_ref.span(),
                        format!(
                            "a timer's parameter must be `Key`, and `{}` is not",
                            blocker.part
                        ),
                    )
                    .with_note("the parameters are stored and say which timer it is; keep larger data in a `store` field, keyed by them")
                    .with_note(keying::key_note(&blocker)),
                );
            }
        }
        // One name is one handler: the log, the editor and a test all name it `Agent.name`.
        let first = agent
            .handlers
            .iter()
            .position(|o| o.method_name.as_ref().is_some_and(|n| n.name == name.name));
        let clash = match first {
            Some(j) if j != i => Some(&agent.handlers[j]),
            _ => None,
        };
        if let Some(other) = clash {
            errors.push(
                CompileError::new(
                    "bynk.timer.duplicate_name",
                    name.span,
                    format!(
                        "agent `{}` already has a handler named `{}`",
                        agent.name.name, name.name
                    ),
                )
                .with_label(
                    other.method_name.as_ref().map_or(other.span, |n| n.span),
                    "previously declared here",
                ),
            );
        }
    }
    if any && agent.key_name.name == TIMERS {
        errors.push(
            CompileError::new(
                "bynk.timer.key_named_timers",
                agent.key_name.span,
                "an agent with a timer cannot name its key `timers`",
            )
            .with_note("`self.timers` names the agent's timers there; give the key another name"),
        );
    }
}
