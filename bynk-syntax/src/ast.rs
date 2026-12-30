//! Abstract syntax tree types for Bynk v0 (spec §9.2).

use crate::span::Span;

/// An identifier with its source span.
#[derive(Debug, Clone)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

/// Comment trivia attached to a declaration or statement (v1.1 LSP spec
/// §3.5). The parser collects line comments from the token stream and
/// attaches them to nearby AST nodes so the formatter can re-emit them.
///
/// - `leading` holds comments that appear immediately above the node,
///   ordered top-to-bottom: each a `--` line, or an orphaned `---` doc block
///   (see [`Comment`]). Above a unit-level declaration it also records where a
///   blank line separated them ([`Comment::Blank`]).
/// - `trailing` holds a single comment that appears on the same source
///   line as the node's final token (e.g. `expr  -- note`).
#[derive(Debug, Clone, Default)]
pub struct Trivia {
    pub leading: Vec<Comment>,
    pub trailing: Option<String>,
}

/// #3067: the comments inside a list literal `[a, b, c]` (and, #3110, a call's
/// arguments or a record literal's fields). `items` runs parallel
/// to the elements: the comments above each, and the one at the end of its line.
/// `closing` holds those before the `]`. Boxed and absent (`None`) when the list
/// carries no comment, which keeps `ExprKind` small.
#[derive(Debug, Clone, Default)]
pub struct ListTrivia {
    pub items: Vec<Trivia>,
    pub closing: Vec<Comment>,
}

/// One entry of comment trivia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Comment {
    /// A `--` line comment: the text after the marker, with its original
    /// inline whitespace preserved.
    Line(String),
    /// #1756: a doc (a `---` block, or since #1888 a run of `--|` lines) that
    /// attaches to no declaration (a blank line separates it from the next
    /// one, or nothing follows it). The parser warns
    /// `bynk.parse.orphan_doc_block` and keeps the block here, so the formatter
    /// can print it where it was. Its content is normalised as an attached
    /// doc's is.
    OrphanDoc(Doc),
    /// #1884: a blank line after a `--` comment, before the next comment or
    /// the declaration. Recorded only where canonical style sets declarations
    /// apart with blank lines: in the leading and closing comments of a
    /// unit-level declaration (an item, a `uses`/`consumes`/`exports` clause,
    /// the unit header), and of a service's sections and handlers or an agent's
    /// invariants, transitions and handlers. There it keeps a comment that is
    /// separated from the declaration below from reading as describing it.
    /// Elsewhere (statements, record fields, capability ops, policy fields,
    /// store fields) style has no blank lines, so the parser drops it. Several
    /// blank lines are one entry.
    Blank,
}

/// #1888: a documentation comment as written: its normalised text and the
/// form it was written in. Every `documentation` field holds one. It derefs to
/// its text, so a reader that only wants the Markdown treats it as a `str`;
/// only the formatter reads [`Doc::form`], to print each doc in the form its
/// author chose (DECISION F: it never converts between them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    /// The Markdown text: a `---` block's content with its common indent
    /// stripped, or the `--|` lines' text joined with newlines.
    pub text: String,
    pub form: DocForm,
}

/// #1888: which of the two doc forms a [`Doc`] was written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DocForm {
    /// A `---` fenced block (ADR 0188; matched-length fences since #1885).
    #[default]
    Block,
    /// One or more consecutive `--|` lines.
    Lines,
}

impl Doc {
    pub fn new(text: impl Into<String>, form: DocForm) -> Self {
        Self {
            text: text.into(),
            form,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }
}

impl std::ops::Deref for Doc {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

/// A doc built from bare text is a `---` block, the form every doc had before
/// #1888.
impl From<String> for Doc {
    fn from(text: String) -> Self {
        Self::new(text, DocForm::Block)
    }
}

impl From<&str> for Doc {
    fn from(text: &str) -> Self {
        Self::new(text, DocForm::Block)
    }
}

impl std::fmt::Display for Doc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl Trivia {
    pub fn is_empty(&self) -> bool {
        self.leading.is_empty() && self.trailing.is_none()
    }
}

/// A whole parsed commons source file.
///
/// In v0.3 a commons may be split across multiple files in a directory; the
/// resolver merges them into one logical commons. Each parsed AST instance
/// represents the contribution from a single source file.
#[derive(Debug, Clone)]
pub struct Commons {
    pub name: QualifiedName,
    /// #3984: `commons x.y for tests`: a commons only suites and other test-only commons may
    /// `uses`, left out of every deployable.
    pub test_only: bool,
    pub items: Vec<CommonsItem>,
    /// `uses` clauses declared in this file.
    pub uses: Vec<UsesDecl>,
    /// `consumes` clauses of this file: braced and type-only (#4044). The
    /// toolchain also adds one that reaches the `bynk` adapter's transparent
    /// types (#4181, `ParsedFile::add_implicit_consumes` in `bynk-project`).
    pub consumes: Vec<ConsumesDecl>,
    /// Optional documentation block attached to the commons declaration.
    pub documentation: Option<Doc>,
    /// Surface form of the file: brace-delimited body or headerless fragment.
    pub form: CommonsForm,
    pub span: Span,
    /// Trivia attached to the commons declaration itself — leading comments
    /// before the `commons` keyword and a trailing comment after the header
    /// or closing brace.
    pub trivia: Trivia,
    /// Comments appearing after the last item but before the file ends
    /// (or the closing brace, for brace form). One entry per `--` line.
    pub trailing_comments: Vec<Comment>,
}

impl Commons {
    /// A commons as the parser reads it: the brace or fragment form, and no
    /// trivia of its own. (The toolchain adds an implicit type-only `consumes`
    /// after parsing, #4181.)
    pub fn parsed(
        name: QualifiedName,
        items: Vec<CommonsItem>,
        (uses, consumes): (Vec<UsesDecl>, Vec<ConsumesDecl>),
        documentation: Option<Doc>,
        brace: bool,
        span: Span,
        trailing_comments: Vec<Comment>,
    ) -> Commons {
        Commons {
            name,
            test_only: false,
            items,
            uses,
            consumes,
            documentation,
            form: if brace {
                CommonsForm::Brace
            } else {
                CommonsForm::Fragment
            },
            span,
            trivia: Trivia::default(),
            trailing_comments,
        }
    }
}

/// The two surface forms in which a commons body may be parsed (v0.3 §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommonsForm {
    /// `commons name { ... }`
    Brace,
    /// `commons name` followed by top-level declarations to EOF.
    Fragment,
}

/// #4045: one qualified name a unit reads through a `uses` clause.
#[derive(Debug, Clone)]
pub struct QualifiedRef {
    /// The qualifier and the name as written, `Y.Status` or `lib.y.Status`.
    pub text: String,
    /// The name's own part, `Status`.
    pub name: String,
    /// Where it is first written.
    pub span: Span,
}

/// A `uses other.commons` declaration (v0.3 §3.3).
#[derive(Debug, Clone)]
pub struct UsesDecl {
    pub target: QualifiedName,
    /// #4045: `uses lib.y as Y` — the commons' public names are reached
    /// qualified, `Y.Status`, and not bare. Mutually exclusive with `selected`.
    pub alias: Option<Ident>,
    /// #4045: `uses lib.y { Status as YStatus, describe }` — only the listed
    /// names are in scope, each optionally under another name. A commons
    /// exports types, functions and constants, so an item may name any of them;
    /// renaming a type leaves its variants' names as they are. `None` for the
    /// whole-commons forms; `Some` (possibly empty) for the braced form.
    pub selected: Option<Vec<ConsumesItem>>,
    /// #4045: the names the unit reads through this clause qualified (`Y.Status`
    /// by alias `Y`, or `lib.y.Status`), sorted, each spelling once at its first
    /// use. Set by the parser at the end of the unit, so the compiler knows which
    /// of the commons' names to bring in under their qualified spelling.
    pub qualified_refs: Vec<QualifiedRef>,
    pub span: Span,
    pub trivia: Trivia,
    /// A blank line separated this header line's leading comment from the
    /// line above (#2893). The formatter keeps it, so the comment still reads
    /// as belonging to this line. Never set without a leading comment.
    pub blank_before: bool,
}

/// A whole parsed context source file (v0.4 §3.1).
///
/// Contexts are the architectural-layer declaration kind. Like commons, a
/// context may be split across multiple files in a directory.
#[derive(Debug, Clone)]
pub struct Context {
    pub name: QualifiedName,
    pub items: Vec<CommonsItem>,
    /// `uses` clauses declared in this file.
    pub uses: Vec<UsesDecl>,
    /// `consumes` clauses declared in this file.
    pub consumes: Vec<ConsumesDecl>,
    /// `exports` clauses declared in this file.
    pub exports: Vec<ExportsDecl>,
    /// Optional documentation block attached to the context declaration.
    pub documentation: Option<Doc>,
    /// Surface form of the file: brace-delimited body or headerless fragment.
    pub form: CommonsForm,
    pub span: Span,
    /// Trivia attached to the context declaration itself — leading comments
    /// before the `context` keyword.
    pub trivia: Trivia,
    /// Comments appearing after the last item but before the file ends
    /// (or the closing brace, for brace form). One entry per `--` line.
    pub trailing_comments: Vec<Comment>,
    /// State-migrations S3 (#2248): `removed agent Old` declarations. Kept
    /// beside `items` rather than as a `CommonsItem`: they declare a class's
    /// *absence* (its stored data is deleted), so nothing that walks the
    /// unit's items has anything to do with them.
    pub removed_agents: Vec<RemovedAgentDecl>,
}

/// `removed agent Old` (state-migrations S3, #2248): the agent class `Old`
/// is gone, and its stored data is deleted through an `exports` tombstone.
#[derive(Debug, Clone)]
pub struct RemovedAgentDecl {
    /// The contextual `removed` keyword.
    pub keyword: Span,
    pub name: Ident,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// A `consumes other.context` declaration (v0.4 §3.2). May optionally carry
/// an alias introduced by `consumes other.context as Alias` (v0.6 §3.1).
#[derive(Debug, Clone)]
pub struct ConsumesDecl {
    pub target: QualifiedName,
    pub alias: Option<Ident>,
    /// v0.17: `consumes U { Cap, … }` — selected capabilities flattened into
    /// the consumer's local capability namespace under their bare names (§3.3).
    /// `None` for the whole-unit forms; `Some` (possibly empty) for the braced
    /// form. Mutually exclusive with `alias`.
    pub selected: Option<Vec<ConsumesItem>>,
    pub span: Span,
    pub trivia: Trivia,
    /// A blank line separated this header line's leading comment from the
    /// line above (#2893). The formatter keeps it, so the comment still reads
    /// as belonging to this line. Never set without a leading comment.
    pub blank_before: bool,
}

/// One name in a braced `consumes U { … }` list: a capability or exported type,
/// optionally renamed for this context with `Name as Alias` (#2887).
#[derive(Debug, Clone)]
pub struct ConsumesItem {
    pub name: Ident,
    /// `Digest as CryptoDigest`: the exported type is in scope here only as the
    /// alias, which sidesteps a clash with a local or `uses` type of that name.
    pub alias: Option<Ident>,
}

/// An `exports visibility { names }` clause (v0.4 §3.3) or, v0.15, an
/// `exports capability { names }` clause.
#[derive(Debug, Clone)]
pub struct ExportsDecl {
    pub kind: ExportKind,
    pub names: Vec<ExportName>,
    pub span: Span,
    pub trivia: Trivia,
    /// A blank line separated this header line's leading comment from the
    /// line above (#2893). The formatter keeps it, so the comment still reads
    /// as belonging to this line. Never set without a leading comment.
    pub blank_before: bool,
    /// #1797: comments before the closing `}`.
    pub trailing_comments: Vec<Comment>,
}

/// One name in an `exports` list, with its comments (#1797).
#[derive(Debug, Clone)]
pub struct ExportName {
    pub name: Ident,
    /// #1797: comments above the name and at the end of its line. A comment
    /// on the list's `{` line leads the first name.
    pub trivia: Trivia,
}

/// What an `exports` clause exposes: types (with a visibility) or, v0.15,
/// capabilities offered for cross-context consumption.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    /// `exports opaque { ... }` / `exports transparent { ... }` — type exports.
    Type(Visibility),
    /// `exports capability { ... }` — capabilities offered to consumers (v0.15).
    Capability,
}

/// Visibility level for an exports clause (v0.4 §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    /// Token-only outside the context: hold, pass, compare; no inspect, no construct.
    Opaque,
    /// Readable shape outside the context: inspect fields, match variants, and
    /// construct (`.of`, a variant, a record literal; #3948). Not `.unsafe`.
    Transparent,
}

/// An `adapter qualified.name { … }` declaration (v0.17 §3.1). An adapter
/// co-locates a capability contract with a non-Bynk binding: it may declare
/// capabilities, the boundary types they reference, inline pure helper
/// `type`/`fn` (and `uses`), external (bodiless) providers, `exports
/// capability`, and exactly one `binding` clause. It may *not* declare
/// services, agents, or bodied providers. Like commons/contexts it may be
/// split across files in a directory.
#[derive(Debug, Clone)]
pub struct AdapterDecl {
    pub name: QualifiedName,
    pub items: Vec<CommonsItem>,
    /// `uses` clauses declared in this file (pure-vocabulary mixin; allowed
    /// because helpers cannot pierce containment — spec [DECISION B]).
    pub uses: Vec<UsesDecl>,
    /// `exports capability { … }` clauses (adapters export capabilities and
    /// boundary types, never services).
    pub exports: Vec<ExportsDecl>,
    /// v0.18: `consumes U { Cap, … }` clauses — adapter-to-adapter capability
    /// dependencies (spec §4.5, \[N\]). Braced form only; adapter targets only
    /// (both enforced semantically, not in the parser).
    pub consumes: Vec<ConsumesDecl>,
    /// The `binding "<module>" requires { … }` clause, if present. Required
    /// when the adapter declares any external provider (`bynk.adapter.no_binding`).
    pub binding: Option<BindingDecl>,
    pub documentation: Option<Doc>,
    pub form: CommonsForm,
    pub span: Span,
    pub trivia: Trivia,
    pub trailing_comments: Vec<Comment>,
}

/// A `binding "<module>" [includes [ … ]] requires { "pkg": "range", … }` clause inside an
/// adapter (v0.17 §3.5). `module` is the TypeScript module supplying the
/// adapter's external provider symbols, resolved relative to the adapter's
/// source file. `requires` declares npm dependencies folded into the
/// generated `package.json`.
#[derive(Debug, Clone)]
pub struct BindingDecl {
    /// The module path as written (the string-literal contents, no quotes).
    pub module: String,
    pub module_span: Span,
    /// #2321: the `includes ["./x.wasm", …]` files shipped beside the binding,
    /// as written (string-literal contents, no quotes) with their spans.
    pub includes: Vec<IncludeEntry>,
    pub requires: Vec<RequiresDep>,
    pub span: Span,
    pub trivia: Trivia,
}

/// One path in a binding's `includes [ … ]` list (#2321).
#[derive(Debug, Clone)]
pub struct IncludeEntry {
    pub path: String,
    pub span: Span,
}

/// One `"pkg": "range"` entry in a binding's `requires { … }` map.
#[derive(Debug, Clone)]
pub struct RequiresDep {
    pub package: String,
    pub range: String,
    pub span: Span,
}

/// Either a commons or a context — the two declaration kinds at the file
/// level (v0.4 §3.1). v0.7 adds the test declaration kind; v0.17 the adapter.
#[derive(Debug, Clone)]
pub enum SourceUnit {
    Commons(Commons),
    Context(Context),
    Suite(SuiteDecl),
    /// v0.17: an `adapter` unit — the host boundary (capability contract +
    /// external binding).
    Adapter(AdapterDecl),
}

impl SourceUnit {
    pub fn name(&self) -> &QualifiedName {
        match self {
            SourceUnit::Commons(c) => &c.name,
            SourceUnit::Context(c) => &c.name,
            SourceUnit::Suite(t) => &t.target,
            SourceUnit::Adapter(a) => &a.name,
        }
    }

    pub fn span(&self) -> Span {
        match self {
            SourceUnit::Commons(c) => c.span,
            SourceUnit::Context(c) => c.span,
            SourceUnit::Suite(t) => t.span,
            SourceUnit::Adapter(a) => a.span,
        }
    }

    /// The doc-block above this file's unit header, if it carries one. For a
    /// `commons`/`context`/`adapter` this is the unit's *module doc* (#1885);
    /// for a `suite` it is the suite's own doc.
    pub fn documentation(&self) -> Option<&str> {
        match self {
            SourceUnit::Commons(c) => c.documentation.as_deref(),
            SourceUnit::Context(c) => c.documentation.as_deref(),
            SourceUnit::Suite(t) => t.documentation.as_deref(),
            SourceUnit::Adapter(a) => a.documentation.as_deref(),
        }
    }

    /// The doc-block above this file's unit header when it carries prose:
    /// [`SourceUnit::documentation`], with an empty or all-whitespace block
    /// treated as absent. This is what "a file carries a module doc" means
    /// for the one-module-doc-per-unit rule and for the tooling that shows the
    /// doc (#1885): an empty `---`/`---` pair documents nothing, so it neither
    /// counts against the rule nor shadows a sibling file's real doc.
    pub fn module_doc(&self) -> Option<&str> {
        self.documentation().filter(|d| !d.trim().is_empty())
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            SourceUnit::Commons(_) => "commons",
            SourceUnit::Context(_) => "context",
            SourceUnit::Suite(_) => "suite",
            SourceUnit::Adapter(_) => "adapter",
        }
    }
}

/// A `test <qualified-name> { ... }` declaration (v0.7 §3.1).
///
/// A test targets a commons or context by qualified name and bundles a set of
/// test cases plus optional mock declarations. As with commons and contexts, a
/// test may be split across multiple files (fragment form).
#[derive(Debug, Clone)]
pub struct SuiteDecl {
    /// The targeted commons or context.
    pub target: QualifiedName,
    /// `uses` clauses brought in by this test fragment.
    pub uses: Vec<UsesDecl>,
    /// #3536: `consumes` clauses of this suite file. Imports are per file: a
    /// name from another unit (a type, a capability) is in scope in a suite
    /// file only if its own `consumes` brings it in; the suite's target's
    /// clauses are not inherited.
    pub consumes: Vec<ConsumesDecl>,
    /// v0.118: suite-scoped `stub` clauses — per-seam provider overrides
    /// applied to every case (a case-scoped `stub` takes precedence). Formerly
    /// the punned `provides` stub; renamed to `stub` in the keyword-hygiene
    /// batch (#548).
    pub stubs: Vec<StubClause>,
    /// #2134: suite-scoped `env { … }` clauses — the variables and secrets
    /// every participant sees, for every case (a case's own `env` layers over
    /// them name by name).
    pub envs: Vec<EnvClause>,
    /// The individual test cases.
    pub cases: Vec<Case>,
    /// v0.114: generative `property` blocks (testing track slice 2).
    pub properties: Vec<PropertyDecl>,
    /// #2841: `fixture name = "fixtures/…"` declarations — project files whose
    /// text is a `String` constant in this suite's cases, never deployed.
    pub fixtures: Vec<FixtureDecl>,
    /// #2834: suite-local helper `fn`s — pure, private to this suite, called
    /// from its `case` and `property` bodies and emitted only into test output.
    pub fns: Vec<FnDecl>,
    /// #3066: suite-local `type` declarations — private to this suite, usable by
    /// its cases, properties and helpers, emitted only into test output.
    pub types: Vec<TypeDecl>,
    /// #3066: suite-local `const` declarations — static values private to this
    /// suite, with the same initialiser rules as a unit's constants.
    pub consts: Vec<ConstDecl>,
    /// #3959: suite-local capability instances, `capability Archive = Kv`: in a
    /// commons suite, a fresh double of a kind its commons selects, with no
    /// binding and no deploy effect (capability-parameters track §9).
    pub capabilities: Vec<CapabilityDecl>,
    /// v0.118: the suite-level tier default (`suite … as integration`). `None`
    /// means the `unit` default; a `case`'s own tier overrides it. A `property`
    /// ignores a suite tier (tiers are a `case`-only affordance).
    pub tier: Option<TestTier>,
    /// Surface form: brace-delimited body or headerless fragment.
    pub form: CommonsForm,
    /// Optional documentation block attached to the test declaration.
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
    pub trailing_comments: Vec<Comment>,
}

/// v0.118: the tier a `case` runs at (testing track slice 6, ADR 0153). One
/// body promoted across the testing pyramid; `unit` is the default and elided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestTier {
    /// Collaborators stubbed (the default).
    Unit,
    /// Real collaborators within one context, no serialisation wire.
    Integration,
    /// Contexts wired across the real serialise → JSON → deserialise boundary.
    System,
}

impl TestTier {
    pub fn as_str(self) -> &'static str {
        match self {
            TestTier::Unit => "unit",
            TestTier::Integration => "integration",
            TestTier::System => "system",
        }
    }
}

/// v0.118: a per-seam provider override `stub Cap.method(<args>) returns <v>
/// | fails` (testing track slice 6, ADR 0154; keyword `stub` since #548).
/// Substitutes one capability method's provision under test; the right-hand
/// side is a value or a fault, never a computed body.
#[derive(Debug, Clone)]
pub struct StubClause {
    /// The capability being overridden (a consumed seam of the unit).
    pub capability: Ident,
    /// The overridden method.
    pub method: Ident,
    /// #3945: the explicit type arguments of a generic operation
    /// (`stub Idempotency.dedup[Outcome](_) …`): the stub answers a call whose
    /// own type arguments these are. Empty for an operation without any.
    pub type_args: Vec<TypeRef>,
    /// One argument pattern per parameter (`_` or a value the arg must equal).
    pub args: Vec<ArgPattern>,
    /// The provision: a value, a fault, a per-call sequence, or none at all.
    pub rhs: StubRhs,
    /// #2683: `returns <v> after <d>` — the call completes only once the
    /// harness clock has advanced by `d` from the call. Only on `returns`.
    pub after: Option<Expr>,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// #2134: a suite- or case-scoped `env { NAME = "value" … }` clause — the
/// variables and secrets a suite's participants see (ADR for #2134). `env` is
/// contextual: a keyword only at the head of a suite or case body member.
#[derive(Debug, Clone)]
pub struct EnvClause {
    /// The entries, in source order.
    pub entries: Vec<EnvEntry>,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// #2134: one `NAME = <value>` entry of an [`EnvClause`]. The value is parsed
/// as an expression; the checker requires a `String` literal.
#[derive(Debug, Clone)]
pub struct EnvEntry {
    pub name: Ident,
    pub value: Expr,
    pub span: Span,
}

/// v0.118: one argument pattern in a `stub` call pattern. Patterns for the
/// same method are tried top-to-bottom, first match wins.
#[derive(Debug, Clone)]
pub enum ArgPattern {
    /// `_` — matches any argument.
    Any(Span),
    /// A value the recorded argument must equal (a literal or pure value expr).
    Value(Expr),
}

/// v0.118: the right-hand side of a `stub` clause.
#[derive(Debug, Clone)]
pub enum StubRhs {
    /// `returns <value>` — a single success value, repeated for every call.
    Returns(Expr),
    /// `fails` — inject a capability fault (Principle 3).
    Fails(Span),
    /// `returns each [<outcome>, …]` — one outcome per call, in order; the last
    /// outcome repeats once the sequence is exhausted (DECISION V).
    ReturnsEach(Vec<SeqOutcome>, Span),
    /// #2683: `never` — the call never completes. It exists to test a
    /// `within` against an effect that does not finish.
    Never(Span),
    /// #3894: `rejected <Refusal>` — a consumed service's call is refused before its handler
    /// runs, for the named `bynk` `Refusal` case. Only on a consumed-service stub.
    Rejected(Ident, Span),
    /// #3894: `faulted` — a consumed service's handler ran and faulted.
    Faulted(Span),
    /// #3894: `unreachable` — it is not known whether a consumed service's handler ran.
    Unreachable(Span),
    /// #5419: `connects { read … write … reset }` — a scoped operation's closure runs against a
    /// scripted peer instead of the call being answered. The span covers the braces.
    Connects(Vec<ScriptStep>, Span),
}

/// #5419: one step of a `connects` script: what the scripted peer does, or what it expects the
/// closure to have written. `Reset`, `Close` and `Hang` end the script (a step after one is
/// refused by the checker).
#[derive(Debug, Clone)]
pub enum ScriptStep {
    /// `read <String | Bytes>` — delivers one chunk to the connection.
    Read(Expr, Span),
    /// `write <String | Bytes>` — the next bytes the closure writes, matched against the written
    /// byte stream, not against individual writes.
    Write(Expr, Span),
    /// `reset` — the connection is reset.
    Reset(Span),
    /// `close` — an orderly end of the stream.
    Close(Span),
    /// `hang` — a read stays pending, so a `@timeout` is testable.
    Hang(Span),
}

impl ScriptStep {
    pub fn span(&self) -> Span {
        match self {
            ScriptStep::Read(_, s)
            | ScriptStep::Write(_, s)
            | ScriptStep::Reset(s)
            | ScriptStep::Close(s)
            | ScriptStep::Hang(s) => *s,
        }
    }
    /// Whether the script cannot continue past this step.
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            ScriptStep::Reset(_) | ScriptStep::Close(_) | ScriptStep::Hang(_)
        )
    }
    /// The step's keyword, as written.
    pub fn keyword(&self) -> &'static str {
        match self {
            ScriptStep::Read(..) => "read",
            ScriptStep::Write(..) => "write",
            ScriptStep::Reset(_) => "reset",
            ScriptStep::Close(_) => "close",
            ScriptStep::Hang(_) => "hang",
        }
    }
}

impl StubRhs {
    pub fn span(&self) -> Span {
        match self {
            StubRhs::Returns(e) => e.span,
            StubRhs::Fails(s) => *s,
            StubRhs::ReturnsEach(_, s) => *s,
            StubRhs::Never(s) => *s,
            StubRhs::Rejected(_, s)
            | StubRhs::Faulted(s)
            | StubRhs::Unreachable(s)
            | StubRhs::Connects(_, s) => *s,
        }
    }
}

/// v0.118: one outcome in a sequenced (`returns each`) `stub`.
#[derive(Debug, Clone)]
pub enum SeqOutcome {
    /// A success value.
    Value(Expr),
    /// A fault.
    Fails(Span),
}

/// A `case "name" [as <tier>] { [stub …] body }` block inside a suite
/// (v0.7 §3.3; v0.118 adds the tier clause and case-scoped stubs).
#[derive(Debug, Clone)]
pub struct Case {
    /// The test name, taken from the string literal.
    pub name: String,
    /// The span of the string literal — used for diagnostics and runtime
    /// failure reports.
    pub name_span: Span,
    /// v0.118: the case's own tier, if written (`as integration` / `as system`).
    /// `None` means inherit the suite default (itself `unit` when unset).
    pub tier: Option<TestTier>,
    /// v0.118: case-scoped `stub` clauses (override the suite's, and the
    /// tier default).
    pub stubs: Vec<StubClause>,
    /// #2134: case-scoped `env { … }` clauses, layered over the suite's.
    pub envs: Vec<EnvClause>,
    pub body: Block,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// A `property "name" { for all <bindings> [where <pred>] { body } }` block
/// inside a suite (v0.114, testing track slice 2, ADR 0149). The generative
/// sibling of [`Case`]: the runner draws inhabitants of each binding's type from
/// its refinement domain and evaluates the body's `expect`s over them.
#[derive(Debug, Clone)]
pub struct PropertyDecl {
    /// The property name, taken from the string literal.
    pub name: String,
    /// The span of the string literal — used for diagnostics and reports.
    pub name_span: Span,
    /// The `for all` binder: the generated bindings, an optional `where` filter,
    /// and the predicate body.
    pub forall: ForAll,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// The `for all x: T, … [where <pred>] { … }` binder inside a [`PropertyDecl`].
#[derive(Debug, Clone)]
pub struct ForAll {
    /// The generated bindings, `x: T` (one or more).
    pub bindings: Vec<ForAllBinding>,
    /// An optional `where <pred>` filter (a pure `Bool`) applied to generated
    /// tuples before the body runs.
    pub where_pred: Option<Expr>,
    /// The body — one or more statements, typically `expect`s.
    pub body: Block,
    pub span: Span,
}

/// One `for all` binding: `name: T`, where the runner generates inhabitants of
/// `T` from its refinements.
#[derive(Debug, Clone)]
pub struct ForAllBinding {
    pub name: Ident,
    pub type_ref: TypeRef,
}

/// A capability reference in a `given` clause (v0.15 §3.2). A bare name is a
/// local capability (`given Cap`); a dotted name refers to a capability a
/// consumed context provides (`given B.Cap` / `given Alias.Cap`).
#[derive(Debug, Clone)]
pub struct CapRef {
    /// `None` for a local capability; `Some(prefix)` for a cross-context
    /// reference where `prefix` is a consumed-context qualified name or alias.
    pub context: Option<QualifiedName>,
    /// The capability's simple name (also the local deps key).
    pub name: Ident,
    /// #3959: a commons function's capability parameter, `given Store: Kv`,
    /// carries its bound kind here; `name` is then the parameter. `None` for
    /// every plain capability reference.
    pub bound: Option<Ident>,
    pub span: Span,
}

/// #3959: one binding of a capability parameter at a call, `Store = Sessions`,
/// written after the ordinary arguments behind `given`
/// (`cached(id, load, given Store = Sessions)`).
#[derive(Debug, Clone)]
pub struct CapBinding {
    /// The callee's capability parameter.
    pub param: Ident,
    /// The caller's capability bound to it.
    pub value: CapRef,
    pub span: Span,
}

impl CapRef {
    /// The local deps key / capability simple name (e.g. `Clock`).
    pub fn key(&self) -> &str {
        &self.name.name
    }

    /// True when this references a capability provided by a consumed context.
    pub fn is_cross_context(&self) -> bool {
        self.context.is_some()
    }

    /// How the reference is written: `Cap`, or `B.Cap` for a consumed context's.
    pub fn display_name(&self) -> String {
        match self.prefix() {
            Some(p) => format!("{p}.{}", self.key()),
            None => self.key().to_string(),
        }
    }

    /// The cross-context prefix (consumed-context qualified name or alias) as
    /// a dotted string, if any.
    pub fn prefix(&self) -> Option<String> {
        self.context.as_ref().map(|q| q.joined())
    }

    /// #3959: whether this is a capability parameter (`Store: Kv`).
    pub fn is_parameter(&self) -> bool {
        self.bound.is_some()
    }
}

/// A dotted name like `fitness.units`.
#[derive(Debug, Clone)]
pub struct QualifiedName {
    pub parts: Vec<Ident>,
    pub span: Span,
}

impl QualifiedName {
    pub fn joined(&self) -> String {
        self.parts
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(".")
    }
}

// Finding #31 shrank `Expr`/`ExprKind` enough that clippy's variance check
// between this enum's smallest and largest variants (`Service`/`Actor` vs.
// `Type`/`Fn`) now crosses its threshold — a pre-existing size profile made
// newly visible, not something #31 itself is scoped to fix. Boxing
// `ServiceDecl`/`ActorDecl` here is a separate, unscoped refactor (its own
// blast radius across every `CommonsItem::Service`/`Actor` construction and
// match site) left for a future finding.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum CommonsItem {
    Type(TypeDecl),
    Fn(FnDecl),
    /// `capability Name { fn op(...) -> T ... }` (v0.5; contexts only).
    Capability(CapabilityDecl),
    /// `provides Cap = ProviderName { fn op(...) -> T { ... } ... }` (v0.5).
    Provider(ProviderDecl),
    /// `service Name { on call(...) -> T { ... } ... }` (v0.5).
    Service(ServiceDecl),
    /// `agent Name { key id: T; state { ... }; on call ... }` (v0.5).
    Agent(AgentDecl),
    /// `actor Name { auth = Scheme, identity = T }` (v0.45). A nominal boundary
    /// contract consumed by a handler's `by` clause; not a runnable entity.
    Actor(ActorDecl),
    /// `messages <tag> @reference { "code" => "template" ... }` — a message
    /// bundle for one locale. Commons-only (checker-enforced, not grammar);
    /// legal syntactically wherever any `CommonsItem` is, per the existing
    /// `Service`/`Agent`-in-`adapter` precedent.
    Messages(MessagesDecl),
    /// `event Name = { fields }` (Events track, slice 0, spine #936).
    /// Context-only (checker-enforced, not grammar) — the mirror image of
    /// `Messages`' commons-only restriction, same mechanism.
    Event(EventDecl),
    /// `asset name = "path"` (#1883, slice 1a). A static file the platform
    /// serves beside the Worker. Context or commons ([DECISION G]); an
    /// adapter is rejected by the checker, not the grammar, like `Event`.
    Asset(AssetDecl),
    /// `embed name = "path"` (#2387, slice 1). A project file's text as a
    /// `String` constant. Context or commons; an adapter is rejected by the
    /// checker, not the grammar, like `Asset`.
    Embed(EmbedDecl),
    /// `const Name: Type = <static expression>` (#2617). A named value of
    /// the declared type, usable wherever an expression of that type is.
    /// Context or commons; an adapter is rejected by the checker, not the
    /// grammar, like `Embed`.
    Const(ConstDecl),
}

impl CommonsItem {
    /// The declaring identifier, when the item is named by one. `Messages` is
    /// the sole `None`: its locale tag is a `LocaleTag` string literal
    /// (`"pt-BR"`), not an identifier, and synthesising an `Ident` from it
    /// would be a lie any identifier-shaped consumer (rename, go-to-def) would
    /// eventually surface.
    pub fn name(&self) -> Option<&Ident> {
        match self {
            CommonsItem::Type(t) => Some(&t.name),
            CommonsItem::Fn(f) => Some(f.name.ident()),
            CommonsItem::Capability(c) => Some(&c.name),
            CommonsItem::Provider(p) => Some(&p.provider_name),
            CommonsItem::Service(s) => Some(&s.name),
            CommonsItem::Agent(a) => Some(&a.name),
            CommonsItem::Actor(a) => Some(&a.name),
            CommonsItem::Messages(_) => None,
            CommonsItem::Event(e) => Some(&e.name),
            CommonsItem::Asset(a) => Some(&a.name),
            CommonsItem::Embed(e) => Some(&e.name),
            CommonsItem::Const(c) => Some(&c.name),
        }
    }

    /// #2618: the span of the item's `private` modifier, when it has one.
    /// Only the kinds that may carry the modifier (`fn`, `type`, `messages`,
    /// `asset`, `embed`, `const`) ever answer `Some`.
    pub fn private_span(&self) -> Option<Span> {
        match self {
            CommonsItem::Type(t) => t.private,
            CommonsItem::Fn(f) => f.private,
            CommonsItem::Messages(m) => m.private,
            CommonsItem::Asset(a) => a.private,
            CommonsItem::Embed(e) => e.private,
            CommonsItem::Const(c) => c.private,
            CommonsItem::Capability(_)
            | CommonsItem::Provider(_)
            | CommonsItem::Service(_)
            | CommonsItem::Agent(_)
            | CommonsItem::Actor(_)
            | CommonsItem::Event(_) => None,
        }
    }

