//! Name resolution (spec §5.1, v0.1 §4.1, v0.2 §4.1).
//!
//! Builds symbol tables for the commons and validates that:
//! - No two top-level items share a name (types, fns, methods are all named).
//! - Every `TypeRef::Named` resolves to a declared type.
//! - Every free function call resolves to a function declaration.
//! - Every identifier in expression position resolves to a parameter, a
//!   `let` binding, or `self` (inside a method).
//! - Constructor / static calls (`TypeName.method(args)`) resolve either to
//!   the built-in `T.of` of a refined type, a static method on `T`, or a
//!   variant constructor when `T` is a sum type.
//! - Record construction targets a declared record type and uses only
//!   declared fields.
//! - Method calls resolve via the receiver's nominal type (the actual type
//!   check happens in the type checker).
//!
//! On success returns a [`ResolvedCommons`] — the original AST plus
//! symbol tables the type checker consumes.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::index::{RefSink, SymbolKind};
use bynk_project::UnitKind;
use bynk_syntax::ast::*;
use bynk_syntax::error::{Applicability, CompileError};
use bynk_syntax::span::Span;

/// Is `name` a type imported via `uses` of a *commons* specifically — the
/// exact predicate [`ResolvedCommons::is_uses_commons_type`] caches as
/// `uses_commons_type_names`, and `bynk-emit` needs at *two* real call
/// sites that must never disagree: `emit_context_redeclarations`'s own two steps,
/// "alias the import" and "rebrand the type" (its own doc comment, step 1
/// "Done in imports", step 2 the rebrand itself, both in
/// `bynk-emit/src/emitter.rs`) — an import narrower than the rebrand leaves
/// an undefined name in the generated module; a rebrand narrower than the
/// import leaves an alias imported and never used.
///
/// R4.10/R8.2 (`design/bynk-greenfield-compiler.md`): before this function
/// existed, `prepare_unit_check_ctx` (`check_pipeline.rs`) and *both*
/// `bynk-emit` call sites above each independently inlined this same
/// two-condition check, linked only by a doc comment promising they all
/// matched exactly — a real risk ADR 0226 names (#655: "a single named
/// binder took the entire test run down, pointing at generated code the
/// author never wrote"). One definition, every caller reads it — an edit to
/// either condition can no longer silently update only one side.
pub fn compute_is_uses_commons_type(
    imported_from_kind: &HashMap<String, UnitKind>,
    types: &HashMap<String, Arc<TypeDecl>>,
    name: &str,
) -> bool {
    // #4231: the prelude `Ordering` is shared by every context as it is, not
    // rebranded per context, so it is constructible anywhere.
    matches!(imported_from_kind.get(name), Some(UnitKind::Commons))
        && types.get(name).is_some_and(|t| !is_prelude_type(t))
}

#[cfg(test)]
mod compute_is_uses_commons_type_tests {
    use super::compute_is_uses_commons_type;
    use bynk_project::UnitKind;
    use bynk_syntax::ast::{Ident, RecordBody, Trivia, TypeBody, TypeDecl};
    use bynk_syntax::span::Span;
    use std::collections::HashMap;
    use std::sync::Arc;

    fn bare_record_type(name: &str) -> Arc<TypeDecl> {
        Arc::new(TypeDecl {
            annotations: Vec::new(),
            derives: Vec::new(),
            derives_kw: None,
            type_params: Vec::new(),
            name: Ident {
                name: name.to_string(),
                span: Span::default(),
            },
            body: TypeBody::Record(RecordBody {
                trailing_comments: Default::default(),
                fields: Vec::new(),
                span: Span::default(),
            }),
            documentation: None,
            span: Span::default(),
            trivia: Trivia::default(),
            private: None,
        })
    }

    /// The four combinations the real callers' own doc comments describe:
    /// a `uses`-imported commons type (the only `true` case), a
    /// `uses`-imported commons *function* (v0.20b's own carve-out — not
    /// rebranded, a value not a type), a name imported from a non-commons
    /// unit kind (a consumed context, say), and a name absent from
    /// `imported_from_kind` entirely (a local declaration).
    #[test]
    fn matches_a_commons_imported_type_only() {
        let mut kinds = HashMap::new();
        kinds.insert("Money".to_string(), UnitKind::Commons);
        kinds.insert("traverse".to_string(), UnitKind::Commons);
        kinds.insert("Order".to_string(), UnitKind::Context);
        let mut types = HashMap::new();
        types.insert("Money".to_string(), bare_record_type("Money"));
        types.insert("Order".to_string(), bare_record_type("Order"));

        assert!(compute_is_uses_commons_type(&kinds, &types, "Money"));
        assert!(
            !compute_is_uses_commons_type(&kinds, &types, "traverse"),
            "a uses-imported commons function is a value, not a type — v0.20b"
        );
        assert!(
            !compute_is_uses_commons_type(&kinds, &types, "Order"),
            "imported from a context, not a commons"
        );
        assert!(
            !compute_is_uses_commons_type(&kinds, &types, "Local"),
            "absent from imported_from_kind entirely — a local declaration"
        );
    }

    /// #4231: the prelude `Ordering` (declared by `bynk.ordering`) is not rebranded,
    /// but a lookalike of the same name and variants declared in a user's file is.
    #[test]
    fn the_prelude_ordering_is_exempt_and_a_lookalike_is_not() {
        use bynk_syntax::ast::{SumBody, Variant};
        let sum = |file| {
            let variant = |n: &str| Variant {
                annotations: Vec::new(),
                name: Ident {
                    name: n.to_string(),
                    span: Span::default(),
                },
                payload: Vec::new(),
                documentation: None,
                span: Span::default(),
                trivia: Trivia::default(),
            };
            let mut decl = (*bare_record_type("Ordering")).clone();
            decl.body = TypeBody::Sum(SumBody {
                variants: ["Less", "Equal", "Greater"].map(variant).to_vec(),
                trailing_comments: Default::default(),
                span: Span::default(),
                embeds: Vec::new(),
            });
            decl.span = Span::new_in(file, 0, 0);
            Arc::new(decl)
        };
        let unit = crate::firstparty::UNITS
            .iter()
            .find(|u| u.name == bynk_std::ORDERING_UNIT)
            .expect("bynk.ordering is registered");
        let mut kinds = HashMap::new();
        kinds.insert("Ordering".to_string(), UnitKind::Commons);
        let mut types = HashMap::new();
        types.insert(
            "Ordering".to_string(),
            sum(crate::project_model::firstparty_file_id(unit)),
        );
        assert!(
            !compute_is_uses_commons_type(&kinds, &types, "Ordering"),
            "the first-party Ordering is shared by every context as it is"
        );
        types.insert("Ordering".to_string(), sum(bynk_syntax::span::FileId(0)));
        assert!(
            compute_is_uses_commons_type(&kinds, &types, "Ordering"),
            "a user's own Ordering with the same variants is rebranded like any commons type"
        );
    }
}

/// The resolver's two collection points, bundled so the reference walk
/// threads one parameter (v0.25, ADR 0053). `push` forwards to the error
/// list, keeping the walk's error sites unchanged; binding edges record
/// via `refs` at the site that resolved them.
pub(crate) struct Sinks<'a> {
    errs: &'a mut Vec<CompileError>,
    pub(crate) refs: &'a mut RefSink,
}

impl Sinks<'_> {
    fn push(&mut self, e: CompileError) {
        self.errs.push(e);
    }
}

/// Per-type method table built during resolution: keyed by method name,
/// values are clones of the [`FnDecl`] for that method.
#[derive(Debug, Default, Clone)]
pub struct MethodTable {
    pub instance: HashMap<String, Arc<FnDecl>>,
    pub statics: HashMap<String, Arc<FnDecl>>,
}

/// What a unit's context declares across all its files, for the names a body reaches in it. Empty
/// for a unit with none.
#[derive(Debug, Clone, Default)]
pub struct ContextDecls {
    /// The table a handler's `by` clause resolves through, so `Actor.issue(…)`, `Actor.expire()`
    /// and `Actor.revokeAll(…)` find an actor another file declares.
    pub actors: Arc<HashMap<String, ActorDecl>>,
    /// #5698: the agents a context function reaches by naming them in `given`. Unlike
    /// [`ResolvedCommons::agents`], set where a plain function is checked too, so that one calling
    /// an agent is told how.
    pub(crate) agents: Arc<HashSet<String>>,
}

/// Output of resolution: the AST plus the symbol tables the checker needs.
pub struct ResolvedCommons {
    pub commons: Arc<Commons>,
    /// Finding #10/#51: `Arc`-wrapped (not owned) so cloning this map — done
    /// once per synthetic per-handler `ResolvedCommons` during emission — is
    /// a pointer bump, not a deep copy of every declaration body in the unit.
    pub types: HashMap<String, Arc<TypeDecl>>,
    /// Finding #10/#51: `Arc`-wrapped for the same reason as `types`.
    pub fns: HashMap<String, Arc<FnDecl>>,
    /// Per-type method tables (instance + static).
    pub methods: HashMap<String, MethodTable>,
    /// Names of types declared in *this* commons (as opposed to imported via
    /// `uses`). Used by the checker to gate access to `.raw` and `.unsafe()`
    /// on opaque types. Private: this field's contract is specifically
    /// "declared here, not merely visible here", and a builder outside this
    /// crate that populates it from the wrong (merged, rather than
    /// pre-merge) table silently over-widens those gates — read it via
    /// [`ResolvedCommons::is_local_type`], and build a `ResolvedCommons` via
    /// [`ResolvedCommons::new`], which derives it correctly by construction.
    pub(crate) local_type_names: std::collections::HashSet<String>,
    /// Cross-context call information for v0.6. None for commons and for
    /// single-file mode. For contexts, supplies the set of consumed contexts
    /// and any aliases introduced via `consumes ... as Alias`.
    pub cross_context: CrossContextInfo,
    /// Agents declared in this context. Used to recognise the `Agent(key)`
    /// construction shape and the `agent_instance.handler(args)` method-call
    /// shape in handler bodies that mention other agents.
    pub agents: HashMap<String, Arc<AgentDecl>>,
    /// For each imported function name, the qualified unit it came from
    /// (`isScheme` → `bynk.url`). Lets the checker attribute a call to its
    /// providing unit. Empty in single-file mode and in synthetic
    /// handler-validation resolveds.
    pub imported_from: HashMap<String, String>,
    /// True iff this unit is a `context` (as opposed to a commons, adapter, or
    /// test/integration scaffold). `bynk-check` has no dependency on
    /// `bynk-emit`'s `UnitKind`, so callers set this directly from their own
    /// unit-kind knowledge. Used to gate the context-rebrand construction
    /// check (#907): only a context's emission rebrands a `uses`-sourced
    /// commons sum type's variant constructors out of value scope.
    pub is_context: bool,
    /// #3959: true iff this unit is a `commons` (a test-only one included),
    /// whose free functions may declare capability parameters and shared
    /// capabilities. Set with [`ResolvedCommons::with_is_commons`].
    pub(crate) is_commons: bool,
    /// #4626: for an imported or consumed record whose defaulted fields name a type this unit
    /// shadows with its own, the types as the declaring unit sees them, which its defaults are
    /// read in (`Cookie`'s `sameSite = Lax` is `bynk`'s `SameSite`, not the unit's). Keyed by the
    /// record's name; empty when nothing is shadowed, which is almost every unit. Set with
    /// [`ResolvedCommons::with_default_scopes`].
    pub(crate) default_scopes: HashMap<String, Arc<HashMap<String, Arc<TypeDecl>>>>,
    /// #911: what the checker needs to know about message bundles for this unit's bodies (see
    /// [`crate::symbols::MessageScope`]). Set with [`ResolvedCommons::with_message_scope`].
    pub(crate) message_scope: crate::symbols::MessageScope,
    /// Names of types brought into scope via `uses` of a *commons*
    /// specifically (as opposed to a local declaration, or a type surfaced
    /// via `consumes`) — every name [`compute_is_uses_commons_type`] accepts
    /// against this unit's own `imported_from_kind`/`combined_types`, the
    /// single shared definition both `bynk-emit`'s `emit_context_redeclarations`
    /// (rebrand + its own import-aliasing step) and this crate's own
    /// `prepare_unit_check_ctx` (which populates this set) read (R4.10/R8.2,
    /// closing what used to be two independently hand-maintained copies
    /// linked only by a doc comment promising they matched). A type surfaced
    /// via `consumes` (a capability signature from an adapter or another
    /// context) is *not* rebranded and must not be gated by #907's check —
    /// only this narrower set may be. Private for the same reason as
    /// `local_type_names`; read via [`ResolvedCommons::is_uses_commons_type`].
    pub(crate) uses_commons_type_names: std::collections::HashSet<String>,
    /// #2881: the functions this unit sees through `uses` rather than declares
    /// (in any of its files). `uses` brings in a commons only, so a `given` on
    /// one of these is always refused. Empty unless [`ResolvedCommons::with_local_fns`]
    /// was called.
    pub(crate) imported_fn_names: std::collections::HashSet<String>,
    /// Events track, slice 0 (spine #936): names of `event` declarations in
    /// *this* commons specifically — as opposed to `local_type_names`, which
    /// answers "declared here" for any type, event-derived or not. Backs the
    /// `Events.emit[E]` check that `E` names a real event, not merely any
    /// local type (owner-only emission alone can't tell the two apart, since
    /// an event's synthetic `TypeDecl` sits in the same `types` table as
    /// every ordinary type). Private for the same reason as
    /// `local_type_names`; read via [`ResolvedCommons::is_local_event`].
    pub(crate) event_type_names: std::collections::HashSet<String>,
    /// #1883, slice 1a: every `asset` visible in this unit — its own and its
    /// `uses`d commons' ([`crate::assets::compose_unit_assets`]). An asset
    /// name is a value of type `Asset`. Empty unless set with
    /// [`ResolvedCommons::with_assets`].
    pub assets: HashMap<String, AssetDecl>,
    /// #2387, slice 1: every `embed` visible in this unit — its own and its
    /// `uses`d commons' ([`crate::embeds::compose_unit_embeds`]). An embed
    /// name is a `String` value. Empty unless set with
    /// [`ResolvedCommons::with_embeds`].
    pub embeds: HashMap<String, EmbedDecl>,
    /// #2617: every `const` visible in this unit — its own and its `uses`d
    /// commons' ([`crate::consts::compose_unit_consts`]). A constant's name
    /// is a value of its annotated type. Empty unless set with
    /// [`ResolvedCommons::with_consts`].
    pub consts: HashMap<String, ConstDecl>,
    /// What this unit's whole context declares, for a name written in any of its files. Set with
    /// [`ResolvedCommons::with_context_decls`].
    pub context: ContextDecls,
    /// #1925: the `uses`-imported values this unit's own declarations of
    /// another kind shadow, by name. Empty unless set with
    /// [`ResolvedCommons::with_shadowed_imports`]; read through
    /// [`ResolvedCommons::shadowed_import_error`].
    pub shadowed_imports: HashMap<String, ShadowedImport>,
    /// Standard-library S3 (#1963): the names in scope that are a first-party
    /// unit's extensible enums (`FetchError`, `Method`), whose `match` needs a
    /// wildcard. Types carry no owning unit, so this is decided once per unit
    /// from its provenance (`check_pipeline`) and carried to every check built
    /// from it. Empty unless set with [`ResolvedCommons::with_extensible_enums`].
    pub extensible_enums: HashSet<String>,
    /// #3536: the names of types in scope that a braced `consumes` of a
    /// first-party unit leaves out (`consumes bynk { Logger }` leaves out
    /// `Claim`). Still resolvable, so `bynk.consumes.type_not_selected` reports
    /// it with a fix, but never a name-clash or bare-variant ambiguity candidate: a
    /// declaration of the unit's own wins. Empty unless set with
    /// [`ResolvedCommons::with_unselected_types`].
    pub unselected_types: HashSet<String>,
    /// Standard-library S3 (#1963): the unit's stability facts — the project's
    /// `[unstable]` policy and the imports it blocks. Set with
    /// [`ResolvedCommons::with_stability`]; the default blocks nothing.
    pub stability: crate::stability::UnitStability,
}

/// Where a type a consumed context takes from an adapter is declared
/// (`CrossContextInfo::consumed_adapter_types`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterType {
    /// The adapter's unit name (`bynk`, `bynk.cloudflare`).
    pub adapter: String,
    /// The name the adapter declares it by, which the key may not be (an alias, or `bynk__SameSite`).
    pub declared: String,
}

/// Static information about the consuming context: the set of contexts it
/// `consumes`, and any aliases introduced via `as Alias` clauses. Used by
/// the resolver to recognise cross-context service calls and by the checker
/// to type them (v0.6 §4.2).
#[derive(Debug, Default, Clone)]
pub struct CrossContextInfo {
    /// The qualified name of the consuming context, if this unit is a context.
    pub self_context: Option<String>,
    /// Qualified names of every consumed context.
    pub consumed_contexts: Vec<String>,
    /// alias → consumed-context qualified name.
    pub aliases: HashMap<String, String>,
    /// For each consumed context, its service surface plus the structural
    /// shapes of each service handler's params and return type (as seen
    /// from the consumed context's own namespace). Populated by the project
    /// driver; empty in single-file mode.
    pub consumed_services: HashMap<String, HashMap<String, CrossContextService>>,
    /// For each consumed context, its full type table (the consumed
    /// context's local types, plus the types it brings in via `uses`).
    /// Used by the checker for structural shape comparisons across the
    /// boundary (v0.6 §4.3).
    pub consumed_types: HashMap<String, HashMap<String, Arc<TypeDecl>>>,
    /// #1932: for each consumed context, the renames (`Box` → `shop__Box`)
    /// under which the consumer generates codecs for the consumed context's
    /// types it neither imports nor names (#1846). Set by the emitter, which
    /// computes them once (`emitter::unexported_type_renames`) so a call site
    /// names the same codecs the consumer generates. Empty in the checker.
    pub consumed_type_renames: HashMap<String, HashMap<String, String>>,
    /// v0.15: for each consumed context, the capabilities it `exports
    /// capability { … }` — keyed by capability name. Used to resolve and
    /// type-check `given B.Cap` references and `B.Cap.op(…)` calls, and by
    /// the emitter to instantiate the provider locally.
    pub consumed_capabilities: HashMap<String, HashMap<String, CrossContextCapability>>,
    /// v0.17: `consumes U { Cap, … }` flattens selected capabilities into the
    /// consumer's local namespace under their bare names (§3.3). Maps each bare
    /// capability name to the consumed unit (context or adapter) providing it,
    /// so bare `given Cap` / `Cap.op(…)` resolve, the deps type imports from the
    /// right module, and compose instantiates the provider.
    pub flattened_caps: HashMap<String, String>,
    /// Events track, slice 0 (spine #936): for each consumed context, the
    /// names of its own `event` declarations. Lets a subscriber's `from
    /// Events(E)` header be checked against a foreign owner too — `E` is
    /// legitimate if it's a local event *or* a declared event of some
    /// consumed context, mirroring how `discover_event_subscribers`
    /// (`bynk-emit/src/project.rs`) already resolves ownership for wiring.
    pub consumed_event_names: HashMap<String, HashSet<String>>,
    /// #2073: for each consumed context, the types in its `consumed_types`
    /// table that it does not declare but consumes from another context,
    /// mapped to that declaring context (`Order` → `shop.order` for a consumed
    /// `shop.ledger`). A boundary cast or codec names such a type through its
    /// declaring context, not the consumed one.
    pub consumed_type_owners: HashMap<String, HashMap<String, String>>,
    /// For each consumed context, the types in its `consumed_types` table that a
    /// first-party adapter declares (`Cookie`, from `bynk`), mapped to where
    /// they are declared. The consumed context's module does not export such a
    /// type, and this context need not consume the adapter, so a boundary cast
    /// or codec names it through the adapter's own module.
    pub consumed_adapter_types: HashMap<String, HashMap<String, AdapterType>>,
    /// #2887: for each consumed context, the types this context renames with
    /// `consumes U { T as Alias }`, alias → the name `U` declares. The checker
    /// works in the alias; anything the callee also reads (the contract hash,
    /// the TS names its module exports) is spelled in the declared name.
    pub consumed_type_aliases: HashMap<String, HashMap<String, String>>,
    /// #2890: for each consumed context, the types it renames from a context of
    /// its own (alias → declared name). Its services' signatures name them by
    /// the alias, and a caller that does not alias them reaches the type
    /// through the module that declares it, under the declared name.
    pub callee_type_aliases: HashMap<String, HashMap<String, String>>,
    /// #2901: for each consumed context, the key a caller names each type it
    /// renamed by (the declared name, or the qualified key on a clash with a
    /// type of its own) mapped back to the alias its signatures and contract
    /// hash spell.
    pub callee_alias_keys: HashMap<String, HashMap<String, String>>,
    /// #3446: the records some handler of the unit decodes as its `cookies` parameter (any file
    /// of the unit): the ones `Record.field.cookie(v)` may write.
    pub cookie_records: HashSet<String>,
    /// #3446: the cookie names the unit's `SignedCookie` actors consume (their `cookie` key, else
    /// the default): the cookies only `Actor.issue`/`expire` may write.
    pub signed_cookie_names: HashSet<String>,
}

/// Snapshot of one exported capability in a consumed context, as needed for
/// v0.15 cross-context capability resolution. Operation signatures are
/// expressed in the consumed context's own namespace (resolved against
/// `consumed_types` at the call site, mirroring [`CrossContextService`]).
#[derive(Debug, Clone)]
pub struct CrossContextCapability {
    pub name: String,
    /// Each operation's parameter type-refs and return type-ref.
    pub ops: Vec<CrossContextCapabilityOp>,
    /// The provider that implements this capability in the providing context
    /// (its generated class name), so the consumer can instantiate it.
    pub provider_name: String,
    /// The provider's own `given` capabilities (intra-providing-context),
    /// needed to wire the provider's constructor when instantiated locally.
    pub provider_given: Vec<String>,
    pub span: bynk_syntax::span::Span,
}

#[derive(Debug, Clone)]
pub struct CrossContextCapabilityOp {
    pub name: String,
    /// #926: the op's own type parameters (empty for a non-generic op),
    /// spelled the same as the consumed context's own declaration. A cross-
    /// context call resolves these from an explicit call-site type argument,
    /// same as the local-capability path.
    pub type_params: Vec<String>,
    pub params: Vec<(String, TypeRef)>,
    pub return_type: TypeRef,
    /// Slice 3: the op's type parameters declared `Codable`.
    pub codable_params: Vec<String>,
    /// #4116: the op's type parameters declared `Key`.
    pub key_params: Vec<String>,
    /// #3458: what an undecodable reply means for a typed read, as declared.
    pub reply_policy: crate::checker::codable::ReplyPolicy,
}

/// Snapshot of one service in a consumed context, as needed for v0.6
/// cross-context type checking. The params and return type are expressed
/// in the consumed context's own namespace.
#[derive(Debug, Clone)]
pub struct CrossContextService {
    pub name: String,
    /// Surface (parsed) type-refs of the `on call` handler's parameters.
    pub params: Vec<(String, TypeRef)>,
    pub return_type: TypeRef,
    pub span: bynk_syntax::span::Span,
    /// I3 (#1971): the foreign callers the handler admits, by actor name. A
    /// system test that calls as one of them signs as that actor. Not part
    /// of the contract.
    pub foreign_callers: Vec<String>,
}

/// Project one local `on call` handler into the [`CrossContextService`] shape
/// both sides of a cross-context contract check need — a caller resolving a
/// *consumed* service ([`crate::symbols::build_cross_context_info`]) and a
/// callee stamping its *own* `X-Bynk-Contract` constant
/// ([`crate::contract::own_contract_hashes`]). Sharing this one projection is
/// the whole correctness argument for that symmetry: if the two sides ever
/// diverged, a working deployment would 409 on every call instead of only on
/// real skew. `None` when `sdecl` has no `on call` handler (e.g. an
/// events-only or queue-only service).
pub fn cross_context_service_for(name: &str, sdecl: &ServiceDecl) -> Option<CrossContextService> {
    let handler = sdecl
        .handlers
        .iter()
        .find(|h| matches!(h.kind, HandlerKind::Call))?;
    Some(CrossContextService {
        name: name.to_string(),
        params: handler
            .params
            .iter()
            .map(|p| (p.name.name.clone(), p.type_ref.clone()))
            .collect(),
        return_type: handler.return_type.clone(),
        span: sdecl.span,
        foreign_callers: Vec::new(),
    })
}

impl CrossContextInfo {
    /// Returns the qualified name of the consumed context this prefix refers
    /// to, treating `prefix` as either an alias or a full qualified name.
    pub fn resolve_prefix(&self, prefix: &str) -> Option<String> {
        if let Some(q) = self.aliases.get(prefix) {
            return Some(q.clone());
        }
        if self.consumed_contexts.iter().any(|c| c == prefix) {
            return Some(prefix.to_string());
        }
        None
    }

    /// v0.15: resolve a dotted receiver chain like `platform.time.Clock` or
    /// `Time.Clock` to `(consumed_context, capability)` when the leading
    /// segments name a consumed context (or alias) that exports the trailing
    /// capability. Returns `None` if the chain is not a cross-context
    /// capability reference.
    pub fn resolve_cross_capability(&self, chain: &str) -> Option<(String, String)> {
        let (prefix, cap) = chain.rsplit_once('.')?;
        let ctx = self.resolve_prefix(prefix)?;
        let caps = self.consumed_capabilities.get(&ctx)?;
        if caps.contains_key(cap) {
            Some((ctx, cap.to_string()))
        } else {
            None
        }
    }
}

impl ResolvedCommons {
    /// Returns true if `name` is a type declared in the current commons
    /// (rather than imported via `uses`). Local types alone may reach into
    /// their opaque representation (`.raw`) or call `.unsafe(value)`.
    pub fn is_local_type(&self, name: &str) -> bool {
        self.local_type_names.contains(name)
    }

    /// Events track, slice 0: is `name` a declared `event` in this commons —
    /// not merely any local type?
    pub fn is_local_event(&self, name: &str) -> bool {
        self.event_type_names.contains(name)
    }

    /// Is `name` in scope via `uses` of a *commons* specifically? See
    /// `uses_commons_type_names`'s field doc for the exact predicate.
    pub fn is_uses_commons_type(&self, name: &str) -> bool {
        self.uses_commons_type_names.contains(name)
    }