    /// #2618: is the item unit-private?
    pub fn is_private(&self) -> bool {
        self.private_span().is_some()
    }

    /// The whole declaration's span, from its first token to its last.
    pub fn span(&self) -> Span {
        match self {
            CommonsItem::Type(t) => t.span,
            CommonsItem::Fn(f) => f.span,
            CommonsItem::Capability(c) => c.span,
            CommonsItem::Provider(p) => p.span,
            CommonsItem::Service(s) => s.span,
            CommonsItem::Agent(a) => a.span,
            CommonsItem::Actor(a) => a.span,
            CommonsItem::Messages(m) => m.span,
            CommonsItem::Event(e) => e.span,
            CommonsItem::Asset(a) => a.span,
            CommonsItem::Embed(e) => e.span,
            CommonsItem::Const(c) => c.span,
        }
    }

    /// The `service` declaration, when the item is one.
    pub fn as_service(&self) -> Option<&ServiceDecl> {
        match self {
            CommonsItem::Service(s) => Some(s),
            CommonsItem::Type(_)
            | CommonsItem::Fn(_)
            | CommonsItem::Capability(_)
            | CommonsItem::Provider(_)
            | CommonsItem::Agent(_)
            | CommonsItem::Actor(_)
            | CommonsItem::Messages(_)
            | CommonsItem::Event(_)
            | CommonsItem::Asset(_)
            | CommonsItem::Embed(_)
            | CommonsItem::Const(_) => None,
        }
    }

    /// The `agent` declaration, when the item is one.
    pub fn as_agent(&self) -> Option<&AgentDecl> {
        match self {
            CommonsItem::Agent(a) => Some(a),
            CommonsItem::Type(_)
            | CommonsItem::Fn(_)
            | CommonsItem::Capability(_)
            | CommonsItem::Provider(_)
            | CommonsItem::Service(_)
            | CommonsItem::Actor(_)
            | CommonsItem::Messages(_)
            | CommonsItem::Event(_)
            | CommonsItem::Asset(_)
            | CommonsItem::Embed(_)
            | CommonsItem::Const(_) => None,
        }
    }

    /// The `capability` declaration, when the item is one.
    pub fn as_capability(&self) -> Option<&CapabilityDecl> {
        match self {
            CommonsItem::Capability(c) => Some(c),
            CommonsItem::Type(_)
            | CommonsItem::Fn(_)
            | CommonsItem::Provider(_)
            | CommonsItem::Service(_)
            | CommonsItem::Agent(_)
            | CommonsItem::Actor(_)
            | CommonsItem::Messages(_)
            | CommonsItem::Event(_)
            | CommonsItem::Asset(_)
            | CommonsItem::Embed(_)
            | CommonsItem::Const(_) => None,
        }
    }

    /// The `actor` declaration, when the item is one.
    pub fn as_actor(&self) -> Option<&ActorDecl> {
        match self {
            CommonsItem::Actor(a) => Some(a),
            CommonsItem::Type(_)
            | CommonsItem::Fn(_)
            | CommonsItem::Capability(_)
            | CommonsItem::Provider(_)
            | CommonsItem::Service(_)
            | CommonsItem::Agent(_)
            | CommonsItem::Messages(_)
            | CommonsItem::Event(_)
            | CommonsItem::Asset(_)
            | CommonsItem::Embed(_)
            | CommonsItem::Const(_) => None,
        }
    }

    /// The `messages` block, when the item is one.
    pub fn as_messages(&self) -> Option<&MessagesDecl> {
        match self {
            CommonsItem::Messages(m) => Some(m),
            CommonsItem::Type(_)
            | CommonsItem::Fn(_)
            | CommonsItem::Capability(_)
            | CommonsItem::Provider(_)
            | CommonsItem::Service(_)
            | CommonsItem::Agent(_)
            | CommonsItem::Actor(_)
            | CommonsItem::Event(_)
            | CommonsItem::Asset(_)
            | CommonsItem::Embed(_)
            | CommonsItem::Const(_) => None,
        }
    }

    /// The handlers the item declares: a service's or an agent's, and none for
    /// any other kind.
    pub fn handlers(&self) -> &[Handler] {
        match self {
            CommonsItem::Service(s) => &s.handlers,
            CommonsItem::Agent(a) => &a.handlers,
            CommonsItem::Type(_)
            | CommonsItem::Fn(_)
            | CommonsItem::Capability(_)
            | CommonsItem::Provider(_)
            | CommonsItem::Actor(_)
            | CommonsItem::Messages(_)
            | CommonsItem::Event(_)
            | CommonsItem::Asset(_)
            | CommonsItem::Embed(_)
            | CommonsItem::Const(_) => &[],
        }
    }
}

/// `asset name = "path"` (#1883, slice 1a): one static file, served by the
/// platform at a content-hashed URL and never reaching the Worker, so public
/// by construction. `name` is a value of the built-in type `Asset`
/// ([DECISION H]), whose `.url` is that URL.
///
/// `path` is the literal's value with escapes applied, relative to the
/// project root. The checker rejects a path that is absolute or contains a
/// `..` segment (`bynk.asset.unsafe_path`) or names a file outside the
/// project's `assets/` folder (`bynk.asset.outside_assets_dir`), and one
/// whose file does not exist there (`bynk.asset.missing_file`).
#[derive(Debug, Clone)]
pub struct AssetDecl {
    pub name: Ident,
    pub path: String,
    pub path_span: Span,
    /// `at "/favicon.ico"` (#1883, slice 2, [DECISION C]): a fixed URL path
    /// to serve the file at, for clients that fetch a file by name without
    /// reading a page (`favicon.ico`, `robots.txt`). `None` serves it at a
    /// content-hashed path under `/_assets/`. With its span, for diagnostics.
    pub at: Option<(String, Span)>,
    pub documentation: Option<Doc>,
    /// #2618: the span of a leading `private` modifier, when the declaration
    /// is unit-private: visible across its own unit's files (and to that
    /// unit's suites), never through `uses`. `None` is the default, public.
    pub private: Option<Span>,
    pub span: Span,
    pub trivia: Trivia,
}

/// `embed name = "path"` (#2387, slice 1): one project file whose text is the
/// value of `name`, a `String` constant compiled into the code. Unlike an
/// [`AssetDecl`] it is never served, so it is private and comes from the
/// project's `embeds/` folder rather than `assets/`.
///
/// `path` is the literal's value with escapes applied, relative to the
/// project root. The checker rejects a path that is absolute or contains a
/// `..` segment (`bynk.embed.unsafe_path`) or names a file outside the
/// project's `embeds/` folder (`bynk.embed.outside_embeds_dir`).
#[derive(Debug, Clone)]
pub struct EmbedDecl {
    pub name: Ident,
    pub path: String,
    pub path_span: Span,
    /// Typed HTML (#3927, slice 1): `Some` when this is a `template`
    /// declaration, an embed whose text is parsed as HTML and whose
    /// `\(name)` placeholders are checked against `fields`. A template shares
    /// every rule of an embed's path, file and size, and the reading of its
    /// text; it differs in its value (`Html`, or a `Template[F]` filled with
    /// `.fill(fields)`) and its emission (a function, not a `string`).
    pub template: Option<TemplateHead>,
    pub documentation: Option<Doc>,
    /// #2618: the span of a leading `private` modifier, when the declaration
    /// is unit-private: visible across its own unit's files (and to that
    /// unit's suites), never through `uses`. `None` is the default, public.
    pub private: Option<Span>,
    pub span: Span,
    pub trivia: Trivia,
}

/// The head of a `template` declaration (#3927, slice 1): the span of its
/// contextual `template` keyword, and its fields type, `None` for a template
/// with no fields (`template footer = "embeds/footer.html"`), whose value is
/// `Html`.
#[derive(Debug, Clone)]
pub struct TemplateHead {
    pub keyword: Span,
    pub fields: Option<TypeRef>,
}

impl EmbedDecl {
    /// Whether this is a `template` declaration.
    pub fn is_template(&self) -> bool {
        self.template.is_some()
    }

    /// The declaration's keyword, as a diagnostic names it: `embed` or `template`.
    pub fn keyword(&self) -> &'static str {
        if self.is_template() {
            "template"
        } else {
            "embed"
        }
    }
}

/// `fixture name = "path"` (#2841): a project file's text as a `String`
/// constant visible to the declaring suite's `case` and `property` bodies. A
/// fixture is test-only: its text goes into test output, never into a deployable.
///
/// `path` is the literal's value with escapes applied, relative to the project
/// root. The checker rejects a path that is absolute or contains a `..` segment
/// (`bynk.fixture.unsafe_path`) or names a file outside the project's
/// `fixtures/` folder (`bynk.fixture.outside_fixtures_dir`).
#[derive(Debug, Clone)]
pub struct FixtureDecl {
    pub name: Ident,
    pub path: String,
    pub path_span: Span,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// `const Name: Type = <static expression>` (#2617): a named value, typed by
/// its required annotation `ty`. The initialiser `init` is a *static
/// expression* (ADR 0004) or a reference to another constant; the checker
/// rejects anything else (`bynk.resolve.bad_const_initialiser`), a name that
/// is not upper-camel (`bynk.resolve.const_name_case`) and constants whose
/// initialisers refer to each other in a cycle (`bynk.resolve.const_cycle`).
/// Emitted as an exported, hoisted TypeScript function that caches the value;
/// each reference is a call.
#[derive(Debug, Clone)]
pub struct ConstDecl {
    pub name: Ident,
    pub ty: TypeRef,
    pub init: Expr,
    pub documentation: Option<Doc>,
    /// The span of a leading `private` modifier, when the constant is
    /// unit-private: visible across its own unit's files (and to that unit's
    /// suites), never through `uses`. `None` is the default, public.
    pub private: Option<Span>,
    pub span: Span,
    pub trivia: Trivia,
}

/// One locale's message bundle (v0.222+): `messages "<tag>" @reference { ... }`.
/// `tag` is a `LocaleTag` string literal (like an entry's `code`/`template`);
/// its refinement (`bynk.locale.types`) is checked by `check_messages_bundles`,
/// which reports `bynk.messages.invalid_locale_tag` for a tag the pattern
/// rejects.
#[derive(Debug, Clone)]
pub struct MessagesDecl {
    pub tag: String,
    pub tag_span: Span,
    /// Every `@`-annotation attached to this block. The parser stays
    /// permissive (zero or more, same as `store` field annotations); cardinality
    /// (exactly one `@reference` per bundle, counted across every `Messages`
    /// item in the commons) is a checker concern, not a parse error.
    pub annotations: Vec<Annotation>,
    pub entries: Vec<MessageEntry>,
    pub documentation: Option<Doc>,
    /// #2618: the span of a leading `private` modifier, when the declaration
    /// is unit-private: visible across its own unit's files (and to that
    /// unit's suites), never through `uses`. `None` is the default, public.
    pub private: Option<Span>,
    pub span: Span,
    pub trivia: Trivia,
}

/// One `"code" => "template"` entry inside a `messages` block. Both sides are
/// plain string literals — a template's `{name}` placeholders are resolved by
/// a compile-time string scan during lowering, not parsed as expressions.
#[derive(Debug, Clone)]
pub struct MessageEntry {
    pub code: String,
    pub code_span: Span,
    pub template: String,
    pub template_span: Span,
    pub span: Span,
    /// #1888: the doc above the entry, in either form.
    pub documentation: Option<Doc>,
}

/// A capability declaration (v0.5 §3.3). Capabilities are interface-like
/// contracts for external dependencies, used inside contexts. They may only
/// appear inside a `context` declaration.
#[derive(Debug, Clone)]
pub struct CapabilityDecl {
    pub name: Ident,
    /// Empty for a derived capability ([`CapabilityDecl::derived`]), whose
    /// operations are its base's; the checker resolves them.
    pub ops: Vec<CapabilityOp>,
    /// Standard-library S4a (#1966): `capability Sessions = Kv @option(…)`, a
    /// distinct instance of a platform capability the unit consumes. `None` for
    /// the braced `capability X { fn … }` form.
    pub derived: Option<DerivedCapability>,
    pub documentation: Option<Doc>,
    pub span: Span,
    /// #1756: comments before the closing `}`, an orphaned doc block among
    /// them, so the formatter keeps them.
    pub trailing_comments: Vec<Comment>,
    pub trivia: Trivia,
}

/// The `= Base @option(…)*` of a derived capability (S4a, #1966): a new
/// capability name whose operations are those of `base`, a platform capability
/// the unit selects with `consumes U { Base }`, provided by the platform
/// adapter's own provider bound to this instance.
#[derive(Debug, Clone)]
pub struct DerivedCapability {
    /// The base capability, by its flattened (bare) name.
    pub base: Ident,
    /// Creation options for the instance, checked against the base kind's
    /// closed set.
    pub annotations: Vec<Annotation>,
}

/// One operation in a capability (signature only; no body).
#[derive(Debug, Clone)]
pub struct CapabilityOp {
    pub name: Ident,
    /// #926: `[T, …]` type parameters on the op itself; empty for a
    /// non-generic op. Resolved only from an explicit type argument at the
    /// call site (`Cap.op[Some](…)`) — never inferred.
    pub type_params: Vec<TypeParam>,
    pub params: Vec<Param>,
    pub return_type: TypeRef,
    /// Typed capability reads (#3458): `@name(arg)` annotations after the
    /// return type. Internal to the standard library: the checker refuses any
    /// outside a first-party unit (`bynk.generics.internal_op_annotation`).
    pub annotations: Vec<Annotation>,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// A provider declaration (v0.5 §3.4). Supplies an implementation for a
/// capability.
#[derive(Debug, Clone)]
pub struct ProviderDecl {
    /// The capability being implemented.
    pub capability: Ident,
    /// The provider's identifier (used in tests/config to select impls).
    pub provider_name: Ident,
    /// v0.12: capabilities this provider depends on (`provides X = Impl given
    /// Y, Z { … }`). The provider's operation bodies may use these. v0.15:
    /// a dependency may be a cross-context capability (`given B.Cap`).
    pub given: Vec<CapRef>,
    pub ops: Vec<ProviderOp>,
    /// v0.17: an *external* provider — `provides Cap = Name` with **no** brace
    /// block — inside an adapter, supplied by the adapter's binding rather than
    /// a Bynk body. When `true`, `ops` is empty and the emitter produces no
    /// class. The absence of the brace block (not an empty one) is the signal.
    pub external: bool,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// One operation in a provider (signature plus body).
#[derive(Debug, Clone)]
pub struct ProviderOp {
    pub name: Ident,
    pub params: Vec<Param>,
    pub return_type: TypeRef,
    pub body: Block,
    pub span: Span,
    pub trivia: Trivia,
}

/// A service declaration (v0.5 §3.5). Services are the boundary interface
/// of a context.
#[derive(Debug, Clone)]
pub struct ServiceDecl {
    pub name: Ident,
    /// The protocol the service conforms to, from the `from <protocol>` header
    /// clause (v0.44). `Call` when there is no clause.
    pub protocol: ServiceProtocol,
    /// The optional service-level `by` default (v0.155) — a `by <Actor>` clause on
    /// the service header, `service Api from http by v: Visitor { … }`. Every
    /// handler that omits its own `by` inherits this one (injected by the
    /// normalization pass). `None` when absent — handlers then fall back to the
    /// per-protocol default actor (HTTP/WebSocket have none, so `by` stays
    /// mandatory there). The "public / bearer-authed" fact is usually a service
    /// fact, so this removes the per-handler repetition.
    pub default_by: Option<ByClause>,
    /// The optional service-level `given` default (v0.155) — a `given C1, C2`
    /// clause on the service header, following the `by` default. Every handler
    /// that declares no `given` of its own inherits this list. Empty when absent.
    pub default_given: Vec<CapRef>,
    /// The optional cross-origin (CORS) policy (v0.131, ADR 0159) — a `cors { }`
    /// section in the service body, only meaningful on a `from http` service.
    /// `None` when absent (same-origin default, byte-for-byte unchanged output).
    pub cors: Option<CorsPolicy>,
    /// The optional security-headers policy (v0.141, ADR 0164) — a `security { }`
    /// section in the service body, only meaningful on a `from http` service.
    /// `None` when absent, but unlike `cors` the *absence* still stamps the safe
    /// defaults (`nosniff` on) — the emitter synthesises a default policy for every
    /// `from http` service, so `None` here means "defaults", not "no headers".
    pub security: Option<SecurityPolicy>,
    /// The optional request-body-size policy (v0.142, ADR 0165) — a `limits { }`
    /// section in the service body, only meaningful on a `from http` service. It
    /// declares a per-service `maxBody` ceiling (in bytes) for the service's
    /// body-taking routes; a route may override it with `@limit(maxBody: …)`.
    /// `None` when absent (no cap — byte-for-byte unchanged output, the opt-in
    /// CORS posture, not the `security` default-on posture).
    pub limits: Option<LimitsPolicy>,
    /// The optional response-JSON policy (#2858) — a `json { options: plain }`
    /// section in the service body, only meaningful on a `from http` service.
    /// `None` (or `options: tagged`) keeps Bynk's tagged `Option` encoding in
    /// response bodies, byte-for-byte unchanged; a route's `@json(options:)`
    /// overrides it.
    pub json: Option<JsonPolicy>,
    /// The optional error-body policy (#3916) — an `errors { format: problem }`
    /// section in the service body, only meaningful on a `from http` service.
    /// `None` (or `format: bynk`) keeps Bynk's own error bodies, byte-for-byte
    /// unchanged; a route's `@errors(format:)` overrides it.
    pub errors: Option<ErrorsPolicy>,
    /// The optional consumer delivery policy (#3877) — a `delivery { }` section
    /// in the service body, only meaningful on a `from queue` service. `None`
    /// keeps Cloudflare's defaults, except that a missing dead-letter queue is
    /// warned about (`bynk.queue.no_dead_letter`).
    pub delivery: Option<DeliveryPolicy>,
    /// The optional email fallback (#3885) — a `fallback { forward: "<address>" }` section a
    /// `from email` service may declare: mail its handler faulted on, or that could not be
    /// parsed, is forwarded there instead of rejected. Validated by the checker.
    pub fallback: Option<FallbackPolicy>,
    pub handlers: Vec<Handler>,
    pub documentation: Option<Doc>,
    pub span: Span,
    /// #1756: comments before the closing `}`, an orphaned doc block among
    /// them, so the formatter keeps them.
    pub trailing_comments: Vec<Comment>,
    pub trivia: Trivia,
}

/// A cross-origin resource-sharing policy on a `from http` service (v0.131,
/// ADR 0159): the `cors { }` section in the service body. Parsed leniently as a
/// list of `name: value` fields (the grammar accepts any field name — an unknown
/// one is a checker diagnostic, per the `@`-annotation precedent, ADR 0111), and
/// interpreted through the typed accessors below.
///
/// `Access-Control-Allow-Methods` is deliberately **not** a field — it is derived
/// from the service's routes at emit time (the routes already enumerate the
/// methods; a restated list would drift). Likewise `Allow-Headers` defaults to
/// `content-type` (+ `Authorization` when a Bearer route exists) and is only
/// stored here when the author overrides it.
#[derive(Debug, Clone)]
pub struct CorsPolicy {
    /// The `cors { }` fields as written, in source order. Field names are
    /// validated against the closed set (`origins`/`headers`/`expose`/
    /// `credentials`/`maxAge`) by the checker, not the parser.
    pub fields: Vec<CorsField>,
    pub span: Span,
    /// #1786: comments before the closing `}`, an orphaned doc block among
    /// them.
    pub trailing_comments: Vec<Comment>,
    pub trivia: Trivia,
}

/// One `name: value` field inside a `cors { }` policy (v0.131).
#[derive(Debug, Clone)]
pub struct CorsField {
    pub name: Ident,
    pub value: Expr,
    pub span: Span,
    /// #1786: the field's own comments, above it and at the end of its line.
    pub trivia: Trivia,
}

impl CorsPolicy {
    /// The raw value expression for a field, by name (the last one wins if a
    /// field is repeated — the checker flags the duplicate separately).
    pub fn field(&self, name: &str) -> Option<&Expr> {
        self.fields
            .iter()
            .rev()
            .find(|f| f.name.name == name)
            .map(|f| &f.value)
    }

    /// The allowed origins — the string literals of the `origins:` list. An
    /// absent or malformed field yields an empty list (the checker has already
    /// reported the shape error; the emitter fails closed on an empty list).
    pub fn origins(&self) -> Vec<String> {
        Self::str_list(self.field("origins")).unwrap_or_default()
    }

    /// `true` iff `origins` is exactly the wildcard `["*"]`.
    pub fn is_wildcard(&self) -> bool {
        let os = self.origins();
        os.len() == 1 && os[0] == "*"
    }

    /// Whether credentialed requests are allowed (`credentials: true`); defaults
    /// to `false` when the field is absent.
    pub fn credentials(&self) -> bool {
        matches!(
            self.field("credentials").map(|e| &e.kind),
            Some(ExprKind::BoolLit(true))
        )
    }

    /// The explicit `Access-Control-Allow-Headers` override, if the author gave
    /// a `headers:` list; `None` leaves the emitter to apply its smart default.
    pub fn allow_headers(&self) -> Option<Vec<String>> {
        self.field("headers").and_then(Self::str_list_of)
    }

    /// #3925: the `expose:` header names the author listed, in order (empty when
    /// the field is absent or malformed; the checker has reported the shape).
    pub fn expose_headers(&self) -> Vec<String> {
        self.field("expose")
            .and_then(Self::str_list_of)
            .unwrap_or_default()
    }

    /// #3925: `true` iff `expose` is exactly the wildcard `["*"]`.
    pub fn is_wildcard_expose(&self) -> bool {
        self.expose_headers() == ["*"]
    }

    /// The `Access-Control-Max-Age` in whole seconds, if a `maxAge:` duration was
    /// given; `None` leaves the header off (the browser default).
    pub fn max_age_secs(&self) -> Option<i64> {
        match self.field("maxAge").map(|e| &e.kind) {
            Some(ExprKind::DurationLit { millis, .. }) => Some(millis / 1_000),
            _ => None,
        }
    }

    /// Interpret an expression as a list of string literals, if it is one.
    fn str_list(expr: Option<&Expr>) -> Option<Vec<String>> {
        expr.and_then(Self::str_list_of)
    }

    fn str_list_of(expr: &Expr) -> Option<Vec<String>> {
        match &expr.kind {
            ExprKind::ListLit(items, ..) => items
                .iter()
                .map(|e| match &e.kind {
                    ExprKind::StrLit(s, ..) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => None,
        }
    }
}

/// A security-headers policy on a `from http` service (v0.141, ADR 0164): the
/// `security { }` section in the service body. Parsed leniently as a list of
/// `name: value` fields (an unknown one is a checker diagnostic, per the CORS /
/// `@`-annotation precedent) and interpreted through the typed accessors below.
///
/// The closed set is `nosniff` (a `Bool`, default `true` — stamps
/// `X-Content-Type-Options: nosniff`) and `hsts` (a positive `Duration`, opt-in —
/// stamps `Strict-Transport-Security: max-age=…`). Unlike `cors`, the *safe*
/// header is on by default: a `from http` service with no `security { }` still
/// stamps `nosniff`, because a security header you have to remember to switch on
/// is the one you forget (ADR 0164 DECISION A).
#[derive(Debug, Clone)]
pub struct SecurityPolicy {
    /// The `security { }` fields as written, in source order. Field names are
    /// validated against the closed set (`hsts`/`nosniff`) by the checker, not
    /// the parser.
    pub fields: Vec<SecurityField>,
    pub span: Span,
    /// #1786: comments before the closing `}`, an orphaned doc block among
    /// them.
    pub trailing_comments: Vec<Comment>,
    pub trivia: Trivia,
}

/// One `name: value` field inside a `security { }` policy (v0.141).
#[derive(Debug, Clone)]
pub struct SecurityField {
    pub name: Ident,
    pub value: Expr,
    pub span: Span,
    /// #1786: the field's own comments, above it and at the end of its line.
    pub trivia: Trivia,
}

impl SecurityPolicy {
    /// The raw value expression for a field, by name (the last one wins if a
    /// field is repeated — the checker flags the duplicate separately).
    pub fn field(&self, name: &str) -> Option<&Expr> {
        self.fields
            .iter()
            .rev()
            .find(|f| f.name.name == name)
            .map(|f| &f.value)
    }

    /// Whether `X-Content-Type-Options: nosniff` is stamped. Defaults to `true`
    /// (the safe default, ADR 0164 DECISION A); only an explicit `nosniff: false`
    /// opts out. A malformed value has already been reported by the checker; it
    /// falls back to the safe default here.
    pub fn nosniff(&self) -> bool {
        !matches!(
            self.field("nosniff").map(|e| &e.kind),
            Some(ExprKind::BoolLit(false))
        )
    }

    /// The `Strict-Transport-Security` `max-age` in whole seconds, if the author
    /// opted in with an `hsts:` duration; `None` leaves HSTS off (the default —
    /// HSTS pins the browser to HTTPS and is a deliberate opt-in, DECISION A).
    pub fn hsts_max_age_secs(&self) -> Option<i64> {
        match self.field("hsts").map(|e| &e.kind) {
            Some(ExprKind::DurationLit { millis, .. }) => Some(millis / 1_000),
            _ => None,
        }
    }

    /// #3923: the `frameAncestors` entries as written (exact origins, `"self"`, or
    /// `"*"`), if the field is a list of string literals; `None` when absent or
    /// malformed (the checker has already reported it).
    pub fn frame_ancestors(&self) -> Option<Vec<String>> {
        match &self.field("frameAncestors")?.kind {
            ExprKind::ListLit(items, ..) => items
                .iter()
                .map(|i| match &i.kind {
                    ExprKind::StrLit(s, ..) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => None,
        }
    }

    /// #3923: the `referrerPolicy` identifier as written (camel case), if present.
    pub fn referrer_policy(&self) -> Option<&str> {
        match &self.field("referrerPolicy")?.kind {
            ExprKind::Ident(id) => Some(id.name.as_str()),
            _ => None,
        }
    }

    /// #3927 (§12): whether `csp` is the identifier `computed`, the policy the compiler makes from
    /// the inline code of the service's pages.
    pub fn csp_computed(&self) -> bool {
        matches!(self.field("csp").map(|e| &e.kind), Some(ExprKind::Ident(id)) if id.name == "computed")
    }

    /// #3923: the verbatim `csp` policy, if the field is a string literal.
    pub fn csp(&self) -> Option<&str> {
        match &self.field("csp")?.kind {
            ExprKind::StrLit(s, ..) => Some(s.as_str()),
            _ => None,
        }
    }
}

/// #3923: the `referrerPolicy` values, as `(written in Bynk, sent as the header)`.
/// The standard Referrer-Policy tokens, in camel case.
pub const REFERRER_POLICIES: &[(&str, &str)] = &[
    ("noReferrer", "no-referrer"),
    ("noReferrerWhenDowngrade", "no-referrer-when-downgrade"),
    ("origin", "origin"),
    ("originWhenCrossOrigin", "origin-when-cross-origin"),
    ("sameOrigin", "same-origin"),
    ("strictOrigin", "strict-origin"),
    (
        "strictOriginWhenCrossOrigin",
        "strict-origin-when-cross-origin",
    ),
    ("unsafeUrl", "unsafe-url"),
];

/// #3923: the `Referrer-Policy` an HTML response gets when `security { }` names none.
pub const DEFAULT_REFERRER_POLICY: &str = "strict-origin-when-cross-origin";

/// A request-body-size policy on a `from http` service (v0.142, ADR 0165): the
/// `limits { }` section in the service body. Parsed leniently as a list of
/// `name: value` fields (an unknown one is a checker diagnostic, per the CORS /
/// `security` / `@`-annotation precedent) and interpreted through the typed
/// accessor below.
///
/// The closed set is `maxBody` — a positive `Int` byte count (there is no byte
/// `Size` literal yet; a `1.mb`-style literal is a named follow-on, the
/// `Duration` playbook). Unlike `security`, this is opt-in: a service with no
/// `limits { }` (and no route `@limit`) has no cap and emits byte-for-byte
/// unchanged output (ADR 0165 DECISION E — the CORS posture).
#[derive(Debug, Clone)]
pub struct LimitsPolicy {
    /// The `limits { }` fields as written, in source order. Field names are
    /// validated against the closed set (`maxBody`) by the checker, not the
    /// parser.
    pub fields: Vec<LimitsField>,
    pub span: Span,
    /// #1786: comments before the closing `}`, an orphaned doc block among
    /// them.
    pub trailing_comments: Vec<Comment>,
    pub trivia: Trivia,
}

/// One `name: value` field inside a `limits { }` policy (v0.142).
#[derive(Debug, Clone)]
pub struct LimitsField {
    pub name: Ident,
    pub value: Expr,
    pub span: Span,
    /// #1786: the field's own comments, above it and at the end of its line.
    pub trivia: Trivia,
}

impl LimitsPolicy {
    /// The raw value expression for a field, by name (the last one wins if a
    /// field is repeated — the checker flags the duplicate separately).
    pub fn field(&self, name: &str) -> Option<&Expr> {
        self.fields
            .iter()
            .rev()
            .find(|f| f.name.name == name)
            .map(|f| &f.value)
    }

    /// The service-wide maximum request-body size in bytes, if the author gave a
    /// positive `maxBody:` `Int` literal; `None` leaves the service without a
    /// default cap. A malformed or non-positive value has already been reported
    /// by the checker; it falls back to `None` here (no cap).
    pub fn max_body(&self) -> Option<i64> {
        match self.field("maxBody").map(|e| &e.kind) {
            Some(ExprKind::IntLit { value, .. }) if *value > 0 => Some(*value),
            _ => None,
        }
    }

    /// #3905: a `from websocket` service's `maxFrame`, the largest frame in bytes the Durable Object
    /// reads or sends; [`DEFAULT_MAX_FRAME`] when the author gave none. A malformed value has been
    /// reported by the checker and falls back to the default.
    pub fn max_frame(&self) -> i64 {
        match self.field("maxFrame").map(|e| &e.kind) {
            Some(ExprKind::IntLit { value, .. }) if (1..=MAX_FRAME_CEILING).contains(value) => {
                *value
            }
            _ => DEFAULT_MAX_FRAME,
        }
    }

    /// #3276: the service-wide per-file ceiling of a `@multipart` route, in bytes
    /// (`maxFile:`); `None` leaves a file part bounded by the body cap alone.
    pub fn max_file(&self) -> Option<i64> {
        match self.field("maxFile").map(|e| &e.kind) {
            Some(ExprKind::IntLit { value, .. }) if *value > 0 => Some(*value),
            _ => None,
        }
    }

    /// #3276: the service-wide ceiling on the parts of one `@multipart` request
    /// (`maxParts:`); `None` takes [`DEFAULT_MAX_PARTS`].
    pub fn max_parts(&self) -> Option<i64> {
        match self.field("maxParts").map(|e| &e.kind) {
            Some(ExprKind::IntLit { value, .. }) if *value > 0 => Some(*value),
            _ => None,
        }
    }
}

/// #3905: the frame size, in bytes (1 MiB), a `from websocket` service reads and sends when no
/// `limits { maxFrame }` says otherwise.
pub const DEFAULT_MAX_FRAME: i64 = 1_048_576;

/// #3905: the largest `maxFrame` a service may declare, in bytes (32 MiB): Cloudflare's own limit on
/// an inbound message, which it closes with `1009` above it.
pub const MAX_FRAME_CEILING: i64 = 33_554_432;

/// #3276: the parts a `@multipart` request may carry when no `maxParts` says
/// otherwise.
pub const DEFAULT_MAX_PARTS: i64 = 64;

/// #3921: the request-body ceiling, in bytes (1 MiB), of an HTTP route that takes a
/// `body` when neither `@limit(maxBody:)` nor the service's `limits { maxBody }`
/// says otherwise. It is the cross-context call wire's own cap.
pub const DEFAULT_MAX_BODY: i64 = 1_048_576;

/// #3921: the largest `maxBody` a literal may declare, in bytes (500 MB, the
/// request-body ceiling of the largest Cloudflare plan). There is no "unlimited".
pub const MAX_BODY_CEILING: i64 = 524_288_000;

/// How an `Option` is written in an HTTP response body (#2858).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JsonOptions {
    /// Bynk's tagged form: `{"kind": "Some", "value": v}` / `{"kind": "None"}`.
    #[default]
    Tagged,
    /// Plain JSON: `Some(v)` is `v` and `None` is `null`.
    Plain,
}

impl JsonOptions {
    /// Read a bare `tagged` / `plain` identifier, the value of `options:`.
    pub fn from_expr(e: &Expr) -> Option<JsonOptions> {
        match &e.kind {
            ExprKind::Ident(n) if n.name == "tagged" => Some(JsonOptions::Tagged),
            ExprKind::Ident(n) if n.name == "plain" => Some(JsonOptions::Plain),
            _ => None,
        }
    }
}

/// A response-JSON policy on a `from http` service (#2858): the
/// `json { }` section in the service body. Parsed leniently as a list of
/// `name: value` fields (as `limits { }`); the closed set is `options`, whose
/// value is the bare identifier `tagged` or `plain`.
#[derive(Debug, Clone)]
pub struct JsonPolicy {
    pub fields: Vec<JsonField>,
    pub span: Span,
    pub trailing_comments: Vec<Comment>,
    pub trivia: Trivia,
}

/// One `name: value` field inside a `json { }` policy.
#[derive(Debug, Clone)]
pub struct JsonField {
    pub name: Ident,
    pub value: Expr,
    pub span: Span,
    pub trivia: Trivia,
}

impl JsonPolicy {
    pub fn field(&self, name: &str) -> Option<&Expr> {
        self.fields
            .iter()
            .rev()
            .find(|f| f.name.name == name)
            .map(|f| &f.value)
    }

    /// The service-wide `options:` mode; a malformed value (already reported by
    /// the checker) reads as the default, tagged.
    pub fn options(&self) -> JsonOptions {
        self.field("options")
            .and_then(JsonOptions::from_expr)
            .unwrap_or_default()
    }
}

/// The shape of an error response body (#3916).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ErrorFormat {
    /// Bynk's own bodies: `{ "error": message }` from a variant and
    /// `{ "kind": …, "details": … }` from a router rejection.
    #[default]
    Bynk,
    /// RFC 9457 `application/problem+json`.
    Problem,
}

impl ErrorFormat {
    /// Read a bare `bynk` / `problem` identifier, the value of `format:`.
    pub fn from_expr(e: &Expr) -> Option<ErrorFormat> {
        match &e.kind {
            ExprKind::Ident(n) if n.name == "bynk" => Some(ErrorFormat::Bynk),
            ExprKind::Ident(n) if n.name == "problem" => Some(ErrorFormat::Problem),
            _ => None,
        }
    }
}

/// An error-body policy on a `from http` service (#3916): the `errors { }`
/// section in the service body. Parsed leniently as a list of `name: value`
/// fields (as `json { }`); the closed set is `format`, whose value is the bare
/// identifier `bynk` or `problem`.
#[derive(Debug, Clone)]
pub struct ErrorsPolicy {
    pub fields: Vec<ErrorsField>,
    pub span: Span,
    pub trailing_comments: Vec<Comment>,
    pub trivia: Trivia,
}

/// One `name: value` field inside an `errors { }` policy.
#[derive(Debug, Clone)]
pub struct ErrorsField {
    pub name: Ident,
    pub value: Expr,
    pub span: Span,
    pub trivia: Trivia,
}

impl ErrorsPolicy {
    pub fn field(&self, name: &str) -> Option<&Expr> {
        self.fields
            .iter()
            .rev()
            .find(|f| f.name.name == name)
            .map(|f| &f.value)
    }

    /// The service-wide `format:`; a malformed value (already reported by the
    /// checker) reads as the default, `bynk`.
    pub fn format(&self) -> ErrorFormat {
        self.field("format")
            .and_then(ErrorFormat::from_expr)
            .unwrap_or_default()
    }
}

/// The shape a route's error bodies are written in: its own
/// `@errors(format:)` wins over the service's `errors { format: }`, which wins
/// over Bynk's own bodies.
pub fn effective_error_format(service: Option<&ErrorsPolicy>, h: &Handler) -> ErrorFormat {
    h.error_format()
        .or_else(|| service.map(ErrorsPolicy::format))
        .unwrap_or_default()
}

/// A queue consumer's delivery policy (#3877): the `delivery { }` section in a
/// `from queue` service body. Parsed leniently as a list of `name: value` fields
/// (as `limits { }`); the checker validates the closed key set, the value shapes
/// and the ranges.
#[derive(Debug, Clone)]
pub struct DeliveryPolicy {
    pub fields: Vec<DeliveryField>,
    pub span: Span,
    pub trailing_comments: Vec<Comment>,
    pub trivia: Trivia,
}

/// One `name: value` field inside a `delivery { }` policy.
#[derive(Debug, Clone)]
pub struct DeliveryField {
    pub name: Ident,
    pub value: Expr,
    pub span: Span,
    pub trivia: Trivia,
}

/// An email service's fallback (#3885): the `fallback { }` section in a `from email` service body.
/// Fields are parsed as `name: expr` pairs (as `delivery { }`); the checker validates the closed
/// key set (`forward`), the address and the protocol.
#[derive(Debug, Clone)]
pub struct FallbackPolicy {
    pub fields: Vec<FallbackField>,
    pub span: Span,
    pub trailing_comments: Vec<Comment>,
    pub trivia: Trivia,
}

impl FallbackPolicy {
    /// The raw value expression for a field, by name (the last one wins if a field is repeated;
    /// the checker flags the duplicate).
    pub fn field(&self, name: &str) -> Option<&Expr> {
        self.fields
            .iter()
            .rev()
            .find(|f| f.name.name == name)
            .map(|f| &f.value)
    }
}

/// One `name: value` field inside a `fallback { }` policy.
#[derive(Debug, Clone)]
pub struct FallbackField {
    pub name: Ident,
    pub value: Expr,
    pub span: Span,
    pub trivia: Trivia,
}

/// What a `deadLetter:` key says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeadLetter<'a> {
    /// Messages that reach the retry limit are written to this queue.
    Queue(&'a str),
    /// `None`: the author chose, deliberately, to let them be deleted.
    Deleted,
}

impl DeliveryPolicy {
    /// The value of the last field named `name` (a repeat is flagged by the
    /// checker).
    pub fn field(&self, name: &str) -> Option<&Expr> {
        self.fields
            .iter()
            .rev()
            .find(|f| f.name.name == name)
            .map(|f| &f.value)
    }

    fn int(&self, name: &str) -> Option<i64> {
        match self.field(name).map(|e| &e.kind) {
            Some(ExprKind::IntLit { value, .. }) => Some(*value),
            _ => None,
        }
    }

    fn secs(&self, name: &str) -> Option<i64> {
        match self.field(name).map(|e| &e.kind) {
            Some(ExprKind::DurationLit { millis, .. }) if millis % 1_000 == 0 => {
                Some(millis / 1_000)
            }
            _ => None,
        }
    }

    /// `retries:`, the consumer's `max_retries`. Malformed values were reported
    /// by the checker and read as unset here.
    pub fn retries(&self) -> Option<i64> {
        self.int("retries").filter(|n| (0..=100).contains(n))
    }

    /// `retryDelay:` in whole seconds.
    pub fn retry_delay_secs(&self) -> Option<i64> {
        self.secs("retryDelay").filter(|n| (0..=86_400).contains(n))
    }

    /// `batchSize:`, the consumer's `max_batch_size`.
    pub fn batch_size(&self) -> Option<i64> {
        self.int("batchSize").filter(|n| (1..=100).contains(n))
    }

    /// `batchWait:` in whole seconds, the consumer's `max_batch_timeout`.
    pub fn batch_wait_secs(&self) -> Option<i64> {
        self.secs("batchWait").filter(|n| (0..=60).contains(n))
    }

    /// `concurrency:`, the consumer's `max_concurrency`.
    pub fn concurrency(&self) -> Option<i64> {
        self.int("concurrency").filter(|n| (1..=250).contains(n))
    }

    /// `deadLetter:`, `None` when the key is absent or malformed.
    pub fn dead_letter(&self) -> Option<DeadLetter<'_>> {
        match self.field("deadLetter").map(|e| &e.kind) {
            Some(ExprKind::StrLit(s, ..)) => Some(DeadLetter::Queue(s)),
            Some(ExprKind::None) => Some(DeadLetter::Deleted),
            _ => None,
        }
    }
}

/// The mode a route's response body is written in: its own `@json(options:)`
/// wins over the service's `json { options: }`, which wins over the tagged
/// default.
pub fn effective_json_options(service: Option<&JsonPolicy>, h: &Handler) -> JsonOptions {
    h.json_options()
        .or_else(|| service.map(JsonPolicy::options))
        .unwrap_or_default()
}

/// The protocol a service conforms to — declared on the header via
/// `from <protocol>` (v0.44). `Call` is the default (no `from` clause): a
/// contract-mediated internal-RPC surface, not a wire protocol. Multi-endpoint
/// protocols (`Http`, `Cron`) carry no binding — the endpoint lives on each
/// handler; single-binding `Queue` carries its queue name.
#[derive(Debug, Clone)]
pub enum ServiceProtocol {
    /// No `from` clause: the service holds `on call` handlers only.
    Call,
    /// `from http` — many routes; each handler is `on <Method>("route")`.
    Http,
    /// `from cron` — many schedules; each handler is `on schedule("expr")`.
    Cron,
    /// `from queue("name")` — one bound queue; handlers are `on message(...)`.
    Queue { name: String },
    /// `from websocket(in: ClientFrame, out: ServerFrame)` — a held WebSocket
    /// connection (v0.103, real-time track slice 3). `in_type` is the inbound
    /// frame type (client→server, decoded and routed as typed agent messages);
    /// `out_type` is the server→client frame type the held `Connection[out_type]`
    /// carries. The service holds exactly one `on open` handler (edge auth via
    /// `by`, then transfer of the connection to an agent).
    WebSocket { in_type: TypeRef, out_type: TypeRef },
    /// `from Events(E)` or `from Events(E { field: value, .. })`, optionally
    /// followed by `via schema(N)` — a subscriber to event type `E`,
    /// optionally filtered by a structural payload pattern (Events track,
    /// slice 0 spine #936; the pattern is slice 1) and/or the envelope's
    /// `schemaVersion` (slice 4). `Events`, capitalised, is matched as plain
    /// `Ident` text the same way `websocket` is — it names the `Events`
    /// capability directly (every first-party capability is already an
    /// unreserved PascalCase identifier), not a built-in type name, so no
    /// lexer reservation. `pattern` and `schema_dispatch` are independent:
    /// a service may carry either, both, or neither.
    Events {
        event_type: TypeRef,
        pattern: Option<EventPattern>,
        schema_dispatch: Option<SchemaDispatch>,
    },
    /// `from email("support@shop.example")` or `from email("*@shop.example")` —
    /// inbound email (#3328, ADR 0079's seventh member). `address` is the
    /// literal recipient address this service claims, or `*@domain` for the
    /// domain's catch-all. `email` is a contextual identifier, matched as plain
    /// `Ident` text the way `websocket` is, so no lexer reservation. The
    /// service's handler is `on message(mail: InboundEmail) ->
    /// Effect[EmailVerdict]`. #3889: `address_const` is the constant the header
    /// named, `from email(Support)`; the resolution pass fills `address` with the
    /// literal it denotes, so every later reader sees the literal.
    Email {
        address: String,
        address_const: Option<AddressConst>,
    },
    /// `from tail` — the Worker's `tail` export (Tail Workers, #3517 slice 1): the platform hands the
    /// service the outcome, logs and exceptions of the producer Workers that name its Worker as a tail
    /// consumer (`[deploy] tail_consumers`). `tail` is a contextual identifier, matched as plain `Ident`
    /// text the way `email` is, so no lexer reservation. The service's one handler is
    /// `on trace(events: List[TraceEvent]) -> Effect[()]`, with no `by` clause (the platform is the origin,
    /// as for `from cron`). A context holds at most one `from tail` service.
    Tail,
}

/// An agent declaration (v0.5 §3.6). Agents are state-bearing entities
/// with their own handlers.
#[derive(Debug, Clone)]
pub struct AgentDecl {
    pub name: Ident,
    /// #3932: `@busyAfter(5.seconds)`, written immediately before `agent`. The
    /// checker restricts which annotations apply.
    pub annotations: Vec<Annotation>,
    /// State-migrations S3 (#2248): `agent New replaces Old` — the class
    /// `Old` is renamed to this one, its stored data moving with it.
    pub replaces: Option<Ident>,
    /// `key id: Type` — the identifier-typed value identifying instances.
    pub key_name: Ident,
    pub key_type: TypeRef,
    /// #1788: comments above the `key` line and at its end. A comment on the
    /// agent's `{` line leads the key too.
    pub key_trivia: Trivia,
    /// `store` fields (v0.81, storage track) — each an access-pattern slot of a
    /// declared storage kind (`Cell`/`Map`/…). The successor to the removed
    /// `state { }` record (ADR 0108); every agent declares its state this way.
    pub store_fields: Vec<StoreField>,
    /// Invariants (v0.80 §14) — universally-quantified predicates over the
    /// agent's `store` fields. The phase sits between the fields and the
    /// handlers; each is checked against the state staged by a handler's writes
    /// before it commits.
    pub invariants: Vec<Invariant>,
    /// Step invariants (v0.116 §, testing track slice 4) — named predicates over
    /// the pre-/post-commit state *pair* (`old`/`new`), checked at the commit
    /// boundary beside [`invariants`], from the second commit onward. Widen the
    /// invariant subject from a snapshot to a step (ADR 0144 — one predicate
    /// surface).
    ///
    /// [`invariants`]: AgentDecl::invariants
    pub transitions: Vec<Transition>,
    /// State-migrations S2 (#2224, track §3.3): `migrate from N (old: T) { … }`
    /// steps, each carrying a stored record from lock version `N` to the
    /// current shape. Declared in the phase beside invariants and transitions.
    pub migrations: Vec<MigrateDecl>,
    pub handlers: Vec<Handler>,
    pub documentation: Option<Doc>,
    pub span: Span,
    /// #1756: comments before the closing `}`, an orphaned doc block among
    /// them, so the formatter keeps them.
    pub trailing_comments: Vec<Comment>,
    pub trivia: Trivia,
}

impl AgentDecl {
    /// #5733: the agent's `on timer` handlers, in declaration order.
    pub fn timers(&self) -> impl Iterator<Item = &Handler> {
        self.handlers.iter().filter(|h| h.is_timer())
    }

    pub fn has_timers(&self) -> bool {
        self.timers().next().is_some()
    }
}

/// A migration step (state-migrations S2, #2224): `migrate from N (old: T) {
/// … }`. `old` names a record type declaring the version-`N` fields the step
/// reads; the body assigns current `store` fields with record-literal
/// semantics (each at most once, order-free, a bare field reads its carried
/// value) and acknowledges removed or uncovered fields with `drop`.
#[derive(Debug, Clone)]
pub struct MigrateDecl {
    /// The `migrate` keyword.
    pub keyword: Span,
    /// The lock version `N` this step reads, and its literal's span.
    pub from: i64,
    pub from_span: Span,
    /// `(old: T)` — absent for a step that reads nothing.
    pub old: Option<MigrateOld>,
    pub items: Vec<MigrateItem>,
    /// #1756-style: comments before the body's closing `}`.
    pub trailing_comments: Vec<Comment>,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// A step's `(old: T)` parameter.
#[derive(Debug, Clone)]
pub struct MigrateOld {
    pub name: Ident,
    pub type_ref: TypeRef,
}

/// One item of a migration step's body.
// A step holds a handful of items, so the size gap between `Let`/`Assign` and
// the small `Drop` costs nothing worth boxing every consumer's match for.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum MigrateItem {
    /// `let x = e` — a pure local binding, visible to later items.
    Let(LetStmt),
    /// `f := e` — the current `store` field `f` takes `e`.
    Assign(AssignStmt),
    /// `drop f` — the stored value of `f` is discarded on purpose.
    Drop(MigrateDrop),
}

/// `drop f` inside a migration step.
#[derive(Debug, Clone)]
pub struct MigrateDrop {
    pub keyword: Span,
    pub field: Ident,
    pub span: Span,
    pub trivia: Trivia,
}

/// A `store` field (v0.81, storage track). Each is an access-pattern slot of a
/// declared storage kind: `store <name>: <Kind>[…] [@annotations] [= <init>]`.
/// The kind and its element type are carried as an ordinary [`TypeRef`]
/// (`Cell[Int]`, `Map[K, V]`); the checker restricts which heads are storage
/// kinds. Access-pattern annotations (`@indexed`, …) parse into [`annotations`]
/// (v0.85, ADR 0111); the checker validates them against the closed registry.
///
/// [`annotations`]: StoreField::annotations
#[derive(Debug, Clone)]
pub struct StoreField {
    pub name: Ident,
    /// The storage kind and its element type(s): `Cell[Int]`, `Map[K, V]`. A
    /// dedicated [`StoreKind`] rather than a [`TypeRef`] — storage kinds are not
    /// value types, and the checker dispatches kind-aware operations on the head.
    pub kind: StoreKind,
    /// Storage annotations on the field (v0.85, ADR 0111): `@ttl(5.minutes)`,
    /// `@indexed(by: orderId)`. Parsed in declaration order (after the kind,
    /// before the initialiser); the checker validates names against the closed
    /// registry and gates each to the slice that implements it.
    pub annotations: Vec<Annotation>,
    /// #3793: `store name: Kind[T] replaces old` — the field was renamed from `old`, so its
    /// stored value is read under the old name until the next commit writes the new one.
    pub replaces: Option<Ident>,
    /// The fresh-key initial value (`= expr`), if given — same disposition as a
    /// `state` field's initialiser (ADRs 0003/0004 carry forward).
    pub init: Option<Expr>,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// A storage annotation on a `store` field (v0.85, storage track; ADR 0111):
/// `@<name>(<args>)`. The `name` is matched against the closed registry
/// (`@indexed`/`@ttl`/`@retain`/`@bounded`) by the checker; the grammar accepts
/// any identifier so an unknown name is a checker diagnostic, not a parse error.
/// Arguments are compile-time metadata, restricted to literals (and the `by:`
/// field-name labels of `@indexed`) by the checker per ADR 0111 D4.
#[derive(Debug, Clone)]
pub struct Annotation {
    pub name: Ident,
    pub args: Vec<AnnotationArg>,
    pub span: Span,
}

/// A single annotation argument (v0.85; ADR 0111): an optional `label:` followed
/// by a value expression — `by: orderId` (labelled) or `5.minutes` (positional).
/// The value is parsed as an ordinary [`Expr`] so the duration-literal form
/// (`5.minutes`, landing with the `Duration` slice) needs no special grammar;
/// the checker restricts it to a literal where the annotation is functional.
#[derive(Debug, Clone)]
pub struct AnnotationArg {
    pub label: Option<Ident>,
    pub value: Expr,
    pub span: Span,
    /// #3445: set when `value` is the literal a bare constant reference
    /// resolved to (`annotation_consts`), not text the author wrote. `value`
    /// keeps the reference's span, so a diagnostic points where the author can
    /// act; this names the constant and where it is declared.
    pub from_const: Option<ConstRef>,
    /// #3942: the constants a list argument's elements named
    /// (`@allowedRecipients([OpsAddr])`), each with the reference's span, which
    /// the resolved element keeps. Empty for every other argument.
    pub element_consts: Vec<ConstRef>,
}

/// #3445: the constant an annotation argument named before the resolution pass
/// replaced it with the literal it denotes.
#[derive(Debug, Clone)]
pub struct ConstRef {
    /// The reference as written (its span is the argument's).
    pub name: Ident,
    /// The span of the constant's declaration, when it is in the same file as
    /// the reference (a span is an offset into one file); `None` for a constant
    /// from a sibling file or a used commons.
    pub decl_span: Option<Span>,
}

/// #3875: a cron handler's schedule written as the name of a constant,
/// `on schedule(Nightly)`. The resolution pass fills the handler's
/// [`HandlerKind::Cron`] `expr` with the literal the constant denotes, so every
/// later reader sees the resolved text; this keeps the reference (its span, for
/// go-to-definition and rename) and, when the constant was refused, why.
#[derive(Debug, Clone)]
pub struct ScheduleConst {
    /// The reference as written.
    pub name: Ident,
    /// The span of the constant's declaration, when it is in the same file.
    pub decl_span: Option<Span>,
    /// Set by the resolution pass when the name does not denote a schedule.
    pub refusal: Option<ScheduleRefusal>,
}

/// Why a [`ScheduleConst`] was not resolved.
#[derive(Debug, Clone)]
pub enum ScheduleRefusal {
    /// No constant of that name is visible in the unit.
    Unknown,
    /// A constant that is not declared `String` or `CronSchedule`, or whose
    /// initialiser is not a plain literal; the text names its declared type.
    Declared(String),
}

/// #3889: an email service's address written as the name of a constant,
/// `from email(Support)`. The resolution pass fills the protocol's `address`
/// with the literal the constant denotes, so every later reader sees the
/// resolved text; this keeps the reference (its span, for go-to-definition and
/// rename) and, when the constant was refused, why.
#[derive(Debug, Clone)]
pub struct AddressConst {
    /// The reference as written.
    pub name: Ident,
    /// The span of the constant's declaration, when it is in the same file.
    pub decl_span: Option<Span>,
    /// Set by the resolution pass when the name does not denote an address.
    pub refusal: Option<AddressRefusal>,
}

/// Why an [`AddressConst`] was not resolved.
#[derive(Debug, Clone)]
pub enum AddressRefusal {
    /// No constant of that name is visible in the unit.
    Unknown,
    /// A constant that is not declared exactly `String`, or whose initialiser is
    /// not a plain literal; the text names its declared type.
    Declared(String),
}

/// A storage kind applied to its element type(s) (v0.81): `Cell[Int]`,
/// `Map[ReservationId, Reservation]`. The `head` is the kind name (`Cell`,
/// `Map`, `Set`, `Log`, `Queue`, `Cache`); the checker validates it against the
/// closed catalogue. Element types are ordinary [`TypeRef`]s. Refined element
/// types (`Cell[Int where NonNegative]`) ride a later slice (parse_type_ref does
/// not yet accept an inline refinement in type-argument position).
#[derive(Debug, Clone)]
pub struct StoreKind {
    pub head: Ident,
    pub args: Vec<TypeRef>,
    pub span: Span,
}

/// An agent invariant (v0.80 §14). A named predicate over the agent's state
/// fields that must hold of every committed state; a commit that would violate
/// it faults (`InvariantViolation`) before the state is persisted. The
/// predicate references state fields by bare name, mirroring the design-notes
/// worked examples (`status == Paid implies paymentRef.isSome()`).
#[derive(Debug, Clone)]
pub struct Invariant {
    pub name: Ident,
    /// The predicate expression — an ordinary `Bool`-typed expression over the
    /// state fields, plus `implies` and `is`. The parsed-predicate-on-a-
    /// declaration shape mirrors [`ActorRefinement::predicate`].
    pub predicate: Expr,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// An agent step invariant (v0.116 §, testing track slice 4). A named predicate
/// over the *pair* of committed states — the pre-commit `old` and the proposed
/// `new`, each the agent's state record — that must hold of every state move; a
/// commit that would violate it faults (`InvariantViolation`) before the state is
/// persisted, exactly as a snapshot [`Invariant`] does. Widens the invariant
/// subject from a snapshot to a step (ADR 0144 — one predicate surface); the
/// predicate reuses the invariant surface (`implies`/`is`/pure methods) with
/// `old`/`new` bound contextually (`old.status is Paid implies new.status is
/// Paid`).
#[derive(Debug, Clone)]
pub struct Transition {
    pub name: Ident,
    /// The predicate expression — an ordinary `Bool`-typed expression over the
    /// `old` and `new` state records, with `implies`/`is` and pure methods,
    /// mirroring [`Invariant`].
    pub predicate: Expr,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

/// A function contract clause (v0.115 §, testing track slice 3). A named
/// predicate on a `fn` signature — a `requires` (precondition) or `ensures`
/// (postcondition). A contract is the invariant predicate attached to a
/// function (ADR 0144 — one predicate surface): the predicate is a pure `Bool`
/// expression over the parameters (`requires`) or the parameters plus `result`
/// (`ensures`), with `implies`/`is` and pure methods, mirroring [`Invariant`].
/// The name rides the failure report and the redundant-test dedup.
#[derive(Debug, Clone)]
pub struct Contract {
    pub name: Ident,
    /// The predicate expression — an ordinary `Bool`-typed expression over the
    /// parameters (and, for an `ensures`, the contextual `result` binding).
    pub predicate: Expr,
    pub span: Span,
}

/// An actor declaration (v0.45 §3.7). An actor is a nominal *contract type*
/// describing an external party at a boundary — not a runnable entity. A
/// handler consumes an actor on its `by` clause; the boundary verifies the
/// declared `auth` scheme and mints a sealed identity (`name.identity`).
#[derive(Debug, Clone)]
pub struct ActorDecl {
    pub name: Ident,
    /// The authentication scheme from `auth = <Scheme>`, stored as the raw
    /// identifier. The checker classifies it: `None`/`Internal`/`Bearer` are
    /// admitted; `Signature` is reserved-and-rejected
    /// (`bynk.actor.scheme_unsupported`); anything else is
    /// `bynk.actor.unknown_scheme`. `None` for the refinement form.
    pub auth: Option<Ident>,
    /// The scheme's keyed config from `auth = Scheme(key = value, …)` (v0.47
    /// `Bearer(secret = "…")`; v0.51 generalised for `Signature(secret, header,
    /// timestamp?, tolerance?)`). Empty for schemes/forms with no config. The
    /// checker validates which keys each scheme requires/allows.
    pub auth_config: Vec<SchemeArg>,
    /// The optional identity type from `, identity = <T>`. Absent ⇒ the
    /// scheme default (`()` for `None`; a sealed `CallerId` for the `Internal`
    /// `on call` channel, `()` for other `Internal` channels).
    pub identity: Option<TypeRef>,
    /// The refinement form `actor Admin = Base where <predicate>` — narrows a
    /// base actor by an authorisation claim (ADR 0091). The predicate is parsed
    /// as a full expression; a static-semantics rule restricts it to the closed
    /// actor-claim catalogue (`hasClaim`/`claimEquals` over a `Bearer` base;
    /// `bynk.actor.refinement_predicate_unsupported` / `…_base_unsupported`).
    pub refinement: Option<ActorRefinement>,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
    /// #1797: comments above the `auth` entry and at the end of its line. A
    /// comment on the actor's `{` line leads `auth` too. Empty for the
    /// refinement form.
    pub auth_trivia: Trivia,
    /// #1797: comments above the `identity` entry and at the end of its line.
    /// Empty when there is no `identity`.
    pub identity_trivia: Trivia,
    /// The envelope-refinement track (S5, ADR 1205): the `envelope <name>: <T> =
    /// Header("…")` clauses, in source order. Each is a fact about the request, read
    /// after the scheme has verified it. Empty for the refinement form.
    pub envelope: Vec<EnvelopeField>,
    /// The first place the body uses the separators ADR 1204 adds: a newline where a
    /// comma stood, or a separator after the last entry.
    pub open_separator: Option<Span>,
    /// #1797: comments before the actor body's closing `}`.
    pub trailing_comments: Vec<Comment>,
}

/// One `envelope <name>: <Type> = Header("X-Name")` clause of an actor body (S5).
#[derive(Debug, Clone)]
pub struct EnvelopeField {
    pub name: Ident,
    pub type_ref: TypeRef,
    /// The source's name, `Header` being the only one the checker admits (ADR 1205).
    pub source: Ident,
    /// The source's argument, the header's name as a string literal.
    pub source_arg: Expr,
    pub documentation: Option<Doc>,
    pub span: Span,
    /// Comments above the clause and at the end of its line.
    pub trivia: Trivia,
}

impl EnvelopeField {
    /// The header the field is read from, when the argument is a string literal.
    pub fn header(&self) -> Option<&str> {
        match &self.source_arg.kind {
            ExprKind::StrLit(s, None) => Some(s),
            _ => None,
        }
    }
}

impl ActorDecl {
    /// The name of the record type an actor's envelope clauses declare: `GitHubEnvelope`
    /// for `actor GitHub`.
    pub fn envelope_type_name(&self) -> String {
        format!("{}Envelope", self.name.name)
    }

    /// The value of a scheme config arg by key, if present (e.g. `secret`,
    /// `header`).
    pub fn scheme_arg(&self, key: &str) -> Option<&SchemeArg> {
        self.auth_config.iter().find(|a| a.key.name == key)
    }
}

/// One `key = value` argument in a scheme config (`Scheme(key = value, …)`).
#[derive(Debug, Clone)]
pub struct SchemeArg {
    pub key: Ident,
    pub value: SchemeArgValue,
    /// Span of the value, for diagnostics.
    pub span: Span,
}

/// A scheme config arg value — a string literal, an integer, a duration
/// literal (`12.hours`, #3386) or a bare identifier (`sameSite = Lax`, #3386).
#[derive(Debug, Clone)]
pub enum SchemeArgValue {
    Str(String),
    Int(i64),
    /// A duration literal as written: the magnitude, its unit, and the
    /// resolved milliseconds.
    Duration {
        value: i64,
        unit: DurationUnit,
        millis: i64,
    },
    /// A bare identifier naming one of a closed set of variants.
    Ident(String),
}

impl SchemeArgValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            SchemeArgValue::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_int(&self) -> Option<i64> {
        match self {
            SchemeArgValue::Int(n) => Some(*n),
            _ => None,
        }
    }
    /// The duration in milliseconds, for a duration literal.
    pub fn as_duration_millis(&self) -> Option<i64> {
        match self {
            SchemeArgValue::Duration { millis, .. } => Some(*millis),
            _ => None,
        }
    }
    /// The identifier, for a bare-identifier value.
    pub fn as_ident(&self) -> Option<&str> {
        match self {
            SchemeArgValue::Ident(s) => Some(s),
            _ => None,
        }
    }
}

/// The reserved refinement form `actor Admin = User where <predicate>` (Q3).
/// Parsed in Foundations so the grammar is fixed; admission is a later slice.
#[derive(Debug, Clone)]
pub struct ActorRefinement {
    /// The base actor being refined.
    pub base: Ident,
    /// The `where` predicate. Parsed but not yet checked.
    pub predicate: Expr,
    pub span: Span,
}

/// The `by (<binder>:)? <Actor>` clause on a handler (v0.45; binder optional in
/// v0.50). Names the actor contract the handler consumes; when a `binder` is
/// given, the verified identity binds to it and is read as `binder.identity`.
/// Omitting the binder (`by <Actor>`) declares-and-verifies the contract without
/// capturing the identity — for anonymous or verify-and-discard handlers. Sits
/// after the protocol config and before the parameters.
#[derive(Debug, Clone)]
pub struct ByClause {
    /// The identity binder, if the handler consumes the identity. `None` for the
    /// binder-less `by <Actor>` form. Required when `actors` names more than one
    /// (a sum is resolved by matching on the bound actor).
    pub binder: Option<Ident>,
    /// The actor contract(s) referenced — each a local actor decl or a prelude
    /// actor. A single name is the ordinary single-actor handler; more than one
    /// (`by who: A | B`, v0.52) is an **ordered sum of peer actors** resolved
    /// first-wins, the body matching on the resolved actor. Always non-empty.
    pub actors: Vec<Ident>,
    pub span: Span,
}

impl ByClause {
    /// The first (and, for a single-actor handler, only) actor contract named.
    pub fn primary(&self) -> &Ident {
        &self.actors[0]
    }
    /// Whether this `by` clause names an ordered sum of peer actors (`A | B`).
    pub fn is_sum(&self) -> bool {
        self.actors.len() > 1
    }
}

/// v0.182 (testing-the-boundary Slice A, #664): a call-site actor clause on a
/// test-body `let x <- <service address> by <Actor>(<identity>)`. Distinct from
/// [`ByClause`] (the handler/header form): the *declaration* names which actor
/// may call and binds the verified identity, whereas the *call site* names the
/// actor the case is acting as and supplies the identity value. A unit-identity
/// actor (`Visitor`, and cron/queue's internal actors) carries no `identity`.
#[derive(Debug, Clone)]
pub struct CallSiteActor {
    /// The actor the case acts as — a local actor decl or a prelude actor.
    pub actor: Ident,
    /// The supplied identity value (`"bob"` in `by User("bob")`), or `None` for a
    /// unit-identity actor written `by Visitor` with no argument.
    pub identity: Option<Box<Expr>>,
    /// #2380 (L5): the verified-token claims an `Oidc` actor's handler reads
    /// (`by Workload("id", TokenClaims.of([…]))`), at the in-process tiers.
    pub claims: Option<Box<Expr>>,
    /// An id of this clause's own (1A.33), allocated from the expression counter so the
    /// checker can record what the principal resolves to beside the call's own callees.
    pub id: ExprId,
    pub span: Span,
}

/// A handler block — `on call(args) -> T given C1, C2 { body }`.
/// Used by both services and agents.
#[derive(Debug, Clone)]
pub struct Handler {
    pub kind: HandlerKind,
    /// Handler-position annotations (v0.140, ADR 0163): `@cache(maxAge: 5.minutes)`
    /// written immediately before `on <METHOD>(…)`. Reuses the [`Annotation`] AST
    /// shared with `store` fields (ADR 0111); the grammar accepts any `@name(args)`
    /// so an unknown name is a project-validation diagnostic, not a parse error. The
    /// first handler-position annotation surface — empty for every handler that
    /// carries none.
    pub annotations: Vec<Annotation>,
    /// For agent handlers, the method-style handler name (e.g.
    /// `on call addItem(...)`). For service handlers, this is None (just
    /// `on call(...)`).
    pub method_name: Option<Ident>,
    /// #3875: the constant an `on schedule(Name)` handler named; `None` for a
    /// string-literal schedule and every other handler.
    pub schedule_const: Option<ScheduleConst>,
    /// The `by <binder>: <Actor>` clause (v0.45), if present. Service handlers
    /// only; an absent clause inherits the protocol's default actor.
    pub by_clause: Option<ByClause>,
    pub params: Vec<Param>,
    pub return_type: TypeRef,
    pub given: Vec<CapRef>,
    pub body: Block,
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

impl Handler {
    /// Whether this is an agent's `on timer` handler, which the runtime runs and nothing can call.
    pub fn is_timer(&self) -> bool {
        matches!(self.kind, HandlerKind::Timer)
    }

    /// The handler's own `@limit(maxBody:)` byte cap, if it carries a well-formed
    /// one (ADR 0165). The checker rejects a malformed `@limit`, so a bad value
    /// reads as no cap here.
    pub fn limit_max_body(&self) -> Option<i64> {
        let ann = self.annotations.iter().find(|a| a.name.name == "limit")?;
        ann.args
            .iter()
            .find_map(|arg| match (&arg.label, &arg.value.kind) {
                (Some(l), ExprKind::IntLit { value, .. }) if l.name == "maxBody" && *value > 0 => {
                    Some(*value)
                }
                _ => None,
            })
    }

    /// #3922: whether the handler's `@cache` says `noStore: true`, so its responses are
    /// sent `Cache-Control: no-store` with no `ETag`.
    pub fn cache_no_store(&self) -> bool {
        self.annotations
            .iter()
            .find(|a| a.name.name == "cache")
            .is_some_and(|ann| {
                ann.args.iter().any(|arg| {
                    arg.label.as_ref().is_some_and(|l| l.name == "noStore")
                        && matches!(arg.value.kind, ExprKind::BoolLit(true))
                })
            })
    }

    /// #3921: the route's effective request-body cap, in bytes: its `@limit`, else
    /// `service_cap` (the service's `limits { maxBody }`), else
    /// [`DEFAULT_MAX_BODY`] when it is an HTTP route that takes a `body`, or a pass-through
    /// route (`ANY`, #3752 D15), whose body streams to the upstream under it. `None` only for a
    /// route with no body (and for a non-HTTP handler).
    pub fn effective_max_body(&self, service_cap: Option<i64>) -> Option<i64> {
        self.limit_max_body().or(service_cap).or_else(|| {
            let pass_through = matches!(
                self.kind,
                HandlerKind::Http {
                    method: HttpMethod::Any,
                    ..
                }
            );
            (pass_through
                || (matches!(self.kind, HandlerKind::Http { .. })
                    && self.params.iter().any(|p| p.name.name == "body")))
            .then_some(DEFAULT_MAX_BODY)
        })
    }

    /// #3276: the handler's own `@limit(maxFile:)` per-file byte cap, if any.
    pub fn limit_max_file(&self) -> Option<i64> {
        self.limit_int_arg("maxFile")
    }

    /// #3276: the handler's own `@limit(maxParts:)` part-count cap, if any.
    pub fn limit_max_parts(&self) -> Option<i64> {
        self.limit_int_arg("maxParts")
    }

    fn limit_int_arg(&self, name: &str) -> Option<i64> {
        let ann = self.annotations.iter().find(|a| a.name.name == "limit")?;
        ann.args
            .iter()
            .find_map(|arg| match (&arg.label, &arg.value.kind) {
                (Some(l), ExprKind::IntLit { value, .. }) if l.name == name && *value > 0 => {
                    Some(*value)
                }
                _ => None,
            })
    }

    /// The handler's own `@json(options:)` mode, if it carries a well-formed one
    /// (#2858). The checker rejects a malformed `@json`, so a bad value reads as
    /// no override here.
    pub fn json_options(&self) -> Option<JsonOptions> {
        let ann = self.annotations.iter().find(|a| a.name.name == "json")?;
        ann.args.iter().find_map(|arg| match &arg.label {
            Some(l) if l.name == "options" => JsonOptions::from_expr(&arg.value),
            _ => None,
        })
    }

    /// The handler's own `@errors(format:)`, if it carries a well-formed one
    /// (#3916). The checker rejects a malformed `@errors`, so a bad value reads
    /// as no override here.
    pub fn error_format(&self) -> Option<ErrorFormat> {
        let ann = self.annotations.iter().find(|a| a.name.name == "errors")?;
        ann.args.iter().find_map(|arg| match &arg.label {
            Some(l) if l.name == "format" => ErrorFormat::from_expr(&arg.value),
            _ => None,
        })
    }