    /// Build a `ResolvedCommons` from a merged (local + `uses`/`consumes`)
    /// symbol table, deriving `local_type_names`/`event_type_names` from
    /// `local_types`/`local_events` — the *pre-merge* tables — rather than
    /// from `types`/`agents` (already merged). This is the one thing every
    /// hand-rolled construction outside this crate got a chance to disagree
    /// on: the pre-merge/merged distinction is exactly what backs
    /// `.raw`/`.unsafe()`/owner-only-event-emission gating, and reusing the
    /// merged table there silently widens all three to any consumed/used
    /// type or event (found during the events track, slice 0, spine #936).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        commons: Arc<Commons>,
        types: HashMap<String, Arc<TypeDecl>>,
        local_types: &HashMap<String, Arc<TypeDecl>>,
        fns: HashMap<String, Arc<FnDecl>>,
        methods: HashMap<String, MethodTable>,
        agents: HashMap<String, Arc<AgentDecl>>,
        local_events: &HashMap<String, EventDecl>,
        cross_context: CrossContextInfo,
        imported_from: HashMap<String, String>,
        is_context: bool,
        uses_commons_type_names: HashSet<String>,
    ) -> Self {
        Self {
            commons,
            local_type_names: local_types.keys().cloned().collect(),
            event_type_names: local_events.keys().cloned().collect(),
            types,
            fns,
            methods,
            cross_context,
            agents,
            imported_from,
            is_context,
            uses_commons_type_names,
            imported_fn_names: HashSet::new(),
            assets: HashMap::new(),
            embeds: HashMap::new(),
            consts: HashMap::new(),
            context: ContextDecls::default(),
            shadowed_imports: HashMap::new(),
            extensible_enums: HashSet::new(),
            unselected_types: HashSet::new(),
            stability: Default::default(),
            is_commons: false,
            message_scope: Default::default(),
            default_scopes: HashMap::new(),
        }
    }

    /// #4626: record the scopes an imported record's defaults are read in
    /// ([`crate::project_model::default_scopes`]).
    pub fn with_default_scopes(
        mut self,
        scopes: HashMap<String, Arc<HashMap<String, Arc<TypeDecl>>>>,
    ) -> Self {
        self.default_scopes = scopes;
        self
    }

    /// #4626: the types the defaults of record `type_name` are read in: the declaring unit's
    /// where this unit shadows a type they name, else this unit's own.
    pub fn default_scope(&self, type_name: &str) -> &HashMap<String, Arc<TypeDecl>> {
        self.default_scopes
            .get(type_name)
            .map_or(&self.types, |scope| &**scope)
    }

    /// #911: record this unit's [`crate::symbols::MessageScope`]. A builder, so a construction
    /// without a bundle need not call it.
    pub fn with_message_scope(mut self, scope: crate::symbols::MessageScope) -> Self {
        self.message_scope = scope;
        self
    }

    /// #2881: record which of this unit's functions came in through `uses`
    /// (those in `fns` that `local_fns`, the unit's own table across all its
    /// files, lacks). A builder, so constructions with no `uses` need not call it.
    pub fn with_local_fns<V>(mut self, local_fns: &HashMap<String, V>) -> Self {
        self.imported_fn_names = self
            .fns
            .keys()
            .filter(|n| !local_fns.contains_key(*n))
            .cloned()
            .collect();
        self
    }

    /// #1883, slice 1a: the assets visible in this unit. A builder rather
    /// than a [`ResolvedCommons::new`] parameter, so the constructions that
    /// can never see an asset (a synthetic test scaffold) need not mention
    /// them.
    pub fn with_assets(mut self, assets: HashMap<String, AssetDecl>) -> Self {
        self.assets = assets;
        self
    }

    /// #2387, slice 1: the embeds visible in this unit, a builder like
    /// [`ResolvedCommons::with_assets`].
    pub fn with_embeds(mut self, embeds: HashMap<String, EmbedDecl>) -> Self {
        self.embeds = embeds;
        self
    }

    /// The actors and agents of this unit's whole context, a builder like
    /// [`ResolvedCommons::with_consts`].
    pub fn with_context_decls(self, table: Option<&crate::symbols::UnitTable>) -> Self {
        let Some(table) = table else {
            return self;
        };
        let mut this = self.with_context_actors(&table.actors);
        if !table.agents.is_empty() {
            this.context.agents = Arc::new(
                table
                    .agents
                    .keys()
                    .filter(|name| !table.capabilities.contains_key(*name))
                    .cloned()
                    .collect(),
            );
        }
        this
    }

    /// The actors alone, for a suite, whose helper functions name no agent in a `given`.
    pub fn with_context_actors(mut self, actors: &HashMap<String, ActorDecl>) -> Self {
        if !actors.is_empty() {
            self.context.actors = Arc::new(actors.clone());
        }
        self
    }

    /// #5698: whether the `given` entry `cap` names an agent of this context. A capability the
    /// file selects under that name wins, as it did before an agent could be named there.
    pub(crate) fn given_names_agent(&self, cap: &CapRef) -> bool {
        cap.prefix().is_none() && !cap.is_parameter() && self.is_context_agent(cap.key())
    }

    /// Whether the bare name `name` in a `given` clause is an agent of this context.
    pub(crate) fn is_context_agent(&self, name: &str) -> bool {
        self.context.agents.contains(name) && !self.cross_context.flattened_caps.contains_key(name)
    }

    /// #2617: the constants visible in this unit, a builder like
    /// [`ResolvedCommons::with_embeds`].
    pub fn with_consts(mut self, consts: HashMap<String, ConstDecl>) -> Self {
        self.consts = consts;
        self
    }

    /// #1925: the `uses`-imported values this unit's own declarations of
    /// another kind shadow ([`crate::project_model::shadowed_imports`]).
    pub fn with_shadowed_imports(mut self, shadowed: HashMap<String, ShadowedImport>) -> Self {
        self.shadowed_imports = shadowed;
        self
    }

    /// #3536: set [`ResolvedCommons::unselected_types`].
    pub fn with_unselected_types(mut self, names: HashSet<String>) -> Self {
        self.unselected_types = names;
        self
    }

    /// Carry the per-unit scope facts of a checked unit
    /// ([`ResolvedCommons::extensible_enums`], [`ResolvedCommons::unselected_types`])
    /// onto the rebuilt per-handler view.
    pub fn with_scope_facts_of(self, typed: &crate::checker::TypedCommons) -> Self {
        self.with_extensible_enums(typed.extensible_enums.clone())
            .with_unselected_types(typed.unselected_types.clone())
    }

    /// S3 (#1963): set [`ResolvedCommons::extensible_enums`].
    pub fn with_extensible_enums(mut self, names: HashSet<String>) -> Self {
        self.extensible_enums = names;
        self
    }

    /// S3 (#1963): set [`ResolvedCommons::stability`].
    pub fn with_stability(mut self, stability: crate::stability::UnitStability) -> Self {
        self.stability = stability;
        self
    }

    /// #3959: mark the unit a `commons`, whose free functions may declare
    /// `given` (capability parameters and shared capabilities).
    pub fn with_is_commons(mut self, is_commons: bool) -> Self {
        self.is_commons = is_commons;
        self
    }

    /// #1925: the conflict to report for a reference to `name` that the
    /// unit's own declaration could not answer, when `name` is a shadowed
    /// import — or `None`, and the caller reports its usual diagnostic.
    pub fn shadowed_import_error(&self, name: &str, span: Span) -> Option<CompileError> {
        self.shadowed_imports
            .get(name)
            .map(|s| shadowed_import_error(name, span, s))
    }
}

/// #1925: a `uses`-imported function or asset that the unit hides behind its
/// own declaration of the same name and another kind. A local declaration
/// wins, as it does in the emitted module, so the import is out of scope; a
/// reference the local declaration cannot answer (a call to a type, a bare
/// service name) is reported as this conflict, not as an unknown name.
#[derive(Debug, Clone)]
pub struct ShadowedImport {
    /// The commons that declares the import.
    pub unit: String,
    /// The import's kind: `"function"`, `"asset"`, or `"type"` (#1927).
    pub imported: &'static str,
    /// The local declaration's kind, as `symbols::local_value_kind` names it.
    pub local: &'static str,
    /// The local declaration's name.
    pub local_span: Span,
    /// #4045: for a name two used commons both declare (`imported` is
    /// `"ambiguous"`), the qualified spelling of each, which the diagnostic lists.
    pub ambiguous: Vec<crate::uses_view::AmbiguousProvider>,
}

/// #4045: `bynk.uses.ambiguous_name` for a bare reference to `name`, which
/// more than one used commons declares.
fn ambiguous_name_error(
    name: &str,
    span: Span,
    providers: &[crate::uses_view::AmbiguousProvider],
) -> CompileError {
    let listed = providers
        .iter()
        .map(|p| format!("`{}`", p.form))
        .collect::<Vec<_>>()
        .join(" or ");
    let mut err = CompileError::new(
        "bynk.uses.ambiguous_name",
        span,
        format!("`{name}` is declared by more than one used commons: write {listed}"),
    )
    .with_note(format!(
        "alias one commons (`uses lib.y as Y`, then `Y.{name}`), or select the one you mean (`uses lib.y {{ {name} }}`)"
    ));
    // A fix edits the clause that brings the whole commons in, so it only offers
    // itself where that clause is in the file the reference is in. Selecting the
    // name from one commons outranks the rest, whatever their number; aliasing one
    // commons settles it only when exactly two declare the name.
    for p in providers {
        let Some(at) = p.clause_end.filter(|at| at.file == span.file) else {
            continue;
        };
        if providers.len() == 2 {
            err = err.with_suggestion(
                format!("alias `{}` as `{}`", p.target, p.alias),
                vec![(at, format!(" as {}", p.alias))],
                Applicability::MaybeIncorrect,
            );
        }
        err = err.with_suggestion(
            format!(
                "select `{name}` from `{}` (only the names you list stay in scope)",
                p.target
            ),
            vec![(at, format!(" {{ {} }}", p.name))],
            Applicability::MaybeIncorrect,
        );
    }
    err
}

/// `bynk.uses.name_conflict` for a reference to `name`, a shadowed import.
pub(crate) fn shadowed_import_error(name: &str, span: Span, s: &ShadowedImport) -> CompileError {
    if !s.ambiguous.is_empty() {
        return ambiguous_name_error(name, span, &s.ambiguous);
    }
    CompileError::new(
        "bynk.uses.name_conflict",
        span,
        format!(
            "`{name}` names this unit's {}, which hides the {} `{name}` from `{}`",
            s.local, s.imported, s.unit
        ),
    )
    .with_label(s.local_span, format!("{} declared here", s.local))
    .with_note(format!(
        "a unit's own declaration shadows a `uses`-imported one of the same name; rename one to use the {}",
        s.imported
    ))
}

/// Resolve names in a single-file (or already-merged) commons. Use this
/// entry point only for self-contained Bynk programs. For multi-file
/// projects and `uses`-resolving commons, use [`resolve_file`] against a
/// pre-built combined symbol table.
pub fn resolve(commons: Commons) -> Result<ResolvedCommons, Vec<CompileError>> {
    let own_of = single_file_own_of(&commons);
    let (resolved, mut errors) = resolve_recovering(commons);
    errors.extend(own_of);
    if errors.is_empty() {
        Ok(resolved)
    } else {
        Err(errors)
    }
}

/// #3927: `crate::symbols::own_of_refusals` for a single-file commons, whose types are its own.
pub(crate) fn single_file_own_of(commons: &Commons) -> Vec<CompileError> {
    let type_of = |t: &str| {
        commons.items.iter().find_map(|i| match i {
            CommonsItem::Type(d) if d.name.name == t => Some(d),
            _ => None,
        })
    };
    crate::symbols::own_of_refusals(&commons.name.joined(), &commons.items, &type_of)
}

/// Single-file mode has no `uses`, so the visible assets (#1883), embeds
/// (#2387) and constants (#2617) are exactly the ones declared here, the first
/// declaration of a name winning as in the unit table; a second is reported by
/// `assets::single_file_asset_errors`, `embeds::single_file_embed_errors` and
/// `consts::single_file_const_errors`.
fn single_file_values(
    commons: &Commons,
) -> (
    HashMap<String, AssetDecl>,
    HashMap<String, EmbedDecl>,
    HashMap<String, ConstDecl>,
) {
    let (mut assets, mut embeds, mut consts) = (HashMap::new(), HashMap::new(), HashMap::new());
    for item in &commons.items {
        match item {
            CommonsItem::Asset(a) => {
                assets
                    .entry(a.name.name.clone())
                    .or_insert_with(|| a.clone());
            }
            CommonsItem::Embed(e) => {
                embeds
                    .entry(e.name.name.clone())
                    .or_insert_with(|| e.clone());
            }
            CommonsItem::Const(c) => {
                consts
                    .entry(c.name.name.clone())
                    .or_insert_with(|| c.clone());
            }
            _ => {}
        }
    }
    (assets, embeds, consts)
}

/// [`resolve`], returning the symbol table *with* every resolve error rather
/// than instead of it (#1663, Decision A). A resolve error is local to the
/// declaration it is in, so the checker can still check every declaration —
/// an unknown name in `b` no longer hides a type error in `a`. The table is
/// complete apart from what the errors name (a duplicate keeps its first
/// declaration). A caller that emits must still refuse on any error.
pub fn resolve_recovering(commons: Commons) -> (ResolvedCommons, Vec<CompileError>) {
    let mut errors = Vec::new();
    let mut types: HashMap<String, Arc<TypeDecl>> = HashMap::new();
    let mut fns: HashMap<String, Arc<FnDecl>> = HashMap::new();
    let mut methods: HashMap<String, MethodTable> = HashMap::new();

    // First pass: collect declarations and detect duplicates / name overlap.
    for item in &commons.items {
        match item {
            // v0.5 declaration kinds — these don't introduce types/fns into
            // the symbol space. They go through the context-level v0.5 path
            // in project.rs. Skip them at the per-commons level.
            CommonsItem::Capability(_)
            | CommonsItem::Provider(_)
            | CommonsItem::Service(_)
            | CommonsItem::Agent(_)
            | CommonsItem::Actor(_)
            // `messages` entries are plain string literals with no type refs
            // to resolve here; commons-only legality and the reference/
            // duplicate-code checks live in bynk-emit's project validation.
            | CommonsItem::Messages(_)
            // #1883, slice 1a: an asset's placement, path and name checks
            // live in `symbols::build_unit_table`; it has no type refs.
            | CommonsItem::Asset(_)
            // #2387, slice 1: likewise an embed (`embeds::path_errors`).
            | CommonsItem::Embed(_)
            // #2617: a constant's name rules live in `build_unit_table` and
            // `consts::single_file_const_errors`; its type and initialiser
            // resolve in the second pass.
            | CommonsItem::Const(_) => {}
            CommonsItem::Type(t) => {
                if let Some(prev) = types.get(&t.name.name) {
                    errors.push(crate::prelude_record::duplicate_error(&t.name, prev));
                } else if crate::prelude_record::is_reserved(t) {
                    // #4192: `MapEntry[A, B]` is the prelude record, already declared.
                    errors.push(crate::prelude_record::reserved_error(&t.name));
                } else if let Some(prev) = fns.get(&t.name.name) {
                    errors.push(
                        CompileError::new(
                            "bynk.resolve.name_conflict",
                            t.name.span,
                            format!(
                                "type `{}` conflicts with a function of the same name",
                                t.name.name
                            ),
                        )
                        .with_label(prev.name.ident().span, "function declared here"),
                    );
                } else {
                    types.insert(t.name.name.clone(), Arc::new(t.clone()));
                    methods.insert(t.name.name.clone(), MethodTable::default());
                }
            }
            // Events track, slice 0 (spine #936): an `event` registers into
            // the same `types` table as an ordinary `type` — via the
            // synthetic `TypeDecl` `EventDecl::as_type_decl` builds — so it
            // reuses every existing type-reference/construction check.
            // Context-only legality (`bynk.event.outside_context`) and
            // event-vs-plain-type distinctions live in bynk-emit's project
            // validation, the same split `messages` already uses.
            CommonsItem::Event(e) => {
                let t = e.as_type_decl();
                if let Some(prev) = types.get(&t.name.name) {
                    errors.push(crate::prelude_record::duplicate_error(&t.name, prev));
                } else if let Some(prev) = fns.get(&t.name.name) {
                    errors.push(
                        CompileError::new(
                            "bynk.resolve.name_conflict",
                            t.name.span,
                            format!(
                                "type `{}` conflicts with a function of the same name",
                                t.name.name
                            ),
                        )
                        .with_label(prev.name.ident().span, "function declared here"),
                    );
                } else {
                    methods.insert(t.name.name.clone(), MethodTable::default());
                    types.insert(t.name.name.clone(), Arc::new(t));
                }
            }
            CommonsItem::Fn(f) => match &f.name {
                FnName::Free(id) => {
                    if let Some(prev) = fns.get(&id.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.duplicate_fn",
                                id.span,
                                format!("function `{}` is already declared", id.name),
                            )
                            .with_label(prev.name.ident().span, "previously declared here"),
                        );
                    } else if let Some(prev) = types.get(&id.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.name_conflict",
                                id.span,
                                format!(
                                    "function `{}` conflicts with a type of the same name",
                                    id.name
                                ),
                            )
                            .with_label(prev.name.span, "type declared here"),
                        );
                    } else {
                        fns.insert(id.name.clone(), Arc::new(f.clone()));
                    }
                }
                FnName::Method {
                    type_name,
                    method_name,
                } => {
                    // The type the method is attached to must be declared.
                    if !types.contains_key(&type_name.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.method_unknown_type",
                                type_name.span,
                                format!(
                                    "method `{}.{}` attached to an unknown type `{}`",
                                    type_name.name, method_name.name, type_name.name
                                ),
                            )
                            .with_note(
                                "methods can only be declared on types defined in the same commons",
                            ),
                        );
                        continue;
                    }
                    // #594: an *instance* method on a generic type is a generic
                    // method — the receiver's type arguments supply the type's
                    // parameters (`self: Box[A]`), so it resolves and emits as an
                    // erased TS generic method. Constrained generics slice 4
                    // (DECISION A): a *static* method is generic over the type's
                    // parameters too, inferred from its arguments, the expected
                    // type, or explicit type arguments. DECISION H: one whose
                    // signature never mentions a type parameter leaves it
                    // undeterminable at every call, so it is rejected here.
                    if !f.has_self
                        && let Some(d) = types.get(&type_name.name)
                    {
                        let sig: Vec<&TypeRef> = f
                            .params
                            .iter()
                            .map(|p| &p.type_ref)
                            .chain(std::iter::once(&f.return_type))
                            .collect();
                        let missing = d.type_params.iter().find(|tp| {
                            !sig.iter().any(|t| {
                                crate::checker::codable::mentions_any(
                                    t,
                                    std::slice::from_ref(&tp.name.name),
                                )
                            })
                        });
                        if let Some(tp) = missing {
                            errors.push(
                                CompileError::new(
                                    "bynk.generics.method_on_generic_type",
                                    type_name.span,
                                    format!(
                                        "static method `{}.{}` never mentions `{}`, a type parameter of `{}` — no call could determine it",
                                        type_name.name, method_name.name, tp.name.name, type_name.name
                                    ),
                                )
                                .with_label(tp.span, "type parameter declared here")
                                .with_note(format!(
                                    "make it a free function, or mention `{}` in the signature",
                                    tp.name.name
                                )),
                            );
                            continue;
                        }
                    }
                    let table = methods.entry(type_name.name.clone()).or_default();
                    let bucket = if f.has_self {
                        &mut table.instance
                    } else {
                        &mut table.statics
                    };
                    if let Some(prev) = bucket.get(&method_name.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.duplicate_method",
                                method_name.span,
                                format!(
                                    "method `{}.{}` is already declared",
                                    type_name.name, method_name.name
                                ),
                            )
                            .with_label(prev.name.ident().span, "previously declared here"),
                        );
                    } else {
                        bucket.insert(method_name.name.clone(), Arc::new(f.clone()));
                    }
                }
            },
        }
    }

    let (local_assets, local_embeds, local_consts) = single_file_values(&commons);

    // Second pass: validate references inside type-refs and function bodies.
    let mut refs = RefSink::new(); // single-file mode: no recording context.
    let mut sinks = Sinks {
        errs: &mut errors,
        refs: &mut refs,
    };
    for item in &commons.items {
        check_reserved_host_name(item, &mut sinks);
        match item {
            CommonsItem::Type(t) => {
                check_type_decl_refs(t, &types, &mut sinks);
            }
            CommonsItem::Event(e) => {
                check_type_decl_refs(&e.as_type_decl(), &types, &mut sinks);
            }
            CommonsItem::Fn(f) => {
                check_fn_refs(
                    f,
                    &types,
                    &fns,
                    &methods,
                    &local_assets,
                    &local_embeds,
                    &local_consts,
                    // A single file has no `uses` imports to shadow.
                    &HashMap::new(),
                    &HashSet::new(),
                    &mut sinks,
                );
            }
            CommonsItem::Const(c) => {
                check_const_refs(c, &types, &fns, &methods, &local_consts, &mut sinks);
            }
            // v0.5 items' bodies are resolved via a separate context-level
            // pass; their signatures here (#1679).
            CommonsItem::Capability(_)
            | CommonsItem::Service(_)
            | CommonsItem::Agent(_)
            | CommonsItem::Provider(_)
            | CommonsItem::Actor(_) => {
                check_signature_refs_single_file(
                    item,
                    (&types, &fns, &methods),
                    (&local_assets, &local_embeds, &local_consts),
                    &mut sinks,
                );
            }
            // `messages` entries are plain string literals with no type refs
            // to resolve here; commons-only legality and the reference/
            // duplicate-code checks live in bynk-emit's project validation.
            // #1883, slice 1a: likewise an asset (a string-literal path).
            CommonsItem::Messages(_) | CommonsItem::Asset(_) | CommonsItem::Embed(_) => {}
        }
    }

    {
        let local_type_names = types.keys().cloned().collect();
        let event_type_names = commons
            .items
            .iter()
            .filter_map(|item| match item {
                CommonsItem::Event(e) => Some(e.name.name.clone()),
                _ => None,
            })
            .collect();
        let resolved = ResolvedCommons {
            commons: Arc::new(commons),
            types,
            fns,
            methods,
            local_type_names,
            cross_context: CrossContextInfo::default(),
            agents: HashMap::new(),
            // Single-file mode has no `uses`-imported functions.
            imported_from: HashMap::new(),
            // Single-file mode has no `uses` at all — the rebrand this flag
            // gates is unreachable here.
            is_context: false,
            uses_commons_type_names: HashSet::new(),
            imported_fn_names: HashSet::new(),
            event_type_names,
            assets: local_assets,
            embeds: local_embeds,
            consts: local_consts,
            context: ContextDecls::default(),
            shadowed_imports: HashMap::new(),
            extensible_enums: HashSet::new(),
            unselected_types: HashSet::new(),
            stability: Default::default(),
            is_commons: false,
            // Single-file mode has no bundle to check a literal code against.
            message_scope: Default::default(),
            default_scopes: HashMap::new(),
        };
        (resolved, errors)
    }
}

/// Whether `name` is a variant of the sum `decl`, or the built-in `fromWireName` of an enum (#4560):
/// the members `T.name(…)` may name without the type declaring a static of that name.
fn sum_static_member(decl: &TypeDecl, name: &str) -> bool {
    match &decl.body {
        TypeBody::Sum(s) => {
            s.variants.iter().any(|v| v.name.name == name)
                || (name == crate::checker::enum_wire::FROM_WIRE_NAME
                    && crate::checker::enum_wire::is_enum(decl))
        }
        // #3519: `HtmlRewriter.empty()`, a built-in static the checker lowers to the runtime.
        TypeBody::Opaque { .. } => {
            name == "empty"
                && crate::templates::rewriter_item(decl) == Some(crate::templates::REWRITER_ITEM)
        }
        TypeBody::Refined { .. } | TypeBody::RefinedCollection { .. } | TypeBody::Record(_) => {
            false
        }
    }
}

/// The note under an unknown name: what Bynk has instead of a TypeScript word, or
/// else what is in scope.
pub(crate) fn unknown_name_note(name: &str) -> &'static str {
    bynk_syntax::parser::foreign_word_note(name).unwrap_or(
        "only parameters, `let` bindings, and functions declared \
         in this unit are in scope",
    )
}

/// #3162: the note on `bynk.resolve.unknown_function`. A capitalised name in
/// call position is an agent construction (`Counter("x")`), which is not a
/// function and may sit in a suite rather than a commons, so it is not told
/// that only functions of "this commons" are callable.
pub(crate) fn unknown_function_note(name: &str) -> String {
    if name.starts_with(|c: char| c.is_uppercase()) {
        format!(
            "`{name}(...)` constructs an agent, but no agent named `{name}` is declared in \
             this unit or one it uses"
        )
    } else if let Some(note) = bynk_syntax::parser::foreign_word_note(name) {
        note.to_string()
    } else {
        "only functions declared in this commons are callable".to_string()
    }
}

/// #1663 (Decision B): split resolve errors into those to report and those
/// that only echo a declaration the parser had to skip.
///
/// A declaration that fails to parse is dropped from the AST, so every
/// reference to its name — `Money` in a signature, `Money.zero` as a method's
/// owner, a call to a skipped `fn` — resolves as unknown, and one missing comma
/// becomes twenty diagnostics. Its name is known (the parser recorded it in
/// `broken_decl_names`); only its declaration is broken, and that is already
/// reported. So an unknown-name diagnostic naming one is hidden.
///
/// The hidden errors still count as resolve errors: pass *both* halves to
/// [`without_resolve_echoes`], so the declarations they are in reject the
/// checker's follow-on diagnostics too.
pub fn split_broken_decl_echoes(
    resolve_errors: Vec<CompileError>,
    broken_decl_names: &[String],
) -> (Vec<CompileError>, Vec<CompileError>) {
    const ECHO_CODES: &[&str] = &[
        "bynk.resolve.unknown_type",
        "bynk.resolve.method_unknown_type",
        "bynk.resolve.unknown_name",
        "bynk.resolve.unknown_function",
        "bynk.resolve.unknown_static_member",
        // #1710: echoes the checker reports (so the project path splits the
        // checker's diagnostics too), each naming a declaration recovery may
        // skip: a consumed context's service, a method, a capability (as a
        // provider's target, in `given`, or unused for want of one), an actor.
        "bynk.consumes.unknown_service",
        "bynk.types.method_not_found",
        "bynk.provider.unknown_capability",
        "bynk.given.unknown_capability",
        "bynk.given.unused_capability",
        "bynk.actor.unknown_actor",
    ];
    // The *subject* each of these diagnostics is about, spelled as the parser
    // records a broken declaration (`T`, `f`, or a method as `T.m`):
    // - `unknown type `T``, `unknown name `x``, `unknown function `f``: the
    //   one backticked name;
    // - `method `T.m` attached to an unknown type `T``: the type, its last;
    // - `type `T` has no static method or variant named `m``: the member,
    //   qualified by its type (`T.m`), its first and last;
    // - `context `c` has no service named `s``: the service, its last;
    // - `type `T` has no instance method named `m``: the method, as `T.m`;
    // - `capability `C` is declared in `given` but never used`: its first;
    // - any other capability or actor diagnostic: its one backticked name.
    // Matching only the subject keeps a broken `fn m` from hiding an unrelated
    // `Other.m` that merely shares the name.
    let names = |message: &str| -> Vec<String> {
        message
            .split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    };
    let subject = |e: &CompileError| -> Option<String> {
        let ns = names(&e.message);
        match e.category {
            "bynk.resolve.unknown_static_member" | "bynk.types.method_not_found" => {
                Some(format!("{}.{}", ns.first()?, ns.last()?))
            }
            // `capability `C` is declared in `given` but never used`: the
            // capability comes first (`given` is the keyword, quoted).
            "bynk.given.unused_capability" => ns.first().cloned(),
            _ => ns.last().cloned(),
        }
    };
    resolve_errors.into_iter().partition(|e| {
        !(ECHO_CODES.contains(&e.category)
            && subject(e).is_some_and(|s| broken_decl_names.contains(&s)))
    })
}

/// #2618: a `private` declaration of a commons this unit `uses`, which the
/// unit cannot see. Keyed (in [`private_imports_in`]) by the subject an
/// unknown-name diagnostic names it by: `f`, `T`, or a method as `T.m`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivateImport {
    /// The commons that declares it.
    pub unit: String,
    /// `"function"`, `"type"`, `"method"`, `"asset"`, `"embed"` or
    /// `"constant"`.
    pub kind: &'static str,
}

/// #2618: the `private` declarations of the commons `local` uses that a
/// reference in `local` could be reaching for. A name `local` declares itself
/// is left out, since a reference to it is the unit's own; so is a method of a
/// type `local` declares. The first `uses` target to declare a subject wins.
pub fn private_imports_in<'a>(
    local: &crate::symbols::UnitTable,
    uses: impl Iterator<Item = (&'a String, &'a crate::symbols::UnitTable)>,
) -> HashMap<String, PrivateImport> {
    let mut out: HashMap<String, PrivateImport> = HashMap::new();
    for (unit, table) in uses {
        for (subject, kind) in table.private_subjects() {
            let owner = subject.split('.').next().unwrap_or(&subject);
            let local_decl = local.types.contains_key(owner)
                || (kind != "method"
                    && crate::symbols::local_value_kind(local, &subject).is_some());
            if local_decl {
                continue;
            }
            out.entry(subject).or_insert(PrivateImport {
                unit: unit.clone(),
                kind,
            });
        }
    }
    // #911: a bundle's `render` as this unit spells it qualified (`Messages.render`). Keyed by the
    // exact spelling, so `order.render()` on a record, or a `render` of a unit with no bundle, is
    // never taken for it. A unit that declares its own bundle sees these too: its own `render` is
    // the bare one only.
    for (spelling, unit) in &local.bundle_render_spellings {
        out.entry(spelling.clone()).or_insert(PrivateImport {
            unit: unit.clone(),
            kind: crate::symbols::MESSAGE_RENDERER,
        });
    }
    out
}

/// #911: `bynk.messages.cross_unit_render`: `span` reaches for the `render` of `unit`, whose
/// message bundles belong to that unit. A code resolves only against the bundles of the unit
/// where `message(code)` is called, so another unit's messages are used through a function that
/// unit exports.
pub fn cross_unit_render(unit: &str, span: Span) -> CompileError {
    CompileError::new(
        "bynk.messages.cross_unit_render",
        span,
        format!("`render` reads the message bundles of `{unit}`, which belong to that unit"),
    )
    .with_note(format!(
        "a message code resolves only against the bundles of the unit where `message(code)` is called; \
         to use `{unit}`'s messages, call a function that unit exports, which renders them there"
    ))
}

/// #2618: report a reference to a used commons' `private` declaration as
/// `bynk.visibility.private_item` rather than as the unknown name it resolves
/// as. An importer does not see private declarations at all (they are left
/// out of its composed tables, so its own declaration of the same name is no
/// conflict), so the reference first fails as `unknown_*`; this names the
/// real reason instead. The subject is read from the message exactly as
/// [`split_broken_decl_echoes`] reads it.
pub fn rewrite_private_references(
    errors: Vec<CompileError>,
    private: &HashMap<String, PrivateImport>,
) -> Vec<CompileError> {
    if private.is_empty() {
        return errors;
    }
    const UNKNOWN_CODES: &[&str] = &[
        "bynk.resolve.unknown_type",
        "bynk.resolve.unknown_name",
        "bynk.resolve.unknown_function",
        "bynk.resolve.unknown_static_member",
        "bynk.types.unknown_static_member",
        "bynk.types.method_not_found",
        "bynk.val.unknown_type",
    ];
    errors
        .into_iter()
        .map(|e| {
            if !UNKNOWN_CODES.contains(&e.category) {
                return e;
            }
            let names: Vec<&str> = e.message.split('`').skip(1).step_by(2).collect();
            let subject = match e.category {
                "bynk.resolve.unknown_static_member"
                | "bynk.types.unknown_static_member"
                | "bynk.types.method_not_found" => match (names.first(), names.last()) {
                    (Some(t), Some(m)) => format!("{t}.{m}"),
                    _ => return e,
                },
                _ => match names.last() {
                    Some(n) => (*n).to_string(),
                    None => return e,
                },
            };
            let Some(p) = private.get(&subject) else {
                return e;
            };
            if p.kind == crate::symbols::MESSAGE_RENDERER {
                // #911: not a `private` declaration: the bundle's own `render`, which reads
                // that unit's bundles and no other unit's.
                return cross_unit_render(&p.unit, e.span);
            }
            CompileError::new(
                "bynk.visibility.private_item",
                e.span,
                format!("`{subject}` is a private {} of `{}`", p.kind, p.unit),
            )
            .with_note(format!(
                "a `private` declaration is visible only within its own unit and that unit's suites; use what `{}` declares without `private`, or remove the modifier there",
                p.unit
            ))
        })
        .collect()
}