    /// The media type a `@raw(contentType:)` handler declares: `Some` marks the
    /// handler's `body: Bytes` as the raw request body (request-side counterpart of
    /// ADR 0143). `"*/*"` accepts any content type. A malformed `@raw` is a checker
    /// error, so a missing or non-literal `contentType` reads as not raw here. A
    /// list (#3912) reads as its first type: the one a driver sends.
    pub fn raw_content_type(&self) -> Option<&str> {
        self.raw_content_types().into_iter().next()
    }

    /// Every media type a `@raw(contentType:)` handler accepts (#3912): the one
    /// string, or the entries of a non-empty list of them (`"*/*"` is only valid
    /// alone). Empty when the handler is not raw, or its `@raw` is malformed.
    pub fn raw_content_types(&self) -> Vec<&str> {
        let Some(ann) = self.annotations.iter().find(|a| a.name.name == "raw") else {
            return Vec::new();
        };
        let Some(value) = ann.args.iter().find_map(|arg| match &arg.label {
            Some(l) if l.name == "contentType" => Some(&arg.value),
            _ => None,
        }) else {
            return Vec::new();
        };
        match &value.kind {
            ExprKind::StrLit(s, ..) if is_media_type(s) => vec![s.as_str()],
            ExprKind::ListLit(items, ..) if !items.is_empty() => items
                .iter()
                .map(|e| match &e.kind {
                    ExprKind::StrLit(s, ..) if is_media_type(s) && s != "*/*" => Some(s.as_str()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }
}

/// Whether `s` is a media type a `@raw(contentType:)` may declare: `type/subtype`
/// of RFC 7230 token characters, or the wildcard `*/*`. Parameters (`; charset=…`)
/// are not part of the declaration.
pub fn is_media_type(s: &str) -> bool {
    fn token(t: &str) -> bool {
        !t.is_empty()
            && t.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
    }
    s == "*/*"
        || s.split_once('/')
            .is_some_and(|(t, sub)| token(t) && token(sub) && t != "*" && sub != "*")
}

/// `Hash` (P8.5, #1516): a `HandlerKind` value is a body-free, span-free
/// discriminant, added so a `DefId`-keyed handler identity could carry it
/// (`bynk-check`'s former `queries::HandlerDefId`, deleted by #1537 — kept
/// here because the derive is harmless, and a rebuild against ADR 0417's
/// shape would need it again). Purely additive; no existing
/// caller matches on hashing behaviour.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HandlerKind {
    /// `on call(...)` — typed RPC (the only kind in v0.5).
    Call,
    /// `on http METHOD "path"` — external-facing HTTP route (v0.9).
    ///
    /// The envelope-refinement track (S6): `arm` is the discriminator its `by` clause names, when
    /// that tells it from the other handlers of its route. The parser leaves it `None`: which
    /// actors discriminate is known once the context's files are read
    /// (`bynk_check::project_model::normalize_envelope_arms`).
    Http {
        method: HttpMethod,
        path: String,
        arm: Option<String>,
    },
    /// `on cron "expr"` — scheduled task; `expr` is a 5-field cron
    /// expression (v0.10a).
    Cron { expr: String },
    /// `on message(m: T)` — a message off the service's bound queue. The queue
    /// binding lives on the service's `ServiceProtocol::Queue` (v0.44).
    Message,
    /// `on open ...` — the WebSocket upgrade handler (v0.103, real-time track
    /// slice 3). Exactly one per `from websocket` service; carries a mandatory
    /// `by` clause (edge auth) and receives a fresh owned `Connection[out]`.
    Open,
    /// `on close ...` — the WebSocket close handler (v0.106, real-time track slice
    /// 3b-iii). Optional, ≤1 per `from websocket` service; runs when the socket
    /// closes. Like `on open`, edge-authenticated (`by`), with the identity/params
    /// recovered from the socket attachment (set at `on open`). (A `from websocket`
    /// `on message` reuses [`HandlerKind::Message`], disambiguated by the protocol.)
    Close,
    /// `on event(e: E)` — one emission of a `from Events(E)` service's
    /// subscribed event type (Events track, slice 0, spine #936). No
    /// envelope parameter yet (slice 2). `event`, like `message`/`open`/
    /// `close`/`schedule`, is matched by plain ident text at the fixed
    /// position right after `on`, with no lexer reservation — an ordinary
    /// identifier everywhere else in the grammar.
    Event,
    /// `on rejected(why: BoundaryRejection)` — renders the router's own
    /// rejections (`400`, `405`, `413`, `415`) of a `from http` service in the
    /// service's shape, keeping their status (#2341, decision C). At most one
    /// per service; no `by`, no `given`.
    Rejected,
    /// `on batch(items: List[Queued[T]]) -> Effect[BatchResult]` — a `from queue`
    /// consumer taking its whole decoded batch at once (queue-batch-handler track,
    /// spine #3882, slice 1). Like `message`, `batch` is matched by plain ident
    /// text right after `on`, with no lexer reservation. Syntax and model only:
    /// the checker (slice 2) and the emitter (slice 3) come later.
    Batch,
    /// `on trace(events: List[TraceEvent]) -> Effect[()]` — the one handler of a `from tail` service
    /// (#3517). Like `batch`, `trace` is matched by plain ident text right after `on`, with no lexer
    /// reservation.
    Trace,
    /// `on timer <name>(<params>) -> Effect[()]` — an agent's own future work (#5733): the runtime
    /// runs it when a timer the agent scheduled with `self.timers.<name>(…)` is due. Agents only;
    /// the name is the handler's `method_name`, and nothing can call it. `timer` is matched by plain
    /// ident text right after `on`, with no lexer reservation.
    Timer,
}

impl HandlerKind {
    /// The discriminator that tells an HTTP handler from the others of its route, if it has one.
    pub fn arm(&self) -> Option<&str> {
        match self {
            HandlerKind::Http { arm, .. } => arm.as_deref(),
            _ => None,
        }
    }
}

/// HTTP methods supported by `on http` handlers (v0.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    /// #3752 (D7): `on ANY("…")`, a pass-through route that answers every method
    /// the platform delivers and returns `Effect[PassThrough]`.
    Any,
}

impl HttpMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Patch => "PATCH",
            HttpMethod::Delete => "DELETE",
            HttpMethod::Any => "ANY",
        }
    }

    pub fn from_ident(s: &str) -> Option<HttpMethod> {
        match s {
            "GET" => Some(HttpMethod::Get),
            "POST" => Some(HttpMethod::Post),
            "PUT" => Some(HttpMethod::Put),
            "PATCH" => Some(HttpMethod::Patch),
            "DELETE" => Some(HttpMethod::Delete),
            "ANY" => Some(HttpMethod::Any),
            _ => None,
        }
    }

    /// True if this method conventionally has no request body.
    pub fn forbids_body(self) -> bool {
        matches!(self, HttpMethod::Get | HttpMethod::Delete)
    }
}

/// Payload shape of an `HttpResult[T]` variant (v0.9 §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpVariantPayload {
    /// No payload (e.g. `NoContent`, `Unauthorized`).
    None,
    /// Carries a value of the `HttpResult` type parameter `T`.
    Value,
    /// Carries a `String` message (e.g. `BadRequest`, `Conflict`).
    Message,
    /// Carries a `String` target URL, emitted as a `Location` header — the
    /// redirect variants (`Found`, `SeeOther`, `PermanentRedirect`, …).
    Location,
    /// Carries a `Stream[String]`, emitted as an SSE (`text/event-stream`)
    /// streaming body — the `Streaming` (200) variant (v0.101, real-time track
    /// slice 1).
    Streamed,
    /// Carries `(body: Bytes, contentType: String)` — the author-owned raw body
    /// written straight into the response with the declared `content-type` and
    /// **no codec** (the typed-wire guarantee is deliberately off). The `Raw`
    /// (200) variant (v0.111), the first two-argument payload shape, and
    /// `RawCreated` (201, #2403).
    Raw,
    /// Carries `(body: Bytes, contentType: String, etag: String)` — a raw body
    /// with the handler's own entity tag, sent as the response's `ETag` and
    /// validated at run time. The `RawTagged` (200) variant (caching raw
    /// responses), for a body too large to hash or a validator the handler has
    /// for free (a content hash, an object store's `etag`).
    RawTagged,
    /// Carries `(body: Stream[Bytes], contentType: String)` — a raw body
    /// streamed into the response as its chunks arrive, with no codec and no
    /// validator: the bytes can't be hashed without buffering them. The
    /// `RawStreamed` (200) variant (K-streams, #2623). Its status is sent
    /// before the first chunk, so a fault mid-body aborts the response.
    RawStreamed,
    /// Carries `(body: Stream[Bytes], contentType: String, range: ContentRange)` — a
    /// raw body streamed as a `206 Partial Content` answer, with the `Content-Range`
    /// its `range` states (#4389). `PartialContent`; `GET` routes only.
    Partial,
    /// Carries `(status: ErrorStatus, body: Bytes, contentType: String)` — an
    /// error status the author chooses, with an author-owned body and no codec
    /// (#2341, L4). The `RawError` variant; `status` is one of the vocabulary's
    /// 4xx/5xx variant names ([`error_status`]), resolved at compile time.
    RawError,
    /// Carries `(html: Html)` — a page: markup the compiler checked, answered `200` as
    /// `text/html; charset=utf-8` (#3927, typed HTML slice 4). The content type is fixed, and the
    /// body can only be an `Html`, so a page is never unescaped text. The `Page` variant.
    Page,
    /// Carries `(status: ErrorStatus, html: Html)` — a page answered with an error status, resolved
    /// at compile time as `RawError`'s is (#3927). The `PageError` variant.
    PageError,
}

impl HttpVariantPayload {
    /// The payload's field names as the runtime union in `bynk-emit/runtime/src/http.ts` names
    /// them (`Raw(body, ct)`, `BadRequest(m)`, `Found(url)`), in argument order.
    pub fn field_names(self) -> &'static [&'static str] {
        match self {
            Self::None => &[],
            Self::Value => &["value"],
            Self::Message => &["message"],
            Self::Location => &["location"],
            Self::Streamed => &["stream"],
            Self::Raw | Self::RawStreamed => &["body", "contentType"],
            Self::RawTagged => &["body", "contentType", "etag"],
            Self::Partial => &["body", "contentType", "range"],
            Self::RawError => &["status", "body", "contentType"],
            Self::Page => &["html"],
            Self::PageError => &["status", "html"],
        }
    }
}

/// One variant of the built-in `HttpResult[T]` sum (v0.9 §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpVariant {
    pub name: &'static str,
    pub payload: HttpVariantPayload,
    pub status: u16,
}

/// #4536 (D23 of the pass-through HTTP track): `HttpResult` is extensible. The
/// RFC 9110 vocabulary below is curated, not complete, and grows in 1.x minor
/// releases, so a `match` that covers an `HttpResult` needs a wildcard arm, as
/// for the extensible first-party enums (`FetchError`, `Method`):
/// `bynk.types.extensible_match_needs_wildcard`.
pub const HTTP_RESULT_EXTENSIBLE: bool = true;

/// All `HttpResult[T]` variants, in declaration order (ascending status). The
/// vocabulary tracks the common, modern HTTP status codes (RFC 9110): success
/// and created/accepted (`Value`), redirects carrying a `Location` URL, and
/// the client/server failures that handlers routinely return (`Message` when
/// an explanation helps the caller, `None` for self-describing statuses).
pub const HTTP_VARIANTS: &[HttpVariant] = &[
    // ── 2xx success ──────────────────────────────────────────────────────
    HttpVariant {
        name: "Ok",
        payload: HttpVariantPayload::Value,
        status: 200,
    },
    // v0.101 (real-time track slice 1): a 200 whose body is a streamed
    // `Stream[String]`, SSE-framed. Status precedes the body, so streaming is
    // 200-only — pre-stream failures are ordinary variants returned instead.
    HttpVariant {
        name: "Streaming",
        payload: HttpVariantPayload::Streamed,
        status: 200,
    },
    // v0.111: a 200 whose body is an author-owned `Bytes` written straight into
    // the response with the declared `content-type` — no codec runs. 200-only,
    // like `Streaming`: it serves service-tier raw bodies (`robots.txt`,
    // `sitemap.xml`, feeds, a QR PNG), not custom-status error pages.
    HttpVariant {
        name: "Raw",
        payload: HttpVariantPayload::Raw,
        status: 200,
    },
    // Caching raw responses: a `Raw` body plus the handler-supplied entity tag
    // its `ETag` carries. A separate variant, so every `Raw(…)` call is unchanged.
    HttpVariant {
        name: "RawTagged",
        payload: HttpVariantPayload::RawTagged,
        status: 200,
    },
    // K-streams (#2623): a `Raw` body streamed as a `Stream[Bytes]`, chunk by
    // chunk, for a body too large to buffer. 200-only, like `Streaming`: the
    // status is sent before the body.
    HttpVariant {
        name: "RawStreamed",
        payload: HttpVariantPayload::RawStreamed,
        status: 200,
    },
    // #2403 (L6): a `Raw` body answered `201` — for an external contract that
    // fixes the bytes of a creation's answer. `Raw`'s payload shape, so every
    // `Raw` check, binding and emit arm covers it; no validator (a 201 answers a
    // write and is not cached).
    HttpVariant {
        name: "RawCreated",
        payload: HttpVariantPayload::Raw,
        status: 201,
    },
    HttpVariant {
        name: "Created",
        payload: HttpVariantPayload::Value,
        status: 201,
    },
    HttpVariant {
        name: "Accepted",
        payload: HttpVariantPayload::Value,
        status: 202,
    },
    HttpVariant {
        name: "NoContent",
        payload: HttpVariantPayload::None,
        status: 204,
    },
    // #4389: a `Stream[Bytes]` body answering a range request, with the
    // `Content-Range` its `ContentRange` states. A `GET` answer only, and
    // sent as 206 before the body, like `RawStreamed`.
    HttpVariant {
        name: "PartialContent",
        payload: HttpVariantPayload::Partial,
        status: 206,
    },
    // ── 3xx redirection (carry a `Location` URL) ─────────────────────────
    HttpVariant {
        name: "MovedPermanently",
        payload: HttpVariantPayload::Location,
        status: 301,
    },
    HttpVariant {
        name: "Found",
        payload: HttpVariantPayload::Location,
        status: 302,
    },
    HttpVariant {
        name: "SeeOther",
        payload: HttpVariantPayload::Location,
        status: 303,
    },
    // #4389: a conditional answer the handler works out itself (an object store's
    // own `If-None-Match`), bodyless. The router's own `304` is separate.
    HttpVariant {
        name: "NotModified",
        payload: HttpVariantPayload::None,
        status: 304,
    },
    HttpVariant {
        name: "TemporaryRedirect",
        payload: HttpVariantPayload::Location,
        status: 307,
    },
    HttpVariant {
        name: "PermanentRedirect",
        payload: HttpVariantPayload::Location,
        status: 308,
    },
    // ── 4xx client error ─────────────────────────────────────────────────
    HttpVariant {
        name: "BadRequest",
        payload: HttpVariantPayload::Message,
        status: 400,
    },
    HttpVariant {
        name: "Unauthorized",
        payload: HttpVariantPayload::None,
        status: 401,
    },
    HttpVariant {
        name: "Forbidden",
        payload: HttpVariantPayload::None,
        status: 403,
    },
    HttpVariant {
        name: "NotFound",
        payload: HttpVariantPayload::None,
        status: 404,
    },
    HttpVariant {
        name: "MethodNotAllowed",
        payload: HttpVariantPayload::None,
        status: 405,
    },
    HttpVariant {
        name: "NotAcceptable",
        payload: HttpVariantPayload::None,
        status: 406,
    },
    HttpVariant {
        name: "RequestTimeout",
        payload: HttpVariantPayload::None,
        status: 408,
    },
    HttpVariant {
        name: "Conflict",
        payload: HttpVariantPayload::Message,
        status: 409,
    },
    HttpVariant {
        name: "Gone",
        payload: HttpVariantPayload::None,
        status: 410,
    },
    HttpVariant {
        name: "LengthRequired",
        payload: HttpVariantPayload::None,
        status: 411,
    },
    HttpVariant {
        name: "PreconditionFailed",
        payload: HttpVariantPayload::Message,
        status: 412,
    },
    HttpVariant {
        name: "PayloadTooLarge",
        payload: HttpVariantPayload::Message,
        status: 413,
    },
    HttpVariant {
        name: "UnsupportedMediaType",
        payload: HttpVariantPayload::Message,
        status: 415,
    },
    HttpVariant {
        name: "UnprocessableEntity",
        payload: HttpVariantPayload::Message,
        status: 422,
    },
    HttpVariant {
        name: "PreconditionRequired",
        payload: HttpVariantPayload::Message,
        status: 428,
    },
    HttpVariant {
        name: "TooManyRequests",
        payload: HttpVariantPayload::Message,
        status: 429,
    },
    HttpVariant {
        name: "UnavailableForLegalReasons",
        payload: HttpVariantPayload::Message,
        status: 451,
    },
    // ── 5xx server error ─────────────────────────────────────────────────
    HttpVariant {
        name: "ServerError",
        payload: HttpVariantPayload::Message,
        status: 500,
    },
    HttpVariant {
        name: "NotImplemented",
        payload: HttpVariantPayload::Message,
        status: 501,
    },
    HttpVariant {
        name: "BadGateway",
        payload: HttpVariantPayload::Message,
        status: 502,
    },
    HttpVariant {
        name: "ServiceUnavailable",
        payload: HttpVariantPayload::Message,
        status: 503,
    },
    HttpVariant {
        name: "GatewayTimeout",
        payload: HttpVariantPayload::Message,
        status: 504,
    },
    // #2341 (L4): an error status the author chooses, with an author-owned
    // body — the form for an external API's error contract. Its status is
    // its first argument, so the row's own is [`AUTHOR_CHOSEN_STATUS`].
    HttpVariant {
        name: "RawError",
        payload: HttpVariantPayload::RawError,
        status: AUTHOR_CHOSEN_STATUS,
    },
    // #3927 (typed HTML, slice 4): a page, `200` as `text/html; charset=utf-8`; and a page with an
    // error status the author chooses, as `RawError` does. Both take `Html`, never text or bytes.
    HttpVariant {
        name: "Page",
        payload: HttpVariantPayload::Page,
        status: 200,
    },
    HttpVariant {
        name: "PageError",
        payload: HttpVariantPayload::PageError,
        status: AUTHOR_CHOSEN_STATUS,
    },
];

/// The `status` of an [`HttpVariant`] whose status is chosen per construction
/// (`RawError`, #2341) rather than fixed by the variant.
pub const AUTHOR_CHOSEN_STATUS: u16 = 0;

/// The status an `ErrorStatus` name stands for in `RawError`'s first argument
/// (#2341, L4): one of the vocabulary's own 4xx/5xx variant names
/// (`Forbidden` → 403). `None` for any other name.
pub fn error_status(name: &str) -> Option<u16> {
    HTTP_VARIANTS
        .iter()
        .find(|v| v.name == name && (400..600).contains(&v.status))
        .map(|v| v.status)
}

/// Find an `HttpResult[T]` variant by name. Returns the variant info or
/// `None` if the name doesn't match.
pub fn http_variant(name: &str) -> Option<HttpVariant> {
    HTTP_VARIANTS.iter().copied().find(|v| v.name == name)
}

/// #2341 (L4): the status a `RawError`'s first argument names — a bare 4xx/5xx
/// variant name (`Forbidden`) or one qualified by `ErrorStatus`
/// (`ErrorStatus.Forbidden`). `None` for any other expression.
pub fn raw_error_status(arg: &Expr) -> Option<u16> {
    match &arg.kind {
        ExprKind::Ident(id) => error_status(&id.name),
        ExprKind::FieldAccess { receiver, field } => match &receiver.kind {
            ExprKind::Ident(r) if r.name == "ErrorStatus" => error_status(&field.name),
            _ => None,
        },
        _ => None,
    }
}

/// A `Decimal` rounding mode (#2622) — the closed set `round`/`div` accept.
/// Written `RoundingMode.HalfEven`; read syntactically at that argument (it is
/// not a first-class value in this slice), so it lowers to its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundingMode {
    /// Toward zero (truncate).
    Down,
    /// Away from zero.
    Up,
    /// Toward negative infinity.
    Floor,
    /// Toward positive infinity.
    Ceiling,
    /// To nearest; a tie goes away from zero.
    HalfUp,
    /// To nearest; a tie goes toward zero.
    HalfDown,
    /// To nearest; a tie goes to the even neighbour (banker's rounding).
    HalfEven,
}

impl RoundingMode {
    pub const ALL: [RoundingMode; 7] = [
        RoundingMode::Down,
        RoundingMode::Up,
        RoundingMode::Floor,
        RoundingMode::Ceiling,
        RoundingMode::HalfUp,
        RoundingMode::HalfDown,
        RoundingMode::HalfEven,
    ];

    pub fn name(self) -> &'static str {
        match self {
            RoundingMode::Down => "Down",
            RoundingMode::Up => "Up",
            RoundingMode::Floor => "Floor",
            RoundingMode::Ceiling => "Ceiling",
            RoundingMode::HalfUp => "HalfUp",
            RoundingMode::HalfDown => "HalfDown",
            RoundingMode::HalfEven => "HalfEven",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

/// #2622: the rounding mode a `Decimal` `round`/`div` argument names —
/// `RoundingMode.HalfEven`. `None` for any other expression.
pub fn rounding_mode(arg: &Expr) -> Option<RoundingMode> {
    match &arg.kind {
        ExprKind::FieldAccess { receiver, field } => match &receiver.kind {
            ExprKind::Ident(r) if r.name == "RoundingMode" => RoundingMode::from_name(&field.name),
            _ => None,
        },
        _ => None,
    }
}

/// Payload shape of a `QueueResult` variant (v0.44). Non-generic — a verdict
/// carries no value; `Retry` carries a `String` reason for the log path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueVariantPayload {
    /// No payload (`Ack`).
    None,
    /// Carries a `String` reason (`Retry`).
    Message,
    /// Carries a `String` reason and a `Duration` delay (`RetryAfter`, #3881).
    MessageDelay,
}

/// One variant of the built-in `QueueResult` sum (v0.44).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueVariant {
    pub name: &'static str,
    pub payload: QueueVariantPayload,
}

/// All `QueueResult` variants, in declaration order. `Ack` confirms the
/// message; `Retry` redelivers it, carrying a reason for observability;
/// `RetryAfter` redelivers it after a delay (#3881).
pub const QUEUE_VARIANTS: &[QueueVariant] = &[
    QueueVariant {
        name: "Ack",
        payload: QueueVariantPayload::None,
    },
    QueueVariant {
        name: "Retry",
        payload: QueueVariantPayload::Message,
    },
    QueueVariant {
        name: "RetryAfter",
        payload: QueueVariantPayload::MessageDelay,
    },
];

/// Find a `QueueResult` variant by name.
pub fn queue_variant(name: &str) -> Option<QueueVariant> {
    QUEUE_VARIANTS.iter().copied().find(|v| v.name == name)
}

#[derive(Debug, Clone)]
pub struct TypeDecl {
    pub name: Ident,
    /// `[T, U]` type parameters (v0.157, ADR 0183): empty for a non-generic
    /// type. A generic *record* type (`type Paginated[T] = { … }`) is the only
    /// generic body accepted; the checker rejects type parameters on refined /
    /// opaque / sum bodies. Mirrors [`FnDecl::type_params`].
    pub type_params: Vec<TypeParam>,
    pub body: TypeBody,
    /// `derives Ord` (constrained-generics slice 1): the constraints the type
    /// opts into, in source order. Empty when there is no clause. `Eq`, `Key` and
    /// `Codable` are automatic, so `Ord` is the only name the checker admits.
    pub derives: Vec<Ident>,
    /// The span of the `derives` keyword, when there is a clause.
    pub derives_kw: Option<Span>,
    /// Documentation block attached to this declaration (v0.3).
    pub documentation: Option<Doc>,
    /// #3975: annotations before the `type` keyword (`@discriminator("type")` on a
    /// sum). The checker admits only `@discriminator`, and only on a sum.
    pub annotations: Vec<Annotation>,
    /// #2618: the span of a leading `private` modifier, when the declaration
    /// is unit-private: visible across its own unit's files (and to that
    /// unit's suites), never through `uses`. `None` is the default, public.
    pub private: Option<Span>,
    pub span: Span,
    pub trivia: Trivia,
}

/// `event Name = { fields }` — a typed fact a context may emit and other
/// contexts' subscriber services may receive (Events track, slice 0, spine
/// #936). Record body only in slice 0 — pattern refinement (subscription
/// side, slice 1) and default-valued fields for additive versioning (slice
/// 3a) both extend a record body, so nothing here forecloses them. An
/// optional `@schema(N)` annotation (slice 3b) asserts the event's current
/// wire schema version, embedded into `env.schemaVersion` at emission — see
/// [`EventDecl::schema_version`]. Legal only inside a `context` —
/// checker-enforced (`bynk.event.outside_context`), not grammar, mirroring
/// how `capability`/`provides` are commons-rejected at the parser while
/// `event` instead follows `messages`' precedent (ADR 0272) of parsing
/// uniformly and letting the checker place it, since unlike
/// `capability`/`provides` an `event` has no meaning to reject early inside
/// an `adapter` either.
#[derive(Debug, Clone)]
pub struct EventDecl {
    pub name: Ident,
    /// Every `@`-annotation attached to this declaration. The parser stays
    /// permissive (zero or more, same as `store` field / `messages`
    /// annotations); the closed registry (today: `@schema` alone) and its
    /// argument shape are a checker concern (`bynk.event.unknown_annotation`
    /// / `bynk.event.bad_schema_version`), not a parse error.
    pub annotations: Vec<Annotation>,
    pub body: RecordBody,
    /// Documentation block attached to this declaration.
    pub documentation: Option<Doc>,
    pub span: Span,
    pub trivia: Trivia,
}

impl EventDecl {
    /// A synthetic `TypeDecl` with this event's name and record body, so an
    /// event registers into the ordinary `types` symbol table and reuses
    /// every existing type-reference/exports/consumes/construction check —
    /// no non-generic type parameters, no separate resolution path. Callers
    /// that need to know a name is specifically an *event* (owner-only
    /// emission, `from Events(E)`/`Events.emit[E]`'s "must be an event, not
    /// just any type" gate) track that separately, alongside this.
    ///
    /// Deliberately lossy: a `TypeDecl`'s annotations are a sum's `@discriminator`, so `@schema(N)`
    /// does not survive this conversion. Nothing downstream of this
    /// synthesis needs the event's schema version — only the emitter's own
    /// `Events.emit` lowering does, and it reads [`EventDecl::schema_version`]
    /// directly off the real declaration instead.
    pub fn as_type_decl(&self) -> TypeDecl {
        TypeDecl {
            derives: Vec::new(),
            derives_kw: None,
            name: self.name.clone(),
            type_params: Vec::new(),
            body: TypeBody::Record(self.body.clone()),
            documentation: self.documentation.clone(),
            annotations: Vec::new(),
            span: self.span,
            trivia: self.trivia.clone(),
            private: None,
        }
    }

    /// This event's declared wire schema version (Events slice 3b, #978):
    /// the positive `Int` literal argument of its sole `@schema(N)`
    /// annotation, or `1` if the annotation is absent — identical to every
    /// event's behaviour before this annotation existed. A malformed
    /// `@schema` (non-positive, non-literal, wrong arity, labelled, or
    /// duplicated) has already been reported by the checker
    /// (`bynk.event.bad_schema_version`); this falls back to `1` rather than
    /// re-deriving that diagnostic.
    pub fn schema_version(&self) -> i64 {
        self.annotations
            .iter()
            .find(|a| a.name.name == "schema")
            .and_then(|a| a.args.first())
            .and_then(|arg| match &arg.value.kind {
                ExprKind::IntLit { value, .. } if *value > 0 => Some(*value),
                _ => None,
            })
            .unwrap_or(1)
    }
}

/// The structural filter on a `from Events(E { field: value, .. })`
/// subscription header (Events track, slice 1, spine #936) — deliver-and-filter:
/// every emission still reaches the fan-out mechanism, and the subscriber's
/// own generated handler evaluates this as a boolean guard before running the
/// body. Deliberately **not** a [`Pattern`] — an event is a plain record, not
/// a sum, so it has no tag for [`Pattern::Variant`] to test; extending the
/// shared `Pattern` enum to fit would touch parser/checker/emitter/fmt/
/// tree-sitter/LSP sites and drag in match-exhaustiveness semantics a
/// delivery filter does not need. This amends
/// [ADR 0286](../decisions/0286-events-pattern-dispatch-deliver-and-filter.md)'s
/// "no bespoke matching engine is introduced for Events" claim; its
/// deliver-and-filter decision is unchanged. No static narrowing: a matching
/// handler body still sees its parameter at its own declared type, never
/// narrowed to a listed field's specific value (deferred — narrowing needs a
/// singleton-variant type the checker does not have, and waits on the
/// refinement-propagation design question `design/bynk-type-system.md`
/// §2.5.4 names as still open).
#[derive(Debug, Clone)]
pub struct EventPattern {
    /// The listed fields, in source order. Never empty — a pattern with no
    /// fields has no shape (`from Events(E)`, no braces, is the pattern-less
    /// form; `from Events(E { })` is a parse error pointing at it).
    pub fields: Vec<EventPatternField>,
    /// The span of the required trailing `..` — every listed field leaves
    /// the rest of the record's fields unconstrained, and that must be
    /// written explicitly rather than implied.
    pub rest_span: Span,
    pub span: Span,
}

/// One `name: value` entry in an [`EventPattern`].
#[derive(Debug, Clone)]
pub struct EventPatternField {
    pub name: Ident,
    pub value: EventPatternValue,
    pub span: Span,
}

/// The value a pattern field is matched against. A closed set, mirroring
/// [`Pattern::Literal`]'s closed literal kinds plus a nullary sum-variant
/// reference — no nested record sub-patterns in v1 (slice 1 filters on
/// top-level fields only).
#[derive(Debug, Clone)]
pub enum EventPatternValue {
    /// An `Int`/`String`/`Bool` literal — matches the field by value equality.
    Literal {
        value: LiteralValue,
        /// The literal as written (`-1_000`), digit separators kept; `None`
        /// for a pattern built without source. Only the formatter reads it,
        /// and it sits outside `value` so the duplicate-arm check ignores it.
        text: Option<String>,
        span: Span,
    },
    /// A nullary sum-type variant, optionally qualified: `Region.Domestic` or
    /// bare `Domestic` — both resolve against the field's declared sum type.
    /// A variant that carries a payload is rejected (`bynk.event.
    /// pattern_variant_payload`): testing only the tag while ignoring a
    /// payload would silently over-broaden the filter.
    Variant {
        /// `Some(Region)` for the qualified form, `None` for bare.
        type_name: Option<Ident>,
        variant: Ident,
        span: Span,
    },
}

impl EventPattern {
    pub fn span(&self) -> Span {
        self.span
    }
}

impl EventPatternValue {
    pub fn span(&self) -> Span {
        match self {
            EventPatternValue::Literal { span, .. } => *span,
            EventPatternValue::Variant { span, .. } => *span,
        }
    }
}

/// A `via schema(...)` dispatch clause on a `from Events(...)` header
/// (Events track, slice 4, spine #936): filters delivery by the envelope's
/// `schemaVersion`, parallel to [`EventPattern`] but matched against the
/// envelope rather than the payload, and written after the `Events(...)`
/// header's closing `)` rather than inside it. Delivery is still
/// deliver-and-filter (unchanged from slice 1's ADR 0286): the fan-out
/// mechanism delivers every emission to every subscriber regardless, and
/// this becomes one more independently-evaluated runtime guard in the
/// subscriber's own generated handler — no cross-subscriber ambiguity
/// check (two sibling subscribers with the same or overlapping version
/// coverage are both legal, undiagnosed).
#[derive(Debug, Clone)]
pub struct SchemaDispatch {
    pub pattern: SchemaVersionPattern,
    pub span: Span,
}

/// The pattern a `via schema(...)` clause matches `env.schemaVersion`
/// against: a literal, an inclusive integer range, or `_`. Mirrors
/// `@schema(N)`'s own permissive-parse-then-checker-validate split (a
/// non-positive bound is a checker error, not a parse error, for the same
/// diagnostic style). The range is the same [`IntRange`] a match pattern uses
/// (events slice 4b, #990, with patterns slice 5, #2699).
#[derive(Debug, Clone)]
pub enum SchemaVersionPattern {
    Literal(i64),
    /// `via schema(2..4)`, `(2..)`, `(..4)`; bounds are inclusive.
    Range(IntRange),
    /// `via schema(_)`: any version, the same as omitting the clause.
    Wildcard,
}

/// The right-hand side of a `type` declaration. In v0/v0.1 only the
/// `Refined` variant existed; v0.2 adds records and sums; v0.3 adds opaque.
#[derive(Debug, Clone)]
pub enum TypeBody {
    /// Refined base type: `BaseType where refinement`.
    Refined {
        base: BaseType,
        base_span: Span,
        refinement: Option<Refinement>,
    },
    /// Record type: `{ field: T where ..., ... }`.
    Record(RecordBody),
    /// Sum type: pipe-form variants or `enum { ... }` shorthand.
    Sum(SumBody),
    /// A collection base (#3806, the collection length refinements track):
    /// `type Lines = List[Line] where MaxLength(100)`. `shape` is the `List`,
    /// `Map` or `Set` written on the right-hand side. The refinement is optional
    /// in the tree so that `type Lines = List[Line]` parses and the checker
    /// reports `bynk.types.collection_type_needs_refinement`: a collection type
    /// carries a predicate in v1 (ADR `collection-length-predicates`, D3).
    RefinedCollection {
        shape: TypeRef,
        shape_span: Span,
        refinement: Option<Refinement>,
    },
    /// Opaque base type: `opaque BaseType (where refinement)?` (v0.3 §3.4).
    /// Identity is nominal; the base type is hidden outside the defining commons.
    Opaque {
        base: BaseType,
        base_span: Span,
        refinement: Option<Refinement>,
    },
}

/// Body of a record-type declaration (v0.2 §3.1).
#[derive(Debug, Clone)]
pub struct RecordBody {
    pub fields: Vec<RecordField>,
    pub span: Span,
    /// #1788: comments before the closing `}`.
    pub trailing_comments: Vec<Comment>,
}

/// One field of a record type declaration. Each field may carry inline
/// refinement, which is enforced at construction time on the field's value.
#[derive(Debug, Clone)]
pub struct RecordField {
    /// #3343: annotations before the field (`@name("__Host-sid") sid: …`), the
    /// external name a request record's key has when it is not an identifier.
    pub annotations: Vec<Annotation>,
    pub name: Ident,
    pub type_ref: TypeRef,
    pub refinement: Option<Refinement>,
    /// #3793: `name: T replaces old` — the field was renamed from `old`. A stored or
    /// locked field is read under the old name too, and a wire field accepts the old key
    /// on input; the checker records the rename in the schema lock. `None` for a field
    /// that was never renamed.
    pub replaces: Option<Ident>,
    /// v0.11: an optional initial-value expression. Only meaningful on agent
    /// `state` fields (the field's fresh-key value); ignored / rejected on
    /// record-type fields by the checker.
    pub init: Option<Expr>,
    pub span: Span,
    /// #1888: the doc above the field, in either form. Hover, completion and
    /// the documentation page show it.
    pub documentation: Option<Doc>,
    /// #1788: comments above the field and at the end of its line.
    pub trivia: Trivia,
}

impl RecordField {
    /// #3343: the key `@name("…")` gives this field on an HTTP request (a cookie,
    /// a query key, a form field), `None` when it reads under its own name. The
    /// checker refuses a `@name` that is not exactly one string literal.
    pub fn wire_name(&self) -> Option<String> {
        annotation_string(&self.annotations, "name")
    }
}

/// #3975: the string a `@<name>("…")` annotation among `annotations` carries, `None` when there
/// is no such annotation or its argument is not one string literal (the checker reports that).
pub fn annotation_string(annotations: &[Annotation], name: &str) -> Option<String> {
    annotations
        .iter()
        .find(|a| a.name.name == name)
        .and_then(|a| match a.args.as_slice() {
            [arg] => match &arg.value.kind {
                ExprKind::StrLit(s, ..) => Some(s.clone()),
                _ => None,
            },
            _ => None,
        })
}

impl TypeDecl {
    /// #3975: the sum's `@discriminator("…")`, the JSON key that names the variant; `None`
    /// when the sum uses the default `kind`.
    pub fn discriminator(&self) -> Option<String> {
        annotation_string(&self.annotations, "discriminator")
    }
}

impl Variant {
    /// #3975: the variant's `@name("…")`, the value the discriminator takes on the wire;
    /// `None` when it is the variant's own name.
    pub fn wire_name(&self) -> Option<String> {
        annotation_string(&self.annotations, "name")
    }
}

impl VariantField {
    /// #3975: the payload field's `@name("…")`, its key on the wire.
    pub fn wire_name(&self) -> Option<String> {
        annotation_string(&self.annotations, "name")
    }
}

/// Body of a sum-type declaration (v0.2 §3.2).
#[derive(Debug, Clone)]
pub struct SumBody {
    pub variants: Vec<Variant>,
    /// v0.154 (ADR 0178): declared error embeddings — `embeds E as V, …` after
    /// the variants. Each says "an `E` value auto-wraps into variant `V`", which
    /// the `?` operator uses to convert a cross-context error without a manual
    /// `.mapErr`. Empty for a sum with no embeddings.
    pub embeds: Vec<EmbedsClause>,
    pub span: Span,
    /// #1794: comments before the closing `}` of an `enum { … }` body, or, in
    /// the pipe form, on their own lines between the last variant and its
    /// `embeds` clause.
    pub trailing_comments: Vec<Comment>,
}

/// One `embeds <source_type> as <variant>` mapping in a sum body (v0.154, ADR
/// 0178). Declares that a value of `source_type` can be auto-wrapped into the
/// named single-payload `variant` of the enclosing sum.
#[derive(Debug, Clone)]
pub struct EmbedsClause {
    pub source_type: TypeRef,
    pub variant: Ident,
    pub span: Span,
}

/// One variant of a sum type. Variants may have payload fields; a
/// payload-less variant is a simple tag.
#[derive(Debug, Clone)]
pub struct Variant {
    /// #3975: annotations before the variant (`@name("charge.succeeded") ChargeSucceeded`), in
    /// the pipe form (after the `|`) and the `enum { }` shorthand. Only `@name` is admitted.
    pub annotations: Vec<Annotation>,
    pub name: Ident,
    pub payload: Vec<VariantField>,
    pub span: Span,
    /// #1888: the doc above the variant, in either form.
    pub documentation: Option<Doc>,
    /// #1794: comments above the variant and at the end of its line. A comment
    /// on an `enum {` line leads the first variant, and so does one on the `=`
    /// line of a pipe-form sum. The last pipe-form variant's end-of-line
    /// comment is the type's own trailing comment unless an `embeds` clause
    /// follows it.
    pub trivia: Trivia,
}

/// One payload field of a sum variant. Variant payload fields use named
/// declarations like record fields, but do not carry refinement in v0.2.
#[derive(Debug, Clone)]
pub struct VariantField {
    /// #3975: annotations before the payload field (`@name("pull_request") pr: PullRequest`).
    pub annotations: Vec<Annotation>,
    pub name: Ident,
    pub type_ref: TypeRef,
    pub span: Span,
    /// #1888: the doc above the payload field, in either form.
    pub documentation: Option<Doc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BaseType {
    Int,
    String,
    Bool,
    Float,
    /// `Duration` (v0.86, ADR 0112) — a span of time, a distinct base type
    /// erased to TS `number` carrying milliseconds (the `Clock` unit). Modelled
    /// on `Float`: Bynk-side-only, no implicit `Int` coercion (save the one
    /// sanctioned clock-math mix).
    Duration,
    /// `Instant` (v0.90, ADR 0114) — an absolute point in time, a distinct base
    /// type erased to TS `number` carrying Unix epoch milliseconds (the
    /// `Clock` unit). No literal (minted by `Clock.now()`); arithmetic composes
    /// with `Duration` (`Instant ± Duration -> Instant`, `Instant − Instant ->
    /// Duration`). Supersedes ADR 0112 D4's `Int`↔`Duration` clock-math mix.
    Instant,
    /// `Bytes` (v0.110, ADR 0142) — an immutable finite octet sequence, the
    /// seventh base type. Unlike its neighbours it does **not** erase to TS
    /// `number`: a `Bytes` lowers to a `Uint8Array`. No source literal
    /// (constructed via `Bytes.fromUtf8`/`fromBase64`/`empty`); `==` compares
    /// by content (real emitter codegen, not host `===`); wires as a base64
    /// JSON string; not `Map`-keyable and not orderable.
    Bytes,
    /// `Decimal` (#2622) — an exact base-10 number: an arbitrary-precision
    /// integer coefficient with a non-negative scale. Like `Bytes` it does not
    /// erase to a JS primitive (it lowers to a frozen `{ coefficient, scale }`
    /// object over `BigInt`); `==`/`<` compare by numeric value; it wires as a
    /// canonical JSON string (`"1.20"`).
    Decimal,
}

impl BaseType {
    pub fn name(self) -> &'static str {
        match self {
            BaseType::Int => "Int",
            BaseType::String => "String",
            BaseType::Bool => "Bool",
            BaseType::Float => "Float",
            BaseType::Duration => "Duration",
            BaseType::Instant => "Instant",
            BaseType::Bytes => "Bytes",
            BaseType::Decimal => "Decimal",
        }
    }