/// #1663 (Decision A): the checker's diagnostics after a resolve that reported
/// errors, keeping only those in declarations the resolver found clean.
///
/// Resolve-then-check is per *declaration*: an unknown name in `b` must not
/// hide a type error in `a`, so the checker runs over every declaration. Inside
/// a declaration the resolver rejected, the checker would only meet the same
/// fault again — under the same code (`unknown_function`), under its own twin
/// code (`types.unknown_static_member`), or as a follow-on (`unknown_name` for a
/// misplaced `self`, `type_in_expr` beside an unknown variant). The resolver's
/// report is the one that names the fault, so that declaration keeps only it.
/// `item_spans` are the unit's top-level declarations' spans
/// ([`CommonsItem::span`]). A diagnostic outside every declaration is kept
/// unless it overlaps a resolve error.
pub fn without_resolve_echoes(
    checked: Vec<CompileError>,
    resolve_errors: &[CompileError],
    item_spans: &[Span],
) -> Vec<CompileError> {
    let within = |outer: Span, at: Span| {
        outer.file == at.file
            && outer.start <= at.start
            && at.start < outer.end.max(outer.start + 1)
    };
    let rejected: Vec<Span> = item_spans
        .iter()
        .copied()
        .filter(|item| resolve_errors.iter().any(|r| within(*item, r.span)))
        .collect();
    checked
        .into_iter()
        .filter(|c| {
            !rejected.iter().any(|item| within(*item, c.span))
                && !resolve_errors.iter().any(|r| within(r.span, c.span))
        })
        .collect()
}

/// Validate name references inside a single file's items against an
/// already-built symbol table (`resolved.types`, `resolved.fns`,
/// `resolved.methods`). Used by the project-level driver after combining
/// declarations from every file in a multi-file commons and from every
/// commons brought in by `uses`.
pub fn resolve_file(resolved: &ResolvedCommons) -> Result<(), Vec<CompileError>> {
    resolve_file_record(resolved, &mut RefSink::new())
}

/// [`resolve_file`], recording binding edges into `refs` as the walk
/// resolves them (v0.25). The project pass sets the sink's per-file context;
/// a fresh sink records nothing.
pub fn resolve_file_record(
    resolved: &ResolvedCommons,
    refs: &mut RefSink,
) -> Result<(), Vec<CompileError>> {
    let mut errors = Vec::new();
    let mut sinks = Sinks {
        errs: &mut errors,
        refs,
    };
    // #2868: the capabilities this file declares or consumes, so a function
    // that uses one it does not list is told how to reach it.
    let declared_caps: HashSet<String> = resolved
        .commons
        .items
        .iter()
        .filter_map(|i| match i {
            CommonsItem::Capability(c) => Some(c.name.name.clone()),
            _ => None,
        })
        .chain(resolved.cross_context.flattened_caps.keys().cloned())
        .collect();
    for item in &resolved.commons.items {
        check_reserved_host_name(item, &mut sinks);
        if let CommonsItem::Capability(c) = item {
            let first_party = crate::firstparty::is_first_party_unit(&resolved.commons.name);
            for op in &c.ops {
                check_op_annotations(op, first_party, &mut sinks);
            }
        }
        match item {
            CommonsItem::Type(t) => {
                sinks.refs.set_owner(&t.name.name);
                check_type_decl_refs(t, &resolved.types, &mut sinks);
            }
            CommonsItem::Event(e) => {
                sinks.refs.set_owner(&e.name.name);
                check_type_decl_refs(&e.as_type_decl(), &resolved.types, &mut sinks);
            }
            CommonsItem::Fn(f) => {
                sinks.refs.set_owner(f.name.display());
                check_fn_refs_with(
                    f,
                    &resolved.types,
                    &resolved.fns,
                    &resolved.methods,
                    &resolved.assets,
                    &resolved.embeds,
                    &resolved.consts,
                    &resolved.shadowed_imports,
                    &resolved.unselected_types,
                    &declared_caps,
                    &resolved.context.actors,
                    &resolved.context.agents,
                    &mut sinks,
                );
            }
            CommonsItem::Const(c) => {
                sinks.refs.set_owner(&c.name.name);
                check_const_refs_with(
                    c,
                    &resolved.types,
                    &resolved.fns,
                    &resolved.methods,
                    &resolved.consts,
                    &resolved.unselected_types,
                    &mut sinks,
                );
            }
            CommonsItem::Capability(_)
            | CommonsItem::Service(_)
            | CommonsItem::Agent(_)
            | CommonsItem::Provider(_)
            | CommonsItem::Actor(_) => {
                // #4719: the references a body records belong to its service, agent or provider,
                // as the checker records them (the call graph reads the owner).
                match item {
                    CommonsItem::Service(s) => sinks.refs.set_owner(&s.name.name),
                    CommonsItem::Agent(a) => sinks.refs.set_owner(&a.name.name),
                    CommonsItem::Provider(p) => sinks.refs.set_owner(&p.provider_name.name),
                    // A capability or actor must not inherit the owner of the item before it.
                    _ => sinks.refs.clear_owner(),
                }
                check_signature_refs(
                    item,
                    &BodyEnv {
                        types: &resolved.types,
                        fns: &resolved.fns,
                        methods: &resolved.methods,
                        assets: &resolved.assets,
                        embeds: &resolved.embeds,
                        consts: &resolved.consts,
                        shadowed: &resolved.shadowed_imports,
                        unselected: &resolved.unselected_types,
                        declared_caps: &declared_caps,
                        actors: &resolved.context.actors,
                    },
                    &mut sinks,
                );
            }
            // `messages` entries are plain string literals with no type refs
            // to resolve here; commons-only legality and the reference/
            // duplicate-code checks live in bynk-emit's project validation.
            CommonsItem::Messages(_) | CommonsItem::Asset(_) | CommonsItem::Embed(_) => {}
        }
        sinks.refs.clear_owner();
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// #3458: the only annotation a capability operation takes is the standard
/// library's `@onUndecodable(miss|fault)`, so it is refused anywhere else, and
/// in a first-party unit it must name a policy.
fn check_op_annotations(op: &bynk_syntax::ast::CapabilityOp, first_party: bool, sinks: &mut Sinks) {
    use crate::checker::codable::{
        REPLY_POLICY_ANNOTATION, ReplyPolicy, codable_op_params, mentions_any, op_reply_policy,
        reply_policy_word,
    };
    use bynk_syntax::ast::TypeRef;
    // #3458: a typed read (a `Codable` parameter in the return type) is a
    // first-party operation's. The provider replies with plain JSON that the
    // call site decodes, and what a reply that does not decode means is
    // declared on the operation, so a provider that could return anything is
    // not accepted yet.
    let codable = codable_op_params(op);
    if mentions_any(&op.return_type, &codable) {
        if !first_party {
            sinks.push(
                CompileError::new(
                    "bynk.generics.codable_op_return_not_first_party",
                    op.return_type.span(),
                    format!(
                        "the return type of capability operation `{}` mentions a `Codable` type parameter, but only the standard library's capabilities may do that",
                        op.name.name
                    ),
                )
                .with_note(
                    "typed reads are accepted only for the standard library's own capabilities for now; return `String` and decode with `Json.decode[T]` at the call site",
                ),
            );
        } else if !matches!(op.return_type, TypeRef::Effect(..)) {
            sinks.push(CompileError::new(
                "bynk.generics.internal_op_annotation",
                op.return_type.span(),
                format!(
                    "a typed read, `{}`, returns `Effect[..]` over its `Codable` payload",
                    op.name.name
                ),
            ));
        }
    }
    // A policy only governs a typed read; on any other operation it would look
    // in force and do nothing.
    if first_party
        && op
            .annotations
            .iter()
            .any(|a| a.name.name == REPLY_POLICY_ANNOTATION)
        && crate::checker::codable::typed_read_policy(op).is_none()
    {
        sinks.push(CompileError::new(
            "bynk.generics.internal_op_annotation",
            op.span,
            format!(
                "`@{REPLY_POLICY_ANNOTATION}` on `{}`, which is not a typed read (no `Codable` parameter in its `Effect` payload)",
                op.name.name
            ),
        ));
    }
    if first_party
        && op_reply_policy(op) == ReplyPolicy::Miss
        && !matches!(&op.return_type, TypeRef::Effect(inner, _) if matches!(**inner, TypeRef::Option(..)))
    {
        sinks.push(CompileError::new(
            "bynk.generics.internal_op_annotation",
            op.return_type.span(),
            format!(
                "`@{REPLY_POLICY_ANNOTATION}(miss)` on `{}` needs an `Effect[Option[..]]` return: a miss is `None`",
                op.name.name
            ),
        ));
    }
    // A second policy would make the written order decide the behaviour.
    if first_party
        && op
            .annotations
            .iter()
            .filter(|a| a.name.name == REPLY_POLICY_ANNOTATION)
            .count()
            > 1
    {
        sinks.push(CompileError::new(
            "bynk.generics.internal_op_annotation",
            op.annotations
                .iter()
                .filter(|a| a.name.name == REPLY_POLICY_ANNOTATION)
                .nth(1)
                .map_or(op.span, |a| a.span),
            format!(
                "capability operation `{}` declares `@{REPLY_POLICY_ANNOTATION}` more than once",
                op.name.name
            ),
        ));
    }
    for ann in &op.annotations {
        if !first_party {
            sinks.push(
                CompileError::new(
                    "bynk.generics.internal_op_annotation",
                    ann.span,
                    format!(
                        "`@{}` on capability operation `{}` is internal to the standard library",
                        ann.name.name, op.name.name
                    ),
                )
                .with_note("remove the annotation; capability operations take none in user code"),
            );
        } else if ann.name.name != REPLY_POLICY_ANNOTATION || reply_policy_word(ann).is_none() {
            sinks.push(
                CompileError::new(
                    "bynk.generics.internal_op_annotation",
                    ann.span,
                    format!(
                        "capability operation `{}` takes only `@{REPLY_POLICY_ANNOTATION}(miss)` or `@{REPLY_POLICY_ANNOTATION}(fault)`",
                        op.name.name
                    ),
                )
                .with_note("the one operation annotation is the failure policy of a typed read"),
            );
        }
    }
}

/// The type, function and method tables of a unit.
type DeclTables<'a> = (
    &'a HashMap<String, Arc<TypeDecl>>,
    &'a HashMap<String, Arc<FnDecl>>,
    &'a HashMap<String, MethodTable>,
);

/// The asset, embed and constant tables of a unit.
type ValueTables<'a> = (
    &'a HashMap<String, AssetDecl>,
    &'a HashMap<String, EmbedDecl>,
    &'a HashMap<String, ConstDecl>,
);

/// [`check_signature_refs`] for a single-file unit: no imports to shadow, no braced `consumes`, and no
/// consumed capabilities, so no capability the unit does not declare is one a body may reach.
fn check_signature_refs_single_file(
    item: &CommonsItem,
    (types, fns, methods): DeclTables,
    (assets, embeds, consts): ValueTables,
    sinks: &mut Sinks,
) {
    let env = BodyEnv {
        types,
        fns,
        methods,
        assets,
        embeds,
        consts,
        shadowed: &HashMap::new(),
        unselected: &HashSet::new(),
        declared_caps: &HashSet::new(),
        actors: &HashMap::new(),
    };
    check_signature_refs(item, &env, sinks);
}

/// The tables a body's reference walk reads, bundled so the handler and provider walks (#4719)
/// need not repeat what [`check_fn_refs_with`] takes.
struct BodyEnv<'a> {
    types: &'a HashMap<String, Arc<TypeDecl>>,
    fns: &'a HashMap<String, Arc<FnDecl>>,
    methods: &'a HashMap<String, MethodTable>,
    assets: &'a HashMap<String, AssetDecl>,
    embeds: &'a HashMap<String, EmbedDecl>,
    consts: &'a HashMap<String, ConstDecl>,
    shadowed: &'a HashMap<String, ShadowedImport>,
    unselected: &'a HashSet<String>,
    declared_caps: &'a HashSet<String>,
    actors: &'a HashMap<String, ActorDecl>,
}

/// #4719: the reference walk of a `fn` body over a handler's or a provider operation's body, which
/// the resolver used not to walk, so `Nope { a: 1 }`, `self` outside a method and `S.C` on a sum with
/// no variant `C` were reported by the checker with another code or not at all.
///
/// `names` is what the body's scope holds before its first `let`. `given_caps` are the capabilities the
/// body may reach and `given` is its clause, for a consumed context's `B.Cap.op(…)` chain. Every
/// capability the unit declares counts as a receiver here: the checker reports one the clause does not list
/// (`bynk.given.undeclared_capability`) with the handler's own note and the quick fix that adds it to the
/// clause, which the resolver has no spans for.
///
/// `unknown_name` and `unknown_function` are NOT reported here (`RefCheckCtx::defer_names`): the checker
/// reports them for a handler, where a name may be an agent, an actor, a consumed context or a queue
/// result that only its tables hold, and a false positive on real code is worse than one code being found
/// later. Resolver PR (ii) of #4719 must not move them. A record shorthand's `unknown_name` is the
/// exception, since it reads a value binding that this scope holds.
fn check_body_refs<'c>(
    body: &Block,
    names: &[&str],
    has_self: bool,
    given_caps: impl Iterator<Item = &'c CapRef>,
    given: &[CapRef],
    env: &BodyEnv,
    sinks: &mut Sinks,
) {
    let params: HashMap<String, ()> = names.iter().map(|n| (n.to_string(), ())).collect();
    let caps: HashSet<String> = given_caps
        .map(|g| g.key().to_string())
        .chain(env.declared_caps.iter().cloned())
        .collect();
    let type_params = HashSet::new();
    let mut cx = RefCheckCtx {
        params: &params,
        in_method: has_self,
        types: env.types,
        type_params: &type_params,
        fns: env.fns,
        methods: env.methods,
        assets: env.assets,
        embeds: env.embeds,
        consts: env.consts,
        shadowed: env.shadowed,
        unselected: env.unselected,
        caps: &caps,
        given,
        cap_advice: "",
        declared_caps: &HashSet::new(),
        actors: env.actors,
        agents: &HashSet::new(),
        agent_fix: None,
        eq_scope: None,
        defer_names: true,
        scopes: Vec::new(),
        errors: sinks,
    };
    check_block_references(body, &mut cx);
}

/// #1679 (runtime-semantics track S12): every type named in a handler or
/// capability **signature** must resolve, exactly as in a `fn` signature
/// (`bynk.resolve.unknown_type`). Their bodies are resolved by the
/// context-level pass, but nothing walked the signatures, so `on call(v:
/// Bogus)` and `Effect[Unit]` (Bynk's unit is `()`) were accepted and the
/// emitter wrote a `/* unknown */` placeholder. Covered:
/// - service and agent handler parameters and return types;
/// - an agent's key type and its `store` fields' kind arguments
///   (`Cell[T]`, `Map[K, V]`, …);
/// - capability operation parameters and return types, with the operation's
///   own type parameters in scope;
/// - a service header's types: a `from websocket(in: …, out: …)` frame pair
///   and a `from events(…)` event type;
/// - provider operation parameters and return types;
/// - an actor's `identity` type.
fn check_signature_refs(item: &CommonsItem, env: &BodyEnv, sinks: &mut Sinks) {
    let types = env.types;
    let handler = |h: &Handler, sinks: &mut Sinks| {
        for p in &h.params {
            check_type_ref_resolves(&p.type_ref, types, sinks);
        }
        check_type_ref_resolves(&h.return_type, types, sinks);
    };
    match item {
        CommonsItem::Service(s) => {
            match &s.protocol {
                ServiceProtocol::WebSocket { in_type, out_type } => {
                    check_type_ref_resolves(in_type, types, sinks);
                    check_type_ref_resolves(out_type, types, sinks);
                }
                ServiceProtocol::Events { event_type, .. } => {
                    check_type_ref_resolves(event_type, types, sinks);
                }
                ServiceProtocol::Call
                | ServiceProtocol::Http
                | ServiceProtocol::Cron
                | ServiceProtocol::Queue { .. }
                | ServiceProtocol::Email { .. }
                | ServiceProtocol::Tail => {}
            }
            // #4719: a service handler's body gets the reference walk a `fn` body gets. Its scope
            // is its parameters, the `by` binder, and a WebSocket handler's `connection`.
            let websocket = matches!(s.protocol, ServiceProtocol::WebSocket { .. });
            for h in &s.handlers {
                handler(h, sinks);
                let mut names: Vec<&str> = h.params.iter().map(|p| p.name.name.as_str()).collect();
                names.extend(
                    h.by_clause
                        .iter()
                        .filter_map(|by| by.binder.as_ref())
                        .map(|b| b.name.as_str()),
                );
                if websocket
                    && matches!(
                        h.kind,
                        HandlerKind::Open | HandlerKind::Message | HandlerKind::Close
                    )
                {
                    names.push("connection");
                }
                // The clause the handler gets: its own `given` and the service's default.
                let clause: Vec<CapRef> = h.given.iter().chain(&s.default_given).cloned().collect();
                check_body_refs(&h.body, &names, false, clause.iter(), &clause, env, sinks);
            }
        }
        CommonsItem::Provider(p) => {
            for op in &p.ops {
                for param in &op.params {
                    check_type_ref_resolves(&param.type_ref, types, sinks);
                }
                check_type_ref_resolves(&op.return_type, types, sinks);
                // #4719: a provider operation's body, over its parameters and the provider's `given`.
                let names: Vec<&str> = op.params.iter().map(|p| p.name.name.as_str()).collect();
                check_body_refs(
                    &op.body,
                    &names,
                    false,
                    p.given.iter(),
                    &p.given,
                    env,
                    sinks,
                );
            }
        }
        CommonsItem::Actor(a) => {
            if let Some(identity) = &a.identity {
                check_type_ref_resolves(identity, types, sinks);
            }
        }
        CommonsItem::Agent(a) => {
            check_type_ref_resolves(&a.key_type, types, sinks);
            for f in &a.store_fields {
                for arg in &f.kind.args {
                    check_type_ref_resolves(arg, types, sinks);
                }
            }
            // #4719: an agent handler's scope is its parameters, `self`, and every store field
            // (a `Cell` reads as a bare local, the others are method receivers).
            for h in &a.handlers {
                handler(h, sinks);
                let mut names: Vec<&str> = h.params.iter().map(|p| p.name.name.as_str()).collect();
                names.extend(a.store_fields.iter().map(|f| f.name.name.as_str()));
                check_body_refs(&h.body, &names, true, h.given.iter(), &h.given, env, sinks);
            }
        }
        CommonsItem::Capability(c) => {
            for op in &c.ops {
                // A generic operation has no body for a bound to serve, so
                // slice 0 rejects one. `Key` (slice 2) and `Codable` (slice 3)
                // are allowed: `Key` needs no witness, and a `Codable`
                // argument is encoded at the call site, so the provider
                // receives plain JSON and the operation's ABI does not grow.
                for tp in op.type_params.iter() {
                    let Some(bound) = tp
                        .bounds
                        .iter()
                        .find(|b| !matches!(b.name.as_str(), "Key" | "Codable"))
                    else {
                        continue;
                    };
                    sinks.push(
                        CompileError::new(
                            "bynk.generics.bound_on_capability_op",
                            bound.span,
                            format!(
                                "type parameter `{}` of capability operation `{}` carries a bound",
                                tp.name.name, op.name.name
                            ),
                        )
                        .with_note(
                            "capability operations take only `Key` and `Codable` bounds; remove the `: …`",
                        ),
                    );
                }
                let type_params: HashSet<String> = op
                    .type_params
                    .iter()
                    .map(|tp| tp.name.name.clone())
                    .collect();
                for p in &op.params {
                    check_type_ref_resolves_in(&p.type_ref, types, &type_params, sinks);
                }
                check_type_ref_resolves_in(&op.return_type, types, &type_params, sinks);
                check_key_bounds(
                    op.params
                        .iter()
                        .map(|p| &p.type_ref)
                        .chain(std::iter::once(&op.return_type)),
                    &op.type_params,
                    sinks,
                );
            }
        }
        CommonsItem::Type(_)
        | CommonsItem::Event(_)
        | CommonsItem::Fn(_)
        | CommonsItem::Messages(_)
        | CommonsItem::Asset(_)
        | CommonsItem::Embed(_)
        | CommonsItem::Const(_) => {}
    }
}

/// v0.157 (ADR 0183): the name a record field *directly contains* — a top-level
/// `Named` (`f: A`) or a generic application (`f: A[T]`). Both are direct
/// containment edges for the cycle guards; a `List[…]`/`Option[…]` wrapper is
/// not (its empty/`None` inhabitant breaks the cycle).
fn direct_record_head(tr: &TypeRef) -> Option<&str> {
    match tr {
        TypeRef::Named(id) => Some(&id.name),
        TypeRef::App { name, .. } => Some(&name.name),
        _ => None,
    }
}

/// Whether `target` is reachable from `start` over direct record-field edges
/// (bare `Named` or generic `App` heads) — the record-containment graph. Used
/// to reject indirect record cycles (`A = { b: B }`, `B = { a: A }`); a
/// `visited` set bounds the walk on graphs that already contain cycles
/// elsewhere.
fn record_field_reaches(start: &str, target: &str, types: &HashMap<String, Arc<TypeDecl>>) -> bool {
    let mut visited: HashSet<String> = HashSet::new();
    let mut stack = vec![start.to_string()];
    while let Some(name) = stack.pop() {
        if name == target {
            return true;
        }
        if !visited.insert(name.clone()) {
            continue;
        }
        if let Some(decl) = types.get(&name)
            && let TypeBody::Record(r) = &decl.body
        {
            for f in &r.fields {
                if let Some(head) = direct_record_head(&f.type_ref) {
                    stack.push(head.to_string());
                }
            }
        }
    }
    false
}

/// v0.157 (ADR 0183): reject a repeated type-parameter name — a duplicate would
/// collapse silently in the substitution map (the later argument winning), so a
/// `Pair[T, T]` mis-checks its fields. Shared by `type` and `fn` declarations.
fn check_duplicate_type_params(params: &[TypeParam], owner: &str, errors: &mut Sinks) {
    let mut seen: HashMap<&str, bynk_syntax::span::Span> = HashMap::new();
    for tp in params {
        if let Some(prev) = seen.get(tp.name.name.as_str()) {
            errors.push(
                CompileError::new(
                    "bynk.generics.duplicate_type_param",
                    tp.span,
                    format!(
                        "type parameter `{}` is declared more than once on {owner}",
                        tp.name.name
                    ),
                )
                .with_label(*prev, "previously declared here"),
            );
        } else {
            seen.insert(tp.name.name.as_str(), tp.span);
        }
    }
}

/// Constrained generics slice 0: every bound on `params` names a known
/// constraint (`bynk.generics.unknown_constraint`).
fn check_type_param_bounds(params: &[TypeParam], errors: &mut Sinks) {
    for tp in params {
        for e in crate::checker::equality::unknown_constraints(&tp.bounds, &tp.name.name) {
            errors.push(e);
        }
        if let Some(w) = crate::checker::equality::redundant_eq(&tp.bounds, &tp.name.name) {
            errors.push(w);
        }
    }
}

/// #1653: the generated TypeScript reaches host globals as `globalThis.<name>`,
/// so a module-scope declaration of that name (a type, function, agent,
/// provider, …) would hide every one of them in its module. Parameters and
/// locals are renamed by the emitter instead; a declaration is rejected.
fn check_reserved_host_name(item: &CommonsItem, errors: &mut Sinks) {
    if let Some(name) = item.name()
        && name.name == "globalThis"
    {
        errors.push(
            CompileError::new(
                "bynk.resolve.reserved_host_name",
                name.span,
                "`globalThis` cannot be used as a declaration name",
            )
            .with_note(
                "the generated TypeScript uses `globalThis` to reach the host's built-in objects; rename the declaration",
            ),
        );
    }
}

/// Recursively walk a type declaration to check that every type reference
/// inside it resolves.
fn check_type_decl_refs(t: &TypeDecl, types: &HashMap<String, Arc<TypeDecl>>, errors: &mut Sinks) {
    // Constrained generics slice 1: the `derives` clause.
    let mut derive_errors = Vec::new();
    crate::checker::ordering::check_derives(t, types, &mut derive_errors);
    for e in derive_errors {
        errors.push(e);
    }
    // A `type` declaration may not reuse a compiler-known built-in type name
    // (`List`, `Map`, `Query`, …). Those names are dispatched on by the type
    // parser (`parser/types.rs`), so any *reference* to the alias would be
    // intercepted as the built-in — the declaration would be silently shadowed
    // (`QueueResult`) or fail with an incoherent message at the use site. Reject
    // it here, at the declaration, with a message the user can act on. Base
    // types and other reserved *keywords* (`Int`, `Result`, …) are already
    // rejected earlier, by `expect_ident` at parse time.
    if bynk_syntax::keywords::is_builtin_type_name(&t.name.name) {
        errors.push(
            CompileError::new(
                "bynk.resolve.reserved_builtin_type",
                t.name.span,
                format!(
                    "`{}` is a built-in type name and cannot be redeclared",
                    t.name.name
                ),
            )
            .with_note("rename the type — built-in type names are reserved in type position"),
        );
    }
    // v0.157 (ADR 0183): a record body may be generic. #593: a sum body may too
    // — its variant payloads resolve the parameters as rigid vars, exactly as
    // record fields do. Type parameters on a refined / opaque / alias body are
    // still rejected; a parameter shadowing a declared type is diagnosed (mirrors the
    // function-generics rule).
    let type_params: HashSet<String> = t.type_params.iter().map(|p| p.name.name.clone()).collect();
    if !t.type_params.is_empty() {
        check_duplicate_type_params(&t.type_params, &format!("type `{}`", t.name.name), errors);
        check_type_param_bounds(&t.type_params, errors);
        if !matches!(t.body, TypeBody::Record(_) | TypeBody::Sum(_)) {
            errors.push(
                CompileError::new(
                    "bynk.generics.generic_non_record",
                    t.type_params[0].span,
                    format!(
                        "type `{}` declares type parameters, but only a record (`{{ … }}`) or sum (`| … | …`) type may be generic",
                        t.name.name
                    ),
                )
                .with_note("refined, opaque and alias types cannot be generic — their base is fixed, so a parameter has nowhere to go"),
            );
        }
        // #593: a generic sum may not carry an `embeds` clause. `embeds E as V`
        // has `?` wrap an `E` error in the variant `V`; composing that conversion
        // with per-parameter substitution (the embedded type could itself be
        // generic, or mention the host's parameters) is out of scope for this
        // increment.
        if let TypeBody::Sum(s) = &t.body
            && let Some(clause) = s.embeds.first()
        {
            errors.push(
                CompileError::new(
                    "bynk.generics.generic_sum_embeds",
                    clause.span,
                    format!("generic sum `{}` cannot use an `embeds` clause", t.name.name),
                )
                .with_note("embedding into a generic sum is not supported — drop the `embeds` clause and wrap the error with `.mapErr(…)`, or make the sum non-generic"),
            );
        }
        for tp in &t.type_params {
            if types.contains_key(&tp.name.name) {
                errors.push(
                    CompileError::new(
                        "bynk.generics.type_arg_mismatch",
                        tp.span,
                        format!(
                            "type parameter `{}` shadows the declared type of the same name",
                            tp.name.name
                        ),
                    )
                    .with_note("rename the type parameter"),
                );
            }
        }
    }
    if !t.type_params.is_empty() {
        let field_refs: Vec<&TypeRef> = match &t.body {
            TypeBody::Record(r) => r.fields.iter().map(|f| &f.type_ref).collect(),
            TypeBody::Sum(s) => s
                .variants
                .iter()
                .flat_map(|v| v.payload.iter().map(|f| &f.type_ref))
                .collect(),
            _ => Vec::new(),
        };
        check_key_bounds(field_refs.into_iter(), &t.type_params, errors);
    }
    // #3958: the bounds this type's own parameters carry, for the bounded types
    // its fields apply to them.
    let type_scope = crate::checker::equality::EqScope::for_type(t);
    match &t.body {
        TypeBody::Refined { .. } => {
            // Refined-type bodies only reference base types directly.
        }
        TypeBody::Opaque { .. } => {
            // Opaque-type bodies only reference base types directly.
        }
        // #3806: the collection written as the base names types, which must resolve.
        TypeBody::RefinedCollection { shape, .. } => {
            check_type_ref_resolves_in(shape, types, &type_params, errors);
            check_applied_bounds_at(shape, &type_params, &type_scope, types, errors);
        }
        TypeBody::Record(r) => {
            // #3793: the source-only rules for `replaces`.
            for e in crate::field_renames::check_record(r) {
                errors.push(e);
            }
            let mut seen = HashMap::new();
            for f in &r.fields {
                if let Some(prev_span) = seen.get(&f.name.name) {
                    errors.push(
                        CompileError::new(
                            "bynk.resolve.duplicate_field",
                            f.name.span,
                            format!("field `{}` is declared more than once", f.name.name),
                        )
                        .with_label(*prev_span, "previously declared here"),
                    );
                } else {
                    seen.insert(f.name.name.clone(), f.name.span);
                }
                // Detect containment cycles: a direct `type A = { f: A }`,
                // and indirect cycles through direct record fields
                // (`A = { b: B }`, `B = { a: A }`). Such a cycle admits no finite
                // value, and defeats every structural walk downstream (zero-value
                // emission, codecs). A `List[...]`/`Option[...]` wrapper (whose
                // empty/`None` inhabitant breaks the cycle) is not a direct edge.
                // v0.157 (ADR 0183): a generic self-reference `f: A[T]` is a
                // `TypeRef::App` direct edge — caught here in the checker (and so
                // in the standalone LSP), not only by the emit-side boundary pass.
                if let Some(head) = direct_record_head(&f.type_ref) {
                    if head == t.name.name {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.recursive_record_field",
                                f.name.span,
                                format!(
                                    "record `{}` cannot directly contain a field of its own type",
                                    t.name.name
                                ),
                            )
                            .with_label(t.name.span, "type declared here")
                            .with_note(
                                "wrap the recursive reference in `Option[...]` to break the cycle",
                            ),
                        );
                    } else if record_field_reaches(head, &t.name.name, types) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.recursive_record_field",
                                f.name.span,
                                format!(
                                    "record `{}` contains itself through this field — `{}` leads back to `{}`",
                                    t.name.name, head, t.name.name
                                ),
                            )
                            .with_label(t.name.span, "type declared here")
                            .with_note(
                                "wrap one field in the cycle in `Option[...]` to break it",
                            ),
                        );
                    }
                }
                check_type_ref_resolves_in(&f.type_ref, types, &type_params, errors);
                check_applied_bounds_at(&f.type_ref, &type_params, &type_scope, types, errors);
            }
        }
        TypeBody::Sum(s) => {
            let mut seen = HashMap::new();
            for v in &s.variants {
                if let Some(prev_span) = seen.get(&v.name.name) {
                    errors.push(
                        CompileError::new(
                            "bynk.resolve.duplicate_variant",
                            v.name.span,
                            format!("variant `{}` is declared more than once", v.name.name),
                        )
                        .with_label(*prev_span, "previously declared here"),
                    );
                } else {
                    seen.insert(v.name.name.clone(), v.name.span);
                }
                let mut payload_seen = HashMap::new();
                for f in &v.payload {
                    if let Some(prev) = payload_seen.get(&f.name.name) {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.duplicate_field",
                                f.name.span,
                                format!(
                                    "payload field `{}` is declared more than once in variant `{}`",
                                    f.name.name, v.name.name
                                ),
                            )
                            .with_label(*prev, "previously declared here"),
                        );
                    } else {
                        payload_seen.insert(f.name.name.clone(), f.name.span);
                    }
                    // #1653: a variant is a flat `{ "kind": "<Variant>", ... }`
                    // object on the wire, so a payload field named `kind` would
                    // collide with the discriminant itself.
                    if f.name.name == "kind" {
                        errors.push(
                            CompileError::new(
                                "bynk.resolve.reserved_payload_field",
                                f.name.span,
                                format!(
                                    "variant `{}` cannot have a payload field named `kind`",
                                    v.name.name
                                ),
                            )
                            .with_note(
                                "`kind` carries the variant's name when a sum is encoded as JSON; rename the field (e.g. `category`)",
                            ),
                        );
                    }
                    // #593: a generic sum's declared type parameters are in scope
                    // in its variant payloads, resolving as rigid vars (empty set
                    // for a non-generic sum — the same reference walk as before).
                    check_type_ref_resolves_in(&f.type_ref, types, &type_params, errors);
                    check_applied_bounds_at(&f.type_ref, &type_params, &type_scope, types, errors);
                }
            }
            // v0.154 (ADR 0178): the `embeds E as V` clauses' source types must
            // resolve (the target variant is checked in `check_embeds`).
            for clause in &s.embeds {
                check_type_ref_resolves(&clause.source_type, types, errors);
            }
        }
    }
}

/// [`check_fn_refs_with`] for a unit with no braced `consumes` to leave a type out.
#[allow(clippy::too_many_arguments)]
fn check_fn_refs(
    f: &FnDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    fns: &HashMap<String, Arc<FnDecl>>,
    methods: &HashMap<String, MethodTable>,
    assets: &HashMap<String, AssetDecl>,
    embeds: &HashMap<String, EmbedDecl>,
    consts: &HashMap<String, ConstDecl>,
    shadowed: &HashMap<String, ShadowedImport>,
    declared_caps: &HashSet<String>,
    errors: &mut Sinks,
) {
    let none = HashSet::new();
    check_fn_refs_with(
        f,
        types,
        fns,
        methods,
        assets,
        embeds,
        consts,
        shadowed,
        &none,
        declared_caps,
        &HashMap::new(),
        &HashSet::new(),
        errors,
    );
}

/// [`check_const_refs_with`] for a unit with no braced `consumes` to leave a type out.
fn check_const_refs(
    c: &ConstDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    fns: &HashMap<String, Arc<FnDecl>>,
    methods: &HashMap<String, MethodTable>,
    consts: &HashMap<String, ConstDecl>,
    errors: &mut Sinks,
) {
    check_const_refs_with(c, types, fns, methods, consts, &HashSet::new(), errors);
}

#[allow(clippy::too_many_arguments)]
fn check_fn_refs_with(
    f: &FnDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    fns: &HashMap<String, Arc<FnDecl>>,
    methods: &HashMap<String, MethodTable>,
    assets: &HashMap<String, AssetDecl>,
    embeds: &HashMap<String, EmbedDecl>,
    consts: &HashMap<String, ConstDecl>,
    shadowed: &HashMap<String, ShadowedImport>,
    unselected: &HashSet<String>,
    declared_caps: &HashSet<String>,
    actors: &HashMap<String, ActorDecl>,
    // #5698: the agents of the function's context, reached through `given`.
    agents: &HashSet<String>,
    errors: &mut Sinks,
) {
    // #2868: a `given` function reaches the capabilities it names. A consumed
    // context's capability is reached as `B.Cap.op(…)`; that whole chain is
    // admitted where it is a call receiver (`given_cap_chain`), so a bare `B`
    // is not a name in scope.
    let caps: HashSet<String> = f.given.iter().map(|g| g.key().to_string()).collect();
    // #2881: what to tell a use of a capability the function does not list. A
    // method or a function that is not `Effect[T]` cannot declare `given`
    // (`given_fn_refusal`), so "add `given`" would only trade one error for another.
    let cap_advice: String = if matches!(f.name, FnName::Method { .. }) {
        "a method cannot declare `given`: take the operation as a function-value parameter, `log: (String) -> Effect[()]`, and pass `(m) => Cap.op(m)` from a handler or context function that declares `given`".to_string()
    } else if !matches!(f.return_type, TypeRef::Effect(..)) {
        "a function that does not return `Effect[T]` cannot declare `given`: take the operation as a function-value parameter, `log: (String) -> Effect[()]`, and pass `(m) => Cap.op(m)` from a handler or context function that declares `given`".to_string()
    } else {
        "a context function reaches a capability through `given`: add `given {cap}` after its return type, and then every handler or function that calls it must declare it too".to_string()
    };
    // Parameter types resolve.
    // v0.20a: the fn's type parameters are legal named references in its
    // own signature and body annotations.
    let mut type_params: HashSet<String> = f
        .type_params
        .iter()
        .map(|tp| tp.name.name.clone())
        .collect();
    check_duplicate_type_params(
        &f.type_params,
        &format!("function `{}`", f.name.display()),
        errors,
    );
    check_type_param_bounds(&f.type_params, errors);
    // #594: an instance method on a generic type inherits the receiver type's
    // parameters into scope, so `fn Box.map[U](self, f: A -> U) -> Box[U]` may
    // name the type's own parameter `A` alongside the method's `U`. A method
    // parameter that reuses one of the type's parameter names would shadow it
    // ambiguously in the substitution — diagnose the collision.
    if let FnName::Method { type_name, .. } = &f.name
        && let Some(recv) = types.get(&type_name.name)
    {
        for tp in &recv.type_params {
            if type_params.contains(&tp.name.name) {
                errors.push(
                    CompileError::new(
                        "bynk.generics.duplicate_type_param",
                        f.type_params
                            .iter()
                            .find(|mp| mp.name.name == tp.name.name)
                            .map_or(tp.span, |mp| mp.span),
                        format!(
                            "type parameter `{}` is already a parameter of the receiver type `{}`",
                            tp.name.name, type_name.name
                        ),
                    )
                    .with_label(tp.span, "declared on the type here"),
                );
            }
            type_params.insert(tp.name.name.clone());
        }
    }
    // A `where` entry bounds a type parameter in scope — the method's own or
    // its receiver type's.
    for wb in &f.where_bounds {
        if !type_params.contains(&wb.param.name) {
            errors.push(
                CompileError::new(
                    "bynk.generics.unknown_where_param",
                    wb.param.span,
                    format!(
                        "`where` bounds `{}`, which is not a type parameter of `{}`",
                        wb.param.name,
                        f.name.display()
                    ),
                )
                .with_note("a `where` clause bounds a type parameter of the function or of its receiver type"),
            );
        }
        for e in crate::checker::equality::unknown_constraints(&wb.bounds, &wb.param.name) {
            errors.push(e);
        }
        if let Some(w) = crate::checker::equality::redundant_eq(&wb.bounds, &wb.param.name) {
            errors.push(w);
        }
    }
    // #3958: the bounds this signature's own parameters carry.
    let fn_scope = crate::checker::equality::EqScope::for_fn_in(f, types);
    let mut seen_params: HashMap<&str, &Ident> = HashMap::new();
    for p in &f.params {
        check_type_ref_resolves_in(&p.type_ref, types, &type_params, errors);
        check_applied_bounds_at(&p.type_ref, &type_params, &fn_scope, types, errors);
        if let Some(prev) = seen_params.get(p.name.name.as_str()) {
            errors.push(
                CompileError::new(
                    "bynk.resolve.duplicate_param",
                    p.name.span,
                    format!("parameter `{}` is declared more than once", p.name.name),
                )
                .with_label(prev.span, "previously declared here"),
            );
        } else {
            seen_params.insert(p.name.name.as_str(), &p.name);
        }
    }
    check_type_ref_resolves_in(&f.return_type, types, &type_params, errors);
    check_applied_bounds_at(&f.return_type, &type_params, &fn_scope, types, errors);

    // #5698: an agent the body calls joins the clause after its last entry, or starts one after
    // the return type. Only a free function that returns `Effect[T]` may have one.
    let agent_fix = (matches!(f.name, FnName::Free(_))
        && matches!(f.return_type, TypeRef::Effect(..)))
    .then(|| match f.given.last() {
        Some(last) => (Span::new(last.span.end, last.span.end), ", "),
        None => {
            let end = f.return_type.span().end;
            (Span::new(end, end), " given ")
        }
    });
    // Build the initial scope: parameters plus `self` (for instance methods).
    let mut params: HashMap<String, ()> =
        f.params.iter().map(|p| (p.name.name.clone(), ())).collect();
    if f.has_self {
        params.insert("self".to_string(), ());
    }
    let in_method = matches!(f.name, FnName::Method { .. });
    let mut cx = RefCheckCtx {
        params: &params,
        in_method,
        types,
        type_params: &type_params,
        fns,
        methods,
        assets,
        embeds,
        consts,
        shadowed,
        unselected,
        caps: &caps,
        given: &f.given,
        cap_advice: &cap_advice,
        declared_caps,
        actors,
        agents,
        agent_fix: agent_fix.as_ref(),
        eq_scope: Some(&fn_scope),
        defer_names: false,
        scopes: Vec::new(),
        errors,
    };
    check_block_references(&f.body, &mut cx);
}

/// #2881: whether `receiver` spells `Prefix.Cap` for a consumed-context
/// capability in `given`: the prefix segments, then the capability, nothing
/// else. A bare `Prefix` (or a different chain) is not admitted.
fn given_cap_chain(receiver: &Expr, given: &[CapRef], shadowed: &dyn Fn(&str) -> bool) -> bool {
    let mut parts: Vec<&str> = Vec::new();
    let mut e = receiver;
    loop {
        match &e.kind {
            ExprKind::FieldAccess { receiver, field } => {
                parts.push(&field.name);
                e = receiver;
            }
            ExprKind::Ident(id) => {
                parts.push(&id.name);
                break;
            }
            _ => return false,
        }
    }
    parts.reverse();
    // A parameter or `let` of the head's name is a value, not the prefix.
    if shadowed(parts[0]) {
        return false;
    }
    given.iter().any(|g| {
        g.context.as_ref().is_some_and(|q| {
            parts.len() == q.parts.len() + 1
                && q.parts.iter().zip(&parts).all(|(a, b)| a.name == *b)
                && parts.last() == Some(&g.key())
        })
    })
}

/// #2617: a constant's annotation resolves, and its initialiser names only
/// what is in scope. The initialiser has no parameters or bindings, so this is
/// the function walk over an empty scope; whether the initialiser is *static*
/// is the checker's call (`consts::static_error`).
fn check_const_refs_with(
    c: &ConstDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    fns: &HashMap<String, Arc<FnDecl>>,
    methods: &HashMap<String, MethodTable>,
    consts: &HashMap<String, ConstDecl>,
    unselected: &HashSet<String>,
    errors: &mut Sinks,
) {
    let type_params = HashSet::new();
    check_type_ref_resolves_in(&c.ty, types, &type_params, errors);
    let params = HashMap::new();
    let (assets, embeds, shadowed) = (HashMap::new(), HashMap::new(), HashMap::new());
    let mut cx = RefCheckCtx {
        params: &params,
        in_method: false,
        types,
        type_params: &type_params,
        fns,
        methods,
        assets: &assets,
        embeds: &embeds,
        consts,
        shadowed: &shadowed,
        unselected,
        caps: &HashSet::new(),
        given: &[],
        cap_advice: "",
        declared_caps: &HashSet::new(),
        actors: &HashMap::new(),
        agents: &HashSet::new(),
        agent_fix: None,
        eq_scope: None,
        defer_names: false,
        scopes: Vec::new(),
        errors,
    };
    check_expr_references(&c.init, &mut cx);
}

/// #1807, #1814: the walk the naming gates share: every place source writes
/// a type name, reporting each one that names a hidden type. See
/// [`check_hidden_type_names`] for what is walked.
/// How a [`Gate`] reports a gated name written at an identifier, given its owner.
type GateReport<'a> = dyn Fn(&Ident, &str) -> CompileError + 'a;

struct Gate<'a> {
    /// Each gated type name, with its owning unit.
    hidden: &'a std::collections::BTreeMap<String, String>,
    /// #1814: the error for a gated name written at `id`, given its owner. A
    /// unit and a suite name the `uses` that would admit a hidden type
    /// differently; a shadowed import is a conflict instead (#1927).
    report: &'a GateReport<'a>,
    /// #1927: each bare variant whose construction is gated, with its sum's
    /// name. Empty for #1807's hidden types, whose bare variants are values
    /// typed by their position; a shadowed sum's construction emits its type's
    /// name, which the local declaration has taken.
    variants: std::collections::BTreeMap<String, String>,
    /// #3518: the names this file declares itself (a capability, a function, an agent). One written
    /// as a call's receiver (`Refused.get(…)`) is that, not a bare variant of a sum the file leaves
    /// out; written anywhere else (a pattern, a constructor call, a value) it is still the variant.
    declared_here: std::collections::HashSet<String>,
    /// The byte ranges of receivers [`Gate::declared_here`] has excused.
    receivers: std::collections::HashSet<(usize, usize)>,
    /// #3536: set, [`Gate::variants`] are reported through it wherever a bare
    /// variant is *written* — constructed or matched — as the sum it names.
    variant_report: Option<&'a GateReport<'a>>,
    /// #1927: for a shadowed type, the local declaration of each name, which
    /// answers a receiver it can serve (`svc.GET(…)` in a suite, `logo.url`).
    /// `None` for #1807's hidden types, which nothing local shares a name with.
    locals: Option<&'a HashMap<String, ShadowedImport>>,
    /// #3536: the names gated are capabilities, which are also written in
    /// `given` clauses, `provides` and a derived capability's base, and in a
    /// suite's `stub` clauses; a type gate does not walk those.
    caps: bool,
    /// #3536: the units a cross-context call names, by the prefix it writes
    /// (`pay`, `shop.pay`, or an alias), each with its unit; a method call on
    /// one is reported through [`Gate::report`] with the prefix as the name.
    units: Option<&'a std::collections::BTreeMap<String, String>>,
    /// #5766: in a `by who: A | B` handler, its actors, and the names bound to the one that called
    /// (`who`, and a `let` that renames it). An arm of a match on one of those names an actor,
    /// whatever sum has a variant of the same name.
    actors: Vec<String>,
    actor_names: std::collections::HashSet<String>,
    errors: Vec<CompileError>,
}
impl Gate<'_> {
    /// Walk a handler's body, with its `by` clause in force when it names several actors.
    fn handler_body(&mut self, h: &Handler) {
        if let Some(by) = h.by_clause.as_ref().filter(|by| by.is_sum()) {
            self.actors = by.actors.iter().map(|a| a.name.clone()).collect();
            self.actor_names = by.binder.iter().map(|b| b.name.clone()).collect();
        }
        self.block(&h.body);
        self.actors.clear();
        self.actor_names.clear();
    }
    /// #5766: the pattern `p` of a match on `value`. When `value` is the handler's bound actor
    /// sum, a variant naming one of its actors is that actor, and only its bindings are walked.
    fn pattern_of(&mut self, value: &Expr, p: &Pattern) {
        match p {
            Pattern::Variant {
                type_name: None,
                variant,
                bindings,
                ..
            } if self.names_actor(value, variant) => {
                for b in bindings {
                    self.pattern(b.pattern());
                }
            }
            Pattern::Or(alts, _) => alts.iter().for_each(|a| self.pattern_of(value, a)),
            Pattern::Refined { inner, .. } | Pattern::As { inner, .. } => {
                self.pattern_of(value, inner)
            }
            _ => self.pattern(p),
        }
    }
    /// An arm of a match on `discriminant`. A name its pattern binds hides an outer one (#5766).
    fn match_arm(&mut self, discriminant: &Expr, arm: &MatchArm) {
        self.pattern_of(discriminant, &arm.pattern);
        let outer = self.actor_names.clone();
        let mut bound = HashMap::new();
        collect_pattern_bindings(&arm.pattern, &mut bound);
        // `other => …` on the calling actor binds the actor itself.
        if matches!(arm.pattern, Pattern::Binding(_)) && self.is_bound_actor(discriminant) {
            self.actor_names.extend(bound.into_keys());
        } else {
            self.actor_names.retain(|n| !bound.contains_key(n));
        }
        if let Some(g) = &arm.guard {
            self.expr(g);
        }
        match &arm.body {
            MatchBody::Expr(b) => self.expr(b),
            MatchBody::Block(b) => self.block(b),
        }
        self.actor_names = outer;
    }
    fn names_actor(&self, value: &Expr, variant: &Ident) -> bool {
        self.is_bound_actor(value) && self.actors.contains(&variant.name)
    }
    fn is_bound_actor(&self, value: &Expr) -> bool {
        match &value.kind {
            ExprKind::Paren(inner) => self.is_bound_actor(inner),
            ExprKind::Ident(id) => self.actor_names.contains(&id.name),
            _ => false,
        }
    }
    /// #1927: whether the receiver `id` of a method call (`method`) or a
    /// field read (`field`) is the local declaration that hides the type:
    /// a service addressed in a suite, or an asset's `url`.
    fn local_receiver(&self, id: &Ident, method: Option<&Ident>, field: Option<&Ident>) -> bool {
        let Some(s) = self.locals.and_then(|l| l.get(&id.name)) else {
            return false;
        };
        match s.local {
            "service" => method.is_some(),
            "asset" => field.is_some_and(|f| f.name == "url"),
            _ => false,
        }
    }
    /// #3536: a capability named in a `given` clause (a qualified `B.Cap` names
    /// its unit and is not a flattened name).
    fn givens(&mut self, given: &[CapRef]) {
        if self.caps {
            for c in given.iter().filter(|c| c.context.is_none()) {
                self.name(&c.name);
            }
        }
    }
    /// #3536: a call `pay.charge(…)` on a unit named by its prefix.
    fn unit_call(&mut self, receiver: &Expr) {
        let Some(units) = self.units else { return };
        let Some(path) = qualified_path(receiver) else {
            return;
        };
        if let Some(owner) = units.get(&path) {
            let id = Ident {
                name: path,
                span: receiver.span,
            };
            self.errors.push((self.report)(&id, owner));
        }
    }
    /// #3536: a capability named where a declaration refers to one.
    fn capability(&mut self, id: &Ident) {
        if self.caps {
            self.name(id);
        }
    }
    fn name(&mut self, id: &Ident) {
        if let Some(owner) = self.hidden.get(&id.name) {
            self.errors.push((self.report)(id, owner));
        }
    }
    /// #1927: a bare variant constructed (`Done`, `Done(x)`) of a gated sum.
    /// It names the sum in the emitted module (`Status.Done`), so it is the
    /// conflict; the error says so, since matching the same variant is legal.
    fn bare_variant(&mut self, id: &Ident) {
        let Some(sum) = self.variants.get(&id.name) else {
            return;
        };
        if let Some(report) = self.variant_report {
            self.errors.push(report(id, sum));
            return;
        }
        let Some(s) = self.locals.and_then(|l| l.get(sum)) else {
            return;
        };
        self.errors.push(
            CompileError::new(
                "bynk.uses.name_conflict",
                id.span,
                format!(
                    "`{}` constructs a variant of `{sum}` from `{}`, which this unit's {} `{sum}` hides",
                    id.name, s.unit, s.local
                ),
            )
            .with_label(s.local_span, format!("{} declared here", s.local))
            .with_note(format!(
                "constructing a variant bare still names its type (`{sum}.{}`); match on it instead, or rename one of the two",
                id.name
            )),
        );
    }
    fn type_ref(&mut self, r: &TypeRef) {
        match r {
            TypeRef::Named(id) => self.name(id),
            TypeRef::App { name, args, .. } => {
                self.name(name);
                for a in args {
                    self.type_ref(a);
                }
            }
            TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
                self.type_ref(a);
                self.type_ref(b);
            }
            TypeRef::Option(t, _)
            | TypeRef::Effect(t, _)
            | TypeRef::List(t, _)
            | TypeRef::Set(t, _)
            | TypeRef::Query(t, _)
            | TypeRef::Stream(t, _)
            | TypeRef::Connection(t, _)
            | TypeRef::History(t, _) => self.type_ref(t),
            TypeRef::HttpResult(t, e, _) => {
                self.type_ref(t);
                if let Some(e) = e {
                    self.type_ref(e);
                }
            }
            TypeRef::Fn(params, ret, _) => {
                for p in params {
                    self.type_ref(p);
                }
                self.type_ref(ret);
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
    fn type_decl(&mut self, t: &TypeDecl) {
        match &t.body {
            TypeBody::Record(r) => {
                for f in &r.fields {
                    self.type_ref(&f.type_ref);
                    // Review of #1813: an `event` field default.
                    if let Some(init) = &f.init {
                        self.expr(init);
                    }
                }
            }
            TypeBody::Sum(s) => {
                for v in &s.variants {
                    for p in &v.payload {
                        self.type_ref(&p.type_ref);
                    }
                }
            }
            TypeBody::RefinedCollection { shape, .. } => self.type_ref(shape),
            TypeBody::Refined { .. } | TypeBody::Opaque { .. } => {}
        }
    }
    fn signature(&mut self, params: &[Param], ret: &TypeRef) {
        for p in params {
            self.type_ref(&p.type_ref);
        }
        self.type_ref(ret);
    }
    fn pattern(&mut self, p: &Pattern) {
        match p {
            Pattern::Variant {
                type_name,
                variant,
                bindings,
                ..
            } => {
                if let Some(tn) = type_name {
                    self.name(tn);
                } else if self.variant_report.is_some() {
                    self.bare_variant(variant);
                } else if bindings.is_empty() {
                    // A bare, payload-less pattern may name a refined type
                    // rather than a variant: `s is Repo` tests a refinement.
                    self.name(variant);
                }
                for b in bindings {
                    match &b.kind {
                        PatternBindingKind::Positional { pattern }
                        | PatternBindingKind::Named { pattern, .. } => self.pattern(pattern),
                    }
                }
            }
            Pattern::Record {
                type_name, fields, ..
            } => {
                self.name(type_name);
                for (_, sub) in fields {
                    if let Some(sub) = sub {
                        self.pattern(sub);
                    }
                }
            }
            Pattern::List { elems, .. } => {
                for e in elems {
                    self.pattern(e);
                }
            }
            Pattern::Refined { inner, .. } | Pattern::As { inner, .. } => self.pattern(inner),
            Pattern::Or(alts, _) => {
                for a in alts {
                    self.pattern(a);
                }
            }
            Pattern::Wildcard(_)
            | Pattern::Binding(_)
            | Pattern::Literal { .. }
            | Pattern::Range(_) => {}
        }
    }
    fn block(&mut self, b: &Block) {
        for s in &b.statements {
            if let Statement::Let(l) | Statement::EffectLet(l) = s
                && let Some(t) = &l.type_annot
            {
                self.type_ref(t);
            }
        }
        let outer = self.actor_names.clone();
        // `expr_children` of a block expression is exactly its statements'
        // expressions and its tail.
        for e in &b.statements {
            let mut exprs = Vec::new();
            statement_exprs(e, &mut exprs);
            for x in exprs {
                self.expr(x);
            }
            if let Statement::Let(l) | Statement::EffectLet(l) = e {
                if self.is_bound_actor(&l.value) {
                    self.actor_names.insert(l.name.name.clone());
                } else {
                    self.actor_names.remove(&l.name.name);
                }
            }
        }
        self.expr(&b.tail);
        self.actor_names = outer;
    }
    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Block(b) => return self.block(b),
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => {
                self.expr(cond);
                self.block(then_block);
                return self.block(else_block);
            }
            ExprKind::Match { discriminant, arms } => {
                self.expr(discriminant);
                arms.iter()
                    .for_each(|arm| self.match_arm(discriminant, arm));
                return;
            }
            ExprKind::Is { value, pattern } => self.pattern_of(value, pattern),
            ExprKind::RecordConstruction { type_name, .. } => self.name(type_name),
            ExprKind::RecordSpread {
                type_name: Some(tn),
                ..
            } => self.name(tn),
            ExprKind::FieldAccess { receiver, field } => {
                if let ExprKind::Ident(id) = &receiver.kind
                    && !self.local_receiver(id, None, Some(field))
                {
                    self.name(id);
                }
            }
            ExprKind::MethodCall {
                receiver,
                method,
                type_args,
                ..
            } => {
                if let ExprKind::Ident(id) = &receiver.kind
                    && self.declared_here.contains(&id.name)
                {
                    self.receivers.insert((id.span.start, id.span.end));
                }
                // #3147: `D1.peek(…)` is a case-only built-in, not a use of the
                // `D1` capability, so it needs no `consumes bynk.cloudflare`.
                if let ExprKind::Ident(id) = &receiver.kind
                    && !(id.name == "D1" && (method.name == "peek" || method.name == "seed"))
                    && !self.local_receiver(id, Some(method), None)
                {
                    self.name(id);
                }
                self.unit_call(receiver);
                for t in type_args {
                    self.type_ref(t);
                }
            }
            ExprKind::Call {
                name, type_args, ..
            } => {
                self.bare_variant(name);
                for t in type_args {
                    self.type_ref(t);
                }
            }
            ExprKind::Ident(id) if !self.receivers.contains(&(id.span.start, id.span.end)) => {
                self.bare_variant(id)
            }
            ExprKind::Val { type_ref, .. } => self.type_ref(type_ref),
            ExprKind::Lambda(l) => {
                for p in &l.params {
                    if let Some(t) = &p.type_ref {
                        self.type_ref(t);
                    }
                }
                let outer = self.actor_names.clone();
                for p in &l.params {
                    self.actor_names.remove(&p.name.name);
                }
                expr_children(e).into_iter().for_each(|c| self.expr(c));
                self.actor_names = outer;
                return;
            }
            _ => {}
        }
        for c in expr_children(e) {
            self.expr(c);
        }
    }
}

/// #1807: the naming gate for *hidden* types. A hidden type is one this unit's
/// composed table carries only because an imported declaration reaches it
/// (`crate::project_model::close_reachable_types`): resolvable here, never
/// nameable, since `uses` is one level (ADR 0278). Every place the unit's
/// source writes a type name is walked: type references in declarations,
/// signatures, `let` annotations, lambda parameters and type arguments; a
/// record, constructor or spread's type; a type used as a receiver
/// (`Repo.of(…)`, `Status.Pending`); a method declared on a type; a
/// pattern's qualifier; and a refinement test (`s is Repo`). Bodies are
/// walked, and so are an agent's invariants, transitions and `store`
/// initialisers, and an `event` field's default. A hidden name in any of them is
/// `bynk.resolve.unknown_type`, the error the name gave before the closure
/// existed, with a note naming the commons to `uses`.
///
/// A bare variant (`Pending`) is a value, not a type name, so it is not gated:
/// like a literal admitted as a hidden refined type, it is typed by the
/// position it fills. (A context still cannot construct one: the rebrand
/// construction check covers a hidden commons sum like a `uses`d one.)
pub fn check_hidden_type_names(
    items: &[CommonsItem],
    hidden: &std::collections::BTreeMap<String, String>,
) -> Vec<CompileError> {
    let report = |id: &Ident, owner: &str| {
        hidden_type_error(
            id,
            format!(
                "`{}` reaches this unit only through an imported declaration. It is \
                 declared in `{owner}`, which this unit does not `uses`; add `uses \
                 {owner}` to name it",
                id.name
            ),
        )
    };
    let mut g = Gate {
        hidden,
        report: &report,
        variants: Default::default(),
        declared_here: Default::default(),
        receivers: Default::default(),
        variant_report: None,
        locals: None,
        caps: false,
        units: None,
        actors: Vec::new(),
        actor_names: Default::default(),
        errors: Vec::new(),
    };
    gate_items(&mut g, items);
    g.errors
}