    /// The base type written `name`, or `None` for anything else.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Int" => BaseType::Int,
            "String" => BaseType::String,
            "Bool" => BaseType::Bool,
            "Float" => BaseType::Float,
            "Duration" => BaseType::Duration,
            "Instant" => BaseType::Instant,
            "Bytes" => BaseType::Bytes,
            "Decimal" => BaseType::Decimal,
            _ => return None,
        })
    }
}

/// A `Duration` literal unit (v0.86, ADR 0112) — the closed set of suffixes in a
/// `<int>.<unit>` literal. Each maps to a fixed millisecond factor (`Duration`
/// erases to `Int` milliseconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DurationUnit {
    Milliseconds,
    Seconds,
    Minutes,
    Hours,
    Days,
}

/// Which spelling of a [`DurationUnit`] a literal used: `hour` or `hours`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitForm {
    Singular,
    Plural,
}

impl DurationUnit {
    /// Every unit, in ascending size.
    pub const ALL: [DurationUnit; 5] = [
        DurationUnit::Milliseconds,
        DurationUnit::Seconds,
        DurationUnit::Minutes,
        DurationUnit::Hours,
        DurationUnit::Days,
    ];

    /// Resolve a unit name (`minutes`, `minute`) to its variant and the form it
    /// was written in, or `None` if it is not one of the closed set (#3947).
    /// Used by the parser to recognise an `<int>.<unit>` literal.
    pub fn from_name(name: &str) -> Option<(Self, UnitForm)> {
        Self::ALL.into_iter().find_map(|u| {
            if u.name() == name {
                Some((u, UnitForm::Plural))
            } else if u.singular_name() == name {
                Some((u, UnitForm::Singular))
            } else {
                None
            }
        })
    }

    /// The plural unit name (`hours`), the one written with every number but `1`.
    pub fn name(self) -> &'static str {
        match self {
            DurationUnit::Milliseconds => "milliseconds",
            DurationUnit::Seconds => "seconds",
            DurationUnit::Minutes => "minutes",
            DurationUnit::Hours => "hours",
            DurationUnit::Days => "days",
        }
    }

    /// The singular unit name (`hour`), the one written with `1`.
    pub fn singular_name(self) -> &'static str {
        match self {
            DurationUnit::Milliseconds => "millisecond",
            DurationUnit::Seconds => "second",
            DurationUnit::Minutes => "minute",
            DurationUnit::Hours => "hour",
            DurationUnit::Days => "day",
        }
    }

    /// The unit name that agrees with `value`: singular for `1`, plural otherwise.
    pub fn name_for(self, value: i64) -> &'static str {
        if value == 1 {
            self.singular_name()
        } else {
            self.name()
        }
    }

    /// The unit's value in milliseconds.
    pub fn millis(self) -> i64 {
        match self {
            DurationUnit::Milliseconds => 1,
            DurationUnit::Seconds => 1_000,
            DurationUnit::Minutes => 60_000,
            DurationUnit::Hours => 3_600_000,
            DurationUnit::Days => 86_400_000,
        }
    }
}

/// An integer refinement bound (v0.40, ADR 0073): the parsed value plus the
/// bound's source span (covering a leading `-`). Value-only beyond the span —
/// ints have one canonical printed form, so the formatter stays idempotent
/// without a stored lexeme. The span backs the `InRange`-swap quick-fix.
#[derive(Debug, Clone)]
pub struct IntBound {
    pub value: i64,
    /// The bound as written (`-20_000`), digit separators kept (#2993). Only
    /// the formatter reads it; `value` is what the checker uses.
    pub lexeme: String,
    pub span: Span,
}

/// A float refinement bound (v0.21): the parsed value plus the signed source
/// lexeme (for byte-stable emission). v0.40 (ADR 0073): also the source span,
/// for the `InRange`-swap quick-fix.
#[derive(Debug, Clone)]
pub struct FloatBound {
    pub value: f64,
    pub lexeme: String,
    pub span: Span,
}

/// A decimal refinement bound (#2622): `InRange(0.00d, 100.00d)`. The
/// coefficient keeps any leading `-`; the lexeme is the signed source text.
#[derive(Debug, Clone)]
pub struct DecimalBound {
    pub coef: String,
    pub scale: u32,
    pub lexeme: String,
    pub span: Span,
}

/// A `Duration` refinement bound (#3948): `InRange(1.second, 1.day)`,
/// `AtLeast(60.seconds)`. `millis` is the erased value the checks compare.
#[derive(Debug, Clone)]
pub struct DurationBound {
    pub millis: i64,
    /// The bound as written (`60.seconds`, `-1.second`).
    pub lexeme: String,
    pub span: Span,
}

/// The bound of a one-sided predicate (`AtLeast`, `AtMost`, #3948), of the
/// base's own type.
#[derive(Debug, Clone)]
pub enum PredBound {
    Int(IntBound),
    Float(FloatBound),
    Decimal(DecimalBound),
    Duration(DurationBound),
}

impl PredBound {
    /// The bound as written.
    pub fn lexeme(&self) -> &str {
        match self {
            PredBound::Int(b) => &b.lexeme,
            PredBound::Float(b) => &b.lexeme,
            PredBound::Decimal(b) => &b.lexeme,
            PredBound::Duration(b) => &b.lexeme,
        }
    }

    pub fn span(&self) -> Span {
        match self {
            PredBound::Int(b) => b.span,
            PredBound::Float(b) => b.span,
            PredBound::Decimal(b) => b.span,
            PredBound::Duration(b) => b.span,
        }
    }

    /// The base type this bound's literal belongs to.
    pub fn base(&self) -> BaseType {
        match self {
            PredBound::Int(_) => BaseType::Int,
            PredBound::Float(_) => BaseType::Float,
            PredBound::Decimal(_) => BaseType::Decimal,
            PredBound::Duration(_) => BaseType::Duration,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Refinement {
    pub predicates: Vec<RefinementPred>,
    /// #2686: `@…` annotations after a type declaration's or record field's
    /// refinement. Only `@example(<literal>)` is meaningful (the checker
    /// matches the name); empty everywhere else. Not part of the predicates,
    /// so contracts and emitted code never see it.
    pub annotations: Vec<Annotation>,
    pub span: Span,
}

/// #3946: whether `T.of(value)` is total, returning `T` rather than
/// `Result[T, ValidationError]`. True for a named type (`type Id = Int`): not
/// opaque, and a refinement with no predicates (annotations alone are not a
/// predicate). `Float` is the exception: its finite-number check is part of
/// the type (ADR 0040), so a `Float` named type stays fallible.
pub fn of_is_total(base: BaseType, refinement: Option<&Refinement>, opaque: bool) -> bool {
    !opaque && base != BaseType::Float && refinement.is_none_or(|r| r.predicates.is_empty())
}

#[derive(Debug, Clone)]
pub struct RefinementPred {
    pub kind: PredKind,
    /// The integer argument of `MinLength`/`MaxLength`/`Length` as written
    /// (`1_000`), digit separators kept (#2993); `None` for other predicates
    /// and for a predicate built without source. Only the formatter reads it.
    pub arg_text: Option<String>,
    /// #3951: a predicate written with a constant in an argument
    /// (`InRange(1, MaxQty)`), before the resolution pass has replaced the
    /// constant with the literal it is bound to. While this is set `kind` is a
    /// placeholder that nothing may read: the pass clears it once every
    /// argument resolves, and the checker reports an argument that did not.
    pub pending: Option<Box<PendingPred>>,
    /// #3951: the constants the pass substituted into this predicate, so a
    /// diagnostic and the IDE can name them. Empty for a literal-only predicate.
    pub from_const: Vec<ConstRef>,
    pub span: Span,
}

/// #3951: the arguments of a predicate written with a constant in one of them.
#[derive(Debug, Clone)]
pub struct PendingPred {
    /// The predicate's name as written (`InRange`, `MaxLength`, …).
    pub name: String,
    pub args: Vec<PendingArg>,
    /// The constants the resolution pass could not substitute, and why, for the
    /// checker to report as `bynk.refine.bound_not_literal` (or
    /// `bynk.resolve.const_cycle`). Empty until the pass has run.
    pub unresolved: Vec<UnresolvedBound>,
}

/// #3951: a constant a predicate argument names that is not usable as the
/// literal it stands for.
#[derive(Debug, Clone)]
pub struct UnresolvedBound {
    pub name: Ident,
    pub why: BoundRefusal,
}

/// Why a constant in a predicate argument was refused (ADR 0826's rule).
#[derive(Debug, Clone)]
pub enum BoundRefusal {
    /// No constant of that name is in scope.
    Unknown,
    /// The constant is declared a type other than exactly the argument's.
    Declared(String),
    /// The constant is not bound to a literal, or to another constant that is.
    NotLiteral,
    /// The constant is declared the refined type whose bound it names; the
    /// path is `const → type → const`.
    Cycle(Vec<String>),
}

/// One argument of a [`PendingPred`].
#[derive(Debug, Clone)]
pub enum PendingArg {
    /// A numeric literal written in place.
    Num(PredBound),
    /// A string literal written in place (`Matches`).
    Str(String),
    /// A constant to be replaced by the literal it denotes.
    Const(Ident),
}

#[derive(Debug, Clone)]
pub enum PredKind {
    Matches(String),
    InRange(IntBound, IntBound),
    /// `InRange` with float bounds (v0.21) — a separate variant so every
    /// `Int` refinement path stays untouched. Bounds keep their source
    /// lexemes (including any sign) so emitted runtime checks are
    /// byte-stable.
    InRangeF(FloatBound, FloatBound),
    /// `InRange` with decimal bounds (#2622): `InRange(0.00d, 100.00d)`.
    InRangeD(DecimalBound, DecimalBound),
    /// `InRange` with `Duration` bounds (#3948): `InRange(1.second, 1.day)`.
    InRangeDur(DurationBound, DurationBound),
    /// One-sided lower bound, inclusive (#3948): `AtLeast(60.seconds)`.
    AtLeast(PredBound),
    /// One-sided upper bound, inclusive (#3948).
    AtMost(PredBound),
    MinLength(i64),
    MaxLength(i64),
    Length(i64),
    NonNegative,
    Positive,
    NonEmpty,
    /// #2867: a `String` that is a real calendar date, exactly `YYYY-MM-DD`
    /// (years 0000-9999). The same date rule `Instant.fromIso` applies.
    IsoDate,
    /// #3873: a `String` that is a valid Cloudflare cron schedule
    /// ([`crate::cron::is_cron_expression`]).
    Cron,
}

/// #3950: a regex literal's leading `(?flags)` group of letters, split off: the
/// rest of the pattern and the letters. `None` when the literal opens with no
/// such group (a lookaround `(?=`, `(?!`, `(?<` or a non-capturing `(?:` is not
/// one). The one reading `Matches` and the `String` kernel's regex literals
/// share; whether the letters are valid is the checker's to say.
pub fn leading_regex_flag_group(literal: &str) -> Option<(&str, &str)> {
    let rest = literal.strip_prefix("(?")?;
    let end = rest.find(')')?;
    let flags = &rest[..end];
    (!flags.is_empty() && flags.chars().all(|c| c.is_ascii_alphabetic()))
        .then(|| (&rest[end + 1..], flags))
}

/// #3950: the pattern and `RegExp` flags a `Matches` argument runs as: the
/// leading flag group moved into the flags, and the `u` (Unicode) flag every
/// Bynk regex carries added. The checker has already refused an invalid group.
pub fn matches_pattern_and_flags(literal: &str) -> (String, String) {
    match leading_regex_flag_group(literal) {
        Some((pat, flags)) => (pat.to_string(), format!("{flags}u")),
        None => (literal.to_string(), "u".to_string()),
    }
}

/// #2867: is `s` exactly `YYYY-MM-DD` and a date that exists? The one
/// compile-time statement of the rule `IsoDate` enforces; the runtime's
/// `__bynkIsIsoDate` (`bynk-emit/runtime/src/time.ts`) is its TypeScript twin
/// and shares the calendar with `Instant.fromIso`.
pub fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let digits = |r: std::ops::Range<usize>| -> Option<u32> {
        let part = &b[r];
        if part.iter().all(u8::is_ascii_digit) {
            Some(part.iter().fold(0, |n, d| n * 10 + u32::from(d - b'0')))
        } else {
            None
        }
    };
    let (Some(year), Some(month), Some(day)) = (digits(0..4), digits(5..7), digits(8..10)) else {
        return false;
    };
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    (1..=days).contains(&day)
}

impl PredKind {
    pub fn name(&self) -> &'static str {
        match self {
            PredKind::Matches(_) => "Matches",
            PredKind::InRange(..)
            | PredKind::InRangeF(..)
            | PredKind::InRangeD(..)
            | PredKind::InRangeDur(..) => "InRange",
            PredKind::AtLeast(_) => "AtLeast",
            PredKind::AtMost(_) => "AtMost",
            PredKind::MinLength(_) => "MinLength",
            PredKind::MaxLength(_) => "MaxLength",
            PredKind::Length(_) => "Length",
            PredKind::NonNegative => "NonNegative",
            PredKind::Positive => "Positive",
            PredKind::NonEmpty => "NonEmpty",
            PredKind::IsoDate => "IsoDate",
            PredKind::Cron => "Cron",
        }
    }
}

/// #1651: the order a refinement's predicates are **checked** in at runtime:
/// every `Matches` after every other predicate, and otherwise source order.
///
/// A `Matches` pattern may take time polynomial in the input's length, and a
/// `MaxLength`/`Length` bound is what caps it (`bynk.types.polynomial_regex_capped`),
/// so the length checks must run first wherever the author wrote them. The order
/// is observable only in which failure a value failing several predicates
/// reports. Every runtime check site (`.of`, the boundary codec, `is`) and the
/// checker's compile-time literal check use this order, so they agree. The
/// canonical form a contract fingerprint hashes sorts its own copy and is
/// unaffected.
pub fn in_check_order<T>(preds: &[T], kind: impl Fn(&T) -> &PredKind) -> Vec<&T> {
    let (regex, rest): (Vec<&T>, Vec<&T>) = preds
        .iter()
        .partition(|p| matches!(kind(p), PredKind::Matches(_)));
    rest.into_iter().chain(regex).collect()
}

/// A function type parameter (v0.20a, `fn name[A, B](…)`). A struct rather
/// than a bare Ident so the ADR-0028 "bound-capable" promise is a later field
/// addition, not a representation change.
#[derive(Debug, Clone)]
pub struct TypeParam {
    pub name: Ident,
    /// Declared constraints, `T: C1 + C2` (constrained-generics slice 0). Empty
    /// for an unbounded parameter. Slice 0 admits only `Eq`; the checker
    /// reports any other name as `bynk.generics.unknown_constraint`.
    pub bounds: Vec<Ident>,
    pub span: Span,
}

/// One `A: C1 + C2` entry of a method's `where` clause (constrained-generics
/// slice 0): bounds a type parameter the method does not declare itself — the
/// receiver type's (`fn Box.has(self, x: A) -> Bool where A: Eq`).
#[derive(Debug, Clone)]
pub struct WhereBound {
    pub param: Ident,
    pub bounds: Vec<Ident>,
    pub span: Span,
}

/// A lambda expression (v0.20a): `(params) => expr` or `(params) => { … }`.
/// `=>` is the value arrow (shared with `match`); param annotations are
/// optional where an expected function type supplies them.
#[derive(Debug, Clone)]
pub struct LambdaExpr {
    pub params: Vec<LambdaParam>,
    pub body: Box<Expr>,
    pub span: Span,
    /// #2712: whether the author wrote the body as a `{ … }` block. Only read
    /// when a parameter is a pattern, whose desugaring wraps the body in a block
    /// either way; the formatter needs the source form back.
    pub block_body: bool,
}

/// A lambda parameter. A separate type from [`Param`] because its annotation
/// is optional — `Param.type_ref` stays mandatory at every signature site.
#[derive(Debug, Clone)]
pub struct LambdaParam {
    pub name: Ident,
    pub type_ref: Option<TypeRef>,
    pub span: Span,
    /// #2712: the irrefutable record pattern the author wrote in place of a name
    /// — `(Item { qty, .. }) => …`. `name` is then the hidden
    /// `__lambdaArg<offset>` (empty span, at the pattern), `type_ref` is `None`,
    /// and the lambda's body is already desugared to
    /// `{ let <pattern> = __lambdaArg<offset>; <body> }` through the `else`-less
    /// `let` (ADR 0484, #2654). The pattern is kept here for the checker (the
    /// parameter's type comes from its name) and to print the source form back.
    pub pattern: Option<Pattern>,
}

/// #2712: the prefix of every hidden lambda-parameter binder. See
/// [`LambdaParam::pattern`]; like [`LET_ELSE_BINDER_PREFIX`] it cannot collide
/// with a user identifier.
pub const LAMBDA_ARG_BINDER_PREFIX: &str = "__lambdaArg";

/// #2896: the prefix of the hidden name a wildcard lambda parameter (`_`) is
/// given — `__wild<offset>`, with an empty span at the `_`. The parameter takes
/// its type from the expected function type like a named one; the unique name
/// keeps `(_, _) => …` from emitting duplicate TS identifiers, and no user
/// identifier can spell it, so nothing in the body can refer to it.
pub const LAMBDA_WILDCARD_PREFIX: &str = "__wild";

impl LambdaParam {
    /// #2896: whether this is a `_` parameter. Keyed on the hidden prefix,
    /// which no user identifier can start with (identifiers do not begin with
    /// `_`); any new generated name must not reuse `__wild`.
    pub fn is_wildcard(&self) -> bool {
        self.pattern.is_none() && self.name.name.starts_with(LAMBDA_WILDCARD_PREFIX)
    }
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    /// v0.20a: `[A, B]` type parameters; empty for non-generic functions.
    pub type_params: Vec<TypeParam>,
    /// Free function or method (`TypeName.methodName`). See [`FnName`].
    pub name: FnName,
    pub params: Vec<Param>,
    pub return_type: TypeRef,
    /// #2868: `given C1, C2` on a context-level function, parsed straight after
    /// the return type: the capabilities the body may use, and that every
    /// caller must itself have in scope. Empty when absent.
    pub given: Vec<CapRef>,
    /// `where A: Eq, …`, parsed between the return type and the contract
    /// clauses; empty when absent. Bounds receiver type parameters (and may
    /// restate the method's own).
    pub where_bounds: Vec<WhereBound>,
    /// v0.115: preconditions (`requires <name>: <pred>`), parsed between the
    /// return type and the body. A contract clause is the invariant predicate
    /// attached to a function (ADR 0144 — one predicate surface); `requires`
    /// scopes over the parameters only.
    pub requires: Vec<Contract>,
    /// v0.115: postconditions (`ensures <name>: <pred>`). Scopes over the
    /// parameters *and* `result`, the contextual binding for the return value.
    pub ensures: Vec<Contract>,
    pub body: Block,
    /// True when the first parameter is the special `self` parameter. Only
    /// valid for method declarations.
    pub has_self: bool,
    /// Documentation block attached to this declaration (v0.3).
    pub documentation: Option<Doc>,
    /// #2618: the span of a leading `private` modifier, when the declaration
    /// is unit-private: visible across its own unit's files (and to that
    /// unit's suites), never through `uses`. `None` is the default, public.
    pub private: Option<Span>,
    pub span: Span,
    pub trivia: Trivia,
}

/// A function-declaration name: either a free function `f` or a method
/// `T.method` (v0.2 §3.6).
#[derive(Debug, Clone)]
pub enum FnName {
    /// `fn name(...)` — a free function.
    Free(Ident),
    /// `fn TypeName.methodName(...)` — a method attached to a type.
    Method {
        type_name: Ident,
        method_name: Ident,
    },
}

impl FnName {
    /// The function's short name for diagnostics. For methods returns the
    /// method portion only; the type prefix is recovered via `type_name`.
    pub fn ident(&self) -> &Ident {
        match self {
            FnName::Free(id) => id,
            FnName::Method { method_name, .. } => method_name,
        }
    }

    /// For methods, the attached type's identifier; `None` for free fns.
    pub fn type_name(&self) -> Option<&Ident> {
        match self {
            FnName::Free(_) => None,
            FnName::Method { type_name, .. } => Some(type_name),
        }
    }

    /// The displayed full name (e.g., `Money.add` or `parseSku`).
    pub fn display(&self) -> String {
        match self {
            FnName::Free(id) => id.name.clone(),
            FnName::Method {
                type_name,
                method_name,
            } => format!("{}.{}", type_name.name, method_name.name),
        }
    }
}

/// A brace-delimited block of statements ending in a tail expression
/// whose value is the block's value (spec v0.1 §3.1).
#[derive(Debug, Clone)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub tail: Box<Expr>,
    pub span: Span,
    /// Line comments that appear between the last statement (or the
    /// opening brace) and the tail expression. Preserved here because
    /// expressions do not carry trivia in v1.1.
    pub tail_leading_comments: Vec<Comment>,
    /// `true` when the block was written with no explicit tail expression and
    /// the parser synthesised a `()` (unit) tail (v0.146, ADR 0170). The tail
    /// is a real `ExprKind::UnitLit` either way; this flag records that it was
    /// *implicit* so the formatter can omit it (Bynk has no statement
    /// terminator, so a printed `()` would re-attach to the last statement on
    /// re-parse — `x` `()` → `x()`). The parser re-derives the implicit unit
    /// tail, so omitting it is loss-free.
    pub implicit_tail: bool,
}

impl Block {
    /// Whether this block is a synthesised empty unit block — no statements and
    /// an *implicit* `()` tail (v0.146, ADR 0170). This is exactly the shape the
    /// parser inserts for an `if` with no `else` branch, so both the checker
    /// (gating the else-less form to unit) and the formatter (omitting the
    /// synthetic `else { () }`) recognise it here.
    pub fn is_synth_unit(&self) -> bool {
        self.statements.is_empty()
            && self.implicit_tail
            && matches!(self.tail.kind, ExprKind::UnitLit)
    }
}

/// Block-level statement.
#[derive(Debug, Clone)]
pub enum Statement {
    /// `let name (: T)? = expr` — pure binding (v0.1).
    Let(LetStmt),
    /// `let name (: T)? <- expr` — effectful binding (v0.5).
    EffectLet(LetStmt),
    /// `expect expr` — verify a Bool predicate at test runtime (v0.7; renamed
    /// from `assert` in v0.112). Only valid inside test case bodies.
    Expect(ExpectStmt),
    /// `do expr` — an effect-performing expression statement (v0.146, ADR 0170).
    /// Runs an `Effect[T]` and discards its result — the binder-free sugar for
    /// `let _ <- expr`. Legal only in an effectful body; the operand MUST be an
    /// `Effect[T]` whose `T` is not a `Result` (a `Result` keeps the explicit
    /// `let _ <- e`, so dropping an `Err` stays visible; amended by #3436).
    Do(DoStmt),
    /// `name := expr` — a `Cell` store write (v0.81, storage track). The
    /// unconditional write form; `.update(fn)` (a method call) is the
    /// read-modify-write form. ADR 0108.
    Assign(AssignStmt),
    /// `advance Clock by <Duration>` — move the harness clock forward
    /// (#2137, end-to-end testing track §3.4). `advance` is contextual: it
    /// opens a statement only before `<Ident> by`. Only valid in a `case` body.
    Advance(AdvanceStmt),
    /// `seed <instance> raw <json>` — write an agent instance's stored record before the case
    /// first touches it (#5157). `seed` is contextual: it opens a statement only before an
    /// identifier, which no expression continues with. Only valid in a `case` body.
    Seed(SeedStmt),
    /// `fire <instance>.<timer>(<args>)` — run an agent's timer handler now, pending or not (#5733).
    /// `fire` is contextual: it opens a statement only before an identifier. Only valid in a `case`
    /// body.
    Fire(FireStmt),
    /// `par { let a <- e1  let b <- e2 }` — a concurrent binding block (#2640,
    /// concurrent-effects slice 0). `par` is contextual: it opens a statement
    /// only before `{`. The parser admits any statements inside; the checker
    /// accepts only `let x <- e` and `do e`.
    Par(ParStmt),
}

impl Statement {
    pub fn span(&self) -> Span {
        match self {
            Statement::Let(l) | Statement::EffectLet(l) => l.span,
            Statement::Expect(a) => a.span,
            Statement::Do(d) => d.span,
            Statement::Assign(a) => a.span,
            Statement::Advance(a) => a.span,
            Statement::Seed(s) => s.span,
            Statement::Fire(f) => f.span,
            Statement::Par(p) => p.span,
        }
    }
}

/// #2640: a `par { … }` block. `statements` is what the author wrote between
/// the braces, unvalidated: the checker rejects every form but the effectful
/// `let` and `do` (`bynk.par.invalid_statement`), so the editor still sees the
/// rejected statement in place.
#[derive(Debug, Clone)]
pub struct ParStmt {
    /// The contextual `par` keyword.
    pub keyword: Span,
    pub statements: Vec<Statement>,
    /// Comments between the last statement and the closing `}`.
    pub closing_comments: Vec<Comment>,
    pub span: Span,
    pub trivia: Trivia,
}

/// #2137: `advance <Cap> by <amount>` — moves the case's harness clock forward
/// by a `Duration`. `cap` must be `Clock` (the checker refuses any other).
#[derive(Debug, Clone)]
pub struct AdvanceStmt {
    /// The contextual `advance` keyword.
    pub keyword: Span,
    /// The capability whose time moves (`Clock`).
    pub cap: Ident,
    /// The `Duration` to move it by.
    pub amount: Expr,
    pub span: Span,
    pub trivia: Trivia,
}

/// #5733: `fire <instance>.<timer>(<args>)` — runs an agent's timer handler at once, whether or not
/// one is pending. The only way to test a repeated firing.
#[derive(Debug, Clone)]
pub struct FireStmt {
    /// The contextual `fire` keyword.
    pub keyword: Span,
    /// The timer to run, as written: `Basket("b1").expire("o1")`, a method call on an instance.
    pub call: Expr,
    pub span: Span,
    pub trivia: Trivia,
}

/// #5157: `seed <instance> raw <json>` — writes `json`, the record an agent instance holds in
/// storage, before the case first reaches the instance. The first call then loads it through the
/// real `loadState` chain, so a test can start from a record an earlier build wrote.
#[derive(Debug, Clone)]
pub struct SeedStmt {
    /// The contextual `seed` keyword.
    pub keyword: Span,
    /// The instance written into: `Agent(key)`, checked to be one.
    pub instance: Expr,
    /// What is written.
    pub body: SeedBody,
    pub span: Span,
    pub trivia: Trivia,
}

/// What a `seed` writes.
#[derive(Debug, Clone)]
pub enum SeedBody {
    /// `raw <json>`: the stored record as JSON text, written as given and unchecked. `raw` is a
    /// contextual word, matched by text like `faults`.
    Raw {
        /// The contextual `raw` keyword.
        keyword: Span,
        /// A `String`: the JSON object stored under the instance's `"state"` key.
        json: Expr,
    },
    /// `at <N> { <field>: <value>, … }`: the record a build at schema version `N` wrote, its
    /// fields checked against the lock's snapshot for `N`. `at` is a contextual word.
    Typed {
        /// The contextual `at` keyword.
        keyword: Span,
        /// The version: an `Int` literal.
        version: Expr,
        /// Each stored field and its value; a field is always written `name: value`.
        fields: Vec<FieldInit>,
        /// The comments between the fields; `None` when there are none.
        trivia: Option<Box<ListTrivia>>,
    },
}

impl SeedBody {
    /// The expressions the body holds, in source order.
    pub fn exprs(&self) -> Vec<&Expr> {
        match self {
            SeedBody::Raw { json, .. } => vec![json],
            SeedBody::Typed {
                version, fields, ..
            } => std::iter::once(version)
                .chain(fields.iter().filter_map(|f| f.value.as_ref()))
                .collect(),
        }
    }
}

/// #2842: the `matches snapshot "<name>"` tail of an `expect`. `matches` and
/// `snapshot` are contextual words, matched by text like `faults`.
#[derive(Debug, Clone)]
pub struct SnapshotClause {
    /// The snapshot's name (the literal's text), unique within its case.
    pub name: String,
    /// The `matches` keyword through the closing quote of the name.
    pub span: Span,
    /// The name literal.
    pub name_span: Span,
}

#[derive(Debug, Clone)]
pub struct ExpectStmt {
    pub value: Expr,
    /// #2842: `expect <value> matches snapshot "<name>"` compares `value`'s
    /// canonical JSON to a stored snapshot instead of asserting a `Bool`. `None`
    /// for every other `expect`.
    pub snapshot: Option<SnapshotClause>,
    pub span: Span,
    pub trivia: Trivia,
}

/// `name := expr` — a `Cell` store write (v0.81, storage track). `target` is the
/// `Cell` field being written (a bare name for now; the checker resolves it to a
/// `store` field). `value` is the new value.
#[derive(Debug, Clone)]
pub struct AssignStmt {
    pub target: Ident,
    pub value: Expr,
    pub span: Span,
    pub trivia: Trivia,
}

#[derive(Debug, Clone)]
pub struct LetStmt {
    pub name: Ident,
    pub type_annot: Option<TypeRef>,
    pub value: Expr,
    /// v0.182 (#664): the call-site `by <Actor>(<identity>)` clause on an
    /// `EffectLet` whose value addresses a test service handler. `None` on a pure
    /// `Let` (the `by` is parsed only in the `<-` arm) and on an effect-let with
    /// no principal.
    pub principal: Option<CallSiteActor>,
    /// #2010: set when this binding is the hidden one a `let <pattern> … else …`
    /// statement desugars into. `None` for every binding the author wrote.
    pub let_else: Option<LetElse>,
    pub span: Span,
    pub trivia: Trivia,
}

/// #2010: what remains of a `let <pattern> <- e else …` (or `= e else …`)
/// statement once the parser has desugared it.
///
/// The parser rewrites `let P <- e else E` followed by the rest of the block
/// into a hidden binding, `let __letElse<offset> <- e`, and a `match` on it as
/// the block's tail: `P => { rest of the block }` first, then either
/// `_ => E` (an `else` block) or the `else match` arms. Everything downstream
/// (checker, emitter, editor) sees only that ordinary `match`. This marker,
/// carried on the hidden binding, is what lets the formatter print the sugar
/// back and the checker word its diagnostics in the author's terms.
#[derive(Debug, Clone)]
pub struct LetElse {
    /// Whether the `else` was a block or a `match { arms }`.
    pub form: LetElseForm,
    /// The `else` keyword (empty, at the end of the statement, for [`LetElseForm::Plain`]).
    pub else_span: Span,
    /// #2654: for a record pattern, the source ranges whose deletion leaves the
    /// `else`-less form — any parentheses around the pattern, and the `else`
    /// clause with the space before it. Empty for every other pattern, and for
    /// the plain form.
    pub remove_else: Vec<Span>,
}

/// #2010: the spellings of a `let … else` fallback (and, #2654, its absence).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LetElseForm {
    /// `else { … }` — desugared to a trailing `_ => { … }` arm.
    Block,
    /// `else match { arms }` — the arms follow the pattern's arm unchanged.
    Match,
    /// No `else` at all (#2654): an irrefutable record pattern, `let Item { sku, .. } = e`,
    /// desugared to a one-arm `match`. `else_span` is then empty, at the end of
    /// the statement.
    Plain,
}

/// #2010: the prefix of every hidden `let … else` binding. User identifiers
/// start with a letter (the lexer's `Ident` rule), so no user name can collide
/// with it, and the emitter already treats `__`-prefixed names as its own.
pub const LET_ELSE_BINDER_PREFIX: &str = "__letElse";

impl Expr {
    /// #2010: whether this is the `match` a `let <pattern> … else …` was
    /// desugared into — one whose scrutinee is the hidden binder. It is not an
    /// expression the author wrote, so source-level tools (refactorings,
    /// diagnostics) treat it as the statement it came from.
    pub fn is_let_else_match(&self) -> bool {
        matches!(
            &self.kind,
            ExprKind::Match { discriminant, .. }
                if matches!(&discriminant.kind, ExprKind::Ident(i) if i.name.starts_with(LET_ELSE_BINDER_PREFIX))
        )
    }
}

impl Block {
    /// #5743: when the block's tail is the `match` a `let <pattern> … else …`
    /// was desugared into, the value the author wrote and the arms: the `match`
    /// with the hidden binder read back as what it holds. An analysis that
    /// reasons about, or prints, what a `match` tests reads it here.
    pub fn let_else_match(&self) -> Option<(&Expr, &[MatchArm])> {
        let ExprKind::Match { arms, .. } = &self.tail.kind else {
            return None;
        };
        match self.statements.last()? {
            Statement::Let(l) | Statement::EffectLet(l)
                if l.let_else.is_some() && self.tail.is_let_else_match() =>
            {
                Some((&l.value, arms))
            }
            _ => None,
        }
    }
}

/// #2010: whether `name` is a binding the compiler generated rather than one
/// the author wrote. Editor surfaces (inlay hints, locals, symbols) skip these.
pub fn is_generated_binding(name: &str) -> bool {
    name.starts_with("__")
}

/// `do expr` — an effect-performing expression statement (v0.146, ADR 0170).
/// `value` is the awaited effect, which MUST be an `Effect[T]` with `T` not a `Result`.
#[derive(Debug, Clone)]
pub struct DoStmt {
    pub value: Expr,
    pub span: Span,
    pub trivia: Trivia,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: Ident,
    pub type_ref: TypeRef,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypeRef {
    Base(BaseType, Span),
    Named(Ident),
    /// `Result[T, E]` — the built-in generic Result type (v0.1).
    Result(Box<TypeRef>, Box<TypeRef>, Span),
    /// `Option[T]` — the built-in generic Option type (v0.2).
    Option(Box<TypeRef>, Span),
    /// `Effect[T]` — the built-in generic Effect type (v0.5).
    Effect(Box<TypeRef>, Span),
    /// `HttpResult[T]` or `HttpResult[T, E]` — the built-in HTTP-result sum (v0.9). The optional
    /// second argument is the element a `Streaming` body carries (`String` or `SseEvent`, #4394);
    /// without it a `Streaming` body is the lenient `Stream[String]`-or-`Stream[SseEvent]` it always was.
    HttpResult(Box<TypeRef>, Option<Box<TypeRef>>, Span),
    /// `QueueResult` — the built-in queue verdict sum (`Ack | Retry`),
    /// non-generic; the required return of a queue handler (v0.44).
    QueueResult(Span),
    /// `Asset` — a static file declared by `asset name = "path"` (#1883,
    /// slice 1a, [DECISION H]). Non-generic, like `QueueResult`; its one
    /// field is `.url : String`.
    Asset(Span),
    /// `RequestHeaders` (#2341, decision A) — an HTTP handler's read-only view
    /// of the request's headers, the type of its `headers` parameter.
    /// Non-generic and opaque: `get`, `bearer`, `clientIp`. Never stored or
    /// sent (it has no wire form).
    RequestHeaders(Span),
    /// `RequestQuery` (#2854, decision B) — an HTTP handler's read-only view
    /// of the request's query string, the type of its `query` parameter when
    /// it wants raw access: `get`, `all`, `params`. Never stored or sent.
    RequestQuery(Span),
    /// `RequestCookies` (#3277, decision A) — an HTTP handler's read-only view
    /// of the request's `Cookie` header, the type of its `cookies` parameter
    /// when it wants raw access (a prefixed name such as `__Host-sid`): `get`,
    /// `all`, `names`. Never stored or sent.
    RequestCookies(Span),
    /// `TokenClaims` (#2380, L5) — the verified claims of an `Oidc` actor's
    /// token, read through its binder (`who.claims`). Read-only, never stored
    /// or sent.
    TokenClaims(Span),
    /// `BoundaryRejection` (#2341, decision C) — why the router refused a
    /// request before any handler ran; the type of an `on rejected` handler's
    /// parameter. Opaque here (its variants are matched, never built). Never
    /// stored or sent.
    BoundaryRejection(Span),
    /// `List[T]` — the built-in generic immutable list type (v0.20b).
    List(Box<TypeRef>, Span),
    /// `Map[K, V]` — the built-in generic immutable map type (v0.20b).
    /// Keys are confined to `Key` types
    /// (`bynk.types.not_keyable`).
    Map(Box<TypeRef>, Box<TypeRef>, Span),
    /// `Set[T]` — the built-in generic immutable set type (standard-library
    /// K6a, #2596). Insertion-ordered like `Map`; elements are confined to the
    /// `Map`-key rule (`bynk.types.not_keyable`).
    Set(Box<TypeRef>, Span),
    /// `Query[T]` — the built-in lazy storage-read description (v0.91, ADR 0115).
    /// Nameable in a pure helper's return type; non-storable and non-boundary
    /// (like `Effect`/`Fn`).
    Query(Box<TypeRef>, Span),
    /// `Stream[T]` — the value-over-time primitive (v0.100, real-time track
    /// slice 0). A lazy, pull-shaped sequence produced over time; non-storable
    /// and non-boundary (like `Query`/`Effect`/`Fn`).
    Stream(Box<TypeRef>, Span),
    /// `Connection[F]` — a held WebSocket connection (v0.102, real-time track
    /// slice 2). `F` is the server→client frame type. A `Held` resource:
    /// non-serialisable, non-boundary, and governed by the linearity discipline
    /// (§2.9); storable only in `Cell[Option[Connection]]` / `Map[K, Connection]`.
    Connection(Box<TypeRef>, Span),
    /// `History[Agent]` — a generated, driven call-history of an agent (v0.119,
    /// testing track slice 7, ADR 0155). A test-only generator, legal only in
    /// `for all` binding position inside a `property`; it is not a value type,
    /// so it never resolves in a field/param/return position. The bound subject
    /// behaves as an ordinary `List[Step]`.
    History(Box<TypeRef>, Span),
    /// `ValidationError` — the built-in error type used by refined-type
    /// constructors (v0.1).
    ValidationError(Span),
    /// `DecodeError` — the built-in JSON-decode error type (v0.22b). A
    /// uniform record (`kind`/`path`/`message`, all `String`) the codec
    /// maps `BoundaryError` variants and parse failures into.
    DecodeError(Span),
    /// `()` — the unit type (v0.5).
    Unit(Span),
    /// `A -> B` / `(A, B) -> C` / `() -> B` — a function type (v0.20a).
    /// Right-associative; effectful iff the return type is `Effect[_]`
    /// (the structural rule). Confined to non-boundary positions
    /// (`bynk.types.function_at_boundary`).
    Fn(Vec<TypeRef>, Box<TypeRef>, Span),
    /// `Name[Arg, …]` — an application of a user-declared generic type
    /// (v0.157, ADR 0183). `name` is a user type name (never a built-in
    /// generic, which each have a dedicated variant above). Arity and the
    /// existence of the referenced type are checked in the resolver.
    App {
        name: Ident,
        args: Vec<TypeRef>,
        span: Span,
    },
}

impl TypeRef {
    pub fn span(&self) -> Span {
        match self {
            TypeRef::Base(_, s) => *s,
            TypeRef::Named(id) => id.span,
            TypeRef::Result(_, _, s) => *s,
            TypeRef::Option(_, s) => *s,
            TypeRef::Effect(_, s) => *s,
            TypeRef::HttpResult(_, _, s) => *s,
            TypeRef::QueueResult(s) => *s,
            TypeRef::Asset(s) => *s,
            TypeRef::RequestHeaders(s) => *s,
            TypeRef::RequestQuery(s) => *s,
            TypeRef::RequestCookies(s) => *s,
            TypeRef::TokenClaims(s) => *s,
            TypeRef::BoundaryRejection(s) => *s,
            TypeRef::List(_, s) => *s,
            TypeRef::Map(_, _, s) => *s,
            TypeRef::Set(_, s) => *s,
            TypeRef::Query(_, s) => *s,
            TypeRef::Stream(_, s) => *s,
            TypeRef::Connection(_, s) => *s,
            TypeRef::History(_, s) => *s,
            TypeRef::ValidationError(s) => *s,
            TypeRef::DecodeError(s) => *s,
            TypeRef::Unit(s) => *s,
            TypeRef::Fn(_, _, s) => *s,
            TypeRef::App { span, .. } => *span,
        }
    }
}

/// K-streams (#2623): where `t` reaches a `Stream`, as the chain of fields it
/// is reached through (`["Bundle.download", "Download.body"]`), or `None`. A
/// bare `Stream` (or one inside a wrapper) is the empty chain. A record or sum
/// may carry a stream; such a type is then non-boundary like the stream
/// itself, and this is the walk every boundary check uses to find it. It
/// follows named and applied types into their declarations (a generic
/// record's own fields too, so `Wrap[T] = { s: Stream[T] }` is found through
/// `Wrap[Int]`), but not into a function type, which is rejected at a
/// boundary on its own. Terminates via the `visited` set.
pub fn stream_path(
    t: &TypeRef,
    types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
) -> Option<Vec<String>> {
    fn walk(
        t: &TypeRef,
        types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
        visited: &mut std::collections::HashSet<String>,
    ) -> Option<Vec<String>> {
        match t {
            TypeRef::Stream(..) => Some(Vec::new()),
            TypeRef::Named(id) => named(&id.name, types, visited),
            TypeRef::App { name, args, .. } => named(&name.name, types, visited)
                .or_else(|| args.iter().find_map(|a| walk(a, types, visited))),
            TypeRef::Option(a, _)
            | TypeRef::List(a, _)
            | TypeRef::Set(a, _)
            | TypeRef::Effect(a, _)
            | TypeRef::HttpResult(a, _, _)
            | TypeRef::Query(a, _)
            | TypeRef::Connection(a, _)
            | TypeRef::History(a, _) => walk(a, types, visited),
            TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
                walk(a, types, visited).or_else(|| walk(b, types, visited))
            }
            TypeRef::Fn(..)
            | TypeRef::Base(..)
            | TypeRef::QueueResult(_)
            | TypeRef::Asset(_)
            | TypeRef::RequestHeaders(_)
            | TypeRef::RequestQuery(_)
            | TypeRef::RequestCookies(_)
            | TypeRef::TokenClaims(_)
            | TypeRef::BoundaryRejection(_)
            | TypeRef::ValidationError(_)
            | TypeRef::DecodeError(_)
            | TypeRef::Unit(_) => None,
        }
    }
    fn named(
        name: &str,
        types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
        visited: &mut std::collections::HashSet<String>,
    ) -> Option<Vec<String>> {
        if !visited.insert(name.to_string()) {
            return None;
        }
        let decl = types.get(name)?;
        let fields: Vec<(String, &TypeRef)> = match &decl.body {
            TypeBody::Record(r) => r
                .fields
                .iter()
                .map(|f| (format!("{name}.{}", f.name.name), &f.type_ref))
                .collect(),
            TypeBody::Sum(s) => s
                .variants
                .iter()
                .flat_map(|v| {
                    v.payload.iter().map(move |p| {
                        (
                            format!("{name}.{}.{}", v.name.name, p.name.name),
                            &p.type_ref,
                        )
                    })
                })
                .collect(),
            // #3806: the collection written on the right-hand side is walked like a field.
            TypeBody::RefinedCollection { shape, .. } => vec![(name.to_string(), shape)],
            TypeBody::Refined { .. } | TypeBody::Opaque { .. } => Vec::new(),
        };
        fields.into_iter().find_map(|(at, t)| {
            walk(t, types, visited).map(|mut rest| {
                rest.insert(0, at);
                rest
            })
        })
    }
    walk(t, types, &mut std::collections::HashSet::new())
}

/// K-streams (#2623): whether the named type `name` carries a `Stream` in a
/// field, at any depth ([`stream_path`]). Such a type has no codec.
pub fn type_carries_stream(
    name: &str,
    types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
) -> bool {
    stream_path(
        &TypeRef::Named(Ident {
            name: name.to_string(),
            span: Span::default(),
        }),
        types,
    )
    .is_some()
}

/// Every type name `t` mentions, descending through wrappers and generic arguments.
pub fn type_ref_heads(t: &TypeRef) -> Vec<String> {
    let mut out = Vec::new();
    heads(t, &mut out);
    out
}

/// Every type name a type mentions (heads of applications and named types,
/// descending through wrappers and generic arguments), pushed onto `out`.
#[cfg(test)]
pub(crate) fn collect_type_heads(t: &TypeRef, out: &mut Vec<String>) {
    heads(t, out)
}

fn heads(t: &TypeRef, out: &mut Vec<String>) {
    match t {
        TypeRef::Named(id) => out.push(id.name.clone()),
        TypeRef::App {
            name: app_name,
            args,
            ..
        } => {
            out.push(app_name.name.clone());
            for a in args {
                heads(a, out);
            }
        }
        TypeRef::Option(a, _)
        | TypeRef::List(a, _)
        | TypeRef::Set(a, _)
        | TypeRef::Effect(a, _)
        | TypeRef::Query(a, _)
        | TypeRef::Stream(a, _)
        | TypeRef::Connection(a, _)
        | TypeRef::History(a, _) => heads(a, out),
        TypeRef::HttpResult(a, e, _) => {
            heads(a, out);
            if let Some(e) = e {
                heads(e, out);
            }
        }
        TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
            heads(a, out);
            heads(b, out);
        }
        TypeRef::Fn(ps, r, _) => {
            for p in ps {
                heads(p, out);
            }
            heads(r, out);
        }
        TypeRef::Base(..)
        | TypeRef::QueueResult(_)
        | TypeRef::Asset(_)
        | TypeRef::RequestHeaders(_)
        | TypeRef::RequestQuery(_)
        | TypeRef::RequestCookies(_)
        | TypeRef::TokenClaims(_)
        | TypeRef::BoundaryRejection(_)
        | TypeRef::ValidationError(_)
        | TypeRef::DecodeError(_)
        | TypeRef::Unit(_) => {}
    }
}
fn body_heads(decl: &TypeDecl, out: &mut Vec<String>) {
    match &decl.body {
        TypeBody::Record(r) => {
            for f in &r.fields {
                heads(&f.type_ref, out);
            }
        }
        TypeBody::Sum(s) => {
            for v in &s.variants {
                for p in &v.payload {
                    heads(&p.type_ref, out);
                }
            }
        }
        TypeBody::RefinedCollection { shape, .. } => heads(shape, out),
        TypeBody::Refined { .. } | TypeBody::Opaque { .. } => {}
    }
}

/// Whether type `to` is reachable from the body of type `from`, following every
/// named / applied head. Terminates via a `visited` set.
fn type_reaches(
    from: &str,
    to: &str,
    types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
) -> bool {
    let Some(root) = types.get(from) else {
        return false;
    };
    let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut stack: Vec<String> = Vec::new();
    body_heads(root, &mut stack);
    while let Some(n) = stack.pop() {
        if n == to {
            return true;
        }
        if !visited.insert(n.clone()) {
            continue;
        }
        if let Some(decl) = types.get(&n) {
            body_heads(decl, &mut stack);
        }
    }
    false
}

/// v0.174 (#592): does the generic record type `name` transitively contain a
/// reference to itself — through any field-type path, including collection and
/// `Option` wrappers, sum-variant payloads, and generic type arguments? Such a
/// type has no finite set of monomorphised boundary codecs: uniform recursion
/// (`Node[T] = { next: Option[Node[T]] }`) would need a self-referential codec
/// chain the per-instantiation model does not yet generate, and polymorphic
/// recursion (`Weird[T] = { next: Option[Weird[List[T]]] }`) an unbounded set of
/// instantiations. A recursive generic declares and works in memory; it is
/// refused only where a codec is required
/// (`bynk.generics.recursive_generic_at_boundary`, found by
/// [`recursive_generic_path`]), and polymorphic recursion is refused at its
/// declaration (`bynk.generics.polymorphic_recursion`, found by
/// [`polymorphic_recursion_edges`]).
///
/// Detection is reachability over the type-containment graph: `name` is
/// recursive iff it is reachable from its own body, following every named /
/// applied head and descending into every wrapper, map/result pair, function
/// position, and generic argument. Terminates via the `visited` set.
pub fn generic_record_is_recursive(
    name: &str,
    types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
) -> bool {
    type_reaches(name, name, types)
}

/// #3192: a recursive generic type reached from some type, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecursiveGenericPath {
    /// The recursive generic declaration's name.
    pub name: String,
    /// `"record"` or `"sum"`, from the declaration.
    pub noun: &'static str,
    /// The field chain the generic is reached through from the type asked
    /// about (`["Holder.t"]`); empty when the type is itself an application of
    /// the recursive generic.
    pub path: Vec<String>,
}

/// #3192: where `t` reaches an application of a recursive generic type
/// ([`generic_record_is_recursive`]), as the field chain it is reached through.
/// A recursive generic declares and works in memory but has no codec yet, so
/// every position that serialises uses this walk. It follows named and applied
/// types into their declarations, as [`stream_path`] does, so a record that
/// merely *contains* `Tree[Int]` is found where the record is used. It does not
/// enter a function type, which is refused at a boundary on its own. Terminates
/// via the `visited` set.
pub fn recursive_generic_path(
    t: &TypeRef,
    types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
) -> Option<RecursiveGenericPath> {
    fn walk(
        t: &TypeRef,
        types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
        visited: &mut std::collections::HashSet<String>,
    ) -> Option<RecursiveGenericPath> {
        match t {
            TypeRef::App { name, args, .. } => {
                if types
                    .get(&name.name)
                    .is_some_and(|d| !d.type_params.is_empty())
                    && generic_record_is_recursive(&name.name, types)
                {
                    return Some(RecursiveGenericPath {
                        noun: match types.get(&name.name).map(|d| &d.body) {
                            Some(TypeBody::Sum(_)) => "sum",
                            _ => "record",
                        },
                        name: name.name.clone(),
                        path: Vec::new(),
                    });
                }
                named(&name.name, types, visited)
                    .or_else(|| args.iter().find_map(|a| walk(a, types, visited)))
            }
            TypeRef::Named(id) => named(&id.name, types, visited),
            TypeRef::Option(a, _)
            | TypeRef::List(a, _)
            | TypeRef::Set(a, _)
            | TypeRef::Effect(a, _)
            | TypeRef::HttpResult(a, _, _)
            | TypeRef::Query(a, _)
            | TypeRef::Connection(a, _)
            | TypeRef::History(a, _) => walk(a, types, visited),
            TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
                walk(a, types, visited).or_else(|| walk(b, types, visited))
            }
            TypeRef::Stream(..)
            | TypeRef::Fn(..)
            | TypeRef::Base(..)
            | TypeRef::QueueResult(_)
            | TypeRef::Asset(_)
            | TypeRef::RequestHeaders(_)
            | TypeRef::RequestQuery(_)
            | TypeRef::RequestCookies(_)
            | TypeRef::TokenClaims(_)
            | TypeRef::BoundaryRejection(_)
            | TypeRef::ValidationError(_)
            | TypeRef::DecodeError(_)
            | TypeRef::Unit(_) => None,
        }
    }
    fn named(
        name: &str,
        types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
        visited: &mut std::collections::HashSet<String>,
    ) -> Option<RecursiveGenericPath> {
        if !visited.insert(name.to_string()) {
            return None;
        }
        let decl = types.get(name)?;
        let fields: Vec<(String, &TypeRef)> = match &decl.body {
            TypeBody::Record(r) => r
                .fields
                .iter()
                .map(|f| (format!("{name}.{}", f.name.name), &f.type_ref))
                .collect(),
            TypeBody::Sum(s) => s
                .variants
                .iter()
                .flat_map(|v| {
                    v.payload.iter().map(move |p| {
                        (
                            format!("{name}.{}.{}", v.name.name, p.name.name),
                            &p.type_ref,
                        )
                    })
                })
                .collect(),
            // #3806: the collection written on the right-hand side is walked like a field.
            TypeBody::RefinedCollection { shape, .. } => vec![(name.to_string(), shape)],
            TypeBody::Refined { .. } | TypeBody::Opaque { .. } => Vec::new(),
        };
        fields.into_iter().find_map(|(at, t)| {
            walk(t, types, visited).map(|mut rest| {
                rest.path.insert(0, at);
                rest
            })
        })
    }
    walk(t, types, &mut std::collections::HashSet::new())
}

/// #3192: the recursive edges of generic type `decl` that are not *uniform*,
/// as `(callee, span)`. A recursive edge is an application, in the body, of a
/// generic that reaches `decl` again (`decl` itself, or a mutually recursive
/// partner); it is uniform when its arguments are exactly `decl`'s own type
/// parameters, in order. Anything else (`Weird[List[T]]` inside `Weird[T]`,
/// `Pair[B, A]` inside `Pair[A, B]`) is polymorphic recursion, which generates
/// an unbounded set of instantiations and is refused at the declaration
/// (`bynk.generics.polymorphic_recursion`). Conservative by design.
pub fn polymorphic_recursion_edges(
    decl: &TypeDecl,
    types: &std::collections::HashMap<String, std::sync::Arc<TypeDecl>>,
) -> Vec<(String, Span)> {
    fn apps<'a>(t: &'a TypeRef, out: &mut Vec<(&'a Ident, &'a [TypeRef], Span)>) {
        match t {
            TypeRef::App { name, args, span } => {
                out.push((name, args, *span));
                for a in args {
                    apps(a, out);
                }
            }
            TypeRef::Option(a, _)
            | TypeRef::List(a, _)
            | TypeRef::Set(a, _)
            | TypeRef::Effect(a, _)
            | TypeRef::HttpResult(a, _, _)
            | TypeRef::Query(a, _)
            | TypeRef::Stream(a, _)
            | TypeRef::Connection(a, _)
            | TypeRef::History(a, _) => apps(a, out),
            TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
                apps(a, out);
                apps(b, out);
            }
            TypeRef::Fn(ps, r, _) => {
                for p in ps {
                    apps(p, out);
                }
                apps(r, out);
            }
            TypeRef::Named(_)
            | TypeRef::Base(..)
            | TypeRef::QueueResult(_)
            | TypeRef::Asset(_)
            | TypeRef::RequestHeaders(_)
            | TypeRef::RequestQuery(_)
            | TypeRef::RequestCookies(_)
            | TypeRef::TokenClaims(_)
            | TypeRef::BoundaryRejection(_)
            | TypeRef::ValidationError(_)
            | TypeRef::DecodeError(_)
            | TypeRef::Unit(_) => {}
        }
    }
    if decl.type_params.is_empty() || !generic_record_is_recursive(&decl.name.name, types) {
        return Vec::new();
    }
    let mut found = Vec::new();
    match &decl.body {
        TypeBody::Record(r) => {
            for f in &r.fields {
                apps(&f.type_ref, &mut found);
            }
        }
        TypeBody::Sum(s) => {
            for v in &s.variants {
                for p in &v.payload {
                    apps(&p.type_ref, &mut found);
                }
            }
        }
        TypeBody::RefinedCollection { shape, .. } => apps(shape, &mut found),
        TypeBody::Refined { .. } | TypeBody::Opaque { .. } => {}
    }
    found
        .into_iter()
        .filter(|(callee, args, _)| {
            if !type_reaches(&callee.name, &decl.name.name, types) {
                return false;
            }
            if callee.name == decl.name.name {
                // A self-reference passes the parameters through unchanged.
                return !(args.len() == decl.type_params.len()
                    && args
                        .iter()
                        .zip(&decl.type_params)
                        .all(|(a, p)| matches!(a, TypeRef::Named(id) if id.name == p.name.name)));
            }
            // A mutually recursive partner (of any arity) may be applied to the
            // declaration's own parameters or to types that mention none: each
            // argument then comes from a finite set, so only finitely many
            // instantiations are reachable. Anything that wraps a parameter
            // (`List[T]`) grows without bound.
            !args.iter().all(|a| {
                let mut names = Vec::new();
                heads(a, &mut names);
                match a {
                    TypeRef::Named(id) => {
                        decl.type_params.iter().any(|p| p.name.name == id.name)
                            || !names
                                .iter()
                                .any(|n| decl.type_params.iter().any(|p| &p.name.name == n))
                    }
                    _ => !names
                        .iter()
                        .any(|n| decl.type_params.iter().any(|p| &p.name.name == n)),
                }
            })
        })
        .map(|(callee, _, span)| (callee.name.clone(), span))
        .collect()
}

/// T3.4 (R2.4): a node's identity, independent of position — allocated once,
/// monotonically, per expression the parser constructs (`Parser::alloc_expr_id`
/// in `bynk-syntax/src/parser.rs`). Never derived from a `Span`, so two
/// expressions occupying the same byte range (a synthetic node, a
/// zero-width span) never collide the way a span-keyed side table could.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExprId(pub u32);

impl ExprId {
    /// Reserved for `Expr` nodes built outside the parser — after checking,
    /// during emission — that are never looked up in a checker-populated
    /// `expr_types`/`expr_ty` table (they are lowered directly, from
    /// already-typed sub-expressions they wrap or splice). A lookup against
    /// this id is a bug: the node was never checked and has no recorded
    /// type of its own.
    pub const SYNTHETIC: ExprId = ExprId(u32::MAX);
}

/// How a multi-line string was written when it carries a language tag (`"""sql`): enough for a
/// check that points at the tag or rewrites the literal to say the same text another way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrTag {
    /// The tag (`sql`).
    pub name: String,
    /// The tag's span in the file.
    pub span: Span,
    /// The whitespace before the closing `"""`: the indentation the value had stripped.
    pub indent: String,
    /// Whether the literal is raw (`r"""sql`).
    pub raw: bool,
    /// What follows the literal in the source, up to the first character that is neither
    /// whitespace nor a comma: the plain `, ` or `,\n    ` that separates it from the next
    /// argument. A comment after the literal ends it early.
    pub follow: String,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub id: ExprId,
    pub kind: ExprKind,
    pub span: Span,
}

/// Finding #31: `Expr` sets the size of every expression node in the
/// program — `ExprKind::Observation`'s payload and `ExprKind::Is`'s pattern
/// field are boxed specifically to keep it small (176 bytes unboxed, 128
/// boxed, measured on this target). Pinned so the next large variant added
/// to `ExprKind` is a compile error here rather than a silent regression.
/// T3.4: `id: ExprId` adds 4 bytes (padded); the budget is unchanged, so this
/// still fits.
/// T3.4 (R2.4): `id: ExprId` is a deliberate 8-byte increase (128 → 136,
/// alignment-padded from 4), not a silent regression — the ceiling moves
/// with it, once, here, so the next *accidental* growth still trips this
/// assertion rather than hiding under slack headroom.
/// T3.5 (R2.2): `file: FileId` on `Span` is a deliberate increase (136 → 160
/// — `Span` itself grows from 16 to 24 bytes with alignment padding, and
/// `ExprKind`'s largest variant carries more than one `Span`), not a silent
/// regression — the ceiling moves with it, once, here, exactly as T3.4 did
/// for `id: ExprId`.
const _: () = assert!(std::mem::size_of::<Expr>() <= 160);

impl ExprKind {
    /// Construct an `IntLit` for a *synthesized* integer — one the compiler
    /// invents rather than reading from source (a default `1`, a computed bound).
    /// The lexeme is the canonical decimal form (no separators). Source-parsed
    /// literals keep their as-written lexeme instead (v0.142, ADR 0166).
    pub fn int_lit(value: i64) -> ExprKind {
        ExprKind::IntLit {
            value,
            lexeme: value.to_string(),
        }
    }

    /// The link of a plain access chain (`a`, `a.b`, `(a.b).c`) this expression is, if it
    /// is one: a root name, a field read off an inner expression, or a bracketed inner
    /// expression. Every other expression is not part of a chain.
    ///
    /// The emitter asks this to decide whether a receiver is a repeatable, side-effect-free
    /// lvalue it can name more than once; they follow the links inwards through
    /// [`ChainLink::Field`] and [`ChainLink::Paren`] until a root, or a non-link, ends the walk.
    pub fn chain_link(&self) -> Option<ChainLink<'_>> {
        match self {
            ExprKind::Ident(id) => Some(ChainLink::Root(id)),
            ExprKind::FieldAccess { receiver, field } => Some(ChainLink::Field { receiver, field }),
            ExprKind::Paren(inner) => Some(ChainLink::Paren(inner)),
            ExprKind::IntLit { .. }
            | ExprKind::FloatLit { .. }
            | ExprKind::DecimalLit { .. }
            | ExprKind::DurationLit { .. }
            | ExprKind::StrLit(..)
            | ExprKind::InterpStr(..)
            | ExprKind::HtmlLit(..)
            | ExprKind::SqlLit(..)
            | ExprKind::BoolLit(..)
            | ExprKind::Call { .. }
            | ExprKind::Lambda(..)
            | ExprKind::BinOp(..)
            | ExprKind::UnaryOp(..)
            | ExprKind::Block(..)
            | ExprKind::If { .. }
            | ExprKind::Ok(..)
            | ExprKind::Err(..)
            | ExprKind::Question(..)
            | ExprKind::RecordConstruction { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::Match { .. }
            | ExprKind::Is { .. }
            | ExprKind::Some(..)
            | ExprKind::None
            | ExprKind::UnitLit
            | ExprKind::RecordSpread { .. }
            | ExprKind::AnonRecord { .. }
            | ExprKind::EffectPure(..)
            | ExprKind::Expect(..)
            | ExprKind::Val { .. }
            | ExprKind::Wire(..)
            | ExprKind::ListLit(..)
            | ExprKind::Observation(..)
            | ExprKind::Faults(..)
            | ExprKind::Trace { .. } => None,
        }
    }

    /// The compile-time number or string a refined type may admit as a literal, with
    /// its sign: an integer, float, decimal or string literal, or a negated number
    /// (`-3`). The checker folds the sign in its own constant reading, so a lowering
    /// that routes the literal through `unsafe` must see the negated form as one
    /// literal. Every other expression, a negated string included, is not one.
    pub fn refinable_literal(&self) -> Option<RefinableLiteral<'_>> {
        match self {
            ExprKind::StrLit(s, ..) => Some(RefinableLiteral::Str(s)),
            ExprKind::UnaryOp(op, inner) => match op {
                UnaryOp::Neg => inner.kind.number_literal(true),
                UnaryOp::Not => None,
            },
            ExprKind::IntLit { .. } | ExprKind::FloatLit { .. } | ExprKind::DecimalLit { .. } => {
                self.number_literal(false)
            }
            // #3948: a `Duration` literal, in milliseconds (it has no negated form).
            ExprKind::DurationLit { millis, .. } => {
                Some(RefinableLiteral::Duration { millis: *millis })
            }
            ExprKind::InterpStr(..)
            | ExprKind::HtmlLit(..)
            | ExprKind::SqlLit(..)
            | ExprKind::BoolLit(..)
            | ExprKind::Ident(..)
            | ExprKind::Call { .. }
            | ExprKind::Lambda(..)
            | ExprKind::BinOp(..)
            | ExprKind::Paren(..)
            | ExprKind::Block(..)
            | ExprKind::If { .. }
            | ExprKind::Ok(..)
            | ExprKind::Err(..)
            | ExprKind::Question(..)
            | ExprKind::RecordConstruction { .. }
            | ExprKind::FieldAccess { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::Match { .. }
            | ExprKind::Is { .. }
            | ExprKind::Some(..)
            | ExprKind::None
            | ExprKind::UnitLit
            | ExprKind::RecordSpread { .. }
            | ExprKind::AnonRecord { .. }
            | ExprKind::EffectPure(..)
            | ExprKind::Expect(..)
            | ExprKind::Val { .. }
            | ExprKind::Wire(..)
            | ExprKind::ListLit(..)
            | ExprKind::Observation(..)
            | ExprKind::Faults(..)
            | ExprKind::Trace { .. } => None,
        }
    }