/// Typed HTML (#3927, §14): every `bynk.html` type the project's policy blocks,
/// written as a type in `items`, is `bynk.stability.experimental`. A type
/// reaches no item path through a call, so the call-site check
/// (`refuse_experimental_import`) never sees it; this walks the written types
/// with the same machinery as a hidden type's. `gated` maps each blocked name
/// to its item path.
pub fn check_gated_type_names(
    items: &[CommonsItem],
    gated: &std::collections::BTreeMap<String, String>,
    policy: &crate::stability::StabilityPolicy,
) -> Vec<CompileError> {
    let report = |id: &Ident, path: &str| {
        policy
            .check(path, id.span)
            .unwrap_or_else(|| hidden_type_error(id, String::new()))
    };
    let mut g = Gate {
        hidden: gated,
        report: &report,
        variants: Default::default(),
        declared_here: Default::default(),
        receivers: Default::default(),
        variant_report: None,
        locals: None,
        caps: false,
        units: None,
        actors: Vec::new(),
        actor_names: Default::default(),
        errors: Vec::new(),
    };
    gate_items(&mut g, items);
    g.errors
}

/// `bynk.resolve.unknown_type` for a hidden type written at `id`. Not
/// `unknown_type_error`: its note lists what is in scope, which a hidden
/// type, reached but unnameable, is not.
fn hidden_type_error(id: &Ident, note: String) -> CompileError {
    CompileError::new(
        "bynk.resolve.unknown_type",
        id.span,
        format!("unknown type `{}`", id.name),
    )
    .with_note(note)
}

/// #3536: where a file's `consumes` clauses stand, for
/// [`check_unselected_type_names`]: what the unit consumes, what this file's own
/// clauses list, and where a clause the file lacks would go.
pub struct FileConsumes<'a> {
    /// The units the unit consumes, in any of its files.
    pub consumed: &'a std::collections::BTreeSet<String>,
    /// The unit's aliases (`consumes U { T as V }`), by alias, in any file.
    pub aliases: &'a HashMap<String, crate::symbols::ConsumedTypeAlias>,
    /// This file's own `consumes` clauses.
    pub clauses: &'a [ConsumesDecl],
    /// Where a new `consumes` line is inserted when this file has no clause for
    /// the owner (offset, and the line break that precedes it): after its last
    /// `uses` or `consumes`, else after its header. `None` when the form has no
    /// safe place (a braced header).
    pub insert_at: Option<(usize, String)>,
    /// #4996: `Some(braced)` for a test suite file, where a `consumes` goes after the `suite`
    /// header (inside the braces of a braced suite), not as the file's first line.
    pub suite_braced: Option<bool>,
}

impl FileConsumes<'_> {
    /// Where the note says a missing `consumes` is added: this file, and in a suite file, where
    /// in it.
    fn place(&self) -> &'static str {
        match self.suite_braced {
            None => "this file",
            Some(false) => "this file, after the `suite` header",
            Some(true) => "this file, inside the braces after the `suite` header",
        }
    }

    /// Whether this file's own clauses bring `name` in from `owner`: a bare
    /// `consumes owner`, or a braced list naming it (under its alias, if any).
    fn lists(&self, owner: &str, name: &str) -> bool {
        self.clauses
            .iter()
            .filter(|c| c.target.joined() == owner)
            .any(|c| match &c.selected {
                None => true,
                Some(items) => items
                    .iter()
                    .any(|i| i.alias.as_ref().unwrap_or(&i.name).name == name),
            })
    }

    /// #5308: whether a clause for a unit other than `owner` already selects something that
    /// binds `name` in this file (a `consumes bynk { Refusal }`), so selecting `owner`'s `name`
    /// too would be a `name_conflict`.
    fn bound_by_another_unit(&self, owner: &str, name: &str) -> bool {
        self.clauses
            .iter()
            .filter(|c| c.target.joined() != owner)
            .filter_map(|c| c.selected.as_ref())
            .flatten()
            .any(|i| i.alias.as_ref().unwrap_or(&i.name).name == name)
    }

    /// How `name` is written in a list: `Original as Alias` for a renamed export.
    fn item(&self, owner: &str, name: &str) -> String {
        match self.aliases.get(name) {
            Some(a) if a.target == owner => format!("{} as {name}", a.original),
            _ => name.to_string(),
        }
    }
}

/// #3536: where a `consumes` line a file lacks is inserted, with the line break
/// (and indent) that precedes it. After the file's last `uses` or `consumes`
/// clause (the parser wants them ahead of every declaration); else after its
/// header, which is the text up to `header_end`, then the `{` of a braced file.
/// `None` when a braced file's `{` is not where it should be.
pub fn new_consumes_position(
    source: &str,
    last_clause_end: Option<usize>,
    header_end: usize,
    braced: bool,
) -> Option<(usize, String)> {
    if let Some(end) = last_clause_end {
        let lead = if braced {
            indent_after(source, end)
        } else {
            String::new()
        };
        return Some((past_trailing_comment(source, end), format!("\n{lead}")));
    }
    if !braced {
        let at = past_trailing_comment(source, header_end);
        return Some((at, "\n\n".to_string()));
    }
    let rest = source.get(header_end..)?;
    let open = header_end + (rest.len() - rest.trim_start().len());
    source[open..].starts_with('{').then_some(())?;
    let lead = indent_after(source, open + 1);
    Some((past_trailing_comment(source, open + 1), format!("\n{lead}")))
}

/// `at`, or the end of its line when all that follows `at` on the line is a
/// comment, so a line inserted here leaves the comment on the line it was
/// written on instead of taking it over.
fn past_trailing_comment(source: &str, at: usize) -> usize {
    let Some(rest) = source.get(at..) else {
        return at;
    };
    let line = rest.split('\n').next().unwrap_or("");
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("--") {
        at + line.trim_end_matches('\r').len()
    } else {
        at
    }
}

/// The indent of the first non-blank line after `at`, or two spaces.
fn indent_after(source: &str, at: usize) -> String {
    source
        .get(at..)
        .and_then(|rest| rest.split('\n').skip(1).find(|l| !l.trim().is_empty()))
        .map_or("  ", |l| &l[..l.len() - l.trim_start().len()])
        .to_string()
}

/// #3536: `bynk.consumes.type_not_selected`, for each place a file's source
/// writes the name of a type (or a bare variant of a sum) that a unit it
/// consumes exports and that **this file's own** `consumes` does not bring in:
/// either it lists other names, or only another file of the unit consumes the
/// unit. Imports are per file, so naming anything else
/// is an error, and carries a fix that edits this file's `consumes`:
/// extend the clause it has, or add one.
pub fn check_unselected_type_names(
    items: &[CommonsItem],
    resolved: &ResolvedCommons,
    file: &FileConsumes<'_>,
) -> Vec<CompileError> {
    let owners = resolved
        .imported_from
        .iter()
        .filter(|(_, owner)| file.consumed.contains(*owner))
        .map(|(n, o)| (n.clone(), o.clone()))
        .collect();
    let declared_here: std::collections::HashSet<String> = items
        .iter()
        .filter_map(|i| match i {
            CommonsItem::Capability(c) => Some(c.name.name.clone()),
            CommonsItem::Fn(f) => Some(f.name.ident().name.clone()),
            CommonsItem::Agent(a) => Some(a.name.name.clone()),
            _ => None,
        })
        .collect();
    unselected_gate(
        Names::Types,
        &owners,
        &resolved.types,
        file,
        &declared_here,
        |g| gate_items(g, items),
    )
}

/// #3536: `bynk.consumes.capability_not_selected`, the same rule for the
/// capabilities a braced `consumes U { Cap }` flattens into the unit's namespace:
/// naming one (a `given` clause, a call, `provides`, a derived capability's
/// base) in a file whose own `consumes` does not list it. `flattened` is the
/// unit's capabilities, each with its owner.
pub fn check_unselected_capabilities(
    items: &[CommonsItem],
    flattened: &HashMap<String, String>,
    file: &FileConsumes<'_>,
) -> Vec<CompileError> {
    let owners = flattened
        .iter()
        .map(|(n, o)| (n.clone(), o.clone()))
        .collect();
    unselected_gate(
        Names::Capabilities,
        &owners,
        &HashMap::new(),
        file,
        &Default::default(),
        |g| gate_items(g, items),
    )
}

/// #3536: [`check_unselected_capabilities`] for a unit suite, whose `stub`
/// clauses and cases name its target's flattened capabilities.
pub fn check_unselected_capabilities_in_suite(
    suite: &SuiteDecl,
    owners: &std::collections::BTreeMap<String, String>,
    file: &FileConsumes<'_>,
) -> Vec<CompileError> {
    unselected_gate(
        Names::Capabilities,
        owners,
        &HashMap::new(),
        file,
        &Default::default(),
        |g| gate_suite(g, suite, false),
    )
}

/// The dotted path an expression of identifiers and field accesses writes
/// (`pay`, `shop.pay`), or `None` for anything else.
fn qualified_path(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Ident(id) => Some(id.name.clone()),
        ExprKind::FieldAccess { receiver, field } => {
            Some(format!("{}.{}", qualified_path(receiver)?, field.name))
        }
        _ => None,
    }
}

/// #3536: `bynk.consumes.unit_not_consumed`, the same rule for a cross-context
/// call (`pay.charge(…)`): the file that writes it must itself `consumes` the
/// unit, in any form. `prefixes` maps each prefix a call may write (the unit's
/// name, or the alias of a `consumes U as A`) to the unit. The fix adds
/// `consumes U` to this file.
pub fn check_unconsumed_unit_calls(
    items: &[CommonsItem],
    prefixes: &std::collections::BTreeMap<String, String>,
    file: &FileConsumes<'_>,
) -> Vec<CompileError> {
    unit_gate(prefixes, file, |g| gate_items(g, items))
}

/// [`check_unconsumed_unit_calls`] for a unit suite.
pub fn check_unconsumed_unit_calls_in_suite(
    suite: &SuiteDecl,
    prefixes: &std::collections::BTreeMap<String, String>,
    file: &FileConsumes<'_>,
) -> Vec<CompileError> {
    unit_gate(prefixes, file, |g| gate_suite(g, suite, false))
}