    /// An integer, float or decimal literal, read with the given sign.
    fn number_literal(&self, negated: bool) -> Option<RefinableLiteral<'_>> {
        match self {
            ExprKind::IntLit { value, .. } => Some(RefinableLiteral::Int {
                value: *value,
                negated,
            }),
            ExprKind::FloatLit { lexeme, .. } => Some(RefinableLiteral::Float { lexeme, negated }),
            ExprKind::DecimalLit { coef, scale, .. } => Some(RefinableLiteral::Decimal {
                coef,
                scale: *scale,
                negated,
            }),
            ExprKind::DurationLit { .. }
            | ExprKind::StrLit(..)
            | ExprKind::InterpStr(..)
            | ExprKind::HtmlLit(..)
            | ExprKind::SqlLit(..)
            | ExprKind::BoolLit(..)
            | ExprKind::Ident(..)
            | ExprKind::Call { .. }
            | ExprKind::Lambda(..)
            | ExprKind::BinOp(..)
            | ExprKind::UnaryOp(..)
            | ExprKind::Paren(..)
            | ExprKind::Block(..)
            | ExprKind::If { .. }
            | ExprKind::Ok(..)
            | ExprKind::Err(..)
            | ExprKind::Question(..)
            | ExprKind::RecordConstruction { .. }
            | ExprKind::FieldAccess { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::Match { .. }
            | ExprKind::Is { .. }
            | ExprKind::Some(..)
            | ExprKind::None
            | ExprKind::UnitLit
            | ExprKind::RecordSpread { .. }
            | ExprKind::AnonRecord { .. }
            | ExprKind::EffectPure(..)
            | ExprKind::Expect(..)
            | ExprKind::Val { .. }
            | ExprKind::Wire(..)
            | ExprKind::ListLit(..)
            | ExprKind::Observation(..)
            | ExprKind::Faults(..)
            | ExprKind::Trace { .. } => None,
        }
    }

    /// The two expressions that choose between branches, `match` and `if`: the shape of
    /// each, or `None` for any other expression. The emitter writes a tail `match` or
    /// `if` as statements rather than as an expression, and asks this where it decides.
    pub fn branching(&self) -> Option<Branching<'_>> {
        match self {
            ExprKind::Match { discriminant, arms } => Some(Branching::Match { discriminant, arms }),
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => Some(Branching::If {
                cond,
                then_block,
                else_block,
            }),
            ExprKind::IntLit { .. }
            | ExprKind::FloatLit { .. }
            | ExprKind::DecimalLit { .. }
            | ExprKind::DurationLit { .. }
            | ExprKind::StrLit(..)
            | ExprKind::InterpStr(..)
            | ExprKind::HtmlLit(..)
            | ExprKind::SqlLit(..)
            | ExprKind::BoolLit(..)
            | ExprKind::Ident(..)
            | ExprKind::Call { .. }
            | ExprKind::Lambda(..)
            | ExprKind::BinOp(..)
            | ExprKind::UnaryOp(..)
            | ExprKind::Paren(..)
            | ExprKind::Block(..)
            | ExprKind::Ok(..)
            | ExprKind::Err(..)
            | ExprKind::Question(..)
            | ExprKind::RecordConstruction { .. }
            | ExprKind::FieldAccess { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::Is { .. }
            | ExprKind::Some(..)
            | ExprKind::None
            | ExprKind::UnitLit
            | ExprKind::RecordSpread { .. }
            | ExprKind::AnonRecord { .. }
            | ExprKind::EffectPure(..)
            | ExprKind::Expect(..)
            | ExprKind::Val { .. }
            | ExprKind::Wire(..)
            | ExprKind::ListLit(..)
            | ExprKind::Observation(..)
            | ExprKind::Faults(..)
            | ExprKind::Trace { .. } => None,
        }
    }
}

/// A branching expression, as [`ExprKind::branching`] reads it.
#[derive(Debug, Clone, Copy)]
pub enum Branching<'a> {
    /// `match discriminant { arms }`.
    Match {
        discriminant: &'a Expr,
        arms: &'a [MatchArm],
    },
    /// `if cond { then_block } else { else_block }`.
    If {
        cond: &'a Expr,
        then_block: &'a Block,
        else_block: &'a Block,
    },
}

/// A literal [`ExprKind::refinable_literal`] reads: its data, borrowed from the expression.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RefinableLiteral<'a> {
    /// An integer literal; `negated` when written `-n`.
    Int { value: i64, negated: bool },
    /// A float literal, as its source lexeme; `negated` when written `-x`.
    Float { lexeme: &'a str, negated: bool },
    /// A decimal literal's coefficient digits and scale; `negated` when written `-d`.
    Decimal {
        coef: &'a str,
        scale: u32,
        negated: bool,
    },
    /// A `Duration` literal's resolved milliseconds (#3948).
    Duration { millis: i64 },
    /// A string literal's value.
    Str(&'a str),
}

/// One link of a plain access chain, as [`ExprKind::chain_link`] reads it.
#[derive(Debug, Clone, Copy)]
pub enum ChainLink<'a> {
    /// The name the chain starts at.
    Root(&'a Ident),
    /// `receiver.field`: the chain continues in `receiver`.
    Field {
        receiver: &'a Expr,
        field: &'a Ident,
    },
    /// `(inner)`: the chain continues in `inner`.
    Paren(&'a Expr),
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    /// An integer literal (typed `Int`). The lexeme is kept alongside the parsed
    /// value (v0.142, ADR 0166) so formatting is byte-stable: an author's `_`
    /// digit separators (`1_048_576`) survive a round-trip, mirroring the
    /// `FloatLit` treatment. The value is separator-free; emission lowers the
    /// value, so emitted output is unaffected.
    IntLit {
        value: i64,
        lexeme: String,
    },
    /// A float literal (v0.21). The lexeme is kept alongside the parsed
    /// value so emission and formatting are byte-stable (`1e10` must not
    /// normalise to `10000000000`).
    FloatLit {
        value: f64,
        lexeme: String,
    },
    /// A decimal literal (#2622): `1.20d`, `5d`. Typed `Decimal`; the scale is
    /// the number of fraction digits as written, so `1.20d` keeps scale 2.
    DecimalLit {
        /// The coefficient: the digits with the `.` and `_` separators removed
        /// (`120` for `1.20d`), as an arbitrary-precision base-10 string.
        coef: String,
        /// The number of fraction digits as written (`2` for `1.20d`).
        scale: u32,
        /// The lexeme as written, `d` suffix included (formatting is verbatim).
        lexeme: String,
    },
    /// A duration literal `<int>.<unit>` (v0.86, ADR 0112): `5.minutes`,
    /// `30.days`. The parser recognises the `IntLit . <unit>` shape and records
    /// the magnitude, the unit, and the resolved milliseconds (the value the
    /// emitter lowers to). Typed `Duration`.
    DurationLit {
        /// The integer magnitude as written (`5` in `5.minutes`).
        value: i64,
        /// The unit name (`minutes`), one of the closed set.
        unit: DurationUnit,
        /// The value in milliseconds — `value * unit factor`.
        millis: i64,
    },
    /// A plain string. The second field is the multi-line form's language tag (`sql` in
    /// `"""sql`), `None` for every other string; it never changes the value.
    StrLit(String, Option<Box<StrTag>>),
    /// An interpolated string `"… \(expr) …"` (v0.43, ADR 0075). Chunks and
    /// holes alternate. A plain `"…"` with no holes stays [`ExprKind::StrLit`],
    /// so existing code and the emitter/formatter fast-path are untouched.
    InterpStr(Vec<InterpPart>),
    /// A typed-HTML fragment `html"…"` or `html"""…"""` (typed-HTML track, spine #3927).
    /// Its chunks are the markup, escapes resolved, and each hole is an expression the checker
    /// types by the context the tokeniser finds it in. Its value is `Html`.
    HtmlLit(Vec<InterpPart>),
    /// A `sql"…"` or `sql"""…"""` literal (sql-prefix track, spine #5492, slice 1). Its chunks are
    /// the SQL text, escapes resolved, and each hole is an expression. Its value is a `Sql`.
    /// The parser builds it and the checker refuses it for now: it has no meaning yet.
    SqlLit(Vec<InterpPart>),
    BoolLit(bool),
    Ident(Ident),
    Call {
        name: Ident,
        /// v0.20a: explicit type arguments (`name[T](…)`); empty when absent.
        type_args: Vec<TypeRef>,
        args: Vec<Expr>,
        /// #3959: the capability bindings after the arguments
        /// (`f(x, given Store = Sessions)`); `None` when there are none. Boxed
        /// to keep [`Expr`] within its size budget: almost no call has any.
        bindings: Option<Box<[CapBinding]>>,
        /// #3110: the comments between the arguments; `None` when there are none.
        trivia: Option<Box<ListTrivia>>,
    },
    /// A lambda (v0.20a). See [`LambdaExpr`].
    Lambda(LambdaExpr),
    BinOp(BinOp, Box<Expr>, Box<Expr>),
    UnaryOp(UnaryOp, Box<Expr>),
    Paren(Box<Expr>),
    /// `{ stmts; expr }` — block expression (v0.1).
    Block(Block),
    /// `if cond { then } else { else }` (v0.1).
    If {
        cond: Box<Expr>,
        then_block: Box<Block>,
        else_block: Box<Block>,
    },
    /// `Ok(value)` — Result success constructor (v0.1).
    Ok(Box<Expr>),
    /// `Err(error)` — Result failure constructor (v0.1).
    Err(Box<Expr>),
    /// `expr?` — propagation operator (v0.1).
    Question(Box<Expr>),
    /// `TypeName { field: value, ... }` — record construction (v0.2).
    RecordConstruction {
        type_name: Ident,
        fields: Vec<FieldInit>,
        /// #3110: the comments between the fields; `None` when there are none.
        trivia: Option<Box<ListTrivia>>,
    },
    /// `receiver.field` — field access on a record value (v0.2). v0.3 adds
    /// `.raw` on opaque types within the defining commons.
    FieldAccess {
        receiver: Box<Expr>,
        field: Ident,
    },
    /// `receiver.method(args)` — instance method call (v0.2). The
    /// resolver determines the receiver's type and looks up the method.
    MethodCall {
        receiver: Box<Expr>,
        method: Ident,
        /// v0.22b: explicit type arguments on a qualified static
        /// (`Json.decode[T](…)`); empty when absent. The same-line-`[`
        /// rule applies as for `Call` type application (0039).
        type_args: Vec<TypeRef>,
        args: Vec<Expr>,
        /// #3110: the comments between the arguments; `None` when there are none.
        trivia: Option<Box<ListTrivia>>,
    },
    /// `match disc { arm+ }` — pattern matching (v0.2).
    Match {
        discriminant: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    /// `expr is pattern` — pattern test, returns Bool (v0.2).
    ///
    /// `pattern` is boxed (finding #31): `Pattern`'s `Variant` case carries two
    /// `Ident`s plus a `Vec`, inlining it into every `ExprKind` sets the size
    /// of every expression node in the program for the one variant that
    /// tests a pattern.
    Is {
        value: Box<Expr>,
        pattern: Box<Pattern>,
    },
    /// `Some(value)` — Option Some constructor (v0.2).
    Some(Box<Expr>),
    /// `None` — Option None constructor (v0.2).
    None,
    /// `()` — unit literal (v0.5).
    UnitLit,
    /// #5191: `{ field: value, … }` — an anonymous record, written only as a value of a typed
    /// `seed … at N { … }`, where the lock's structural type, not a declared one, says what it is. The
    /// parser reads it nowhere else. Every field is written `name: value` (no shorthand).
    AnonRecord {
        fields: Vec<FieldInit>,
        /// The comments between the fields; `None` when there are none.
        trivia: Option<Box<ListTrivia>>,
    },
    /// `TypeName { ...base, field: value, ... }` or `{ ...base, ... }` —
    /// record spread expression (v0.5).
    RecordSpread {
        /// Optional type prefix (`TypeName { ...base }`). Absent for the
        /// bare form used inside `commit`.
        type_name: Option<Ident>,
        /// The base record being spread.
        base: Box<Expr>,
        /// Field overrides (always full `name: value` form — never shorthand).
        overrides: Vec<FieldInit>,
        /// #3110: the comments between the items — the `...base` spread first,
        /// then each override; `None` when there are none.
        trivia: Option<Box<ListTrivia>>,
    },
    /// `Effect.pure(value)` — wrap a synchronous value into `Effect[T]`
    /// (v0.5). Recognised in the parser as a special-form.
    EffectPure(Box<Expr>),
    /// `expect expr` — expectation as an expression of type `()` (v0.9.1;
    /// renamed from `assert` in v0.112). Valid only inside test bodies. Evaluates
    /// `expr` (must be Bool); if false, the surrounding test case fails.
    Expect(Box<Expr>),
    /// `Val[T]`, `Val[T](args)` — test-context value construction (v0.9.4).
    /// `args` is empty for the bare form and holds the pin arguments for
    /// `Val[T](...)`. The record-override form `Val[T] { ... }` is not yet
    /// parsed. Valid only inside test bodies; has type `T`.
    Val {
        type_ref: TypeRef,
        args: Vec<Expr>,
        /// #3110: the comments between the arguments; `None` when there are none.
        trivia: Option<Box<ListTrivia>>,
    },
    /// `Wire(<String>)` — a raw, pre-validation argument to a `system`-tier
    /// service address (testing-the-boundary Slice C). The inner expression is a
    /// `String` carrying the wire form the boundary will receive *unvalidated* —
    /// a body's JSON text or a path segment — so a case can drive the router with
    /// input the type system forbids and observe the rejection. Legal only at
    /// `system` (there is no wire at `unit`); the router validates it, so no
    /// refined value is ever minted from a `Wire` (ADR 0182 untouched).
    Wire(Box<Expr>),
    /// `[a, b, c]` — list literal (v0.20b). An empty `[]` requires an
    /// expected type (`bynk.types.uninferable_element_type`).
    ListLit(Vec<Expr>, Option<Box<ListTrivia>>),
    /// An observation over a consumed capability's recorded calls (v0.117,
    /// testing track slice 5). The direct subject of an `expect` in a `case`
    /// body — `expect Cap.op called once with <pred>`, `expect Cap.op never
    /// called`, `expect A.op before B.op`. Types as `Bool` (the claim about the
    /// recorded trace), lowered to a boolean over the recorded log.
    /// Boxed (finding #31): at ~160 bytes, `ObservationExpr` inlined here set
    /// the size of every `ExprKind` for the one variant that records a
    /// capability-call observation.
    Observation(Box<ObservationExpr>),
    /// `<call> faults` — the claim that an effectful call **faults** (#1706).
    /// The direct subject of an `expect` in a `case` body —
    /// `expect quote.call("GBP") faults`. The claim's `call` is the call
    /// itself, an `Effect[_]` the claim awaits; the claim types as `Bool` and
    /// holds when awaiting the call throws (a capability fault, an injected
    /// `stub … fails`, an invariant violation) rather than returning a value.
    /// A fault is untyped and uncatchable by the caller, so this is a test's
    /// observation of the fault, not a handler for it: no production code can
    /// write it.
    ///
    /// #1812: the claim may carry a call-site principal (`expect
    /// api.POST(…) by User("bob") faults`), so an identity-carrying handler's
    /// fault path is testable; see [`FaultsExpr`]. Boxed, as `Observation` is,
    /// so the principal does not widen every `ExprKind`.
    Faults(Box<FaultsExpr>),
    /// `trace(Cap.op)` — the bound-trace escape hatch (v0.117, testing track
    /// slice 5). Yields the recorded calls of `Cap.op` as a `List[<CallRecord>]`
    /// (a synthetic record of the operation's parameters), asserted over with the
    /// ordinary value surface. Test-body-only, like [`ExprKind::Val`].
    Trace {
        cap: Ident,
        op: Ident,
    },
}

/// Every directly-nested sub-expression of `e` — the **total** child
/// iterator. The match is exhaustive (no `_` arm), so adding an [`ExprKind`]
/// variant is a compile error here rather than a silently incomplete walk —
/// the trap the checker's three hand-rolled partial walkers each fell into
/// (block statements and match-arm bodies were skipped, so e.g. the `:=`
/// self-reference rule was bypassable through a match arm).
///
/// Exhaustive over [`ExprKind`] *and* over the expressions each variant holds
/// (#1760: match-arm guards were once missed, and every walk built on this one
/// missed them with it).
///
/// Descends one level: block *statements* and the tail, match-arm guards and
/// bodies, lambda bodies, interpolation holes, record-field values, and
/// observation predicates are all children. Callers recurse for a deep walk.
pub fn expr_children(e: &Expr) -> Vec<&Expr> {
    fn block_children<'a>(b: &'a Block, out: &mut Vec<&'a Expr>) {
        for s in &b.statements {
            statement_exprs(s, out);
        }
        out.push(&b.tail);
    }
    let mut out = Vec::new();
    match &e.kind {
        ExprKind::IntLit { .. }
        | ExprKind::FloatLit { .. }
        | ExprKind::DecimalLit { .. }
        | ExprKind::DurationLit { .. }
        | ExprKind::StrLit(..)
        | ExprKind::BoolLit(_)
        | ExprKind::Ident(_)
        | ExprKind::None
        | ExprKind::UnitLit
        | ExprKind::Trace { .. } => {}
        ExprKind::InterpStr(parts) | ExprKind::HtmlLit(parts) | ExprKind::SqlLit(parts) => {
            for p in parts {
                if let InterpPart::Hole(h) = p {
                    out.push(h.as_ref());
                }
            }
        }
        ExprKind::Call { args, .. } | ExprKind::Val { args, .. } | ExprKind::ListLit(args, ..) => {
            out.extend(args.iter())
        }
        ExprKind::Wire(inner) => out.push(inner.as_ref()),
        ExprKind::Lambda(l) => out.push(l.body.as_ref()),
        ExprKind::BinOp(_, l, r) => {
            out.push(l.as_ref());
            out.push(r.as_ref());
        }
        ExprKind::UnaryOp(_, inner)
        | ExprKind::Paren(inner)
        | ExprKind::Ok(inner)
        | ExprKind::Err(inner)
        | ExprKind::Question(inner)
        | ExprKind::Some(inner)
        | ExprKind::EffectPure(inner)
        | ExprKind::Expect(inner) => out.push(inner.as_ref()),
        ExprKind::Faults(f) => {
            // #1812: a call-site principal's identity is evaluated first, as
            // an argument to the claimed call — the same order as an
            // effect-let's in `statement_exprs`.
            if let Some(identity) = f.principal.as_ref().and_then(|p| p.identity.as_deref()) {
                out.push(identity);
            }
            if let Some(claims) = f.principal.as_ref().and_then(|p| p.claims.as_deref()) {
                out.push(claims);
            }
            out.push(&f.call);
        }
        ExprKind::Block(b) => block_children(b, &mut out),
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => {
            out.push(cond.as_ref());
            block_children(then_block, &mut out);
            block_children(else_block, &mut out);
        }
        ExprKind::RecordConstruction { fields, .. } => {
            out.extend(fields.iter().filter_map(|f| f.value.as_ref()));
        }
        ExprKind::FieldAccess { receiver, .. } => out.push(receiver.as_ref()),
        ExprKind::MethodCall { receiver, args, .. } => {
            out.push(receiver.as_ref());
            out.extend(args.iter());
        }
        ExprKind::Match { discriminant, arms } => {
            out.push(discriminant.as_ref());
            for arm in arms {
                // #1760: the guard, in evaluation order before the body. It is
                // an ordinary expression, checked like any other.
                if let Some(guard) = &arm.guard {
                    out.push(guard);
                }
                match &arm.body {
                    MatchBody::Expr(e) => out.push(e),
                    MatchBody::Block(b) => block_children(b, &mut out),
                }
            }
        }
        ExprKind::Is { value, .. } => out.push(value.as_ref()),
        ExprKind::AnonRecord { fields, .. } => {
            out.extend(fields.iter().filter_map(|f| f.value.as_ref()));
        }
        ExprKind::RecordSpread {
            base, overrides, ..
        } => {
            out.push(base.as_ref());
            out.extend(overrides.iter().filter_map(|f| f.value.as_ref()));
        }
        ExprKind::Observation(obs) => match &obs.matcher {
            ObservationMatcher::Called { count, with_pred } => {
                if let Some(c) = count {
                    out.push(c.as_ref());
                }
                if let Some(p) = with_pred {
                    out.push(p.as_ref());
                }
            }
            ObservationMatcher::NeverCalled | ObservationMatcher::Before { .. } => {}
        },
    }
    out
}

/// The expressions directly contained in a statement — the statement half of
/// [`expr_children`]'s total walk. Exhaustive over [`Statement`] for the same
/// reason, and over each statement's expressions: a `let`'s call-site
/// principal identity included.
pub fn statement_exprs<'a>(s: &'a Statement, out: &mut Vec<&'a Expr>) {
    match s {
        Statement::Let(l) | Statement::EffectLet(l) => {
            // #1766 review: a call-site principal's identity (`by User(who)`)
            // is a full expression. It is evaluated first, as an argument to
            // the addressed call.
            if let Some(identity) = l.principal.as_ref().and_then(|p| p.identity.as_deref()) {
                out.push(identity);
            }
            if let Some(claims) = l.principal.as_ref().and_then(|p| p.claims.as_deref()) {
                out.push(claims);
            }
            out.push(&l.value)
        }
        Statement::Expect(a) => out.push(&a.value),
        Statement::Do(d) => out.push(&d.value),
        Statement::Assign(a) => out.push(&a.value),
        Statement::Advance(a) => out.push(&a.amount),
        Statement::Fire(f) => out.push(&f.call),
        Statement::Seed(s) => {
            out.push(&s.instance);
            out.extend(s.body.exprs());
        }
        Statement::Par(p) => p.statements.iter().for_each(|s| statement_exprs(s, out)),
    }
}

/// A fault claim, `<call> [by <Actor>(<identity>)] faults` (#1706, #1812).
/// `call` is the effectful call the claim awaits; `principal` is the optional
/// call-site `by` clause, read exactly as on an effect-let (`let r <- call by
/// User("bob")`): it supplies the identity the addressed handler reads.
#[derive(Debug, Clone)]
pub struct FaultsExpr {
    pub call: Expr,
    pub principal: Option<CallSiteActor>,
    /// #4035: `expect <call> violates <name>`: the claim names the invariant, transition or
    /// `@unique` constraint that refused the call's commit (a dotted path: `name`,
    /// `Agent.name` or `field.index`). `None` is the bare `faults` claim, which any fault meets.
    pub violates: Option<Vec<Ident>>,
}

/// An observation of a capability operation's recorded calls (v0.117, testing
/// track slice 5). `cap`/`op` name the seam (`Logger.log`); `matcher` is the
/// claim about the recorded calls.
#[derive(Debug, Clone)]
pub struct ObservationExpr {
    pub cap: Ident,
    pub op: Ident,
    /// #3945: the explicit type arguments (`Idempotency.dedup[Outcome]`): the
    /// claim is about the calls made with these. Empty counts every call.
    pub type_args: Vec<TypeRef>,
    pub matcher: ObservationMatcher,
}

/// The claim an [`ObservationExpr`] makes about a seam's recorded calls (v0.117).
#[derive(Debug, Clone)]
pub enum ObservationMatcher {
    /// `called` [`once` | `<n> times`]? [`with` `<pred>`]?. `count` is `None`
    /// for a bare `called` (at least one); `Some(expr)` is the exact-count claim
    /// (a literal; `once` desugars to `1`). `with_pred` matches a call whose
    /// arguments (in scope by the operation's parameter names) satisfy it.
    Called {
        count: Option<Box<Expr>>,
        with_pred: Option<Box<Expr>>,
    },
    /// `never called` — zero calls.
    NeverCalled,
    /// `before Cap.op` — the first call of the subject precedes the first call
    /// of the named operation (both must have occurred).
    Before { cap: Ident, op: Ident },
}

/// One part of an interpolated string (v0.43, ADR 0075). An
/// [`ExprKind::InterpStr`] holds an alternating run of these.
#[derive(Debug, Clone)]
pub enum InterpPart {
    /// Literal text between holes, with escapes already resolved.
    Chunk(String),
    /// An interpolated expression `\(expr)`. Type-checked by the hole rule
    /// (base scalars only; see the checker) and lowered into a template-
    /// literal `${…}` slot.
    Hole(Box<Expr>),
}

/// One field-initialiser inside a record construction expression:
/// either `name: expr` or the shorthand `name` (which requires a binding
/// of the same name in scope and uses its value).
#[derive(Debug, Clone)]
pub struct FieldInit {
    pub name: Ident,
    /// `None` means shorthand — the field's value is the same-named binding.
    pub value: Option<Expr>,
    pub span: Span,
}

/// One arm of a `match` expression: `pattern => body` or, with a guard,
/// `pattern if guard => body` (guard added in the nested-patterns increment,
/// ADR 0169). A guarded arm matches only when the pattern matches **and** the
/// `Bool` guard evaluates true; it never contributes to exhaustiveness.
#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    /// Optional `if <Bool-expr>` guard between the pattern and `=>`.
    pub guard: Option<Expr>,
    pub body: MatchBody,
    pub span: Span,
}

/// The right-hand side of a match arm — either a single expression or
/// a block.
#[derive(Debug, Clone)]
pub enum MatchBody {
    Expr(Expr),
    Block(Block),
}

impl MatchBody {
    pub fn span(&self) -> Span {
        match self {
            MatchBody::Expr(e) => e.span,
            MatchBody::Block(b) => b.span,
        }
    }
}

/// A pattern (v0.2 §3.8). Patterns appear in `match` arms and as the
/// right-hand side of the `is` operator.
#[derive(Debug, Clone)]
pub enum Pattern {
    /// `_` — matches any value, no bindings.
    Wildcard(Span),
    /// A lowercase identifier — binds the whole value to `name` and matches
    /// anything (ADR 0169). At the top of a `match` arm it binds the scrutinee
    /// (`n if n > 0 => …`); inside a payload position it binds the field
    /// (`Some(user)`). The uppercase-led counterpart is a nullary [`Pattern::Variant`].
    Binding(Ident),
    /// A literal pattern — `31`, `"english"`, `true` (v0.130 §2.3.4). Matches a
    /// primitive scrutinee (`Int`/`String`/`Bool`) by value equality. The
    /// admitted set mirrors ADR 0001's closed literal set (integers — including
    /// a leading unary minus — strings, and booleans); `Float`/`()` are not
    /// admitted as patterns.
    Literal {
        value: LiteralValue,
        /// The literal as written (`-1_000`), digit separators kept; `None`
        /// for a pattern built without source. Only the formatter reads it,
        /// and it sits outside `value` so the duplicate-arm check ignores it.
        text: Option<String>,
        span: Span,
    },
    /// `lo..hi`, `lo..` or `..hi` — an inclusive integer range (patterns track,
    /// slice 5, #2699). Matches an `Int` scrutinee by comparison. Binds nothing.
    /// The one production `via schema(...)` shares ([`SchemaVersionPattern::Range`]).
    Range(IntRange),
    /// `Variant` or `Variant(bindings)` or `TypeName.Variant(bindings)`. Each
    /// payload binding is itself a [`Pattern`] (ADR 0169), so payloads nest:
    /// `Some(Ok(x))`, `Err(PollClosed)`.
    Variant {
        /// Optional qualifier: `TypeName.Variant`.
        type_name: Option<Ident>,
        /// The variant name.
        variant: Ident,
        /// Payload bindings (empty for nullary variants).
        bindings: Vec<PatternBinding>,
        span: Span,
    },
    /// `TypeName { f1, f2: pattern, .. }` — a record pattern (patterns track,
    /// slice 1, #2641). Always open: unlisted fields are ignored, and the
    /// trailing `..` is mandatory so that adding a field to the record never
    /// breaks a pattern. A field with no sub-pattern (`f`) binds the field to a
    /// local of the same name; `f: p` matches the field against `p`.
    Record {
        /// The record type's name — required, and never carries type
        /// arguments (a generic record's come from the scrutinee).
        type_name: Ident,
        /// The listed fields, in source order. `None` is the shorthand `f`.
        fields: Vec<(Ident, Option<Pattern>)>,
        /// The span of the mandatory trailing `..`.
        rest_span: Span,
        span: Span,
    },
    /// `[p₁, …, pₙ]` or `[p₁, …, pₙ, ..]` / `[p₁, …, pₙ, ..rest]` — a list
    /// pattern (patterns track, slice 4, #2680). Without `rest` it matches a
    /// list of exactly `n` elements, element `i` against `pᵢ`; with `rest` it
    /// matches `n` or more, and a named rest binds the remaining elements.
    List {
        elems: Vec<Pattern>,
        rest: Option<ListRest>,
        span: Span,
    },
    /// `p 'where' refinement-predicate` — a refinement guard on a pattern
    /// (#472). Matches when `inner` matches *and* the scrutinee satisfies
    /// `predicate` at runtime. v1 admits only `Wildcard` as `inner` (no
    /// binding form yet); refutable — never counts toward exhaustiveness or
    /// as a catch-all arm, the same treatment as an `if` guard (§2.3.4).
    Refined {
        inner: Box<Pattern>,
        predicate: Refinement,
        span: Span,
    },
    /// `p₁ | p₂ | … | pₙ` — an or-pattern (#474 §2.3.4): matches if any
    /// alternative matches. Left-associative `|`, flattened by the parser's
    /// chain fold into one `Vec` — an alternative is always a leaf
    /// (`Wildcard`/`Binding`/`Literal`/`Variant`), never itself an `Or`
    /// (there is no parenthesized-pattern syntax to nest one inside another).
    /// Well-typedness (checked, not parsed): every alternative binds the same
    /// set of names, a name shared across alternatives has the same type
    /// (including refinement) in each, and every alternative matches the same
    /// value type.
    Or(Vec<Pattern>, Span),
    /// `p as name` — binds `name` to the whole value `p` matched, at `p`'s
    /// static type (#3971). Binds tighter than `|`, so `A | B as x` is
    /// `A | (B as x)`; `(A | B) as x` binds either alternative. It never
    /// narrows what `inner` matches, so exhaustiveness and reachability
    /// treat it as `inner`.
    As {
        inner: Box<Pattern>,
        name: Ident,
        span: Span,
    },
}

/// An inclusive integer range, `lo..hi`, `lo..` or `..hi` (patterns track,
/// slice 5, #2699; events slice 4b, #990): the one production a match pattern
/// and a `via schema(...)` clause share. At least one bound is present — a bare
/// `..` is the rest marker, never a range. Each bound is an optionally negative
/// `Int` literal, parsed permissively: whether it is in range and whether
/// `lo <= hi` are checker questions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntRange {
    pub lo: Option<i64>,
    pub hi: Option<i64>,
    /// The low bound as written (`-1_000`), digit separators kept; `None` when
    /// `lo` is. Only the formatter reads it; a range built without source
    /// (a suggested fix) leaves it `None` and prints from the value.
    pub lo_text: Option<String>,
    /// The high bound as written; see `lo_text`.
    pub hi_text: Option<String>,
    pub span: Span,
}

impl IntRange {
    /// As [`IntRange::describe`], but each bound keeps its source spelling
    /// (`1_000..2_000`), so formatting does not drop digit separators.
    pub fn describe_source(&self) -> String {
        let lo = match (&self.lo_text, self.lo) {
            (Some(t), _) => t.clone(),
            (None, Some(n)) => n.to_string(),
            (None, None) => String::new(),
        };
        let hi = match (&self.hi_text, self.hi) {
            (Some(t), _) => t.clone(),
            (None, Some(n)) => n.to_string(),
            (None, None) => String::new(),
        };
        format!("{lo}..{hi}")
    }

    /// The range as written, `0..9`, `18..` or `..-1`; the form the formatter
    /// prints and diagnostics quote.
    pub fn describe(&self) -> String {
        let lo = self.lo.map(|n| n.to_string()).unwrap_or_default();
        let hi = self.hi.map(|n| n.to_string()).unwrap_or_default();
        format!("{lo}..{hi}")
    }
}

/// The trailing `..` of a list pattern, with the optional name that binds the
/// remaining elements (`..rest`).
#[derive(Debug, Clone)]
pub struct ListRest {
    pub binder: Option<Ident>,
    /// The span of the `..` token.
    pub span: Span,
}

/// The value carried by a [`Pattern::Literal`]. A closed set (ADR 0001):
/// integer, string, and boolean. Kept distinct from [`ExprKind`] so patterns
/// carry only what they can actually match, and so it is `Eq`/`Hash` for the
/// duplicate-arm check.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LiteralValue {
    Int(i64),
    Str(String),
    Bool(bool),
    /// A `Decimal` literal pattern (#3973), kept in its normal form so that `20d`, `20.0d` and
    /// `20.00d` are equal: a `Decimal` pattern matches by value, as `==` does. The scale the
    /// author wrote is kept in the pattern's source text, which only the formatter reads.
    Decimal {
        coef: String,
        scale: u32,
    },
    /// A `Float` literal as written. The parser admits it so the checker can say why a `Float`
    /// cannot be matched against a literal (`bynk.types.float_literal_pattern`); it never
    /// reaches the emitter.
    Float(String),
}

impl LiteralValue {
    /// The normal form of a `Decimal` literal: an optional `-`, the digits without leading zeros
    /// and a scale with no trailing zero in the fraction, so equal values are equal here. Zero
    /// is `0` at scale 0, with no sign.
    pub fn decimal(negative: bool, digits: &str, scale: u32) -> LiteralValue {
        let mut coef = digits.trim_start_matches('0').to_string();
        let mut scale = scale;
        while scale > 0 && coef.ends_with('0') {
            coef.pop();
            scale -= 1;
        }
        if coef.is_empty() {
            return LiteralValue::Decimal {
                coef: "0".to_string(),
                scale: 0,
            };
        }
        if negative {
            coef.insert(0, '-');
        }
        LiteralValue::Decimal { coef, scale }
    }

    /// A human-readable rendering for diagnostics (`31`, `"english"`, `true`, `1.2d`).
    pub fn describe(&self) -> String {
        match self {
            LiteralValue::Int(n) => n.to_string(),
            LiteralValue::Str(s) => format!("{s:?}"),
            LiteralValue::Bool(b) => b.to_string(),
            LiteralValue::Decimal { coef, scale } => {
                let (sign, digits) = coef
                    .strip_prefix('-')
                    .map_or(("", coef.as_str()), |d| ("-", d));
                let scale = *scale as usize;
                if scale == 0 {
                    return format!("{sign}{digits}d");
                }
                let padded = format!("{digits:0>width$}", width = scale + 1);
                let (int, frac) = padded.split_at(padded.len() - scale);
                format!("{sign}{int}.{frac}d")
            }
            LiteralValue::Float(text) => text.clone(),
        }
    }
}

impl Pattern {
    pub fn span(&self) -> Span {
        match self {
            Pattern::Wildcard(s) => *s,
            Pattern::Binding(id) => id.span,
            Pattern::Literal { span, .. } => *span,
            Pattern::Range(r) => r.span,
            Pattern::Variant { span, .. } => *span,
            Pattern::Record { span, .. } => *span,
            Pattern::List { span, .. } => *span,
            Pattern::Refined { span, .. } => *span,
            Pattern::Or(_, span) => *span,
            Pattern::As { span, .. } => *span,
        }
    }

    /// Every identifier this pattern binds into scope, recursively (`_` and
    /// nullary variants bind nothing). Used by the resolver and the checker to
    /// populate an arm's scope, and by the guard to see the arm's bindings.
    ///
    /// For [`Pattern::Or`] this returns the *first* alternative's names — the
    /// checker separately verifies (#474 Rule 1) that every alternative binds
    /// the same set, so this is a defensive default when that rule is
    /// violated, not a semantic choice among alternatives.
    pub fn bound_names(&self) -> Vec<&Ident> {
        match self {
            Pattern::Wildcard(_) | Pattern::Literal { .. } | Pattern::Range(_) => Vec::new(),
            Pattern::Binding(id) => vec![id],
            Pattern::Variant { bindings, .. } => bindings
                .iter()
                .flat_map(|b| b.pattern().bound_names())
                .collect(),
            Pattern::Record { fields, .. } => fields
                .iter()
                .flat_map(|(name, sub)| match sub {
                    Some(p) => p.bound_names(),
                    None => vec![name],
                })
                .collect(),
            Pattern::List { elems, rest, .. } => elems
                .iter()
                .flat_map(Pattern::bound_names)
                .chain(rest.iter().filter_map(|r| r.binder.as_ref()))
                .collect(),
            Pattern::Refined { inner, .. } => inner.bound_names(),
            Pattern::Or(alts, _) => alts.first().map(Pattern::bound_names).unwrap_or_default(),
            Pattern::As { inner, name, .. } => {
                let mut names = inner.bound_names();
                names.push(name);
                names
            }
        }
    }

    /// This pattern with any `as name` suffixes peeled off (#3971): what it
    /// matches, ignoring what it additionally binds.
    pub fn peel_as(&self) -> &Pattern {
        match self {
            Pattern::As { inner, .. } => inner.peel_as(),
            p => p,
        }
    }

    /// The single name a *flat* position binds — a bare name, or an `as` name
    /// (#3971). The `is` operator binds only at this depth: what a nested
    /// pattern would bind deeper is match-only (ADR 0169).
    pub fn flat_binder(&self) -> Option<&Ident> {
        match self {
            Pattern::Binding(n) | Pattern::As { name: n, .. } => Some(n),
            _ => None,
        }
    }

    /// True when this pattern matches every value and binds nothing — a bare
    /// `_`. A [`Pattern::Binding`] also matches everything but *does* bind, so it
    /// is not a pure wildcard.
    pub fn is_wildcard(&self) -> bool {
        matches!(self, Pattern::Wildcard(_))
    }

    /// True when this pattern matches every value (a `_` or a name binding),
    /// i.e. it is irrefutable and covers the position for exhaustiveness. An
    /// [`Pattern::Or`] is irrefutable when any alternative is — `_` in any
    /// position already makes the whole pattern match everything.
    pub fn is_irrefutable(&self) -> bool {
        match self {
            Pattern::Wildcard(_) | Pattern::Binding(_) => true,
            Pattern::Or(alts, _) => alts.iter().any(Pattern::is_irrefutable),
            Pattern::As { inner, .. } => inner.is_irrefutable(),
            Pattern::Record { fields, .. } => fields
                .iter()
                .all(|(_, sub)| sub.as_ref().is_none_or(Pattern::is_irrefutable)),
            // `[..]` and `[..rest]` match every list; any fixed length does not.
            Pattern::List { elems, rest, .. } => elems.is_empty() && rest.is_some(),
            _ => false,
        }
    }
}

/// A single binding inside a variant pattern. Two surface forms:
/// `pattern` (positional — match the i-th payload field) and
/// `fieldName: pattern` (named — match the named payload field). The matched
/// sub-`pattern` is a full [`Pattern`] (ADR 0169), so a plain `name` is a
/// [`Pattern::Binding`], `_` a [`Pattern::Wildcard`], and `Ok(x)` a nested
/// [`Pattern::Variant`].
#[derive(Debug, Clone)]
pub struct PatternBinding {
    /// Source form: positional or named.
    pub kind: PatternBindingKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum PatternBindingKind {
    /// `pattern` (e.g. `x`, `_`, `Ok(v)`): match the payload field at this position.
    Positional { pattern: Pattern },
    /// `field: pattern`: match the named payload field against `pattern`.
    Named { field: Ident, pattern: Pattern },
}

impl PatternBinding {
    /// The sub-pattern this binding matches its payload field against.
    pub fn pattern(&self) -> &Pattern {
        match &self.kind {
            PatternBindingKind::Positional { pattern } => pattern,
            PatternBindingKind::Named { pattern, .. } => pattern,
        }
    }

    /// True when this binding discards its field (`_` or `field: _`) — a pure
    /// wildcard sub-pattern that binds nothing.
    pub fn is_wildcard(&self) -> bool {
        self.pattern().is_wildcard()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    /// `P implies Q` — logical implication (v0.80). Desugars to `!P || Q`; sits
    /// at the lowest precedence (below `||`). Reads directionally (P → Q).
    Implies,
    Or,
    And,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Add,
    Sub,
    Mul,
    Div,
}

impl BinOp {
    pub fn name(self) -> &'static str {
        match self {
            BinOp::Implies => "implies",
            BinOp::Or => "||",
            BinOp::And => "&&",
            BinOp::Eq => "==",
            BinOp::NotEq => "!=",
            BinOp::Lt => "<",
            BinOp::LtEq => "<=",
            BinOp::Gt => ">",
            BinOp::GtEq => ">=",
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

impl UnaryOp {
    pub fn name(self) -> &'static str {
        match self {
            UnaryOp::Neg => "-",
            UnaryOp::Not => "!",
        }
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;

    /// Finding #31: boxing `ExprKind::Observation`'s payload and
    /// `ExprKind::Is`'s pattern field took `Expr` from 176 to 128 bytes on
    /// this target (the module-level `const _` assertion is the real pin;
    /// this test just makes the before/after concrete and fails loudly if a
    /// future change silently regresses the win rather than tripping the
    /// `<= 128` ceiling by enough to notice).
    #[test]
    fn expr_is_smaller_than_before_the_boxing() {
        assert!(
            std::mem::size_of::<Expr>() < 176,
            "Expr should be smaller than its pre-#31 size of 176 bytes"
        );
    }
}

#[cfg(test)]
mod expr_children_tests {
    use super::*;

    /// #1760: a match arm's guard is a child, between the discriminant and
    /// the arm's body, in evaluation order.
    #[test]
    fn a_match_arms_guard_is_a_child_in_evaluation_order() {
        let source = "commons d\n\nfn f(n: Int, lim: Int) -> Int {\n  match n {\n    k if k > lim => 1\n    _ => 0\n  }\n}\n";
        let tokens = crate::lexer::tokenize(source).unwrap();
        let units = crate::parser::parse_units(&tokens, source).unwrap();
        let SourceUnit::Commons(c) = &units[0] else {
            panic!("a commons");
        };
        let CommonsItem::Fn(f) = &c.items[0] else {
            panic!("a fn");
        };
        let ExprKind::Match { .. } = &f.body.tail.kind else {
            panic!("a match tail");
        };
        let children: Vec<&str> = expr_children(&f.body.tail)
            .into_iter()
            .map(|e| &source[e.span.start..e.span.end])
            .collect();
        assert_eq!(children, ["n", "k > lim", "1", "0"]);
    }

    /// #1766 review: a `let`'s call-site principal identity is a statement
    /// expression, before the value it addresses.
    #[test]
    fn a_principal_identity_is_a_statement_expression() {
        let source = "suite demo.s {\n  case \"c\" {\n    let who = \"alice\"\n    let item <- api.get() by User(who)\n    expect item\n  }\n}\n";
        let tokens = crate::lexer::tokenize(source).unwrap();
        let units = crate::parser::parse_units(&tokens, source).unwrap();
        let SourceUnit::Suite(t) = &units[0] else {
            panic!("a suite");
        };
        let mut exprs = Vec::new();
        statement_exprs(&t.cases[0].body.statements[1], &mut exprs);
        let texts: Vec<&str> = exprs
            .into_iter()
            .map(|e| &source[e.span.start..e.span.end])
            .collect();
        assert_eq!(texts, ["who", "api.get()"]);
    }
}

/// #1832: [`expr_children`] and [`statement_exprs`] reach every child slot of
/// every expression, so every walk built on them does too.
///
/// The guard is in two parts:
///
/// - **An oracle that cannot fall behind the AST.** [`oracle_children`] and
///   [`oracle_statement`] destructure every field of every `ExprKind` variant
///   and of every expression-bearing struct with no `..`, so adding a variant
///   or a field anywhere an expression can hide is a compile error here until
///   the oracle names the new slot.
/// - **A program that uses every slot.** [`COVERAGE`] is parsed (never
///   checked, so it only has to be syntactically valid), and two tests run
///   over it: every slot the oracle knows is used at least once, and at every
///   node `expr_children`/`statement_exprs` return exactly the oracle's
///   children. A new slot therefore fails the first test until the program
///   uses it, and the second until `expr_children` walks it.
///
/// The hand-rolled walks that cannot be built on `expr_children` (they carry
/// scopes, ownership or position) are tested where they live (#1832's
/// triage: the resolver, structure, linearity, effects and emit walks).
#[cfg(test)]
mod slot_coverage_tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Every slot, used at least once. `p` is a commons for the production
    /// forms; the suite holds the test-only ones (`Val`, `Wire`,
    /// observations, `faults`, `trace`, call-site principals).
    const COVERAGE: &str = r#"commons p

fn f(x: Int) -> Int {
  let a = "s \(x) t"
  let b = g(x)
  let c = (y) => y
  let d = x + 1
  let e = -x
  let h = (x)
  let i = (z) => {
    let q = z
    q
  }
  let j = if x > 0 {
    let q = 1
    q
  } else {
    let w = 2
    w
  }
  let k = Ok(x)
  let l = Err(x)
  let n = r?
  let o = Some(x)
  let u = R { a: x }
  let v = r.a
  let w = r.m(x)
  let y = match x {
    z if z > 0 => z
    0 => expect x
    _ => {
      let s = 1
      s
    }
  }
  let aa = x is Some(v)
  let bb = R { ...r, a: x }
  let cc = Effect.pure(x)
  let dd = [x]
  do L.log(x).detach()
  do s.put(x)
  cell := x
  x
}
"#;

    const COVERAGE_SUITE: &str = r#"suite p {
  case "c" {
    let who = "alice"
    let a <- api.get(x) by User(who)
    let b = Val[T](x)
    let c = Wire(x)
    expect L.log called 2 times with msg == x
    expect box.call() faults
    expect api.post(x) by User(who) faults
    let t = trace(L.log)
    expect x
  }
}
"#;

    type Slots<'a> = Vec<(&'static str, &'a Expr)>;

    fn oracle_block<'a>(owner: &'static str, b: &'a Block, out: &mut Slots<'a>) {
        let Block {
            statements,
            tail,
            span: _,
            tail_leading_comments: _,
            implicit_tail: _,
        } = b;
        for s in statements {
            for (slot, e) in oracle_statement(s) {
                out.push((slot, e));
            }
        }
        out.push((owner, tail));
    }

    /// A statement's expressions, each tagged with its slot.
    fn oracle_statement(s: &Statement) -> Slots<'_> {
        fn let_slots<'a>(kind: &'static str, l: &'a LetStmt, out: &mut Slots<'a>) {
            let LetStmt {
                name: _,
                type_annot: _,
                value,
                principal,
                let_else: _,
                span: _,
                trivia: _,
            } = l;
            if let Some(CallSiteActor {
                actor: _,
                identity,
                claims: _,
                id: _,
                span: _,
            }) = principal
                && let Some(identity) = identity
            {
                out.push((
                    if kind == "let" {
                        "let.identity"
                    } else {
                        "let<-.identity"
                    },
                    identity,
                ));
            }
            out.push((
                if kind == "let" {
                    "let.value"
                } else {
                    "let<-.value"
                },
                value,
            ));
        }
        let mut out = Vec::new();
        match s {
            Statement::Let(l) => let_slots("let", l, &mut out),
            Statement::EffectLet(l) => let_slots("let<-", l, &mut out),
            Statement::Expect(ExpectStmt {
                value,
                snapshot: _,
                span: _,
                trivia: _,
            }) => out.push(("expect.value", value)),
            Statement::Do(DoStmt {
                value,
                span: _,
                trivia: _,
            }) => out.push(("do.value", value)),
            Statement::Assign(AssignStmt {
                target: _,
                value,
                span: _,
                trivia: _,
            }) => out.push(("assign.value", value)),
            Statement::Advance(AdvanceStmt {
                keyword: _,
                cap: _,
                amount,
                span: _,
                trivia: _,
            }) => out.push(("advance.amount", amount)),
            Statement::Fire(FireStmt {
                keyword: _,
                call,
                span: _,
                trivia: _,
            }) => out.push(("fire.call", call)),
            Statement::Seed(SeedStmt {
                keyword: _,
                instance,
                body,
                span: _,
                trivia: _,
            }) => {
                out.push(("seed.instance", instance));
                match body {
                    SeedBody::Raw { keyword: _, json } => out.push(("seed.raw", json)),
                    SeedBody::Typed {
                        keyword: _,
                        version,
                        fields,
                        trivia: _,
                    } => {
                        out.push(("seed.version", version));
                        out.extend(
                            fields
                                .iter()
                                .filter_map(|f| f.value.as_ref())
                                .map(|v| ("seed.field", v)),
                        );
                    }
                }
            }
            Statement::Par(ParStmt {
                keyword: _,
                statements,
                closing_comments: _,
                span: _,
                trivia: _,
            }) => {
                for s in statements {
                    for (slot, e) in oracle_statement(s) {
                        out.push((slot, e));
                    }
                }
            }
        }
        out
    }

    /// An expression's children, each tagged with its slot.
    fn oracle_children(e: &Expr) -> Slots<'_> {
        let Expr {
            id: _,
            kind,
            span: _,
        } = e;
        let mut out = Vec::new();
        match kind {
            ExprKind::IntLit {
                value: _,
                lexeme: _,
            }
            | ExprKind::FloatLit {
                value: _,
                lexeme: _,
            }
            | ExprKind::DecimalLit {
                coef: _,
                scale: _,
                lexeme: _,
            }
            | ExprKind::DurationLit {
                value: _,
                unit: _,
                millis: _,
            }
            | ExprKind::StrLit(..)
            | ExprKind::BoolLit(_)
            | ExprKind::Ident(_)
            | ExprKind::None
            | ExprKind::UnitLit
            | ExprKind::Trace { cap: _, op: _ } => {}
            ExprKind::InterpStr(parts) | ExprKind::HtmlLit(parts) | ExprKind::SqlLit(parts) => {
                for p in parts {
                    match p {
                        InterpPart::Chunk(_) => {}
                        InterpPart::Hole(h) => out.push(("interp.hole", h.as_ref())),
                    }
                }
            }
            ExprKind::Call {
                name: _,
                type_args: _,
                args,
                ..
            } => args.iter().for_each(|a| out.push(("call.arg", a))),
            ExprKind::Lambda(LambdaExpr {
                params: _,
                body,
                span: _,
                block_body: _,
            }) => out.push(("lambda.body", body)),
            ExprKind::BinOp(_, l, r) => {
                out.push(("binop.left", l));
                out.push(("binop.right", r));
            }
            ExprKind::UnaryOp(_, x) => out.push(("unary.operand", x)),
            ExprKind::Paren(x) => out.push(("paren.inner", x)),
            ExprKind::Block(b) => oracle_block("block.tail", b, &mut out),
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => {
                out.push(("if.cond", cond));
                oracle_block("if.then.tail", then_block, &mut out);
                oracle_block("if.else.tail", else_block, &mut out);
            }
            ExprKind::Ok(x) => out.push(("ok.inner", x)),
            ExprKind::Err(x) => out.push(("err.inner", x)),
            ExprKind::Question(x) => out.push(("question.inner", x)),
            ExprKind::RecordConstruction {
                type_name: _,
                fields,
                ..
            } => {
                for FieldInit {
                    name: _,
                    value,
                    span: _,
                } in fields
                {
                    if let Some(v) = value {
                        out.push(("record.field", v));
                    }
                }
            }
            ExprKind::FieldAccess { receiver, field: _ } => out.push(("field.receiver", receiver)),
            ExprKind::MethodCall {
                receiver,
                method: _,
                type_args: _,
                args,
                ..
            } => {
                out.push(("method.receiver", receiver));
                args.iter().for_each(|a| out.push(("method.arg", a)));
            }
            ExprKind::Match { discriminant, arms } => {
                out.push(("match.discriminant", discriminant));
                for MatchArm {
                    pattern: _,
                    guard,
                    body,
                    span: _,
                } in arms
                {
                    if let Some(g) = guard {
                        out.push(("match.guard", g));
                    }
                    match body {
                        MatchBody::Expr(x) => out.push(("match.body", x)),
                        MatchBody::Block(b) => oracle_block("match.block.tail", b, &mut out),
                    }
                }
            }
            ExprKind::Is { value, pattern: _ } => out.push(("is.value", value)),
            ExprKind::Some(x) => out.push(("some.inner", x)),
            ExprKind::AnonRecord { fields, .. } => {
                for FieldInit {
                    name: _,
                    value,
                    span: _,
                } in fields
                {
                    if let Some(v) = value {
                        out.push(("anon_record.field", v));
                    }
                }
            }
            ExprKind::RecordSpread {
                type_name: _,
                base,
                overrides,
                ..
            } => {
                out.push(("spread.base", base));
                for FieldInit {
                    name: _,
                    value,
                    span: _,
                } in overrides
                {
                    if let Some(v) = value {
                        out.push(("spread.override", v));
                    }
                }
            }
            ExprKind::EffectPure(x) => out.push(("effect_pure.inner", x)),
            ExprKind::Expect(x) => out.push(("expect_expr.inner", x)),
            ExprKind::Val {
                type_ref: _, args, ..
            } => args.iter().for_each(|a| out.push(("val.arg", a))),
            ExprKind::Wire(x) => out.push(("wire.inner", x)),
            ExprKind::ListLit(items, ..) => items.iter().for_each(|i| out.push(("list.item", i))),
            ExprKind::Observation(obs) => {
                let ObservationExpr {
                    cap: _,
                    op: _,
                    type_args: _,
                    matcher,
                } = obs.as_ref();
                match matcher {
                    ObservationMatcher::Called { count, with_pred } => {
                        if let Some(c) = count {
                            out.push(("observation.count", c));
                        }
                        if let Some(p) = with_pred {
                            out.push(("observation.with", p));
                        }
                    }
                    ObservationMatcher::NeverCalled
                    | ObservationMatcher::Before { cap: _, op: _ } => {}
                }
            }
            ExprKind::Faults(f) => {
                let FaultsExpr {
                    call, principal, ..
                } = f.as_ref();
                if let Some(CallSiteActor {
                    actor: _,
                    identity,
                    claims: _,
                    id: _,
                    span: _,
                }) = principal
                    && let Some(identity) = identity
                {
                    out.push(("faults.identity", identity));
                }
                out.push(("faults.inner", call));
            }
        }
        out
    }

    /// Every slot [`oracle_children`] and [`oracle_statement`] can name.
    const ALL_SLOTS: &[&str] = &[
        "interp.hole",
        "call.arg",
        "lambda.body",
        "binop.left",
        "binop.right",
        "unary.operand",
        "paren.inner",
        "block.tail",
        "if.cond",
        "if.then.tail",
        "if.else.tail",
        "ok.inner",
        "err.inner",
        "question.inner",
        "record.field",
        "field.receiver",
        "method.receiver",
        "method.arg",
        "match.discriminant",
        "match.guard",
        "match.body",
        "match.block.tail",
        "is.value",
        "some.inner",
        "spread.base",
        "spread.override",
        "effect_pure.inner",
        "expect_expr.inner",
        "val.arg",
        "wire.inner",
        "list.item",
        "observation.count",
        "observation.with",
        "faults.identity",
        "faults.inner",
        "let.value",
        "let<-.value",
        "let<-.identity",
        "expect.value",
        "do.value",
        "assign.value",
    ];

    /// Every top-level block of the coverage program: fn bodies and case
    /// bodies.
    fn bodies(units: &[SourceUnit]) -> Vec<&Block> {
        let mut out = Vec::new();
        for u in units {
            match u {
                SourceUnit::Commons(c) => {
                    for item in &c.items {
                        if let CommonsItem::Fn(f) = item {
                            out.push(&f.body);
                        }
                    }
                }
                SourceUnit::Suite(t) => out.extend(t.cases.iter().map(|c| &c.body)),
                _ => {}
            }
        }
        out
    }

    fn parse(source: &str) -> Vec<SourceUnit> {
        let tokens = crate::lexer::tokenize(source).expect("lex");
        crate::parser::parse_units(&tokens, source).expect("the coverage program parses")
    }

    /// Visit every expression under `b` through the oracle, depth first.
    fn visit<'a>(b: &'a Block, f: &mut impl FnMut(&'a Expr)) {
        fn go<'a>(e: &'a Expr, f: &mut impl FnMut(&'a Expr)) {
            f(e);
            for (_, c) in oracle_children(e) {
                go(c, f);
            }
        }
        let mut top = Vec::new();
        oracle_block("body.tail", b, &mut top);
        for (_, e) in top {
            go(e, f);
        }
    }

    #[test]
    fn the_coverage_program_uses_every_slot() {
        let mut used = BTreeSet::new();
        for source in [COVERAGE, COVERAGE_SUITE] {
            let units = parse(source);
            for b in bodies(&units) {
                for s in &b.statements {
                    used.extend(oracle_statement(s).into_iter().map(|(slot, _)| slot));
                }
                visit(b, &mut |e| {
                    used.extend(oracle_children(e).into_iter().map(|(slot, _)| slot));
                    if let ExprKind::Block(b) = &e.kind {
                        for s in &b.statements {
                            used.extend(oracle_statement(s).into_iter().map(|(slot, _)| slot));
                        }
                    }
                });
            }
        }
        let missing: Vec<&str> = ALL_SLOTS
            .iter()
            .copied()
            .filter(|s| !used.contains(s))
            .collect();
        let unknown: Vec<&str> = used
            .iter()
            .copied()
            .filter(|s| !ALL_SLOTS.contains(s))
            .collect();
        assert!(
            missing.is_empty() && unknown.is_empty(),
            "slots the coverage program never uses: {missing:?}; slots missing from ALL_SLOTS: {unknown:?}"
        );
    }

    #[test]
    fn expr_children_returns_exactly_the_oracle_s_children_at_every_node() {
        let key = |e: &Expr| (e.span.start, e.span.end, e.id);
        let mut checked = 0;
        for source in [COVERAGE, COVERAGE_SUITE] {
            let units = parse(source);
            for b in bodies(&units) {
                for s in &b.statements {
                    let mut got = Vec::new();
                    statement_exprs(s, &mut got);
                    let got: Vec<_> = got.into_iter().map(key).collect();
                    let want: Vec<_> = oracle_statement(s)
                        .into_iter()
                        .map(|(_, e)| key(e))
                        .collect();
                    assert_eq!(got, want, "statement_exprs at {:?}", s.span());
                }
                visit(b, &mut |e| {
                    let got: Vec<_> = expr_children(e).into_iter().map(key).collect();
                    let want: Vec<_> = oracle_children(e)
                        .into_iter()
                        .map(|(_, c)| key(c))
                        .collect();
                    assert_eq!(
                        got,
                        want,
                        "expr_children of `{}`",
                        &source[e.span.start..e.span.end]
                    );
                    checked += 1;
                });
            }
        }
        assert!(checked > 50, "only {checked} nodes checked");
    }
}

#[cfg(test)]
mod stream_path_tests {
    use super::*;

    fn types(source: &str) -> std::collections::HashMap<String, std::sync::Arc<TypeDecl>> {
        let tokens = crate::lexer::tokenize(source).unwrap();
        let units = crate::parser::parse_units(&tokens, source).unwrap();
        let SourceUnit::Commons(c) = &units[0] else {
            panic!("a commons");
        };
        c.items
            .iter()
            .filter_map(|i| match i {
                CommonsItem::Type(t) => Some((t.name.name.clone(), std::sync::Arc::new(t.clone()))),
                _ => None,
            })
            .collect()
    }

    fn named(name: &str) -> TypeRef {
        TypeRef::Named(Ident {
            name: name.to_string(),
            span: Span::default(),
        })
    }

    /// K-streams (#2623): the chain of fields a stream is reached through,
    /// across records, sums and a generic record's own fields, terminating on
    /// a recursive type.
    #[test]
    fn the_stream_path_names_each_field_it_passes_through() {
        let t = types(
            "commons d\n\
             type Download = { contentType: String, body: Stream[Bytes] }\n\
             type Shelf = { name: String, latest: Option[Download] }\n\
             type Pick = | Got(d: Download) | Nothing\n\
             type Wrap[T] = { s: Stream[T] }\n\
             type Tree = { kids: List[Tree], n: Int }\n\
             type Plain = { n: Int }\n",
        );
        let path = |n: &str| stream_path(&named(n), &t);
        assert_eq!(path("Download"), Some(vec!["Download.body".to_string()]));
        assert_eq!(
            path("Shelf"),
            Some(vec![
                "Shelf.latest".to_string(),
                "Download.body".to_string()
            ])
        );
        assert_eq!(
            path("Pick"),
            Some(vec!["Pick.Got.d".to_string(), "Download.body".to_string()])
        );
        assert_eq!(path("Wrap"), Some(vec!["Wrap.s".to_string()]));
        assert_eq!(path("Tree"), None);
        assert_eq!(path("Plain"), None);
        assert!(type_carries_stream("Shelf", &t));
        assert!(!type_carries_stream("Tree", &t));
    }

    /// #2867: the calendar rule at its edges.
    #[test]
    fn is_iso_date_decides_the_calendar() {
        for ok in [
            "2026-11-03",
            "2028-02-29",
            "2000-02-29",
            "0000-01-01",
            "9999-12-31",
            "2026-04-30",
            "2026-12-31",
            "2400-02-29",
        ] {
            assert!(is_iso_date(ok), "{ok}");
        }
        for bad in [
            "2026-02-30",
            "2026-02-29",
            "1900-02-29",
            "2100-02-29",
            "2026-04-31",
            "2026-13-01",
            "2026-00-10",
            "2026-01-00",
            "2026-1-1",
            "yesterday",
            "",
            "2026-11-03 ",
            "20261103",
            "2026/11/03",
            "+2026-11-03",
            "2026-11-03T00:00:00Z",
            "２０２６-11-03",
            "2026-+1-03",
        ] {
            assert!(!is_iso_date(bad), "{bad:?}");
        }
    }
}

#[cfg(test)]
mod commons_item_accessor_tests {
    use super::*;

    /// Parses `src` as a commons and returns its items in source order.
    fn items(src: &str) -> Vec<CommonsItem> {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        match crate::parser::parse_unit(&tokens, src).expect("parse") {
            SourceUnit::Commons(c) => c.items,
            SourceUnit::Context(c) => c.items,
            _ => panic!("expected a commons or a context"),
        }
    }

    /// One item of each kind an accessor distinguishes, in a context so that
    /// services and agents parse.
    const SRC: &str = r#"context shop

type Id = { n: Int }

capability Clock {
  fn now() -> Effect[Int]
}

service greeter {
  on call(name: String) -> Effect[String] by Caller {
    Effect.pure(name)
  }
}

agent Counter {
  key id: String
  store hits: Cell[Int]
  on call bump() -> Effect[()] {
    Effect.pure(())
  }
}
"#;

    #[test]
    fn each_accessor_answers_for_its_own_kind_only() {
        let items = items(SRC);
        let kinds: Vec<(bool, bool, bool, bool, usize)> = items
            .iter()
            .map(|i| {
                (
                    i.as_service().is_some(),
                    i.as_agent().is_some(),
                    i.as_capability().is_some(),
                    i.as_messages().is_some(),
                    i.handlers().len(),
                )
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                (false, false, false, false, 0), // type
                (false, false, true, false, 0),  // capability
                (true, false, false, false, 1),  // service
                (false, true, false, false, 1),  // agent
            ]
        );
    }

    #[test]
    fn an_actor_answers_as_actor_and_nothing_else() {
        let items = items(
            r#"context a

type UserId = String

actor Participant { auth = Bearer(secret = "AUTH_SECRET"), identity = UserId }
"#,
        );
        let actors: Vec<bool> = items.iter().map(|i| i.as_actor().is_some()).collect();
        assert_eq!(actors, vec![false, true]);
        assert!(items[1].as_service().is_none() && items[1].as_capability().is_none());
    }

    #[test]
    fn a_messages_block_answers_as_messages_and_nothing_else() {
        let items = items(
            r#"commons m

messages "en" @reference {
  "a" => "b"
}
"#,
        );
        assert_eq!(items.len(), 1);
        assert!(items[0].as_messages().is_some());
        assert!(items[0].as_service().is_none() && items[0].as_agent().is_none());
        assert!(items[0].as_capability().is_none() && items[0].handlers().is_empty());
    }
}

/// [`ExprKind::chain_link`] answers for the three chain links and `None` for every other
/// expression.
#[cfg(test)]
mod expr_kind_accessor_tests {
    use super::*;

    fn expr(kind: ExprKind) -> Expr {
        Expr {
            id: ExprId::SYNTHETIC,
            kind,
            span: Span::new(0, 0),
        }
    }

    fn ident(name: &str) -> Ident {
        Ident {
            name: name.to_string(),
            span: Span::new(0, 0),
        }
    }

    #[test]
    fn a_name_a_field_read_and_a_bracket_are_links() {
        let root = ExprKind::Ident(ident("a"));
        assert!(matches!(
            root.chain_link(),
            Some(ChainLink::Root(id)) if id.name == "a"
        ));
        let field = ExprKind::FieldAccess {
            receiver: Box::new(expr(ExprKind::Ident(ident("a")))),
            field: ident("b"),
        };
        assert!(matches!(
            field.chain_link(),
            Some(ChainLink::Field { receiver, field }) if field.name == "b"
                && matches!(&receiver.kind, ExprKind::Ident(id) if id.name == "a")
        ));
        let paren = ExprKind::Paren(Box::new(expr(ExprKind::Ident(ident("a")))));
        assert!(matches!(paren.chain_link(), Some(ChainLink::Paren(_))));
    }

    #[test]
    fn nothing_else_is_a_link() {
        let inner = || Box::new(expr(ExprKind::Ident(ident("a"))));
        for kind in [
            ExprKind::int_lit(1),
            ExprKind::StrLit("s".to_string(), None),
            ExprKind::BoolLit(true),
            ExprKind::None,
            ExprKind::UnitLit,
            ExprKind::Some(inner()),
            ExprKind::Ok(inner()),
            ExprKind::Question(inner()),
            ExprKind::UnaryOp(UnaryOp::Neg, inner()),
            ExprKind::BinOp(BinOp::Add, inner(), inner()),
        ] {
            assert!(kind.chain_link().is_none(), "{kind:?}");
        }
    }

    #[test]
    fn refinable_literal_reads_numbers_strings_and_negated_numbers() {
        let neg = |k: ExprKind| ExprKind::UnaryOp(UnaryOp::Neg, Box::new(expr(k)));
        let float = || ExprKind::FloatLit {
            value: 1.5,
            lexeme: "1.5".to_string(),
        };
        let decimal = || ExprKind::DecimalLit {
            coef: "125".to_string(),
            scale: 2,
            lexeme: "1.25".to_string(),
        };
        assert_eq!(
            ExprKind::int_lit(7).refinable_literal(),
            Some(RefinableLiteral::Int {
                value: 7,
                negated: false
            })
        );
        assert_eq!(
            neg(ExprKind::int_lit(7)).refinable_literal(),
            Some(RefinableLiteral::Int {
                value: 7,
                negated: true
            })
        );
        assert_eq!(
            float().refinable_literal(),
            Some(RefinableLiteral::Float {
                lexeme: "1.5",
                negated: false
            })
        );
        assert_eq!(
            neg(float()).refinable_literal(),
            Some(RefinableLiteral::Float {
                lexeme: "1.5",
                negated: true
            })
        );
        assert_eq!(
            decimal().refinable_literal(),
            Some(RefinableLiteral::Decimal {
                coef: "125",
                scale: 2,
                negated: false
            })
        );
        assert_eq!(
            neg(decimal()).refinable_literal(),
            Some(RefinableLiteral::Decimal {
                coef: "125",
                scale: 2,
                negated: true
            })
        );
        assert_eq!(
            ExprKind::StrLit("s".to_string(), None).refinable_literal(),
            Some(RefinableLiteral::Str("s"))
        );
    }

    #[test]
    fn refinable_literal_refuses_the_rest() {
        let inner = || Box::new(expr(ExprKind::int_lit(1)));
        for kind in [
            // A negated string, a `not`, and a doubly negated number are not literals.
            ExprKind::UnaryOp(
                UnaryOp::Neg,
                Box::new(expr(ExprKind::StrLit("s".to_string(), None))),
            ),
            ExprKind::UnaryOp(UnaryOp::Not, inner()),
            ExprKind::UnaryOp(
                UnaryOp::Neg,
                Box::new(expr(ExprKind::UnaryOp(UnaryOp::Neg, inner()))),
            ),
            ExprKind::BoolLit(true),
            ExprKind::UnitLit,
            ExprKind::None,
            ExprKind::Ident(ident("a")),
            ExprKind::Paren(inner()),
            ExprKind::Some(inner()),
        ] {
            assert!(kind.refinable_literal().is_none(), "{kind:?}");
        }
    }

    fn block(tail: ExprKind) -> Block {
        Block {
            statements: Vec::new(),
            tail: Box::new(expr(tail)),
            span: Span::new(0, 0),
            tail_leading_comments: Vec::new(),
            implicit_tail: false,
        }
    }

    #[test]
    fn branching_reads_match_and_if_and_nothing_else() {
        let scrutinee = || Box::new(expr(ExprKind::Ident(ident("x"))));
        let if_kind = ExprKind::If {
            cond: scrutinee(),
            then_block: Box::new(block(ExprKind::int_lit(1))),
            else_block: Box::new(block(ExprKind::int_lit(2))),
        };
        assert!(matches!(
            if_kind.branching(),
            Some(Branching::If { cond, .. }) if matches!(&cond.kind, ExprKind::Ident(_))
        ));
        let match_kind = ExprKind::Match {
            discriminant: scrutinee(),
            arms: Vec::new(),
        };
        assert!(matches!(
            match_kind.branching(),
            Some(Branching::Match { arms, .. }) if arms.is_empty()
        ));
        for kind in [
            ExprKind::Block(block(ExprKind::int_lit(1))),
            ExprKind::Paren(scrutinee()),
            ExprKind::Is {
                value: scrutinee(),
                pattern: Box::new(Pattern::Wildcard(Span::new(0, 0))),
            },
            ExprKind::Ident(ident("x")),
            ExprKind::None,
        ] {
            assert!(kind.branching().is_none(), "{kind:?}");
        }
    }
}