fn unit_gate(
    prefixes: &std::collections::BTreeMap<String, String>,
    file: &FileConsumes<'_>,
    walk: impl FnOnce(&mut Gate<'_>),
) -> Vec<CompileError> {
    let missing: std::collections::BTreeMap<String, String> = prefixes
        .iter()
        .filter(|(_, unit)| !file.clauses.iter().any(|c| c.target.joined() == **unit))
        .map(|(p, u)| (p.clone(), u.clone()))
        .collect();
    let report = |id: &Ident, unit: &str| {
        let mut e = CompileError::new(
            "bynk.consumes.unit_not_consumed",
            id.span,
            format!("`{}` is not in scope: this file does not `consumes {unit}`", id.name),
        )
        .with_note(format!(
            "imports are per file: a call to another unit's service is in scope in a file that itself `consumes` it. Add `consumes {unit}` to {}.",
            file.place()
        ));
        if let Some((offset, separator)) = &file.insert_at {
            let at = Span::new_in(id.span.file, *offset, *offset);
            e = e.with_suggestion(
                format!("add `consumes {unit}` to this file"),
                vec![(at, format!("{separator}consumes {unit}"))],
                Applicability::MachineApplicable,
            );
        }
        e
    };
    let mut g = Gate {
        hidden: &std::collections::BTreeMap::new(),
        report: &report,
        variants: Default::default(),
        declared_here: Default::default(),
        receivers: Default::default(),
        variant_report: None,
        locals: None,
        caps: false,
        units: Some(&missing),
        actors: Vec::new(),
        actor_names: Default::default(),
        errors: Vec::new(),
    };
    walk(&mut g);
    g.errors
}

/// What a per-file gate is about.
#[derive(Clone, Copy)]
enum Names {
    Types,
    Capabilities,
}

/// #3536: [`check_unselected_type_names`] for a unit suite. `owners` maps each
/// type a unit the suite's target consumes exports, except those the target or
/// the suite declares itself, to that unit; `types` is the suite's view.
pub fn check_unselected_type_names_in_suite(
    suite: &SuiteDecl,
    owners: &std::collections::BTreeMap<String, String>,
    types: &HashMap<String, Arc<TypeDecl>>,
    file: &FileConsumes<'_>,
) -> Vec<CompileError> {
    unselected_gate(
        Names::Types,
        owners,
        types,
        file,
        &Default::default(),
        |g| gate_suite(g, suite, true),
    )
}

/// The gate both walk through: every name in `owners` this file's own clauses
/// do not bring in is warned on where `walk` meets it, along with the bare
/// variants of its sums.
fn unselected_gate(
    names: Names,
    owners: &std::collections::BTreeMap<String, String>,
    types: &HashMap<String, Arc<TypeDecl>>,
    file: &FileConsumes<'_>,
    declared_here: &std::collections::HashSet<String>,
    walk: impl FnOnce(&mut Gate<'_>),
) -> Vec<CompileError> {
    let mut gated = std::collections::BTreeMap::new();
    let mut variants = std::collections::BTreeMap::new();
    for (name, owner) in owners.iter().filter(|(n, o)| !file.lists(o, n)) {
        gated.insert(name.clone(), owner.clone());
        if let Some(TypeBody::Sum(sum)) = types.get(name).map(|t| &t.body) {
            variants.extend(
                sum.variants
                    .iter()
                    .map(|v| (v.name.name.clone(), name.clone())),
            );
        }
    }
    // A variant another sum in scope declares is that sum's, not this one's.
    variants.retain(|v, sum| {
        !types.iter().any(|(n, t)| {
            n != sum
                && !gated.contains_key(n)
                && matches!(&t.body, TypeBody::Sum(s) if s.variants.iter().any(|x| x.name.name == *v))
        })
    });
    // Each report's name this file must list and its owner, by the byte range it
    // is reported at (one file's, so the range identifies the site).
    let hits = std::cell::RefCell::new(std::collections::BTreeMap::<
        (usize, usize),
        (String, String, bool),
    >::new());
    let report_name = |id: &Ident, name: &str, owner: &str| {
        let why = if file.clauses.iter().any(|c| c.target.joined() == owner) {
            format!("this file's `consumes {owner}` does not list it")
        } else {
            format!("this file does not `consumes {owner}`")
        };
        let message = if matches!(names, Names::Capabilities) {
            format!("capability `{name}` is not in scope: {why}")
        } else if id.name == name {
            format!("`{name}` is not in scope: {why}")
        } else {
            format!(
                "`{}` is a variant of `{name}`, which is not in scope: {why}",
                id.name
            )
        };
        hits.borrow_mut().insert(
            (id.span.start, id.span.end),
            (name.to_string(), owner.to_string(), id.name != name),
        );
        let code = match names {
            Names::Types => "bynk.consumes.type_not_selected",
            Names::Capabilities => "bynk.consumes.capability_not_selected",
        };
        CompileError::new(code, id.span, message).with_note(format!(
            "imports are per file: a name from another unit is in scope in a file that itself `consumes` it, and in a braced list only if it is listed. Add `{name}` to this file's `consumes {owner} {{ … }}`."
        ))
    };
    let report = |id: &Ident, owner: &str| report_name(id, &id.name, owner);
    let variant_report = |id: &Ident, sum: &str| report_name(id, sum, &owners[sum]);
    let mut g = Gate {
        hidden: &gated,
        report: &report,
        variants,
        declared_here: declared_here.clone(),
        receivers: Default::default(),
        variant_report: Some(&variant_report),
        locals: None,
        caps: matches!(names, Names::Capabilities),
        units: None,
        actors: Vec::new(),
        actor_names: Default::default(),
        errors: Vec::new(),
    };
    walk(&mut g);
    let errors = std::mem::take(&mut g.errors);
    // The names the file can already see, which an alias may not take (#5308).
    let mut taken: std::collections::BTreeSet<String> = types.keys().cloned().collect();
    taken.extend(owners.keys().cloned());
    taken.extend(file.aliases.keys().cloned());
    taken.extend(
        file.clauses
            .iter()
            .filter_map(|c| c.selected.as_ref())
            .flatten()
            .map(|i| i.alias.as_ref().unwrap_or(&i.name).name.clone()),
    );
    attach_consumes_fixes(errors, &hits.into_inner(), file, taken)
}

/// #3536: give each [`check_unselected_type_names`] error a fix that edits the
/// file it is in. A file with a braced clause for the owner gains `, Name` in
/// it; one with none gains a line listing **every** name it needs from that
/// owner, so the errors share one edit and the batch applies it once.
fn attach_consumes_fixes(
    errors: Vec<CompileError>,
    hits: &std::collections::BTreeMap<(usize, usize), (String, String, bool)>,
    file: &FileConsumes<'_>,
    mut taken: std::collections::BTreeSet<String>,
) -> Vec<CompileError> {
    let mut needed: std::collections::BTreeMap<&str, std::collections::BTreeSet<&str>> =
        Default::default();
    for (name, owner, _) in hits.values() {
        needed.entry(owner).or_default().insert(name);
    }
    let applicable = bynk_syntax::error::Applicability::MachineApplicable;
    // #5308: a name this file's `consumes` of another unit already binds cannot be selected
    // from `owner` as it is (`name_conflict`). The fix selects it under an alias
    // (`{Owner}{Name}`) and rewrites each use of it. That is offered only when every use is the
    // plain name (a bare variant cannot be rewritten) and the alias is itself free: `Some(alias)`
    // is the plan for a clashing pair, `None` means no fix is offered for it.
    let mut plan: std::collections::BTreeMap<(&str, &str), Option<String>> = Default::default();
    for (owner, names) in &needed {
        for name in names {
            if !file.bound_by_another_unit(owner, name) {
                continue;
            }
            let plain = hits
                .values()
                .all(|(n, o, variant)| n != name || o != owner || !variant);
            let last = owner.rsplit('.').next().unwrap_or(owner);
            let mut chars = last.chars();
            let head: String = chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default();
            let alias = format!("{head}{name}");
            let chosen = (plain && !head.is_empty() && !taken.contains(&alias)).then_some(alias);
            if let Some(alias) = &chosen {
                taken.insert(alias.clone());
            }
            plan.insert((owner, name), chosen);
        }
    }
    let item_of = |name: &str, owner: &str| match plan.get(&(owner, name)) {
        Some(Some(alias)) => {
            let original = match file.aliases.get(name) {
                Some(a) if a.target == owner => a.original.as_str(),
                _ => name,
            };
            format!("{original} as {alias}")
        }
        _ => file.item(owner, name),
    };
    errors
        .into_iter()
        .map(|e| {
            let Some((name, owner, _)) = hits.get(&(e.span.start, e.span.end)) else {
                return e;
            };
            let own = || file.clauses.iter().filter(|c| c.target.joined() == *owner);
            let extend = own().find_map(|c| c.selected.as_ref()?.last());
            // The names this edit selects: one when it extends a clause, else all the file needs.
            let selected: Vec<&str> = if extend.is_some() {
                vec![name.as_str()]
            } else {
                needed[owner.as_str()].iter().copied().collect()
            };
            if selected
                .iter()
                .any(|n| matches!(plan.get(&(owner.as_str(), *n)), Some(None)))
            {
                return e;
            }
            let (message, mut edits) = if let Some(last) = extend {
                let end = last
                    .alias
                    .as_ref()
                    .map_or(last.name.span.end, |a| a.span.end);
                let at = Span::new_in(e.span.file, end, end);
                (
                    format!("add `{name}` to this file's `consumes {owner}`"),
                    vec![(at, format!(", {}", item_of(name, owner)))],
                )
            } else {
                let Some((offset, separator)) = &file.insert_at else {
                    return e;
                };
                let list = selected
                    .iter()
                    .map(|n| item_of(n, owner))
                    .collect::<Vec<_>>()
                    .join(", ");
                let at = Span::new_in(e.span.file, *offset, *offset);
                (
                    format!("add `consumes {owner} {{ {list} }}` to this file"),
                    vec![(at, format!("{separator}consumes {owner} {{ {list} }}"))],
                )
            };
            // A name selected under an alias has each of its uses rewritten to the alias.
            let mut message = message;
            for n in &selected {
                let Some(Some(alias)) = plan.get(&(owner.as_str(), *n)) else {
                    continue;
                };
                message.push_str(&format!(
                    ", as `{alias}` (a `{n}` is already in scope from another unit)"
                ));
                edits.extend(
                    hits.iter()
                        .filter(|(_, (hn, ho, _))| hn == n && ho == owner)
                        .map(|(r, _)| (Span::new_in(e.span.file, r.0, r.1), alias.clone())),
                );
            }
            e.with_suggestion(message, edits, applicable)
        })
        .collect()
}

/// #1927: the naming gate for a `uses`-imported type the unit hides behind
/// its own declaration of another kind (a function, asset, service, agent or
/// provider: `crate::project_model::shadowed_imports`). The type stays in the
/// unit's table, so an imported declaration that uses it still checks, and a
/// value of it still flows through the unit's code. But the emitted module
/// binds the name to the local declaration, so the unit may not write it: every
/// position [`check_hidden_type_names`] gates is `bynk.uses.name_conflict`
/// here, and so is constructing one of the sum's variants bare (`Done`), which
/// emits the type's name too. Matching a variant does not.
pub fn check_shadowed_type_names(
    items: &[CommonsItem],
    shadowed: &HashMap<String, ShadowedImport>,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> Vec<CompileError> {
    let (gated, variants) = shadowed_type_gate(shadowed, types);
    let report = |id: &Ident, _owner: &str| {
        let s = &shadowed[&id.name];
        shadowed_import_error(&id.name, id.span, s)
    };
    let mut g = Gate {
        hidden: &gated,
        report: &report,
        variants,
        declared_here: Default::default(),
        receivers: Default::default(),
        variant_report: None,
        locals: Some(shadowed),
        caps: false,
        units: None,
        actors: Vec::new(),
        actor_names: Default::default(),
        errors: Vec::new(),
    };
    gate_items(&mut g, items);
    g.errors
}

/// #1927: the shadowed imported types, by name with their owning unit, and
/// each bare variant of a shadowed sum, with the sum's name.
fn shadowed_type_gate(
    shadowed: &HashMap<String, ShadowedImport>,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> (
    std::collections::BTreeMap<String, String>,
    std::collections::BTreeMap<String, String>,
) {
    let mut gated = std::collections::BTreeMap::new();
    let mut variants = std::collections::BTreeMap::new();
    for (name, s) in shadowed.iter().filter(|(_, s)| s.imported == "type") {
        gated.insert(name.clone(), s.unit.clone());
        // #4045: an ambiguous type's variants are not gated; only its name is.
        if s.ambiguous.is_empty()
            && let Some(TypeBody::Sum(sum)) = types.get(name).map(|t| &t.body)
        {
            for v in &sum.variants {
                variants.insert(v.name.name.clone(), name.clone());
            }
        }
    }
    (gated, variants)
}

/// Walk every item of a unit through `g`.
fn gate_items(g: &mut Gate<'_>, items: &[CommonsItem]) {
    if g.hidden.is_empty() && g.units.is_none() {
        return;
    }
    for item in items {
        match item {
            CommonsItem::Type(t) => g.type_decl(t),
            CommonsItem::Event(e) => g.type_decl(&e.as_type_decl()),
            CommonsItem::Fn(f) => {
                if let FnName::Method { type_name, .. } = &f.name {
                    g.name(type_name);
                }
                g.givens(&f.given);
                g.signature(&f.params, &f.return_type);
                g.block(&f.body);
            }
            CommonsItem::Capability(c) => {
                if let Some(d) = &c.derived {
                    g.capability(&d.base);
                }
                for op in &c.ops {
                    g.signature(&op.params, &op.return_type);
                }
            }
            CommonsItem::Provider(p) => {
                g.capability(&p.capability);
                g.givens(&p.given);
                for op in &p.ops {
                    g.signature(&op.params, &op.return_type);
                    g.block(&op.body);
                }
            }
            CommonsItem::Service(s) => {
                match &s.protocol {
                    ServiceProtocol::WebSocket { in_type, out_type } => {
                        g.type_ref(in_type);
                        g.type_ref(out_type);
                    }
                    ServiceProtocol::Events { event_type, .. } => g.type_ref(event_type),
                    ServiceProtocol::Call
                    | ServiceProtocol::Http
                    | ServiceProtocol::Cron
                    | ServiceProtocol::Queue { .. }
                    | ServiceProtocol::Email { .. }
                    | ServiceProtocol::Tail => {}
                }
                g.givens(&s.default_given);
                for h in &s.handlers {
                    g.givens(&h.given);
                    g.signature(&h.params, &h.return_type);
                    g.handler_body(h);
                }
            }
            CommonsItem::Agent(a) => {
                g.type_ref(&a.key_type);
                for f in &a.store_fields {
                    for arg in &f.kind.args {
                        g.type_ref(arg);
                    }
                    if let Some(init) = &f.init {
                        g.expr(init);
                    }
                }
                for h in &a.handlers {
                    g.givens(&h.given);
                    g.signature(&h.params, &h.return_type);
                    g.handler_body(h);
                }
                for inv in &a.invariants {
                    g.expr(&inv.predicate);
                }
                for t in &a.transitions {
                    g.expr(&t.predicate);
                }
            }
            CommonsItem::Actor(a) => {
                if let Some(id) = &a.identity {
                    g.type_ref(id);
                }
            }
            CommonsItem::Messages(_) | CommonsItem::Asset(_) | CommonsItem::Embed(_) => {}
            CommonsItem::Const(c) => {
                g.type_ref(&c.ty);
                g.expr(&c.init);
            }
        }
    }
}

/// #1814: the naming gate for a test suite's view. A suite resolves names in
/// its target's privileged view (a unit suite) or its harness table (a
/// `system` suite), each closed over the types its imported declarations reach
/// (`crate::project_model::close_view_types`). A hidden type is resolvable
/// there, so a case can build and read a reached field, but a suite may no
/// more name it than its target may. Walks every `stub` clause's argument
/// patterns and values, every case body, and every property's `for all`
/// bindings, `where` filter and predicate, as [`check_hidden_type_names`]
/// walks a unit's items. `target` is the unit whose `uses` would admit a
/// hidden name: the target of a unit suite, or the suite itself (`None`) for a
/// `system` suite, which declares its own `uses`.
pub fn check_hidden_type_names_in_suite(
    suite: &SuiteDecl,
    target: Option<&str>,
    hidden: &std::collections::BTreeMap<String, String>,
) -> Vec<CompileError> {
    let report = |id: &Ident, owner: &str| {
        let name = &id.name;
        hidden_type_error(
            id,
            match target {
                Some(target) => format!(
                    "`{name}` reaches this suite only through an imported declaration. It is \
                     declared in `{owner}`, which `{target}` does not `uses`; add `uses {owner}` \
                     to `{target}` to name it"
                ),
                None => format!(
                    "`{name}` reaches this suite only through an imported declaration. It is \
                     declared in `{owner}`, which this suite does not `uses`; add `uses {owner}` \
                     to name it"
                ),
            },
        )
    };
    let mut g = Gate {
        hidden,
        report: &report,
        variants: Default::default(),
        declared_here: Default::default(),
        receivers: Default::default(),
        variant_report: None,
        locals: None,
        caps: false,
        units: None,
        actors: Vec::new(),
        actor_names: Default::default(),
        errors: Vec::new(),
    };
    gate_suite(&mut g, suite, false);
    g.errors
}

/// #1927: [`check_shadowed_type_names`] for a unit suite: a case may no more
/// write a type its target hides than the target may.
pub fn check_shadowed_type_names_in_suite(
    suite: &SuiteDecl,
    shadowed: &HashMap<String, ShadowedImport>,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> Vec<CompileError> {
    let (gated, variants) = shadowed_type_gate(shadowed, types);
    let report =
        |id: &Ident, _owner: &str| shadowed_import_error(&id.name, id.span, &shadowed[&id.name]);
    let mut g = Gate {
        hidden: &gated,
        report: &report,
        variants,
        declared_here: Default::default(),
        receivers: Default::default(),
        variant_report: None,
        locals: Some(shadowed),
        caps: false,
        units: None,
        actors: Vec::new(),
        actor_names: Default::default(),
        errors: Vec::new(),
    };
    gate_suite(&mut g, suite, false);
    g.errors
}

/// Walk every stub, case and property of `suite` through `g`. `skip_refused_cases` is set only by
/// the unselected-*type* gate (#5264): every other gate still walks a case already refused for its tier.
fn gate_suite(g: &mut Gate<'_>, suite: &SuiteDecl, skip_refused_cases: bool) {
    if g.hidden.is_empty() && g.units.is_none() {
        return;
    }
    let stub = |g: &mut Gate<'_>, s: &StubClause| {
        g.capability(&s.capability);
        for a in &s.args {
            if let ArgPattern::Value(e) = a {
                g.expr(e);
            }
        }
        match &s.rhs {
            StubRhs::Returns(e) => g.expr(e),
            StubRhs::ReturnsEach(outcomes, _) => {
                for o in outcomes {
                    if let SeqOutcome::Value(e) = o {
                        g.expr(e);
                    }
                }
            }
            StubRhs::Connects(steps, _) => {
                for s in steps {
                    if let ScriptStep::Read(e, _) | ScriptStep::Write(e, _) = s {
                        g.expr(e);
                    }
                }
            }
            StubRhs::Fails(_)
            | StubRhs::Never(_)
            | StubRhs::Rejected(..)
            | StubRhs::Faulted(_)
            | StubRhs::Unreachable(_) => {}
        }
        if let Some(a) = &s.after {
            g.expr(a);
        }
    };
    for s in &suite.stubs {
        stub(g, s);
    }
    // #2834: a suite helper may no more name a hidden type than a case may.
    for f in &suite.fns {
        for p in &f.params {
            g.type_ref(&p.type_ref);
        }
        g.type_ref(&f.return_type);
        g.block(&f.body);
    }
    for case in &suite.cases {
        for s in &case.stubs {
            stub(g, s);
        }
        // #5264: a case already refused for its tier writes its `expect`s as they would be at
        // `system` (`Rejected(…)`, `Handled(_)`); those variants are `HttpOutcome`'s, not the
        // `CallOutcome` the gate would tell it to consume, so the type gate does not walk its body.
        if !(skip_refused_cases && crate::test_suites::refused_for_tier(case, suite)) {
            g.block(&case.body);
        }
    }
    for prop in &suite.properties {
        for b in &prop.forall.bindings {
            g.type_ref(&b.type_ref);
        }
        if let Some(w) = &prop.forall.where_pred {
            g.expr(w);
        }
        g.block(&prop.forall.body);
    }
}

/// `bynk.resolve.opaque_record_construction`: an opaque type built with record-literal syntax.
/// Shared with the checker, which reports it for a handler body the resolver does not walk
/// (#4719).
pub(crate) fn opaque_record_construction_error(type_name: &Ident) -> CompileError {
    CompileError::new(
        "bynk.resolve.opaque_record_construction",
        type_name.span,
        format!(
            "opaque type `{}` cannot be constructed with record-literal syntax",
            type_name.name
        ),
    )
    // Finding #46: cross-file table lookup — see resolver.rs:1029.
    .with_note("type declared here")
    .with_note(
        "construct opaque values via `T.of(value)` (validated) or `T.unsafe(value)` (inside the defining commons)",
    )
}

/// `bynk.resolve.not_a_record_type`: a record literal of a type that is not a record. Shared
/// with the checker, as [`opaque_record_construction_error`] is (#4719).
pub(crate) fn not_a_record_type_error(type_name: &Ident) -> CompileError {
    CompileError::new(
        "bynk.resolve.not_a_record_type",
        type_name.span,
        format!(
            "`{}` is not a record type — only record types can be constructed with `{{ ... }}`",
            type_name.name
        ),
    )
    // Finding #46: cross-file table lookup — see resolver.rs:1029.
    .with_note("type declared here")
}

pub(crate) fn unknown_type_error(id: &Ident) -> CompileError {
    let err = CompileError::new(
        "bynk.resolve.unknown_type",
        id.span,
        format!("unknown type `{}`", id.name),
    )
    .with_note(
        "in scope are the base types (`Int`, `Float`, `String`, `Bool`, `Duration`, \
         `Instant`, `Bytes`), the built-in generics (`List`, `Map`, `Option`, `Result`, …), \
         `ValidationError`, and the types this unit declares or imports",
    );
    // #4181: a capability is not a type, and a commons stays pure by naming
    // none, so say that rather than leave the reader to guess.
    if crate::implicit_uses::is_bynk_capability(&id.name) {
        return err.with_note(format!(
            "`{}` is a capability, not a type: a context uses one with `consumes bynk {{ {} }}` and `given`; a commons declares and names none",
            id.name, id.name
        ));
    }
    err
}

/// v0.157 (ADR 0183): a generic type named without its `[…]` arguments.
fn bare_generic_type_error(id: &Ident, arity: usize) -> CompileError {
    CompileError::new(
        "bynk.generics.type_arg_count",
        id.span,
        format!(
            "generic type `{}` must be applied to {} type argument{} — write `{}[…]`",
            id.name,
            arity,
            if arity == 1 { "" } else { "s" },
            id.name
        ),
    )
    .with_note("a generic type is used only through a concrete instantiation")
}

/// #3958: report a bounded type applied to one of `type_params` that lacks a
/// bound the type declares.
fn check_applied_bounds_at(
    r: &TypeRef,
    type_params: &HashSet<String>,
    scope: &crate::checker::equality::EqScope,
    types: &HashMap<String, Arc<TypeDecl>>,
    errors: &mut Sinks,
) {
    for e in crate::checker::applied_bounds::applied_bound_errors(r, type_params, scope, types) {
        errors.push(e);
    }
}

/// Recursively check that every type reference resolves.
fn check_type_ref_resolves(
    r: &TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
    errors: &mut Sinks,
) {
    check_type_ref_resolves_in(r, types, &HashSet::new(), errors)
}

/// v0.20a: like [`check_type_ref_resolves`], with the enclosing function's
/// type parameters in scope — a `Named` reference matching one is a type
/// variable, not an unknown type.
///
/// #4394: the second argument of `HttpResult[T, E]` names what a `Streaming` body carries, which the
/// router can frame: a `String`, or the `SseEvent` record `bynk` exports. Anything else is
/// `bynk.types.streaming_element`. A name that does not resolve is already reported as unknown.
fn check_streaming_element(
    e: &TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
    type_params: &HashSet<String>,
    errors: &mut Sinks,
) {
    let allowed = match e {
        TypeRef::Base(bynk_syntax::ast::BaseType::String, _) => true,
        TypeRef::Named(id) if id.name == "SseEvent" => types
            .get("SseEvent")
            .is_some_and(|d| crate::context_checks::is_std_bynk_type("SseEvent", types, d)),
        TypeRef::Named(id) => !types.contains_key(&id.name) && !type_params.contains(&id.name),
        _ => false,
    };
    if !allowed {
        errors.push(CompileError::new(
            "bynk.types.streaming_element",
            e.span(),
            "the element of an `HttpResult` streaming body must be `String` or `SseEvent`, which the router can frame as server-sent events",
        ));
    }
}

fn check_type_ref_resolves_in(
    r: &TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
    type_params: &HashSet<String>,
    errors: &mut Sinks,
) {
    match r {
        TypeRef::Base(_, _) => {}
        // v0.20a: a function type's components must each resolve.
        TypeRef::Fn(params, ret, _) => {
            for p in params {
                check_type_ref_resolves_in(p, types, type_params, errors);
            }
            check_type_ref_resolves_in(ret, types, type_params, errors);
        }
        TypeRef::Named(id) => {
            if let Some(decl) = types.get(&id.name) {
                errors.refs.record(id.span, SymbolKind::Type, &id.name);
                // v0.157 (ADR 0183): a generic type must be applied to its type
                // arguments — a bare `Paginated` (declared `Paginated[T]`) is an
                // under-application.
                if !decl.type_params.is_empty() {
                    errors.push(bare_generic_type_error(id, decl.type_params.len()));
                }
            } else if !type_params.contains(&id.name) {
                errors.push(unknown_type_error(id));
            }
        }
        // v0.157 (ADR 0183): `Name[Arg, …]` — a user generic-type application.
        // Validate existence, that the target is generic, and arity; then walk
        // the arguments.
        TypeRef::App { name, args, span } => {
            match crate::prelude_record::lookup(&name.name, types).as_deref() {
                None if type_params.contains(&name.name) => {
                    // A type parameter applied to arguments (`T[Int]`) — a type
                    // parameter is not itself generic (no higher-kinded types).
                    errors.push(
                        CompileError::new(
                            "bynk.generics.type_arg_count",
                            *span,
                            format!(
                                "type parameter `{}` cannot take type arguments — it is not a generic type",
                                name.name
                            ),
                        )
                        .with_note("higher-kinded type parameters are not supported"),
                    );
                }
                None => errors.push(unknown_type_error(name)),
                Some(decl) => {
                    errors.refs.record(name.span, SymbolKind::Type, &name.name);
                    let expected = decl.type_params.len();
                    // Finding #46: `decl` comes from the combined cross-file
                    // symbol table (`uses`/multi-file siblings), so its span
                    // may belong to a different file than `name` — a label
                    // can't express that without per-label file identity (a
                    // Wave 8 follow-up). A note keeps the same conservative
                    // choice `bynk-emit/src/project/consistency.rs` already
                    // makes for its own always-cross-file diagnostics,
                    // rather than risk underlining unrelated text.
                    if expected == 0 {
                        errors.push(
                            CompileError::new(
                                "bynk.generics.type_arg_count",
                                *span,
                                format!(
                                    "type `{}` is not generic — it takes no type arguments",
                                    name.name
                                ),
                            )
                            .with_note("type declared here"),
                        );
                    } else if expected != args.len() {
                        errors.push(
                            CompileError::new(
                                "bynk.generics.type_arg_count",
                                *span,
                                format!(
                                    "type `{}` expects {} type argument{}, but {} {} given",
                                    name.name,
                                    expected,
                                    if expected == 1 { "" } else { "s" },
                                    args.len(),
                                    if args.len() == 1 { "was" } else { "were" },
                                ),
                            )
                            .with_note("type declared here"),
                        );
                    } else {
                        // A bound the type declares (`type Set2[T: Eq]`) is checked
                        // against each concrete argument written here; a type
                        // parameter standing for (or inside) the argument is checked
                        // by `check_applied_bounds_at` (#3958).
                        let scope: Vec<&str> = type_params.iter().map(String::as_str).collect();
                        for (tp, arg) in decl.type_params.iter().zip(args) {
                            // Slice 1: an `Ord` bound requires an orderable argument.
                            if crate::checker::equality::has_ord(&tp.bounds)
                                && let Some(part) =
                                    crate::checker::ordering::typeref_not_ord(arg, &scope, types)
                            {
                                errors.push(CompileError::new(
                                        "bynk.types.not_orderable",
                                        arg.span(),
                                        format!(
                                            "`{}` requires `{}: Ord`, but this makes `{}` `{part}`, which is not orderable",
                                            name.name, tp.name.name, tp.name.name,
                                        ),
                                    ));
                                continue;
                            }
                            // Slice 2: a `Key` bound requires a key argument.
                            if crate::checker::equality::has_key(&tp.bounds)
                                && let Some(blocker) =
                                    crate::checker::keying::typeref_not_key(arg, &scope, types)
                            {
                                errors.push(
                                    CompileError::new(
                                        "bynk.types.not_keyable",
                                        arg.span(),
                                        format!(
                                            "`{}` requires `{}: Key`, but this makes `{}` `{}`, which is not `Key`{}",
                                            name.name,
                                            tp.name.name,
                                            tp.name.name,
                                            crate::checker::equality::render(arg),
                                            crate::checker::keying::float_clause(&blocker),
                                        ),
                                    )
                                    .with_note(crate::checker::keying::key_note(&blocker)),
                                );
                                continue;
                            }
                            if !crate::checker::equality::has_eq(&tp.bounds) {
                                continue;
                            }
                            let mut visited = HashSet::new();
                            let Some(blocker) = crate::checker::equality::walk_ref(
                                arg,
                                &scope,
                                types,
                                &mut visited,
                            ) else {
                                continue;
                            };
                            let top = matches!(
                                arg,
                                TypeRef::Stream(..)
                                    | TypeRef::Connection(..)
                                    | TypeRef::Fn(..)
                                    | TypeRef::Effect(..)
                                    | TypeRef::Query(..)
                            );
                            let (code, why) = crate::checker::equality::explain(blocker, top);
                            errors.push(CompileError::new(
                                code,
                                arg.span(),
                                format!(
                                    "`{}` requires `{}: Eq`, but this makes `{}` `{}` — {why}",
                                    name.name,
                                    tp.name.name,
                                    tp.name.name,
                                    crate::checker::equality::render(arg),
                                ),
                            ));
                        }
                    }
                }
            }
            // #4364: a generic type that holds its parameter under an `Effect` takes no `Effect`.
            if let Some(decl) = crate::prelude_record::lookup(&name.name, types) {
                for e in crate::checker::nested_wrapper::check_application(name, &decl, args, types)
                {
                    errors.push(e);
                }
            }
            for a in args {
                check_type_ref_resolves_in(a, types, type_params, errors);
            }
        }
        TypeRef::Result(t, e, _) => {
            check_type_ref_resolves_in(t, types, type_params, errors);
            check_type_ref_resolves_in(e, types, type_params, errors);
        }
        TypeRef::Option(t, _) => {
            check_type_ref_resolves_in(t, types, type_params, errors);
        }
        TypeRef::Effect(t, span) => {
            // #4324: an effect of an effect cannot exist at runtime.
            if let TypeRef::Effect(..) = **t {
                errors.push(crate::checker::nested_effect::nested_effect_error(
                    *span,
                    "Effect[Effect[_]]",
                ));
            }
            check_type_ref_resolves_in(t, types, type_params, errors);
        }
        TypeRef::HttpResult(t, e, _) => {
            check_type_ref_resolves_in(t, types, type_params, errors);
            if let Some(e) = e {
                check_type_ref_resolves_in(e, types, type_params, errors);
                check_streaming_element(e, types, type_params, errors);
            }
        }
        TypeRef::QueueResult(_)
        | TypeRef::Asset(_)
        | TypeRef::RequestHeaders(_)
        | TypeRef::RequestQuery(_)
        | TypeRef::RequestCookies(_)
        | TypeRef::TokenClaims(_)
        | TypeRef::BoundaryRejection(_) => {}
        TypeRef::List(t, _) => {
            check_type_ref_resolves_in(t, types, type_params, errors);
        }
        // K6a (#2596): a `Set`'s element follows the `Map`-key rule.
        TypeRef::Set(t, _) => {
            check_type_ref_resolves_in(t, types, type_params, errors);
            check_keyable(t, types, type_params, errors, KeyRole::SetElement);
        }
        TypeRef::Query(t, _) => {
            check_type_ref_resolves_in(t, types, type_params, errors);
        }
        TypeRef::Stream(t, _) => {
            check_type_ref_resolves_in(t, types, type_params, errors);
        }
        TypeRef::Connection(t, _) => {
            check_type_ref_resolves_in(t, types, type_params, errors);
        }
        // v0.119 (ADR 0155): `History[Agent]` is a test-only generator, legal only
        // as a `for all` binding inside a `property` (validated in
        // `check_property_body`). A `History[…]` reaching this declared-type walk —
        // a field, parameter, return, or local annotation — is out of place.
        TypeRef::History(_, span) => {
            errors.push(
                CompileError::new(
                    "bynk.history.outside_property",
                    *span,
                    "`History[…]` is only valid as a `for all` generator inside a `property`",
                )
                .with_note(
                    "bind a driven call-history with `for all run: History[Agent]` in a `property`",
                ),
            );
        }
        TypeRef::Map(k, v, _) => {
            check_type_ref_resolves_in(k, types, type_params, errors);
            check_type_ref_resolves_in(v, types, type_params, errors);
            check_keyable(k, types, type_params, errors, KeyRole::MapKey);
        }
        TypeRef::ValidationError(_) | TypeRef::DecodeError(_) => {}
        TypeRef::Unit(_) => {}
    }
}

/// v0.20b: `Map` keys are confined to value-keyable types — `String`, `Int`,
/// and refined/opaque types over them — so the emitted `ReadonlyMap` keeps
/// value equality (object keys would compare by reference). A type parameter
/// is admitted in key position: it can only ever be instantiated through a
/// concrete `Map[K, V]` reference elsewhere, and that site is checked.
/// Which value-keyable position [`check_keyable`] is checking.
#[derive(Clone, Copy)]
enum KeyRole {
    MapKey,
    /// K6a (#2596): a `Set`'s element.
    SetElement,
}

fn check_keyable(
    k: &TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
    type_params: &HashSet<String>,
    errors: &mut Sinks,
    role: KeyRole,
) {
    let params: Vec<&str> = type_params.iter().map(String::as_str).collect();
    // A type parameter is admitted here: whether its declaration says `K: Key`
    // is checked where the declaration is (`check_key_bounds`, and the checker
    // for a function). An unknown name has already been reported by the
    // resolution walk; don't pile a keyability error on top of it.
    let Some(blocker) = crate::checker::keying::typeref_not_key(k, &params, types) else {
        return;
    };
    let what = match role {
        KeyRole::MapKey => "a `Map` key",
        KeyRole::SetElement => "a `Set` element",
    };
    errors.push(
        CompileError::new(
            "bynk.types.not_keyable",
            k.span(),
            format!(
                "{what} must be `Key`, but `{}` is not{}",
                crate::checker::equality::render(k),
                crate::checker::keying::float_clause(&blocker)
            ),
        )
        .with_note(crate::checker::keying::key_note(&blocker)),
    );
}

/// The type parameters of `params` that `t` places in a `Map` key or `Set`
/// element, in source order.
fn key_position_params<'p>(t: &TypeRef, params: &'p [TypeParam], out: &mut Vec<&'p TypeParam>) {
    fn mentions<'p>(t: &TypeRef, params: &'p [TypeParam], out: &mut Vec<&'p TypeParam>) {
        match t {
            TypeRef::Named(id) => {
                if let Some(p) = params.iter().find(|p| p.name.name == id.name)
                    && !out.iter().any(|q| q.name.name == p.name.name)
                {
                    out.push(p);
                }
            }
            TypeRef::Option(a, _) | TypeRef::List(a, _) => mentions(a, params, out),
            TypeRef::App { args, .. } => args.iter().for_each(|a| mentions(a, params, out)),
            _ => {}
        }
    }
    match t {
        TypeRef::Map(k, v, _) => {
            mentions(k, params, out);
            key_position_params(k, params, out);
            key_position_params(v, params, out);
        }
        TypeRef::Set(e, _) => {
            mentions(e, params, out);
            key_position_params(e, params, out);
        }
        TypeRef::Option(a, _)
        | TypeRef::List(a, _)
        | TypeRef::Effect(a, _)
        | TypeRef::HttpResult(a, _, _)
        | TypeRef::Query(a, _)
        | TypeRef::Stream(a, _)
        | TypeRef::Connection(a, _)
        | TypeRef::History(a, _) => key_position_params(a, params, out),
        TypeRef::Result(a, b, _) => {
            key_position_params(a, params, out);
            key_position_params(b, params, out);
        }
        TypeRef::Fn(ps, ret, _) => {
            ps.iter().for_each(|p| key_position_params(p, params, out));
            key_position_params(ret, params, out);
        }
        TypeRef::App { args, .. } => args
            .iter()
            .for_each(|a| key_position_params(a, params, out)),
        _ => {}
    }
}

/// Constrained generics slice 2 (DECISION F): a type parameter of a type
/// declaration or a capability operation that reaches a `Map` key or `Set`
/// element in `refs` is declared `Key` (`bynk.generics.missing_key_bound`, with a
/// machine-applicable fix on the parameter list). A function's signature is the
/// checker's, where the function's `where` clauses are in scope.
fn check_key_bounds<'a>(
    refs: impl Iterator<Item = &'a TypeRef>,
    params: &[TypeParam],
    errors: &mut Sinks,
) {
    let mut reported: HashSet<&str> = HashSet::new();
    for t in refs {
        let mut found = Vec::new();
        key_position_params(t, params, &mut found);
        for p in found {
            if crate::checker::equality::has_key(&p.bounds) || !reported.insert(&p.name.name) {
                continue;
            }
            // `Key` implies `Eq`: an explicit `Eq` is replaced, not joined.
            let edit = match p.bounds.iter().find(|b| b.name == "Eq") {
                Some(eq) => (eq.span, "Key".to_string()),
                None => {
                    let end = p.bounds.last().map_or(p.name.span, |b| b.span).end;
                    let text = if p.bounds.is_empty() {
                        ": Key"
                    } else {
                        " + Key"
                    };
                    (
                        bynk_syntax::span::Span::new_in(p.name.span.file, end, end),
                        text.to_string(),
                    )
                }
            };
            errors.push(
                CompileError::new(
                    "bynk.generics.missing_key_bound",
                    t.span(),
                    format!(
                        "a `Map` key or `Set` element mentions type parameter `{}`, which has no `Key` bound",
                        p.name.name
                    ),
                )
                .with_note(format!(
                    "a type parameter that keys a `Map` or `Set` must say so: declare `{}: Key`",
                    p.name.name
                ))
                .with_suggestion(
                    format!("declare `{}: Key`", p.name.name),
                    vec![edit],
                    bynk_syntax::error::Applicability::MachineApplicable,
                ),
            );
        }
    }
}

/// Lookup a name across scopes. Returns true if it's bound somewhere
/// (param, self, or any let-scope).
fn name_in_scope(name: &str, params: &HashMap<String, ()>, scopes: &[HashMap<String, ()>]) -> bool {
    if params.contains_key(name) {
        return true;
    }
    scopes.iter().rev().any(|s| s.contains_key(name))
}

/// Validate a record construction's *field set* — every required field present,
/// no undeclared extra field, no field initialised twice, and every shorthand
/// `{ name }` bound in scope. Pure over the declaration and the provided fields;
/// the caller supplies its own scope predicate (the resolver's lexical scope via
/// [`name_in_scope`], the checker's binding table via `Ctx::lookup`) and its own
/// diagnostic sink.
///
/// #711: this walk skips `Service`/`Agent`/`Actor` items, so their handler
/// bodies never pass through it — the checker's `check_record_construction` is
/// their only backstop and calls this same function. A single implementation is
/// the point: an earlier fix copied three of these four checks into the checker
/// and dropped the shorthand one, re-opening the gap for shorthand fields. Both
/// callers now share this, so the two cannot re-diverge.
pub(crate) fn check_record_field_set(
    type_name: &Ident,
    fields: &[FieldInit],
    record: &RecordBody,
    // #852: the span of the whole `TypeName { … }` literal, so the missing-field
    // quick-fix knows where to insert a new field (before the closing brace when
    // the literal is empty).
    construction_span: Span,
    in_scope: impl Fn(&str) -> bool,
    errors: &mut Vec<CompileError>,
) {
    let declared: HashMap<&str, &RecordField> = record
        .fields
        .iter()
        .map(|f| (f.name.name.as_str(), f))
        .collect();
    let mut provided: HashMap<&str, bynk_syntax::span::Span> = HashMap::new();
    for f in fields {
        if !declared.contains_key(f.name.name.as_str()) {
            errors.push(
                CompileError::new(
                    "bynk.resolve.unknown_field",
                    f.name.span,
                    format!(
                        "record type `{}` has no field `{}`",
                        type_name.name, f.name.name
                    ),
                )
                // Finding #46: `decl_name_span` may name a declaration in a
                // different file than this construction site (both callers
                // resolve against the combined cross-file symbol table) — a
                // note instead of a label, matching the same conservative
                // choice made elsewhere for cross-file provenance without
                // per-label file identity (a Wave 8 follow-up).
                .with_note("type declared here"),
            );
        }
        if let Some(prev) = provided.get(f.name.name.as_str()) {
            errors.push(
                CompileError::new(
                    "bynk.resolve.duplicate_field_init",
                    f.name.span,
                    format!("field `{}` is initialised more than once", f.name.name),
                )
                .with_label(*prev, "previously initialised here"),
            );
        } else {
            provided.insert(f.name.name.as_str(), f.name.span);
        }
        // A shorthand `{ name }` (no `: value`) reads the binding `name` from
        // scope — it must exist. The full `field: value` form is checked by the
        // caller (the resolver recurses into the value, the checker types it).
        if f.value.is_none() && !in_scope(&f.name.name) {
            errors.push(
                CompileError::new(
                    "bynk.resolve.unknown_name",
                    f.name.span,
                    format!(
                        "shorthand field initialiser `{}` requires a binding of that name in scope",
                        f.name.name
                    ),
                )
                .with_note("either bring `{name}` into scope or use the full `field: value` form"),
            );
        }
    }
    // Missing required fields. Each is a diagnostic anchored at the type name;
    // a field whose type has a safe default additionally carries a
    // machine-applicable "add field `x`" quick-fix (#852, DECISIONS B/C) that
    // inserts `x: <default>` at a fmt-stable position, and — when more than one
    // field is missing and every missing field is defaultable — the first such
    // diagnostic also carries an "add all missing fields" convenience.
    //
    // #2607 (Decision C): a field that declares a default is not required — a
    // literal that leaves it out takes the default.
    let missing: Vec<&RecordField> = record
        .fields
        .iter()
        .filter(|f| f.init.is_none() && !provided.contains_key(f.name.name.as_str()))
        .collect();
    // The edit for a `body` of one or more `name: default` entries. With
    // existing fields it appends `, body` right after the last one. With an
    // *empty* literal there is no field span to anchor to and the interior
    // spacing/trailing punctuation is unknown, so instead the whole ` { … }`
    // tail (from the end of the type name through the closing brace) is
    // **replaced** with a canonical ` { body }` — fmt-stable regardless of how
    // the empty braces were originally spelled (`{}`, `{ }`, `{  }`).
    let field_edit = |body: &str| -> (Span, String) {
        match fields.iter().map(|f| f.span.end).max() {
            Some(end) => (Span::new(end, end), format!(", {body}")),
            None => (
                Span::new(type_name.span.end, construction_span.end),
                format!(" {{ {body} }}"),
            ),
        }
    };
    // Defaultable missing fields, in declaration order, as `name: default`.
    let defaultable: Vec<String> = missing
        .iter()
        .filter_map(|f| field_default_init(f))
        .collect();
    let all_defaultable = defaultable.len() == missing.len();

    for (i, decl_field) in missing.iter().enumerate() {
        let mut err = CompileError::new(
            "bynk.resolve.missing_field",
            type_name.span,
            format!(
                "missing required field `{}` for record `{}`",
                decl_field.name.name, type_name.name
            ),
        )
        .with_label(decl_field.name.span, "field declared here");
        if let Some(piece) = field_default_init(decl_field) {
            err = err.with_suggestion(
                format!("add field `{}`", decl_field.name.name),
                vec![field_edit(&piece)],
                Applicability::MachineApplicable,
            );
        }
        // The "add all missing fields" convenience rides on the first missing
        // diagnostic (they all share `type_name.span`, so it surfaces together
        // with the single-field fixes), and only when the whole set is
        // defaultable and there is more than one to add.
        if i == 0 && missing.len() > 1 && all_defaultable {
            err = err.with_suggestion(
                "add all missing fields",
                vec![field_edit(&defaultable.join(", "))],
                Applicability::MachineApplicable,
            );
        }
        errors.push(err);
    }
}

/// The `name: <default>` initialiser for a missing record field, or `None` when
/// the field's type has no value that is guaranteed to re-check clean (#852,
/// DECISION B). Deliberately conservative: an inline-refined field or a
/// user-named type (which may itself be refined, a sum, or opaque) has no
/// synthesised default — only the unrefined built-in scalars, `Option` (`None`),
/// and `List` (`[]`) do, so the inserted value always type-checks.
fn field_default_init(field: &RecordField) -> Option<String> {
    if field.refinement.is_some() {
        return None;
    }
    let default = match &field.type_ref {
        TypeRef::Base(BaseType::Int, _) => "0",
        TypeRef::Base(BaseType::Float, _) => "0.0",
        TypeRef::Base(BaseType::String, _) => "\"\"",
        TypeRef::Base(BaseType::Bool, _) => "false",
        TypeRef::Option(..) => "None",
        TypeRef::List(..) => "[]",
        _ => return None,
    };
    Some(format!("{}: {}", field.name.name, default))
}

#[allow(clippy::too_many_arguments)]
/// Bundles the reference-walk's read-only lookup tables and mutable
/// traversal state (finding #37): threading nine positional parameters
/// through a ~900-line walk meant 313 of resolver.rs's 2,346 lines were
/// argument names at recursive call sites.
struct RefCheckCtx<'a, 'b> {
    params: &'a HashMap<String, ()>,
    in_method: bool,
    types: &'a HashMap<String, Arc<TypeDecl>>,
    type_params: &'a HashSet<String>,
    fns: &'a HashMap<String, Arc<FnDecl>>,
    methods: &'a HashMap<String, MethodTable>,
    /// #1883, slice 1a: the asset names in scope, values of type `Asset`.
    assets: &'a HashMap<String, AssetDecl>,
    /// #2387, slice 1: the embed names in scope, `String` values.
    embeds: &'a HashMap<String, EmbedDecl>,
    /// #2617: the constant names in scope, values of their annotated types.
    consts: &'a HashMap<String, ConstDecl>,
    /// #1925: imports a local declaration of another kind hides.
    shadowed: &'a HashMap<String, ShadowedImport>,
    /// #3536: first-party types a braced `consumes` leaves out.
    unselected: &'a HashSet<String>,
    /// #2868: the capabilities a `given` function names: an identifier that is
    /// one is a capability receiver (`Logger.error(…)`), typed by the checker.
    caps: &'a HashSet<String>,
    /// #2881: the function's `given` clause, for the `B.Cap.op(…)` chain of a
    /// consumed context's capability.
    given: &'a [CapRef],
    /// #2881: the note on a use of a capability `given` does not list;
    /// `{cap}` stands for the capability's name.
    cap_advice: &'a str,
    /// #2868: every capability the context declares or consumes, for the note
    /// on a use the function's `given` does not cover.
    declared_caps: &'a HashSet<String>,
    /// The actors of the unit's whole context: `Actor.issue(…)`, `.expire()` and `.revokeAll(…)` name one
    /// as a receiver in a `fn` body.
    actors: &'a HashMap<String, ActorDecl>,
    /// #5698: the agents of the function's context. Empty for a handler or provider body, which
    /// names none of the agents it calls and leaves the call to the checker.
    agents: &'a HashSet<String>,
    /// #5698: where an agent the body calls is added to the function's `given`; `None` where the
    /// function cannot declare one.
    agent_fix: Option<&'a (Span, &'static str)>,
    /// #3958: the bounds the enclosing function's parameters carry, for the
    /// bounded types an annotation applies to them; none for a constant.
    eq_scope: Option<&'a crate::checker::equality::EqScope>,
    /// #4719: whether this walk is over a handler or provider body. A name it cannot place is then
    /// the checker's to report (`bynk.resolve.unknown_name`, `unknown_function`): a handler reaches
    /// namespaces a `fn` does not (agents, actors, consumed contexts, a queue's `Ack`), which only the
    /// checker's tables hold. Everything else the `fn` walk reports, it reports here.
    defer_names: bool,
    scopes: Vec<HashMap<String, ()>>,
    errors: &'a mut Sinks<'b>,
}

impl RefCheckCtx<'_, '_> {
    /// A type reference written in the body resolves, and (#3958) a bounded type
    /// it applies to one of the function's type parameters finds the bound there.
    fn check_type_ref(&mut self, r: &TypeRef) {
        check_type_ref_resolves_in(r, self.types, self.type_params, self.errors);
        if let Some(scope) = self.eq_scope {
            check_applied_bounds_at(r, self.type_params, scope, self.types, self.errors);
        }
    }
}

fn check_block_references(block: &Block, cx: &mut RefCheckCtx) {
    cx.scopes.push(HashMap::new());
    for stmt in &block.statements {
        check_statement_references(stmt, cx);
    }
    check_expr_references(&block.tail, cx);
    cx.scopes.pop();
}

fn check_statement_references(stmt: &Statement, cx: &mut RefCheckCtx) {
    match stmt {
        Statement::Let(l) | Statement::EffectLet(l) => {
            check_expr_references(&l.value, cx);
            if let Some(annot) = &l.type_annot {
                cx.check_type_ref(annot);
            }
            if let Some(prev) = cx.types.get(&l.name.name) {
                cx.errors.push(let_shadows_type_error(&l.name, prev));
            } else if let Some(prev) = cx.fns.get(&l.name.name) {
                cx.errors.push(let_shadows_fn_error(&l.name, prev));
            } else if l.name.name != "_" {
                cx.scopes
                    .last_mut()
                    .unwrap()
                    .insert(l.name.name.clone(), ());
            }
        }
        Statement::Expect(a) => {
            check_expr_references(&a.value, cx);
        }
        Statement::Do(d) => {
            check_expr_references(&d.value, cx);
        }
        Statement::Assign(a) => {
            // v0.81: walk the RHS for references; the target resolves to a
            // `store` field, handled in the storage-track checker slice.
            check_expr_references(&a.value, cx);
        }
        Statement::Advance(a) => {
            check_expr_references(&a.amount, cx);
        }
        Statement::Fire(f) => {
            check_expr_references(&f.call, cx);
        }
        Statement::Seed(s) => {
            check_expr_references(&s.instance, cx);
            for e in s.body.exprs() {
                check_expr_references(e, cx);
            }
        }
        // #2640: the bindings of a `par` block are checked against the scope
        // outside it. Every name is declared up front so a sibling mention reads
        // as the checker's `bynk.par.sibling_name`, not as an unresolved name too.
        Statement::Par(p) => {
            for inner in &p.statements {
                if let Statement::EffectLet(l) = inner
                    && l.name.name != "_"
                {
                    cx.scopes
                        .last_mut()
                        .unwrap()
                        .insert(l.name.name.clone(), ());
                }
            }
            for inner in &p.statements {
                check_statement_references(inner, cx);
            }
        }
    }
}

/// v0.9: `HttpResult.Variant(args)`, the qualified `HttpResult` constructor.
/// Reports an unknown variant, and says whether `receiver.method(args)` was one.
fn check_http_result_call(
    receiver: &Expr,
    method: &Ident,
    args: &[Expr],
    cx: &mut RefCheckCtx,
) -> bool {
    let ExprKind::Ident(id) = &receiver.kind else {
        return false;
    };
    if name_in_scope(&id.name, cx.params, &cx.scopes) || id.name != "HttpResult" {
        return false;
    }
    // In a handler the checker reports it, as `bynk.types.unknown_static_member` (#4719): the code
    // and its explanation are about this one `HttpResult` shape, and resolver PR (ii) settles it.
    if http_variant(&method.name).is_none() && !cx.defer_names {
        cx.errors.push(CompileError::new(
            "bynk.resolve.unknown_static_member",
            method.span,
            format!("`HttpResult` has no variant named `{}`", method.name),
        ));
    }
    for a in args {
        check_expr_references(a, cx);
    }
    true
}

/// #3147: `D1.peek(…)` reads a participant's test database, from a
/// `system` case (and, #3563, `D1.seed(…)` writes it). A function body is none: report it, and say
/// whether `receiver.method` was it.
fn refuse_peek_in_fn(receiver: &Expr, method: &Ident, cx: &mut RefCheckCtx) -> bool {
    let ExprKind::Ident(id) = &receiver.kind else {
        return false;
    };
    if id.name != "D1"
        || !matches!(method.name.as_str(), "peek" | "seed")
        || name_in_scope(&id.name, cx.params, &cx.scopes)
        || cx.types.contains_key(&id.name)
    {
        return false;
    }
    // #3563: `D1.seed` is the same case-only built-in, for writing.
    let (code, verb) = if method.name == "peek" {
        ("bynk.test.peek_outside_case", "reads")
    } else {
        ("bynk.test.seed_outside_case", "seeds")
    };
    cx.errors.push(
        CompileError::new(
            code,
            receiver.span.merge(method.span),
            format!(
                "`D1.{}` is only valid inside a `system` case",
                method.name
            ),
        )
        .with_note(format!(
            "it {verb} a participant's test database, which only a `system` suite stands up; the deployed app has no such handle"
        )),
    );
    true
}

/// A call nothing in scope answers: an unknown function, or, for `env`, the
/// refusal that says it is only ever a constant's whole initialiser (#3941).
/// Returns whether the call was `env`, whose bare first argument is no reference.
fn report_unknown_call(name: &bynk_syntax::ast::Ident, cx: &mut RefCheckCtx) -> bool {
    if name.name == "env" {
        cx.errors
            .push(crate::env_consts::not_initialiser(name.span));
        return true;
    }
    if !cx.defer_names {
        cx.errors.push(
            CompileError::new(
                "bynk.resolve.unknown_function",
                name.span,
                format!("unknown function `{}`", name.name),
            )
            .with_note(unknown_function_note(&name.name)),
        );
    }
    false
}

/// A call to `name` where it is an agent of the context (#5698), or where this unit's own declaration
/// of another kind hides an import (#1925). Returns whether it is either, having pushed any error.
fn reports_agent_or_hidden_import(name: &Ident, cx: &mut RefCheckCtx) -> bool {
    let hidden = cx.shadowed.get(&name.name);
    let err = if cx.agents.contains(&name.name) {
        // The checker types the construction, as in a handler. Where the agent hides an import and
        // `given` does not name it, the call more likely meant the import.
        let Some(missing) = missing_agent_error(name, cx) else {
            return true;
        };
        hidden.map_or(missing, |s| shadowed_import_error(&name.name, name.span, s))
    } else if let Some(s) = hidden
        && !(cx.defer_names && s.local == "agent")
    {
        // No local function answers the call (one would have matched before this), and the local
        // declaration of another kind hides the import. Not in a handler (#4719): a local agent
        // answers its own call there, which the checker settles.
        shadowed_import_error(&name.name, name.span, s)
    } else {
        return false;
    };
    cx.errors.push(err);
    true
}

/// `bynk.given.missing_for_agent_call` (#5698): a function body constructs an agent its `given` does
/// not name. `None` when it names it.
fn missing_agent_error(name: &Ident, cx: &RefCheckCtx) -> Option<CompileError> {
    let agent = &name.name;
    let listed = cx
        .given
        .iter()
        .any(|g| g.prefix().is_none() && g.key() == agent);
    let is_capability = cx.declared_caps.contains(agent);
    if listed && !is_capability {
        return None;
    }
    let err = CompileError::new(
        "bynk.given.missing_for_agent_call",
        name.span,
        format!("this function calls agent `{agent}`, which its `given` clause does not name"),
    );
    if is_capability {
        return Some(err.with_note(format!(
            "`given {agent}` names the capability `{agent}`, not the agent: rename the agent to call it from a function"
        )));
    }
    let Some((at, lead)) = cx.agent_fix else {
        return Some(err.with_note(
            "only a free function that returns `Effect[T]` can declare `given`: call the agent there, or in a handler, and pass the result in",
        ));
    };
    Some(
        err.with_note(
            "a function names each agent it calls, but none of the capabilities the agent uses; a handler that calls the function names neither",
        )
        .with_suggestion(
            format!("add `{agent}` to the `given` clause"),
            vec![(*at, format!("{lead}{agent}"))],
            Applicability::MachineApplicable,
        ),
    )
}

/// `let name` where `name` is a declared type (#4712: shared with the checker, which reports it
/// in a handler body, so the two cannot word it differently).
pub(crate) fn let_shadows_type_error(name: &Ident, decl: &TypeDecl) -> CompileError {
    CompileError::new(
        "bynk.resolve.let_shadows_type",
        name.span,
        format!(
            "`let {}` shadows the declared type `{}`",
            name.name, name.name
        ),
    )
    .with_label(decl.name.span, "type declared here")
    .with_note("choose a different name for the let binding")
}

/// `let name` where `name` is a declared function.
pub(crate) fn let_shadows_fn_error(name: &Ident, decl: &FnDecl) -> CompileError {
    CompileError::new(
        "bynk.resolve.let_shadows_fn",
        name.span,
        format!(
            "`let {}` shadows the declared function `{}`",
            name.name, name.name
        ),
    )
    .with_label(decl.name.ident().span, "function declared here")
    .with_note("choose a different name for the let binding")
}

/// `ty.method(…)` where the built-in type `ty` has no such static (`allowed` are its statics).
pub(crate) fn unknown_builtin_static_error(
    ty: &str,
    method: &Ident,
    allowed: &[&str],
) -> CompileError {
    CompileError::new(
        "bynk.resolve.unknown_static_member",
        method.span,
        format!(
            "the built-in `{ty}` type has no static method named `{}` — the statics are `{}`",
            method.name,
            allowed.join("`/`")
        ),
    )
}

/// The static methods of a built-in type that has no declaration to resolve a call against
/// (`List.empty`, `Int.parse`, …), or `None` for a name that is not one. The resolver checks a
/// call in a `fn` body against it, and the checker one in a handler (#4712).
pub(crate) fn builtin_static_methods(name: &str) -> Option<&'static [&'static str]> {
    if !matches!(
        name,
        "List"
            | "Map"
            | "Set"
            | "Int"
            | "Float"
            | "Json"
            | "Yaml"
            | "Form"
            | "Duration"
            | "Instant"
            | "Stream"
            | "Bytes"
            | "Decimal"
            | "RequestHeaders"
            | "RequestQuery"
            | "RequestCookies"
            | "TokenClaims"
    ) {
        return None;
    }
    Some(match name {
        "List" => &["empty", "range"],
        // K6a (#2596): `Set.empty()` and `Set.of(xs)`; #3961: `Map.of(entries)`.
        "Map" | "Set" => &["empty", "of"],
        // P4c (#2628): `decodeSql`, `decode` with SQLite's `0`/`1` flags.
        "Json" => &["encode", "encodePlain", "decode", "decodeSql"],
        // #3214: decode only; there is no `Yaml.encode`.
        "Yaml" => &["decode"],
        // #3276: the form codec.
        "Form" => &["decode", "encode"],
        // v0.86 (ADR 0112): `Duration.millis(n)`.
        "Duration" => &["millis"],
        // v0.90 (ADR 0114): `Instant.fromEpochMillis(n)`; K3
        // (#2592): `Instant.fromIso(s)`.
        "Instant" => &["fromEpochMillis", "fromIso"],
        // v0.100: `Stream.of(xs)`.
        "Stream" => &["of"],
        // v0.110 (ADR 0142): `Bytes.fromUtf8(s)`/`fromBase64(s)`/`empty()`;
        // #2016: `fromHex(s)`/`fromBase64Url(s)`.
        "Bytes" => &[
            "fromUtf8",
            "fromBase64",
            "fromHex",
            "fromBase64Url",
            "empty",
        ],
        // #2622: `Decimal.parse(s)` and `Decimal.fromInt(n)`.
        "Decimal" => &["parse", "fromInt"],
        // #2341 (L4): the test-side constructors.
        "RequestHeaders" => &["of", "empty"],
        "RequestQuery" => &["of", "empty"],
        "RequestCookies" => &["of", "empty"],
        // #2380 (L5): the test-side constructor.
        "TokenClaims" => &["of"],
        // K6b (#2598): the two constants beside `parse`.
        "Float" => &["parse", "pi", "e"],
        _ => &["parse"],
    })
}

#[allow(clippy::too_many_lines)]
fn check_expr_references(expr: &Expr, cx: &mut RefCheckCtx) {
    match &expr.kind {
        // v0.43: resolve names referenced inside each interpolation hole.
        ExprKind::InterpStr(parts) | ExprKind::HtmlLit(parts) | ExprKind::SqlLit(parts) => {
            for part in parts {
                if let InterpPart::Hole(hole) = part {
                    check_expr_references(hole, cx);
                }
            }
        }
        ExprKind::IntLit { .. }
        | ExprKind::FloatLit { .. }
        | ExprKind::DecimalLit { .. }
        | ExprKind::DurationLit { .. }
        | ExprKind::StrLit(..)
        | ExprKind::BoolLit(_)
        | ExprKind::None
        | ExprKind::UnitLit => {}
        // v0.20b: a list literal — each element resolves as a value.
        ExprKind::ListLit(elems, ..) => {
            for el in elems {
                check_expr_references(el, cx);
            }
        }
        // Slice C: `Wire(<String>)` — the raw inner expression resolves as an
        // ordinary value (a string literal in practice).
        ExprKind::Wire(inner) => {
            check_expr_references(inner, cx);
        }
        // v0.20a: a lambda introduces a scope frame holding its params; the
        // body walks with the frame in place. Annotated param types resolve
        // through the ordinary type-ref check.
        ExprKind::Lambda(lambda) => {
            for p in &lambda.params {
                if let Some(tr) = &p.type_ref {
                    cx.check_type_ref(tr);
                }
            }
            let mut frame: HashMap<String, ()> = HashMap::new();
            for p in &lambda.params {
                frame.insert(p.name.name.clone(), ());
            }
            cx.scopes.push(frame);
            check_expr_references(&lambda.body, cx);
            cx.scopes.pop();
        }
        ExprKind::EffectPure(inner) => {
            check_expr_references(inner, cx);
        }
        ExprKind::Expect(inner) => {
            check_expr_references(inner, cx);
        }
        ExprKind::Faults(f) => {
            // #1812: a call-site principal's identity (`by User(who)`) is an
            // ordinary expression, resolved like the call's arguments.
            if let Some(identity) = f.principal.as_ref().and_then(|p| p.identity.as_deref()) {
                check_expr_references(identity, cx);
            }
            check_expr_references(&f.call, cx);
        }
        ExprKind::Val { args, .. } => {
            // v0.9.4: the mocked type is validated by the checker; resolve any
            // pin-argument references here.
            for a in args {
                check_expr_references(a, cx);
            }
        }
        ExprKind::Observation(_) => {
            // v0.117: a `with` predicate's free names are the operation's
            // parameters, bound during type checking and not visible to name
            // resolution; a count is a literal. Nothing to resolve here.
        }
        ExprKind::Trace { .. } => {
            // v0.117: `Cap.op` names a capability seam, not value references.
        }
        ExprKind::AnonRecord { fields, .. } => {
            for f in fields {
                if let Some(v) = &f.value {
                    check_expr_references(v, cx);
                }
            }
        }
        ExprKind::RecordSpread {
            type_name,
            base,
            overrides,
            ..
        } => {
            if let Some(tn) = type_name
                && !cx.types.contains_key(&tn.name)
            {
                cx.errors.push(unknown_type_error(tn));
            }
            check_expr_references(base, cx);
            for f in overrides {
                if let Some(v) = &f.value {
                    check_expr_references(v, cx);
                }
            }
        }
        ExprKind::Ident(id) => {
            if id.name == "self" {
                if !cx.in_method {
                    cx.errors.push(
                        CompileError::new(
                            "bynk.resolve.self_outside_method",
                            id.span,
                            "`self` can only be used inside a method body",
                        )
                        .with_note(
                            "declare the function as `fn TypeName.method(self, ...)` if you intended a method",
                        ),
                    );
                }
                return;
            }
            if name_in_scope(&id.name, cx.params, &cx.scopes) {
                // OK.
            } else if cx.caps.contains(&id.name) {
                // #2868: a capability the function's `given` names; the
                // checker dispatches `Cap.op(…)`.
            } else if cx.consts.contains_key(&id.name)
                && cx
                    .shadowed
                    .get(&id.name)
                    .is_none_or(|s| s.imported == "type")
            {
                // #2617: a constant name is a value of its annotated type;
                // the checker types it (`check_ident`). A constant never
                // shares a name with a variant in scope
                // (`consts::variant_conflict_error`), so it is met first.
                cx.errors.refs.record(id.span, SymbolKind::Const, &id.name);
            } else if http_variant(&id.name).is_some() {
                // v0.9: predeclared HttpResult variant (e.g. `NoContent`,
                // `Unauthorized`). The checker validates payload arity and
                // expected-type disambiguation.
            } else if let Some(sum_owner) = find_unique_variant_owner(&id.name, cx) {
                // It's a bare variant reference. We treat it as a valid
                // expression in resolver — the type checker will assign
                // the correct sum type. Mark with no error.
                let _ = sum_owner;
            } else if cx.fns.contains_key(&id.name)
                && cx
                    .shadowed
                    .get(&id.name)
                    .is_some_and(|s| s.imported == "type")
            {
                // Review of #1933: a local function hiding an imported type of
                // its name answers a bare reference (a function value), as in
                // the emitted module; the checker judges the position
                // (`check_ident`'s function arm, met before types).
                cx.errors.refs.record(id.span, SymbolKind::Fn, &id.name);
            } else if (cx.assets.contains_key(&id.name) || cx.embeds.contains_key(&id.name))
                && cx
                    .shadowed
                    .get(&id.name)
                    .is_some_and(|s| s.imported == "type")
            {
                // #1927: a local asset (or #2387 embed) hiding an imported
                // type of its name is the asset here, as in the emitted
                // module; the checker types it (`check_ident` meets assets
                // and embeds before types).
            } else if let Some(s) = cx.shadowed.get(&id.name)
                && !matches!(s.local, "function" | "asset" | "embed" | "constant")
            {
                // #1925: the local declaration (a type, event, service,
                // agent or provider) is no value here, and it hides the import.
                cx.errors.push(shadowed_import_error(&id.name, id.span, s));
            } else if cx.types.contains_key(&id.name) {
                cx.errors.push(
                    CompileError::new(
                        "bynk.resolve.type_in_expr",
                        id.span,
                        format!("`{}` is a type, not a value", id.name),
                    )
                    .with_note(
                        "types cannot appear in expression position; \
                         use `TypeName.of(value)` or `TypeName { ... }` to construct values",
                    ),
                );
            } else if cx.fns.contains_key(&id.name) {
                // v0.20a: a bare named-function reference may be a function
                // VALUE where a function type is expected. The resolver has
                // no type information, so the judgment (and the
                // `bynk.resolve.fn_without_call` diagnostic for non-function
                // positions) now lives in the checker's ident rule. Silent
                // pass here keeps `unknown_name` from misfiring.
                cx.errors.refs.record(id.span, SymbolKind::Fn, &id.name);
            } else if cx.assets.contains_key(&id.name) {
                // #1883, slice 1a: an asset name is a value of type `Asset`;
                // the checker types it (`check_ident`).
            } else if cx.embeds.contains_key(&id.name) {
                // #2387, slice 1: an embed name is a `String` value; the
                // checker types it (`check_ident`).
            } else if find_ambiguous_variant_owners(&id.name, cx).len() > 1 {
                // #3344: a name several sums declare is settled by the
                // expected type, which only the checker knows; it reports
                // `bynk.resolve.ambiguous_variant` when nothing picks one.
                // Every position this walk covers is also typed by the
                // checker (`fn`/method bodies, constants, field defaults),
                // as are the handler, agent and test bodies it never walks.
            } else if cx.declared_caps.contains(&id.name) {
                cx.errors.push(
                    CompileError::new(
                        "bynk.given.undeclared_capability",
                        id.span,
                        format!(
                            "capability `{}` is used but not listed in the function's `given` clause",
                            id.name
                        ),
                    )
                    .with_note(cx.cap_advice.replace("{cap}", &id.name)),
                );
            } else if cx.actors.contains_key(&id.name) {
                cx.errors.refs.record(id.span, SymbolKind::Actor, &id.name);
            } else if !cx.defer_names {
                cx.errors.push(
                    CompileError::new(
                        "bynk.resolve.unknown_name",
                        id.span,
                        format!("unknown name `{}`", id.name),
                    )
                    .with_note(unknown_name_note(&id.name)),
                );
            }
        }
        ExprKind::Call {
            name,
            type_args,
            args,
            ..
        } => {
            // #712: explicit type arguments (`identity[T](…)`) are type
            // references and must resolve — the checker's `check_generic_call`
            // otherwise dropped an unknown one silently. Validated here so
            // `fn`/method bodies are covered; the checker backstops handler
            // bodies (which never reach this walk).
            for ta in type_args {
                cx.check_type_ref(ta);
            }
            let mut env_refused = false;
            match cx.fns.get(&name.name) {
                Some(decl) => {
                    cx.errors.refs.record(name.span, SymbolKind::Fn, &name.name);
                    if decl.params.len() != args.len() {
                        cx.errors.push(
                            CompileError::new(
                                "bynk.resolve.arity_mismatch",
                                name.span,
                                format!(
                                    "function `{}` expects {} argument(s), but {} given",
                                    name.name,
                                    decl.params.len(),
                                    crate::arity_text::count_given(args.len())
                                ),
                            )
                            // Finding #46: `decl` is looked up in the
                            // combined cross-file symbol table, so its span
                            // may belong to a different file than this call
                            // — see the same note at the type-arity checks
                            // above.
                            .with_note("function declared here"),
                        );
                    }
                }
                None => {
                    // Maybe it's a variant constructor with a payload (e.g., `Placed(at, total)`).
                    let owners = find_ambiguous_variant_owners(&name.name, cx);
                    if http_variant(&name.name).is_some() {
                        // v0.9: predeclared HttpResult variant constructor.
                    } else if owners.len() == 1 {
                        // Single owner — treat as variant construction. Type
                        // checker validates arg count and types.
                    } else if owners.len() > 1 {
                        // #3344: the checker picks the owner from the
                        // expected type, or reports the ambiguity.
                    } else if reports_agent_or_hidden_import(name, cx) {
                        // #5698, #1925: an agent of the context, or a declaration that hides an
                        // import; an error is already reported.
                    } else if cx.types.contains_key(&name.name) {
                        cx.errors.push(CompileError::new(
                            "bynk.resolve.type_as_function",
                            name.span,
                            format!(
                                "`{}` is a type, not a function — use `{}.of(value)` or `{} {{ ... }}` instead",
                                name.name, name.name, name.name
                            ),
                        ));
                    } else if crate::builtin_names::faults::kind_of(&name.name).is_some() {
                        // #2620: the ambient `unreachable`/`todo` built-ins; the
                        // checker validates the call.
                    } else if name_in_scope(&name.name, cx.params, &cx.scopes) {
                        // v0.20a: an in-scope value being called may be a
                        // legal value application if its type is a function
                        // type. The resolver has no type information, so the
                        // judgment (and `bynk.resolve.param_as_function` for
                        // non-function-typed values) lives in the checker's
                        // call dispatch. Silent pass.
                    } else {
                        env_refused = report_unknown_call(name, cx);
                    }
                }
            }
            // #3941: `env(NAME, …)` names a variable bare; it is no reference.
            for a in args.iter().skip(usize::from(env_refused)) {
                check_expr_references(a, cx);
            }
        }
        // #1654: the right operand of `&&`/`implies` is evaluated only when the
        // left holds, so the left's `is` bindings are in scope there.
        ExprKind::BinOp(BinOp::And | BinOp::Implies, lhs, rhs) => {
            check_expr_references(lhs, cx);
            let mut extra: HashMap<String, ()> = HashMap::new();
            collect_is_binding_names(lhs, true, &mut extra);
            cx.scopes.push(extra);
            check_expr_references(rhs, cx);
            cx.scopes.pop();
        }
        ExprKind::BinOp(_, lhs, rhs) => {
            check_expr_references(lhs, cx);
            check_expr_references(rhs, cx);
        }
        ExprKind::UnaryOp(_, e) => check_expr_references(e, cx),
        ExprKind::Paren(e) => check_expr_references(e, cx),
        ExprKind::Block(b) => check_block_references(b, cx),
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => {
            check_expr_references(cond, cx);
            // `is`-pattern bindings the condition proves flow into the
            // then-branch's scope (v0.2 §3.9), and those its *falsity* proves
            // into the else-branch's (#1654: `if !(o is Some(v)) { … } else
            // { v }`).
            let mut then_extra: HashMap<String, ()> = HashMap::new();
            collect_is_binding_names(cond, true, &mut then_extra);
            cx.scopes.push(then_extra);
            check_block_references(then_block, cx);
            cx.scopes.pop();
            let mut else_extra: HashMap<String, ()> = HashMap::new();
            collect_is_binding_names(cond, false, &mut else_extra);
            cx.scopes.push(else_extra);
            check_block_references(else_block, cx);
            cx.scopes.pop();
        }
        ExprKind::Ok(inner) | ExprKind::Err(inner) | ExprKind::Question(inner) => {
            check_expr_references(inner, cx);
        }
        ExprKind::Some(inner) => {
            check_expr_references(inner, cx);
        }
        ExprKind::RecordConstruction {
            type_name, fields, ..
        } => {
            match crate::prelude_record::lookup(&type_name.name, cx.types).as_deref() {
                Some(decl) => {
                    cx.errors
                        .refs
                        .record(type_name.span, SymbolKind::Type, &type_name.name);
                    match &decl.body {
                        TypeBody::Record(r) => {
                            // Field-set validation (missing / unknown / duplicate
                            // / shorthand-in-scope) is shared with the checker's
                            // `check_record_construction` so the two cannot
                            // re-diverge (#711). The value recursion below stays
                            // here — it is the resolver's reference walk.
                            check_record_field_set(
                                type_name,
                                fields,
                                r,
                                expr.span,
                                // A shorthand reads a value binding, so a handler's scope (its
                                // parameters, `by` binder, store cells) is the checker's too: a miss
                                // is reported here as in a `fn` (#711), not deferred (#4719).
                                |n| name_in_scope(n, cx.params, &cx.scopes),
                                cx.errors.errs,
                            );
                            for f in fields {
                                if let Some(v) = &f.value {
                                    check_expr_references(v, cx);
                                }
                            }
                        }
                        TypeBody::Opaque { .. } => {
                            cx.errors.push(opaque_record_construction_error(type_name));
                        }
                        _ => {
                            cx.errors.push(not_a_record_type_error(type_name));
                        }
                    }
                }
                None => cx.errors.push(unknown_type_error(type_name)),
            }
        }
        ExprKind::FieldAccess { receiver, field } => {
            // v0.9: `HttpResult.Variant` qualified nullary variant.
            if let ExprKind::Ident(id) = &receiver.kind
                && !name_in_scope(&id.name, cx.params, &cx.scopes)
                && id.name == "HttpResult"
            {
                // In a handler the checker reports it (see `check_http_result_call`).
                if http_variant(&field.name).is_none() && !cx.defer_names {
                    cx.errors.push(CompileError::new(
                        "bynk.resolve.unknown_static_member",
                        field.span,
                        format!("`HttpResult` has no variant named `{}`", field.name),
                    ));
                }
                return;
            }
            // #2341 (L4): `ErrorStatus.Forbidden` — a `RawError` status, qualified.
            // The checker admits it only as `RawError`'s first argument.
            if let ExprKind::Ident(id) = &receiver.kind
                && !name_in_scope(&id.name, cx.params, &cx.scopes)
                && id.name == "ErrorStatus"
                && !cx.types.contains_key(&id.name)
            {
                if bynk_syntax::ast::error_status(&field.name).is_none() {
                    cx.errors.push(CompileError::new(
                        "bynk.resolve.unknown_static_member",
                        field.span,
                        format!(
                            "`ErrorStatus` has no status named `{}` — the error statuses are the 4xx and 5xx `HttpResult` variants",
                            field.name
                        ),
                    ));
                }
                return;
            }
            // #2622: `RoundingMode.HalfEven` — a `Decimal` `round`/`div` mode,
            // qualified. The checker admits it only as that argument.
            if let ExprKind::Ident(id) = &receiver.kind
                && !name_in_scope(&id.name, cx.params, &cx.scopes)
                && id.name == "RoundingMode"
                && !cx.types.contains_key(&id.name)
            {
                if bynk_syntax::ast::RoundingMode::from_name(&field.name).is_none() {
                    cx.errors.push(CompileError::new(
                        "bynk.resolve.unknown_static_member",
                        field.span,
                        format!(
                            "`RoundingMode` has no mode named `{}` — the modes are {}",
                            field.name,
                            bynk_syntax::ast::RoundingMode::ALL
                                .iter()
                                .map(|m| format!("`{}`", m.name()))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ));
                }
                return;
            }
            // `TypeName.Variant` — qualified nullary variant reference.
            // #1927: not for a local asset that hides an imported type of its
            // name: `logo.url` reads the asset, as the emitted module does.
            if let ExprKind::Ident(id) = &receiver.kind
                && !name_in_scope(&id.name, cx.params, &cx.scopes)
                && !matches!(cx.shadowed.get(&id.name), Some(s) if s.imported == "type" && s.local == "asset")
                && let Some(decl) = cx.types.get(&id.name)
            {
                cx.errors.refs.record(id.span, SymbolKind::Type, &id.name);
                let known_variant = match &decl.body {
                    TypeBody::Sum(s) => s.variants.iter().any(|v| v.name.name == field.name),
                    // #3446: `Cookies.sid.cookie(v)` in a handler names a cookie by a record's field;
                    // the checker types it, and reports one that is no cookie record or no field.
                    TypeBody::Record(_) if cx.defer_names => true,
                    _ => false,
                };
                if !known_variant {
                    cx.errors.push(
                        CompileError::new(
                            "bynk.resolve.unknown_static_member",
                            field.span,
                            format!(
                                "type `{}` has no static method or variant named `{}`",
                                id.name, field.name
                            ),
                        )
                        // Finding #46: cross-file table lookup — see resolver.rs:1029.
                        .with_note("type declared here"),
                    );
                }
            } else {
                check_expr_references(receiver, cx);
            }
        }
        ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            // #2881: `B.Cap.op(…)` on a consumed context's capability that this
            // function's `given` lists; the checker resolves the chain.
            if given_cap_chain(receiver, cx.given, &|n| {
                name_in_scope(n, cx.params, &cx.scopes)
            }) {
                for a in args {
                    check_expr_references(a, cx);
                }
                return;
            }
            if refuse_peek_in_fn(receiver, method, cx) {
                return;
            }
            if check_http_result_call(receiver, method, args, cx) {
                return;
            }
            // v0.20b: `List.empty()` / `Map.empty()` — qualified statics on
            // the built-in collection types (no user declaration to resolve
            // against; the checker owns their typing). v0.22a adds the
            // numeric parse statics, `Int.parse(…)` / `Float.parse(…)`.
            if let ExprKind::Ident(id) = &receiver.kind
                && !name_in_scope(&id.name, cx.params, &cx.scopes)
                && matches!(
                    id.name.as_str(),
                    "List"
                        | "Map"
                        | "Set"
                        | "Int"
                        | "Float"
                        | "Json"
                        | "Yaml"
                        | "Form"
                        | "Duration"
                        | "Instant"
                        | "Stream"
                        | "Bytes"
                        | "Decimal"
                        | "RequestHeaders"
                        | "RequestQuery"
                        | "RequestCookies"
                        | "TokenClaims"
                )
                && !cx.types.contains_key(&id.name)
            {
                let allowed: &[&str] = builtin_static_methods(&id.name).unwrap_or(&[]);
                if !allowed.contains(&method.name.as_str()) {
                    cx.errors
                        .push(unknown_builtin_static_error(&id.name, method, allowed));
                }
                for a in args {
                    check_expr_references(a, cx);
                }
                return;
            }
            // If the receiver is a bare ident of a declared type (and not a
            // local binding), this is a static call: `T.method(args)`.
            // Validate the type/method/variant resolution here. Otherwise
            // recurse into the receiver as a value expression.
            if let ExprKind::Ident(id) = &receiver.kind
                && !name_in_scope(&id.name, cx.params, &cx.scopes)
                && let Some(decl) = cx.types.get(&id.name)
            {
                cx.errors.refs.record(id.span, SymbolKind::Type, &id.name);
                let table = cx.methods.get(&id.name).cloned().unwrap_or_default();
                let is_static_method = table.statics.contains_key(&method.name);
                let is_of_constructor = method.name == "of"
                    && matches!(
                        decl.body,
                        TypeBody::Refined { .. }
                            | TypeBody::RefinedCollection { .. }
                            | TypeBody::Opaque { .. }
                    );
                let is_unsafe_constructor =
                    method.name == "unsafe" && matches!(decl.body, TypeBody::Opaque { .. });
                let is_variant = sum_static_member(decl, &method.name);
                if !(is_static_method || is_of_constructor || is_unsafe_constructor || is_variant) {
                    cx.errors.push(
                        CompileError::new(
                            "bynk.resolve.unknown_static_member",
                            method.span,
                            format!(
                                "type `{}` has no static method or variant named `{}`",
                                id.name, method.name
                            ),
                        )
                        // Finding #46: cross-file table lookup — see resolver.rs:1029.
                        .with_note("type declared here"),
                    );
                }
            } else {
                check_expr_references(receiver, cx);
            }
            for a in args {
                check_expr_references(a, cx);
            }
        }
        ExprKind::Match { discriminant, arms } => {
            check_expr_references(discriminant, cx);
            for arm in arms {
                // Pattern bindings introduce names in the arm body. The
                // type checker validates the pattern against the discriminant
                // type. Resolver pushes a scope with those binding names so
                // body references resolve.
                let mut arm_scope = HashMap::new();
                collect_pattern_bindings(&arm.pattern, &mut arm_scope);
                cx.scopes.push(arm_scope);
                // #1848: the guard, in the arm's pattern scope and before the
                // body, as the checker types it (ADR 0169). Its `is` bindings
                // stay in the guard; they do not flow into the body.
                if let Some(guard) = &arm.guard {
                    check_expr_references(guard, cx);
                }
                match &arm.body {
                    MatchBody::Expr(e) => check_expr_references(e, cx),
                    MatchBody::Block(b) => check_block_references(b, cx),
                }
                cx.scopes.pop();
            }
        }
        ExprKind::Is { value, pattern } => {
            check_expr_references(value, cx);
            // `is` pattern bindings flow through to the truthy branch of
            // an enclosing context; binding scope is handled by the type
            // checker. Resolver doesn't introduce anything here.
            let _ = pattern;
        }
    }
}

/// The names introduced by the `is` tests `expr` proves matched when it
/// evaluates to `when_true` (v0.2 §3.9). Which tests those are is the shared
/// rule in [`crate::narrowing`] (#1654), the one the checker and emitter use.
fn collect_is_binding_names(expr: &Expr, when_true: bool, into: &mut HashMap<String, ()>) {
    for test in crate::narrowing::matched_is_tests(expr, when_true) {
        if let ExprKind::Is { pattern, .. } = &test.kind {
            collect_is_pattern_binding_names(pattern, into);
        }
    }
}

/// The depth-1 names an `is` pattern introduces — a `Variant`'s own flat
/// bindings (`is` supports only flat, depth-1 name bindings, ADR 0169 keeps
/// nesting/guards match-only, matching `gather_pattern_bindings`), or — #474
/// — for an or-pattern, the first alternative's (Rule 2 guarantees every
/// alternative gives a shared name the same type, so any one alternative's
/// names are representative of them all).
fn collect_is_pattern_binding_names(pattern: &Pattern, into: &mut HashMap<String, ()>) {
    match pattern {
        Pattern::Variant { bindings, .. } => {
            for b in bindings {
                if let Some(name) = b.pattern().flat_binder() {
                    into.insert(name.name.clone(), ());
                }
            }
        }
        // #3971: an `as` name binds the whole value, then what its pattern binds.
        Pattern::As { inner, name, .. } => {
            into.insert(name.name.clone(), ());
            collect_is_pattern_binding_names(inner, into);
        }
        Pattern::Record { fields, .. } => {
            for (name, sub) in fields {
                match sub.as_ref().map(Pattern::flat_binder) {
                    None => {
                        into.insert(name.name.clone(), ());
                    }
                    Some(Some(n)) => {
                        into.insert(n.name.clone(), ());
                    }
                    Some(None) => {}
                }
            }
        }
        // #2680: a list pattern's elements that are bare names, and its `..rest`.
        Pattern::List { elems, rest, .. } => {
            for e in elems {
                if let Some(n) = e.flat_binder() {
                    into.insert(n.name.clone(), ());
                }
            }
            if let Some(b) = rest.as_ref().and_then(|r| r.binder.as_ref()) {
                into.insert(b.name.clone(), ());
            }
        }
        Pattern::Or(alts, _) => {
            if let Some(first) = alts.first() {
                collect_is_pattern_binding_names(first, into);
            }
        }
        _ => {}
    }
}

/// Walk a pattern collecting the names it would bind, recursively through
/// nested payload patterns (ADR 0169) — `Some(Ok(x))` binds `x`.
fn collect_pattern_bindings(pattern: &Pattern, into: &mut HashMap<String, ()>) {
    for id in pattern.bound_names() {
        into.insert(id.name.clone(), ());
    }
}

/// Find the unique sum type that owns a given variant name. Returns None
/// if no type owns it; ignores cases of multiple owners (those are
/// reported via `find_ambiguous_variant_owners`).
fn find_unique_variant_owner<'a>(name: &str, cx: &RefCheckCtx<'a, '_>) -> Option<&'a TypeDecl> {
    let owners = find_ambiguous_variant_owners(name, cx);
    if owners.len() == 1 {
        Some(owners[0])
    } else {
        None
    }
}

fn find_ambiguous_variant_owners<'a>(name: &str, cx: &RefCheckCtx<'a, '_>) -> Vec<&'a TypeDecl> {
    bare_variant_owners(name, cx.types, cx.unselected)
        .into_iter()
        .map(|t| t.as_ref())
        .collect()
}

/// The sums a bare variant name may mean (#3536). A sum a braced `consumes`
/// leaves out (`unselected`) is not a candidate beside the sums in scope, so a
/// user's own `Unavailable` is never ambiguous with a standard-library one it
/// did not ask for. It is the answer only when nothing in scope declares the
/// name: such a use resolves and is reported as `bynk.consumes.type_not_selected`.
pub(crate) fn bare_variant_owners<'a>(
    name: &str,
    types: &'a HashMap<String, Arc<TypeDecl>>,
    unselected: &HashSet<String>,
) -> Vec<&'a Arc<TypeDecl>> {
    let (mut in_scope, mut left_out) = (Vec::new(), Vec::new());
    for t in types.values() {
        if let TypeBody::Sum(s) = &t.body
            && s.variants.iter().any(|v| v.name.name == name)
        {
            if unselected.contains(&t.name.name) {
                left_out.push(t);
            } else {
                in_scope.push(t);
            }
        }
    }
    // #3955: the implicit `Ordering` names its variants only where the context
    // says so, so a sum of the author's own that shares `Less`/`Equal`/`Greater`
    // is never ambiguous with it.
    if in_scope.len() > 1 {
        in_scope.retain(|t| !is_prelude_type(t));
    }
    if in_scope.is_empty() {
        left_out
    } else {
        in_scope
    }
}

/// #3955, #4231: whether `t` is a prelude type ([`bynk_std::PRELUDE_TYPES`]), the
/// declaration of a first-party unit a unit reaches without writing `uses`. Its
/// variants resolve only from context (an expected type, the other operand of a
/// comparison, a `match`) unless nothing else in scope declares the name, and it
/// is shared by every context as it is, not rebranded.
pub(crate) fn is_prelude_type(t: &TypeDecl) -> bool {
    bynk_std::PRELUDE_TYPES.iter().any(|p| {
        p.name == t.name.name
            && crate::firstparty::UNITS
                .iter()
                .find(|u| u.name == p.unit)
                .is_some_and(|u| t.span.file == crate::project_model::firstparty_file_id(u))
    })
}

/// #1848: a match-arm guard is resolved like every other expression, in its
/// arm's pattern scope.
#[cfg(test)]
mod guard_resolution_tests {
    use crate::testkit::analyse;

    #[test]
    fn an_unknown_variant_in_a_guard_is_reported_by_the_resolver() {
        analyse(&[(
            "d.bynk",
            "commons d\n\ntype T = enum { A, B }\n\nfn g(n: Int, t: T) -> Int {\n  match n {\n    x if t == T.Zzz => 1\n    _ => 0\n  }\n}\n",
        )])
        .assert_reports("bynk.resolve.unknown_static_member");
    }

    /// True before #1848 too (the checker records it). Pinned so resolving
    /// guards cannot drop or double the reference.
    #[test]
    fn a_function_named_only_in_a_guard_is_a_recorded_reference() {
        let a = analyse(&[(
            "d.bynk",
            "commons d\n\nfn big(n: Int) -> Bool { n > 9 }\n\nfn g(n: Int) -> Int {\n  match n {\n    x if big(x) => 1\n    _ => 0\n  }\n}\n",
        )]);
        a.assert_clean();
        let key = a.resolves_to("d.bynk", "big(x)");
        assert_eq!((key.unit.as_str(), key.name.as_str()), ("d", "big"));
    }

    #[test]
    fn a_guard_reads_its_arm_s_pattern_bindings() {
        analyse(&[(
            "d.bynk",
            "commons d\n\nfn g(o: Option[Int]) -> Int {\n  match o {\n    Some(v) if v > 0 => v\n    _ => 0\n  }\n}\n",
        )])
        .assert_clean();
    }
}

#[cfg(test)]
mod op_annotation_tests {
    use crate::testkit::analyse;

    fn unit(name: &str, annotation: &str) -> String {
        format!(
            "context {name}\n\ncapability Store {{\n  fn load[T: Codable](id: String) -> Effect[Option[T]] {annotation}\n}}\n"
        )
    }

    /// #3458: a first-party unit (under the reserved `bynk` root) may declare
    /// the reply policy, but only as `miss` or `fault`.
    #[test]
    fn a_first_party_operation_takes_only_a_reply_policy() {
        analyse(&[("a.bynk", &unit("bynk.t", "@onUndecodable(skip)"))])
            .assert_reports("bynk.generics.internal_op_annotation");
        analyse(&[("a.bynk", &unit("bynk.t", "@other(miss)"))])
            .assert_reports("bynk.generics.internal_op_annotation");
        analyse(&[("a.bynk", &unit("bynk.t", "@onUndecodable(by: miss)"))])
            .assert_reports("bynk.generics.internal_op_annotation");
    }

    /// #3458: a typed read, a `Codable` parameter in the `Effect` payload, is a
    /// first-party operation's: it resolves cleanly there, and is refused in a
    /// user unit.
    #[test]
    fn a_typed_read_is_first_party_only() {
        let first_party = analyse(&[("a.bynk", &unit("bynk.t", "@onUndecodable(miss)"))]);
        for refused in [
            "bynk.generics.codable_op_return_not_first_party",
            "bynk.generics.internal_op_annotation",
        ] {
            assert!(
                !first_party.categories().contains(&refused),
                "a first-party typed read is accepted, got:\n{}",
                first_party.render()
            );
        }
        analyse(&[("a.bynk", &unit("shop", ""))])
            .assert_reports("bynk.generics.codable_op_return_not_first_party");
    }

    /// A miss is `None`, so it needs an `Option` payload; a typed read returns an `Effect`.
    #[test]
    fn a_miss_needs_an_option_payload_and_a_typed_read_an_effect() {
        let src = "context bynk.t\n\ncapability Store {\n  fn load[T: Codable](id: String) -> Effect[T] @onUndecodable(miss)\n}\n";
        analyse(&[("a.bynk", src)]).assert_reports("bynk.generics.internal_op_annotation");
        let src = "context bynk.t\n\ncapability Store {\n  fn load[T: Codable](id: String) -> Option[T]\n}\n";
        analyse(&[("a.bynk", src)]).assert_reports("bynk.generics.internal_op_annotation");
    }

    /// Two policies are refused, and each valid spelling resolves cleanly.
    #[test]
    fn a_policy_is_declared_once_and_valid_spellings_are_clean() {
        analyse(&[(
            "a.bynk",
            &unit("bynk.t", "@onUndecodable(miss) @onUndecodable(fault)"),
        )])
        .assert_reports("bynk.generics.internal_op_annotation");
        for ok in ["@onUndecodable(miss)", "@onUndecodable(fault)", ""] {
            let a = analyse(&[("a.bynk", &unit("bynk.t", ok))]);
            assert!(
                !a.categories()
                    .contains(&"bynk.generics.internal_op_annotation"),
                "{ok}: {}",
                a.render()
            );
        }
    }

    /// The policy an operation declares: a fault by default, a miss or a fault when written.
    #[test]
    fn the_declared_policy_is_read_back() {
        use crate::checker::codable::{ReplyPolicy, op_reply_policy};
        let policy = |ann: &str| {
            let src = unit("bynk.t", ann);
            let toks = bynk_syntax::lexer::tokenize(&src).unwrap();
            let bynk_syntax::ast::SourceUnit::Context(c) =
                bynk_syntax::parser::parse_unit(&toks, &src).unwrap()
            else {
                panic!("a context")
            };
            let Some(bynk_syntax::ast::CommonsItem::Capability(cap)) = c.items.first() else {
                panic!("a capability")
            };
            op_reply_policy(&cap.ops[0])
        };
        assert_eq!(policy(""), ReplyPolicy::Fault);
        assert_eq!(policy("@onUndecodable(fault)"), ReplyPolicy::Fault);
        assert_eq!(policy("@onUndecodable(miss)"), ReplyPolicy::Miss);
        assert_eq!(policy("@onUndecodable(skip)"), ReplyPolicy::Fault);
    }

    /// A policy on an operation that is not a typed read is refused: it would do nothing.
    #[test]
    fn a_policy_needs_a_typed_read() {
        let src = "context bynk.t\n\ncapability Store {\n  fn f() -> Effect[Option[String]] @onUndecodable(miss)\n}\n";
        analyse(&[("a.bynk", src)]).assert_reports("bynk.generics.internal_op_annotation");
    }

    /// A user unit may not declare one at all.
    #[test]
    fn a_user_operation_takes_no_annotation() {
        analyse(&[("a.bynk", &unit("shop", "@onUndecodable(miss)"))])
            .assert_reports("bynk.generics.internal_op_annotation");
    }
}

#[cfg(test)]
mod consumes_position_tests {
    use super::new_consumes_position;

    fn insert(src: &str, last: Option<&str>, header: &str, braced: bool) -> Option<String> {
        let header_end = src.find(header).unwrap() + header.len();
        let last_end = last.map(|l| src.find(l).unwrap() + l.len());
        let (at, sep) = new_consumes_position(src, last_end, header_end, braced)?;
        Some(format!("{}{sep}X{}", &src[..at], &src[at..]))
    }

    /// A headerless file takes the clause after its header, a blank line away.
    #[test]
    fn a_fragment_gets_a_blank_line_after_its_header() {
        let src = "context a\n\nfn f() -> Int { 1 }\n";
        assert_eq!(
            insert(src, None, "context a", false).unwrap(),
            "context a\n\nX\n\nfn f() -> Int { 1 }\n"
        );
    }

    /// A braced file takes it after the `{`, indented like the first member.
    #[test]
    fn a_braced_file_takes_the_clause_after_the_brace_at_the_members_indent() {
        let src = "suite shop as unit {\n    case \"c\" {\n    }\n}\n";
        assert_eq!(
            insert(src, None, "as unit", true).unwrap(),
            "suite shop as unit {\n    X\n    case \"c\" {\n    }\n}\n"
        );
    }

    /// Beside an existing clause, the new line takes the next line's indent.
    #[test]
    fn a_new_line_follows_the_last_clause_at_the_next_lines_indent() {
        let src = "suite s {\n  uses m\n  case \"c\" { }\n}\n";
        assert_eq!(
            insert(src, Some("uses m"), "suite s", true).unwrap(),
            "suite s {\n  uses m\n  X\n  case \"c\" { }\n}\n"
        );
    }

    /// When the clause is the last line before `}`, that line is the brace, so
    /// the new line has no indent: only cosmetic, and the formatter repairs it.
    #[test]
    fn a_last_clause_before_the_closing_brace_gets_no_indent() {
        let src = "suite s {\n  uses m\n}\n";
        assert_eq!(
            insert(src, Some("uses m"), "suite s", true).unwrap(),
            "suite s {\n  uses m\nX\n}\n"
        );
    }

    /// A braced file whose header is not followed by `{` has no safe place.
    #[test]
    fn a_header_not_followed_by_a_brace_gets_no_position() {
        let src = "suite s as unit\n\ncase \"c\" { }\n";
        assert!(insert(src, None, "as unit", true).is_none());
    }
}

/// #4181: the unknown-type error tells a capability's name from a type's.
#[cfg(test)]
mod unknown_type_note_tests {
    use super::unknown_type_error;
    use bynk_syntax::ast::Ident;
    use bynk_syntax::span::Span;

    fn ident(name: &str) -> Ident {
        Ident {
            name: name.to_string(),
            span: Span::default(),
        }
    }

    #[test]
    fn a_capability_name_gets_the_capability_note_and_a_type_name_does_not() {
        let cap = unknown_type_error(&ident("Clock"));
        assert!(
            cap.notes
                .iter()
                .any(|n| n.contains("`Clock` is a capability, not a type")),
            "{:?}",
            cap.notes
        );
        let ty = unknown_type_error(&ident("Nope"));
        assert!(
            ty.notes.iter().all(|n| !n.contains("is a capability")),
            "{:?}",
            ty.notes
        );
    }
}

#[cfg(test)]
mod own_of_tests {
    use bynk_syntax::{lexer, parser};

    fn codes(source: &str) -> Vec<String> {
        let tokens = lexer::tokenize(source).expect("lex");
        let (commons, _) = parser::parse_with_warnings(&tokens, source).expect("parse");
        super::resolve(commons)
            .err()
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.category.to_string())
            .collect()
    }

    /// #3927: a single-file commons cannot declare a refined type's `of` either.
    #[test]
    fn a_refined_types_own_of_is_refused_in_single_file_mode() {
        let src = "commons demo\n\ntype Slug = String where NonEmpty\n\nfn Slug.of(s: String) -> Option[Slug] {\n\tNone\n}\n";
        assert_eq!(codes(src), vec!["bynk.types.refined_own_of".to_string()]);
        let src = "commons demo\n\ntype Slug = String where NonEmpty\n\nfn Slug.parse(s: String) -> Option[Slug] {\n\tNone\n}\n";
        assert!(codes(src).is_empty());
    }
}

/// #4719: the resolver walks a handler's body as it walks a `fn` body, so the same expression is
/// reported with the same code in either, and once.
#[cfg(test)]
mod handler_body_walk_tests {
    use crate::testkit::analyse;

    const DECLS: &str = "type S = | A | B\n\ntype Tok = opaque String\n\ntype Cnt = { n: Int }\n\n";

    /// The error codes of `body` as the right-hand side of a `let` in a `fn`, a service handler, an
    /// agent handler and a provider operation. The agent is left out when `agent` is false: `self`
    /// is legitimate there.
    fn codes_in_each(expr: &str, agent: bool) -> Vec<(&'static str, Vec<&'static str>)> {
        let unit = |items: String| {
            let src = format!("context app\n\n{DECLS}{items}");
            analyse(&[("app/main.bynk", &src)]).error_categories()
        };
        let mut all = vec![
            (
                "fn",
                unit(format!("fn f() -> Int {{\n  let x = {expr}\n  1\n}}\n")),
            ),
            (
                "service",
                unit(format!(
                    "service s {{\n  on call() -> Effect[Int] by Caller {{\n    let x = {expr}\n    Effect.pure(1)\n  }}\n}}\n"
                )),
            ),
            (
                "provider",
                unit(format!(
                    "capability Cap {{\n  fn go() -> Effect[Int]\n}}\n\nprovides Cap = Impl {{\n  fn go() -> Effect[Int] {{\n    let x = {expr}\n    Effect.pure(1)\n  }}\n}}\n"
                )),
            ),
        ];
        if agent {
            all.push((
                "agent",
                unit(format!(
                    "agent a {{\n  key id: String\n\n  store hits: Cell[Int]\n\n  on call go() -> Effect[Int] {{\n    let x = {expr}\n    Effect.pure(1)\n  }}\n}}\n"
                )),
            ));
        }
        all
    }

    #[test]
    fn the_same_expression_gives_the_same_codes_in_a_fn_and_in_every_handler() {
        for (expr, agent, want) in [
            // (a) `S.C` on a sum with no variant `C`.
            ("S.C", true, vec!["bynk.resolve.unknown_static_member"]),
            // (b) `self` outside a method.
            ("self", false, vec!["bynk.resolve.self_outside_method"]),
            // A record shorthand with no binding of that name in scope.
            ("Cnt { n }", true, vec!["bynk.resolve.unknown_name"]),
            // (c) a record literal of a type that is unknown, not a record, or opaque.
            ("Json { a: 1 }", true, vec!["bynk.resolve.unknown_type"]),
            ("S { a: 1 }", true, vec!["bynk.resolve.not_a_record_type"]),
            (
                "Tok { v: \"a\" }",
                true,
                vec!["bynk.resolve.opaque_record_construction"],
            ),
        ] {
            for (place, got) in codes_in_each(expr, agent) {
                assert_eq!(got, want, "`{expr}` in a {place} reports {want:?}, once");
            }
        }
    }

    /// A handler's own names are in scope: its parameters, the `by` binder, an agent's `self` and
    /// store fields, and a WebSocket handler's `connection`.
    #[test]
    fn a_handlers_own_names_are_in_scope() {
        let src = "context app\n\n\
            type Msg = { text: String }\n\n\
            actor Who { auth = Bearer(secret = \"S\"), identity = String }\n\n\
            service web from http {\n  on GET(\"/x\") (q: String) -> Effect[HttpResult[String]] by w: Who {\n    let a = q\n    let b = w.identity\n    Ok(a)\n  }\n}\n\n\
            type Count = { hits: Int }\n\n\
            agent room {\n  key id: String\n\n  store hits: Cell[Int]\n\n  on call go(n: Int) -> Effect[Int] {\n    let a = self.id\n    let b = hits\n    let c = Count { hits }\n    Effect.pure(n)\n  }\n}\n";
        let r = analyse(&[("app/main.bynk", src)]);
        let errors = r.error_categories();
        assert!(
            errors.iter().all(|c| !c.starts_with("bynk.resolve.")),
            "{errors:?}"
        );
    }
}

/// #5308: the alias the `type_not_selected` fix writes when another clause binds the name.
#[cfg(test)]
mod select_alias_tests {
    use super::{FileConsumes, attach_consumes_fixes};
    use crate::symbols::ConsumedTypeAlias;
    use bynk_syntax::ast::{ConsumesDecl, ConsumesItem, Ident, QualifiedName, Trivia};
    use bynk_syntax::error::CompileError;
    use bynk_syntax::span::Span;
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    /// A fix's title and its edits.
    type Fix = (String, Vec<(Span, String)>);

    fn ident(name: &str) -> Ident {
        Ident {
            name: name.to_string(),
            span: Span::new(0, 0),
        }
    }

    /// `consumes bynk { Refusal }`: the clause that already binds `Refusal`.
    fn bynk_clause() -> ConsumesDecl {
        ConsumesDecl {
            target: QualifiedName {
                parts: vec![ident("bynk")],
                span: Span::new(0, 0),
            },
            alias: None,
            selected: Some(vec![ConsumesItem {
                name: ident("Refusal"),
                alias: None,
            }]),
            span: Span::new(0, 0),
            trivia: Trivia::default(),
            blank_before: false,
        }
    }

    /// Fixes for `hits` (byte range, name, owner, whether it is a bare variant), in a file whose
    /// only clause is `consumes bynk { Refusal }`, with `taken` names in scope and `aliases` as
    /// the unit's `T as U` selections.
    fn fixes(
        hits: &[((usize, usize), &str, &str, bool)],
        taken: &[&str],
        aliases: &HashMap<String, ConsumedTypeAlias>,
    ) -> Vec<Vec<Fix>> {
        let clauses = [bynk_clause()];
        let consumed = BTreeSet::new();
        let file = FileConsumes {
            consumed: &consumed,
            aliases,
            clauses: &clauses,
            insert_at: Some((20, "\n".to_string())),
            suite_braced: None,
        };
        let map: BTreeMap<_, _> = hits
            .iter()
            .map(|(r, n, o, v)| (*r, (n.to_string(), o.to_string(), *v)))
            .collect();
        let errors = hits
            .iter()
            .map(|(r, n, ..)| {
                CompileError::new("c", Span::new(r.0, r.1), format!("{n} is not in scope"))
            })
            .collect();
        let taken = taken.iter().map(|t| t.to_string()).collect();
        attach_consumes_fixes(errors, &map, &file, taken)
            .into_iter()
            .map(|e| {
                e.suggestions
                    .into_iter()
                    .map(|s| (s.message, s.edits))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_clashing_name_is_selected_under_an_alias_and_its_uses_are_rewritten() {
        let out = fixes(
            &[((30, 37), "Refusal", "registry.admission", false)],
            &[],
            &HashMap::new(),
        );
        let [one] = out[0].as_slice() else {
            panic!("one fix: {out:?}")
        };
        assert!(
            one.1
                .iter()
                .any(|(_, t)| t.contains("Refusal as AdmissionRefusal"))
        );
        assert!(
            one.1
                .iter()
                .any(|(s, t)| (s.start, s.end) == (30, 37) && t == "AdmissionRefusal")
        );
    }

    /// A bare variant as long as its sum (`Expired`, `Refusal`) is not a plain use: no fix.
    #[test]
    fn a_bare_variant_as_long_as_its_sum_gets_no_fix() {
        let out = fixes(
            &[
                ((30, 37), "Refusal", "registry.admission", false),
                ((40, 47), "Refusal", "registry.admission", true),
            ],
            &[],
            &HashMap::new(),
        );
        assert!(out.iter().all(Vec::is_empty), "{out:?}");
    }

    #[test]
    fn a_taken_alias_gets_no_fix() {
        let out = fixes(
            &[((30, 37), "Refusal", "registry.admission", false)],
            &["AdmissionRefusal"],
            &HashMap::new(),
        );
        assert!(out.iter().all(Vec::is_empty), "{out:?}");
    }

    /// A unit-wide `T as U` selection is written out as `T as Alias`, as the name is not an export.
    #[test]
    fn a_unit_alias_is_written_from_its_original() {
        let aliases = HashMap::from([(
            "Refusal".to_string(),
            ConsumedTypeAlias {
                target: "registry.admission".to_string(),
                original: "Rejection".to_string(),
            },
        )]);
        let out = fixes(
            &[((30, 37), "Refusal", "registry.admission", false)],
            &[],
            &aliases,
        );
        let [one] = out[0].as_slice() else {
            panic!("one fix: {out:?}")
        };
        assert!(
            one.1
                .iter()
                .any(|(_, t)| t.contains("Rejection as AdmissionRefusal")),
            "{one:?}"
        );
    }
}
