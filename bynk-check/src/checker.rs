//! Type checker and refinement validator (spec §§5–6, v0.1 §4.2, v0.2 §4.2).
//!
//! Operates on a [`ResolvedCommons`]. Walks declarations, validates each
//! refinement against the spec's predicate-base compatibility and combination
//! rules, then type-checks every function and method body.
//!
//! v0.2 extensions:
//! - Record types (compatibility, field access, construction).
//! - Sum types and variant construction (qualified and unqualified).
//! - Methods (instance and static) with UFCS-style call resolution.
//! - Pattern matching with exhaustiveness checking.
//! - The `is` operator with binding flow into truthy contexts.
//! - The built-in generic `Option[T]`.

use std::collections::{BTreeSet, HashMap, HashSet};
#[cfg(debug_assertions)]
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use crate::actors::{BadCredential, CallSitePrincipal};
use crate::builtin_names::map_query;
use crate::builtin_names::methods::*;
use crate::builtin_names::types::*;
use crate::hints::HintSink;
use crate::index::{RefSink, SymbolKind};
use crate::kernel_op::{
    BytesOp, ConnectionOp, DecimalOp, DurationOp, EffectOp, EffectResultOp, FloatOp, HttpResultOp,
    InstantOp, IntOp, KernelOp, ListOp, MapOp, OptionOp, QueryOp, RequestCookiesOp,
    RequestHeadersOp, RequestQueryOp, ResultOp, SecretOp, SetOp, StreamOp, StringOp,
    TestConnectionOp, TokenClaimsOp,
};
use crate::kernel_op::{
    CellStoreOp, IntrinsicNs, LogStoreOp, LogWindowOp, MapStoreOp, SetStoreOp, StaticOp,
    StoreEntryOp, StoreQueryOp, TestConnectionStatic, TestRunStatic,
};
use crate::locals::LocalsSink;
use crate::requirements::{
    Materialize, Requirement, RequirementSink, RequirementSource, StoreKind,
};
use crate::resolver::{MethodTable, ResolvedCommons};
use bynk_syntax::ast::*;
use bynk_syntax::error::{Applicability, CompileError};
use bynk_syntax::span::Span;

/// P6.27 (design/tracks/the-ir.md §6a): re-exported so a checker consumer keying
/// off `expr_types`/`Callee` (both `HashMap<ExprId, _>`, Q2's own settled totality
/// story) can name `ExprId` through `bynk-check` alone, without also depending on
/// `bynk_syntax::ast` directly just to spell this one identity type — the same
/// public-dependency-already-exists shape as `Ty`/`TyId` below.
pub use bynk_syntax::ast::ExprId;

pub mod ai;
pub mod analytics;
pub(crate) mod applied_bounds;
mod call_outcome;
mod calls;
mod cap_bindings;
pub mod codable;
mod collections;
mod cookie_lints;
mod d1;
mod events_emit;
mod let_shadow;
pub mod peek;
mod secret_literal;
pub use d1::{BatchPosition, Conventions, D1DecodeSite, D1SqlSite, RowLink};
pub use int_products::IntProductSite;
pub(crate) mod equality;
pub mod keying;
pub mod ordering;
use equality::EqScope;
mod api_key_calls;
mod effect_more;
pub mod enum_wire;
mod erase;
mod expressions;
mod fragments;
mod html_rewriter_calls;
mod rewriter;
pub mod sql_literal;
mod sql_tag_hint;
pub mod timers;
pub use fragments::{fragment_analysis, fragment_inline_code};
mod int_products;
mod kernel_hint;
mod kernels;
mod linearity;
mod list_basics;
mod list_more;
mod list_par;
mod list_par_with;
pub(crate) mod nested_effect;
pub(crate) mod nested_wrapper;
mod option_discard;
mod page;
mod par;
mod partial_content;
mod pass_through_address;
mod pass_through_calls;
mod pattern_as;
mod pattern_literals;
mod query_more;
mod query_par;
mod refined_range;
mod refinements;
mod result_more;
mod scoped_summary;
mod seed;
mod seed_typed;
mod seed_wire;
mod session_calls;
mod sql_decimal_param;
mod sum_bad_principal;
mod template_calls;
pub(crate) use expressions::empty_range_error;
pub use refinements::refinement_example;
pub use refinements::split_regex_flags;
pub use refinements::{FieldBound, field_bound};
pub(crate) use refinements::{refinement_needs_pin, refinement_needs_pin_without_example};

/// #2869: the first predicate of a refined or opaque `String` type that `value`
/// fails, in the order the emitted boundary checks them (`None` when it holds
/// every one, or when the type carries no refinement). `bynk token` validates a
/// `--sub` against a Bearer actor's identity type with it, so the token it signs
/// is one the seam's own refinement check accepts.
pub fn string_refinement_violation<'a>(
    decl: &'a bynk_syntax::ast::TypeDecl,
    value: &str,
) -> Option<&'a bynk_syntax::ast::PredKind> {
    let refinement = refinements::type_decl_refinement(decl)?;
    refinements::first_failed_predicate(refinement, &ConstLit::Str(value.to_string()))
}
mod decode_kind;
mod regex_ambiguity;
mod response_headers;
mod string_more;
mod tcp_calls;
mod usefulness;
mod validation_rule;
pub mod vector;

use calls::*;
use expressions::*;
pub(crate) use kernels::std_type_decls;
use kernels::*;
use refinements::*;

pub(crate) use calls::extra_headers_authorization_errors;
pub use calls::{
    FnCaps, check_const_decl, check_context_fn, check_event_field_default, check_state_initialiser,
    check_suite_fn,
};
pub(crate) use d1::{is_sql_statement_type, statement_at_boundary};
pub use d1::{row_base_fields, row_bool_fields};
pub use refinements::{
    ZeroValue, absent_field_value, is_zeroable, locale_tag_accepts, locale_tag_pattern, zero_value,
};

// ==== Type representation ====

/// T3.6b (R4.1): the intern table `TyId` is minted from. Owned per
/// `check_record` invocation (design settled in the identity-and-totality
/// track doc §9 before this slice started): created fresh at `check_record`'s
/// entry, threaded through `Ctx`, carried out on `TypedCommons`/`RecordCheck`
/// alongside `expr_types`, and forwarded across the `bynk-check`→`bynk-emit`
/// boundary on `CheckedProgram` (T3.7a/T3.7b already built that seam).
/// Confirmed safe by checking how cross-unit type references actually flow:
/// `compose_unit_symbols` merges `TypeDecl` (immutable AST declarations)
/// across units, never an already-interned `Ty`/`TyId` — every unit
/// re-interns its own `Ty` graph from shared declarations, so `TyId`s are
/// never compared across two different `check_record` invocations.
///
/// **Why [`intern`](Self::intern) takes `&self`, not `&mut self`.** The table
/// is reached from `Ctx`, whose other fields (`expr_types`, `errors`, the
/// sinks) are themselves `&mut` and are routinely live across an interning
/// call — `ctx.tys.intern(…)` inside a loop over `ctx.scopes` is the common
/// shape, not the exception. A `&mut Types` would make the borrow checker,
/// not the type system, the thing every one of the ~200 minting sites is
/// written around. Interior mutability keeps `&'a Types` `Copy`, so a
/// function that needs the table just reads `ctx.tys` once and is done.
///
/// **Why a `Mutex` and `Arc`, not a `RefCell` and `Rc`.** The compiler itself
/// is single-threaded, so a cell would do for `bynk-check` and `bynk-emit` —
/// but the table rides out on `TypedCommons`/`ProjectAnalysis` into
/// `bynk-lsp`, whose `tower-lsp` handlers are `async` and therefore require
/// `Send`. A non-atomic refcount is exactly what `Send` forbids, so the
/// choice is made by the consumer, not by the compiler's own threading. The
/// lock is uncontended in every current caller.
pub struct Types {
    inner: Mutex<TypesInner>,
    /// Which table this is, so [`Types::get`] can reject a foreign `TyId`
    /// whose index happens to be in range — see [`TyId`]'s own note.
    #[cfg(debug_assertions)]
    tag: u32,
}

/// Hands each [`Types`] a distinct [`Types::tag`]. Wrapping is not a
/// correctness problem: it would take 2^32 tables in one process for two to
/// collide, and the guard is a debug-build aid, not a soundness argument.
#[cfg(debug_assertions)]
static NEXT_TABLE_TAG: AtomicU32 = AtomicU32::new(0);

impl Default for Types {
    fn default() -> Self {
        Self {
            inner: Mutex::default(),
            #[cfg(debug_assertions)]
            tag: NEXT_TABLE_TAG.fetch_add(1, Ordering::Relaxed),
        }
    }
}

#[derive(Debug, Default)]
struct TypesInner {
    /// `TyId(i)` resolves to `table[i]`. `Arc` so [`Types::get`] hands back a
    /// handle by refcount bump rather than cloning the node, and so the same
    /// allocation backs both `table` and `index` without storing it twice.
    table: Vec<Arc<Ty>>,
    index: HashMap<Arc<Ty>, TyId>,
    /// #3806: the collection each refined collection (`type Lines = List[Line] where …`) names,
    /// by the type's name. A `Ty::Named { kind: RefinedCollection }` carries no payload, so what it
    /// widens to is looked up here; registered when the type is first resolved
    /// ([`register_refined_collection`]). A name with no entry is nominal: it widens to nothing.
    collection_bases: HashMap<String, TyId>,
}

impl Types {
    pub fn new() -> Self {
        Self::default()
    }

    /// #3806: record the collection the refined collection `name` names (see
    /// `TypesInner::collection_bases`). A later call replaces an earlier one.
    pub fn set_collection_base(&self, name: &str, base: TyId) {
        self.lock().collection_bases.insert(name.to_string(), base);
    }

    /// #3806: the collection the refined collection `name` names, if it has been resolved.
    pub fn collection_base(&self, name: &str) -> Option<TyId> {
        self.lock().collection_bases.get(name).copied()
    }

    /// Intern `ty`, returning its `TyId`. The same `Ty` value (by `Eq`)
    /// always yields the same `TyId` — the property `ty_hash_eq_ord_tests`
    /// (T3.6b's own settling-review prerequisite) pins directly. Dedup is by
    /// the *shallow* `Ty`, which is sound precisely because every recursive
    /// field is already a `TyId`: two structurally-equal types have equal
    /// children ids by induction, so they hash and compare equal here.
    pub fn intern(&self, ty: Ty) -> TyId {
        let mut inner = self.lock();
        if let Some(&id) = inner.index.get(&ty) {
            return id;
        }
        let node = Arc::new(ty);
        let id = TyId {
            idx: inner.table.len() as u32,
            #[cfg(debug_assertions)]
            tag: self.tag,
        };
        inner.table.push(Arc::clone(&node));
        inner.index.insert(node, id);
        id
    }

    /// The node `id` was interned from.
    ///
    /// Panics on a `TyId` minted by a *different* table. That is the one new
    /// failure mode interning introduces, and it is a wiring bug in the
    /// compiler, never something a Bynk program can provoke — so it fails
    /// loudly and by name rather than as a bare index-out-of-bounds. It was
    /// worth the message: this fired twice while T3.6b was being built, both
    /// times a synthesised `TypedCommons` that had been given a table of its
    /// own while its `expr_types` was filled in from another.
    ///
    /// Both of those were the *shorter*-table shape, where a bounds check
    /// alone catches it. The dangerous shape is the other one: a foreign id
    /// that happens to be in range resolves to an unrelated `Ty` and the
    /// caller mis-diagnoses or mis-emits in silence. So in debug builds the
    /// check is identity, not length — [`TyId`] carries its table's tag and
    /// this compares it. Release builds keep the bounds check only, which is
    /// what indexing would have cost anyway.
    pub fn get(&self, id: TyId) -> Arc<Ty> {
        #[cfg(debug_assertions)]
        assert!(
            id.tag == self.tag,
            "bynk internal error (T3.6b, R4.1): {id:?} resolved against a table it was not \
             interned into (this is table {}). A `TyId` is only meaningful in its own `Types` — \
             check that whatever produced this id and whatever is reading it share one table",
            self.tag
        );
        let inner = self.lock();
        match inner.table.get(id.idx as usize) {
            Some(node) => Arc::clone(node),
            None => panic!(
                "bynk internal error (T3.6b, R4.1): {id:?} resolved against a table it was not \
                 interned into (this table holds {}). A `TyId` is only meaningful in its own \
                 `Types` — check that whatever produced this id and whatever is reading it share \
                 one table",
                inner.table.len()
            ),
        }
    }

    /// [`Ty::display`] for an already-interned type.
    pub fn display(&self, id: TyId) -> String {
        self.get(id).display(self)
    }

    /// Number of distinct types interned so far. Exposed for the interner's
    /// own tests (dedup is observable only as "the table did not grow").
    pub fn len(&self) -> usize {
        self.lock().table.len()
    }

    /// The lock, recovered from poisoning. `intern` never panics while
    /// holding it (it only pushes to a `Vec` and a `HashMap`), so a poisoned
    /// lock can only mean an unrelated panic unwound past a live guard —
    /// where the table is still structurally sound.
    fn lock(&self) -> std::sync::MutexGuard<'_, TypesInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl std::fmt::Debug for Types {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Types")
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}

/// T3.6b (R4.1/R4.2): a `Ty`'s identity above the intern table — `Copy`,
/// `Hash`, `Ord`, cheap to pass and compare. Resolved back to a `Ty` only
/// via the [`Types`] table it was interned into (see that type's own doc).
///
/// In debug builds it also carries the tag of the table it came from, so
/// [`Types::get`] can make good on its "interned into another table" promise
/// for a foreign id whose index is merely *in range* — the case a bounds
/// check cannot see, and the one that would otherwise resolve to an
/// unrelated `Ty` in silence. `idx` is declared first so the derived `Ord`
/// still orders by insertion within a table, exactly as it does in release.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TyId {
    idx: u32,
    #[cfg(debug_assertions)]
    tag: u32,
}

impl std::fmt::Debug for TyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[cfg(debug_assertions)]
        return write!(f, "TyId({} of table {})", self.idx, self.tag);
        #[cfg(not(debug_assertions))]
        return write!(f, "TyId({})", self.idx);
    }
}

impl TyId {
    /// The interned node, for the (many) sites that need to look at the
    /// type's shape. Sugar for [`Types::get`], so a `TyId` reads like the
    /// `&Ty` it replaced.
    pub fn get(self, tys: &Types) -> Arc<Ty> {
        tys.get(self)
    }

    /// [`Ty::display`] for this id — the form nearly every diagnostic uses.
    pub fn display(self, tys: &Types) -> String {
        tys.display(self)
    }

    /// True if this is [`Ty::Error`] — the type T3.3b records for an
    /// expression whose typing failed. An editor reading `expr_types` treats
    /// it as "no type" and shows nothing, rather than displaying it — its
    /// display string is a diagnostic placeholder, not a Bynk type.
    pub fn is_error(self, tys: &Types) -> bool {
        matches!(*tys.get(self), Ty::Error)
    }

    /// True if this type is `Effect[_]` (v0.5).
    pub fn is_effect(self, tys: &Types) -> bool {
        tys.get(self).is_effect()
    }

    /// v0.102: true if this type belongs to the closed `Held` kind.
    pub fn is_held(self, tys: &Types) -> bool {
        tys.get(self).is_held()
    }

    /// The underlying base type, if this type widens to one.
    pub fn base(self, tys: &Types) -> Option<BaseType> {
        tys.get(self).base()
    }
}

/// A resolved type.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Ty {
    /// R4.3 measurement probe (not shipped): a real Error variant.
    Error,
    /// #2620 (DECISION A): the bottom type of `unreachable(…)` / `todo(…)` —
    /// an expression that never produces a value. Assignable to every type
    /// and absorbed by every join; never nameable in source.
    Never,
    /// A base type (`Int`, `String`, `Bool`).
    Base(BaseType),
    /// A user-declared named type. `kind` records the declaration's shape
    /// for compatibility / dispatch decisions. `args` holds the applied type
    /// arguments of a generic type (`Paginated[String]` → `args = [String]`);
    /// it is empty for a non-generic type (v0.157, ADR 0183). Substitution,
    /// unification, and display recurse into `args`.
    Named {
        name: String,
        kind: NamedKind,
        args: Vec<TyId>,
    },
    /// `Result[T, E]`.
    Result(TyId, TyId),
    /// `Option[T]`.
    Option(TyId),
    /// `Effect[T]` (v0.5).
    Effect(TyId),
    /// `HttpResult[T]` (v0.9).
    HttpResult(TyId, Option<TyId>),
    /// `QueueResult` — the built-in queue verdict sum (v0.44). Non-generic.
    QueueResult,
    /// `HttpOutcome[T]` — what a `system`-tier case observes when it drives an
    /// http address past the handler's types (#1934): a `Wire(…)` argument, `by
    /// Nobody`, or a method the path declares no handler for. `Rejected(
    /// BoundaryRejection)` when the router or the auth seam refused the request
    /// before the handler ran, `Handled(HttpResult[T])` when it ran. Produced
    /// only by a test-service address; it cannot be written in source.
    HttpOutcome(TyId),
    /// `BoundaryRejection` — why the boundary refused a request before the
    /// handler (#1934), the payload of `HttpOutcome.Rejected`. Non-generic.
    BoundaryRejection,
    /// `Asset` — a static file declared by `asset name = "path"` (#1883,
    /// slice 1a, [DECISION H]). Non-generic; its one field is `.url : String`.
    Asset,
    /// `RequestHeaders` — an HTTP handler's read-only view of the request's
    /// headers (#2341, decision A). Non-generic and opaque, with no wire form.
    RequestHeaders,
    /// `RequestQuery` (#2854) — an HTTP handler's read-only view of the
    /// request's query string.
    RequestQuery,
    /// `RequestCookies` (#3277) — an HTTP handler's read-only view of the
    /// request's `Cookie` header.
    RequestCookies,
    /// `TokenClaims` (#2380, L5) — an `Oidc` actor's verified token claims,
    /// read through its binder's `.claims`.
    TokenClaims,
    /// `List[T]` — built-in immutable list (v0.20b).
    List(TyId),
    /// `Map[K, V]` — built-in immutable map (v0.20b). The key type is
    /// confined to value-keyable types at TypeRef resolution.
    Map(TyId, TyId),
    /// `Set[T]` — built-in immutable set (K6a, #2596). The element type is
    /// confined to the `Map`-key rule at TypeRef resolution.
    Set(TyId),
    /// `Query[T]` — a lazy, by-reference description of a read over agent-local
    /// storage (v0.91, ADR 0115). The inner type is the element a terminal
    /// yields. Built by the lazy combinator vocabulary over a `store` field,
    /// executed by a terminal (`-> Effect[…]`). Non-storable, non-boundary, and
    /// not value-comparable — like `Effect`/`Fn` (ADRs 0031/0030).
    Query(TyId),
    /// `Stream[T]` — a lazy, pull-shaped sequence of values produced over time
    /// (v0.100, real-time track slice 0). The inner type is the element a
    /// terminal yields. Built from a runtime source (`Stream.of` at v1),
    /// transformed by lazy builders (`map`/`take`), drained by a terminal
    /// (`collect -> Effect[List[T]]`). Non-storable, non-boundary, and not
    /// value-comparable — like `Query`/`Effect`/`Fn` (ADRs 0031/0030).
    Stream(TyId),
    /// `Connection[F]` — a held WebSocket connection (v0.102, real-time track
    /// slice 2). `F` is the server→client frame type. The one concrete instance
    /// of the closed `Held` kind (`is_held`). Governed by the linearity
    /// discipline (§2.9): single-owner, mandatory disposal. Non-serialisable,
    /// non-boundary, non-comparable; storable only in `Cell[Option[Connection]]`
    /// / `Map[K, Connection]`.
    Connection(TyId),
    /// `TestConnection[F]` (#3051) — a case-scoped recording handle for a
    /// `from websocket` service's connection. Not held: a case reads what the
    /// server sent (`.sent()`, `.closed()`) and mints the owned `Connection[F]`
    /// an agent receives (`.connection()`). Suite-only; nameable only by the
    /// `TestConnection[F]()` constructor call.
    TestConnection(TyId),
    /// `ValidationError` — built-in error type.
    ValidationError,
    /// `DecodeError` — built-in JSON-decode error type (v0.22b). A uniform
    /// record: `kind`/`path`/`message`, all `String`.
    DecodeError,
    /// `()` — the unit type (v0.5).
    Unit,
    /// v0.45: a verified actor binding (`by name: Actor`). The inner type is
    /// the actor's identity, read as `name.identity`. A boundary-minted, sealed
    /// value — only ever `.identity`-accessed, never constructed or passed.
    Actor(TyId),
    /// v0.52: a resolved multi-actor binding (`by who: A | B`) — an ordered sum
    /// of peer actors. Each member is `(actor name, identity ty)`; the body
    /// `match`es on the resolved actor, each non-unit member binding its
    /// identity directly. Like `Actor`, a sealed boundary value — only ever
    /// matched, never constructed or passed.
    ActorSum(Vec<(String, TyId)>),
    /// `A -> B` — a function type (v0.20a). Effectful iff `ret` is
    /// `Effect[_]` (the structural rule); no separate flag, so there is a
    /// single source of truth.
    Fn { params: Vec<TyId>, ret: TyId },
    /// A function type parameter (v0.20a). Two lives: *rigid* while checking
    /// a generic function's own body (name-equality in `compatible`), and
    /// *flexible* during call-site instantiation, where it is matched by
    /// `unify` and fully eliminated by `substitute` before any `compatible`
    /// runs against argument types. Vars never escape call checking into the
    /// caller's expression types.
    Var(String),
}

/// The shape of a named type — what its declaration looks like.
///
/// `Refined` widens to its base type when used in arithmetic, comparisons,
/// and other operations on the base. `Opaque` does NOT widen — its identity
/// is nominal and the base type is hidden outside the defining commons.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NamedKind {
    /// Refined-base type: widens to the recorded base.
    Refined(BaseType),
    /// Record type.
    Record,
    /// Sum type.
    Sum,
    /// Opaque base type. The base is hidden; identity is purely nominal.
    /// The recorded base is used by the type checker (for `.raw`, `.of`,
    /// `.unsafe`) and by the emitter, but not for compatibility widening.
    Opaque(BaseType),
    /// #3806: a refined collection (`type Lines = List[Line] where MaxLength(100)`): a named
    /// type whose base is a `List`, `Map` or `Set`. The type-level semantics (`.of`, the
    /// inherited kernel, `is`) are slice 2's; until then it is a nominal type with no
    /// base to widen to.
    RefinedCollection,
}

impl Ty {
    /// Display name for diagnostics. Takes the table the type was interned
    /// into (T3.6b): every recursive field is a `TyId` now, so rendering a
    /// nested type is a table read rather than a pointer chase.
    pub fn display(&self, types: &Types) -> String {
        match self {
            // R4.3: a resolution failure already has its own diagnostic at the
            // site that produced this; this string exists only so a *second*
            // diagnostic that happens to mention the type (e.g. a mismatch one
            // level up) reads as "type error" rather than a blank or `unknown`.
            Ty::Error => "<type error>".to_string(),
            Ty::Never => NEVER_DISPLAY.to_string(),
            Ty::Base(b) => b.name().to_string(),
            // #2087: a qualified key reads as the declaration's own name.
            Ty::Named { name, args, .. } if args.is_empty() => {
                crate::symbols::display_type_name(name).to_string()
            }
            Ty::Named { name, args, .. } => format!(
                "{}[{}]",
                crate::symbols::display_type_name(name),
                args.iter()
                    .map(|a| types.display(*a))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Ty::Result(t, e) => {
                format!("Result[{}, {}]", types.display(*t), types.display(*e))
            }
            Ty::Option(t) => format!("Option[{}]", types.display(*t)),
            Ty::Effect(t) => format!("Effect[{}]", types.display(*t)),
            Ty::HttpResult(t, None) => format!("HttpResult[{}]", types.display(*t)),
            Ty::HttpResult(t, Some(e)) => {
                format!("HttpResult[{}, {}]", types.display(*t), types.display(*e))
            }
            Ty::QueueResult => "QueueResult".to_string(),
            Ty::HttpOutcome(t) => format!("HttpOutcome[{}]", types.display(*t)),
            Ty::BoundaryRejection => "BoundaryRejection".to_string(),
            Ty::Asset => "Asset".to_string(),
            Ty::RequestHeaders => "RequestHeaders".to_string(),
            Ty::RequestQuery => "RequestQuery".to_string(),
            Ty::RequestCookies => "RequestCookies".to_string(),
            Ty::TokenClaims => "TokenClaims".to_string(),
            Ty::List(t) => format!("List[{}]", types.display(*t)),
            Ty::Set(t) => format!("Set[{}]", types.display(*t)),
            Ty::Map(k, v) => format!("Map[{}, {}]", types.display(*k), types.display(*v)),
            Ty::Query(t) => format!("Query[{}]", types.display(*t)),
            Ty::Stream(t) => format!("Stream[{}]", types.display(*t)),
            Ty::Connection(t) => format!("Connection[{}]", types.display(*t)),
            Ty::TestConnection(t) => format!("TestConnection[{}]", types.display(*t)),
            Ty::ValidationError => "ValidationError".to_string(),
            Ty::DecodeError => "DecodeError".to_string(),
            Ty::Unit => "()".to_string(),
            Ty::Actor(id) => format!("actor[{}]", types.display(*id)),
            Ty::ActorSum(members) => members
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>()
                .join(" | "),
            Ty::Fn { params, ret } => {
                let params = match params.len() {
                    0 => "()".to_string(),
                    // A single Fn-typed param needs parens to stay readable
                    // under right-associativity.
                    1 if !matches!(&*types.get(params[0]), Ty::Fn { .. }) => {
                        types.display(params[0])
                    }
                    _ => format!(
                        "({})",
                        params
                            .iter()
                            .map(|p| types.display(*p))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                };
                format!("{params} -> {}", types.display(*ret))
            }
            Ty::Var(name) => name.clone(),
        }
    }

    /// True if this type is `Effect[_]`.
    pub fn is_effect(&self) -> bool {
        matches!(self, Ty::Effect(_))
    }

    /// v0.102: true if this type belongs to the closed `Held` kind — a
    /// runtime-managed resource governed by the linearity discipline (§2.9).
    /// The one instance at v1 is `Connection[F]`; the single extension point
    /// for future held types (file handles, DB connections).
    pub fn is_held(&self) -> bool {
        matches!(self, Ty::Connection(_))
    }

    /// v0.102: for a `Held` type, the held element it wraps (the frame type of a
    /// `Connection[F]`). Used by the storage-admission rules to look through an
    /// `Option[Connection]` value.
    pub fn held_inner(&self) -> Option<TyId> {
        match self {
            Ty::Connection(t) => Some(*t),
            _ => None,
        }
    }

    /// The underlying base type, if this type widens to a base type.
    /// Opaque types deliberately do NOT widen — that's the whole point of
    /// the opacity — so `Ty::Named { kind: Opaque(_), .. }` returns None.
    pub fn base(&self) -> Option<BaseType> {
        match self {
            Ty::Base(b) => Some(*b),
            Ty::Named {
                kind: NamedKind::Refined(b),
                ..
            } => Some(*b),
            _ => None,
        }
    }

    /// The payload `T` of an `Option[T]`, or `None` for any other type.
    pub fn as_option(&self) -> Option<TyId> {
        match self {
            Ty::Option(t) => Some(*t),
            Ty::Error
            | Ty::Never
            | Ty::Base(..)
            | Ty::Named { .. }
            | Ty::Result(..)
            | Ty::Effect(..)
            | Ty::HttpResult(..)
            | Ty::QueueResult
            | Ty::HttpOutcome(..)
            | Ty::BoundaryRejection
            | Ty::Asset
            | Ty::RequestHeaders
            | Ty::RequestQuery
            | Ty::RequestCookies
            | Ty::TokenClaims
            | Ty::List(..)
            | Ty::Map(..)
            | Ty::Set(..)
            | Ty::Query(..)
            | Ty::Stream(..)
            | Ty::Connection(..)
            | Ty::TestConnection(..)
            | Ty::ValidationError
            | Ty::DecodeError
            | Ty::Unit
            | Ty::Actor(..)
            | Ty::ActorSum(..)
            | Ty::Fn { .. }
            | Ty::Var(..) => None,
        }
    }

    /// The element `T` of a `List[T]`, or `None` for any other type.
    pub fn as_list(&self) -> Option<TyId> {
        match self {
            Ty::List(t) => Some(*t),
            Ty::Error
            | Ty::Never
            | Ty::Base(..)
            | Ty::Named { .. }
            | Ty::Result(..)
            | Ty::Option(..)
            | Ty::Effect(..)
            | Ty::HttpResult(..)
            | Ty::QueueResult
            | Ty::HttpOutcome(..)
            | Ty::BoundaryRejection
            | Ty::Asset
            | Ty::RequestHeaders
            | Ty::RequestQuery
            | Ty::RequestCookies
            | Ty::TokenClaims
            | Ty::Map(..)
            | Ty::Set(..)
            | Ty::Query(..)
            | Ty::Stream(..)
            | Ty::Connection(..)
            | Ty::TestConnection(..)
            | Ty::ValidationError
            | Ty::DecodeError
            | Ty::Unit
            | Ty::Actor(..)
            | Ty::ActorSum(..)
            | Ty::Fn { .. }
            | Ty::Var(..) => None,
        }
    }

    /// The payload `T` of an `Effect[T]`, or `None` for any other type.
    pub fn as_effect(&self) -> Option<TyId> {
        match self {
            Ty::Effect(t) => Some(*t),
            Ty::Error
            | Ty::Never
            | Ty::Base(..)
            | Ty::Named { .. }
            | Ty::Result(..)
            | Ty::Option(..)
            | Ty::HttpResult(..)
            | Ty::QueueResult
            | Ty::HttpOutcome(..)
            | Ty::BoundaryRejection
            | Ty::Asset
            | Ty::RequestHeaders
            | Ty::RequestQuery
            | Ty::RequestCookies
            | Ty::TokenClaims
            | Ty::List(..)
            | Ty::Map(..)
            | Ty::Set(..)
            | Ty::Query(..)
            | Ty::Stream(..)
            | Ty::Connection(..)
            | Ty::TestConnection(..)
            | Ty::ValidationError
            | Ty::DecodeError
            | Ty::Unit
            | Ty::Actor(..)
            | Ty::ActorSum(..)
            | Ty::Fn { .. }
            | Ty::Var(..) => None,
        }
    }

    /// The `(T, E)` of a `Result[T, E]`, or `None` for any other type.
    pub fn as_result(&self) -> Option<(TyId, TyId)> {
        match self {
            Ty::Result(ok, err) => Some((*ok, *err)),
            Ty::Error
            | Ty::Never
            | Ty::Base(..)
            | Ty::Named { .. }
            | Ty::Option(..)
            | Ty::Effect(..)
            | Ty::HttpResult(..)
            | Ty::QueueResult
            | Ty::HttpOutcome(..)
            | Ty::BoundaryRejection
            | Ty::Asset
            | Ty::RequestHeaders
            | Ty::RequestQuery
            | Ty::RequestCookies
            | Ty::TokenClaims
            | Ty::List(..)
            | Ty::Map(..)
            | Ty::Set(..)
            | Ty::Query(..)
            | Ty::Stream(..)
            | Ty::Connection(..)
            | Ty::TestConnection(..)
            | Ty::ValidationError
            | Ty::DecodeError
            | Ty::Unit
            | Ty::Actor(..)
            | Ty::ActorSum(..)
            | Ty::Fn { .. }
            | Ty::Var(..) => None,
        }
    }

    /// The base type a scalar-shaped type is made of: a base type itself, or a
    /// refined or opaque named type over one. [`Ty::base`] is the same question
    /// minus the opaque case, which does not widen.
    pub fn scalar_base(&self) -> Option<BaseType> {
        match self {
            Ty::Base(b) => Some(*b),
            Ty::Named {
                kind: NamedKind::Refined(b) | NamedKind::Opaque(b),
                ..
            } => Some(*b),
            Ty::Named {
                kind: NamedKind::Record | NamedKind::Sum | NamedKind::RefinedCollection,
                ..
            }
            | Ty::Error
            | Ty::Never
            | Ty::Result(..)
            | Ty::Option(..)
            | Ty::Effect(..)
            | Ty::HttpResult(..)
            | Ty::QueueResult
            | Ty::HttpOutcome(..)
            | Ty::BoundaryRejection
            | Ty::Asset
            | Ty::RequestHeaders
            | Ty::RequestQuery
            | Ty::RequestCookies
            | Ty::TokenClaims
            | Ty::List(..)
            | Ty::Map(..)
            | Ty::Set(..)
            | Ty::Query(..)
            | Ty::Stream(..)
            | Ty::Connection(..)
            | Ty::TestConnection(..)
            | Ty::ValidationError
            | Ty::DecodeError
            | Ty::Unit
            | Ty::Actor(..)
            | Ty::ActorSum(..)
            | Ty::Fn { .. }
            | Ty::Var(..) => None,
        }
    }
}

/// P6.0 (design/tracks/the-ir.md §6, #1139): a resolved classification of a
/// call-shaped expression, recorded once by the checker's own dispatch
/// (`checker::calls`) rather than re-derived by each later consumer —
/// closing R6.10's duplicated-classification gap between `bynk-check` and
/// `bynk-emit`'s `lower_method_call`/`lower_call`.
///
/// Adapted to the identity handles this checker already has (Decision A,
/// ADR 0333, `the-ir-callee-in-bynk-check`) rather than the reference
/// document's `DefId`/`LocalId`/`VariantId`/`OpId` arena — none of which
/// exists here, since the `Resolve` phase that would mint them was never
/// built (`project-model.md` §3.4 deferred it to phase 8).
/// `Arc<FnDecl>`/`Arc<TypeDecl>` are already-cheap resolved handles
/// (`ResolvedCommons::fns`/`types`); every other variant's identity is a
/// name, exactly as the checker already keys capabilities, store fields,
/// units, and agents.
///
/// Recorded at each dispatch decision as soon as it is known — including on
/// an error sub-branch (an arity mismatch, an undeclared capability) — since
/// the *kind* of call is fixed by dispatch, not by whether it went on to
/// type-check cleanly.
#[derive(Debug, Clone)]
pub enum Callee {
    /// A free function call. The `Vec<TyId>` is the call's comparator witnesses
    /// (constrained-generics slice 1): the type argument of each `Ord`-bounded
    /// type parameter of the callee, in [`codable::witness_list`] order.
    /// Empty for a callee with no `Ord` bound, which is almost every call.
    Fn(Arc<FnDecl>, Vec<TyId>),
    /// A generic function with `Ord` bounds named as a value (`xs.map(max)`),
    /// instantiated at the reference: its witnesses, as for [`Callee::Fn`].
    FnValue(Arc<FnDecl>, Vec<TyId>),
    /// Applying a function-typed local or parameter (`f(x)` where `f` is in
    /// scope, not declared). No stable id exists for a local beyond its
    /// name — the reference's `LocalId` presumes the same `Resolve` phase
    /// Decision A declines to build here.
    Value(String),
    /// Sum-variant construction, bare (`Some(x)`) or qualified
    /// (`Opt.Some(x)`).
    Ctor { sum: Arc<TypeDecl>, tag: String },
    /// `T.of(value)` — the refined/opaque runtime constructor.
    Refine(Arc<TypeDecl>),
    /// #4560: `E.fromWireName(text)` on an enum `E`: the variant whose wire name is `text`, or `None`.
    EnumFromWireName(Arc<TypeDecl>),
    /// `T.unsafe(value)` — the opaque constructor, defining-unit only.
    Unsafe(Arc<TypeDecl>),
    /// A user-declared static method (`Type.method(...)`). The `Vec<TyId>` is
    /// the call's witnesses, as for [`Callee::Fn`] (constrained generics
    /// slice 4); empty for a static on a non-generic type.
    Static(Arc<FnDecl>, Vec<TyId>),
    /// A user-declared instance method (UFCS), generic or not. The `Vec<TyId>`
    /// is the call's comparator witnesses, as for [`Callee::Fn`].
    Method(Arc<FnDecl>, Vec<TyId>),
    /// A built-in method on a value — the collection/query/stream/
    /// connection/numeric/duration/instant/bytes/string/option/result/
    /// effect kernels, including the refined-receiver fallback (ADR 0168).
    /// `recv` is the receiver's own checked type; `op` is the resolved
    /// operation on it (#3164), so a consumer matches on the enum rather than
    /// on the method's spelling.
    Kernel { recv: TyId, op: KernelOp },
    /// #3386: `Actor.issue(identity)` / `Actor.expire()` on a local `SignedCookie`
    /// actor: the session cookie the actor mints, or its matching deletion.
    /// `issue` reads the `Clock` and is an `Effect`; `expire` is pure.
    ///
    /// `seam` is the actor's cookie contract, read where the actor is declared, which may be
    /// another file of the context than the one the call is lowered in.
    SignedCookie {
        actor: String,
        issue: bool,
        seam: Box<crate::actors::SignedCookieSeam>,
    },
    /// #3938: `Actor.revokeAll(identity)` on a `SignedCookie` actor with `sessions = true`: end
    /// every session of the identity in its session agent. An `Effect[()]`.
    SessionRevokeAll {
        actor: String,
        seam: Box<crate::actors::SignedCookieSeam>,
    },
    /// #3939: `Actor.mint(identity, label)` on a local `ApiKey` actor: make, store and answer a key
    /// once. An `Effect[Result[ApiKeySecret, TooManyKeys]]`.
    ApiKeyMint { actor: String },
    /// #3939 (slice 2): `list`, `revoke` or `revokeAll` on a local `ApiKey` actor, which call its
    /// generated `<Actor>KeyOwner`. `member` is the member's name.
    ApiKeyMember { actor: String, member: String },
    /// #3939: `ApiKey.equal(a, b)`, the generated key store's constant-time digest comparison,
    /// reachable only from the agents generated for an `ApiKey` actor. An `Effect[Bool]`.
    ApiKeyEqual,
    /// Typed HTML (#3927, slice 1): `shell.fill(fields)` on the template
    /// `template`: its emitted function, applied to the fields record.
    TemplateFill { template: String },
    /// #3927: an `html"…"` fragment, with the treatment each hole gets, in order.
    HtmlLit(Vec<crate::templates::Treatment>),
    /// The sql-prefix track (#5492): a `sql"…"` literal, with what each hole binds, in order.
    SqlLit(Vec<sql_literal::SqlHole>),
    /// `q.asD1()`, `q.asPostgres()` or `q.asMySql()` on a `Sql`: the statement record it lowers to
    /// for that backend.
    SqlAsStatement(sql_literal::Backend),
    /// #3927: `Html.unsafe(markup, reason)`, the one raw door to `Html`, listed by
    /// `bynk check --unsafe-html`.
    HtmlUnsafe(crate::templates::UnsafeSite),
    /// #5572: an `Int` or `Duration` multiplication whose operands do not keep it in range, listed
    /// by `bynk check --int-overflow`. Not call-shaped; lowering ignores it.
    IntProduct(IntProductSite),
    /// #3446: `Record.field.cookie(value)` / `Record.field.expire()` on a cookie record: the
    /// `Cookie` the field's decoder reads back (named by its wire name, valued by the decoder's
    /// leaf rules), or its matching deletion.
    CookieField {
        record: String,
        field: String,
        expire: bool,
    },
    /// A built-in static constructor with no declaring type — `List.empty`,
    /// `Map.empty`, `Int.parse`/`Float.parse`, `Duration.millis`,
    /// `Instant.fromEpochMillis`, `Bytes.fromUtf8`/`fromBase64`/`empty`,
    /// `Json.decode`/`encode`, `Stream.of`.
    ///
    /// `ns` and `op` (1A.33, Decision B) are closed: built only for a method the namespace
    /// has, so an unknown method gets no callee. Build one with [`Callee::intrinsic`].
    Intrinsic {
        ns: crate::kernel_op::IntrinsicNs,
        op: crate::kernel_op::StaticOp,
    },
    /// #2620: `unreachable(msg)` / `todo(msg)` — the ambient built-ins that
    /// fault when evaluated. `kind` is the runtime fault kind (`Unreachable` /
    /// `Todo`); the call's type is [`Ty::Never`].
    Fault { kind: &'static str },
    /// A same-context capability operation call (`Cap.op(...)`). `wire` is set
    /// for an operation with `Codable` parameters: how the call encodes them.
    Capability {
        cap: String,
        op: String,
        wire: Option<Arc<codable::CapEncoding>>,
        /// 1A.33 (Decision A): which first-party capability this is, when it is
        /// bynk's own ([`crate::firstparty::resolve`]); `None` for any other
        /// capability, including a same-named one from another unit (#934).
        first_party: Option<crate::firstparty::FirstPartyCap>,
        /// #4113: for bynk's own `Events.emit`, the event the call emits: its type argument,
        /// written or inferred from the argument, once the owner check has accepted it. The one
        /// place the emitter and the architecture model read the emitted event from.
        event: Option<String>,
        /// #4382: for a generic operation, the type arguments the call resolved to, in the
        /// operation's declaration order (written, then inferred, #4116). Empty otherwise. A
        /// test build keys a `stub` and an observation on the leading ones.
        type_args: Vec<TyId>,
        /// The sql-prefix track (#5492): for a derived `D1` call whose statement is a `Sql`, the
        /// statements the project phase prepares against the migrations: one for `all`, `first`
        /// and `run`, one per element of a `batch` list literal. Empty for any other call.
        sql_sites: Vec<Box<d1::D1SqlSite>>,
        /// For a call whose statement is a `Sql`, the backend that consumes it, so the emitter
        /// lowers the statement to that backend's text and values. `None` for any other call.
        sql_backend: Option<sql_literal::Backend>,
    },
    /// #2865: `Cap.select[T](tail, params)` / `Cap.firstAs[T](tail, params)` on
    /// a derived `D1` instance. Not a declared operation: the compiler writes
    /// `sql` (the column list from the row `T`, then the literal tail) and
    /// lowers over `all`/`first` and the `decodeSql` codec.
    D1Select {
        cap: String,
        row: TyId,
        sql: String,
        first: bool,
        /// Hyperdrive H3 (#3320): the instance is a `Postgres` one, so the
        /// read decodes with Postgres' rules and fails as a `PgReadError`.
        pg: bool,
        /// Hyperdrive H5 (#3322): the instance is a `MySql` one: the read
        /// quotes columns with backticks, decodes MySQL's text forms (the
        /// Postgres pass over `Int` fields) and fails as a `MySqlReadError`.
        mysql: bool,
        /// The sql-prefix track (#5492): the tail was a `Sql`, so the call is `select[T](tail)`
        /// and the values bound are its holes', which the emitter reads out of the value.
        sql_tail: bool,
        /// For a `Sql` tail fixed at compile time, the composed statement the project phase
        /// prepares against the migrations.
        sql_site: Option<Box<d1::D1SqlSite>>,
    },
    /// #4105: `Cap.writeValue[T](value)` on a derived `Analytics` instance. Not a declared
    /// operation: the emitter lowers it over `write(DataPoint)` from `mapping`, which the checker
    /// computed from the record `T`.
    AnalyticsWrite {
        cap: String,
        /// The record written, which `AnalyticsSql.select[T]` reads back from.
        record: String,
        mapping: analytics::AnalyticsMapping,
        /// The record's declaration (else the call), where the schema lock reports a mapping that changed.
        span: Span,
    },
    /// #4105: `AnalyticsSql.select[T](Instance, tail, params)`. The compiler writes the `SELECT`
    /// list from `row` and the instance's written record, so `sql` is filled once the unit has
    /// been checked (`analytics::resolve_selects`); `None` before that, and when it is refused.
    AnalyticsSelect {
        /// The `Analytics` instance whose dataset is read.
        cap: String,
        row: TyId,
        /// The literal after the select list (it starts at `FROM`, or at a comma that continues
        /// the list).
        tail: String,
        /// Names the tail defines with `AS`, which a read field may take instead of a column.
        aliases: Vec<String>,
        sql: Option<String>,
        /// The tail is one `Sql` (its holes the parameters, `$1…`), so the statement ends at
        /// `body_at` and the rest is the tail's own text, lowered when the call runs.
        sql_tail: bool,
        /// Where the compiler's `SELECT …` head ends in `sql`.
        body_at: usize,
        span: Span,
    },
    /// #4099: `Ai.generateValue[T](model, request)`. The compiler writes `T`'s JSON Schema
    /// (`schema`, compact JSON) into the call, and the reply is decoded as `value`.
    AiGenerateValue {
        value: TyId,
        schema: String,
        /// `schema` is `T`'s inside `{"value": …}` (`T` is not a record), which the call unwraps.
        wrapped: bool,
        /// The type argument, which names `T` where the editor shows the schema.
        span: Span,
    },
    /// #4101: `Cap.queryValue[M](vector, options)` or `Cap.getByIdsValue[M](ids)` on a derived
    /// `Vectorize` instance: the text operation, then each match's metadata read as `meta` on its own.
    VectorValueRead {
        cap: String,
        meta: TyId,
        /// `getByIdsValue` (over `getByIds`), not `queryValue` (over `query`).
        by_ids: bool,
    },
    /// #3070: a literal SQL statement of a derived `D1` instance, recorded under
    /// the *SQL argument's* id (not the call's, which keeps its own entry), so
    /// the project phase can prepare it against the binding's migrations.
    D1Sql(d1::D1SqlSite),
    /// #3147: `D1.peek(<participant>.<Cap>)`. The case holds a capability over
    /// the participant's test database, on the `binding` of its `env`, as
    /// `deps.<local>`; calls on the handle are capability calls on `local`.
    D1Peek {
        participant: String,
        binding: String,
        local: String,
    },
    /// #5191: a sum variant written in a typed `seed`'s value (`Leaf` or `Leaf { n: 1 }`), recorded on
    /// the variant's expression: the key the stored JSON tags it under (`None` is the default `kind`).
    SeedVariant { discriminator: Option<String> },
    /// #5191: the value of a typed `seed` field that is a `store Map` (not a `Cell` holding a `Map`):
    /// stored as an object keyed by the key text, not as the array of entries.
    SeedStoreMap,
    /// #5157: `seed <participant>.<Agent>(key) raw …` in a `system` case: the instance is seeded on
    /// the participant's own Durable Object namespace `binding`, in its `env`. Recorded under the
    /// instance expression's id.
    AgentSeed {
        participant: String,
        binding: String,
        /// The agent's `@jurisdiction` (#3819): its instances live in that restricted namespace.
        jurisdiction: Option<String>,
    },
    /// #3563: `D1.seed(<participant>.<Cap>)`. As [`Callee::D1Peek`], but the
    /// handle writes: it is the participant's own database (not its read-only
    /// view), and its calls are the capability's `run` and `batch`.
    D1Seed {
        participant: String,
        binding: String,
        local: String,
    },
    /// #3139: a `Json.decodeSql[T](x)` whose `x` is the rows of a literal D1 read,
    /// recorded under the argument's id, so the project phase can check `T`'s
    /// fields against the statement's result columns.
    D1Decode(d1::D1DecodeSite),
    /// A cross-context capability operation call (`B.Cap.op(...)` /
    /// `Alias.Cap.op(...)`).
    CrossCap {
        unit: String,
        cap: String,
        op: String,
        wire: Option<Arc<codable::CapEncoding>>,
        /// 1A.33 (Decision A): which first-party capability `unit.cap` is, when it is
        /// bynk's own.
        first_party: Option<crate::firstparty::FirstPartyCap>,
    },
    /// A cross-context service call (`B.service(...)` / `Alias.service(...)`).
    Cross { unit: String, service: String },
    /// `AgentName(key)` — agent instance construction. No slot exists for
    /// this in the reference's own `Callee` taxonomy (Part 6.5 only names
    /// handler dispatch); added here since this slice covers every call
    /// shape `check_call` dispatches, not only the ones the reference
    /// anticipated.
    AgentInit(String),
    /// `agent.handler(args)` — agent handler dispatch.
    Agent { agent: String, handler: String },
    /// #3931: `self.erase()` in an agent handler — the instance's stored state is deleted when the
    /// handler commits, instead of the handler's other writes.
    AgentErase,
    /// #5733: `self.timers.<timer>(…).<op>(…)` in an agent handler — a change to the instance's
    /// schedule, stored when the handler commits.
    AgentTimer {
        agent: String,
        timer: String,
        op: timers::TimerOp,
    },
    /// #5733: the call a `case`'s `fire` runs, `Agent(key).<timer>(…)`.
    TimerFire { agent: String, timer: String },
    /// A test-body service address (`svc.call`/`svc.<VERB>("/path", …)`/
    /// `svc.schedule(...)`/`svc.message(...)`). `check_test_service_address`
    /// always returns `None` by design (the runner recovers the outcome
    /// type at runtime) — this classification exists purely for a later
    /// consumer (e.g. go-to-definition on the address), not typing.
    /// `extra_headers` (#2910): a trailing `RequestHeaders` argument sent to a
    /// route that declares no `headers:` parameter — a `system`-tier-only form.
    ///
    /// `address` (1A.33, Decision D) is typed: where the address is aimed.
    TestService {
        service: String,
        address: HandlerAddress,
        extra_headers: bool,
    },
    /// #1883, slice 3: `svc.GET(asset)` in a test body — an asset fetch,
    /// answered by the asset tier rather than a handler. Its own variant
    /// (review of #1922) so no route address can be mistaken for it.
    TestAssetFetch { service: String },
    /// An effectful `<field>.<op>(…)` storage operation on a `store`
    /// `Map`/`Set`/`Cache`/`Log`/`Cell` field — R6.5's own named target
    /// (P6.2, #1143): a mutation detector keyed on this variant, not a
    /// receiver's bare name, cannot miss a mutation reached through a
    /// non-`Ident` receiver or false-negative on a shadowed local, the
    /// defect class `block_writes_state`'s `mutating_op` still carries.
    /// `field` is the store field's own name (no `FieldId` arena exists —
    /// same adaptation `check_store_*_op`'s own lookups already use). Note
    /// this is recorded *outside* `calls.rs`'s six functions — the
    /// store-field ladder lives directly in `checker.rs`'s own `type_of`,
    /// never reaching any of them — extending P6.0's own recording surface
    /// past the boundary its "Done when" deliberately drew.
    ///
    /// `op` (1A.33, Decision C) is typed, built only for an operation the field's kind has.
    Store {
        field: String,
        op: crate::kernel_op::StoreEntryOp,
    },
    /// A query builder/terminal call that *lifts* a bare `store` `Map`/`Log`
    /// field into a lazy `Query[V]` (`is_query_op`'s own gate,
    /// `checker.rs`'s `type_of`) — R6.12's own named target (P6.2, #1143).
    /// `field` names the store field being lifted — without it, a chain
    /// rooted at this call (`orders.filter(p).count()`) would carry no
    /// identity for `orders` anywhere in the classification, the same
    /// information loss R6.5 exists to close on the write side. `role` is
    /// read back from the checker's own typing decision for this exact call
    /// (`Ty::Query(_)` result ⇒ `Builder`, anything else ⇒ `Terminal`), not
    /// a second name-list classifier alongside `is_query_op`'s. A *chained*
    /// builder/terminal call on an already-`Query`-typed receiver
    /// (`.filter(p).count()`'s own `.count()`) is not this variant — it
    /// reaches `check_method_call`'s ordinary kernel dispatch and is
    /// `Callee::Kernel` already (P6.0); `Query` here exists only because the
    /// lift call's own outer expression never passes through any of
    /// `calls.rs`'s six functions to get one.
    ///
    /// `op` (1A.33, Decision C) is typed.
    Query {
        field: String,
        op: crate::kernel_op::StoreQueryOp,
        role: QueryRole,
    },
    /// #2617: a bare name that resolves to a `const` (one of this unit's, a
    /// sibling file's or a `uses`d commons'), not a local of the same name.
    /// Not call-shaped in the source, but emitted as one: each constant is a
    /// hoisted, cached function (`Name()`), so the lowering must know which
    /// idents name a constant, and only the checker's scope walk can tell a
    /// constant from a local that shadows it. Recorded like the bare
    /// `HttpResult` variant reference (`Callee::Intrinsic`).
    ///
    /// #3108: when the name is a D1 call's SQL argument, the second field keeps
    /// that statement's [`Callee::D1Sql`] site, which this entry would
    /// otherwise replace (one id, one entry), so the constant's SQL is still
    /// prepared.
    Const(String, Option<Box<d1::D1SqlSite>>),
    /// 1A.33: what a call-site principal clause (`by Nobody`, `by Forged`, `by User("bob")`)
    /// is, recorded under the clause's own [`CallSiteActor::id`]. Not call-shaped: it is the
    /// one place the reserved principal names are classified, for the checker's own rules
    /// and the emitter alike.
    Principal(crate::actors::CallSitePrincipal),
}

impl Callee {
    /// The D1 statements this callee carries, which the project phase prepares against the
    /// migrations: a literal's own site, a constant's, and the `Sql` statements of a `D1` call.
    pub fn d1_sites(&self) -> Vec<&d1::D1SqlSite> {
        match self {
            Callee::D1Sql(site) => vec![site],
            Callee::Const(_, Some(site)) => vec![&**site],
            Callee::Capability { sql_sites, .. } => sql_sites.iter().map(|s| &**s).collect(),
            Callee::D1Select { sql_site, .. } => sql_site.iter().map(|s| &**s).collect(),
            _ => Vec::new(),
        }
    }

    /// A static-intrinsic callee for the resolved operation `op`.
    pub fn intrinsic(op: crate::kernel_op::StaticOp) -> Callee {
        Callee::Intrinsic { ns: op.ns(), op }
    }
}

/// Where a test-body service address (`svc.call(…)`, `svc.GET("/p")`,
/// `svc.schedule("*/5 * * * *")`, `ws.open(…)`) is aimed: the typed form of
/// [`Callee::TestService`]'s `address` string (1A.33, Decision D).
///
/// The checker first records the kind of address as soon as the method is known
/// (a verb with no path yet, a schedule with no expression yet) and then enriches
/// it once the route or expression is read, so those fields are optional.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandlerAddress {
    /// `svc.call(…)`: the `on call` handler.
    Call,
    /// `svc.<VERB>(path, …)`: an `on http` handler, matched by its route once `path` is known.
    /// #3752 (D20): `request` is, for an `ANY` route, where its `InboundRequest` goes,
    /// which the address builds from the method sent and the inbound headers (not from an
    /// argument).
    Http {
        verb: bynk_syntax::ast::HttpMethod,
        path: Option<String>,
        /// The envelope-refinement track (S6): the discriminator of the addressed handler, which
        /// the case's `by` names, on a route several handlers share.
        arm: Option<String>,
        request: Option<PassThroughRequest>,
    },
    /// `svc.schedule(expr, …)`: a cron handler, matched by its schedule once `expr` is known.
    /// #3874: `param` is the position among the handler's parameters of its
    /// `CronSchedule` one, which the address fills from `expr` (not from an argument).
    Schedule {
        expr: Option<String>,
        param: Option<usize>,
    },
    /// `svc.message(msg)`: the queue `on message` handler. #3880: `delivery` is the position
    /// among the handler's parameters of its `QueueDelivery` one, which the address fills from
    /// its optional second argument, or from the default delivery.
    Message { delivery: Option<usize> },
    /// `svc.batch(messages)` / `svc.batch(messages, deliveries)`: the queue `on batch` handler
    /// (queue-batch-handler track, #3882).
    Batch,
    /// `svc.event(payload, …)`: the `on event` handler.
    Event,
    /// `svc.trace(events)`: a `from tail` service's `on trace` handler (#3517).
    Trace,
    /// A WebSocket lifecycle address on a `TestConnection`.
    Ws(WsAddress),
}

impl HandlerAddress {
    /// A `schedule` address once its cron expression is read.
    pub fn schedule(expr: &str) -> HandlerAddress {
        HandlerAddress::Schedule {
            expr: Some(expr.to_string()),
            param: None,
        }
    }

    /// A `schedule` address before its expression is read (#3874).
    pub fn schedule_unread() -> HandlerAddress {
        HandlerAddress::Schedule {
            expr: None,
            param: None,
        }
    }

    /// [`HandlerAddress::schedule`] for a handler with a `CronSchedule` parameter at
    /// position `param` (#3874).
    pub fn schedule_with_param(expr: &str, param: Option<usize>) -> HandlerAddress {
        HandlerAddress::Schedule {
            expr: Some(expr.to_string()),
            param,
        }
    }

    /// A `ws message` address once its handler is matched.
    pub fn ws_message(frame_index: usize, params: usize) -> HandlerAddress {
        HandlerAddress::Ws(WsAddress::Message {
            frame: Some(WsMessageShape {
                frame_index,
                params,
            }),
        })
    }

    /// A `ws close` address once its handler is matched.
    pub fn ws_close(params: usize, info: bool) -> HandlerAddress {
        HandlerAddress::Ws(WsAddress::Close {
            params: Some(params),
            info,
        })
    }

    /// The address as the diagnostics write it (`POST /orders`, `call`, `ws open`).
    /// #3752 (D20): whether this addresses a pass-through (`ANY`) route.
    pub fn is_pass_through(&self) -> bool {
        matches!(
            self,
            HandlerAddress::Http {
                verb: bynk_syntax::ast::HttpMethod::Any,
                ..
            }
        )
    }

    pub fn describe(&self) -> String {
        match self {
            HandlerAddress::Call => "call".to_string(),
            HandlerAddress::Http {
                verb, path: None, ..
            } => verb.as_str().to_string(),
            HandlerAddress::Http {
                verb,
                path: Some(path),
                ..
            } => format!("{} {path}", verb.as_str()),
            HandlerAddress::Schedule { expr: None, .. } => "schedule".to_string(),
            HandlerAddress::Schedule {
                expr: Some(expr), ..
            } => format!("schedule {expr}"),
            HandlerAddress::Message { .. } => "message".to_string(),
            HandlerAddress::Batch => "batch".to_string(),
            HandlerAddress::Event => "event".to_string(),
            HandlerAddress::Trace => "trace".to_string(),
            HandlerAddress::Ws(WsAddress::Open) => "ws open".to_string(),
            HandlerAddress::Ws(WsAddress::Message { .. }) => "ws message".to_string(),
            HandlerAddress::Ws(WsAddress::Close { .. }) => "ws close".to_string(),
        }
    }
}

/// #3752 (D20, D16): an `ANY` route's address: `at`, the position among the handler's
/// parameters of its `request`, and `params`, the names of the others in order (a path parameter
/// or rest of the route's pattern each), so the address builds the request's path from the pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassThroughRequest {
    pub at: usize,
    pub params: Vec<String>,
}

/// The WebSocket lifecycle step of a [`HandlerAddress::Ws`]. `Message` and `Close`
/// carry what the emitter needs once the handler is matched: the index of the
/// inbound-frame parameter and the parameter count, and the count for `close`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsAddress {
    Open,
    Message {
        frame: Option<WsMessageShape>,
    },
    /// `params` counts every parameter of the handler; `info` is whether the last is the trailing
    /// `close: CloseInfo` (#3902), which the driver fills rather than recovering from the connection.
    Close {
        params: Option<usize>,
        info: bool,
    },
}

/// The shape of a `ws message` handler: which parameter takes the inbound frame
/// and how many parameters it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WsMessageShape {
    pub frame_index: usize,
    pub params: usize,
}

/// Whether a [`Callee::Query`] call returns another `Query[T]` (chainable)
/// or executes and returns `Effect[T]` — R6.12: "the builder/terminal split
/// is a field on the callee, not a name list." Primarily read back from
/// `check_query_kernel_method`'s own return type at the recording site
/// (`query_role`, below) — falling back to `is_query_builder_name` only
/// when the call didn't type at all (an arity mismatch, or a type error
/// deeper inside the call — `map`'s own lambda body, say — both return
/// `None` too, not just an arity failure), so a best-effort reader of an
/// uncertified/erroring unit still gets the right role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryRole {
    Builder,
    Terminal,
}

/// The fallback `Callee::Query::role` classifier for when
/// `check_query_kernel_method`'s own return type doesn't settle it (see
/// `QueryRole`'s doc comment). Kept in sync by hand with
/// `check_query_kernel_method`'s own match arms
/// (`bynk-check/src/checker/kernels.rs:861-1118`) — the same "kept in sync
/// by hand" risk R6.11 already names for `kernel_methods.rs`'s own
/// registries, not a new class of drift this slice introduces.
fn is_query_builder_name(name: &str) -> bool {
    matches!(
        name,
        "map"
            | "filter"
            | "flatMap"
            | "sortBy"
            | "sortByDescending"
            | "take"
            | "skip"
            | "distinct"
            | "distinctBy"
            | "joinOn"
            | "leftJoin"
            | "join"
            | "groupBy"
    )
}

/// P6.2 (#1143): `Callee::Query`'s `role` for a call whose op name is `op`
/// and whose checked result (from `check_query_kernel_method`/
/// `check_store_log_op`) is `result`.
fn query_role(result: Option<TyId>, op: &str, tys: &Types) -> QueryRole {
    match result.map(|t| tys.get(t)).as_deref() {
        Some(Ty::Query(_)) => QueryRole::Builder,
        Some(_) => QueryRole::Terminal,
        None if is_query_builder_name(op) => QueryRole::Builder,
        None => QueryRole::Terminal,
    }
}

/// Output of type checking.
pub struct TypedCommons {
    pub commons: Arc<Commons>,
    pub types: HashMap<String, Arc<TypeDecl>>,
    pub fns: HashMap<String, Arc<FnDecl>>,
    pub methods: HashMap<String, MethodTable>,
    /// T3.4 (R2.4/R2.5): keyed by [`ExprId`] — a node's identity, not its
    /// position. The value carries its own `span` alongside `ty`, so
    /// LSP-facing consumers that need "type at this cursor offset" (a
    /// position-shaped question, asked at the editor boundary, not the
    /// checker's own identity) can still answer it without a second map.
    pub expr_types: HashMap<ExprId, TypedExpr>,
    /// P6.0 (#1139): the call-shaped expressions this unit's checker
    /// dispatched, classified once here rather than re-derived by
    /// `bynk-emit`'s lowering (P6.2) or any other later consumer. Mirrors
    /// `expr_types` exactly — same key, same "recorded during checking, read
    /// afterward" shape.
    pub callees: HashMap<ExprId, Callee>,
    /// v0.89 (ADR 0117): non-failing warnings produced while checking this unit
    /// — surfaced but not gating. Empty unless a warning-category diagnostic
    /// (e.g. `bynk.given.unused_capability`) fired on an otherwise-clean check.
    pub warnings: Vec<CompileError>,
    /// T3.6b (R4.1): the intern table every `TyId` on this unit — in
    /// `expr_types`, in a `Ty` node's own recursive fields — was minted from.
    /// Named `ty_intern` rather than `types` only because `types` above is
    /// already this struct's *declaration* table (`TypeDecl` by name); the two
    /// are unrelated. `Rc` so [`RecordCheck`] can hand the same table out
    /// beside its `result` whichever way the check went.
    pub ty_intern: Arc<Types>,
    /// #1170: a service handler's own resolved `by <binder>: <Actor>` actor
    /// binding — `handler_actor_binding`'s own return value
    /// (`context_checks.rs`), persisted here rather than discarded once
    /// `check_service_decls`'s own per-handler loop moves on, the same
    /// "recorded during checking, read afterward" shape `callees` (above)
    /// already established. Keyed by the handler's own `span`: a `Handler`
    /// has no arena identity of its own (no `DefId`/`ExprId` — it is a
    /// declaration, not an expression), and `Span` is already this
    /// codebase's established "no arena" substitute for exactly this kind
    /// of identity (`Copy`/`Eq`/`Hash`, already used as a diagnostic anchor
    /// throughout `context_checks.rs`). No entry for a handler
    /// `handler_actor_binding` itself resolves to `None` for: a
    /// binder-less `by <Actor>` clause, or no `by` clause at all —
    /// including every agent handler, which cannot carry one
    /// (`bynk.actor.by_on_agent`). Read back through [`Self::actor_binding`];
    /// its one IR-side consumer (P6.11, #1171, the service-handler
    /// actor-binder constructor in `bynk-lower`) was deleted by Slice D1 of
    /// #1542, so as of that slice the only readers are this crate's own
    /// `context_checks` tests — the table is kept because the binding is a
    /// checked fact about the handler, not because of who reads it.
    ///
    /// **Unit-wide, not per-file** (review of #1170, unlike `callees`/
    /// `expr_types`, which are genuinely per-file — keyed by `ExprId`s this
    /// file's own checking pass minted): `check_service_decls` walks
    /// `table.services`, the whole unit's own `UnitTable`, not just this
    /// file's declarations, so every file of a multi-file `context` ends up
    /// with the *entire unit's* bindings in its own `TypedCommons`. Harmless
    /// for a by-span lookup (a span is only ever looked up in the file that
    /// actually owns it), but a future consumer that *iterates* this map
    /// rather than looking up one known `span` would see sibling files'
    /// handlers too — worth knowing before writing that consumer, not
    /// discovering it by surprise.
    pub actor_bindings: HashMap<Span, (String, TyId)>,
    /// #1883, slice 1a: the assets visible in this unit, carried from
    /// [`ResolvedCommons::assets`] so a per-handler check built from this
    /// program (`context_checks`) still sees them.
    pub assets: HashMap<String, AssetDecl>,
    /// #2387, slice 1: the embeds visible in this unit, carried from
    /// [`ResolvedCommons::embeds`] for the same per-handler checks.
    pub embeds: HashMap<String, EmbedDecl>,
    /// #2617: the constants visible in this unit, carried from
    /// [`ResolvedCommons::consts`] for the same per-handler checks and for
    /// emission.
    pub consts: HashMap<String, ConstDecl>,
    /// #1925: the imports this unit's own declarations shadow, carried from
    /// [`ResolvedCommons::shadowed_imports`] for the same per-handler checks.
    pub shadowed_imports: HashMap<String, crate::resolver::ShadowedImport>,
    /// S3 (#1963): the extensible first-party enums in scope, carried from
    /// [`ResolvedCommons::extensible_enums`] for the same per-handler checks.
    pub extensible_enums: HashSet<String>,
    /// #3536: carried from [`ResolvedCommons::unselected_types`] for the same
    /// per-handler checks.
    pub unselected_types: HashSet<String>,
    /// S3 (#1963): carried from [`ResolvedCommons::stability`] for the same
    /// per-handler checks.
    pub stability: crate::stability::UnitStability,
    /// #2719: the needs-context set as of this unit — the functions that take
    /// the hidden execution-context parameter, and the handlers whose `deps`
    /// carry it. Empty until the unit's files are all checked and
    /// [`ExecPlan::extend`](crate::exec_plan::ExecPlan::extend) has run.
    pub exec_plan: Arc<crate::exec_plan::ExecPlan>,
    /// #5698: the agents each of this file's functions names in `given`, by the id of the body's
    /// tail expression. The rest of the clause is capabilities.
    pub given_agents: HashMap<ExprId, std::collections::BTreeSet<String>>,
    /// #4626: where an imported record's defaults are read, when this unit shadows a type they
    /// name ([`ResolvedCommons::default_scope`]).
    pub default_scopes: HashMap<String, Arc<HashMap<String, Arc<TypeDecl>>>>,
}

impl TypedCommons {
    /// #4626: the types the defaults of record `type_name` are read in: the declaring unit's where
    /// this unit shadows a type they name, else this unit's own.
    pub fn default_scope(&self, type_name: &str) -> &HashMap<String, Arc<TypeDecl>> {
        self.default_scopes
            .get(type_name)
            .map_or(&self.types, |scope| &**scope)
    }

    /// A `TypedCommons` with no declarations — a pure-data test fixture, so a
    /// consuming crate's own test exercising only the `TypedCommons`-shaped
    /// part of some function doesn't need to hand-construct a
    /// `Commons`/`QualifiedName` itself (`bynk_syntax::ast` types, invisible
    /// to `bynk-check` but not to a consumer whose own probe tracks that
    /// dependency — P6.38, `design/tracks/the-ir.md` §6a).
    pub fn empty() -> Self {
        TypedCommons {
            commons: Arc::new(Commons {
                test_only: false,
                name: QualifiedName {
                    parts: Vec::new(),
                    span: Default::default(),
                },
                items: Vec::new(),
                uses: Vec::new(),
                consumes: Vec::new(),
                documentation: None,
                form: CommonsForm::Fragment,
                span: Default::default(),
                trivia: Default::default(),
                trailing_comments: Vec::new(),
            }),
            types: HashMap::new(),
            fns: HashMap::new(),
            methods: HashMap::new(),
            expr_types: HashMap::new(),
            callees: HashMap::new(),
            warnings: Vec::new(),
            ty_intern: Arc::new(Types::new()),
            actor_bindings: HashMap::new(),
            assets: HashMap::new(),
            embeds: HashMap::new(),
            consts: HashMap::new(),
            shadowed_imports: HashMap::new(),
            extensible_enums: HashSet::new(),
            unselected_types: HashSet::new(),
            stability: Default::default(),
            exec_plan: Default::default(),
            given_agents: Default::default(),
            default_scopes: HashMap::new(),
        }
    }

    /// T3.6b (R4.1): this unit's intern table — what every `TyId` reachable
    /// from `expr_types` resolves against.
    /// Returns the `Rc` handle rather than a bare `&Types` so a caller that
    /// needs to *share* the table (the project path, which checks many units
    /// into one `ExprTypeSink`) can clone it; `&Arc<Types>` deref-coerces to
    /// `&Types` everywhere a plain borrow is wanted.
    pub fn tys(&self) -> &Arc<Types> {
        &self.ty_intern
    }

    /// The interned node an expression was typed to, resolved in one step.
    /// The reader-side shape `bynk-emit`/the LSP want: they ask "what shape is
    /// this expression?", never "which id is it?". `Rc` so the resolve is a
    /// refcount bump, and `.as_deref()` gives back the `&Ty` these call sites
    /// read before T3.6b.
    pub fn expr_ty(&self, id: ExprId) -> Option<Arc<Ty>> {
        self.expr_types.get(&id).map(|te| self.ty_intern.get(te.ty))
    }

    /// P6.0 (#1139): the resolved [`Callee`] classification for a
    /// call-shaped expression, if this unit's checker dispatched one at
    /// `id`. Mirrors [`Self::expr_ty`]'s shape.
    pub fn callee(&self, id: ExprId) -> Option<&Callee> {
        self.callees.get(&id)
    }

    /// #1170: a service handler's own resolved actor binding, if
    /// `handler_actor_binding` (`context_checks.rs`) resolved one for the
    /// handler at `span`. Mirrors [`Self::callee`]'s shape — the single
    /// documented read point for `actor_bindings`, kept symmetric with
    /// `expr_ty`/`callee` rather than leaving every future consumer to
    /// reach into the `HashMap` directly. Its IR-side reader (P6.11, #1171)
    /// went with Slice D1 of #1542; see `actor_bindings`'s own doc comment.
    pub fn actor_binding(&self, span: Span) -> Option<&(String, TyId)> {
        self.actor_bindings.get(&span)
    }
}

/// T3.4: an `expr_types` entry — the checked type, plus the span of the node
/// it was computed for. `Deref`-free by design (`.ty`/`.span`, not `.0`/`.1`)
/// so call sites read the same as they did against a bare `Ty` before this.
///
/// T3.6b (R4.1/R4.2): `ty` is a `TyId`, not a `Ty` — the whole entry is
/// `Copy`-cheap, and resolving it needs the unit's `ty_intern` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypedExpr {
    pub span: Span,
    pub ty: TyId,
}

/// The outcome of [`check_record`]: the typed model (`Err` if the file had any
/// error) and, on the error path, the program as checked so far
/// (`typed_despite_errors`), whose `expr_types` are the best-effort types the
/// checker computed. Analyse mode surfaces those for `.`-member completion and
/// signature help even on a broken buffer (ADR 0094).
pub struct RecordCheck {
    pub result: Result<TypedCommons, Vec<CompileError>>,
    /// T3.6b (R4.1): the table every `TyId` in `result` or
    /// `typed_despite_errors` resolves against — the same `Rc` either
    /// `TypedCommons::ty_intern` carries.
    pub ty_intern: Arc<Types>,
    /// #1663 (Decision A): on the `Err` path, the program as checked so far —
    /// every declaration was still checked, so a later stage (context
    /// declarations, handler bodies) can go on checking the *other*
    /// declarations. Never certifiable: the errors in `result` still fail
    /// the unit. `None` on the `Ok` path.
    pub typed_despite_errors: Option<TypedCommons>,
}

/// T3.7 (R3.10): the gate between analysis and emission, as a type rather
/// than a control-flow decision — constructible only by [`certify`], so no
/// unchecked or error-carrying `TypedCommons` can reach the emitter by
/// construction (previously enforced only by every caller happening to check
/// a `Result` first). `certify` rejects on any error-severity diagnostic;
/// T3.3a's `Ty::Error` is what a diagnosed checker failure records into
/// `expr_types`, so in practice a `Ty::Error` never reaches a `CheckedProgram`
/// either — R4.3's "rejected by certify" already holds today via the same
/// diagnostic-severity gate `certify` makes structural.
///
/// Scoped to the single-file compile path for now (`bynk-emit`'s
/// `compile_with_warnings`). The project/batch path's per-unit `emit_project`
/// call happens *before* that unit's build-wide gate is finally decided
/// (cross-unit validation can still fail the whole build afterward), so
/// wrapping it in `CheckedProgram` at today's call site would misrepresent an
/// unfinished decision as a certified one — that path needs its own slice,
/// not forced into this one.
pub struct CheckedProgram(TypedCommons);

impl CheckedProgram {
    /// The certified program. No accessor exists that goes the other
    /// direction — a `TypedCommons` is never recoverable-then-rewrapped
    /// without going through `certify` again.
    pub fn program(&self) -> &TypedCommons {
        &self.0
    }
}

/// The single place "may we emit?" is asked (R3.10). Rejects — returning
/// every diagnostic, not just the error-severity ones, matching
/// `check_record`'s own error-path convention — if `diagnostics` contains an
/// error-severity entry; otherwise wraps `program` as certified.
pub fn certify(
    program: TypedCommons,
    diagnostics: Vec<CompileError>,
) -> Result<CheckedProgram, Vec<CompileError>> {
    let (hard_errors, warnings) = bynk_syntax::partition_by_severity(diagnostics);
    if hard_errors.is_empty() {
        Ok(CheckedProgram(program))
    } else {
        let mut all = hard_errors;
        all.extend(warnings);
        Err(all)
    }
}

// ==== Entry points ====

/// #2607 (Decisions B and I): validate each default a record type's fields
/// declare (`field: T = expr`). It must be a static value of the field's type,
/// the rule an event field's default follows, and it must have a wire form,
/// since a body that lacks the key decodes to it. In a generic record, a
/// default must hold for every instantiation: a field whose type is a bare
/// type parameter has none.
#[allow(clippy::too_many_arguments)]
fn check_record_field_defaults(
    t: &TypeDecl,
    input: &ResolvedCommons,
    tys: &Types,
    expr_types: &mut HashMap<ExprId, TypedExpr>,
    callees: &mut HashMap<ExprId, Callee>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    hints: &mut HintSink,
    locals: &mut LocalsSink,
) {
    let TypeBody::Record(r) = &t.body else {
        return;
    };
    for field in &r.fields {
        let Some(init) = &field.init else {
            continue;
        };
        if let TypeRef::Named(id) = &field.type_ref
            && t.type_params.iter().any(|p| p.name.name == id.name)
        {
            errors.push(
                CompileError::new(
                    "bynk.types.bad_field_default",
                    init.span,
                    format!(
                        "field `{}` has the type parameter `{}`, so it cannot have a default",
                        field.name.name, id.name
                    ),
                )
                .with_note(
                    "no single value has every type; a default must hold for every \
                     instantiation of the record, as `None`, `[]` or `Map.empty()` do",
                ),
            );
            continue;
        }
        let before = errors.len();
        check_event_field_default(
            init,
            &field.type_ref,
            "record field default",
            input,
            tys,
            expr_types,
            callees,
            errors,
            refs,
            hints,
            locals,
        );
        if errors.len() > before {
            continue;
        }
        let params: Vec<String> = t.type_params.iter().map(|p| p.name.name.clone()).collect();
        if let Err(reason) = crate::wire_default::lower_field_default_wire_in(
            init,
            &field.type_ref,
            &input.types,
            &params,
        ) {
            // A default that reaches a type parameter (`Option[T] = Some(1)`)
            // holds for one instantiation at most.
            if let crate::wire_default::DefaultReason::UnresolvedType(name) = &reason
                && let Some(p) = t.type_params.iter().find(|p| &p.name.name == name)
            {
                errors.push(
                    CompileError::new(
                        "bynk.types.bad_field_default",
                        init.span,
                        format!(
                            "field `{}`'s default does not hold for every `{}`",
                            field.name.name, p.name.name
                        ),
                    )
                    .with_note(
                        "a generic record's default must hold for every instantiation, as \
                         `None`, `[]` or `Map.empty()` do",
                    ),
                );
                continue;
            }
            errors.push(
                CompileError::new(
                    "bynk.types.bad_field_default",
                    init.span,
                    format!(
                        "field `{}`'s default cannot be represented on the wire: {reason}",
                        field.name.name
                    ),
                )
                .with_note(
                    "a body without this field decodes to its default, so the default needs a \
                     wire form: a literal, a variant, `Some`/`None`/`Ok`/`Err`, a record, a \
                     list literal, or `Map.empty()`/`Set.empty()`",
                ),
            );
        }
    }
}

/// #1688: clear the cache of generic functions' compared type parameters.
/// A project check calls this once before its per-unit loop; a single-file
/// [`check`] calls it itself.
pub fn reset_compared_cache() {
    equality::reset_compared_cache();
}

pub fn check(input: ResolvedCommons) -> Result<TypedCommons, Vec<CompileError>> {
    reset_compared_cache();
    check_record(
        input,
        &mut RefSink::new(),
        &mut HintSink::new(),
        &mut LocalsSink::new(),
        &mut RequirementSink::new(),
    )
    .result
}

/// [`check`], recording binding edges into `refs` at the checker's
/// resolution sites (v0.25). A fresh sink records nothing.
pub fn check_record(
    input: ResolvedCommons,
    refs: &mut RefSink,
    hints: &mut HintSink,
    locals: &mut LocalsSink,
    requirements: &mut RequirementSink,
) -> RecordCheck {
    check_record_in(
        input,
        &Arc::new(Types::new()),
        refs,
        hints,
        locals,
        requirements,
    )
}

/// [`check_record`] against a **caller-supplied** intern table (T3.6b, R4.1).
///
/// The per-invocation table `check_record` mints is the right default: one
/// unit, one table, ids that never escape it. A *project* check is the case
/// that needs more — it runs `check_record` once per unit but funnels every
/// unit's `expr_types` into one `ExprTypeSink`, so a `TyId` recorded there
/// would be ambiguous if each unit interned into a table of its own. Sharing
/// one table across the whole analysis makes those ids mean one thing, and is
/// strictly safer than the per-unit case the track doc argued for: ids are
/// still only ever compared against ids from the same table.
pub fn check_record_in(
    input: ResolvedCommons,
    ty_intern: &Arc<Types>,
    refs: &mut RefSink,
    hints: &mut HintSink,
    locals: &mut LocalsSink,
    requirements: &mut RequirementSink,
) -> RecordCheck {
    let ty_intern = Arc::clone(ty_intern);
    let mut errors = Vec::new();
    let mut expr_types: HashMap<ExprId, TypedExpr> = HashMap::new();
    let mut callees: HashMap<ExprId, Callee> = HashMap::new();
    // 1. Validate each type declaration. State-migrations S2 (#2224): a record
    // naming a `migrate` step's old shape may declare field defaults — they
    // stand in for an initialiser a field had at that version (Decision C).
    let migrate_old_types: HashSet<&str> = input
        .commons
        .items
        .iter()
        .filter_map(|i| match i {
            CommonsItem::Agent(a) => Some(a),
            _ => None,
        })
        .flat_map(|a| a.migrations.iter())
        .filter_map(|m| match m.old.as_ref().map(|o| &o.type_ref) {
            Some(TypeRef::Named(id)) => Some(id.name.as_str()),
            _ => None,
        })
        .collect();
    for item in &input.commons.items {
        if let CommonsItem::Type(t) = item {
            check_type_decl(t, &input.types, &ty_intern, &mut errors);
            // #2607: a record field's default. A `migrate` step's old shape
            // is validated by its agent's own check, against the types the
            // agent sees, so it is skipped here rather than reported twice.
            if !migrate_old_types.contains(t.name.name.as_str()) {
                check_record_field_defaults(
                    t,
                    &input,
                    &ty_intern,
                    &mut expr_types,
                    &mut callees,
                    &mut errors,
                    refs,
                    hints,
                    locals,
                );
            }
        }
    }

    // 1b. #2617: check each constant declared in this file — its name, its
    // initialiser's static-ness and type — and the cycles through it.
    // #3975: the wire names (`@name`, `@discriminator`) this unit's own types declare.
    crate::wire_names::validate_wire_names(
        input.commons.items.iter().filter_map(|i| match i {
            CommonsItem::Type(t) => Some(t),
            _ => None,
        }),
        &input.consts,
        &mut errors,
    );
    for item in &input.commons.items {
        if let CommonsItem::Event(e) = item {
            // #4879: the event's scalar field refinements, as a `type` record's are.
            check_event_decl(e, &input.types, &ty_intern, &mut errors);
            crate::wire_names::validate_record(&e.name.name, &e.body, &input.consts, &mut errors);
        }
    }
    let local_consts: Vec<&ConstDecl> = input
        .commons
        .items
        .iter()
        .filter_map(|i| match i {
            CommonsItem::Const(c) => Some(c),
            _ => None,
        })
        .collect();
    for c in &local_consts {
        check_const_decl(
            c,
            &input,
            &ty_intern,
            &mut expr_types,
            &mut callees,
            &mut errors,
            refs,
            hints,
            locals,
        );
    }
    // A cycle can only run through this unit's own constants (`uses` is
    // acyclic), so the walk follows only them and treats an imported
    // constant as a leaf. Following an imported constant's initialiser here
    // would resolve its names in this unit's scope, where a local constant of
    // the same name would be taken for the one it actually names.
    let own_consts: HashMap<String, ConstDecl> = local_consts
        .iter()
        .map(|c| (c.name.name.clone(), (*c).clone()))
        .collect();
    errors.extend(crate::consts::cycle_errors(&local_consts, &own_consts));

    // 2. Type-check each function and method body.
    for item in &input.commons.items {
        if let CommonsItem::Fn(f) = item {
            errors.extend(enum_wire::shadow_warning(f, &input.types));
            // #2868: `given` on a function. A refused declaration is reported
            // and its body is not checked; a context function's is checked with
            // the context's declarations (`check_given_fns`).
            if !f.given.is_empty() {
                if let Some(err) = given_fn_refusal(f, input.is_context || input.is_commons) {
                    errors.push(err);
                }
                continue;
            }
            refs.set_owner(f.name.display());
            check_fn(
                f,
                &input,
                &mut expr_types,
                &mut callees,
                &mut errors,
                refs,
                hints,
                locals,
                requirements,
                &ty_intern,
            );
            refs.clear_owner();
        }
    }
    // #1688: record this unit's generics' compared type parameters, in this
    // unit's environment, for the units that import them.
    equality::scan_local_generics(&input, &ty_intern);

    // v0.89 (ADR 0117): split diagnostics by severity. A unit with no
    // error-severity diagnostic *checks* — its warnings ride on `TypedCommons`,
    // surfaced but non-gating. Only error-severity diagnostics fail the check;
    // on that path the warnings are appended so a failed build still renders
    // them.
    // Finding #28 (debug-only): `Span` is `expr_types`'s key, but nothing
    // enforces that no two AST nodes needing a type share one — bug #844 and
    // the else-less-`if` synthesis both did, silently, before either was
    // caught. Walk every checked function/method body with the total child
    // iterator `ast::expr_children` and assert no two nodes recorded here
    // collide; a release build doesn't pay for the walk. Scoped per item,
    // not across the whole commons: a multi-file commons's merged item list
    // legitimately re-walks the same function more than once (its own,
    // separate redundancy, outside this finding's scope), and both known
    // collisions (#844, the else-less-`if` synthesis) are contained within a
    // single function/handler body regardless.
    #[cfg(debug_assertions)]
    for item in &input.commons.items {
        if let CommonsItem::Fn(f) = item {
            let mut seen: HashSet<ExprId> = HashSet::new();
            assert_expr_types_disjoint_in_block(&f.body, &expr_types, &mut seen);
        }
    }

    let (hard_errors, warnings) = bynk_syntax::partition_by_severity(errors);
    if hard_errors.is_empty() {
        RecordCheck {
            result: Ok(TypedCommons {
                commons: input.commons,
                types: input.types,
                fns: input.fns,
                methods: input.methods,
                expr_types,
                callees,
                warnings,
                ty_intern: Arc::clone(&ty_intern),
                actor_bindings: HashMap::new(),
                assets: input.assets,
                embeds: input.embeds,
                consts: input.consts,
                shadowed_imports: input.shadowed_imports,
                extensible_enums: input.extensible_enums,
                unselected_types: input.unselected_types,
                stability: input.stability,
                exec_plan: Default::default(),
                given_agents: Default::default(),
                default_scopes: input.default_scopes,
            }),
            ty_intern,
            typed_despite_errors: None,
        }
    } else {
        // Keep the best-effort types the checker already computed; Analyse mode
        // surfaces them for `.`-member completion on a broken buffer (ADR 0094).
        let mut all = hard_errors;
        all.extend(warnings);
        RecordCheck {
            result: Err(all),
            typed_despite_errors: Some(TypedCommons {
                commons: input.commons,
                types: input.types,
                fns: input.fns,
                methods: input.methods,
                expr_types,
                callees,
                warnings: Vec::new(),
                ty_intern: Arc::clone(&ty_intern),
                actor_bindings: HashMap::new(),
                assets: input.assets,
                embeds: input.embeds,
                consts: input.consts,
                shadowed_imports: input.shadowed_imports,
                extensible_enums: input.extensible_enums,
                unselected_types: input.unselected_types,
                stability: input.stability,
                exec_plan: Default::default(),
                given_agents: Default::default(),
                default_scopes: input.default_scopes,
            }),
            ty_intern,
        }
    }
}

/// #3066: check the `type` and `const` declarations of a suite, already added to
/// `input` (the suite's view). They are checked as a unit's own are:
/// `check_type_decl`, a record's field defaults, `check_const_decl` and the
/// cycles through the suite's constants. Returns the initialisers' expression
/// types and callee classifications for the emitter.
#[allow(clippy::too_many_arguments)]
pub fn check_suite_decls(
    types: &[TypeDecl],
    consts: &[ConstDecl],
    input: &ResolvedCommons,
    tys: &Arc<Types>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    locals: &mut LocalsSink,
) -> (HashMap<ExprId, TypedExpr>, HashMap<ExprId, Callee>) {
    let mut expr_types = HashMap::new();
    let mut callees = HashMap::new();
    let mut hints = HintSink::new();
    for t in types {
        check_type_decl(t, &input.types, tys, errors);
        check_record_field_defaults(
            t,
            input,
            tys,
            &mut expr_types,
            &mut callees,
            errors,
            refs,
            &mut hints,
            locals,
        );
    }
    let local: Vec<&ConstDecl> = consts.iter().collect();
    for c in &local {
        check_const_decl(
            c,
            input,
            tys,
            &mut expr_types,
            &mut callees,
            errors,
            refs,
            &mut hints,
            locals,
        );
    }
    let own: HashMap<String, ConstDecl> = consts
        .iter()
        .map(|c| (c.name.name.clone(), c.clone()))
        .collect();
    errors.extend(crate::consts::cycle_errors(&local, &own));
    (expr_types, callees)
}

/// #2868: why a `given` clause on this function is refused, if it is. Only a
/// free, effectful function may declare `given`, and only in a context (which
/// knows which capabilities it consumes) or (#3959) a commons, whose functions
/// take capability parameters and shared capabilities. An adapter's helpers
/// stay pure, and a method call has no place to carry the capabilities.
pub(crate) fn given_fn_refusal(f: &FnDecl, may_declare: bool) -> Option<CompileError> {
    let span = f.given.first().map(|g| g.span)?;
    let span = span.merge(f.given.last().map_or(span, |g| g.span));
    if !may_declare {
        return Some(
            CompileError::new(
                "bynk.given.fn_unsupported",
                span,
                format!(
                    "function `{}` cannot declare `given`: only a function in a context or a commons can",
                    f.name.display()
                ),
            )
            .with_note(
                "an adapter's helpers are pure: take the operation as a parameter, `log: (String) -> Effect[()]`, or move the function into a commons or a context",
            ),
        );
    }
    // #3959: a method's `given` cannot take a capability parameter anywhere.
    if matches!(f.name, FnName::Method { .. })
        && let Some(p) = f.given.iter().find(|g| g.is_parameter())
    {
        return Some(crate::cap_params::parameter_outside_commons(p));
    }
    if matches!(f.name, FnName::Method { .. }) {
        return Some(
            CompileError::new(
                "bynk.given.fn_unsupported",
                span,
                format!(
                    "method `{}` cannot declare `given`",
                    f.name.display()
                ),
            )
            .with_note("only a free function in a context or a commons can declare `given`; take the operation as a function-value parameter, or make this a free function"),
        );
    }
    if !matches!(f.return_type, TypeRef::Effect(..)) {
        return Some(
            CompileError::new(
                "bynk.given.fn_unsupported",
                span,
                format!(
                    "function `{}` declares `given` but does not return `Effect[T]`",
                    f.name.display()
                ),
            )
            .with_note("a capability operation is an effect, so a function that uses one returns `Effect[T]`"),
        );
    }
    if let Some(ev) = f.given.iter().find(|g| g.key() == "Events") {
        return Some(
            CompileError::new(
                "bynk.given.fn_unsupported",
                ev.span,
                format!(
                    "function `{}` cannot declare `given Events`",
                    f.name.display()
                ),
            )
            .with_note("`Events.emit` buffers until its handler commits, so it belongs in the handler: emit there, or pass the event back to the caller"),
        );
    }
    None
}

/// Finding #28 (debug-only), T3.4: the block-level half of the `expr_types`
/// identity-uniqueness walk — visits every statement expression and the tail.
/// `ExprId` uniqueness is guaranteed by construction (`Parser::alloc_expr_id`
/// is the sole allocation point), so this can no longer catch a *parser*
/// collision the way it caught #844 on `Span`; it stays as the loud check
/// that a synthetic node (`ExprId::SYNTHETIC`) never reaches the checker's
/// own `expr_types` — the one way two entries could still collide.
#[cfg(debug_assertions)]
fn assert_expr_types_disjoint_in_block(
    block: &Block,
    expr_types: &HashMap<ExprId, TypedExpr>,
    seen: &mut HashSet<ExprId>,
) {
    let mut roots: Vec<&Expr> = Vec::new();
    for s in &block.statements {
        bynk_syntax::ast::statement_exprs(s, &mut roots);
    }
    roots.push(&block.tail);
    for e in roots {
        assert_expr_types_disjoint(e, expr_types, seen);
    }
}

/// Finding #28 (debug-only), T3.4: recurses over an expression with the
/// total child iterator `ast::expr_children`, asserting no two nodes
/// recorded into `expr_types` share an [`ExprId`] — a collision means one
/// node's recorded type silently clobbered another's (bug #844's class of
/// bug, before `ExprId` made position-derived collisions structurally
/// impossible for parser-allocated nodes).
#[cfg(debug_assertions)]
fn assert_expr_types_disjoint(
    e: &Expr,
    expr_types: &HashMap<ExprId, TypedExpr>,
    seen: &mut HashSet<ExprId>,
) {
    assert!(
        e.id != ExprId::SYNTHETIC || !expr_types.contains_key(&e.id),
        "bynk internal error (finding #28): a synthetic node (ExprId::SYNTHETIC) reached the \
         checker's own `expr_types` at {:?} — synthetic nodes are built after checking and must \
         never be inserted here",
        e.span
    );
    if expr_types.contains_key(&e.id) {
        assert!(
            seen.insert(e.id),
            "bynk internal error (finding #28): two typed AST nodes share id {:?} (span {:?}) in \
             `expr_types` — one node's recorded type silently clobbered another's",
            e.id,
            e.span
        );
    }
    for child in bynk_syntax::ast::expr_children(e) {
        assert_expr_types_disjoint(child, expr_types, seen);
    }
}

/// #522: the six output sinks a handler-body check writes into. One struct at
/// each call site instead of six positional `&mut` arguments.
pub struct CheckSinks<'a> {
    /// T3.6b (R4.1): the intern table the `TyId`s written into `expr_types`
    /// (and carried on [`HandlerBodyCheck`]) resolve against. Belongs with the
    /// sinks rather than the signature: it is the thing a body check *writes*
    /// types into, and a caller holding a `TypedCommons` passes its
    /// `ty_intern` straight through.
    pub tys: &'a Types,
    pub expr_types: &'a mut HashMap<ExprId, TypedExpr>,
    pub errors: &'a mut Vec<CompileError>,
    pub refs: &'a mut RefSink,
    pub hints: &'a mut HintSink,
    pub locals: &'a mut LocalsSink,
    pub requirements: &'a mut RequirementSink,
    /// P6.0 (#1139): the `Callee` classification sink — see [`Callee`].
    pub callees: &'a mut HashMap<ExprId, Callee>,
}

/// #522: everything [`check_handler_body`] needs to know about the handler —
/// signature, capability scope, agent state, and held bindings. Replaces what
/// was 17 positional parameters (of a 24-parameter signature); [`Self::new`]
/// fills the agent/actor/store extras with empties, so a simple site
/// (provider op, test body) sets only the fields it actually uses.
pub struct HandlerBodyCheck<'a> {
    pub body: &'a Block,
    pub return_type: &'a TypeRef,
    pub params: &'a [Param],
    /// The capabilities the body may call (the handler's resolved `given`).
    pub capabilities: HashMap<String, CapabilityInfo>,
    /// Every declared capability, for "declared but not given" diagnostics.
    pub declared_capabilities: HashMap<String, CapabilityInfo>,
    pub given: &'a [CapRef],
    pub given_anchor: Option<Span>,
    pub report_unused: bool,
    /// An agent handler's synthetic state-record type, when one is in scope.
    pub agent_state_ty: Option<TyId>,
    pub agent_self_scope: Option<HashMap<String, TyId>>,
    /// v0.45/v0.52: the `by <binder>: <Actor(s)>` binding — the binder name and
    /// its fully-formed sealed type: `Ty::Actor(identity)` for a single actor
    /// (so `binder.identity` type-checks), or `Ty::ActorSum(members)` for a sum
    /// (so the body `match`es on it). `None` for handlers without a `by` binder.
    pub actor_binding: Option<(String, TyId)>,
    /// The agent's `store` fields, by name (finding #36 — see [`StoreField`]),
    /// so the `:=` write form, `<field>.<op>(…)`, and the map query accessors
    /// can resolve their target. Empty for service/test bodies and `state {
    /// }` agents.
    pub store_fields: HashMap<String, StoreField>,
    /// #4980: the agent and its `store` field names, for recording uses of them.
    pub store_names: Option<StoreNames>,
    /// v0.106 (slice 3b-iii): held params that are **borrowed**, not owned —
    /// the firing `connection` of a `from websocket` `on message`/`on close`.
    /// Borrowed bindings admit non-consuming ops (`send`) but carry no disposal
    /// obligation. Empty for every other handler (including `on open`, whose
    /// connection is owned).
    pub borrowed_held: HashSet<String>,
    /// #2380 (L5): the binder name when the `by` actor is an `Oidc` one.
    pub claims_binder: Option<String>,
    /// The envelope-refinement track (S5): the binder of an actor that declares an envelope, whose
    /// fields the body reads.
    pub envelope_binder: Option<String>,
    /// #4344: the `Bearer` arms of an HTTP handler's actor sum, whose pattern also binds the verified
    /// claims (`User(u, c)`).
    pub claims_sum_arms: Vec<String>,
    /// #2683: the body is a service handler's, whose `deps` carry the
    /// execution context `e.within(d)` needs.
    pub service_handler: bool,
    /// #4389: the body is an `on http` handler of a method other than `GET`, where
    /// `PartialContent` and `NotModified` are refused.
    pub http_non_get: bool,
    /// #3752 (D20): the body is a suite's stub value (`stub … returns <value>`), where a
    /// suite-only form (`Forwarded.of`, `Val[T]`) is in place.
    pub test_values: bool,
}

impl<'a> HandlerBodyCheck<'a> {
    /// A check of `body` against `return_type` with everything optional empty:
    /// no capabilities, no agent state, no actor binding, no store fields.
    pub fn new(
        body: &'a Block,
        return_type: &'a TypeRef,
        params: &'a [Param],
        given: &'a [CapRef],
    ) -> Self {
        Self {
            body,
            return_type,
            params,
            capabilities: HashMap::new(),
            declared_capabilities: HashMap::new(),
            given,
            given_anchor: None,
            report_unused: false,
            agent_state_ty: None,
            agent_self_scope: None,
            actor_binding: None,
            store_fields: HashMap::new(),
            store_names: None,
            borrowed_held: HashSet::new(),
            claims_binder: None,
            envelope_binder: None,
            claims_sum_arms: Vec::new(),
            service_handler: false,
            http_non_get: false,
            test_values: false,
        }
    }
}

/// Check a single handler body (used for service and agent handlers).
pub fn check_handler_body(
    input: &ResolvedCommons,
    check: HandlerBodyCheck<'_>,
    sinks: CheckSinks<'_>,
) {
    let HandlerBodyCheck {
        body,
        return_type,
        params,
        capabilities,
        declared_capabilities,
        given,
        given_anchor,
        report_unused,
        agent_state_ty,
        agent_self_scope,
        actor_binding,
        store_fields,
        store_names,
        borrowed_held,
        claims_binder,
        envelope_binder,
        claims_sum_arms,
        service_handler: in_service_handler,
        http_non_get,
        test_values,
    } = check;
    let CheckSinks {
        tys,
        expr_types,
        errors,
        refs,
        hints,
        locals,
        requirements,
        callees,
    } = sinks;
    let return_ty_span = return_type.span();
    let Some(return_ty) = resolve_type_ref(return_type, &input.types, tys) else {
        return;
    };
    let no_vars = HashSet::new();
    record_type_refs(return_type, &input.types, &no_vars, refs);
    // Build the parameter scope.
    let mut param_scope: HashMap<String, TyId> = HashMap::new();
    for p in params {
        if let Some(t) = resolve_type_ref(&p.type_ref, &input.types, tys) {
            record_type_refs(&p.type_ref, &input.types, &no_vars, refs);
            // v0.31: a handler/op parameter is in scope over the whole body.
            if p.name.name != "_" {
                locals.record(
                    p.name.name.clone(),
                    p.name.span,
                    crate::locals::LocalKind::Param,
                    t.display(tys),
                    body.span,
                );
            }
            param_scope.insert(p.name.name.clone(), t);
        }
    }
    if let Some((binder, binder_ty)) = actor_binding {
        if binder != "_" {
            locals.record(
                binder.clone(),
                body.span,
                crate::locals::LocalKind::Param,
                "actor".to_string(),
                body.span,
            );
        }
        param_scope.insert(binder, binder_ty);
    }
    if let Some(self_scope) = agent_self_scope {
        // #5744: a parameter hides a `Cell` of the same name.
        for (name, ty) in self_scope {
            param_scope.entry(name).or_insert(ty);
        }
    }
    let effectful = return_ty.is_effect(tys);
    // #3959: a capability parameter on a handler was refused, not unused.
    let given_entries: Vec<(String, Span)> = given
        .iter()
        .filter(|c| !c.is_parameter())
        .map(|c| (c.key().to_string(), c.span))
        .collect();
    let given_remaining: HashSet<String> = given_entries.iter().map(|(k, _)| k.clone()).collect();
    let mut ctx = Ctx {
        input,
        tys,
        expr_types,
        errors,
        refs,
        hints,
        locals,
        requirements,
        callees,
        scopes: vec![param_scope],
        list_lens: HashMap::new(),
        const_creds: HashMap::new(),
        row_links: HashMap::new(),
        let_ranges: HashMap::new(),
        is_binding_cache: HashMap::new(),
        admitted_literals: HashMap::new(),
        pattern_binding_types: HashMap::new(),
        let_else_removals: HashMap::new(),
        let_else_scrutinees: HashMap::new(),
        store_writing_lambdas: HashMap::new(),
        question_let_binders: HashMap::new(),
        return_ty,
        return_ty_span,
        effectful,
        agent_state_ty,
        commit_seen: false,
        fold_init_expected: None,
        kernel_call_expected: None,
        kernel_retry_depth: 0,
        tcp_closures: Vec::new(),
        caps: CapabilityCtx {
            capabilities,
            declared_capabilities,
            given_remaining,
            given_used: HashSet::new(),
            given_entries: given_entries.clone(),
            given_anchor,
            ..Default::default()
        },
        in_test_body: false,
        lambda_depth: 0,
        claims_binder,
        envelope_binder,
        claims_sum_arms,
        test_services: HashMap::new(),
        call_site_actor: None,
        test_actors: HashMap::new(),
        type_vars: HashSet::new(),
        eq: EqScope::default(),
        last_witness: None,
        store_fields,
        unrecorded_args: None,
        store_names,
        in_agent_handler: agent_state_ty.is_some(),
        in_service_handler,
        http_non_get,
        in_fn_body: false,
        test_values,
    };
    // Check the body and validate it matches the return type.
    let Some(body_ty) = type_of_block(body, Some(return_ty), &mut ctx) else {
        return;
    };
    // #3931: a `:=` after `self.erase()` is dropped by the commit.
    erase::warn_writes_after_erase(body, false, &mut ctx);
    // v0.102 (§3 step 11): the held-resource linearity pass, now that
    // `expr_types` is fully populated by the body walk above.
    linearity::check(
        body,
        params,
        &input.types,
        ctx.expr_types,
        &ctx.pattern_binding_types,
        &borrowed_held,
        ctx.errors,
        tys,
    );
    // Finding #28 (debug-only), extended: `check_record`'s per-function walk
    // (43abc242) never reaches a handler body — `check_handler_body` is
    // `bynk-emit`'s own entry point for service/agent handlers, called
    // directly from `validate.rs`, not from `check_record`'s
    // `CommonsItem::Fn` loop. A fresh `seen` set per call, matching the
    // per-item (not per-commons) granularity 43abc242 chose, so a
    // multi-file commons re-checking the same handler doesn't false-positive.
    #[cfg(debug_assertions)]
    {
        let mut seen: HashSet<ExprId> = HashSet::new();
        assert_expr_types_disjoint_in_block(body, ctx.expr_types, &mut seen);
    }
    if !compatible(body_ty, return_ty, tys) {
        let err = CompileError::new(
            "bynk.types.return_mismatch",
            body.tail.span,
            format!(
                "handler body has type `{}`, but the declared return type is `{}`",
                body_ty.display(tys),
                return_ty.display(tys)
            ),
        )
        .with_label(return_ty_span, "declared return type");
        ctx.errors
            .push(calls::with_of_hint(err, body_ty, return_ty, &ctx));
    }
    if report_unused {
        let given_removal_anchor = ctx.caps.given_anchor.unwrap_or(return_ty_span);
        report_unused_given(
            &mut ctx,
            &given_entries,
            return_ty_span,
            given_removal_anchor,
            body,
        );
    }
}

/// Whether `body` names `name` as an identifier anywhere, for instance as the receiver of a call
/// (`Pay.authorise(…)`), in a nested block, match or closure too.
fn body_names(body: &Block, name: &str) -> bool {
    use bynk_syntax::ast::{expr_children, statement_exprs};
    fn visit(e: &Expr, name: &str) -> bool {
        matches!(&e.kind, ExprKind::Ident(id) if id.name == name)
            || expr_children(e).into_iter().any(|child| visit(child, name))
    }
    let mut exprs = Vec::new();
    for s in &body.statements {
        statement_exprs(s, &mut exprs);
    }
    exprs.push(&body.tail);
    exprs.into_iter().any(|e| visit(e, name))
}

/// Bidirectional `given` check, second half: every declared capability is used.
/// Entries are walked in declaration order (deduplicated by key) so diagnostics
/// and their fixes are stable. Shared by handlers and (#2868) `given` functions,
/// whose clause follows the return type just as a handler's does.
pub(crate) fn report_unused_given(
    ctx: &mut Ctx,
    given_entries: &[(String, Span)],
    return_ty_span: Span,
    removal_anchor: Span,
    body: &Block,
) {
    // Bidirectional `given` check.
    // 1) Every used capability is declared. (Handled in capability-call site.)
    // 2) Every declared capability is used — anything left in given_remaining
    //    minus given_used is unused. Emit as a warning-category error so the
    //    test harness can match it. Entries are walked in declaration order
    //    (deduplicated by key) so diagnostics and their fixes are stable.
    let mut reported: HashSet<&str> = HashSet::new();
    for (i, (c, _)) in given_entries.iter().enumerate() {
        if ctx.caps.given_used.contains(c) || !reported.insert(c) {
            continue;
        }
        // #5310: a `given` entry that did not resolve to a capability (it names a consumed context's
        // service seam, say) is reported by its own diagnostic, and a call on it in the body is not
        // recorded as a use of a capability. "Never used" is then wrong, and its fix (removing the
        // entry) would leave the body's calls without the `given` they need. An entry the body does
        // not name at all is still reported unused.
        if body_names(body, c) {
            continue;
        }
        let kind = if ctx.in_fn_body && ctx.input.is_context_agent(c) {
            "agent"
        } else {
            "capability"
        };
        ctx.errors.push(
            CompileError::new(
                "bynk.given.unused_capability",
                return_ty_span,
                format!("{kind} `{c}` is declared in `given` but never used in the body"),
            )
            // Finding #49: the CLI now renders `.with_suggestion` below, so
            // this note carries only the alternative fix the suggestion
            // doesn't (removing the capability from `given`).
            .with_note(format!("alternatively, use the {kind} in the body"))
            // v0.26 (ADR 0054): the removal is list-aware — only `report_unused`
            // sites are handlers, where the clause follows the return type, so
            // `return_ty_span` anchors the only-entry case.
            .with_suggestion(
                format!("remove `{c}` from the `given` clause"),
                vec![(
                    given_removal_span(given_entries, i, removal_anchor),
                    String::new(),
                )],
                Applicability::MachineApplicable,
            ),
        );
    }
}

/// Type-check a bare body against `return_ty` in `scope`, with `caps`
/// available as both in-scope and declared capabilities and (if non-empty)
/// `test_services`/`test_actors` in scope for a test-case body's `svc.call`/
/// `by <Actor>(...)` resolution (§32/#33: the one shape every hand-rolled
/// `Ctx` outside this crate needed, letting `Ctx` itself stay `pub(crate)`).
/// `where_pred`, if present, is checked first against `Bool` (a property's
/// optional `for all ... where` filter — `bynk.property.where_not_bool` on
/// mismatch), sharing `ctx` with the main body so both populate the same
/// `expr_types`/`errors` sinks. Unlike [`check_handler_body`], this skips
/// the linearity pass, the return-type-mismatch diagnostic, and the
/// unused-`given` diagnostic — nothing outside this crate that built its
/// own `Ctx` ran those either, and adding them here would be a behaviour
/// change, not a refactor.
#[allow(clippy::too_many_arguments)]
pub fn check_body(
    input: &ResolvedCommons,
    body: &Block,
    return_ty: TyId,
    return_ty_span: Span,
    scope: HashMap<String, TyId>,
    caps: CapabilityCtx,
    test_services: HashMap<String, TestServiceSig>,
    test_actors: HashMap<String, bynk_syntax::ast::ActorDecl>,
    where_pred: Option<&Expr>,
    sinks: CheckSinks<'_>,
) -> Option<TyId> {
    let CheckSinks {
        tys,
        expr_types,
        errors,
        refs,
        hints,
        locals,
        requirements,
        callees,
    } = sinks;
    let mut ctx = Ctx {
        input,
        tys,
        expr_types,
        errors,
        refs,
        hints,
        locals,
        requirements,
        callees,
        scopes: vec![scope],
        list_lens: HashMap::new(),
        const_creds: HashMap::new(),
        row_links: HashMap::new(),
        let_ranges: HashMap::new(),
        is_binding_cache: HashMap::new(),
        admitted_literals: HashMap::new(),
        pattern_binding_types: HashMap::new(),
        let_else_removals: HashMap::new(),
        let_else_scrutinees: HashMap::new(),
        store_writing_lambdas: HashMap::new(),
        question_let_binders: HashMap::new(),
        return_ty,
        return_ty_span,
        effectful: return_ty.is_effect(tys),
        agent_state_ty: None,
        commit_seen: false,
        fold_init_expected: None,
        kernel_call_expected: None,
        kernel_retry_depth: 0,
        tcp_closures: Vec::new(),
        caps,
        in_test_body: true,
        lambda_depth: 0,
        claims_binder: None,
        envelope_binder: None,
        claims_sum_arms: Vec::new(),
        test_services,
        call_site_actor: None,
        test_actors,
        type_vars: HashSet::new(),
        eq: EqScope::default(),
        last_witness: None,
        store_fields: HashMap::new(),
        unrecorded_args: None,
        store_names: None,
        in_agent_handler: false,
        in_service_handler: false,
        http_non_get: false,
        in_fn_body: false,
        test_values: false,
    };
    if let Some(w) = where_pred {
        let bool_ty = tys.intern(Ty::Base(BaseType::Bool));
        // #3982: the filter is a plain predicate, lowered as one, not the body that fails the
        // case on a `?`: counting it as a lambda keeps `?` there under its ordinary rules.
        ctx.lambda_depth += 1;
        let filter_ty = type_of(w, Some(bool_ty), &mut ctx);
        ctx.lambda_depth -= 1;
        if let Some(actual) = filter_ty
            && actual.base(tys) != Some(BaseType::Bool)
        {
            ctx.errors.push(CompileError::new(
                "bynk.property.where_not_bool",
                w.span,
                format!(
                    "a `for all ... where` filter has type `{}`, but a `Bool` is required",
                    actual.display(tys)
                ),
            ));
        }
    }
    let result = type_of_block(body, Some(return_ty), &mut ctx);
    // Finding #28 (debug-only), extended: see the identical note in
    // `check_handler_body` — `check_body`'s test-case/property callers bypass
    // `check_record`'s walk the same way handler bodies do.
    #[cfg(debug_assertions)]
    {
        let mut seen: HashSet<ExprId> = HashSet::new();
        assert_expr_types_disjoint_in_block(body, ctx.expr_types, &mut seen);
    }
    result
}

/// #4034: the `store` collection fields of an agent that an `invariant` or
/// `transition` predicate meets. A `Map`, `Set` or `Cache` field may be asked its
/// `size()` (the commit knows the staged count) and nothing else; a `Log` has no
/// `size()`, so it may be asked nothing.
#[derive(Default)]
pub struct PredicateCollections {
    /// The `Map`/`Set`/`Cache` fields a predicate calls `size()` on.
    pub sized: HashMap<String, StoreField>,
    /// The `Log` fields.
    pub logs: HashSet<String>,
    /// The `Cache` fields: a handler's `size()` counts the live entries at its clock, which a
    /// commit has not fixed, so a predicate may not ask it.
    pub caches: HashSet<String>,
}

impl PredicateCollections {
    /// The collections among an agent's `store` fields (a `Cell` is state, read by
    /// name as before).
    pub fn of(fields: &HashMap<String, StoreField>) -> Self {
        let mut out = Self::default();
        for (name, f) in fields {
            match f {
                StoreField::Cell(_) => {}
                StoreField::Log(_) => {
                    out.logs.insert(name.clone());
                }
                StoreField::Cache(..) => {
                    out.caches.insert(name.clone());
                }
                StoreField::Map(..) | StoreField::Set(_) => {
                    out.sized.insert(name.clone(), *f);
                }
            }
        }
        out
    }
}

/// #4034: the collection field `e` names, if it is one: a bare name (in an invariant, where it is
/// the shape `size()` takes, or in a transition, where it is refused), or `old.<field>` /
/// `new.<field>`. A name a lambda parameter in `shadowed` binds is that local, not the field.
fn predicate_collection_ref<'a>(
    e: &'a Expr,
    names: &PredicateCollections,
    shadowed: &[&str],
) -> Option<&'a Ident> {
    let known =
        |n: &str| names.sized.contains_key(n) || names.logs.contains(n) || names.caches.contains(n);
    match &e.kind {
        ExprKind::Ident(id) if known(&id.name) && !shadowed.contains(&id.name.as_str()) => Some(id),
        ExprKind::FieldAccess { receiver, field }
            if known(&field.name)
                && matches!(&receiver.kind, ExprKind::Ident(r) if (r.name == "old" || r.name == "new") && !shadowed.contains(&r.name.as_str())) =>
        {
            Some(field)
        }
        _ => None,
    }
}

/// #4034: `Int`, when `receiver.method(args)` is `size()` on a `store` collection
/// field inside an invariant or transition predicate: a bare field name in an
/// invariant, `old.<field>`/`new.<field>` in a transition (where `old` is in scope). Both
/// are pure contexts: a handler is effectful, so its `size()` stays an `Effect[Int]`. A
/// local of the field's name (a lambda parameter) is that local, and the other shape is
/// left to the ordinary typing, which refuses it.
fn predicate_collection_size(
    receiver: &Expr,
    method: &Ident,
    args: &[Expr],
    ctx: &Ctx,
) -> Option<TyId> {
    if ctx.effectful || method.name != "size" || !args.is_empty() || ctx.store_fields.is_empty() {
        return None;
    }
    let step = ctx.lookup("old").is_some();
    let name = match &receiver.kind {
        ExprKind::Ident(id) if !step && ctx.lookup(&id.name).is_none() => &id.name,
        ExprKind::FieldAccess { receiver: r, field }
            if step
                && matches!(&r.kind, ExprKind::Ident(o) if (o.name == "old" || o.name == "new") && ctx.lookup(&o.name).is_some()) =>
        {
            &field.name
        }
        _ => return None,
    };
    ctx.store_fields
        .get(name)
        .is_some_and(|f| !matches!(f, StoreField::Cell(_)))
        .then(|| ctx.tys.intern(Ty::Base(BaseType::Int)))
}

/// #4034: the first read of a collection field that is not `size()`, as the
/// `collection_scan` error for an `invariant` (`kind` is `"invariant"`) or a
/// `transition`. A predicate runs at every commit, so `contains`, `get` or a
/// query would read the collection each time; `size()` reads one count.
fn collection_scan_error(
    pred: &Expr,
    names: &PredicateCollections,
    step: bool,
    owner: &str,
) -> Option<CompileError> {
    if names.sized.is_empty() && names.logs.is_empty() && names.caches.is_empty() {
        return None;
    }
    let kind = if step { "transition" } else { "invariant" };
    #[derive(Clone, Copy, PartialEq)]
    enum ScanKind {
        Sized,
        Log,
        Cache,
    }
    fn walk<'a>(
        e: &'a Expr,
        names: &PredicateCollections,
        step: bool,
        shadowed: &[&'a str],
    ) -> Option<(&'a Ident, ScanKind)> {
        if let ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } = &e.kind
            && method.name == "size"
            && args.is_empty()
            && let Some(f) = predicate_collection_ref(receiver, names, shadowed)
            && names.sized.contains_key(&f.name)
            // The shape `size()` takes: a bare name in an invariant, `old.`/`new.` in a transition.
            && matches!(&receiver.kind, ExprKind::FieldAccess { .. }) == step
        {
            return None;
        }
        if let Some(f) = predicate_collection_ref(e, names, shadowed) {
            let kind = if names.logs.contains(&f.name) {
                ScanKind::Log
            } else if names.caches.contains(&f.name) {
                ScanKind::Cache
            } else {
                ScanKind::Sized
            };
            return Some((f, kind));
        }
        if let ExprKind::Lambda(lam) = &e.kind {
            let mut inner = shadowed.to_vec();
            inner.extend(lam.params.iter().map(|p| p.name.name.as_str()));
            return walk(&lam.body, names, step, &inner);
        }
        bynk_syntax::ast::expr_children(e)
            .into_iter()
            .find_map(|c| walk(c, names, step, shadowed))
    }
    let (field, scan) = walk(pred, names, step, &[])?;
    let is_log = scan == ScanKind::Log;
    let what = format!(
        "{} runs at every commit, so reading `{}` beyond its `size()` would read the collection each time",
        if step { "a transition" } else { "an invariant" },
        field.name
    );
    let message = if is_log {
        format!(
            "{kind} `{owner}` can't read `{}`: a `Log` has no `size()`, and its entries are not read at a commit",
            field.name
        )
    } else if scan == ScanKind::Cache {
        format!(
            "{kind} `{owner}` can't read `{}`: a `Cache` counts only its live entries, and a commit has no clock to judge them by",
            field.name
        )
    } else {
        format!(
            "{kind} `{owner}` can't read `{}` beyond its `size()`",
            field.name
        )
    };
    Some(
        CompileError::new(
            if step {
                "bynk.transition.collection_scan"
            } else {
                "bynk.invariant.collection_scan"
            },
            field.span,
            message,
        )
        .with_note(what)
        .with_note(format!(
            "check it in the handler that writes `{}`{}",
            field.name,
            if is_log || scan == ScanKind::Cache {
                String::new()
            } else {
                format!(", or bound it with `{}.size()`", field.name)
            }
        )),
    )
}

/// Check an agent's invariant declarations (v0.80 §14). Each predicate is a pure
/// `Bool`-typed expression over the agent's state fields (referenced by bare
/// name), plus `implies`/`is`. The pass enforces:
///
/// - `bynk.invariant.duplicate_name` — two invariants share a name.
/// - `bynk.invariant.cross_agent_reference` — a predicate names another agent
///   (§14 closes that door; sagas/scenarios are the cross-agent tools).
/// - `bynk.invariant.impure_predicate` — a predicate uses an effectful or
///   test-only construct (Effect, `?` propagation, `expect`, `Val`).
/// - `bynk.invariant.not_bool` — the predicate does not type to `Bool`.
///
/// Store `Cell` fields are placed in scope as the predicate's locals; invariants
/// read fields directly by bare name, mirroring the design-notes worked examples.
#[allow(clippy::too_many_arguments)]
pub fn check_invariants(
    invariants: &[Invariant],
    // A `store`-bearing agent's invariants reference its `Cell` fields by bare
    // name (a pure read of the staged value), so they form the predicate scope.
    store_cells: &HashMap<String, TyId>,
    collections: &PredicateCollections,
    agent_name: &str,
    input: &ResolvedCommons,
    tys: &Types,
    expr_types: &mut HashMap<ExprId, TypedExpr>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    hints: &mut HintSink,
    locals: &mut LocalsSink,
    requirements: &mut RequirementSink,
    callees: &mut HashMap<ExprId, Callee>,
) {
    // Duplicate-name check across the agent's invariants.
    let mut seen: HashMap<&str, ()> = HashMap::new();
    for inv in invariants {
        if seen.insert(inv.name.name.as_str(), ()).is_some() {
            errors.push(
                CompileError::new(
                    "bynk.invariant.duplicate_name",
                    inv.name.span,
                    format!(
                        "agent `{agent_name}` declares more than one invariant named `{}`",
                        inv.name.name
                    ),
                )
                .with_note("give each invariant a distinct name"),
            );
        }
    }

    // Build the predicate scope once: each `store` `Cell` is in scope by bare
    // name (a `Cell` reads as its element type).
    let mut field_scope: HashMap<String, TyId> = HashMap::new();
    for (name, ty) in store_cells {
        field_scope.insert(name.clone(), *ty);
    }
    for inv in invariants {
        if let Some(e) = collection_scan_error(&inv.predicate, collections, false, &inv.name.name) {
            errors.push(e);
            continue;
        }
        // Reject cross-agent references and impure/effectful constructs before
        // type-checking, so the bespoke diagnostics win over any cascade.
        if let Some(span) = predicate_cross_agent_ref(&inv.predicate, input) {
            errors.push(
                CompileError::new(
                    "bynk.invariant.cross_agent_reference",
                    span,
                    format!(
                        "invariant `{}` references another agent; invariants constrain a \
                         single agent's reachable states",
                        inv.name.name
                    ),
                )
                .with_note(
                    "a property that genuinely spans agents belongs in a saga or a scenario, \
                     not an invariant — see §14",
                ),
            );
            continue;
        }
        if let Some(span) = predicate_impure_construct(&inv.predicate) {
            errors.push(
                CompileError::new(
                    "bynk.invariant.impure_predicate",
                    span,
                    format!(
                        "invariant `{}` uses an effectful or test-only construct; invariant \
                         predicates must be pure",
                        inv.name.name
                    ),
                )
                .with_note(
                    "an invariant predicate may read state fields and call pure value methods, \
                     but not perform effects",
                ),
            );
            continue;
        }

        let bool_ty = tys.intern(Ty::Base(BaseType::Bool));
        let mut ctx = Ctx {
            input,
            tys,
            expr_types,
            errors,
            refs,
            hints,
            locals,
            requirements,
            callees,
            scopes: vec![field_scope.clone()],
            list_lens: HashMap::new(),
            const_creds: HashMap::new(),
            row_links: HashMap::new(),
            let_ranges: HashMap::new(),
            is_binding_cache: HashMap::new(),
            admitted_literals: HashMap::new(),
            pattern_binding_types: HashMap::new(),
            let_else_removals: HashMap::new(),
            let_else_scrutinees: HashMap::new(),
            store_writing_lambdas: HashMap::new(),
            question_let_binders: HashMap::new(),
            return_ty: bool_ty,
            return_ty_span: inv.predicate.span,
            // A predicate is a pure expression — effectful operations (capability
            // calls, `<-`) are not permitted and are rejected as type errors.
            effectful: false,
            agent_state_ty: None,
            commit_seen: false,
            fold_init_expected: None,
            kernel_call_expected: None,
            kernel_retry_depth: 0,
            tcp_closures: Vec::new(),
            caps: CapabilityCtx {
                capabilities: HashMap::new(),
                declared_capabilities: HashMap::new(),
                given_remaining: HashSet::new(),
                given_used: HashSet::new(),
                given_entries: Vec::new(),
                given_anchor: None,
                ..Default::default()
            },
            in_test_body: false,
            lambda_depth: 0,
            claims_binder: None,
            envelope_binder: None,
            claims_sum_arms: Vec::new(),
            test_services: HashMap::new(),
            call_site_actor: None,
            test_actors: HashMap::new(),
            type_vars: HashSet::new(),
            eq: EqScope::default(),
            last_witness: None,
            store_fields: collections.sized.clone(),
            // #4980: an invariant's bare `Cell` names are uses of the agent's `store` fields.
            unrecorded_args: None,
            store_names: Some(StoreNames {
                agent: agent_name.to_string(),
                cells: field_scope.keys().cloned().collect(),
                collections: HashSet::new(),
                params: HashSet::new(),
                writing: None,
            }),
            in_agent_handler: false,
            in_service_handler: false,
            http_non_get: false,
            in_fn_body: false,
            test_values: false,
        };
        let pred_ty = type_of(&inv.predicate, Some(bool_ty), &mut ctx);
        if let Some(t) = pred_ty
            && t.base(tys) != Some(BaseType::Bool)
        {
            ctx.errors.push(
                CompileError::new(
                    "bynk.invariant.not_bool",
                    inv.predicate.span,
                    format!(
                        "invariant `{}` predicate has type `{}`, but an invariant must be `Bool`",
                        inv.name.name,
                        t.display(tys)
                    ),
                )
                .with_note("an invariant predicate is a `Bool`-valued property of the state"),
            );
        }
    }
}

/// Check a function's contract clauses (v0.115 §, testing track slice 3). A
/// contract is the invariant predicate attached to a function (ADR 0144 — one
/// predicate surface): each `requires`/`ensures` is a pure `Bool`-typed
/// expression, `requires` over the parameters and `ensures` over the parameters
/// plus `result` (the return value; the awaited element for an `Effect`). The
/// pass enforces, mirroring [`check_invariants`]:
///
/// - `bynk.contract.duplicate_name` — two clauses (across `requires`/`ensures`)
///   share a name; the name rides the failure report and dedup.
/// - `bynk.contract.result_in_requires` — a precondition references `result`
///   (the return value is not yet bound on entry).
/// - `bynk.contract.impure_predicate` — a clause uses an effectful or test-only
///   construct (Effect, `?` propagation, `expect`, `Val`).
/// - `bynk.contract.not_bool` — a clause does not type to `Bool`.
///
/// Distinct from ADR 0127's capability `@requires` annotation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_contracts(
    requires: &[Contract],
    ensures: &[Contract],
    // The function's parameters in scope by bare name (plus `self` for a
    // method), the shared predicate scope for both clause kinds.
    param_scope: &HashMap<String, TyId>,
    // The declared return type, awaited for an `Effect` — the type of `result`
    // inside an `ensures` predicate.
    result_ty: TyId,
    // True when a parameter is literally named `result`; then `result` in a
    // `requires` is that parameter, not the (unbound) return value.
    has_result_param: bool,
    fn_label: &str,
    input: &ResolvedCommons,
    expr_types: &mut HashMap<ExprId, TypedExpr>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    hints: &mut HintSink,
    locals: &mut LocalsSink,
    requirements: &mut RequirementSink,
    callees: &mut HashMap<ExprId, Callee>,
    type_vars: &HashSet<String>,
    eq: &EqScope,
    tys: &Types,
) {
    // Duplicate-name check across *all* clauses — the name is the dedup key for
    // the failure report and the redundant-test flag, so it is unique per fn.
    let mut seen: HashMap<&str, ()> = HashMap::new();
    for c in requires.iter().chain(ensures.iter()) {
        if seen.insert(c.name.name.as_str(), ()).is_some() {
            errors.push(
                CompileError::new(
                    "bynk.contract.duplicate_name",
                    c.name.span,
                    format!(
                        "{fn_label} declares more than one contract clause named `{}`",
                        c.name.name
                    ),
                )
                .with_note("give each `requires`/`ensures` clause a distinct name"),
            );
        }
    }

    // Type-check one clause predicate in the given scope, emitting the shared
    // impurity / non-`Bool` diagnostics.
    let check_clause = |c: &Contract,
                        scope: HashMap<String, TyId>,
                        expr_types: &mut HashMap<ExprId, TypedExpr>,
                        errors: &mut Vec<CompileError>,
                        refs: &mut RefSink,
                        hints: &mut HintSink,
                        locals: &mut LocalsSink,
                        requirements: &mut RequirementSink,
                        callees: &mut HashMap<ExprId, Callee>| {
        if let Some(span) = predicate_impure_construct(&c.predicate) {
            errors.push(
                CompileError::new(
                    "bynk.contract.impure_predicate",
                    span,
                    format!(
                        "contract clause `{}` uses an effectful or test-only construct; a \
                             contract predicate must be pure",
                        c.name.name
                    ),
                )
                .with_note(
                    "a contract predicate may read the parameters (and `result`) and call \
                         pure value methods, but not perform effects",
                ),
            );
            return;
        }
        let bool_ty = tys.intern(Ty::Base(BaseType::Bool));
        let mut ctx = Ctx {
            input,
            tys,
            expr_types,
            errors,
            refs,
            hints,
            locals,
            requirements,
            callees,
            scopes: vec![scope],
            list_lens: HashMap::new(),
            const_creds: HashMap::new(),
            row_links: HashMap::new(),
            let_ranges: HashMap::new(),
            is_binding_cache: HashMap::new(),
            admitted_literals: HashMap::new(),
            pattern_binding_types: HashMap::new(),
            let_else_removals: HashMap::new(),
            let_else_scrutinees: HashMap::new(),
            store_writing_lambdas: HashMap::new(),
            question_let_binders: HashMap::new(),
            return_ty: bool_ty,
            return_ty_span: c.predicate.span,
            effectful: false,
            agent_state_ty: None,
            commit_seen: false,
            fold_init_expected: None,
            kernel_call_expected: None,
            kernel_retry_depth: 0,
            tcp_closures: Vec::new(),
            caps: CapabilityCtx {
                capabilities: HashMap::new(),
                declared_capabilities: HashMap::new(),
                given_remaining: HashSet::new(),
                given_used: HashSet::new(),
                given_entries: Vec::new(),
                given_anchor: None,
                ..Default::default()
            },
            in_test_body: false,
            lambda_depth: 0,
            claims_binder: None,
            envelope_binder: None,
            claims_sum_arms: Vec::new(),
            test_services: HashMap::new(),
            call_site_actor: None,
            test_actors: HashMap::new(),
            type_vars: type_vars.clone(),
            eq: eq.clone(),
            last_witness: None,
            store_fields: HashMap::new(),
            unrecorded_args: None,
            store_names: None,
            in_agent_handler: false,
            in_service_handler: false,
            http_non_get: false,
            in_fn_body: false,
            test_values: false,
        };
        let pred_ty = type_of(&c.predicate, Some(bool_ty), &mut ctx);
        if let Some(t) = pred_ty
            && t.base(tys) != Some(BaseType::Bool)
        {
            ctx.errors.push(
                CompileError::new(
                    "bynk.contract.not_bool",
                    c.predicate.span,
                    format!(
                        "contract clause `{}` predicate has type `{}`, but a contract clause \
                             must be `Bool`",
                        c.name.name,
                        t.display(tys)
                    ),
                )
                .with_note("a contract predicate is a `Bool`-valued claim over the arguments"),
            );
        }
    };

    for c in requires {
        // `result` is the *return value* — not in scope on entry. A `requires`
        // that names it is a scope error with a bespoke diagnostic (unless a
        // parameter is literally named `result`, in which case it is that param).
        if !has_result_param && let Some(span) = predicate_references_result(&c.predicate) {
            errors.push(
                CompileError::new(
                    "bynk.contract.result_in_requires",
                    span,
                    format!(
                        "precondition `{}` references `result`, but the return value is not bound \
                         until the function returns",
                        c.name.name
                    ),
                )
                .with_note("`result` is only in scope inside an `ensures` clause"),
            );
            continue;
        }
        check_clause(
            c,
            param_scope.clone(),
            expr_types,
            errors,
            refs,
            hints,
            locals,
            requirements,
            callees,
        );
    }

    for c in ensures {
        // `ensures` scope = parameters + `result` (the return value; awaited for
        // an `Effect`). A parameter named `result` is shadowed by the binding.
        let mut scope = param_scope.clone();
        scope.insert("result".to_string(), result_ty);
        check_clause(
            c,
            scope,
            expr_types,
            errors,
            refs,
            hints,
            locals,
            requirements,
            callees,
        );
    }
}

/// Check an agent's step invariants (v0.116 §, testing track slice 4). A
/// `transition` is the invariant predicate widened to the *step* (ADR 0144 — one
/// predicate surface): a pure `Bool` predicate over the `old`/`new` state pair,
/// each bound to the agent's synthetic state record (`state_ty`), so `old.status`
/// / `new.status` resolve like any record field. The pass enforces, mirroring
/// [`check_invariants`]:
///
/// - `bynk.transition.duplicate_name` — two transitions share a name (the name
///   rides the `InvariantViolation` failure report).
/// - `bynk.transition.impure_predicate` — a predicate uses an effectful or
///   test-only construct.
/// - `bynk.transition.no_step_reference` — a predicate references neither `old`
///   nor `new`; it is a snapshot claim misfiled as a step (use `invariant`).
/// - `bynk.transition.not_bool` — a predicate does not type to `Bool`.
///
/// Placement is enforced structurally by the grammar (a `transition` is an
/// agent-body-only declaration), so there is no "transition on a non-agent"
/// diagnostic to raise here.
#[allow(clippy::too_many_arguments)]
pub fn check_transitions(
    transitions: &[Transition],
    // The agent's synthetic state record type — both `old` and `new` are bound to
    // it, so `old.field` / `new.field` read as the field's element type.
    state_ty: TyId,
    agent_name: &str,
    collections: &PredicateCollections,
    // Resolved commons carrying the synthetic `<Agent>State` record so field
    // access on `old`/`new` resolves.
    input: &ResolvedCommons,
    expr_types: &mut HashMap<ExprId, TypedExpr>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    hints: &mut HintSink,
    locals: &mut LocalsSink,
    requirements: &mut RequirementSink,
    callees: &mut HashMap<ExprId, Callee>,
    tys: &Types,
) {
    // Duplicate-name check across the agent's transitions.
    let mut seen: HashMap<&str, ()> = HashMap::new();
    for tr in transitions {
        if seen.insert(tr.name.name.as_str(), ()).is_some() {
            errors.push(
                CompileError::new(
                    "bynk.transition.duplicate_name",
                    tr.name.span,
                    format!(
                        "agent `{agent_name}` declares more than one transition named `{}`",
                        tr.name.name
                    ),
                )
                .with_note("give each transition a distinct name"),
            );
        }
    }

    // Both `old` and `new` are in scope as the state record.
    let mut scope: HashMap<String, TyId> = HashMap::new();
    scope.insert("old".to_string(), state_ty);
    scope.insert("new".to_string(), state_ty);

    for tr in transitions {
        if let Some(e) = collection_scan_error(&tr.predicate, collections, true, &tr.name.name) {
            errors.push(e);
            continue;
        }
        // Reject cross-agent references and impure constructs before type-checking,
        // so the bespoke diagnostics win over any cascade.
        if let Some(span) = predicate_cross_agent_ref(&tr.predicate, input) {
            errors.push(
                CompileError::new(
                    "bynk.transition.cross_agent_reference",
                    span,
                    format!(
                        "transition `{}` references another agent; a step invariant \
                         constrains a single agent's own state move",
                        tr.name.name
                    ),
                )
                .with_note(
                    "a property that genuinely spans agents belongs in a saga or a scenario, \
                     not a transition",
                ),
            );
            continue;
        }
        if let Some(span) = predicate_impure_construct(&tr.predicate) {
            errors.push(
                CompileError::new(
                    "bynk.transition.impure_predicate",
                    span,
                    format!(
                        "transition `{}` uses an effectful or test-only construct; a step \
                         invariant predicate must be pure",
                        tr.name.name
                    ),
                )
                .with_note(
                    "a transition predicate may read the `old`/`new` state and call pure value \
                     methods, but not perform effects",
                ),
            );
            continue;
        }
        // A transition that mentions neither `old` nor `new` is not a step claim —
        // it is a snapshot invariant misfiled. Flag it conservatively.
        if predicate_references_old_or_new(&tr.predicate).is_none() {
            errors.push(
                CompileError::new(
                    "bynk.transition.no_step_reference",
                    tr.predicate.span,
                    format!(
                        "transition `{}` references neither `old` nor `new`, so it constrains a \
                         single state, not a step",
                        tr.name.name
                    ),
                )
                .with_note(
                    "a claim about one committed state is an `invariant`, not a `transition`",
                ),
            );
            continue;
        }

        let bool_ty = tys.intern(Ty::Base(BaseType::Bool));
        let mut ctx = Ctx {
            input,
            tys,
            expr_types,
            errors,
            refs,
            hints,
            locals,
            requirements,
            callees,
            scopes: vec![scope.clone()],
            list_lens: HashMap::new(),
            const_creds: HashMap::new(),
            row_links: HashMap::new(),
            let_ranges: HashMap::new(),
            is_binding_cache: HashMap::new(),
            admitted_literals: HashMap::new(),
            pattern_binding_types: HashMap::new(),
            let_else_removals: HashMap::new(),
            let_else_scrutinees: HashMap::new(),
            store_writing_lambdas: HashMap::new(),
            question_let_binders: HashMap::new(),
            return_ty: bool_ty,
            return_ty_span: tr.predicate.span,
            effectful: false,
            agent_state_ty: None,
            commit_seen: false,
            fold_init_expected: None,
            kernel_call_expected: None,
            kernel_retry_depth: 0,
            tcp_closures: Vec::new(),
            caps: CapabilityCtx {
                capabilities: HashMap::new(),
                declared_capabilities: HashMap::new(),
                given_remaining: HashSet::new(),
                given_used: HashSet::new(),
                given_entries: Vec::new(),
                given_anchor: None,
                ..Default::default()
            },
            in_test_body: false,
            lambda_depth: 0,
            claims_binder: None,
            envelope_binder: None,
            claims_sum_arms: Vec::new(),
            test_services: HashMap::new(),
            call_site_actor: None,
            test_actors: HashMap::new(),
            type_vars: HashSet::new(),
            eq: EqScope::default(),
            last_witness: None,
            store_fields: collections.sized.clone(),
            // #4980: `old.field` / `new.field` read the agent's `<Agent>State` record.
            unrecorded_args: None,
            store_names: Some(StoreNames {
                agent: agent_name.to_string(),
                cells: HashSet::new(),
                collections: HashSet::new(),
                params: HashSet::new(),
                writing: None,
            }),
            in_agent_handler: false,
            in_service_handler: false,
            http_non_get: false,
            in_fn_body: false,
            test_values: false,
        };
        let pred_ty = type_of(&tr.predicate, Some(bool_ty), &mut ctx);
        if let Some(t) = pred_ty
            && t.base(tys) != Some(BaseType::Bool)
        {
            ctx.errors.push(
                CompileError::new(
                    "bynk.transition.not_bool",
                    tr.predicate.span,
                    format!(
                        "transition `{}` predicate has type `{}`, but a transition must be `Bool`",
                        tr.name.name,
                        t.display(tys)
                    ),
                )
                .with_note("a transition predicate is a `Bool`-valued property of the state move"),
            );
        }
    }
}

/// If the predicate references `old` or `new` (a bare identifier) anywhere,
/// return the span of the first such reference. Used to flag a `transition` that
/// makes no step claim.
fn predicate_references_old_or_new(e: &Expr) -> Option<Span> {
    match &e.kind {
        ExprKind::Ident(id) if id.name == "old" || id.name == "new" => Some(id.span),
        _ => bynk_syntax::ast::expr_children(e)
            .into_iter()
            .find_map(predicate_references_old_or_new),
    }
}

/// If the predicate references `result` (a bare identifier) anywhere, return the
/// span of the first such reference. Used to reject `result` in a `requires`.
fn predicate_references_result(e: &Expr) -> Option<Span> {
    match &e.kind {
        ExprKind::Ident(id) if id.name == "result" => Some(id.span),
        _ => bynk_syntax::ast::expr_children(e)
            .into_iter()
            .find_map(predicate_references_result),
    }
}

/// If the predicate references another agent (by bare name, call, or qualified
/// constructor), return the span of the first such reference. Used by the
/// invariant well-formedness pass to forbid cross-agent predicates.
fn predicate_cross_agent_ref(e: &Expr, input: &ResolvedCommons) -> Option<Span> {
    let is_agent = |name: &str| input.agents.contains_key(name);
    match &e.kind {
        ExprKind::Ident(id) if is_agent(&id.name) => Some(id.span),
        ExprKind::Call { name, .. } if is_agent(&name.name) => Some(name.span),
        ExprKind::RecordConstruction { type_name, .. } if is_agent(&type_name.name) => {
            Some(type_name.span)
        }
        _ => bynk_syntax::ast::expr_children(e)
            .into_iter()
            .find_map(|c| predicate_cross_agent_ref(c, input)),
    }
}

/// State-migrations S2 (#2224, track §3.3): check each `migrate` step's body
/// on its own terms, with no lock: the old parameter names a record type, the
/// body is pure and key-free, each `:=` targets a `Cell` or `Map` field with a
/// value of that field's type, and no field is assigned twice (record-literal
/// semantics). What the lock alone can check (the old shape against the
/// recorded version, and which changes the step covers) is
/// `schema_registry::reconcile_agents`'s.
///
/// A bare current field reads its *carried* value, so the scope is the agent's
/// `Cell` fields (as for invariants) plus `old` and each `let` in order.
#[allow(clippy::too_many_arguments)]
pub fn check_migrations(
    agent: &AgentDecl,
    store_cells: &HashMap<String, TyId>,
    types: &HashMap<String, Arc<TypeDecl>>,
    input: &ResolvedCommons,
    tys: &Types,
    expr_types: &mut HashMap<ExprId, TypedExpr>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    hints: &mut HintSink,
    locals: &mut LocalsSink,
    requirements: &mut RequirementSink,
    callees: &mut HashMap<ExprId, Callee>,
) {
    let key = agent.key_name.name.as_str();
    let mut seen_from: HashMap<i64, ()> = HashMap::new();
    for step in &agent.migrations {
        if seen_from.insert(step.from, ()).is_some() {
            errors.push(
                CompileError::new(
                    "bynk.agent.migrate_duplicate",
                    step.from_span,
                    format!(
                        "agent `{}` declares more than one `migrate from {}` step",
                        agent.name.name, step.from
                    ),
                )
                .with_note("merge them into one step: a stored version runs exactly one step"),
            );
        }
        let mut scope: HashMap<String, TyId> = store_cells.clone();
        if let Some(old) = &step.old {
            let is_record = match &old.type_ref {
                TypeRef::Named(id) => types
                    .get(&id.name)
                    .is_some_and(|d| matches!(d.body, TypeBody::Record(_))),
                _ => false,
            };
            if !is_record {
                errors.push(
                    CompileError::new(
                        "bynk.agent.migrate_shape_mismatch",
                        old.name.span.merge(old.type_ref.span()),
                        format!(
                            "`migrate from {}`'s `{}` must name a record type declaring the \
                             version-{} fields the step reads",
                            step.from, old.name.name, step.from
                        ),
                    )
                    .with_note(
                        "declare the old shape as a type, e.g. `type CartV1 = { owner: String }`",
                    ),
                );
            } else if let Some(ty) = resolve_type_ref(&old.type_ref, types, tys) {
                record_type_refs(&old.type_ref, types, &HashSet::new(), refs);
                scope.insert(old.name.name.clone(), ty);
            }
        }
        // The value type a `:=` to each assignable field takes.
        let assignable: HashMap<&str, Option<TyId>> = agent
            .store_fields
            .iter()
            .filter_map(|f| {
                let value = match (f.kind.head.name.as_str(), f.kind.args.as_slice()) {
                    ("Cell", [t]) => resolve_type_ref(t, types, tys),
                    ("Map", [k, v]) => resolve_type_ref(
                        &TypeRef::Map(Box::new(k.clone()), Box::new(v.clone()), f.kind.span),
                        types,
                        tys,
                    ),
                    _ => return None,
                };
                Some((f.name.name.as_str(), value))
            })
            .collect();
        let mut assigned: HashMap<String, ()> = HashMap::new();
        let mut ctx = Ctx {
            input,
            tys,
            expr_types: &mut *expr_types,
            errors: &mut *errors,
            refs: &mut *refs,
            hints: &mut *hints,
            locals: &mut *locals,
            requirements: &mut *requirements,
            callees: &mut *callees,
            scopes: vec![scope],
            list_lens: HashMap::new(),
            const_creds: HashMap::new(),
            row_links: HashMap::new(),
            let_ranges: HashMap::new(),
            is_binding_cache: HashMap::new(),
            admitted_literals: HashMap::new(),
            pattern_binding_types: HashMap::new(),
            let_else_removals: HashMap::new(),
            let_else_scrutinees: HashMap::new(),
            store_writing_lambdas: HashMap::new(),
            question_let_binders: HashMap::new(),
            return_ty: tys.intern(Ty::Unit),
            return_ty_span: step.span,
            // A step is pure: no capability calls, no `<-` (track §3.3).
            effectful: false,
            agent_state_ty: None,
            commit_seen: false,
            fold_init_expected: None,
            kernel_call_expected: None,
            kernel_retry_depth: 0,
            tcp_closures: Vec::new(),
            caps: CapabilityCtx {
                capabilities: HashMap::new(),
                declared_capabilities: HashMap::new(),
                given_remaining: HashSet::new(),
                given_used: HashSet::new(),
                given_entries: Vec::new(),
                given_anchor: None,
                ..Default::default()
            },
            in_test_body: false,
            lambda_depth: 0,
            claims_binder: None,
            envelope_binder: None,
            claims_sum_arms: Vec::new(),
            test_services: HashMap::new(),
            call_site_actor: None,
            test_actors: HashMap::new(),
            type_vars: HashSet::new(),
            eq: EqScope::default(),
            last_witness: None,
            store_fields: HashMap::new(),
            unrecorded_args: None,
            store_names: Some(StoreNames::of(agent)),
            in_agent_handler: false,
            in_service_handler: false,
            http_non_get: false,
            in_fn_body: false,
            test_values: false,
        };
        for item in &step.items {
            let value = match item {
                MigrateItem::Let(l) => Some(&l.value),
                MigrateItem::Assign(a) => Some(&a.value),
                MigrateItem::Drop(_) => None,
            };
            // A `let` rejected below still binds its name (to its annotation,
            // or the error type), so later items that use it report nothing
            // further (#2243 review).
            let bind_rejected_let = |ctx: &mut Ctx| {
                if let MigrateItem::Let(l) = item {
                    let ty = l
                        .type_annot
                        .as_ref()
                        .and_then(|t| resolve_type_ref(t, types, tys))
                        .unwrap_or_else(|| tys.intern(Ty::Error));
                    ctx.shadow_store_name(&l.name.name);
                    if let Some(top) = ctx.scopes.last_mut() {
                        top.insert(l.name.name.clone(), ty);
                    }
                }
            };
            if let Some(v) = value {
                if let Some(span) = predicate_impure_construct(v) {
                    ctx.errors.push(
                        CompileError::new(
                            "bynk.agent.migrate_impure",
                            span,
                            format!(
                                "`migrate from {}` uses an effectful or test-only construct; a \
                                 migration step must be pure",
                                step.from
                            ),
                        )
                        .with_note("a step may read `old` and the carried fields and call pure value methods"),
                    );
                    bind_rejected_let(&mut ctx);
                    continue;
                }
                if expr_reads_ident(v, key) && !ctx.scopes.iter().any(|s| s.contains_key(key)) {
                    ctx.errors.push(
                        CompileError::new(
                            "bynk.agent.migrate_impure",
                            v.span,
                            format!(
                                "`migrate from {}` reads the agent's key `{key}`; a migration \
                                 step is key-free",
                                step.from
                            ),
                        )
                        .with_note(
                            "a migration sweep wakes an instance by its object ID, which does not \
                             recover the key (track §3.6)",
                        ),
                    );
                    bind_rejected_let(&mut ctx);
                    continue;
                }
            }
            match item {
                MigrateItem::Let(l) => {
                    let annot = l
                        .type_annot
                        .as_ref()
                        .and_then(|t| resolve_type_ref(t, types, tys));
                    let ty = type_of(&l.value, annot, &mut ctx);
                    ctx.shadow_store_name(&l.name.name);
                    if let Some(ty) = annot.or(ty)
                        && let Some(top) = ctx.scopes.last_mut()
                    {
                        top.insert(l.name.name.clone(), ty);
                    }
                }
                MigrateItem::Assign(a) => {
                    let target = a.target.name.as_str();
                    ctx.record_store_target(&a.target);
                    if assigned.insert(target.to_string(), ()).is_some() {
                        ctx.errors.push(
                            CompileError::new(
                                "bynk.agent.migrate_duplicate_assignment",
                                a.target.span,
                                format!(
                                    "`migrate from {}` assigns `{target}` more than once",
                                    step.from
                                ),
                            )
                            .with_note(
                                "a step gives each field at most one value; a bare field reads \
                                 its carried value, never an earlier assignment",
                            ),
                        );
                    }
                    match assignable.get(target) {
                        Some(expected) => {
                            let _ = type_of(&a.value, *expected, &mut ctx);
                        }
                        None => {
                            let why = if agent.store_fields.iter().any(|f| f.name.name == target) {
                                "a `Set`, `Log` or `Cache` field has no value type to assign; \
                                 `drop` it to start it afresh"
                            } else {
                                "it is not one of the agent's `store` fields"
                            };
                            ctx.errors.push(CompileError::new(
                                "bynk.cell.invalid_target",
                                a.target.span,
                                format!(
                                    "`migrate from {}` cannot assign `{target}`: {why}",
                                    step.from
                                ),
                            ));
                        }
                    }
                }
                MigrateItem::Drop(d) => ctx.record_store_target(&d.field),
            }
        }
    }
}

/// If the predicate contains an effectful or test-only construct, return its
/// span. Capability misuse (an effect operation in a pure context) is left to
/// the type checker; this catches the syntactically-impure surface.
pub(crate) fn predicate_impure_construct(e: &Expr) -> Option<Span> {
    match &e.kind {
        ExprKind::EffectPure(_)
        | ExprKind::Question(_)
        | ExprKind::Expect(_)
        | ExprKind::Val { .. }
        | ExprKind::Observation(_)
        | ExprKind::Faults(_)
        | ExprKind::Trace { .. } => Some(e.span),
        _ => bynk_syntax::ast::expr_children(e)
            .into_iter()
            .find_map(predicate_impure_construct),
    }
}

/// The names a refinement's `where` may read (ADR 1203).
pub(crate) enum PredicateScope {
    /// `identity`, of this type, and `claims`: a refinement of a token's actor.
    Token(TyId),
    /// The fields of an actor's envelope, and the record type that declares them: a discriminator.
    Envelope {
        type_name: String,
        fields: Vec<(String, TyId)>,
    },
}

/// How a diagnostic names a refinement's predicate, by what it decides.
#[derive(Clone, Copy)]
struct PredicateSubject {
    name: &'static str,
    a: &'static str,
    reads: &'static str,
    example: &'static str,
}

impl PredicateScope {
    fn subject(&self) -> PredicateSubject {
        match self {
            PredicateScope::Token(_) => PredicateSubject {
                name: "admission predicate",
                a: "an admission predicate",
                reads: "`identity` and `claims`",
                example: "claims.get(\"role\") == Some(\"admin\")",
            },
            PredicateScope::Envelope { .. } => PredicateSubject {
                name: "discriminator",
                a: "a discriminator",
                reads: "its actor's envelope fields",
                example: "actor Push = GitHub where event == \"push\"",
            },
        }
    }
}

/// The envelope-refinement track's admission predicate (S1, ADR `admission-predicate-open-pure`): the
/// `where` of a refinement over a `Bearer` actor, as an open pure `Bool` expression over `identity`
/// (the base actor's identity type) and `claims` (a `TokenClaims`). Typed into `expr_types` and
/// `callees` so the emitter lowers it with the ordinary expression lowerer.
///
/// Refused, each with its own diagnostic:
///
/// - `bynk.actor.impure_predicate` — an effectful or test-only construct, an expression typed
///   `Effect[_]`, or a call to anything but a variant constructor, a refined type's `of`, or a
///   built-in kernel method (no user function calls at 1.0);
/// - `bynk.actor.not_bool` — the predicate does not type to `Bool`.
///
/// Returns whether the predicate is well formed, so a caller does not lower one that is not.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_admission_predicate(
    actor_name: &str,
    predicate: &Expr,
    names: PredicateScope,
    input: &ResolvedCommons,
    tys: &Types,
    expr_types: &mut HashMap<ExprId, TypedExpr>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    hints: &mut HintSink,
    locals: &mut LocalsSink,
    requirements: &mut RequirementSink,
    callees: &mut HashMap<ExprId, Callee>,
) -> bool {
    if let Some(span) = predicate_impure_construct(predicate) {
        errors.push(admission_impure_error(
            actor_name,
            names.subject(),
            span,
            "an effectful or test-only construct",
        ));
        return false;
    }
    let bool_ty = tys.intern(Ty::Base(BaseType::Bool));
    let errors_before = errors.len();
    let subject = names.subject();
    // A bare name in a discriminator is a use of the envelope's field, as one in an agent's handler
    // is a use of its `store` field.
    let field_owner = match &names {
        PredicateScope::Token(_) => None,
        PredicateScope::Envelope { type_name, fields } => Some(StoreNames {
            agent: type_name.clone(),
            cells: fields.iter().map(|(name, _)| name.clone()).collect(),
            collections: HashSet::new(),
            params: HashSet::new(),
            writing: None,
        }),
    };
    let scope: HashMap<String, TyId> = match names {
        PredicateScope::Token(identity) => HashMap::from([
            ("identity".to_string(), identity),
            ("claims".to_string(), tys.intern(Ty::TokenClaims)),
        ]),
        PredicateScope::Envelope { fields, .. } => fields.into_iter().collect(),
    };
    let mut ctx = Ctx {
        input,
        tys,
        expr_types,
        errors,
        refs,
        hints,
        locals,
        requirements,
        callees,
        scopes: vec![scope],
        list_lens: HashMap::new(),
        const_creds: HashMap::new(),
        row_links: HashMap::new(),
        let_ranges: HashMap::new(),
        is_binding_cache: HashMap::new(),
        admitted_literals: HashMap::new(),
        pattern_binding_types: HashMap::new(),
        let_else_removals: HashMap::new(),
        let_else_scrutinees: HashMap::new(),
        store_writing_lambdas: HashMap::new(),
        question_let_binders: HashMap::new(),
        return_ty: bool_ty,
        return_ty_span: predicate.span,
        effectful: false,
        agent_state_ty: None,
        commit_seen: false,
        fold_init_expected: None,
        kernel_call_expected: None,
        kernel_retry_depth: 0,
        tcp_closures: Vec::new(),
        caps: CapabilityCtx {
            capabilities: HashMap::new(),
            declared_capabilities: HashMap::new(),
            given_remaining: HashSet::new(),
            given_used: HashSet::new(),
            given_entries: Vec::new(),
            given_anchor: None,
            ..Default::default()
        },
        in_test_body: false,
        lambda_depth: 0,
        claims_binder: None,
        envelope_binder: None,
        claims_sum_arms: Vec::new(),
        test_services: HashMap::new(),
        call_site_actor: None,
        test_actors: HashMap::new(),
        type_vars: HashSet::new(),
        eq: EqScope::default(),
        last_witness: None,
        store_fields: HashMap::new(),
        unrecorded_args: None,
        store_names: field_owner,
        in_agent_handler: false,
        in_service_handler: false,
        http_non_get: false,
        in_fn_body: false,
        test_values: false,
    };
    let pred_ty = type_of(predicate, Some(bool_ty), &mut ctx);
    let typed_bool = pred_ty.is_some_and(|t| t.base(tys) == Some(BaseType::Bool));
    if let Some(t) = pred_ty
        && t.base(tys) != Some(BaseType::Bool)
    {
        ctx.errors.push(
            CompileError::new(
                "bynk.actor.not_bool",
                predicate.span,
                format!(
                    "the {} of `{actor_name}` has type `{}`, but it must be `Bool`",
                    subject.name,
                    t.display(tys)
                ),
            )
            .with_note(format!(
                "{} is a `Bool` over {}, e.g. `{}`",
                subject.a, subject.reads, subject.example
            )),
        );
    }
    let clean = ctx.errors.len() == errors_before && typed_bool;
    if clean {
        // The predicate typed cleanly: now the purity walks that read the checked types.
        if let Some(span) = effect_in_predicate(predicate, ctx.expr_types, tys) {
            ctx.errors.push(admission_impure_error(
                actor_name,
                subject,
                span,
                "an effect",
            ));
            return false;
        }
        if let Some(span) = admission_disallowed_call(predicate, ctx.callees) {
            ctx.errors.push(
                admission_impure_error(actor_name, subject, span, "a call to a user function")
                    .with_note(format!("{} may use variant constructors, refined-type `of` and built-in methods; calling a function is an additive extension for later", subject.a)),
            );
            return false;
        }
    }
    clean
}

fn admission_impure_error(
    actor_name: &str,
    subject: PredicateSubject,
    span: Span,
    what: &str,
) -> CompileError {
    CompileError::new(
        "bynk.actor.impure_predicate",
        span,
        format!(
            "the {} of `{actor_name}` contains {what}; {} must be pure",
            subject.name, subject.a
        ),
    )
    .with_note(format!(
        "{} reads {} and uses pure built-in methods",
        subject.a, subject.reads
    ))
}

/// The first call in `e` whose resolved callee is not a variant constructor, a refined type's `of`
/// or a built-in kernel method: a call of a user function (or a function-typed value, a static, a
/// method), a capability or an actor operation.
fn admission_disallowed_call(e: &Expr, callees: &HashMap<ExprId, Callee>) -> Option<Span> {
    if let Some(callee) = callees.get(&e.id)
        && !matches!(
            callee,
            Callee::Ctor { .. }
                | Callee::Refine(_)
                | Callee::EnumFromWireName(_)
                | Callee::Kernel { .. }
        )
    {
        return Some(e.span);
    }
    bynk_syntax::ast::expr_children(e)
        .into_iter()
        .find_map(|c| admission_disallowed_call(c, callees))
}

/// #3774 (ADR 0144 D3): the first sub-expression of a test predicate (an
/// `expect`, or an observation's `with`) whose checked type is `Effect[_]`.
///
/// Typing already refuses an `Effect` where a value is compared, matched or
/// unwrapped, but not one held inside a pure expression
/// (`[Logger.log("x")].length() == 1`). A capability call lowers to an eager
/// call on the case's recording `deps`, so such a predicate would run the
/// effect and corrupt the observation counts (#3768). Run after the predicate
/// is typed: the rule reads `expr_types`, not call shapes.
///
/// `expect`'s own constructs are not walked: a `faults` claim awaits its call
/// by design (#1706), an observation's subject is named rather than called, and
/// `trace(Cap.op)` reads the recording. An observation's `with` predicate is
/// checked where the observation is, under its own code.
pub(crate) fn effect_in_predicate(
    e: &Expr,
    expr_types: &HashMap<ExprId, TypedExpr>,
    tys: &Types,
) -> Option<Span> {
    match &e.kind {
        ExprKind::Faults(_) | ExprKind::Observation(_) | ExprKind::Trace { .. } => None,
        _ if expr_types.get(&e.id).is_some_and(|t| t.ty.is_effect(tys)) => Some(e.span),
        _ => bynk_syntax::ast::expr_children(e)
            .into_iter()
            .find_map(|c| effect_in_predicate(c, expr_types, tys)),
    }
}

/// Whether a test predicate typed to `Bool` with no new error since
/// `errors_before`: the purity walk runs only then, so a predicate typing has
/// already refused (`bynk.expect.not_bool`, `bynk.types.not_comparable`) is not
/// reported a second time at the same span.
pub(crate) fn predicate_typed_clean(ty: Option<TyId>, errors_before: usize, ctx: &Ctx) -> bool {
    ctx.errors.len() == errors_before
        && ty.is_some_and(|t| compatible(t, ctx.tys.intern(Ty::Base(BaseType::Bool)), ctx.tys))
}

/// `bynk.expect.impure_predicate` at the effectful sub-expression `span`.
pub(crate) fn expect_impure_error(span: Span) -> CompileError {
    CompileError::new(
        "bynk.expect.impure_predicate",
        span,
        "an `expect` predicate performs an effect; a predicate must be pure",
    )
    .with_note("run the call before the `expect` with `let x <- …`, then state the claim about `x`")
}

/// Whether `e` reads the identifier `name` anywhere — used by the `:=`
/// read-modify-write rule (a cell write whose RHS reads its own LHS).
pub fn expr_reads_ident(e: &Expr, name: &str) -> bool {
    match &e.kind {
        ExprKind::Ident(id) => id.name == name,
        _ => bynk_syntax::ast::expr_children(e)
            .into_iter()
            .any(|c| expr_reads_ident(c, name)),
    }
}

// ==== Checking context and capability metadata ====

/// v0.9.4: a compile-time-constant literal usable for static refinement
/// discharge during `T.of(...)` construction.
enum ConstLit {
    Int(i64),
    Float(f64),
    /// #2622: a decimal literal's coefficient (with any `-`) and scale.
    Decimal(String, u32),
    /// #3948: a `Duration` literal, in milliseconds.
    Duration(i64),
    Str(String),
    Bool(bool),
    Unit,
}

impl ConstLit {
    fn display(&self) -> String {
        match self {
            ConstLit::Int(n) => n.to_string(),
            ConstLit::Float(v) => v.to_string(),
            ConstLit::Decimal(coef, scale) => bynk_syntax::decimal::render(coef, *scale),
            ConstLit::Duration(ms) => {
                // The largest unit that divides it exactly: `30000` is `30.seconds`.
                let unit = bynk_syntax::ast::DurationUnit::ALL
                    .into_iter()
                    .rev()
                    .find(|u| *ms != 0 && ms % u.millis() == 0)
                    .unwrap_or(bynk_syntax::ast::DurationUnit::Milliseconds);
                let n = ms / unit.millis();
                format!("{n}.{}", unit.name_for(n))
            }
            ConstLit::Str(s) => format!("{s:?}"),
            ConstLit::Bool(b) => b.to_string(),
            ConstLit::Unit => "()".to_string(),
        }
    }
}

/// Mutable per-function context.
/// Capability bookkeeping for the checker — the `given`-clause lifecycle and
/// capability dispatch, grouped out of the checker's working context
/// (v0.29.10). Empty (`Default`) for pure functions / non-context code.
#[derive(Default)]
pub struct CapabilityCtx {
    /// #3981: whether a statement-form `expect … is P(x)` keeps `x` bound for the rest of its
    /// block. True for a case body; false (the default) for a `property`, which evaluates its
    /// claims once per input, and for production code.
    pub expect_is_bindings: bool,
    /// Capabilities in scope for the current handler, as a name → CapabilityInfo
    /// map. Empty for pure functions and non-context code.
    pub capabilities: HashMap<String, CapabilityInfo>,
    /// All capabilities declared in the surrounding context (for diagnostic
    /// purposes — used to detect `<Cap>.op(...)` calls where the capability is
    /// declared in the context but not listed in `given`).
    pub declared_capabilities: HashMap<String, CapabilityInfo>,
    /// Names of capabilities the user listed in `given`, but haven't yet
    /// observed used. After checking the body, anything left here is
    /// unused — a warning.
    pub given_remaining: HashSet<String>,
    /// Names of capabilities actually used in the body so far.
    pub given_used: HashSet<String>,
    /// v0.26 (ADR 0054): the `given` clause's entries in declaration order —
    /// (deps key, source span) — so the `given` quick-fixes can author
    /// list-aware edits at the diagnosis site. Empty where no `given` clause
    /// applies (fns, mock ops, state initialisers).
    pub given_entries: Vec<(String, Span)>,
    /// v0.26: where the add-capability fix synthesises an *absent* `given`
    /// clause — the handler's return type (the clause follows it). `None`
    /// where the clause lives elsewhere (a provider's `provides … given`
    /// line); the fix is then offered only when entries already exist.
    pub given_anchor: Option<Span>,
    /// #3147: the participants' D1 capabilities a case may `D1.peek`. `Some`
    /// only while checking a `system` case (a suite the harness stands up).
    pub peek_env: Option<Arc<peek::PeekEnv>>,
    /// #5157: the schema history the lock records for each agent of the unit under test, by class name,
    /// for a typed `seed`. `None` outside a test body, and for a build with no lock.
    pub agent_locks: Option<Arc<HashMap<String, bynk_project::schema_registry::AgentEntry>>>,
    /// #3147: the value of the `let` being checked, the one place a
    /// `D1.peek` may stand.
    pub peek_let_value: Option<ExprId>,
}

/// v0.178 (Slice 0, #662) / v0.182 (Slice A, #664): the shape a test body needs
/// to resolve a service invocation. Built by the project test pass from the
/// target unit's service declarations, so the checker can resolve the addressed
/// handler (`svc.call(...)` on an `on call` service, or — Slice A —
/// `svc.GET("/x")` / `svc.schedule("…")` / `svc.message(m)` on a `from http` /
/// `cron` / `queue` service) and check its arity, argument types, and principal.
#[derive(Debug, Clone)]
pub struct TestServiceSig {
    /// The service's protocol as an author-facing word (`"http"`, `"cron"`,
    /// `"queue"`, `"websocket"`), or `None` for a plain `service X { on call }`.
    pub protocol: Option<String>,
    /// Every handler the service declares, so the branch can resolve any address
    /// form. Slice 0 only reads the `on call` entry.
    pub handlers: Vec<TestHandler>,
    /// #2052: for a `from Events(E)` service, every event the project
    /// declares, so `svc.event(f)` with some other event `f` is reported as an
    /// event the service does not subscribe to. Empty for any other protocol.
    pub known_events: std::collections::BTreeSet<String>,
    /// #2052 review: for a `from Events(E)` service, the context that
    /// publishes `E` to it ([`crate::test_suites::event_publisher`]), which a
    /// default envelope names; `Err` lists the candidates when there is no
    /// unique one. `None` for any other protocol.
    pub event_publisher: Option<Result<String, Vec<String>>>,
    /// #3051: for a `from websocket(in: I, out: O)` service, `(I, O)`, so the
    /// `open`/`message`/`close` addresses type a frame and the `TestConnection`.
    pub ws_frames: Option<(bynk_syntax::ast::TypeRef, bynk_syntax::ast::TypeRef)>,
}

/// One service handler, as a test body sees it (v0.178 / v0.182).
#[derive(Debug, Clone)]
pub struct TestHandler {
    pub kind: bynk_syntax::ast::HandlerKind,
    pub params: Vec<bynk_syntax::ast::Param>,
    /// The handler's declared `by <Actor>` clause, if any — the actor a call-site
    /// principal is checked against. `None` inherits the protocol default actor.
    pub by_clause: Option<bynk_syntax::ast::ByClause>,
    /// #1979, #1934: the handler's declared return type — what a case's
    /// call to it yields.
    pub return_type: bynk_syntax::ast::TypeRef,
    pub span: Span,
}

impl TestServiceSig {
    /// The handler of `<method> <path>` a case acting as `actor` addresses. The envelope-refinement
    /// track (S6): on a route several handlers share, the one that actor discriminates, else the
    /// one `by` their base.
    pub fn http_handler(
        &self,
        method: &str,
        path: &str,
        actor: Option<&str>,
    ) -> Option<&TestHandler> {
        use bynk_syntax::ast::HandlerKind;
        let of_route = |wanted: Option<&str>| {
            self.handlers.iter().find(|h| {
                matches!(&h.kind, HandlerKind::Http { method: m, path: p, arm }
                    if m.as_str() == method && p == path && arm.as_deref() == wanted)
            })
        };
        actor
            .and_then(|a| of_route(Some(a)))
            .or_else(|| of_route(None))
    }

    /// The `on call` handler, if the service declares one.
    pub fn call_handler(&self) -> Option<&TestHandler> {
        self.handlers
            .iter()
            .find(|h| matches!(h.kind, bynk_syntax::ast::HandlerKind::Call))
    }
}

impl StoreNames {
    /// The agent's name and its `store` fields, split by whether a bare name reads them from a scope.
    pub fn of(agent: &AgentDecl) -> Self {
        let (cells, collections) = agent
            .store_fields
            .iter()
            .map(|f| (f.kind.head.name == "Cell", f.name.name.clone()))
            .fold(
                (HashSet::new(), HashSet::new()),
                |(mut c, mut o), (cell, n)| {
                    if cell {
                        c.insert(n);
                    } else {
                        o.insert(n);
                    }
                    (c, o)
                },
            );
        Self {
            agent: agent.name.name.clone(),
            cells,
            collections,
            params: HashSet::new(),
            writing: None,
        }
    }

    /// The same, in the body of a handler with these parameters.
    pub fn with_params(self, params: &[Param]) -> Self {
        Self {
            params: params.iter().map(|p| p.name.name.clone()).collect(),
            ..self
        }
    }
}

/// #5297: the parameters of an observed operation that its call record leaves out, and the scope
/// frame they are bound in while a `with` predicate is checked.
#[derive(Debug, Clone)]
pub struct UnrecordedArgs {
    /// The index in `Ctx::scopes` of the predicate's own frame.
    pub frame: usize,
    /// Each omitted parameter's name and its type's spelling.
    pub args: Vec<(String, String)>,
}

/// #4980: an agent's name and its `store` field names, so a use of a field is recorded as a use of its
/// declaration, keyed `Agent.field` like an event's fields.
#[derive(Debug, Clone)]
pub struct StoreNames {
    pub agent: String,
    /// The `Cell` fields: in the handler's outermost scope, where a bare name reads them unless a
    /// parameter has the same name (#5744).
    pub cells: HashSet<String>,
    /// The `Map`, `Set`, `Cache` and `Log` fields: in no scope, so any binding of the name shadows.
    pub collections: HashSet<String>,
    /// #5744: the handler's parameters. Each hides a field of the same name.
    pub params: HashSet<String>,
    /// #5742: while the right-hand side of a `:=` is checked, the cell it writes.
    pub writing: Option<CellWrite>,
}

/// #5742: the cell a `:=` writes, and whether a shorthand field in its right-hand side reads it.
#[derive(Debug, Clone)]
pub struct CellWrite {
    pub cell: String,
    pub read_by_shorthand: bool,
}

/// One agent `store` field's kind and shape (finding #36) — the checker's
/// dispatch keys off this instead of five separate per-kind maps, so a new
/// storage kind is one new variant rather than a sixth map threaded through
/// every constructor and lookup site.
#[derive(Debug, Clone, Copy)]
pub enum StoreField {
    /// `store <name>: Cell[T]` — element type.
    Cell(TyId),
    /// `store <name>: Map[K, V]` — key, value.
    Map(TyId, TyId),
    /// `store <name>: Set[T]` — element type.
    Set(TyId),
    /// `store <name>: Cache[K, V] @ttl(...)` — key, value, TTL in milliseconds.
    Cache(TyId, TyId, i64),
    /// `store <name>: Log[T]` — element type.
    Log(TyId),
}

/// The checker's working context. `pub(crate)`: every caller outside this
/// crate goes through [`check_handler_body`] or [`check_body`] instead of
/// hand-building one — adding a field no longer needs auditing every
/// external construction site.
pub(crate) struct Ctx<'a> {
    pub input: &'a ResolvedCommons,
    /// T3.6b (R4.1): the unit's intern table. A shared `&` (the table is
    /// interior-mutable, see [`Types`]) so it stays `Copy` — a function that
    /// needs it reads `ctx.tys` once and is then free of the `ctx` borrow.
    /// Spelled `tys`, not `types`, because `input.types` next door is the
    /// unrelated `TypeDecl`-by-name declaration map.
    pub tys: &'a Types,
    pub expr_types: &'a mut HashMap<ExprId, TypedExpr>,
    pub errors: &'a mut Vec<CompileError>,
    /// v0.25 (ADR 0053): binding edges recorded at the checker's own
    /// resolution sites — capability/service dispatch, typed call dispatch,
    /// annotation resolution. Handler/test/provider bodies never pass
    /// through the resolver's reference walk, so the checker is their only
    /// recording point.
    pub refs: &'a mut RefSink,
    /// v0.27 (ADR 0056): inferred-type inlay hints recorded at the
    /// annotation-absent binding sites (`let` / `let <-` / lambda params)
    /// as the binding's final type is computed.
    pub hints: &'a mut HintSink,
    /// v0.31 (ADR 0064): local bindings recorded with their scope ranges at
    /// every binding site (`let`/`let <-`, params, match patterns), for the
    /// LSP's scope-at-offset query.
    pub locals: &'a mut LocalsSink,
    /// v0.99: the capability-requirement ledger — every capability-consuming
    /// site (direct call, store op), covered or not, recorded so the editor
    /// surfaces (the ghost `given` inlay hint, hover) can read it.
    pub requirements: &'a mut RequirementSink,
    /// P6.0 (#1139): the `Callee` classification sink — see [`Callee`].
    pub callees: &'a mut HashMap<ExprId, Callee>,
    /// Stack of in-scope name → type frames.
    pub scopes: Vec<HashMap<String, TyId>>,
    /// #3108: the fixed length of a `let` bound to a list literal, keyed by the
    /// scope frame's depth and the name, so a D1 call's `params` can be a name.
    /// [`bind`](Self::bind) and a new frame drop what they shadow or outlive.
    pub list_lens: HashMap<(usize, String), usize>,
    /// #5399: where a pure `let` of a constant credential gets its constness (a string literal, a
    /// `const`, or text of only those), keyed like `list_lens`, so `Secret.of` can follow the name.
    pub const_creds: HashMap<(usize, String), String>,
    /// #3139: names that hold the rows of a literal D1 read (`let r <- Cap.all(…)`, or
    /// the payload a `match r { Ok(x) => … }` binds), keyed like `list_lens`, so a
    /// `Json.decodeSql[T](x)` can be checked against the statement's columns.
    pub row_links: HashMap<(usize, String), d1::RowLink>,
    /// #5596: the values a pure `let` of an `Int` or `Duration` can hold, keyed like `list_lens`,
    /// for the listing of products that can overflow.
    pub let_ranges: HashMap<(usize, String), int_products::Interval>,
    /// Memoised `is`-pattern bindings, keyed by the condition sub-expression's
    /// span. `collect_is_bindings` runs at every `&&`/`implies` node and, for a
    /// left-nested `&&` chain, would otherwise re-walk each lhs subtree once per
    /// enclosing node — O(N²) for an N-term chain. Because the collector is a
    /// pure read over `expr_types` (already populated by the time it runs) and
    /// spans are unique per body, caching each node's result collapses the walk
    /// to a single pass.
    pub is_binding_cache: HashMap<(ExprId, bool), Vec<(String, TyId)>>,
    /// #2039: literals inside a cross-context argument already admitted to
    /// the refined type at their position in the callee's parameter type,
    /// against the callee's declaration. `type_of` takes a literal's type
    /// from here before trying admission in the caller's own scope.
    pub admitted_literals: HashMap<ExprId, TyId>,
    /// T3.4: a pattern-bound name's resolved type, keyed by the binding
    /// `Ident`'s own span. Deliberately **not** `ExprId`-keyed and not
    /// folded into `expr_types` — a `Pattern::Binding` is not an `Expr` and
    /// giving `Ident` an id of its own would touch every identifier
    /// construction site in the workspace (field names, type names, params,
    /// …), not just the handful that bind. This is exactly the `PatId`
    /// reference draws as a *separate* identity from `ExprId` (Part 2) —
    /// out of this slice's scope on purpose, not overlooked.
    pub pattern_binding_types: HashMap<Span, TyId>,
    /// #2654: for each hidden `let … else` binder seen so far (by name), the
    /// source ranges to delete to drop its `else` — what the
    /// "remove the `else`" fix of an `else` that can never run applies.
    pub let_else_removals: HashMap<String, Vec<Span>>,
    /// #5446: for each hidden `let … else` binder seen so far (by name), the span of the scrutinee
    /// the author wrote, kept only when it takes a method call unparenthesised: where the
    /// `bynk.option.error_discarded` fix inserts `.ok()` (the `match` it is desugared into holds
    /// only the hidden binder, whose span is the `let` keyword).
    pub let_else_scrutinees: HashMap<String, Span>,
    /// #3298: a `let`-bound lambda whose body writes a store (field, op), by name,
    /// so `xs.parTraverse(f)` is checked like the closure written in place.
    pub store_writing_lambdas: HashMap<String, (String, String)>,
    /// #2839: a plain `let name = <e>?` statement's `?` expression span →
    /// the binder's span and name, so the header-`?` lint can offer the
    /// `let … else` rewrite. Only `let`s with no annotation are recorded.
    pub question_let_binders: HashMap<Span, (Span, String)>,
    pub return_ty: TyId,
    pub return_ty_span: Span,
    /// True if the enclosing function/handler returns `Effect[T]` (v0.5).
    /// Determines whether `<-` and capability calls are permitted.
    pub effectful: bool,
    /// #4193: the expected result type of the `fold` call whose `init` is being
    /// typed, so an empty collection there (`Set.empty()`) can take its element type
    /// from the accumulator the call is expected to produce. Set by the call site just
    /// before dispatch and taken by the fold arms; `None` everywhere else.
    pub fold_init_expected: Option<TyId>,
    /// #5145: what the built-in collection method call being typed is expected to produce, for the
    /// combinators whose lambda returns the result's element (`map`, `andThen`, …) to read before
    /// they type it. Set at each such call (a nested call sets its own), never read after.
    pub kernel_call_expected: Option<TyId>,
    /// #5145: how many hinted retries of a kernel lambda are in progress, to bound the retrying a
    /// nested lambda does while its enclosing one is itself being typed again.
    pub kernel_retry_depth: u8,
    /// #3518: the closures of the `Tcp.withConnection` calls being typed, outermost first. A
    /// `startTls()` outside every one is where the checker cannot see the upgrade.
    pub tcp_closures: Vec<Span>,
    /// If inside an agent handler, the agent's state type and the agent's
    /// name. Used to validate `commit` statements.
    pub agent_state_ty: Option<TyId>,
    /// True if a `commit` has been seen on the current control-flow path.
    /// Used to detect "two reachable commits".
    pub commit_seen: bool,
    /// Capability bookkeeping — the `given`-clause lifecycle + dispatch,
    /// grouped (v0.29.10). Empty for pure functions / non-context code.
    pub caps: CapabilityCtx,
    /// True when the body being checked is a test case body. Permits
    /// `expect` statements (v0.7; renamed from `assert` in v0.112).
    pub in_test_body: bool,
    /// #3982: how many lambdas deep the expression being typed is, inside the body of the
    /// function or test case being checked. A `?` in a test body fails the case only at depth
    /// 0: inside a lambda it returns from the lambda, by the lambda's own return type.
    pub lambda_depth: u32,
    /// #2380 (L5): the binder of an `Oidc` actor (`by who: Workload`), whose
    /// `.claims` reads the verified token's claims. `None` elsewhere.
    pub claims_binder: Option<String>,
    /// The envelope-refinement track (S5): the binder of an actor that declares an envelope, whose
    /// fields the body reads.
    pub envelope_binder: Option<String>,
    /// #4344: the `Bearer` arms of an HTTP handler's actor sum, whose pattern also binds the verified
    /// claims (`User(u, c)`). Empty elsewhere.
    pub claims_sum_arms: Vec<String>,
    /// The target unit's services, populated for test case bodies (v0.25).
    /// `svc.call(args)` in a test invokes the target's service; the checker
    /// resolves the service's `on call` handler here to check the call's
    /// arity and argument types, and records the binding edge so test-file
    /// references index. A service with no `on call` handler (a `from http`
    /// / `cron` / `queue` service) carries `None` for `call_handler`, which
    /// makes `svc.call(...)` a diagnostic rather than a silent runtime crash.
    pub test_services: HashMap<String, TestServiceSig>,
    /// The envelope-refinement track (S6): the actor the call being typed acts as (`by Push(…)`),
    /// which picks among the handlers of one route. `None` outside such a statement.
    pub call_site_actor: Option<String>,
    /// v0.182 (Slice A, #664): the target unit's actor declarations, so a
    /// call-site `by <Actor>(<identity>)` can resolve the actor and type the
    /// identity value against its declared identity type. Prelude actors
    /// (`Visitor`, `Caller`, …) are resolved separately. Empty outside test
    /// bodies.
    pub test_actors: HashMap<String, bynk_syntax::ast::ActorDecl>,
    /// v0.20a: the enclosing function's type parameters (rigid vars), so
    /// nested explicit type arguments (`identity[A](x)` inside a generic
    /// body) resolve. Empty outside generic fn bodies.
    pub type_vars: HashSet<String>,
    /// Constrained generics slice 0: the `Eq` bounds declared in scope.
    pub eq: EqScope,
    /// Slice 1: the comparator witnesses of the generic call just checked, left
    /// by the generic-call path for the caller that holds the call's `ExprId` to
    /// take ([`Ctx::take_witnesses`]) and record on its [`Callee`].
    pub last_witness: Option<Vec<TyId>>,
    /// The agent's `store` fields, by name (finding #36: collapses the five
    /// former per-kind maps — `store_cells`/`store_maps`/`store_sets`/
    /// `store_caches`/`store_logs` — into one, since a field name can only
    /// ever be one kind). A `:=` write, a `<field>.<op>(…)` call, and the
    /// `.entries`/`.keys`/`.values` map accessors all resolve their target
    /// here, by receiver provenance. Empty outside `store`-bearing agent
    /// handlers.
    pub store_fields: HashMap<String, StoreField>,
    /// #4980: the enclosing agent and every one of its `store` field names, so a use of a field is
    /// recorded against its declaration. `None` outside agent handlers and predicates.
    pub store_names: Option<StoreNames>,
    /// #5297: while a `with` predicate is checked, the operation's parameters its call record leaves
    /// out (a `Secret` or an `Authorization`, `call_record_omits_param`). They stay bound in the
    /// predicate's own scope frame, so they shadow an outer name as every parameter does; a name that
    /// resolves into that frame is refused (`bynk.observe.unrecorded_argument`), not read.
    pub unrecorded_args: Option<UnrecordedArgs>,
    /// #2017: true while checking an agent handler body, lambdas included.
    /// Unlike [`agent_state_ty`](Self::agent_state_ty), a lambda frame does
    /// not clear it: a `detach` inside a closure still runs in the agent's
    /// handler, which carries no execution context, so the gate must
    /// see through the frame swap.
    pub in_agent_handler: bool,
    /// #2683: true while checking a service handler body, lambdas included
    /// (a lambda frame does not clear it, as with
    /// [`in_agent_handler`](Self::in_agent_handler)). `e.within(d)` hands its
    /// abandoned effect to the execution context, which only a service
    /// handler's `deps` carry.
    pub in_service_handler: bool,
    /// #4389: see [`HandlerBodyCheck::http_non_get`].
    pub http_non_get: bool,
    /// #2719: true while checking the body of a `fn` or a method, lambdas
    /// included. A function takes the execution context as a hidden trailing
    /// parameter when its body (or a function it calls) hands work to it, so
    /// `detach`, `within` and `race` are legal here; whether a *caller* has a
    /// context to pass is the needs-context analysis's question
    /// ([`crate::exec_plan`]), not this body's.
    pub in_fn_body: bool,
    /// #2834: a suite-local helper `fn` body, which is not a `case` but may
    /// use test-only values (`Val[T]`).
    pub test_values: bool,
}

/// Per-capability info for checker dispatch within a handler body.
#[derive(Debug, Clone)]
pub struct CapabilityInfo {
    pub name: String,
    pub ops: Vec<CapabilityOpInfo>,
    /// S4a (#1966): for a derived capability (`capability Sessions = Kv`),
    /// its base as `(unit, capability)`. An operation call on the instance
    /// references the base's operation, where it is declared.
    pub derived_from: Option<(String, String)>,
    /// #3518: for a `Tcp` instance, the `@tls` mode its declaration wrote, wherever in the unit
    /// that declaration is: `None` for any other capability.
    pub tcp_mode: Option<crate::tcp_options::TlsMode>,
}

#[derive(Debug, Clone)]
pub struct CapabilityOpInfo {
    pub name: String,
    /// #926: the op's own type parameters (empty for a non-generic op).
    /// `params`/`return_ty` below are *pattern* types resolved with these in
    /// scope, so a declared `T` survives as `Ty::Var("T")` rather than
    /// collapsing to `Ty::Unit` — a call site substitutes a concrete `Ty` for
    /// each before checking arguments/return.
    pub type_params: Vec<String>,
    pub params: Vec<TyId>,
    /// The operation's parameter names, positionally aligned with `params`
    /// (v0.117). Needed for observation: the `with <pred>` scope binds them by
    /// name and `trace(Cap.op)` yields records with these fields.
    pub param_names: Vec<String>,
    pub return_ty: TyId,
    /// Slice 3: the op's type parameters declared `Codable`.
    pub codable_params: Vec<String>,
    /// #4116: the op's type parameters declared `Key`.
    pub key_params: Vec<String>,
    /// #3458: what an undecodable reply means for a typed read, as declared.
    pub reply_policy: codable::ReplyPolicy,
    /// #2634: for a flattened cross-unit operation, `(unit, type name, in a
    /// parameter)` of the
    /// first type in its signature that the consumer binds to a structurally
    /// different declaration. Reported only when the op is called, as the
    /// qualified `U.Cap.op` call does.
    pub boundary_conflict: Option<(String, String, bool)>,
}

/// The synthetic record type name for `trace(Cap.op)`'s call records (v0.117):
/// one record per capability operation, its fields the operation's parameters.
pub fn call_record_type_name(cap: &str, op: &str) -> String {
    format!("__{cap}_{op}_Call")
}

impl<'a> Ctx<'a> {
    /// #4980: record `id` as a use of the agent's `store` field it names, when it does. A name a
    /// handler's own binding shadows (a `let`, a pattern or a lambda parameter, anything in an inner
    /// scope) is that binding's, not the field's. The agent's fields live in the outermost scope, and
    /// a collection field (`Map`, `Set`, `Cache`, `Log`) is in no scope at all.
    ///
    /// [`Self::reads_cell`] is the same question for a `Cell` alone.
    pub fn record_store_use(&mut self, id: &Ident) {
        if let Some(key) = self.store_use_key(id) {
            self.refs.record(id.span, SymbolKind::Field, &key);
        }
    }

    /// The `store` field `id` names here (`Agent.field`), when it names one ([`Self::record_store_use`]).
    fn store_use_key(&self, id: &Ident) -> Option<String> {
        let owner = self.store_names.as_ref()?;
        let name = id.name.as_str();
        // A `Cell` lives in the outermost scope, so only an inner binding shadows it; a collection is
        // in no scope, so any binding does.
        let skip = if owner.cells.contains(name) {
            1
        } else if owner.collections.contains(name) {
            0
        } else {
            return None;
        };
        let hidden = owner.params.contains(name)
            || self.scopes.iter().skip(skip).any(|s| s.contains_key(name));
        (!hidden).then(|| format!("{}.{name}", owner.agent))
    }

    /// #4980: record `id` as a use of the `store` field it names whatever is in scope, for a place
    /// that can only mean the field (a `migrate` step's `:=` target and `drop` item).
    pub fn record_store_target(&mut self, id: &Ident) {
        let Some(owner) = &self.store_names else {
            return;
        };
        if owner.cells.contains(&id.name) || owner.collections.contains(&id.name) {
            let key = format!("{}.{}", owner.agent, id.name);
            self.refs.record(id.span, SymbolKind::Field, &key);
        }
    }

    /// #4980: a `migrate` step's `let` binds in the outermost scope, where it hides the field of the
    /// same name from the step's later items.
    pub fn shadow_store_name(&mut self, name: &str) {
        if let Some(owner) = &mut self.store_names {
            owner.cells.remove(name);
            owner.collections.remove(name);
        }
    }

    /// The agent `store` field `id` names, if it names one, recording the use ([`Self::record_store_use`]).
    pub fn store_field_use(&mut self, id: &Ident) -> Option<StoreField> {
        self.record_store_use(id);
        self.store_fields.get(&id.name).cloned()
    }

    /// #5742: the type of the binding a record's shorthand field `{ name }` reads. Inside a `:=`, a
    /// shorthand that reads the cell being written is noted ([`Self::begin_cell_write`]): it is no
    /// expression, so [`expr_reads_ident`] does not see it.
    ///
    /// #5748: a read of the agent's cell is recorded as a use of it, beside the record field's own.
    pub fn shorthand_ty(&mut self, id: &Ident) -> Option<TyId> {
        let name = id.name.as_str();
        if let Some(key) = self.store_use_key(id) {
            self.refs.record_shorthand_read(id.span, &key);
        }
        if self.reads_cell(name)
            && let Some(w) = self.store_names.as_mut().and_then(|n| n.writing.as_mut())
            && w.cell == name
        {
            w.read_by_shorthand = true;
        }
        self.lookup(name)
    }

    /// #5744: whether `name`, read here, is the agent's `Cell` of that name: a parameter or a binding
    /// of an inner scope (a `let`, a pattern, a lambda parameter) hides it, as in the emitter's
    /// `state_field_read`.
    pub fn reads_cell(&self, name: &str) -> bool {
        self.store_names
            .as_ref()
            .is_some_and(|n| n.cells.contains(name) && !n.params.contains(name))
            && !self.scopes.iter().skip(1).any(|s| s.contains_key(name))
    }

    /// #5742: start checking the right-hand side of a `:=` to `cell`. Returns the write it is nested
    /// in, for [`Self::end_cell_write`].
    fn begin_cell_write(&mut self, cell: &str) -> Option<CellWrite> {
        self.store_names.as_mut().and_then(|n| {
            n.writing.replace(CellWrite {
                cell: cell.to_string(),
                read_by_shorthand: false,
            })
        })
    }

    /// Finish it: whether a shorthand field in it read the cell.
    fn end_cell_write(&mut self, outer: Option<CellWrite>) -> bool {
        self.store_names
            .as_mut()
            .and_then(|n| std::mem::replace(&mut n.writing, outer))
            .is_some_and(|w| w.read_by_shorthand)
    }

    /// #5297: the type's spelling when `name` resolves into the frame of the `with` predicate being
    /// checked and is an argument the call record leaves out: not into an inner frame (a lambda
    /// parameter, which shadows it), and not past it to an outer name.
    pub fn unrecorded_arg(&self, name: &str) -> Option<&str> {
        let unrecorded = self.unrecorded_args.as_ref()?;
        let (_, ty) = unrecorded.args.iter().find(|(n, _)| n == name)?;
        let frame = self.scopes.iter().rposition(|s| s.contains_key(name))?;
        (frame == unrecorded.frame).then_some(ty.as_str())
    }

    pub fn lookup(&self, name: &str) -> Option<TyId> {
        for scope in self.scopes.iter().rev() {
            if let Some(t) = scope.get(name) {
                return Some(*t);
            }
        }
        None
    }

    /// Returns the type of an expression's "root identifier" — for `a.b.c`
    /// that's `a`; for a bare `a` it's `a`. Used to detect whether a chain's
    /// outermost name shadows an alias / consumed-context prefix.
    pub fn lookup_root_ident(&self, expr: &Expr) -> Option<TyId> {
        match &expr.kind {
            ExprKind::Ident(id) => self.lookup(&id.name),
            ExprKind::FieldAccess { receiver, .. } => self.lookup_root_ident(receiver),
            ExprKind::MethodCall { receiver, .. } => self.lookup_root_ident(receiver),
            _ => None,
        }
    }

    /// #1930: whether an expression's root ident names an asset in scope
    /// (`sheet` in `sheet.url.startsWith(…)`). An asset is a value, but not a
    /// local binding, so [`lookup_root_ident`](Self::lookup_root_ident) returns
    /// `None` for it, and its chain would otherwise read as a dotted context
    /// prefix (`sheet.url` as a context, `startsWith` as its service). Like
    /// [`root_ident_is_store_field`](Self::root_ident_is_store_field), it is
    /// asked only once the root has no local binding.
    pub fn root_ident_is_asset(&self, expr: &Expr) -> bool {
        match &expr.kind {
            // #2387: an embed is a value of the same kind (`shell.replace(…)`).
            ExprKind::Ident(id) => {
                self.input.assets.contains_key(&id.name) || self.input.embeds.contains_key(&id.name)
            }
            ExprKind::FieldAccess { receiver, .. } | ExprKind::MethodCall { receiver, .. } => {
                self.root_ident_is_asset(receiver)
            }
            _ => false,
        }
    }

    /// v0.158 (ADR 0184): whether an expression's root ident names an agent
    /// `store` field. A store field is not in the value scope (so
    /// [`lookup_root_ident`](Self::lookup_root_ident) returns `None` for it),
    /// yet `<map>.entries.…` / `<map>.values.…` chains root in one — this
    /// distinguishes them from an un-consumed cross-context prefix so the
    /// `map.entries` query accessor is not mistaken for a service call.
    pub fn root_ident_is_store_field(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Ident(id) => self.store_fields.contains_key(&id.name),
            ExprKind::FieldAccess { receiver, .. } | ExprKind::MethodCall { receiver, .. } => {
                self.root_ident_is_store_field(receiver)
            }
            _ => false,
        }
    }

    pub fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.drop_list_lens_from(self.scopes.len() - 1);
    }
    /// Push a frame already holding `scope`'s bindings.
    pub fn push_scope_with(&mut self, scope: HashMap<String, TyId>) {
        self.scopes.push(scope);
        self.drop_list_lens_from(self.scopes.len() - 1);
    }
    fn drop_list_lens_from(&mut self, depth: usize) {
        self.list_lens.retain(|(d, _), _| *d < depth);
        self.const_creds.retain(|(d, _), _| *d < depth);
        self.row_links.retain(|(d, _), _| *d < depth);
        self.let_ranges.retain(|(d, _), _| *d < depth);
    }
    /// #3108: the length of the list literal a `let` named `name` is bound to,
    /// when the innermost binding of that name is such a `let`.
    pub fn let_list_len(&self, name: &str) -> Option<usize> {
        let depth = self.scopes.iter().rposition(|s| s.contains_key(name))?;
        self.list_lens.get(&(depth, name.to_string())).copied()
    }
    /// #5399: where the innermost binding of `name` gets its constness, when it is a pure `let` of
    /// a constant credential.
    pub fn const_credential(&self, name: &str) -> Option<&str> {
        let depth = self.scopes.iter().rposition(|s| s.contains_key(name))?;
        self.const_creds
            .get(&(depth, name.to_string()))
            .map(String::as_str)
    }
    /// #3139: the D1 read the innermost binding of `name` holds the rows of.
    pub fn row_link(&self, name: &str) -> Option<&d1::RowLink> {
        let depth = self.scopes.iter().rposition(|s| s.contains_key(name))?;
        self.row_links.get(&(depth, name.to_string()))
    }
    /// #5596: the values the innermost binding of `name` can hold, when it is such a `let`.
    pub fn let_range(&self, name: &str) -> Option<int_products::Interval> {
        let depth = self.scopes.iter().rposition(|s| s.contains_key(name))?;
        self.let_ranges.get(&(depth, name.to_string())).copied()
    }
    pub fn pop_scope(&mut self) {
        self.scopes.pop();
    }
    pub fn bind(&mut self, name: String, ty: TyId) {
        self.list_lens
            .remove(&(self.scopes.len() - 1, name.clone()));
        self.row_links
            .remove(&(self.scopes.len() - 1, name.clone()));
        self.const_creds
            .remove(&(self.scopes.len() - 1, name.clone()));
        self.let_ranges
            .remove(&(self.scopes.len() - 1, name.clone()));
        self.scopes.last_mut().unwrap().insert(name, ty);
    }
}

// ==== Type-system core (resolution, unification, compatibility, inference) ====

/// Build a `Ty` from a TypeDecl name reference.
pub fn type_from_decl(
    id: &Ident,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<TyId> {
    let decl = types.get(&id.name)?;
    register_refined_collection(decl, types, tys);
    Some(named_ty(decl, tys))
}

/// #3806: when `decl` is a refined collection, record the collection it names, so a value of the
/// type widens to it and reads with its kernel. Idempotent. A placeholder goes in first, so a type
/// that names itself (`type Tree = List[Tree] where …`) resolves once instead of forever.
pub fn register_refined_collection(
    decl: &TypeDecl,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) {
    let TypeBody::RefinedCollection { shape, .. } = &decl.body else {
        return;
    };
    if tys.collection_base(&decl.name.name).is_some() {
        return;
    }
    tys.set_collection_base(&decl.name.name, tys.intern(Ty::Error));
    if let Some(base) = resolve_type_ref(shape, types, tys) {
        tys.set_collection_base(&decl.name.name, base);
    }
}

/// #3806: the collection a value of type `ty` widens to, when it is a refined collection that has
/// been resolved; `ty` itself otherwise. The collection's own kernel and its readers see this.
pub fn widen_refined_collection(ty: TyId, tys: &Types) -> TyId {
    match &*tys.get(ty) {
        Ty::Named {
            name,
            kind: NamedKind::RefinedCollection,
            ..
        } => tys.collection_base(name).unwrap_or(ty),
        _ => ty,
    }
}

/// Build a `Ty::Named` for the given declaration with the given applied type
/// arguments (empty for a non-generic reference).
pub fn named_ty_with_args(decl: &TypeDecl, args: Vec<TyId>, tys: &Types) -> TyId {
    let kind = match &decl.body {
        TypeBody::Refined { base, .. } => NamedKind::Refined(*base),
        TypeBody::Record(_) => NamedKind::Record,
        TypeBody::Sum(_) => NamedKind::Sum,
        TypeBody::Opaque { base, .. } => NamedKind::Opaque(*base),
        TypeBody::RefinedCollection { .. } => NamedKind::RefinedCollection,
    };
    tys.intern(Ty::Named {
        name: decl.name.name.clone(),
        kind,
        args,
    })
}

/// Build a `Ty::Named` for the given declaration (no applied type arguments).
pub fn named_ty(decl: &TypeDecl, tys: &Types) -> TyId {
    named_ty_with_args(decl, Vec::new(), tys)
}

/// #2863: the note on `bynk.types.interpolation_non_scalar`. A `DecodeError`
/// has fields that interpolate, so its note points at them; any other type gets the
/// list of scalar types and how to stringify `Bytes`, `Duration` and `Instant`.
fn interpolation_non_scalar_note(ty: TyId, tys: &Types) -> &'static str {
    match &*tys.get(ty) {
        Ty::DecodeError => {
            "a `DecodeError` has no string form; interpolate its fields, e.g. `\"\\(e.kind) at \\(e.path): \\(e.message)\"`"
        }
        Ty::ValidationError => {
            "a `ValidationError` has no string form; interpolate its fields, e.g. `\"\\(e.field): \\(e.message)\"`"
        }
        _ => {
            "interpolation holes accept the base scalar types (String, Int, Float, Bool, Decimal, Duration, Instant) or a refinement of one; map other values to a String first — `Bytes` via `toHex()`/`toBase64()`"
        }
    }
}

/// v0.158 (ADR 0184): the compiler-known `MapEntry[K, V]` record — the element
/// a `store Map[K, V]`'s `.entries` query yields. A nominal generic record
/// (`{ key: K, value: V }`), so it flows through `unify`/`compatible`/`display`
/// and the ADR 0183 non-boundary rule like any generic-record instantiation;
/// its fields are resolved by name in `check_field_access` (it has no
/// user-visible `TypeDecl`, like `DecodeError`).
pub fn map_entry_ty(k: TyId, v: TyId, tys: &Types) -> TyId {
    tys.intern(Ty::Named {
        name: MAP_ENTRY.to_string(),
        kind: NamedKind::Record,
        args: vec![k, v],
    })
}

/// v0.157 (ADR 0183): the substitution mapping a generic record's declared
/// type parameters onto a concrete instantiation's arguments. Empty when the
/// type is non-generic or `args` is empty (an under-applied reference — the
/// resolver reports that separately).
pub fn type_param_subst(decl: &TypeDecl, args: &[TyId]) -> HashMap<String, TyId> {
    decl.type_params
        .iter()
        .map(|p| p.name.name.clone())
        .zip(args.iter().copied())
        .collect()
}

/// v0.157 (ADR 0183): the type of a generic record's field at a concrete
/// instantiation. The field's declared type is resolved with the declaration's
/// type parameters in scope as rigid vars, then those vars are replaced by the
/// instantiation's `args`. For a non-generic record this is a plain resolve.
pub fn instantiate_field_ty(
    decl: &TypeDecl,
    args: &[TyId],
    field_ref: &TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<TyId> {
    if decl.type_params.is_empty() {
        return resolve_type_ref(field_ref, types, tys);
    }
    // Without a full argument set the substitution is partial and would leave a
    // rigid `Ty::Var` in the field type; an under-/over-applied reference is an
    // error the resolver reports, so field access yields no type here.
    if decl.type_params.len() != args.len() {
        return None;
    }
    let vars: HashSet<String> = decl
        .type_params
        .iter()
        .map(|p| p.name.name.clone())
        .collect();
    let field_ty = resolve_type_ref_in(field_ref, types, &vars, tys)?;
    Some(substitute(field_ty, &type_param_subst(decl, args), tys))
}

/// v0.20a: like [`resolve_type_ref`], with a set of in-scope **type
/// parameters**: a `Named` reference matching one resolves to [`Ty::Var`]
/// (checked before the type-table lookup — a type parameter shadows a
/// same-named declaration; the collision is diagnosed at the declaration).
pub fn resolve_type_ref_in(
    r: &TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
    vars: &HashSet<String>,
    tys: &Types,
) -> Option<TyId> {
    let ty = match r {
        TypeRef::Named(id) if vars.contains(&id.name) => Ty::Var(id.name.clone()),
        TypeRef::Result(t, e, _) => Ty::Result(
            resolve_type_ref_in(t, types, vars, tys)?,
            resolve_type_ref_in(e, types, vars, tys)?,
        ),
        TypeRef::Option(t, _) => Ty::Option(resolve_type_ref_in(t, types, vars, tys)?),
        TypeRef::Effect(t, _) => Ty::Effect(resolve_type_ref_in(t, types, vars, tys)?),
        TypeRef::HttpResult(t, e, _) => Ty::HttpResult(
            resolve_type_ref_in(t, types, vars, tys)?,
            match e {
                Some(e) => Some(resolve_type_ref_in(e, types, vars, tys)?),
                None => None,
            },
        ),
        TypeRef::List(t, _) => Ty::List(resolve_type_ref_in(t, types, vars, tys)?),
        TypeRef::Set(t, _) => Ty::Set(resolve_type_ref_in(t, types, vars, tys)?),
        TypeRef::Query(t, _) => Ty::Query(resolve_type_ref_in(t, types, vars, tys)?),
        TypeRef::Stream(t, _) => Ty::Stream(resolve_type_ref_in(t, types, vars, tys)?),
        TypeRef::Connection(t, _) => Ty::Connection(resolve_type_ref_in(t, types, vars, tys)?),
        TypeRef::Map(k, v, _) => Ty::Map(
            resolve_type_ref_in(k, types, vars, tys)?,
            resolve_type_ref_in(v, types, vars, tys)?,
        ),
        TypeRef::Fn(params, ret, _) => {
            let params: Option<Vec<TyId>> = params
                .iter()
                .map(|p| resolve_type_ref_in(p, types, vars, tys))
                .collect();
            Ty::Fn {
                params: params?,
                ret: resolve_type_ref_in(ret, types, vars, tys)?,
            }
        }
        // v0.157 (ADR 0183): `Name[Arg, …]` — application of a user generic
        // type. Arguments resolve with the enclosing type parameters in scope;
        // existence/arity are validated in the resolver, so an unknown or
        // mis-applied name simply produces no type here.
        TypeRef::App { name, args, .. } => {
            let decl = crate::prelude_record::lookup(&name.name, types)?;
            let args: Option<Vec<TyId>> = args
                .iter()
                .map(|a| resolve_type_ref_in(a, types, vars, tys))
                .collect();
            return Some(named_ty_with_args(&decl, args?, tys));
        }
        _ => return resolve_type_ref(r, types, tys),
    };
    Some(tys.intern(ty))
}

/// v0.20a: substitute type variables in `t` per `subst`. Must be total when
/// instantiating a call (the uninferable check runs first); an unbound Var
/// passes through unchanged for partial substitution during inference.
pub(crate) fn substitute(t: TyId, subst: &HashMap<String, TyId>, tys: &Types) -> TyId {
    let node = tys.get(t);
    let substituted = match &*node {
        Ty::Var(n) => return subst.get(n).copied().unwrap_or(t),
        Ty::Result(a, b) => Ty::Result(substitute(*a, subst, tys), substitute(*b, subst, tys)),
        Ty::Option(a) => Ty::Option(substitute(*a, subst, tys)),
        Ty::Effect(a) => Ty::Effect(substitute(*a, subst, tys)),
        Ty::HttpResult(a, e) => Ty::HttpResult(
            substitute(*a, subst, tys),
            e.map(|e| substitute(e, subst, tys)),
        ),
        Ty::HttpOutcome(a) => Ty::HttpOutcome(substitute(*a, subst, tys)),
        Ty::List(a) => Ty::List(substitute(*a, subst, tys)),
        Ty::Set(a) => Ty::Set(substitute(*a, subst, tys)),
        Ty::Query(a) => Ty::Query(substitute(*a, subst, tys)),
        Ty::Stream(a) => Ty::Stream(substitute(*a, subst, tys)),
        Ty::Connection(a) => Ty::Connection(substitute(*a, subst, tys)),
        Ty::TestConnection(a) => Ty::TestConnection(substitute(*a, subst, tys)),
        Ty::Map(k, v) => Ty::Map(substitute(*k, subst, tys), substitute(*v, subst, tys)),
        Ty::Fn { params, ret } => Ty::Fn {
            params: params.iter().map(|p| substitute(*p, subst, tys)).collect(),
            ret: substitute(*ret, subst, tys),
        },
        // v0.157 (ADR 0183): a generic named type's arguments may carry vars —
        // substitution recurses into them (an under-applied bare reference has
        // empty `args`, so this is a no-op there).
        Ty::Named { name, kind, args } => Ty::Named {
            name: name.clone(),
            kind: kind.clone(),
            args: args.iter().map(|a| substitute(*a, subst, tys)).collect(),
        },
        // Leaves (no inner type to ground) and the sealed actor bindings
        // (boundary-minted, never Var-bearing). Enumerated — no `_` — so a
        // new `Ty` variant must state whether substitution recurses into it.
        // `Ty::Error` is a leaf by construction (R4.3): it never carries a
        // `Var` to ground. T3.6b: a leaf substitutes to itself, and its `TyId`
        // is already that value — return it rather than re-interning.
        Ty::Error
        | Ty::Never
        | Ty::Base(_)
        | Ty::QueueResult
        | Ty::BoundaryRejection
        | Ty::Asset
        | Ty::RequestHeaders
        | Ty::RequestQuery
        | Ty::RequestCookies
        | Ty::TokenClaims
        | Ty::ValidationError
        | Ty::DecodeError
        | Ty::Unit
        | Ty::Actor(_)
        | Ty::ActorSum(_) => return t,
    };
    tys.intern(substituted)
}

/// v0.20a: does `t` still contain a type variable?
pub(crate) fn contains_var(t: TyId, tys: &Types) -> bool {
    match &*tys.get(t) {
        Ty::Var(_) => true,
        // R4.3: `Ty::Error` is a leaf; it never carries a `Var`.
        Ty::Error | Ty::Never => false,
        Ty::Result(a, b) | Ty::Map(a, b) => contains_var(*a, tys) || contains_var(*b, tys),
        Ty::Option(a)
        | Ty::Effect(a)
        | Ty::HttpResult(a, _)
        | Ty::HttpOutcome(a)
        | Ty::List(a)
        | Ty::Set(a)
        | Ty::Query(a)
        | Ty::Stream(a)
        | Ty::TestConnection(a)
        | Ty::Connection(a) => contains_var(*a, tys),
        Ty::Fn { params, ret } => {
            params.iter().any(|p| contains_var(*p, tys)) || contains_var(*ret, tys)
        }
        // v0.157 (ADR 0183): a generic named type's arguments may carry vars.
        Ty::Named { args, .. } => args.iter().any(|a| contains_var(*a, tys)),
        Ty::Base(_)
        | Ty::QueueResult
        | Ty::BoundaryRejection
        | Ty::Asset
        | Ty::RequestHeaders
        | Ty::RequestQuery
        | Ty::RequestCookies
        | Ty::TokenClaims
        | Ty::ValidationError
        | Ty::DecodeError
        | Ty::Unit
        | Ty::Actor(_)
        | Ty::ActorSum(_) => false,
    }
}

/// #4394: the streaming element two `HttpResult` types carry agree. An `HttpResult[T]` that names none
/// leaves a `Streaming` body as lenient as it has always been, so it is compatible with any element;
/// two that name one must name the same.
pub(crate) fn stream_elements_compatible(a: Option<TyId>, b: Option<TyId>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x == y,
        _ => true,
    }
}

/// #4394: the element of the merge of two `HttpResult` types: the one that names it, `None` for neither,
/// and no merge when both name different ones.
fn merge_stream_elements(a: Option<TyId>, b: Option<TyId>) -> Option<Option<TyId>> {
    match (a, b) {
        (None, None) => Some(None),
        (Some(x), None) | (None, Some(x)) => Some(Some(x)),
        (Some(x), Some(y)) => (x == y).then_some(Some(x)),
    }
}

/// Merge two list element types that may still mention flexible variables of
/// an enclosing generic call (`Result[Int, E]` and `Result[Int, String]` give
/// `Result[Int, String]`). `None` when their concrete parts disagree.
fn merge_open(a: TyId, b: TyId, rigid: &HashSet<String>, tys: &Types) -> Option<TyId> {
    if a == b {
        return Some(a);
    }
    let flex = |t: TyId| matches!(&*tys.get(t), Ty::Var(n) if !rigid.contains(n));
    if flex(a) {
        return Some(b);
    }
    if flex(b) {
        return Some(a);
    }
    let (ta, tb) = ((*tys.get(a)).clone(), (*tys.get(b)).clone());
    let merged = match (ta, tb) {
        (Ty::Option(x), Ty::Option(y)) => Ty::Option(merge_open(x, y, rigid, tys)?),
        (Ty::List(x), Ty::List(y)) => Ty::List(merge_open(x, y, rigid, tys)?),
        (Ty::Set(x), Ty::Set(y)) => Ty::Set(merge_open(x, y, rigid, tys)?),
        (Ty::HttpResult(x, ex), Ty::HttpResult(y, ey)) => {
            let element = merge_stream_elements(ex, ey)?;
            Ty::HttpResult(merge_open(x, y, rigid, tys)?, element)
        }
        (Ty::Effect(x), Ty::Effect(y)) => Ty::Effect(merge_open(x, y, rigid, tys)?),
        (Ty::Stream(x), Ty::Stream(y)) => Ty::Stream(merge_open(x, y, rigid, tys)?),
        (Ty::Query(x), Ty::Query(y)) => Ty::Query(merge_open(x, y, rigid, tys)?),
        (Ty::Connection(x), Ty::Connection(y)) => Ty::Connection(merge_open(x, y, rigid, tys)?),
        (Ty::TestConnection(x), Ty::TestConnection(y)) => {
            Ty::TestConnection(merge_open(x, y, rigid, tys)?)
        }
        (Ty::HttpOutcome(x), Ty::HttpOutcome(y)) => Ty::HttpOutcome(merge_open(x, y, rigid, tys)?),
        (
            Ty::Fn {
                params: p1,
                ret: r1,
            },
            Ty::Fn {
                params: p2,
                ret: r2,
            },
        ) if p1.len() == p2.len() => Ty::Fn {
            params: p1
                .iter()
                .zip(&p2)
                .map(|(x, y)| merge_open(*x, *y, rigid, tys))
                .collect::<Option<Vec<_>>>()?,
            ret: merge_open(r1, r2, rigid, tys)?,
        },
        (Ty::Result(x1, e1), Ty::Result(x2, e2)) => Ty::Result(
            merge_open(x1, x2, rigid, tys)?,
            merge_open(e1, e2, rigid, tys)?,
        ),
        (Ty::Map(k1, v1), Ty::Map(k2, v2)) => Ty::Map(
            merge_open(k1, k2, rigid, tys)?,
            merge_open(v1, v2, rigid, tys)?,
        ),
        (
            Ty::Named {
                name: n1,
                kind,
                args: a1,
            },
            Ty::Named {
                name: n2,
                kind: k2,
                args: a2,
            },
        ) if n1 == n2 && kind == k2 && a1.len() == a2.len() => Ty::Named {
            name: n1,
            kind,
            args: a1
                .iter()
                .zip(&a2)
                .map(|(x, y)| merge_open(*x, *y, rigid, tys))
                .collect::<Option<Vec<_>>>()?,
        },
        _ => return compatible(a, b, tys).then_some(a),
    };
    Some(tys.intern(merged))
}

/// v0.20b: does `t` contain a type variable that is NOT one of the enclosing
/// function's rigid type parameters? Rigid vars are fully constrained inside
/// the body; only flexible (call-site instantiation) vars mean "still being
/// inferred".
fn contains_flexible_var(t: TyId, rigid: &HashSet<String>, tys: &Types) -> bool {
    match &*tys.get(t) {
        Ty::Var(n) => !rigid.contains(n),
        // R4.3: `Ty::Error` is a leaf; it never carries a `Var`.
        Ty::Error | Ty::Never => false,
        Ty::Result(a, b) | Ty::Map(a, b) => {
            contains_flexible_var(*a, rigid, tys) || contains_flexible_var(*b, rigid, tys)
        }
        Ty::Option(a)
        | Ty::Effect(a)
        | Ty::HttpResult(a, _)
        | Ty::HttpOutcome(a)
        | Ty::List(a)
        | Ty::Set(a)
        | Ty::Query(a)
        | Ty::Stream(a)
        | Ty::TestConnection(a)
        | Ty::Connection(a) => contains_flexible_var(*a, rigid, tys),
        Ty::Fn { params, ret } => {
            params.iter().any(|p| contains_flexible_var(*p, rigid, tys))
                || contains_flexible_var(*ret, rigid, tys)
        }
        // v0.157 (ADR 0183): a generic named type's arguments may carry vars.
        Ty::Named { args, .. } => args.iter().any(|a| contains_flexible_var(*a, rigid, tys)),
        Ty::Base(_)
        | Ty::QueueResult
        | Ty::BoundaryRejection
        | Ty::Asset
        | Ty::RequestHeaders
        | Ty::RequestQuery
        | Ty::RequestCookies
        | Ty::TokenClaims
        | Ty::ValidationError
        | Ty::DecodeError
        | Ty::Unit
        | Ty::Actor(_)
        | Ty::ActorSum(_) => false,
    }
}

/// v0.20a: argument-directed unification. Walks `pattern` (possibly
/// Var-bearing) against the ground `actual`; a Var binds on first sight and
/// must match its prior binding **exactly** afterwards (keep inference dumb
/// and predictable — the explicit `name[T](…)` form is the pressure valve).
/// Returns false on a conflict; structural mismatches are NOT reported here —
/// the post-substitution `compatible` check owns those diagnostics.
pub(crate) fn unify(
    pattern: TyId,
    actual: TyId,
    subst: &mut HashMap<String, TyId>,
    tys: &Types,
) -> bool {
    // T3.6b: bind the two nodes first — the `Rc`s must outlive the `match`
    // they are destructured by, and a `TyId` pair is not itself matchable.
    let (p_node, a_node) = (tys.get(pattern), tys.get(actual));
    match (&*p_node, &*a_node) {
        // #2620: the bottom type fits any pattern and constrains nothing, so a
        // fault call never binds a type variable — the other arguments or the
        // expected type resolve it (`pick(unreachable("x"), n)`).
        (_, Ty::Never) => true,
        (Ty::Var(n), _) => match subst.get(n) {
            // T3.6b (R4.1): "matches its prior binding exactly" is now a
            // `TyId` comparison — one `u32` equality, where it used to be a
            // recursive structural walk. Interning is what makes the two
            // equivalent.
            Some(bound) => *bound == actual,
            None => {
                subst.insert(n.clone(), actual);
                true
            }
        },
        // #3806: a refined collection binds a collection pattern through the collection it names, as
        // `compatible` widens it (`count[T](xs: List[T])` called with a `Lines` binds `T` to the
        // element). A name not yet resolved is nominal and binds nothing.
        (
            Ty::List(_) | Ty::Set(_) | Ty::Map(..),
            Ty::Named {
                name,
                kind: NamedKind::RefinedCollection,
                ..
            },
        ) => tys
            .collection_base(name)
            .is_none_or(|base| unify(pattern, base, subst, tys)),
        (Ty::Result(a1, b1), Ty::Result(a2, b2)) | (Ty::Map(a1, b1), Ty::Map(a2, b2)) => {
            unify(*a1, *a2, subst, tys) && unify(*b1, *b2, subst, tys)
        }
        (Ty::Option(a1), Ty::Option(a2))
        | (Ty::Effect(a1), Ty::Effect(a2))
        | (Ty::HttpResult(a1, _), Ty::HttpResult(a2, _))
        | (Ty::HttpOutcome(a1), Ty::HttpOutcome(a2))
        | (Ty::List(a1), Ty::List(a2))
        | (Ty::Set(a1), Ty::Set(a2))
        | (Ty::Query(a1), Ty::Query(a2))
        | (Ty::Stream(a1), Ty::Stream(a2))
        | (Ty::Connection(a1), Ty::Connection(a2))
        | (Ty::TestConnection(a1), Ty::TestConnection(a2)) => unify(*a1, *a2, subst, tys),
        (
            Ty::Fn {
                params: p1,
                ret: r1,
            },
            Ty::Fn {
                params: p2,
                ret: r2,
            },
        ) => {
            p1.len() == p2.len()
                && p1
                    .iter()
                    .zip(p2)
                    .all(|(a, b)| unify(*a, *b, subst, tys))
                && unify(*r1, *r2, subst, tys)
        }
        // v0.157 (ADR 0183): a generic named type binds vars through its
        // arguments — `Paginated[T]` against `Paginated[User]` binds `T=User`.
        (
            Ty::Named {
                name: n1, args: a1, ..
            },
            Ty::Named {
                name: n2, args: a2, ..
            },
        ) if n1 == n2 && a1.len() == a2.len() && !a1.is_empty() => {
            a1.iter().zip(a2).all(|(x, y)| unify(*x, *y, subst, tys))
        }
        // Ground-vs-ground: any pair is fine here; `compatible` owns the
        // real check after substitution. The left side is enumerated — no
        // `_` — so a new inner-type-bearing `Ty` variant must add its
        // recursion arm above instead of silently skipping unification.
        (
            Ty::Base(_)
            | Ty::Named { .. }
            | Ty::Result(..)
            | Ty::Option(_)
            | Ty::Effect(_)
            | Ty::HttpResult(_, _)
            | Ty::HttpOutcome(_)
            | Ty::QueueResult
            | Ty::BoundaryRejection
            | Ty::Asset
            | Ty::RequestHeaders
            | Ty::RequestQuery
            | Ty::RequestCookies

            | Ty::TokenClaims
            | Ty::List(_)
            | Ty::Set(_)
            | Ty::Map(..)
            | Ty::Query(_)
            | Ty::Stream(_)
            | Ty::TestConnection(_)
            | Ty::Connection(_)
            | Ty::ValidationError
            | Ty::DecodeError
            | Ty::Unit
            | Ty::Actor(_)
            | Ty::ActorSum(_)
            | Ty::Fn { .. }
            // R4.3: an already-diagnosed subtree unifies with anything —
            // the failure was reported once, at the site that produced
            // `Ty::Error`; unification is not where a second one belongs.
            | Ty::Error
            | Ty::Never,
            _,
        ) => true,
    }
}

/// v0.25 (ADR 0053): record a binding edge for every `Named` reference
/// inside a type-ref that resolved. Called alongside the `resolve_type_ref*`
/// annotation sites; `skip` holds the enclosing fn's type parameters (rigid
/// vars are not type symbols). Handler signatures and body annotations never
/// pass through the resolver's reference walk, so these sites are their only
/// recording point; where both passes run, assembly dedupes.
pub fn record_type_refs(
    r: &TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
    skip: &HashSet<String>,
    refs: &mut RefSink,
) {
    match r {
        TypeRef::Named(id) => {
            if types.contains_key(&id.name) && !skip.contains(&id.name) {
                refs.record(id.span, SymbolKind::Type, &id.name);
            }
        }
        TypeRef::Fn(params, ret, _) => {
            for p in params {
                record_type_refs(p, types, skip, refs);
            }
            record_type_refs(ret, types, skip, refs);
        }
        TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
            record_type_refs(a, types, skip, refs);
            record_type_refs(b, types, skip, refs);
        }
        TypeRef::Option(t, _)
        | TypeRef::Effect(t, _)
        | TypeRef::Query(t, _)
        | TypeRef::Stream(t, _)
        | TypeRef::Connection(t, _)
        | TypeRef::History(t, _)
        | TypeRef::List(t, _)
        | TypeRef::Set(t, _) => record_type_refs(t, types, skip, refs),
        TypeRef::HttpResult(t, e, _) => {
            record_type_refs(t, types, skip, refs);
            if let Some(e) = e {
                record_type_refs(e, types, skip, refs);
            }
        }
        // v0.157 (ADR 0183): a `Name[Arg, …]` application records the generic
        // type's name plus every argument.
        TypeRef::App { name, args, .. } => {
            if types.contains_key(&name.name) && !skip.contains(&name.name) {
                refs.record(name.span, SymbolKind::Type, &name.name);
            }
            for a in args {
                record_type_refs(a, types, skip, refs);
            }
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

/// #712: resolve a type reference that appears in an *expression* position the
/// resolver does not walk for handler bodies — explicit call type arguments
/// (`identity[T](x)`), `Json.decode[T]`, and lambda parameter annotations
/// (`(x: T) => …`). On failure the reference is silently dropped by the bare
/// `resolve_type_ref_in`, so an unknown type in a handler body would compile
/// clean; this reports `bynk.resolve.unknown_type` instead, and records the
/// resolved type's references for the IDE on success. The resolver still covers
/// `fn`/method bodies, and the checker runs only after the resolver returns Ok
/// (`bynk-emit`'s pipeline sequences `resolve(..)?` then `check(..)`), so this
/// never double-reports.
pub(crate) fn resolve_expr_type_ref(r: &TypeRef, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    match resolve_type_ref_in(r, &ctx.input.types, &ctx.type_vars, tys) {
        Some(ty) => {
            record_type_refs(r, &ctx.input.types, &ctx.type_vars, ctx.refs);
            Some(ty)
        }
        None => {
            ctx.errors.push(unresolved_type_ref_error(
                r,
                &ctx.input.types,
                &ctx.type_vars,
            ));
            None
        }
    }
}

/// #712: the diagnostic for a type reference that fails to resolve. Points at
/// the exact offending name when one can be identified (`identity[Missing](5)`
/// → the `Missing` span), falling back to the whole reference otherwise.
fn unresolved_type_ref_error(
    r: &TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
    vars: &HashSet<String>,
) -> CompileError {
    match first_unresolved_type_name(r, types, vars) {
        Some(id) => crate::resolver::unknown_type_error(id),
        None => CompileError::new(
            "bynk.resolve.unknown_type",
            r.span(),
            "this type does not resolve",
        ),
    }
}

/// #712: the first type name in `r` that names neither a declared type nor an
/// in-scope type variable — the reason `resolve_type_ref_in` returned `None`.
fn first_unresolved_type_name<'a>(
    r: &'a TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
    vars: &HashSet<String>,
) -> Option<&'a Ident> {
    match r {
        TypeRef::Named(id) => {
            (!types.contains_key(&id.name) && !vars.contains(&id.name)).then_some(id)
        }
        TypeRef::App { name, args, .. } => {
            if crate::prelude_record::lookup(&name.name, types).is_none()
                && !vars.contains(&name.name)
            {
                return Some(name);
            }
            args.iter()
                .find_map(|a| first_unresolved_type_name(a, types, vars))
        }
        TypeRef::Result(a, b, _) | TypeRef::Map(a, b, _) => {
            first_unresolved_type_name(a, types, vars)
                .or_else(|| first_unresolved_type_name(b, types, vars))
        }
        TypeRef::Option(t, _)
        | TypeRef::Effect(t, _)
        | TypeRef::List(t, _)
        | TypeRef::Set(t, _)
        | TypeRef::Query(t, _)
        | TypeRef::Stream(t, _)
        | TypeRef::Connection(t, _)
        | TypeRef::History(t, _) => first_unresolved_type_name(t, types, vars),
        TypeRef::HttpResult(t, e, _) => first_unresolved_type_name(t, types, vars).or_else(|| {
            e.as_ref()
                .and_then(|e| first_unresolved_type_name(e, types, vars))
        }),
        TypeRef::Fn(params, ret, _) => params
            .iter()
            .find_map(|p| first_unresolved_type_name(p, types, vars))
            .or_else(|| first_unresolved_type_name(ret, types, vars)),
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
        | TypeRef::Unit(_) => None,
    }
}

/// v0.154 (ADR 0178): the declared error embedding that converts `source_err`
/// into `target_err`, if one exists. When `target_err` is a sum declaring
/// `embeds E as V` with `E` compatible with `source_err`, returns
/// `(sum_type_name, variant_name)` — the variant a value of `source_err`
/// auto-wraps into. One level only: the source must match a declared embedding
/// directly. Used by `?` in the checker (to accept the conversion) and the
/// emitter (to lower the `Err`-wrap) from the **same** rule, so the two cannot
/// diverge.
pub fn embedding_for(
    target_err: TyId,
    source_err: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<(String, String)> {
    let target_node = tys.get(target_err);
    let Ty::Named { name, .. } = &*target_node else {
        return None;
    };
    let decl = types.get(name)?;
    let TypeBody::Sum(sum) = &decl.body else {
        return None;
    };
    for clause in &sum.embeds {
        if let Some(src) = resolve_type_ref(&clause.source_type, types, tys)
            && compatible(source_err, src, tys)
        {
            return Some((name.clone(), clause.variant.name.clone()));
        }
    }
    None
}

/// #3945: the identity of a generic capability operation's explicit type arguments, which a call
/// site and a `stub` or observation naming them must agree on: each resolved type's display, so
/// `Outcome`, `orders.Outcome` and an alias of it are one key. A type that does not resolve (a
/// suite's own type, which no call site can name) falls back to the arguments as written.
pub fn capability_type_key(
    type_args: &[TypeRef],
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> String {
    let resolved: Option<Vec<String>> = type_args
        .iter()
        .map(|t| resolve_type_ref(t, types, tys).map(|id| tys.display(id)))
        .collect();
    match resolved {
        Some(shown) => ["[", shown.join(", ").as_str(), "]"].concat(),
        None => bynk_syntax::print::type_args_src(type_args),
    }
}

pub fn resolve_type_ref(
    r: &TypeRef,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<TyId> {
    let ty = match r {
        TypeRef::Base(b, _) => Ty::Base(*b),
        TypeRef::Named(id) => return type_from_decl(id, types, tys),
        // v0.20a: a function type. Effectfulness is structural (ret is
        // Effect[_]); nothing extra to record.
        TypeRef::Fn(params, ret, _) => {
            let params: Option<Vec<TyId>> = params
                .iter()
                .map(|p| resolve_type_ref(p, types, tys))
                .collect();
            Ty::Fn {
                params: params?,
                ret: resolve_type_ref(ret, types, tys)?,
            }
        }
        TypeRef::Result(t, e, _) => Ty::Result(
            resolve_type_ref(t, types, tys)?,
            resolve_type_ref(e, types, tys)?,
        ),
        TypeRef::Option(t, _) => Ty::Option(resolve_type_ref(t, types, tys)?),
        TypeRef::Effect(t, _) => Ty::Effect(resolve_type_ref(t, types, tys)?),
        TypeRef::HttpResult(t, e, _) => Ty::HttpResult(
            resolve_type_ref(t, types, tys)?,
            match e {
                Some(e) => Some(resolve_type_ref(e, types, tys)?),
                None => None,
            },
        ),
        TypeRef::List(t, _) => Ty::List(resolve_type_ref(t, types, tys)?),
        TypeRef::Set(t, _) => Ty::Set(resolve_type_ref(t, types, tys)?),
        TypeRef::Query(t, _) => Ty::Query(resolve_type_ref(t, types, tys)?),
        TypeRef::Stream(t, _) => Ty::Stream(resolve_type_ref(t, types, tys)?),
        TypeRef::Connection(t, _) => Ty::Connection(resolve_type_ref(t, types, tys)?),
        TypeRef::Map(k, v, _) => Ty::Map(
            resolve_type_ref(k, types, tys)?,
            resolve_type_ref(v, types, tys)?,
        ),
        TypeRef::QueueResult(_) => Ty::QueueResult,
        TypeRef::Asset(_) => Ty::Asset,
        TypeRef::RequestHeaders(_) => Ty::RequestHeaders,
        TypeRef::RequestQuery(_) => Ty::RequestQuery,
        TypeRef::RequestCookies(_) => Ty::RequestCookies,
        TypeRef::TokenClaims(_) => Ty::TokenClaims,
        TypeRef::BoundaryRejection(_) => Ty::BoundaryRejection,
        // v0.119 (ADR 0155): `History[Agent]` is not a value type — it is a
        // test-only generator handled directly in `check_property_body`. It never
        // resolves as an ordinary type, so a stray `History[…]` in a value
        // position fails to resolve (the resolver reports `outside_property`).
        TypeRef::History(_, _) => return None,
        // v0.157 (ADR 0183): `Name[Arg, …]` — a user generic-type application.
        TypeRef::App { name, args, .. } => {
            let decl = crate::prelude_record::lookup(&name.name, types)?;
            let args: Option<Vec<TyId>> = args
                .iter()
                .map(|a| resolve_type_ref(a, types, tys))
                .collect();
            return Some(named_ty_with_args(&decl, args?, tys));
        }
        TypeRef::ValidationError(_) => Ty::ValidationError,
        TypeRef::DecodeError(_) => Ty::DecodeError,
        TypeRef::Unit(_) => Ty::Unit,
    };
    Some(tys.intern(ty))
}

/// `t` is usable where `u` is expected.
///
/// T3.6b: deliberately **no** `t == u` fast path, tempting as interning makes
/// one. `compatible` is not reflexive — `Actor`/`ActorSum` are sealed boundary
/// values that fall through to the `false` arm below even against themselves
/// (they are matched, never assigned), so short-circuiting on id equality
/// would silently make them assignable.
pub fn compatible(t: TyId, u: TyId, tys: &Types) -> bool {
    let (t_node, u_node) = (tys.get(t), tys.get(u));
    match (&*t_node, &*u_node) {
        // R4.3: `Ty::Error` is compatible with everything, in both positions
        // — the failure that produced it was already diagnosed at its own
        // site, and a mismatch diagnostic naming it here would be a second
        // report of the same failure, not a new one. Ordered first so it
        // takes priority over the more specific arms below.
        (Ty::Error, _) | (_, Ty::Error) => true,
        // #2620: the bottom type is usable wherever any type is expected, and
        // nothing but `Never` itself (or the error type, above) is usable
        // where `Never` is expected.
        (Ty::Never, _) => true,
        (_, Ty::Never) => false,
        (Ty::Base(a), Ty::Base(b)) => a == b,
        // v0.157 (ADR 0183): two named types are compatible when they share a
        // name and kind and their applied type arguments are pairwise
        // compatible. Records are immutable (`readonly` fields), so the
        // arguments are covariant — like `List`/`Option`.
        (
            Ty::Named {
                name: a,
                kind: ka,
                args: aa,
            },
            Ty::Named {
                name: b,
                kind: kb,
                args: ba,
            },
        ) => {
            a == b
                && ka == kb
                && aa.len() == ba.len()
                && aa.iter().zip(ba).all(|(x, y)| compatible(*x, *y, tys))
        }
        // Refined → base (widening).
        (
            Ty::Named {
                kind: NamedKind::Refined(b),
                ..
            },
            Ty::Base(target),
        ) => b == target,
        // #3806: a refined collection widens to the collection it names, as a refined scalar widens
        // to its base (the reverse, a plain collection where a refined one is expected, is `.of`).
        (
            Ty::Named {
                name,
                kind: NamedKind::RefinedCollection,
                ..
            },
            Ty::List(_) | Ty::Set(_) | Ty::Map(..),
        ) => tys
            .collection_base(name)
            .is_some_and(|base| compatible(base, u, tys)),
        (Ty::Base(_), Ty::Named { .. }) => false,
        (Ty::Result(t1, e1), Ty::Result(t2, e2)) => {
            compatible(*t1, *t2, tys) && compatible(*e1, *e2, tys)
        }
        (Ty::Option(a), Ty::Option(b)) => compatible(*a, *b, tys),
        (Ty::Effect(a), Ty::Effect(b)) => compatible(*a, *b, tys),
        (Ty::HttpResult(a, ea), Ty::HttpResult(b, eb)) => {
            compatible(*a, *b, tys) && stream_elements_compatible(*ea, *eb)
        }
        (Ty::HttpOutcome(a), Ty::HttpOutcome(b)) => compatible(*a, *b, tys),
        // v0.20b: collections are covariant in their element/value types;
        // Map keys must match exactly — key-position widening would split a
        // map's keys across refined/base identities at lookup time.
        (Ty::List(a), Ty::List(b)) => compatible(*a, *b, tys),
        // K6a (#2596): a `Set`'s element must match exactly, as a `Map` key must.
        (Ty::Set(a), Ty::Set(b)) => a == b,
        // v0.100: `Stream[T]` is covariant in its element, like `List`/`Effect`.
        // (Assignability only — streams are not value-comparable for `==`.)
        (Ty::Stream(a), Ty::Stream(b)) => compatible(*a, *b, tys),
        // v0.91: `Query[T]` is covariant in its element, like `List`/`Stream`.
        // (Assignability only — queries are not value-comparable for `==`.)
        (Ty::Query(a), Ty::Query(b)) => compatible(*a, *b, tys),
        // v0.102: a `Connection[F]` is assignable to itself (the linearity pass
        // governs the move). Held values have identity, not value-equality, so
        // they are not `==`-comparable (guarded in the `Eq`/`NotEq` arm).
        (Ty::Connection(a), Ty::Connection(b)) => compatible(*a, *b, tys),
        (Ty::TestConnection(a), Ty::TestConnection(b)) => compatible(*a, *b, tys),
        (Ty::Map(k1, v1), Ty::Map(k2, v2)) => k1 == k2 && compatible(*v1, *v2, tys),
        (Ty::QueueResult, Ty::QueueResult) | (Ty::BoundaryRejection, Ty::BoundaryRejection) => true,
        (Ty::Asset, Ty::Asset) => true,
        (Ty::RequestHeaders, Ty::RequestHeaders) => true,
        (Ty::RequestQuery, Ty::RequestQuery) => true,
        (Ty::RequestCookies, Ty::RequestCookies) => true,
        (Ty::TokenClaims, Ty::TokenClaims) => true,
        (Ty::ValidationError, Ty::ValidationError) => true,
        (Ty::DecodeError, Ty::DecodeError) => true,
        (Ty::Unit, Ty::Unit) => true,
        // v0.20a: function types — **contravariant** in parameters, covariant
        // in the return type. `compatible(t, u, tys)` is "t usable where u is
        // expected" and is already asymmetric (refined → base widening), so
        // the per-position argument order flips for params: a function
        // expecting the *wider* param type is usable where one expecting the
        // narrower is required — and crucially, the covariant direction would
        // let unvalidated base values flow into a refined-typed body.
        (Ty::Fn { params: p, ret: r }, Ty::Fn { params: q, ret: s }) => {
            p.len() == q.len()
                && p.iter().zip(q).all(|(a, b)| compatible(*b, *a, tys))
                && compatible(*r, *s, tys)
        }
        // v0.20a: rigid type variables (a generic fn's own body) match by
        // name. Flexible vars never reach `compatible` — they are eliminated
        // by substitution during call-site instantiation.
        (Ty::Var(a), Ty::Var(b)) => a == b,
        // Everything else is incompatible: cross-variant pairs, and the
        // sealed boundary values (`Actor`/`ActorSum` are only ever matched,
        // never assigned). The left side is enumerated — no `_` — so adding
        // a `Ty` variant fails to compile here instead of silently making
        // the new type incompatible with itself (the trap `Query` fell into).
        (
            Ty::Base(_)
            | Ty::Named { .. }
            | Ty::Result(..)
            | Ty::Option(_)
            | Ty::Effect(_)
            | Ty::HttpResult(_, _)
            | Ty::HttpOutcome(_)
            | Ty::QueueResult
            | Ty::BoundaryRejection
            | Ty::Asset
            | Ty::RequestHeaders
            | Ty::RequestQuery
            | Ty::RequestCookies
            | Ty::TokenClaims
            | Ty::List(_)
            | Ty::Set(_)
            | Ty::Map(..)
            | Ty::Query(_)
            | Ty::Stream(_)
            | Ty::TestConnection(_)
            | Ty::Connection(_)
            | Ty::ValidationError
            | Ty::DecodeError
            | Ty::Unit
            | Ty::Actor(_)
            | Ty::ActorSum(_)
            | Ty::Fn { .. }
            | Ty::Var(_),
            _,
        ) => false,
    }
}

/// Check a `do e` statement: the effect-context requirement (when
/// `check_context`) and that the operand is an `Effect[T]` whose `T` is not a `Result`
/// (ADR 0170 B, amended).
pub(super) fn check_do(d: &DoStmt, check_context: bool, ctx: &mut Ctx) {
    let tys = ctx.tys;
    // v0.146 (ADR 0170): `do e` — perform a unit effect as a
    // statement. Effectful context only, like `<-`; nothing is bound.
    // Any `Effect[T]` is accepted except a `Result` payload
    // (`bynk.effect.do_discards_result`): dropping an `Err` stays explicit
    // with `let _ <- e`. Aliases are already resolved in the interned type;
    // an opaque `T` in a generic body is accepted.
    if check_context && !ctx.effectful {
        ctx.errors.push(
                        CompileError::new(
                            "bynk.effect.do_in_pure_context",
                            d.span,
                            "the `do` statement can only be used inside an effectful body (one returning `Effect[T]`)",
                        )
                        .with_label(
                            ctx.return_ty_span,
                            format!("enclosing return type is `{}`", ctx.return_ty.display(tys)),
                        )
                        .with_note(
                            "change the enclosing function/handler's return type to `Effect[...]`",
                        ),
                    );
    }
    let rhs_ty = type_of(&d.value, None, ctx);
    check_unbound_effects(&d.value, true, ctx);
    match rhs_ty.map(|t| tys.get(t)).as_deref() {
        Some(Ty::Effect(inner)) if matches!(*tys.get(*inner), Ty::Result(..)) => {
            // The `do` keyword is `d.span.start..d.value.span.start`; the
            // quick-fix swaps it for `let _ <- `. Not machine-applicable:
            // it silently chooses to discard an `Err`.
            let head = Span {
                file: d.span.file,
                start: d.span.start,
                end: d.value.span.start,
            };
            ctx.errors.push(
                CompileError::new(
                    "bynk.effect.do_discards_result",
                    d.value.span,
                    format!(
                        "a `do` statement would drop a `Result`: `Effect[{}]`. An `Err` here would be lost without a trace",
                        inner.display(tys)
                    ),
                )
                .with_note(
                    "bind it and handle the error with `let r <- e` and a `match` (or `?`); to discard it deliberately, write `let _ <- e`, or `do e.detach()` to stop waiting for it and have a failure reported",
                )
                .with_suggestion(
                    "discard the result deliberately with `let _ <- e`",
                    vec![(head, "let _ <- ".to_string())],
                    Applicability::MaybeIncorrect,
                ),
            );
        }
        Some(Ty::Effect(_)) => {}
        Some(other) => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.effect.do_on_non_effect",
                    d.value.span,
                    format!(
                        "a `do` statement requires an `Effect[T]` value, but got `{}`",
                        other.display(tys)
                    ),
                )
                .with_note(
                    "`do` performs an effect; its operand must be a call returning `Effect[T]`",
                ),
            );
        }
        None => {}
    }
}

/// How [`Ty::Never`] reads in a message or hover. It is not source syntax, so
/// no inlay hint or inserted annotation may carry it (#2727).
pub const NEVER_DISPLAY: &str = "never returns";

/// #2727: the diagnostic for an unannotated binding or lambda result whose
/// inferred type is the bottom type, which would otherwise stand in for any type.
pub(super) fn never_inferred(span: Span, what: &str, ty: &str, hint: &str) -> CompileError {
    CompileError::new(
        "bynk.types.never_inferred",
        span,
        format!("{what} would have the type `{ty}`, which cannot be named in source"),
    )
    .with_note(hint)
}

/// #2727: whether `t` is, or is built from, the bottom type, so a binding of it
/// would stand in for any type.
pub(crate) fn contains_never(t: TyId, tys: &Types) -> bool {
    match &*tys.get(t) {
        Ty::Never => true,
        Ty::Result(a, b) | Ty::Map(a, b) => contains_never(*a, tys) || contains_never(*b, tys),
        Ty::Option(a)
        | Ty::Effect(a)
        | Ty::HttpResult(a, _)
        | Ty::HttpOutcome(a)
        | Ty::List(a)
        | Ty::Set(a)
        | Ty::Query(a)
        | Ty::Stream(a)
        | Ty::TestConnection(a)
        | Ty::Connection(a) => contains_never(*a, tys),
        Ty::Fn { params, ret } => {
            params.iter().any(|p| contains_never(*p, tys)) || contains_never(*ret, tys)
        }
        Ty::Named { args, .. } => args.iter().any(|a| contains_never(*a, tys)),
        _ => false,
    }
}

/// Check one `let x <- e` binding: the effect-context requirement (when
/// `check_context`), the annotation, the `Effect[T]` payload and the call-site
/// principal. Returns the bound type, or `None` when the value failed to type
/// (already reported). Binding the name is the caller's job, so a `par` block can
/// bind its names only after every binding is checked.
pub(super) fn check_effect_let(l: &LetStmt, check_context: bool, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    if check_context && !ctx.effectful {
        ctx.errors.push(
                CompileError::new(
                    "bynk.effect.bind_in_pure_context",
                    l.span,
                    "the `<-` operator can only be used inside an effectful body (one returning `Effect[T]`)",
                )
                .with_label(
                    ctx.return_ty_span,
                    format!("enclosing return type is `{}`", ctx.return_ty.display(tys)),
                )
                .with_note(
                    "change the enclosing function/handler's return type to `Effect[...]`, or use `let ... =` for a pure binding",
                ),
            );
    }
    // Determine the inner Effect[T] payload type for the binding.
    let annot_ty = l.type_annot.as_ref().and_then(|a| {
        // v0.20b: the enclosing fn's type parameters are legal
        // in body annotations (`let init: List[B] = …`).
        let r = resolve_type_ref_in(a, &ctx.input.types, &ctx.type_vars, tys);
        if r.is_none() {
            ctx.errors.push(CompileError::new(
                "bynk.resolve.unknown_type",
                a.span(),
                "type in `let` annotation does not resolve",
            ));
        } else {
            record_type_refs(a, &ctx.input.types, &ctx.type_vars, ctx.refs);
        }
        r
    });
    // The expected type for the RHS is `Effect[annot]` if annot present.
    let rhs_expected = annot_ty.map(|t| tys.intern(Ty::Effect(t)));
    ctx.call_site_actor = l.principal.as_ref().map(|p| p.actor.name.clone());
    let mut rhs_ty = type_of(&l.value, rhs_expected, ctx);
    ctx.call_site_actor = None;
    // #1934: a test-service address driven `by Nobody` observes the
    // auth seam, so it yields an `HttpOutcome`. The principal is on
    // the statement, so the call alone cannot say so.
    if l.principal
        .as_ref()
        .is_some_and(|p| calls::record_principal(p, ctx).is_reserved())
        && let Some(t) = rhs_ty
    {
        let t = calls::nobody_outcome(&l.value, t, ctx);
        if let Some(te) = ctx.expr_types.get_mut(&l.value.id) {
            te.ty = t;
        }
        rhs_ty = Some(t);
    }
    check_unbound_effects(&l.value, true, ctx);
    // v0.182 (#664): validate the call-site principal against the
    // addressed handler — including the *absent* case, where an
    // identity-carrying handler driven with no `by` would silently
    // drop the identity.
    calls::check_effect_let_principal(&l.value, l.principal.as_ref(), ctx);
    let inner_ty = match rhs_ty.map(|t| tys.get(t)).as_deref() {
        Some(Ty::Effect(t)) => Some(*t),
        // #2620 (DECISION F): `x <- todo(…)` — the bottom type is usable where an
        // `Effect[T]` is, and the bind faults when it runs; `x` is `Never` too.
        Some(Ty::Never) => rhs_ty,
        Some(_) => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.effect.bind_on_non_effect",
                    l.value.span,
                    format!(
                        "the `<-` operator requires an `Effect[T]` value, but got `{}`",
                        rhs_ty.expect("matched Some").display(tys)
                    ),
                )
                .with_note(
                    "use `let ... =` for a pure binding, or wrap the value with `Effect.pure(...)`",
                ),
            );
            None
        }
        None => None,
    };
    let final_ty = match (annot_ty, inner_ty) {
        (Some(annot), Some(rhs)) => {
            if !compatible(rhs, annot, tys) {
                ctx.errors.push(CompileError::new(
                        "bynk.types.let_annotation_mismatch",
                        l.value.span,
                        format!(
                            "let-binding's value has type `Effect[{}]`, but the annotation declares `Effect[{}]`",
                            rhs.display(tys),
                            annot.display(tys)
                        ),
                    ));
            }
            annot
        }
        (Some(annot), None) => annot,
        (None, Some(rhs)) if contains_never(rhs, tys) && l.name.name != "_" => {
            ctx.errors.push(never_inferred(
                l.value.span,
                &format!("`{}`", l.name.name),
                &rhs.display(tys),
                "annotate the binding (`let x: T <- …`); for a lambda, annotate it with a function type (`let f: (Int) -> T = …`)",
            ));
            return None;
        }
        (None, Some(rhs)) => rhs,
        // #1663: the value failed to type (already reported).
        // Bind the name to the error type anyway, so its uses
        // absorb instead of echoing as unknown names.
        (None, None) => return None,
    };
    Some(final_ty)
}

/// Bind a checked `let x <- e`'s name in the innermost scope and record its inlay
/// hint and local, visible from `scope_start` to `scope_end`.
/// What a pure `let`, just bound in the innermost frame, tells later checks: the length of a list
/// literal it holds (#3108), a constant credential it names (#5399), and the numbers it can be (#5596).
fn record_let_facts(l: &LetStmt, ctx: &mut Ctx) {
    if l.let_else.is_none()
        && let ExprKind::ListLit(items, ..) = &l.value.kind
    {
        let depth = ctx.scopes.len() - 1;
        ctx.list_lens
            .insert((depth, l.name.name.clone()), items.len());
    }
    secret_literal::record(l, ctx);
    int_products::record_let(l, ctx);
}

pub(super) fn bind_effect_let(
    l: &LetStmt,
    final_ty: TyId,
    scope_start: usize,
    scope_end: usize,
    ctx: &mut Ctx,
) {
    let tys = ctx.tys;
    if l.name.name != "_" {
        // v0.27 (ADR 0056): as for `let =`, but `final_ty` here
        // is the peeled `Effect[T]` payload — the binding's
        // actual type, which is what the hint must show.
        // #2010: a `let … else`'s hidden binder is not the author's
        // name, so it gets no inlay hint and no entry in the locals.
        if !is_generated_binding(&l.name.name) {
            if l.type_annot.is_none() {
                ctx.hints
                    .record(l.name.span, format!(": {}", final_ty.display(tys)));
            }
            ctx.locals.record(
                l.name.name.clone(),
                l.name.span,
                crate::locals::LocalKind::Let,
                final_ty.display(tys),
                Span {
                    file: l.span.file,
                    start: scope_start,
                    end: scope_end,
                },
            );
        }
        ctx.bind(l.name.name.clone(), final_ty);
        d1::link_effect_let(l, ctx);
    }
}

/// What a hidden `let … else` binding leaves for the lints on the `match` it desugars into, by
/// the binder's name: the ranges its `remove the else` fix deletes (#2654), and the scrutinee the
/// author wrote, where `.ok()` can follow it (#5446).
fn record_let_else(stmt: &Statement, ctx: &mut Ctx) {
    let (Statement::Let(l) | Statement::EffectLet(l)) = stmt else {
        return;
    };
    let Some(le) = &l.let_else else {
        return;
    };
    if !le.remove_else.is_empty() {
        ctx.let_else_removals
            .insert(l.name.name.clone(), le.remove_else.clone());
    }
    if option_discard::takes_method_call(&l.value) {
        ctx.let_else_scrutinees
            .insert(l.name.name.clone(), l.value.span);
    }
}

pub(crate) fn type_of_block(block: &Block, expected: Option<TyId>, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    ctx.push_scope();
    for stmt in &block.statements {
        record_let_else(stmt, ctx);
        if let Statement::Let(l) | Statement::EffectLet(l) = stmt {
            let_shadow::check(l, ctx);
        }
        match stmt {
            Statement::Let(l) => {
                if l.type_annot.is_none()
                    && l.let_else.is_none()
                    && matches!(l.value.kind, ExprKind::Question(_))
                {
                    ctx.question_let_binders
                        .insert(l.value.span, (l.name.span, l.name.name.clone()));
                }
                let annot_ty = l.type_annot.as_ref().and_then(|a| {
                    // v0.20b: the enclosing fn's type parameters are legal
                    // in body annotations (`let init: List[B] = …`).
                    let r = resolve_type_ref_in(a, &ctx.input.types, &ctx.type_vars, tys);
                    if r.is_none() {
                        ctx.errors.push(CompileError::new(
                            "bynk.resolve.unknown_type",
                            a.span(),
                            "type in `let` annotation does not resolve",
                        ));
                    } else {
                        record_type_refs(a, &ctx.input.types, &ctx.type_vars, ctx.refs);
                    }
                    r
                });
                peek::expect_let(&l.value, ctx);
                let rhs_ty = type_of(&l.value, annot_ty, ctx);
                par::note_let_lambda(l, ctx);
                check_unbound_let_value(l, ctx);
                let final_ty = match (annot_ty, rhs_ty) {
                    (Some(annot), Some(rhs)) => {
                        if !compatible(rhs, annot, tys) {
                            ctx.errors.push(
                                CompileError::new(
                                    "bynk.types.let_annotation_mismatch",
                                    l.value.span,
                                    format!(
                                        "let binding's value has type `{}`, but the annotation declares `{}`",
                                        rhs.display(tys),
                                        annot.display(tys)
                                    ),
                                )
                                .with_label(
                                    l.type_annot.as_ref().unwrap().span(),
                                    "declared type annotation",
                                ),
                            );
                        }
                        annot
                    }
                    (Some(annot), None) => annot,
                    // #2727: with no annotation the binding would be `Never`,
                    // assignable anywhere. Bind it to the error type instead.
                    (None, Some(rhs)) if contains_never(rhs, tys) && l.name.name != "_" => {
                        ctx.errors.push(never_inferred(
                            l.value.span,
                            &format!("`{}`", l.name.name),
                            &rhs.display(tys),
                            "annotate the binding (`let x: T = …`); for a lambda, annotate it with a function type (`let f: (Int) -> T = …`)",
                        ));
                        ctx.bind(l.name.name.clone(), tys.intern(Ty::Error));
                        continue;
                    }
                    (None, Some(rhs)) => rhs,
                    // #1663: the value failed to type (already reported).
                    // Bind the name to the error type anyway, so its uses
                    // absorb instead of echoing as unknown names.
                    (None, None) => {
                        if l.name.name != "_" {
                            ctx.bind(l.name.name.clone(), tys.intern(Ty::Error));
                        }
                        continue;
                    }
                };
                if l.name.name != "_" {
                    // #2010: a `let … else`'s hidden binder is not the author's
                    // name, so it gets no inlay hint and no entry in the locals.
                    if !is_generated_binding(&l.name.name) {
                        // v0.27 (ADR 0056): an annotation-absent binding gets an
                        // inferred-type inlay hint at the binding name.
                        if l.type_annot.is_none() {
                            ctx.hints
                                .record(l.name.span, format!(": {}", final_ty.display(tys)));
                        }
                        // v0.31: in scope from after this statement to block end.
                        ctx.locals.record(
                            l.name.name.clone(),
                            l.name.span,
                            crate::locals::LocalKind::Let,
                            final_ty.display(tys),
                            Span {
                                file: l.span.file,
                                start: l.span.end,
                                end: block.span.end,
                            },
                        );
                    }
                    ctx.bind(l.name.name.clone(), final_ty);
                    record_let_facts(l, ctx);
                }
            }
            Statement::EffectLet(l) => {
                let Some(final_ty) = check_effect_let(l, true, ctx) else {
                    // #1663: the value failed to type (already reported).
                    // Bind the name to the error type anyway, so its uses
                    // absorb instead of echoing as unknown names.
                    if l.name.name != "_" {
                        ctx.bind(l.name.name.clone(), tys.intern(Ty::Error));
                    }
                    continue;
                };
                bind_effect_let(l, final_ty, l.span.end, block.span.end, ctx);
            }
            Statement::Expect(a) => {
                if !ctx.in_test_body {
                    ctx.errors.push(
                        CompileError::new(
                            "bynk.expect.outside_case",
                            a.span,
                            "`expect` is only valid inside a `case` body",
                        )
                        .with_note(
                            "expectations verify predicates at test runtime; use them only inside `case \"...\" { ... }` blocks",
                        ),
                    );
                }
                if let Some(clause) = &a.snapshot {
                    // #2842: a snapshot compares the value's canonical JSON, so
                    // the value need only be `Codable` (the domain `Json.encode`
                    // accepts), not a `Bool`.
                    if let Some(actual) = type_of(&a.value, None, ctx)
                        && (!codable::json_codable(actual, &ctx.input.types, tys, &ctx.type_vars)
                            || actual == tys.intern(Ty::Unit))
                    {
                        let mut err = CompileError::new(
                            "bynk.test.snapshot_not_codable",
                            a.value.span,
                            format!(
                                "a snapshot stores the value as JSON, but `{}` is not `Codable`",
                                actual.display(tys),
                            ),
                        )
                        .with_label(clause.span, "snapshotted here")
                        .with_note(
                            "`Codable` types are the ones `Json.encode` accepts: base types, named types, and the built-in containers over them — not `()`, functions, effects, streams, or `bynk.crypto` keys",
                        );
                        if let Some(n) = codable::key_note(actual, &ctx.input.types, tys) {
                            err = err.with_note(n);
                        }
                        err = crate::templates::with_html_snapshot_note(
                            err,
                            actual,
                            &ctx.input.types,
                            tys,
                        );
                        ctx.errors.push(err);
                    }
                    continue;
                }
                let typed_errors = ctx.errors.len();
                let val_ty = type_of(&a.value, Some(tys.intern(Ty::Base(BaseType::Bool))), ctx);
                if predicate_typed_clean(val_ty, typed_errors, ctx)
                    && let Some(span) = effect_in_predicate(&a.value, ctx.expr_types, tys)
                {
                    ctx.errors.push(expect_impure_error(span));
                }
                if let Some(actual) = val_ty
                    && !compatible(actual, tys.intern(Ty::Base(BaseType::Bool)), tys)
                {
                    ctx.errors.push(CompileError::new(
                        "bynk.expect.not_bool",
                        a.value.span,
                        format!(
                            "`expect` predicate has type `{}`, but a `Bool` is required",
                            actual.display(tys),
                        ),
                    ));
                }
                // #3981: a statement-form `expect … is P(x)` ends the case when it fails, so the
                // names the predicate binds stay bound to the end of the block.
                if ctx.caps.expect_is_bindings {
                    let scope = Span::new(a.span.end, block.span.end);
                    record_is_locals(&a.value, true, scope, ctx);
                    for (name, ty) in collect_is_bindings(&a.value, ctx) {
                        ctx.bind(name, ty);
                    }
                }
            }
            Statement::Advance(_) | Statement::Seed(_) | Statement::Fire(_) => {
                seed::check_test_statement(stmt, ctx)
            }
            Statement::Par(p) => par::check_par(p, block.span.end, ctx),
            Statement::Do(d) => check_do(d, true, ctx),
            Statement::Assign(a) => {
                // v0.81 (storage track): `cell := expr` — the unconditional `Cell`
                // write. The target must be a `store Cell` field; the value must
                // match the cell's element type; and (the §10 read-modify-write
                // rule) the RHS must not read the cell being written.
                match ctx.store_field_use(&a.target) {
                    // A name that isn't a store field at all, or is one of a
                    // different kind, is the same "not a Cell" diagnostic.
                    None
                    | Some(
                        StoreField::Map(..)
                        | StoreField::Set(_)
                        | StoreField::Cache(..)
                        | StoreField::Log(_),
                    ) => {
                        ctx.errors.push(
                            CompileError::new(
                                "bynk.cell.invalid_target",
                                a.target.span,
                                format!(
                                    "`:=` writes a `Cell` store field, but `{}` is not one",
                                    a.target.name
                                ),
                            )
                            .with_note(
                                "the `:=` write form applies only to a `store <name>: Cell[T]` field",
                            ),
                        );
                        type_of(&a.value, None, ctx);
                    }
                    Some(StoreField::Cell(elem_ty)) => {
                        // §10: a `:=` whose RHS reads its own LHS is a hidden
                        // read-modify-write — require `.update(fn)` instead, so the
                        // dependency is visible (and retry-safe).
                        let outer = ctx.begin_cell_write(&a.target.name);
                        let value_ty = type_of(&a.value, Some(elem_ty), ctx);
                        let shorthand_read = ctx.end_cell_write(outer);
                        if shorthand_read
                            || (ctx.reads_cell(&a.target.name)
                                && expr_reads_ident(&a.value, &a.target.name))
                        {
                            ctx.errors.push(
                                CompileError::new(
                                    "bynk.cell.self_reference",
                                    a.span,
                                    format!(
                                        "the `:=` right-hand side reads `{0}`, the cell being \
                                         written — this is a read-modify-write",
                                        a.target.name
                                    ),
                                )
                                .with_note(
                                    "use `<cell>.update(fn)` for a read-modify-write so the \
                                     dependency on the prior value is explicit",
                                ),
                            );
                        }
                        if let Some(vt) = value_ty
                            && !compatible(vt, elem_ty, tys)
                        {
                            ctx.errors.push(CompileError::new(
                                "bynk.types.type_mismatch",
                                a.value.span,
                                format!(
                                    "this `:=` writes `{}`, but the cell `{}` holds `{}`",
                                    vt.display(tys),
                                    a.target.name,
                                    elem_ty.display(tys)
                                ),
                            ));
                        }
                    }
                }
            }
        }
    }
    let ty = type_of(&block.tail, expected, ctx);
    check_unbound_effects(&block.tail, true, ctx);
    let ty = maybe_auto_lift(ty, expected, tys);
    // T3.4: this block previously wrote its own auto-lifted type into
    // `expr_types` at `block.span` (bug #844's era — recording it only when
    // `block.span != block.tail.span`, to avoid clobbering a synthetic
    // single-expression block's more specific tail entry). `Block` has no
    // `ExprId` of its own to key that write with now, and — checked, not
    // assumed — nothing in the workspace ever read it: the only caller that
    // has a real enclosing expression to attribute it to (`ExprKind::Block`,
    // `checker.rs`'s own `type_of` dispatch) already gets an identical entry
    // for free from `type_of`'s own choke-point write on the way back out,
    // since the parser sets that expression's span to `block.span` exactly.
    // The other eight callers (function/handler bodies, `if` branches,
    // `match` arm bodies) never had a real position to attribute it to
    // either, span-keyed or not. Dropped rather than worked around.
    ctx.pop_scope();
    ty
}

/// v0.7.1 tail-position auto-lift. If the expected type is `Effect[T]` and
/// the computed type is `T` (not itself an `Effect[_]`), lift it to
/// `Effect[T]`. Otherwise leave the type alone — the surrounding compatibility
/// check will report any genuine mismatch.
fn maybe_auto_lift(ty: Option<TyId>, expected: Option<TyId>, tys: &Types) -> Option<TyId> {
    if let Some(actual) = ty
        && let Some(exp) = expected
        && let Ty::Effect(et) = &*tys.get(exp)
        && !actual.is_effect(tys)
        && compatible(actual, *et, tys)
    {
        return Some(tys.intern(Ty::Effect(actual)));
    }
    ty
}

/// Whether a value of type `ty` may fill an interpolation hole (v0.43, ADR
/// 0075): a scalar base — `String`/`Int`/`Float`/`Bool`, `Decimal` (ADR
/// 0698: its canonical text), or (#3977) `Instant` (RFC 3339 UTC) and `Duration`
/// (`1h30m`), the text their `toString()` gives — or a refinement of one (which
/// widens to its base for display). `Bytes` has no implicit string form (hex or
/// base64 is a real choice), and opaque types are excluded, their base being
/// hidden (`.raw` it first).
fn interpolable(ty: TyId, tys: &Types) -> bool {
    let scalar = |b: BaseType| {
        matches!(
            b,
            BaseType::String
                | BaseType::Int
                | BaseType::Float
                | BaseType::Bool
                | BaseType::Decimal
                | BaseType::Duration
                | BaseType::Instant
        )
    };
    match &*tys.get(ty) {
        Ty::Base(b) => scalar(*b),
        Ty::Named {
            kind: NamedKind::Refined(b),
            ..
        } => scalar(*b),
        _ => false,
    }
}

/// An interpolated string's holes (v0.43, ADR 0075): each must be a base scalar or a refinement of
/// one, and the value is a `String`. Split out of [`type_of`].
fn check_interp_str(parts: &[InterpPart], ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    for part in parts {
        let InterpPart::Hole(hole) = part else {
            continue;
        };
        match type_of(hole, None, ctx) {
            Some(ty) if interpolable(ty, tys) => {}
            // #3976: a `DecodeErrorKind` interpolates as its variant's name.
            Some(ty) if decode_kind::decode_error_kind_ty(ctx) == Some(ty) => {}
            Some(other) => ctx.errors.push(
                CompileError::new(
                    "bynk.types.interpolation_non_scalar",
                    hole.span,
                    format!("type `{}` has no string form here", other.display(tys)),
                )
                .with_note(interpolation_non_scalar_note(other, tys)),
            ),
            // The hole already produced its own error — don't pile on.
            None => {}
        }
    }
    Some(tys.intern(Ty::Base(BaseType::String)))
}

pub(crate) fn type_of(expr: &Expr, expected: Option<TyId>, ctx: &mut Ctx) -> Option<TyId> {
    let tys = ctx.tys;
    let admitted = ctx.admitted_literals.get(&expr.id).copied();
    let ty = match &expr.kind {
        // #2039: a literal a cross-context argument already admitted to the
        // callee's refined type at its position.
        _ if admitted.is_some() => admitted,
        // v0.9.4: a literal in a refined-expected position takes the refined
        // type (validated now); otherwise it keeps its base type.
        // v0.20a: a lambda. With an expected function type, params type
        // contextually and the body checks against the expected return; in an
        // unconstrained position, every param must be annotated and
        // effectfulness is inferred bottom-up by a syntactic pre-scan.
        ExprKind::Lambda(lambda) => check_lambda(lambda, expected, ctx),
        ExprKind::IntLit { .. } => {
            admit_refined_literal(expr, expected, ctx).or(Some(tys.intern(Ty::Base(BaseType::Int))))
        }
        ExprKind::FloatLit { .. } => admit_refined_literal(expr, expected, ctx)
            .or(Some(tys.intern(Ty::Base(BaseType::Float)))),
        // #2622: a `Decimal` literal, admitted into a refined `Decimal` type
        // like any other literal.
        ExprKind::DecimalLit { .. } => admit_refined_literal(expr, expected, ctx)
            .or(Some(tys.intern(Ty::Base(BaseType::Decimal)))),
        // v0.86 (ADR 0112): a `Duration` literal takes the base `Duration`;
        // #3948: in a refined-`Duration` position it is admitted like any
        // other literal, checked against the predicates now.
        ExprKind::DurationLit { .. } => admit_refined_literal(expr, expected, ctx)
            .or(Some(tys.intern(Ty::Base(BaseType::Duration)))),
        ExprKind::StrLit(..) => admit_refined_literal(expr, expected, ctx)
            .or(Some(tys.intern(Ty::Base(BaseType::String)))),
        // An interpolated string (v0.43, ADR 0075). Each hole must type to a
        // base scalar (String/Int/Float/Bool) or a *refinement* of one — those
        // have a well-defined display form (Int/Float via the ADR 0074
        // `toString` contract, Bool as `true`/`false`; a refined value widens
        // to its base, e.g. `Subject` displays as its `String`). Records,
        // sums, opaque types (whose base is deliberately hidden — `.raw` it
        // first), and other types are rejected, foreclosing JS's
        // `[object Object]` footgun. The result is always a `String`.
        ExprKind::InterpStr(parts) => check_interp_str(parts, ctx),
        // Typed HTML (#3927, slice 3): each hole is judged by the context the markup puts it in.
        ExprKind::HtmlLit(parts) => fragments::check_html_literal(expr, parts, ctx),
        // The sql-prefix track, slice 1: parsed, gated and refused; it has no meaning yet.
        ExprKind::SqlLit(parts) => sql_literal::check_sql_literal(expr, parts, ctx),
        ExprKind::BoolLit(_) => Some(tys.intern(Ty::Base(BaseType::Bool))),
        // v0.20b: a list literal. Elements check against the expected
        // element type when one is supplied (so refined literals admit,
        // v0.9.4); an empty `[]` has no inferable element type without one.
        ExprKind::ListLit(elems, ..) => {
            let expected_elem = expected.and_then(|t| peel_to_list(t, tys));
            if elems.is_empty() {
                match expected_elem {
                    Some(t) => Some(tys.intern(Ty::List(t))),
                    None => {
                        ctx.errors.push(
                            CompileError::new(
                                "bynk.types.uninferable_element_type",
                                expr.span,
                                "an empty `[]` has no inferable element type",
                            )
                            .with_note(
                                "annotate the binding (`let xs: List[T] = []`) or use the empty list where a `List[T]` is expected",
                            ),
                        );
                        None
                    }
                }
            } else {
                // An expected element type still mentioning a flexible
                // variable of an enclosing generic call (`size([1, 2])` against
                // `List[T]`) carries nothing yet: type the elements bottom-up
                // and let the call unify `T` from the result.
                let flexible =
                    expected_elem.is_some_and(|t| contains_flexible_var(t, &ctx.type_vars, tys));
                let mut elem_ty: Option<TyId> = expected_elem.filter(|_| !flexible);
                // Elements that only take their type from context (`None`,
                // `[]`, ...) wait for a sibling to supply it (`[None, Some(1)]`).
                let mut deferred: Vec<&Expr> = Vec::new();
                for e in elems {
                    if flexible && elem_ty.is_none() && needs_expected_type(e) {
                        deferred.push(e);
                        continue;
                    }
                    let Some(t) = type_of(e, elem_ty, ctx) else {
                        continue;
                    };
                    match &elem_ty {
                        Some(et) => {
                            if !compatible(t, *et, tys) {
                                ctx.errors.push(CompileError::new(
                                    "bynk.types.list_element_mismatch",
                                    e.span,
                                    format!(
                                        "list element has type `{}`, but the list's element type is `{}`",
                                        t.display(tys),
                                        et.display(tys)
                                    ),
                                ));
                            }
                        }
                        None => elem_ty = Some(t),
                    }
                }
                for e in deferred {
                    // No sibling supplied a type: the first deferred element
                    // falls back to the flexible expected one, which the call
                    // then unifies (or reports as uninferable).
                    let want = elem_ty.or(expected_elem);
                    let Some(t) = type_of(e, want, ctx) else {
                        continue;
                    };
                    match elem_ty {
                        Some(et) => {
                            // A sibling still mentioning a flexible variable
                            // (`Result[Int, E]`) is merged rather than
                            // compared by name; the call unifies the result.
                            match merge_open(et, t, &ctx.type_vars, tys) {
                                Some(m) => elem_ty = Some(m),
                                None => ctx.errors.push(CompileError::new(
                                    "bynk.types.list_element_mismatch",
                                    e.span,
                                    format!(
                                        "list element has type `{}`, but the list's element type is `{}`",
                                        t.display(tys),
                                        et.display(tys)
                                    ),
                                )),
                            }
                        }
                        None => elem_ty = Some(t),
                    }
                }
                elem_ty.map(|t| tys.intern(Ty::List(t)))
            }
        }
        ExprKind::Ident(id) => {
            // v0.94 (ADR 0120): a bare `store Map` ident used as a **value** — not
            // a method receiver, which the `MethodCall` arm dispatches — is a lazy
            // `Query[V]` over the whole map (e.g. the `other` side of a join). It
            // is not in the value scope, so it never shadows a local.
            if ctx.lookup(id.name.as_str()).is_none()
                && let Some(StoreField::Map(_, v)) = ctx.store_field_use(id)
            {
                Some(tys.intern(Ty::Query(v)))
            }
            // v0.9: a bare ident may name an HttpResult variant. Resolve to
            // HttpResult only when (a) the surrounding type implies it, or
            // (b) no user sum-type variant of the same name exists. This
            // keeps `NotFound` resolving to a user `StockError` variant
            // when the caller expects a domain Result.
            else if ctx.lookup(id.name.as_str()).is_none()
                && let Some(v) = http_variant(&id.name)
            {
                let user_owns = user_sum_owns_variant(ctx, &id.name);
                if http_variant_applies(user_owns, expected, ctx) {
                    // P6.21/P6.23 (review of #1244/#1247): `Callee::Intrinsic`
                    // recorded here — a namespace-qualified built-in-sum
                    // variant reference, the shape P6.1's Decision C had
                    // excluded from bare-global resolution until a sink like
                    // this existed for it.
                    ctx.callees
                        .insert(expr.id, Callee::intrinsic(StaticOp::HttpResult(v)));
                    check_http_variant(id.span, v, &[], expected, ctx)
                } else {
                    check_ident_at(expr.id, id, expected, ctx)
                }
            } else if ctx.lookup(id.name.as_str()).is_none()
                && let Some(qv) = queue_variant(&id.name)
                && (expected.is_some_and(|t| peel_to_queue_result(t, tys))
                    || peel_to_queue_result(ctx.return_ty, tys))
            {
                // v0.44: a bare QueueResult variant (`Ack`) in a queue handler.
                ctx.callees
                    .insert(expr.id, Callee::intrinsic(StaticOp::QueueResult(qv)));
                check_queue_variant(id.span, qv, &[], ctx)
            } else {
                check_ident_at(expr.id, id, expected, ctx)
            }
        }
        ExprKind::Paren(inner) => type_of(inner, expected, ctx),
        ExprKind::Call {
            name,
            type_args,
            args,
            bindings,
            ..
        } => {
            let bindings = bindings.as_deref().unwrap_or_default();
            // v0.9: HttpResult variant call. Prefer HttpResult when the
            // surrounding type implies it; otherwise defer to fn/user-variant
            // resolution and only fall back to HttpResult when nothing else
            // owns the name.
            //
            // `http_variant`/`queue_variant` are cheap keyword lookups; gate
            // the expensive context peel and — above all — the O(types×variants)
            // scan for user sum-variant owners behind them. The common case is
            // an ordinary function call whose name is neither keyword, so it
            // must not pay for either. The owner scan is further deferred behind
            // `http_variant_applies`, since ownership only matters when the surrounding
            // type does not already imply HttpResult.
            if let Some(v) = http_variant(&name.name) {
                let owned_elsewhere = ctx.input.fns.contains_key(&name.name)
                    || user_sum_owns_variant(ctx, &name.name);
                if http_variant_applies(owned_elsewhere, expected, ctx) {
                    ctx.callees
                        .insert(expr.id, Callee::intrinsic(StaticOp::HttpResult(v)));
                    check_http_variant(expr.span, v, args, expected, ctx)
                } else {
                    // Falling straight to `check_call` (rather than the
                    // `queue_variant` else-if below) relies on the http and
                    // queue variant keyword sets being disjoint, so an http
                    // name could never have taken the queue branch anyway.
                    check_call(
                        name, type_args, args, bindings, expr.span, expected, expr.id, ctx,
                    )
                }
            } else if let Some(qv) = queue_variant(&name.name)
                && (expected.is_some_and(|t| peel_to_queue_result(t, tys))
                    || peel_to_queue_result(ctx.return_ty, tys))
            {
                // v0.44: a QueueResult variant call (`Retry(reason)`).
                ctx.callees
                    .insert(expr.id, Callee::intrinsic(StaticOp::QueueResult(qv)));
                check_queue_variant(expr.span, qv, args, ctx)
            } else {
                check_call(
                    name, type_args, args, bindings, expr.span, expected, expr.id, ctx,
                )
            }
        }
        ExprKind::UnaryOp(op, inner) => check_unary(*op, inner, expr.span, ctx),
        ExprKind::BinOp(op, lhs, rhs) => int_products::check(expr, *op, lhs, rhs, ctx),
        ExprKind::Block(b) => type_of_block(b, expected, ctx),
        ExprKind::If {
            cond,
            then_block,
            else_block,
        } => check_if(cond, then_block, else_block, expr.span, expected, ctx),
        ExprKind::Ok(inner) => check_ok(inner, expr.span, expected, ctx),
        ExprKind::Err(inner) => check_err(inner, expr.span, expected, ctx),
        ExprKind::Some(inner) => check_some(inner, expr.span, expected, ctx),
        ExprKind::None => check_none(expr.span, expected, ctx),
        ExprKind::Question(inner) => check_question(inner, expr.span, ctx),
        ExprKind::RecordConstruction {
            type_name, fields, ..
        } => {
            let ty = check_record_construction(type_name, fields, expected, expr.span, ctx)?;
            // P4c (#2628): a `SqlStatement`'s `sql` is a literal.
            d1::check_statement_fields(ty, fields, ctx);
            Some(ty)
        }
        // #5733: `self.timers` is a word of the scheduling form, not a value.
        ExprKind::FieldAccess { .. } if timers::check_timers_field(expr, ctx) => None,
        ExprKind::FieldAccess { receiver, field } if is_run_id(receiver, field, ctx) => {
            // #2138 (track §3.7): `run.id`, the test run's identity, in a test
            // body where nothing else is named `run`.
            ctx.callees.insert(
                expr.id,
                Callee::intrinsic(StaticOp::TestRun(TestRunStatic::Id)),
            );
            Some(tys.intern(Ty::Base(BaseType::String)))
        }
        ExprKind::FieldAccess { receiver, field } => {
            // #2622: `RoundingMode.X` names a mode only as the mode argument of
            // a `Decimal` `round`/`div`; anywhere else it has no value.
            if let ExprKind::Ident(id) = &receiver.kind
                && id.name == "RoundingMode"
                && ctx.lookup(id.name.as_str()).is_none()
                && !ctx.input.types.contains_key(id.name.as_str())
            {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.types.rounding_mode_position",
                        expr.span,
                        format!(
                            "`RoundingMode.{}` names a mode only as the mode argument of a `Decimal`'s `round` or `div`",
                            field.name
                        ),
                    )
                    .with_note("write the mode where the rounding happens: `price.round(2, RoundingMode.HalfEven)`"),
                );
                return None;
            }
            // #2341 (L4): `ErrorStatus.X` is a `RawError` status, read
            // syntactically at that argument; anywhere else it has no value.
            if let ExprKind::Ident(id) = &receiver.kind
                && id.name == "ErrorStatus"
                && ctx.lookup(id.name.as_str()).is_none()
                && !ctx.input.types.contains_key(id.name.as_str())
            {
                ctx.errors.push(
                    CompileError::new(
                        "bynk.http.error_status_position",
                        expr.span,
                        format!(
                            "`ErrorStatus.{}` names a status only as `RawError`'s first argument",
                            field.name
                        ),
                    )
                    .with_note("write the status where the response is built: `RawError(ErrorStatus.Forbidden, body, contentType)`; a helper can build the body"),
                );
                return None;
            }
            // v0.9: `HttpResult.Variant` qualified nullary variant access.
            if let ExprKind::Ident(id) = &receiver.kind
                && ctx.lookup(id.name.as_str()).is_none()
                && id.name == HTTP_RESULT
            {
                if let Some(v) = http_variant(&field.name) {
                    if !matches!(v.payload, HttpVariantPayload::None) {
                        ctx.errors.push(CompileError::new(
                            "bynk.types.variant_missing_payload",
                            field.span,
                            format!(
                                "`HttpResult.{}` has a payload — call it with an argument",
                                v.name
                            ),
                        ));
                        return None;
                    }
                    ctx.callees
                        .insert(expr.id, Callee::intrinsic(StaticOp::HttpResult(v)));
                    check_http_variant(field.span, v, &[], expected, ctx)
                } else {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.unknown_static_member",
                        field.span,
                        format!("`HttpResult` has no variant named `{}`", field.name),
                    ));
                    None
                }
            } else {
                check_field_access(receiver, field, expected, ctx)
            }
        }
        ExprKind::MethodCall {
            receiver,
            method,
            type_args,
            args,
            ..
        } => {
            // #4034: `<field>.size()` in an invariant or transition reads the
            // staged count, a plain `Int`.
            if let Some(int) = predicate_collection_size(receiver, method, args, ctx) {
                return Some(int);
            }
            // `<field>.<op>(…)` on a `store` field — effectful storage
            // operations, dispatched by receiver provenance (a bare ident
            // naming a store field). Finding #36: one lookup into the unified
            // `store_fields` map, then dispatch by kind, instead of five
            // sequential per-kind lookups.
            //
            // A local that shares a store field's name hides it. A `Cell` field
            // is itself bound into scope by `self_scope` (v0.81: "each `Cell`
            // store field is a bare local of its element type") so a bare read
            // derefs it, so `ctx.lookup` finds it and `reads_cell` tells the two
            // apart (#5744); every other kind is in no scope.
            if let ExprKind::Ident(id) = &receiver.kind
                && let Some(field) = ctx.store_field_use(id)
                && match field {
                    StoreField::Cell(_) => ctx.reads_cell(&id.name),
                    _ => ctx.lookup(id.name.as_str()).is_none(),
                }
            {
                match field {
                    // v0.82 (ADR 0110): `<map>.<op>(…)` on a `store Map[K, V]`
                    // field — effectful storage-map operations.
                    StoreField::Map(k, v) => {
                        // v0.91 (ADR 0115): a query builder/terminal lifts the
                        // store map into a lazy `Query[V]` over its values; an
                        // entry op (`put`/`get`/…) stays the effectful map
                        // operation.
                        if is_query_op(&method.name) {
                            // v0.107 (slice 4): record the receiver's lifted
                            // `Query[V]` type (otherwise unrecorded — the
                            // dispatch keys off the store field, not a typed
                            // receiver). This is the receiver's true type for
                            // any query op; its load-bearing use is the
                            // linearity pass, which now sees a held-bearing
                            // collection and lends the closure parameter of
                            // `forEach`/`parTraverse` as borrowed —
                            // otherwise `ty_of(receiver)` is `None` and the
                            // no-consume-in-a-broadcast rule is silently
                            // unenforced.
                            ctx.expr_types.insert(
                                receiver.id,
                                TypedExpr {
                                    span: receiver.span,
                                    ty: tys.intern(Ty::Query(v)),
                                },
                            );
                            let result = check_query_kernel_method(
                                method,
                                QueryOp::from_name(&method.name),
                                args,
                                v,
                                Some(receiver),
                                expr.span,
                                ctx,
                            );
                            par::reject_store_write_in_closure(method, args, ctx);
                            // P6.2 (#1143, R6.12): role is read back from
                            // this call's own resolved type where possible —
                            // `is_query_op` above only decides "lift or
                            // not", never "builder or terminal" (`query_role`
                            // itself, not this call site).
                            let role = query_role(result, &method.name, tys);
                            if let Some(op) = QueryOp::from_name(&method.name) {
                                ctx.callees.insert(
                                    expr.id,
                                    Callee::Query {
                                        field: id.name.clone(),
                                        op: StoreQueryOp::Query(op),
                                        role,
                                    },
                                );
                            }
                            result
                        } else {
                            if let Some(op) = MapStoreOp::from_name(&method.name) {
                                ctx.callees.insert(
                                    expr.id,
                                    Callee::Store {
                                        field: id.name.clone(),
                                        op: StoreEntryOp::Map(op),
                                    },
                                );
                            }
                            check_store_map_op(method, args, k, v, expr.span, ctx)
                        }
                    }
                    // v0.83: `<set>.<op>(…)` on a `store Set[T]` field —
                    // effectful storage-set ops.
                    StoreField::Set(t) => {
                        if let Some(op) = SetStoreOp::from_name(&method.name) {
                            ctx.callees.insert(
                                expr.id,
                                Callee::Store {
                                    field: id.name.clone(),
                                    op: StoreEntryOp::Set(op),
                                },
                            );
                        }
                        check_store_set_op(method, args, t, expr.span, ctx)
                    }
                    // v0.87 (ADR 0113): `<cache>.<op>(…)` on a `store
                    // Cache[K, V]` field — the storage-map ops plus a `given
                    // Clock` requirement (eviction).
                    StoreField::Cache(k, v, _ttl) => {
                        if let Some(op) = MapStoreOp::from_name(&method.name) {
                            ctx.callees.insert(
                                expr.id,
                                Callee::Store {
                                    field: id.name.clone(),
                                    op: StoreEntryOp::Cache(op),
                                },
                            );
                        }
                        check_store_cache_op(method, args, k, v, expr.span, ctx)
                    }
                    // v0.95 (ADR 0121): `<log>.<op>(…)` on a `store Log[T]`
                    // field — `append` is the effectful non-idempotent write
                    // (`given Clock`); the time-window roots and general
                    // builders lift the log into a lazy `Query[T]` over its
                    // entry values. Unlike `Map`, the store-vs-query split
                    // lives *inside* `check_store_log_op` itself (the
                    // window-root vocabulary `since`/`before`/`between`/
                    // `recent`/`reversed` plus its own `is_query_op`
                    // fallthrough, `calls.rs:1879-1913`) — mirrored here by
                    // name so `Callee::Query` is recorded only for the same
                    // vocabulary `check_store_log_op` itself treats as a
                    // query op, not for every non-`append` name (an unknown
                    // op — `check_store_log_op`'s own `other =>` arm reports
                    // `bynk.store.unknown_op` — gets neither `Callee`, since
                    // dispatch's own conclusion is that it is not a valid
                    // call at all).
                    StoreField::Log(t) => match method.name.as_str() {
                        "append" => {
                            ctx.callees.insert(
                                expr.id,
                                Callee::Store {
                                    field: id.name.clone(),
                                    op: StoreEntryOp::Log(LogStoreOp::Append),
                                },
                            );
                            check_store_log_op(method, args, t, expr.span, ctx)
                        }
                        name if matches!(
                            name,
                            "since" | "before" | "between" | "recent" | "reversed"
                        ) || is_query_op(name) =>
                        {
                            let result = check_store_log_op(method, args, t, expr.span, ctx);
                            let role = query_role(result, &method.name, tys);
                            let op = LogWindowOp::from_name(&method.name)
                                .map(StoreQueryOp::LogWindow)
                                .or_else(|| {
                                    QueryOp::from_name(&method.name).map(StoreQueryOp::Query)
                                });
                            if let Some(op) = op {
                                ctx.callees.insert(
                                    expr.id,
                                    Callee::Query {
                                        field: id.name.clone(),
                                        op,
                                        role,
                                    },
                                );
                            }
                            result
                        }
                        _ => check_store_log_op(method, args, t, expr.span, ctx),
                    },
                    // v0.98 (ADR 0125): `<cell>.update(f)` on a `store
                    // Cell[T]` field — the one method-shaped cell op (read is
                    // the bare name, write is `:=`).
                    StoreField::Cell(t) => {
                        if let Some(op) = CellStoreOp::from_name(&method.name) {
                            ctx.callees.insert(
                                expr.id,
                                Callee::Store {
                                    field: id.name.clone(),
                                    op: StoreEntryOp::Cell(op),
                                },
                            );
                        }
                        check_store_cell_op(method, args, t, expr.span, ctx)
                    }
                }
            }
            // v0.9: `HttpResult.Variant(args)` — explicit HttpResult construction.
            else if let ExprKind::Ident(id) = &receiver.kind
                && ctx.lookup(id.name.as_str()).is_none()
                && id.name == HTTP_RESULT
            {
                if let Some(v) = http_variant(&method.name) {
                    ctx.callees
                        .insert(expr.id, Callee::intrinsic(StaticOp::HttpResult(v)));
                    check_http_variant(expr.span, v, args, expected, ctx)
                } else {
                    ctx.errors.push(CompileError::new(
                        "bynk.types.unknown_static_member",
                        method.span,
                        format!("`HttpResult` has no variant named `{}`", method.name),
                    ));
                    None
                }
            } else {
                check_method_call(
                    receiver, method, type_args, args, expr.span, expected, expr.id, ctx,
                )
            }
        }
        ExprKind::Match { discriminant, arms } => {
            check_match(discriminant, arms, expr.span, expected, ctx)
        }
        ExprKind::Is { value, pattern } => check_is(value, pattern, expr.span, ctx),
        ExprKind::UnitLit => Some(tys.intern(Ty::Unit)),
        ExprKind::EffectPure(inner) => {
            let expected_inner = match expected.map(|e| tys.get(e)).as_deref() {
                Some(Ty::Effect(t)) => Some(*t),
                _ => None,
            };
            let inner_ty = type_of(inner, expected_inner, ctx)?;
            nested_effect::pure(inner_ty, inner.span, ctx)
        }
        // #5191: an anonymous record has no type of its own; a typed `seed` checks it against the lock's
        // structural type before this is asked, so reaching here means it stands where none applies.
        ExprKind::AnonRecord { fields, .. } => {
            ctx.errors.push(
                CompileError::new(
                    "bynk.test.seed_needs_lock",
                    expr.span,
                    "an anonymous record has no type here: it is written where a typed `seed` checks it against the lock's structural type",
                )
                .with_note("this build read no lock, so the value cannot be checked"),
            );
            for f in fields {
                if let Some(v) = &f.value {
                    let _ = type_of(v, None, ctx);
                }
            }
            None
        }
        ExprKind::RecordSpread {
            type_name,
            base,
            overrides,
            ..
        } => {
            let ty = check_record_spread(
                type_name.as_ref(),
                base,
                overrides,
                expr.span,
                expected,
                ctx,
            )?;
            d1::check_statement_fields(ty, overrides, ctx);
            Some(ty)
        }
        ExprKind::Expect(inner) => check_expect(inner, expr.span, ctx),
        ExprKind::Val { type_ref, args, .. } => check_val(type_ref, args, expr.span, ctx),
        ExprKind::Observation(o) => check_observation(o, expr.span, ctx),
        ExprKind::Faults(f) => check_faults(f, expr.span, ctx),
        ExprKind::Trace { cap, op } => check_trace(cap, op, expr.span, ctx),
        // Slice C: a `Wire(<String>)` reached through the ordinary expression
        // checker is *misplaced* — a valid `Wire` is intercepted by the service-
        // address argument checker (`check_address_args`), which validates the
        // inner and the `system` tier. Anywhere else it is an error. The inner is
        // still typed so a mistake inside it is reported too.
        ExprKind::Wire(inner) => {
            let _ = type_of(inner, Some(tys.intern(Ty::Base(BaseType::String))), ctx);
            ctx.errors.push(
                CompileError::new(
                    "bynk.test.wire_needs_system",
                    expr.span,
                    "`Wire(...)` may only be passed as an argument to a service address in a `system`-tier case",
                )
                .with_note(
                    "`Wire` hands raw, pre-validation input to the boundary; there is no wire to be raw about at `unit`, and it is meaningless outside a service address",
                ),
            );
            None
        }
    };
    record_expr_type(expr, ty, ctx);
    ty
}

/// Records `ty` as `expr`'s type, then checks what a call passes (#5400).
fn record_expr_type(expr: &Expr, ty: Option<TyId>, ctx: &mut Ctx) {
    // T3.3b (R4.3, R2.5, R4.9): `expr_types` is total for every expression
    // `type_of` is called on — a `None` result (whether from a diagnosed
    // failure or a deliberate, undiagnosed non-type such as an untyped
    // test-body binding) records `Ty::Error` rather than leaving the span
    // unrecorded. This changes only what gets *written*; every caller of
    // `type_of` still sees its actual `Option<TyId>` return value and every
    // existing `?`/`.or(...)` control-flow site is unaffected — `Ty::Error`
    // only becomes observable to an external reader of `expr_types` (the
    // emitter, the LSP), never to internal checker logic.
    ctx.expr_types.insert(
        expr.id,
        TypedExpr {
            span: expr.span,
            ty: ty.unwrap_or_else(|| ctx.tys.intern(Ty::Error)),
        },
    );
    // #5400: a call is checked for what it passes once its arguments' types are recorded.
    tcp_calls::refuse_opaque_args(expr, ctx);
}

/// Whether a user sum type declared in this unit has a variant `name`.
fn user_sum_owns_variant(ctx: &Ctx, name: &str) -> bool {
    ctx.input.types.values().any(|t| {
        matches!(&t.body, TypeBody::Sum(s) if s.variants.iter().any(|var| var.name.name == name))
    })
}

/// #3631: whether a bare name or call that is spelled like an `HttpResult`
/// variant (`Found`, `Gone`, `Ok`, ...) is that variant rather than something
/// the user declared under the same name (a sum variant or a `fn`).
///
/// An expected type that is `HttpResult` settles it. A name nothing else owns
/// is the `HttpResult` variant. A name the user owns goes to the user whenever
/// the context supplies a concrete expected type that is not `HttpResult`
/// (`Ok(Found(item))` in a handler returning `HttpResult[Outcome]` expects an
/// `Outcome`), and only with no informative expected type (none at all, an error type, or
/// a type variable still being inferred, as for `id(Found("/x"))`) does the
/// enclosing handler's `HttpResult` return type tip it back to the variant. Reading the
/// return type alone, as this once did, claimed every user variant sharing an
/// `HttpResult` variant's name for HTTP, whatever type the context asked for.
fn http_variant_applies(owned_by_user: bool, expected: Option<TyId>, ctx: &Ctx) -> bool {
    let tys = ctx.tys;
    // An unsolved variable (`id(Found("/x"))`: the argument's `T` is still being
    // inferred) or an error type says nothing about what the value is, so it is
    // no more informative than no expected type.
    let informative = |t: TyId| {
        !matches!(&*tys.get(t), Ty::Error) && !contains_flexible_var(t, &ctx.type_vars, tys)
    };
    match expected {
        Some(t) if peel_to_http_result(t, tys).is_some() => true,
        Some(t) if informative(t) => !owned_by_user,
        _ => !owned_by_user || peel_to_http_result(ctx.return_ty, tys).is_some(),
    }
}

/// A plain `let`'s value is not an unbound effect (#5309: and a recovered bare `if` or `match` that is
/// one is told the fix that compiles).
fn check_unbound_let_value(l: &LetStmt, ctx: &mut Ctx) {
    check_unbound_effects(&l.value, false, ctx);
    refine_recovered_bare_effect(l, ctx);
}

/// #5309: a bare `if` or `match` statement is recovered by the parser as `let _ = <expr>`, a binder with
/// no width at the start of the value, and the parser offers `let _ =` for it: it cannot see types. When
/// the value is an `Effect`, `check_unbound_effects` has just reported it, and the checker knows what
/// fix compiles: `do ` runs an `Effect[T]` for its effect, and an `Effect[Result[..]]` is run with
/// `let _ <- `, since `do` refuses to drop an `Err` (offered, not applied by `--fix`: it discards the
/// `Result`). That suggestion is attached to the `unbound_effect`
/// error; the diagnostic sink then drops the parser's guess, so the one fix on offer is the one that
/// compiles.
fn refine_recovered_bare_effect(l: &LetStmt, ctx: &mut Ctx) {
    let recovered = l.name.name == "_"
        && l.name.span.start == l.name.span.end
        && l.name.span.start == l.value.span.start;
    if !recovered {
        return;
    }
    let tys = ctx.tys;
    let Some(ty) = ctx.expr_types.get(&l.value.id).map(|t| t.ty) else {
        return;
    };
    let Ty::Effect(inner) = &*tys.get(ty) else {
        return;
    };
    let drops_a_result = matches!(*tys.get(*inner), Ty::Result(..));
    let Some(error) = ctx
        .errors
        .last_mut()
        .filter(|e| e.category == "bynk.effect.unbound_effect" && e.span == l.value.span)
    else {
        return;
    };
    // `do` on a plain `Effect[T]` is safe to apply mechanically. `let _ <-` on an `Effect[Result]` throws
    // the `Result` away, so any `Err` is lost: that is the choice `do_discards_result` leaves to the
    // author, so it is offered by the editor (`MaybeIncorrect`) and left alone by `check --fix`.
    let (message, edit, applicability) = if drops_a_result {
        (
            "run the effect and discard its `Result` with `let _ <-` (any `Err` is dropped)",
            "let _ <- ",
            bynk_syntax::error::Applicability::MaybeIncorrect,
        )
    } else {
        (
            "run the effect with `do`",
            "do ",
            bynk_syntax::error::Applicability::MachineApplicable,
        )
    };
    let at =
        bynk_syntax::span::Span::new_in(l.value.span.file, l.value.span.start, l.value.span.start);
    error.suggestions.push(bynk_syntax::error::Suggestion {
        message: message.to_string(),
        edits: vec![(at, edit.to_string())],
        applicability,
    });
}

/// #1658 (runtime-semantics track S9): an `Effect[T]` value in an effectful
/// body must be bound (`<-`), sequenced (`do`), returned (the block's tail),
/// or handed to something that takes an `Effect`. The emitter translates an
/// effectful call to an eager `Promise`, so a call that is *built* but not
/// bound still runs, unawaited, racing everything after it: `let e =
/// Counter("k").bump()` performed the write with no diagnostic. This flags the
/// value positions where an `Effect` can only be built and abandoned:
/// - the right-hand side of a plain `let` (`allowed == false` at the root),
///   including `let _ = …`;
/// - a list literal's element. No API takes a `List[Effect[T]]`, and a list's
///   element type is inferred from its elements, so it cannot vouch for them;
/// - the payload of `Some`/`Ok`/`Err`, a sum-variant constructor, or a record
///   field.
///
/// It does not descend into call arguments, receivers, lambdas or nested
/// blocks: an argument is the higher-order use the language keeps (its
/// parameter decides), and nested blocks are checked as blocks. Pure bodies
/// are untouched: effectful calls are already rejected there.
fn check_unbound_effects(e: &Expr, allowed: bool, ctx: &mut Ctx) {
    if !ctx.effectful {
        return;
    }
    let tys = ctx.tys;
    let ty_of = |e: &Expr, ctx: &Ctx| ctx.expr_types.get(&e.id).map(|t| t.ty);
    let is_effect = |t: Option<TyId>| t.is_some_and(|t| matches!(&*tys.get(t), Ty::Effect(_)));
    if !allowed && is_effect(ty_of(e, ctx)) {
        ctx.errors.push(
            CompileError::new(
                "bynk.effect.unbound_effect",
                e.span,
                "this `Effect` is started here and never awaited — it runs eagerly, out of order with everything after it",
            )
            .with_note(
                "bind its result with `let x <- …`, run it for its effect with `do …`, or return it as the body's value",
            ),
        );
        return;
    }
    match &e.kind {
        ExprKind::Paren(inner) => check_unbound_effects(inner, allowed, ctx),
        ExprKind::Some(x) | ExprKind::Ok(x) | ExprKind::Err(x) => {
            check_unbound_effects(x, false, ctx);
        }
        ExprKind::ListLit(args, ..) => {
            for a in args {
                check_unbound_effects(a, false, ctx);
            }
        }
        // A variant constructor in every spelling: `Loaded(x)` is a `Call`;
        // the qualified `ApiResult.Loaded(x)` parses as a `MethodCall` on the
        // type name. Both resolve to `Callee::Ctor` on their own expression
        // (review of #1694).
        ExprKind::Call { args, .. } | ExprKind::MethodCall { args, .. }
            if matches!(ctx.callees.get(&e.id), Some(Callee::Ctor { .. })) =>
        {
            for a in args {
                check_unbound_effects(a, false, ctx);
            }
        }
        ExprKind::RecordConstruction { fields, .. }
        | ExprKind::AnonRecord { fields, .. }
        | ExprKind::RecordSpread {
            overrides: fields, ..
        } => {
            for f in fields {
                if let Some(v) = &f.value {
                    check_unbound_effects(v, false, ctx);
                }
            }
        }
        _ => {}
    }
}

// ==== Peel helpers (unwrap Effect / Result / Option / List / Map) ====

/// Peel one optional `Effect[_]` wrapper to expose an underlying `HttpResult[T]`.
pub(crate) fn peel_to_http_result(ty: TyId, tys: &Types) -> Option<TyId> {
    match &*tys.get(ty) {
        Ty::HttpResult(inner, _) => Some(*inner),
        Ty::Effect(inner) => peel_to_http_result(*inner, tys),
        _ => None,
    }
}

/// #4394: the streaming element an `HttpResult[T, E]` (under an optional `Effect[_]`) names, if it names one.
pub(crate) fn peel_to_http_result_element(ty: TyId, tys: &Types) -> Option<TyId> {
    match &*tys.get(ty) {
        Ty::HttpResult(_, element) => *element,
        Ty::Effect(inner) => peel_to_http_result_element(*inner, tys),
        _ => None,
    }
}

/// v0.44: peel an optional `Effect[_]` to detect an underlying `QueueResult`.
fn peel_to_queue_result(ty: TyId, tys: &Types) -> bool {
    match &*tys.get(ty) {
        Ty::QueueResult => true,
        Ty::Effect(inner) => peel_to_queue_result(*inner, tys),
        _ => false,
    }
}

fn surrounding_result(
    expected: Option<TyId>,
    return_ty: TyId,
    tys: &Types,
) -> Option<(TyId, TyId)> {
    if let Some(t) = expected
        && let Some(pair) = peel_to_result(t, tys)
    {
        return Some(pair);
    }
    peel_to_result(return_ty, tys)
}

/// Peel one optional `Effect[_]` wrapper to expose an underlying `Result[T, E]`.
/// Used by `Ok` / `Err` checking in v0.7.1 so that bare constructors in
/// `Effect[Result[T, E]]` tail positions can pick up the surrounding type's
/// parameters via the auto-lift propagation.
fn peel_to_result(ty: TyId, tys: &Types) -> Option<(TyId, TyId)> {
    match &*tys.get(ty) {
        Ty::Result(t, e) => Some((*t, *e)),
        Ty::Effect(inner) => peel_to_result(*inner, tys),
        _ => None,
    }
}

/// Companion to `peel_to_result` for `Option[T]`.
fn peel_to_option(ty: TyId, tys: &Types) -> Option<TyId> {
    match &*tys.get(ty) {
        Ty::Option(t) => Some(*t),
        Ty::Effect(inner) => peel_to_option(*inner, tys),
        _ => None,
    }
}

/// Companion to `peel_to_result` for `List[T]` (v0.20b) — the expected
/// element type of a list literal, looking through `Effect[_]` so tail
/// auto-lift positions still propagate it.
fn peel_to_list(ty: TyId, tys: &Types) -> Option<TyId> {
    match &*tys.get(ty) {
        Ty::List(t) => Some(*t),
        Ty::Effect(inner) => peel_to_list(*inner, tys),
        _ => None,
    }
}

/// K6a (#2596): companion to `peel_to_list` for `Set[T]`.
fn peel_to_set(ty: TyId, tys: &Types) -> Option<TyId> {
    match &*tys.get(ty) {
        Ty::Set(t) => Some(*t),
        Ty::Effect(inner) => peel_to_set(*inner, tys),
        _ => None,
    }
}

/// #4637: companion to `peel_to_list` for `Stream[T]`.
fn peel_to_stream(ty: TyId, tys: &Types) -> Option<TyId> {
    match &*tys.get(ty) {
        Ty::Stream(t) => Some(*t),
        Ty::Effect(inner) => peel_to_stream(*inner, tys),
        _ => None,
    }
}

/// Companion to `peel_to_list` for `Map[K, V]` (v0.20b).
fn peel_to_map(ty: TyId, tys: &Types) -> Option<(TyId, TyId)> {
    match &*tys.get(ty) {
        Ty::Map(k, v) => Some((*k, *v)),
        Ty::Effect(inner) => peel_to_map(*inner, tys),
        _ => None,
    }
}

// ==== Structural compatibility and variant introspection ====

/// A flattened view of a type's variants (name + payload types).
///
/// `pub` since P6.4 (design/tracks/the-ir.md §6, #1157, Decision A):
/// `bynk-emit::ir::lower`'s pattern-lowering needs the exact same uniform
/// view this function already gives the checker — a user sum, `Result`,
/// `Option`, `ActorSum` and `HttpResult` all flattened into one `name` +
/// `payload` shape, with no `Arc<TypeDecl>` required (`Callee::Ctor`'s own
/// identity scheme never fires for `Ok`/`Err`/`Some`/`None`, ADR 0333's
/// `#1145` Decision B). No behaviour change — a reachability change only,
/// the same shape ADR 0333 already gave `Callee`.
pub struct VariantInfo {
    pub name: String,
    pub payload: Vec<(String, TyId)>,
}

/// Project a return type produced in the consumed context's namespace into
/// the caller's namespace by re-resolving named types that exist on both
/// sides. The structural shape stays the same; the brand changes.
pub(crate) fn rebrand_return_type(
    t: TyId,
    caller_types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> TyId {
    let node = tys.get(t);
    match &*node {
        Ty::Named { name, kind, args } => {
            // If the caller's namespace has the same name, prefer the caller's
            // view (it carries the caller's brand at emission time). Otherwise
            // keep the consumed-context name; the caller can hold it opaquely.
            // Applied type arguments (a generic record) are preserved either
            // way — though a generic record is non-boundary, so this path only
            // ever sees the empty-args non-generic case in practice.
            if let Some(decl) = caller_types.get(name) {
                named_ty_with_args(decl, args.clone(), tys)
            } else {
                tys.intern(Ty::Named {
                    name: name.clone(),
                    kind: kind.clone(),
                    args: args.clone(),
                })
            }
        }
        Ty::Result(t, e) => tys.intern(Ty::Result(
            rebrand_return_type(*t, caller_types, tys),
            rebrand_return_type(*e, caller_types, tys),
        )),
        Ty::Option(t) => tys.intern(Ty::Option(rebrand_return_type(*t, caller_types, tys))),
        Ty::Effect(t) => tys.intern(Ty::Effect(rebrand_return_type(*t, caller_types, tys))),
        Ty::HttpResult(t, e) => tys.intern(Ty::HttpResult(
            rebrand_return_type(*t, caller_types, tys),
            e.map(|e| rebrand_return_type(e, caller_types, tys)),
        )),
        Ty::HttpOutcome(t) => {
            tys.intern(Ty::HttpOutcome(rebrand_return_type(*t, caller_types, tys)))
        }
        Ty::List(t) => tys.intern(Ty::List(rebrand_return_type(*t, caller_types, tys))),
        Ty::Set(t) => tys.intern(Ty::Set(rebrand_return_type(*t, caller_types, tys))),
        Ty::Query(t) => tys.intern(Ty::Query(rebrand_return_type(*t, caller_types, tys))),
        Ty::Stream(t) => tys.intern(Ty::Stream(rebrand_return_type(*t, caller_types, tys))),
        Ty::Connection(t) => tys.intern(Ty::Connection(rebrand_return_type(*t, caller_types, tys))),
        Ty::TestConnection(t) => tys.intern(Ty::TestConnection(rebrand_return_type(
            *t,
            caller_types,
            tys,
        ))),
        Ty::Map(k, v) => tys.intern(Ty::Map(
            rebrand_return_type(*k, caller_types, tys),
            rebrand_return_type(*v, caller_types, tys),
        )),
        // R4.3: `Ty::Error` carries no name to rebrand — pass it through.
        Ty::Error
        | Ty::Never
        | Ty::Base(_)
        | Ty::QueueResult
        | Ty::BoundaryRejection
        | Ty::Asset
        | Ty::RequestHeaders
        | Ty::RequestQuery
        | Ty::RequestCookies
        | Ty::TokenClaims
        | Ty::ValidationError
        | Ty::DecodeError
        | Ty::Unit
        | Ty::Actor(_)
        | Ty::ActorSum(_) => t,
        // v0.20a: function types are confined to non-boundary positions
        // (`bynk.types.function_at_boundary`), so a cross-context return can
        // never carry one; Vars never escape call checking.
        Ty::Fn { .. } | Ty::Var(_) => t,
    }
}

/// #2901: the caller's type table with the provider's qualified keys
/// (`lib__Code`, #2087) that the caller names by the declaration's own name
/// added. A provider that has a type of its own named like one it borrows
/// files the borrowed one under a qualified key; a caller holding that same
/// declaration under the bare name takes the value as its own type, as it
/// would a provider's `Code` by name.
///
/// #5757: likewise a first-party adapter's type (`bynk`'s `Cookie`) that the
/// caller names otherwise than the provider's view does
/// ([`first_party_renames`]), whatever the caller holds under that key.
pub(crate) fn rebrand_table(
    caller_types: &HashMap<String, Arc<TypeDecl>>,
    provider_types: &HashMap<String, Arc<TypeDecl>>,
) -> HashMap<String, Arc<TypeDecl>> {
    let mut out = caller_types.clone();
    for (key, decl) in provider_types {
        let bare = crate::symbols::display_type_name(key);
        if bare == key || caller_types.contains_key(key) {
            continue;
        }
        if let Some(own) = caller_types
            .get(bare)
            .filter(|c| Arc::ptr_eq(c, decl) || c.span == decl.span)
        {
            out.insert(key.clone(), own.clone());
        }
    }
    out.extend(first_party_renames(caller_types, provider_types));
    out
}

/// #5757: each type of a first-party adapter that `provider_types` files under
/// a key which is not the caller's name for it, with the caller's declaration.
/// Either side can rename one as it consumes the adapter (`consumes bynk {
/// Cookie as Biscuit }`), and it is one type whatever each calls it. A
/// first-party span carries its unit's own file (`firstparty_file_id`), so the
/// span alone identifies the declaration.
pub(crate) fn first_party_renames(
    caller_types: &HashMap<String, Arc<TypeDecl>>,
    provider_types: &HashMap<String, Arc<TypeDecl>>,
) -> HashMap<String, Arc<TypeDecl>> {
    let held_as = |decl: &TypeDecl| {
        caller_types
            .iter()
            .filter(|(key, own)| **key == own.name.name && own.span == decl.span)
            // The least name, so the answer does not depend on the map's order.
            .min_by_key(|(key, _)| *key)
            .map(|(_, own)| own.clone())
    };
    provider_types
        .iter()
        .filter(|(_, decl)| crate::project_model::firstparty_unit_for(decl.span.file).is_some())
        .filter(|(key, decl)| {
            caller_types
                .get(*key)
                .is_none_or(|own| own.span != decl.span)
        })
        .filter_map(|(key, decl)| Some((key.clone(), held_as(decl)?)))
        .collect()
}

/// #1941: the first type name [`rebrand_return_type`] would swap for the
/// caller's declaration of a different shape. A returned value takes the
/// caller's type of the same name (§6.5), so that swap would type the
/// provider's value as an unrelated type: the caller's `Box` reading fields
/// the provider's `Box` lacks. Names the caller does not bind keep the
/// provider's declaration and need no check.
///
/// `caller_types` is the table the rebrand uses, so this check and the
/// rebrand agree on which names are swapped. `receiving` is the caller's
/// [`projected_types`], which resolves the names the caller's declaration
/// reaches but does not bind (an export's unexported field type).
pub(crate) fn rebrand_conflict(
    t: TyId,
    provider_types: &HashMap<String, Arc<TypeDecl>>,
    caller_types: &HashMap<String, Arc<TypeDecl>>,
    receiving: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<String> {
    let walk = |inner: TyId| rebrand_conflict(inner, provider_types, caller_types, receiving, tys);
    let node = tys.get(t);
    match &*node {
        Ty::Named { name, .. } => {
            let (Some(caller_decl), Some(provider_decl)) =
                (caller_types.get(name), provider_types.get(name))
            else {
                return None;
            };
            if Arc::ptr_eq(caller_decl, provider_decl) {
                return None;
            }
            let rebranded = rebrand_return_type(t, caller_types, tys);
            (!structurally_compatible(t, rebranded, provider_types, receiving, tys))
                .then(|| name.clone())
        }
        Ty::Result(a, b) | Ty::Map(a, b) => walk(*a).or_else(|| walk(*b)),
        Ty::Option(a) | Ty::Effect(a) | Ty::HttpResult(a, _) | Ty::List(a) | Ty::Set(a) => walk(*a),
        // `Query`, `Stream` and `Connection` are non-boundary, so a
        // cross-context return never carries one.
        _ => None,
    }
}

/// Structural compatibility check for values crossing a context boundary
/// (v0.6 §4.3). The two types may be expressed in different namespaces
/// (caller-side / callee-side type tables), so we walk them in parallel
/// against their respective tables.
fn structurally_compatible(
    arg: TyId,
    param: TyId,
    arg_types: &HashMap<String, Arc<TypeDecl>>,
    param_types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> bool {
    structurally_compatible_inner(arg, param, arg_types, param_types, tys, &mut HashSet::new())
}

/// [`projected_types`]' result: the projected table, and the names it leaves
/// out as ambiguous.
pub(crate) type Projection = (HashMap<String, Arc<TypeDecl>>, BTreeSet<String>);

/// #1941: the caller's type table, extended with the types a value from a
/// consumed context can carry here without the caller naming them. A
/// consumed service may return a type its context does not export (§6.5:
/// a value crosses whether or not its type is exported), and the caller's
/// table lacks it, so comparing that value on its way back used to find
/// nothing and reject it against its own declaration.
///
/// A `Ty::Named` keeps only the bare name, not the context it came from. A
/// name the caller does not bind is therefore resolved only when every
/// consumed context that declares it declares a structurally compatible
/// type, so whichever one the value came from compares the same. Otherwise
/// the name is left out, and a value of it is rejected rather than compared
/// against the wrong declaration. The names left out are returned too, for
/// the rejection to explain.
pub(crate) fn projected_types(
    caller_types: &HashMap<String, Arc<TypeDecl>>,
    consumed_types: &HashMap<String, HashMap<String, Arc<TypeDecl>>>,
    tys: &Types,
) -> Projection {
    type Table = HashMap<String, Arc<TypeDecl>>;
    let mut candidates: HashMap<&String, Vec<(&Arc<TypeDecl>, &Table)>> = HashMap::new();
    // Consumed contexts in name order, so when several agree on a name the
    // same declaration is projected on every run.
    let mut tables: Vec<(&String, &Table)> = consumed_types.iter().collect();
    tables.sort_by_key(|(context, _)| *context);
    for (_, table) in tables {
        for (name, decl) in table {
            if !caller_types.contains_key(name) {
                candidates.entry(name).or_default().push((decl, table));
            }
        }
    }
    let mut projected = caller_types.clone();
    let mut ambiguous = BTreeSet::new();
    for (name, decls) in candidates {
        let (first, first_table) = decls[0];
        let agree = decls[1..].iter().all(|&(decl, table)| {
            Arc::ptr_eq(first, decl)
                || (first.type_params.is_empty()
                    && decl.type_params.is_empty()
                    && structural_compare_named(
                        (name, &[]),
                        (name, &[]),
                        first_table,
                        table,
                        tys,
                        &mut HashSet::new(),
                    )
                    && structural_compare_named(
                        (name, &[]),
                        (name, &[]),
                        table,
                        first_table,
                        tys,
                        &mut HashSet::new(),
                    ))
        });
        if agree {
            projected.insert(name.clone(), first.clone());
        } else {
            ambiguous.insert(name.clone());
        }
    }
    (projected, ambiguous)
}

/// #1948: the caller's [`projected_types`], when it consumes a context, for
/// reading a value of a type the caller does not name: a consumed service's
/// unexported return type, or an export's unexported field type. `None` for
/// a unit that consumes nothing, whose own table is all there is. Projecting
/// clones the caller's table, so call it only once that table has missed.
pub(crate) fn consumer_projection(ctx: &Ctx) -> Option<Projection> {
    let consumed = &ctx.input.cross_context.consumed_types;
    (!consumed.is_empty()).then(|| projected_types(&ctx.input.types, consumed, ctx.tys))
}

/// #1948: a type's declaration by name: the caller's own, else the one
/// [`consumer_projection`] resolves. `None` for a name neither binds,
/// including one the projection leaves ambiguous.
pub(crate) fn lookup_type_decl(name: &str, ctx: &Ctx) -> Option<Arc<TypeDecl>> {
    if let Some(decl) = ctx.input.types.get(name) {
        return Some(decl.clone());
    }
    consumer_projection(ctx)?.0.get(name).cloned()
}

/// #1941: a note for a cross-context argument whose type names one of
/// [`projected_types`]' ambiguous names, which no declaration resolves.
pub(crate) fn ambiguous_projection_note(
    t: TyId,
    ambiguous: &BTreeSet<String>,
    tys: &Types,
) -> Option<String> {
    let node = tys.get(t);
    match &*node {
        Ty::Named { name, args, .. } => {
            if ambiguous.contains(name) {
                return Some(format!(
                    "more than one consumed context declares a type `{name}`, with different \
                     shapes, so a value of it cannot be traced to one of them; rename one"
                ));
            }
            args.iter()
                .find_map(|a| ambiguous_projection_note(*a, ambiguous, tys))
        }
        Ty::Result(a, b) | Ty::Map(a, b) => ambiguous_projection_note(*a, ambiguous, tys)
            .or_else(|| ambiguous_projection_note(*b, ambiguous, tys)),
        Ty::Option(a) | Ty::Effect(a) | Ty::HttpResult(a, _) | Ty::List(a) | Ty::Set(a) => {
            ambiguous_projection_note(*a, ambiguous, tys)
        }
        _ => None,
    }
}

fn structurally_compatible_inner(
    arg: TyId,
    param: TyId,
    arg_types: &HashMap<String, Arc<TypeDecl>>,
    param_types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
    visited: &mut HashSet<(String, String)>,
) -> bool {
    let (arg_node, param_node) = (tys.get(arg), tys.get(param));
    match (&*arg_node, &*param_node) {
        // R4.3: as in `compatible` — an already-diagnosed side is compatible
        // with anything, so a cross-context signature check doesn't report
        // the same failure a second time as a signature mismatch.
        (Ty::Error, _) | (_, Ty::Error) => true,
        (Ty::Never, _) => true,
        (Ty::Base(a), Ty::Base(b)) => a == b,
        (Ty::ValidationError, Ty::ValidationError) => true,
        (Ty::DecodeError, Ty::DecodeError) => true,
        (Ty::Unit, Ty::Unit) => true,
        (Ty::Result(t1, e1), Ty::Result(t2, e2)) => {
            structurally_compatible_inner(*t1, *t2, arg_types, param_types, tys, visited)
                && structurally_compatible_inner(*e1, *e2, arg_types, param_types, tys, visited)
        }
        (Ty::Option(a), Ty::Option(b)) => {
            structurally_compatible_inner(*a, *b, arg_types, param_types, tys, visited)
        }
        (Ty::Effect(a), Ty::Effect(b)) => {
            structurally_compatible_inner(*a, *b, arg_types, param_types, tys, visited)
        }
        (Ty::HttpResult(a, ea), Ty::HttpResult(b, eb)) => {
            stream_elements_compatible(*ea, *eb)
                && structurally_compatible_inner(*a, *b, arg_types, param_types, tys, visited)
        }
        (Ty::HttpOutcome(a), Ty::HttpOutcome(b)) => {
            structurally_compatible_inner(*a, *b, arg_types, param_types, tys, visited)
        }
        // The boundary-crossing collections walk their element types like
        // `Result`/`Option` — without these arms an identical `List[Int]`
        // was rejected against itself at a context boundary.
        (Ty::List(a), Ty::List(b)) | (Ty::Set(a), Ty::Set(b)) => {
            structurally_compatible_inner(*a, *b, arg_types, param_types, tys, visited)
        }
        (Ty::Map(k1, v1), Ty::Map(k2, v2)) => {
            structurally_compatible_inner(*k1, *k2, arg_types, param_types, tys, visited)
                && structurally_compatible_inner(*v1, *v2, arg_types, param_types, tys, visited)
        }
        (Ty::QueueResult, Ty::QueueResult) | (Ty::BoundaryRejection, Ty::BoundaryRejection) => true,
        (Ty::Asset, Ty::Asset) => true,
        (Ty::RequestHeaders, Ty::RequestHeaders) => true,
        (Ty::RequestQuery, Ty::RequestQuery) => true,
        (Ty::RequestCookies, Ty::RequestCookies) => true,
        (Ty::TokenClaims, Ty::TokenClaims) => true,
        (
            Ty::Named {
                name: an, args: aa, ..
            },
            Ty::Named {
                name: bn, args: ba, ..
            },
        ) => {
            // v0.157 (ADR 0183): applied type arguments must match structurally
            // too — `Paginated[String]` and `Paginated[Int]` are not the same
            // brand. (#1736: live now that a generic type's fields compare at
            // these arguments, in `structural_compare_named`.)
            if aa.len() != ba.len()
                || !aa.iter().zip(ba).all(|(x, y)| {
                    structurally_compatible_inner(*x, *y, arg_types, param_types, tys, visited)
                })
            {
                return false;
            }
            // Cycle break: once we've started comparing (an, bn) we trust
            // the recursive case to succeed.
            let key = (an.clone(), bn.clone());
            if !visited.insert(key.clone()) {
                return true;
            }
            let ok =
                structural_compare_named((an, aa), (bn, ba), arg_types, param_types, tys, visited);
            visited.remove(&key);
            ok
        }
        // Refined-named widens to its base; tolerate one-sided widening only
        // when comparing within the same nominal name (handled above) or when
        // the param accepts a plain base.
        (
            Ty::Named {
                kind: NamedKind::Refined(b),
                ..
            },
            Ty::Base(target),
        ) => b == target,
        // #3806: a bounded collection is accepted where the bare collection of the same elements is
        // expected (the weaker), as a refined string is accepted where a `String` is. The reverse,
        // an unbounded value where a bounded one is expected, falls through to the refusal below.
        (
            Ty::Named {
                kind: NamedKind::RefinedCollection,
                name,
                args,
            },
            Ty::List(_) | Ty::Set(_) | Ty::Map(..),
        ) => {
            let Some(decl) = arg_types.get(name) else {
                return false;
            };
            let TypeBody::RefinedCollection { shape, .. } = &decl.body else {
                return false;
            };
            instantiate_field_ty(decl, args, shape, arg_types, tys).is_some_and(|inner| {
                structurally_compatible_inner(inner, param, arg_types, param_types, tys, visited)
            })
        }
        // Everything else cannot cross a context boundary: cross-variant
        // pairs, and the non-boundary types (`Effect` payloads are unwrapped
        // before this check; `Query`/`Stream`/`Connection`/`Fn`/`Var` and the
        // sealed actor bindings never cross). The left side is enumerated —
        // no `_` — so adding a `Ty` variant fails to compile here instead of
        // silently rejecting the new type against itself (the trap the
        // collections fell into).
        (
            Ty::Base(_)
            | Ty::Named { .. }
            | Ty::Result(..)
            | Ty::Option(_)
            | Ty::Effect(_)
            | Ty::HttpResult(_, _)
            | Ty::HttpOutcome(_)
            | Ty::QueueResult
            | Ty::BoundaryRejection
            | Ty::Asset
            | Ty::RequestHeaders
            | Ty::RequestQuery
            | Ty::RequestCookies
            | Ty::TokenClaims
            | Ty::List(_)
            | Ty::Set(_)
            | Ty::Map(..)
            | Ty::Query(_)
            | Ty::Stream(_)
            | Ty::TestConnection(_)
            | Ty::Connection(_)
            | Ty::ValidationError
            | Ty::DecodeError
            | Ty::Unit
            | Ty::Actor(_)
            | Ty::ActorSum(_)
            | Ty::Fn { .. }
            | Ty::Var(_),
            _,
        ) => false,
    }
}

/// #2087: whether two declarations have the same members by name: the
/// fields of a record, or the variants (and their payload fields) of a sum,
/// in order. With the name and span, this tells one declaration (or a copy of
/// it with its references renamed) from another at the same byte range of a
/// different file.
fn same_members(a: &TypeDecl, b: &TypeDecl) -> bool {
    let fields = |fs: &[RecordField]| fs.iter().map(|f| f.name.name.clone()).collect::<Vec<_>>();
    match (&a.body, &b.body) {
        (TypeBody::Record(x), TypeBody::Record(y)) => fields(&x.fields) == fields(&y.fields),
        (TypeBody::Sum(x), TypeBody::Sum(y)) => {
            x.variants.len() == y.variants.len()
                && x.variants.iter().zip(&y.variants).all(|(v, w)| {
                    v.name.name == w.name.name
                        && v.payload
                            .iter()
                            .map(|f| &f.name.name)
                            .eq(w.payload.iter().map(|f| &f.name.name))
                })
        }
        (TypeBody::Refined { base: x, .. }, TypeBody::Refined { base: y, .. })
        | (TypeBody::Opaque { base: x, .. }, TypeBody::Opaque { base: y, .. }) => x == y,
        _ => false,
    }
}

fn structural_compare_named(
    (arg_name, arg_args): (&str, &[TyId]),
    (param_name, param_args): (&str, &[TyId]),
    arg_types: &HashMap<String, Arc<TypeDecl>>,
    param_types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
    visited: &mut HashSet<(String, String)>,
) -> bool {
    // The "same nominal name" case is the most common: both sides derive
    // the same commons type. Compare their structural shapes.
    let Some(arg_decl) = arg_types.get(arg_name) else {
        return false;
    };
    let Some(param_decl) = param_types.get(param_name) else {
        return false;
    };
    // #2087: one declaration on both sides (its applied arguments already
    // compared) is the same type, field for field. Its fields' types need not
    // resolve in the caller's table: a borrowed type's field may name a type
    // the caller cannot bind unambiguously (#1941), which the callee's table
    // holds under a qualified key (`shop_order__Code`).
    //
    // The name stays in the test: most spans carry `FileId::UNKNOWN` (they
    // come from the lexer), so two declarations in different files at the
    // same byte range have equal spans. The name, the span and the members'
    // names together identify one declaration; a copy `contract_types_for`
    // made (its references renamed) keeps all three.
    if arg_name == param_name
        && (Arc::ptr_eq(arg_decl, param_decl)
            || (arg_decl.span == param_decl.span && same_members(arg_decl, param_decl)))
    {
        return true;
    }
    // #1736: a generic declaration's fields name its type parameters
    // (`item: T`), which resolve against neither side's type table, so every
    // generic record or sum used to compare as incompatible, even against
    // itself. Each side's fields are resolved at that side's *applied*
    // arguments (`Envelope[Int]` → `item: Int`) with [`instantiate_field_ty`],
    // whose arity guard turns a mis-applied reference into `None` (rejected),
    // so the bodies compare as instantiated. The arguments were already
    // compared pairwise by the caller.
    match (&arg_decl.body, &param_decl.body) {
        (
            TypeBody::Refined {
                base: ab,
                refinement: ar,
                ..
            },
            TypeBody::Refined {
                base: bb,
                refinement: br,
                ..
            },
        ) => {
            if ab != bb {
                return false;
            }
            refinements_match(*ab, ar.as_ref(), br.as_ref())
        }
        (
            TypeBody::Opaque {
                base: ab,
                refinement: ar,
                ..
            },
            TypeBody::Opaque {
                base: bb,
                refinement: br,
                ..
            },
        ) => {
            // Opaque types must share a name to be compatible (a context's
            // opaque cannot be reinterpreted as a different context's opaque).
            if arg_name != param_name {
                return false;
            }
            if ab != bb {
                return false;
            }
            refinements_match(*ab, ar.as_ref(), br.as_ref())
        }
        // #3806: two named collections are compatible when their collections are and the sender's
        // bound entails the receiver's (a stronger bound is accepted where a weaker is expected, by
        // interval containment, as for strings; `NonEmpty` is `MinLength(1)`).
        (
            TypeBody::RefinedCollection {
                shape: ashape,
                refinement: ar,
                ..
            },
            TypeBody::RefinedCollection {
                shape: bshape,
                refinement: br,
                ..
            },
        ) => {
            let at = instantiate_field_ty(arg_decl, arg_args, ashape, arg_types, tys);
            let bt = instantiate_field_ty(param_decl, param_args, bshape, param_types, tys);
            let (Some(at), Some(bt)) = (at, bt) else {
                return false;
            };
            structurally_compatible_inner(at, bt, arg_types, param_types, tys, visited)
                && refinements_entail("Length", ar.as_ref(), br.as_ref())
        }
        (TypeBody::Record(a), TypeBody::Record(b)) => {
            if a.fields.len() != b.fields.len() {
                return false;
            }
            for af in &a.fields {
                let Some(bf) = b.fields.iter().find(|f| f.name.name == af.name.name) else {
                    return false;
                };
                let at = instantiate_field_ty(arg_decl, arg_args, &af.type_ref, arg_types, tys);
                let bt =
                    instantiate_field_ty(param_decl, param_args, &bf.type_ref, param_types, tys);
                let (Some(at), Some(bt)) = (at, bt) else {
                    return false;
                };
                if !structurally_compatible_inner(at, bt, arg_types, param_types, tys, visited) {
                    return false;
                }
            }
            true
        }
        (TypeBody::Sum(a), TypeBody::Sum(b)) => {
            if a.variants.len() != b.variants.len() {
                return false;
            }
            for av in &a.variants {
                let Some(bv) = b.variants.iter().find(|v| v.name.name == av.name.name) else {
                    return false;
                };
                if av.payload.len() != bv.payload.len() {
                    return false;
                }
                for (af, bf) in av.payload.iter().zip(bv.payload.iter()) {
                    if af.name.name != bf.name.name {
                        return false;
                    }
                    let at = instantiate_field_ty(arg_decl, arg_args, &af.type_ref, arg_types, tys);
                    let bt = instantiate_field_ty(
                        param_decl,
                        param_args,
                        &bf.type_ref,
                        param_types,
                        tys,
                    );
                    let (Some(at), Some(bt)) = (at, bt) else {
                        return false;
                    };
                    if !structurally_compatible_inner(at, bt, arg_types, param_types, tys, visited)
                    {
                        return false;
                    }
                }
            }
            true
        }
        _ => false,
    }
}

/// #2802 (supersedes the v0.177 set-equality of #643): a refinement on the
/// sending side is admitted where the receiving side expects another when it
/// **entails** it — every predicate of the receiver follows from the
/// conjunction of the sender's ([`crate::entailment`]). Equal predicate sets are
/// the degenerate case, so `String where NonEmpty && MaxLength(10)` and
/// `String where MaxLength(10) && NonEmpty` still match, and so do `NonEmpty`
/// and `MinLength(1)`; `MaxLength(4)` now also satisfies `MaxLength(8)`.
///
/// The asymmetry is unchanged and now follows from the rule: an unrefined
/// receiver is the empty conjunction, which anything entails; an unrefined
/// sender entails no predicate, so a refined receiver rejects it.
///
/// Both sides still go through `contract::canon_pred_set`, the form that feeds
/// the cross-context contract hash, so the matcher, the hash and the deploy
/// gate's classifier read one normal form. The hash covers the *callee's* own
/// contract, not the caller's argument type, so admitting a stronger sender
/// does not change it. `Matches` is entailed only by an identical `Matches`.
fn refinements_match(base: BaseType, a: Option<&Refinement>, b: Option<&Refinement>) -> bool {
    refinements_entail(base.name(), a, b)
}

/// [`refinements_match`] over a base named as text: `"Length"` for a collection, whose bounds are
/// the length interval whatever the elements (#3806).
fn refinements_entail(base: &str, a: Option<&Refinement>, b: Option<&Refinement>) -> bool {
    match (a, b) {
        (_, None) => true,
        (None, Some(_)) => false,
        (Some(a), Some(b)) => crate::entailment::unmet(
            base,
            &crate::contract::canon_pred_set(a),
            &crate::contract::canon_pred_set(b),
        )
        .is_empty(),
    }
}

/// #3878: the pattern-only `QueueResult` variant a `system` case sees for a body that did not decode.
pub const QUEUE_UNDECODABLE: &str = "Undecodable";

/// #4279: the warning for an `Undecodable` pattern that can never match.
pub const UNDECODABLE_UNREACHABLE: &str = "bynk.queue.undecodable_unreachable";

/// The type of a page's markup in a pattern (`Page(h)`): `bynk.html`'s `Html`, which is in scope
/// wherever a page can be built; `String` where it is not (the markup then binds as plain text).
fn html_payload(types: &HashMap<String, Arc<TypeDecl>>, tys: &Types) -> TyId {
    types
        .values()
        .find(|d| crate::templates::is_html_decl(d))
        .map(|d| named_ty(d, tys))
        .unwrap_or_else(|| tys.intern(Ty::Base(BaseType::String)))
}

/// `pub` since P6.4 (#1157, Decision A) — see [`VariantInfo`]'s own doc
/// comment for why `bynk-emit` needs this exact function rather than a
/// re-derived copy (R5.11, for the IR side).
pub fn variants_of(
    ty: TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Types,
) -> Option<Vec<VariantInfo>> {
    match &*tys.get(ty) {
        Ty::Named {
            kind: NamedKind::Sum,
            name,
            args,
        } => {
            let decl = types.get(name)?;
            if let TypeBody::Sum(s) = &decl.body {
                Some(
                    s.variants
                        .iter()
                        .map(|v| VariantInfo {
                            name: v.name.name.clone(),
                            payload: v
                                .payload
                                .iter()
                                .map(|f| {
                                    // #593: for a generic sum, substitute the
                                    // instantiation's arguments into each payload
                                    // type (`Some(v: T)` over `Opt[Int]` ⇒ `Int`),
                                    // exactly as a generic record's fields are read
                                    // at an instantiation. `instantiate_field_ty`
                                    // degrades to a plain resolve for a non-generic
                                    // sum (empty `args`).
                                    let t =
                                        instantiate_field_ty(decl, args, &f.type_ref, types, tys)
                                            .unwrap_or_else(|| tys.intern(Ty::Base(BaseType::Int)));
                                    (f.name.name.clone(), t)
                                })
                                .collect(),
                        })
                        .collect(),
                )
            } else {
                None
            }
        }
        Ty::Result(t, e) => Some(vec![
            VariantInfo {
                name: "Ok".to_string(),
                payload: vec![("value".to_string(), *t)],
            },
            VariantInfo {
                name: "Err".to_string(),
                payload: vec![("error".to_string(), *e)],
            },
        ]),
        Ty::Option(t) => Some(vec![
            VariantInfo {
                name: "Some".to_string(),
                payload: vec![("value".to_string(), *t)],
            },
            VariantInfo {
                name: "None".to_string(),
                payload: vec![],
            },
        ]),
        // v0.52: a multi-actor sum matches on the resolved actor. Each member's
        // variant is named by the actor and binds that actor's identity
        // *directly* (`User(u)` ⇒ `u : UserId` — the arm already names the
        // actor, so no `.identity` indirection). A unit-identity member
        // (`Visitor`, `Webhook`) binds nothing.
        Ty::ActorSum(members) => Some(
            members
                .iter()
                .map(|(name, id)| VariantInfo {
                    name: name.clone(),
                    payload: match &*tys.get(*id) {
                        Ty::Unit => vec![],
                        _ => vec![("identity".to_string(), *id)],
                    },
                })
                .collect(),
        ),
        Ty::HttpResult(t, element) => Some(
            HTTP_VARIANTS
                .iter()
                .map(|v| VariantInfo {
                    name: v.name.to_string(),
                    payload: match v.payload {
                        HttpVariantPayload::None => vec![],
                        HttpVariantPayload::Value => vec![("value".to_string(), *t)],
                        HttpVariantPayload::Message => {
                            vec![(
                                "message".to_string(),
                                tys.intern(Ty::Base(BaseType::String)),
                            )]
                        }
                        HttpVariantPayload::Location => {
                            vec![(
                                "location".to_string(),
                                tys.intern(Ty::Base(BaseType::String)),
                            )]
                        }
                        // #4394: the element the route declares (`HttpResult[T, E]`), `String`
                        // when it names none.
                        HttpVariantPayload::Streamed => {
                            let elem =
                                element.unwrap_or_else(|| tys.intern(Ty::Base(BaseType::String)));
                            vec![("stream".to_string(), tys.intern(Ty::Stream(elem)))]
                        }
                        // v0.111: the first two-field payload. Field names are
                        // kept byte-identical to the runtime union in
                        // `bynk-emit/runtime/src/http.ts`. An `HttpResult` is
                        // construct-only in handler position (never scrutinised),
                        // so this binding exists for exhaustiveness, not a path.
                        HttpVariantPayload::Raw => vec![
                            ("body".to_string(), tys.intern(Ty::Base(BaseType::Bytes))),
                            (
                                "contentType".to_string(),
                                tys.intern(Ty::Base(BaseType::String)),
                            ),
                        ],
                        HttpVariantPayload::RawTagged => vec![
                            ("body".to_string(), tys.intern(Ty::Base(BaseType::Bytes))),
                            (
                                "contentType".to_string(),
                                tys.intern(Ty::Base(BaseType::String)),
                            ),
                            ("etag".to_string(), tys.intern(Ty::Base(BaseType::String))),
                        ],
                        // K-streams (#2623): a test drains the bound body.
                        HttpVariantPayload::RawStreamed => {
                            let bytes = tys.intern(Ty::Base(BaseType::Bytes));
                            vec![
                                ("body".to_string(), tys.intern(Ty::Stream(bytes))),
                                (
                                    "contentType".to_string(),
                                    tys.intern(Ty::Base(BaseType::String)),
                                ),
                            ]
                        }
                        // #4389: a test drains the bound body.
                        HttpVariantPayload::Partial => {
                            let bytes = tys.intern(Ty::Base(BaseType::Bytes));
                            vec![
                                ("body".to_string(), tys.intern(Ty::Stream(bytes))),
                                (
                                    "contentType".to_string(),
                                    tys.intern(Ty::Base(BaseType::String)),
                                ),
                                (
                                    "range".to_string(),
                                    partial_content::content_range_for_binding(tys),
                                ),
                            ]
                        }
                        // #2341 (L4): the status matches as its number
                        // (`RawError(403, _, _)`); `ErrorStatus` names are a
                        // construction-site vocabulary, not a type.
                        HttpVariantPayload::RawError => vec![
                            ("status".to_string(), tys.intern(Ty::Base(BaseType::Int))),
                            ("body".to_string(), tys.intern(Ty::Base(BaseType::Bytes))),
                            (
                                "contentType".to_string(),
                                tys.intern(Ty::Base(BaseType::String)),
                            ),
                        ],
                        // #3927: a page's markup, as the `Html` it was built from, so a test
                        // reads `h.toString()`; `PageError`'s status matches as its number.
                        HttpVariantPayload::Page => {
                            vec![("html".to_string(), html_payload(types, tys))]
                        }
                        HttpVariantPayload::PageError => vec![
                            ("status".to_string(), tys.intern(Ty::Base(BaseType::Int))),
                            ("html".to_string(), html_payload(types, tys)),
                        ],
                    },
                })
                .collect(),
        ),
        // #1934: a case matches a queue handler's verdict (`expect r is Ack`).
        // Field names are the runtime union's in `bynk-emit/runtime/src/queue.ts`.
        Ty::QueueResult => Some(
            QUEUE_VARIANTS
                .iter()
                .map(|v| VariantInfo {
                    name: v.name.to_string(),
                    payload: match v.payload {
                        QueueVariantPayload::None => vec![],
                        QueueVariantPayload::Message => {
                            vec![("reason".to_string(), tys.intern(Ty::Base(BaseType::String)))]
                        }
                        QueueVariantPayload::MessageDelay => vec![
                            ("reason".to_string(), tys.intern(Ty::Base(BaseType::String))),
                            (
                                "delay".to_string(),
                                tys.intern(Ty::Base(BaseType::Duration)),
                            ),
                        ],
                    },
                })
                // #3878: a `system` case reads a body that did not decode as
                // `Undecodable`. It is a pattern of the verdict a test sees, not a
                // `QueueResult` a handler can build (`QUEUE_VARIANTS` has no entry), so
                // it is the last variant. A `match` of a `QueueResult` names it or has a
                // wildcard, since a `system` case's verdict can be it.
                .chain(std::iter::once(VariantInfo {
                    name: QUEUE_UNDECODABLE.to_string(),
                    payload: vec![],
                }))
                .collect(),
        ),
        // #1934: the `system`-tier wire outcome. Field names are the runtime
        // union's in `bynk-emit/runtime/src/http.ts` (`HttpOutcome<T>`).
        Ty::HttpOutcome(t) => Some(vec![
            VariantInfo {
                name: "Rejected".to_string(),
                payload: vec![("value".to_string(), tys.intern(Ty::BoundaryRejection))],
            },
            VariantInfo {
                name: "Handled".to_string(),
                payload: vec![("value".to_string(), tys.intern(Ty::HttpResult(*t, None)))],
            },
        ]),
        Ty::BoundaryRejection => Some(
            BOUNDARY_REJECTIONS
                .iter()
                .map(|(name, has_detail)| VariantInfo {
                    name: (*name).to_string(),
                    payload: if *has_detail {
                        vec![("detail".to_string(), tys.intern(Ty::Base(BaseType::String)))]
                    } else {
                        vec![]
                    },
                })
                .collect(),
        ),
        _ => None,
    }
}

/// #1934: the variants of `BoundaryRejection`, each with whether it carries a
/// `detail: String` (the router's description of a refused body or path). The
/// first three are the router's `BoundaryError` kinds; `Unauthorized` is the
/// auth seam's `401` to a request with no credential, and `MethodNotAllowed`
/// the router's `405` to a method the path declares no handler for. The last two
/// are the router's `413` (a capped body over its cap) and `415` (a `@raw` route's
/// other `Content-Type`). Kept in
/// sync with `responseToHttpOutcome` in `bynk-emit/runtime/src/http.ts`.
pub const BOUNDARY_REJECTIONS: &[(&str, bool)] = &[
    ("RefinementViolation", true),
    ("MalformedJson", true),
    ("StructuralMismatch", true),
    ("Unauthorized", false),
    ("MethodNotAllowed", false),
    ("PayloadTooLarge", true),
    ("UnsupportedMediaType", true),
    // #3276: the router's `400` to a `multipart/form-data` body that is not one
    // (no boundary, never closed). A breaking addition to a closed sum, as ADR 0586's.
    ("MalformedForm", true),
    // #3908: the router's `400` to a path whose percent-encoding does not decode.
    ("MalformedPath", true),
    // #3926: the router's `429` to a client over a `@rateLimit` route's limit. A
    // breaking addition to a closed sum, as ADR 0586's was.
    ("RateLimited", true),
];

// ── v0.9.2: agent state-field zeroability ──────────────────────────────────
//
// Fresh agent state is the zero-value record (finding #10): a never-seen key
// reads `0` / `false` / `""` / `None` rather than `undefined`. A type is
// *zeroable* when it has a defined zero; agent state fields must be zeroable,
// since a fresh key has no committed value to load. Non-zeroable fields (a
// non-Option sum, an opaque type, or a refined type whose refinement excludes
// the underlying zero) are a compile error until explicit-initialiser syntax
// lands.

/// #2137: `advance <Cap> by <amount>` — only in a test `case` body
/// (`bynk.test.advance_outside_case`), only on `Clock`
/// (`bynk.test.advance_not_clock`), and by a `Duration`
/// (`bynk.test.advance_not_duration`). A `Duration` literal can't be negated,
/// so a negative amount is always computed, and faults at run time.
fn check_advance(a: &AdvanceStmt, ctx: &mut Ctx) {
    let tys = ctx.tys;
    if !ctx.in_test_body {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.advance_outside_case",
                a.keyword.merge(a.cap.span),
                "`advance` is only valid inside a `case` body",
            )
            .with_note(
                "`advance Clock by <Duration>` moves the test harness's clock; production code reads real time",
            ),
        );
    }
    if a.cap.name != "Clock" {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.advance_not_clock",
                a.cap.span,
                format!(
                    "`advance` moves only `Clock`, but names `{}`",
                    a.cap.name
                ),
            )
            .with_note("the harness owns one time source, the first-party `Clock`; write `advance Clock by <Duration>`"),
        );
    }
    let duration = tys.intern(Ty::Base(BaseType::Duration));
    let ty = type_of(&a.amount, Some(duration), ctx);
    if let Some(actual) = ty
        && !compatible(actual, duration, tys)
    {
        ctx.errors.push(
            CompileError::new(
                "bynk.test.advance_not_duration",
                a.amount.span,
                format!(
                    "`advance Clock by` takes a `Duration`, but this is `{}`",
                    actual.display(tys)
                ),
            )
            .with_note("write a duration literal such as `15.minutes`"),
        );
    }
}

/// #2138: the [`Callee::Intrinsic`] namespace of `run.id`.
pub const RUN_ID_NS: &str = "test.run";

/// #2138 (track §3.7): whether `receiver.field` is `run.id` — a test body's
/// per-run identity, a `String` — rather than a field of something named
/// `run`. A fixed value in process; a fresh one for each `bynk test
/// --against` run, so ids built from it don't collide between runs.
fn is_run_id(receiver: &Expr, field: &Ident, ctx: &Ctx) -> bool {
    ctx.in_test_body
        && field.name == "id"
        && matches!(&receiver.kind, ExprKind::Ident(id) if id.name == "run" && ctx.lookup("run").is_none())
}

#[cfg(test)]
mod generics_tests {
    use super::*;

    fn var(tys: &Types, n: &str) -> TyId {
        tys.intern(Ty::Var(n.to_string()))
    }
    fn int(tys: &Types) -> TyId {
        tys.intern(Ty::Base(BaseType::Int))
    }
    fn string(tys: &Types) -> TyId {
        tys.intern(Ty::Base(BaseType::String))
    }

    #[test]
    fn unify_binds_and_holds() {
        let tys = &Types::new();
        let mut s = HashMap::new();
        assert!(unify(var(tys, "A"), int(tys), &mut s, tys));
        assert_eq!(s.get("A"), Some(&int(tys)));
        // Same binding again: fine. A different one: conflict.
        assert!(unify(var(tys, "A"), int(tys), &mut s, tys));
        assert!(!unify(var(tys, "A"), string(tys), &mut s, tys));
    }

    #[test]
    fn unify_walks_structure() {
        let tys = &Types::new();
        let mut s = HashMap::new();
        let pattern = tys.intern(Ty::Fn {
            params: vec![var(tys, "A")],
            ret: tys.intern(Ty::Effect(var(tys, "B"))),
        });
        let actual = tys.intern(Ty::Fn {
            params: vec![int(tys)],
            ret: tys.intern(Ty::Effect(string(tys))),
        });
        assert!(unify(pattern, actual, &mut s, tys));
        assert_eq!(s.get("A"), Some(&int(tys)));
        assert_eq!(s.get("B"), Some(&string(tys)));
    }

    #[test]
    fn substitute_grounds_fully() {
        let tys = &Types::new();
        let mut s = HashMap::new();
        s.insert("A".to_string(), int(tys));
        let inner = tys.intern(Ty::Fn {
            params: vec![var(tys, "A")],
            ret: var(tys, "A"),
        });
        let t = tys.intern(Ty::Option(inner));
        let g = substitute(t, &s, tys);
        assert!(!contains_var(g, tys));
    }

    /// The §2 invariant (pinned per the plan): every expected-driven feature
    /// in `type_of` matches *concrete* `Ty` variants, so a Var-bearing
    /// expected imposes no constraint — `compatible` must simply reject
    /// Var-vs-ground pairs rather than panic or accept.
    #[test]
    fn var_bearing_expected_is_benign() {
        let tys = &Types::new();
        assert!(!compatible(int(tys), var(tys, "A"), tys));
        assert!(!compatible(var(tys, "A"), int(tys), tys));
        // Rigid vars: name equality only.
        assert!(compatible(var(tys, "A"), var(tys, "A"), tys));
        assert!(!compatible(var(tys, "A"), var(tys, "B"), tys));
    }
}

/// T3.6b (R4.1/R4.2): the interner's dedup property, and the `Hash`/`Eq`/`Ord`
/// it rests on.
///
/// T3.6a shipped the derives; these tests (added while scoping T3.6b, see the
/// identity-and-totality track doc §9) pinned the property `intern` would
/// depend on before it existed. Now that it does, they pin it directly: two
/// types built through *different construction paths* but structurally
/// identical must intern to the **same** `TyId` (or the checker's `TyId`
/// equality — which `unify` and `Ty::Map`'s key comparison now rely on —
/// would be unsound), and structurally different types must never collide.
///
/// Dedup being by the *shallow* `Ty` is exactly what makes this work: every
/// recursive field is already a `TyId`, so equal children imply equal parents
/// by induction. The nested cases below are what test that induction.
#[cfg(test)]
mod ty_hash_eq_ord_tests {
    use super::*;
    use std::collections::HashSet;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    fn hash_of(ty: &Ty) -> u64 {
        let mut h = DefaultHasher::new();
        ty.hash(&mut h);
        h.finish()
    }

    /// `map_entry_ty` (a real constructor) vs. the raw `Ty::Named` literal it
    /// builds — two different construction paths for the same type.
    #[test]
    fn map_entry_ty_matches_its_own_raw_literal() {
        let tys = &Types::new();
        let int = tys.intern(Ty::Base(BaseType::Int));
        let string = tys.intern(Ty::Base(BaseType::String));
        let via_constructor = map_entry_ty(int, string, tys);
        let via_literal = tys.intern(Ty::Named {
            name: MAP_ENTRY.to_string(),
            kind: NamedKind::Record,
            args: vec![int, string],
        });
        assert_eq!(via_constructor, via_literal);
        assert_eq!(
            hash_of(&tys.get(via_constructor)),
            hash_of(&tys.get(via_literal))
        );
    }

    /// A deeply nested type built two separate times interns to one `TyId` —
    /// the property `unify`'s "matches its prior binding exactly" now rests on.
    #[test]
    fn structurally_identical_nested_types_intern_to_one_id() {
        let tys = &Types::new();
        let build = || {
            let int = tys.intern(Ty::Base(BaseType::Int));
            let opt = tys.intern(Ty::Option(int));
            let list = tys.intern(Ty::List(opt));
            let string = tys.intern(Ty::Base(BaseType::String));
            tys.intern(Ty::Map(string, list))
        };
        let a = build();
        let before = tys.len();
        let b = build();
        assert_eq!(a, b);
        // Re-building it added nothing: every node was already interned.
        assert_eq!(tys.len(), before);
        assert_eq!(hash_of(&tys.get(a)), hash_of(&tys.get(b)));
    }

    /// Structurally different types must get distinct ids — the flip side of
    /// the dedup property above.
    #[test]
    fn structurally_different_types_get_distinct_ids() {
        let tys = &Types::new();
        let int = tys.intern(Ty::Base(BaseType::Int));
        let string = tys.intern(Ty::Base(BaseType::String));
        let ids = HashSet::from([
            tys.intern(Ty::List(int)),
            tys.intern(Ty::List(string)),
            tys.intern(Ty::Option(int)),
        ]);
        assert_eq!(ids.len(), 3);
    }

    /// Interning the same type repeatedly grows the table exactly once.
    #[test]
    fn repeated_interning_grows_the_table_once() {
        let tys = &Types::new();
        let int = tys.intern(Ty::Base(BaseType::Int));
        let bool_ = tys.intern(Ty::Base(BaseType::Bool));
        let before = tys.len();
        let ids: HashSet<TyId> = (0..3).map(|_| map_entry_ty(int, bool_, tys)).collect();
        assert_eq!(ids.len(), 1);
        assert_eq!(tys.len(), before + 1);
    }

    /// `resolve`-round-trip: an id resolves to the node it was minted from.
    #[test]
    fn an_id_resolves_to_the_node_it_was_interned_from() {
        let tys = &Types::new();
        let int = tys.intern(Ty::Base(BaseType::Int));
        assert_eq!(&*tys.get(int), &Ty::Base(BaseType::Int));
        let list = tys.intern(Ty::List(int));
        assert_eq!(&*tys.get(list), &Ty::List(int));
    }

    /// A `TyId` is only meaningful in the table it was minted from — the one
    /// new failure mode interning introduces. It fails loudly and by name;
    /// pinned so the diagnosis stays cheap for the next reader who wires two
    /// tables together by accident.
    ///
    /// This is the *shorter*-table shape, which both migration bugs had and
    /// which a bounds check alone catches. Its sibling below is the shape
    /// that actually needs the tag.
    #[test]
    #[should_panic(expected = "resolved against a table it was not interned into")]
    fn an_id_from_another_table_is_a_named_panic_not_a_silent_wrong_answer() {
        let a = Types::new();
        let b = Types::new();
        let id = a.intern(Ty::Base(BaseType::Int));
        let _ = b.get(id);
    }

    /// The sharp edge of the same guard: a foreign id whose index is merely
    /// *in range*. Before `TyId` carried its table's tag this returned an
    /// unrelated `Ty` — here, `Bool` for an id minted from `Int` — and the
    /// caller went on to mis-diagnose or mis-emit with no panic at all. The
    /// bounds check cannot see this one, so it is the case worth pinning.
    ///
    /// Debug-only, because that is where the tag exists; a release build
    /// still has the length check the sibling above covers.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "resolved against a table it was not interned into")]
    fn an_in_range_id_from_another_table_panics_rather_than_resolving_wrongly() {
        let a = Types::new();
        let b = Types::new();
        let id = a.intern(Ty::Base(BaseType::Int));
        b.intern(Ty::Base(BaseType::Bool));
        assert_eq!(a.len(), b.len(), "the index must be in range for b");
        let _ = b.get(id);
    }

    /// T3.6b's own soundness guard: `compatible` is deliberately **not**
    /// reflexive for the sealed boundary values, so interning must not be
    /// short-circuited on id equality. Pinned here because the fast path is
    /// the obvious "optimisation" a later reader would add.
    #[test]
    fn compatible_is_not_reflexive_for_sealed_actor_types() {
        let tys = &Types::new();
        let id_ty = tys.intern(Ty::Base(BaseType::String));
        let actor = tys.intern(Ty::Actor(id_ty));
        assert!(!compatible(actor, actor, tys));
        let sum = tys.intern(Ty::ActorSum(vec![("User".to_string(), id_ty)]));
        assert!(!compatible(sum, sum, tys));
        // …while an ordinary type still is.
        assert!(compatible(id_ty, id_ty, tys));
    }
}

/// Characterization pins for `checker.rs`'s pure free functions (v0.29.10
/// slice 0). These pin *current* behaviour ahead of the upcoming module split
/// so the verbatim moves are verifiable. Any surprising behaviour is pinned
/// as-is, flagged with a comment — these are not specifications.
#[cfg(test)]
mod pure_helper_pins {
    use super::*;
    use bynk_syntax::ast::{FloatBound, RefinementPred};

    // -- small constructors ------------------------------------------------

    fn sp() -> Span {
        Span::new(0, 0)
    }
    fn ident(n: &str) -> Ident {
        Ident {
            name: n.to_string(),
            span: sp(),
        }
    }
    fn var(tys: &Types, n: &str) -> TyId {
        tys.intern(Ty::Var(n.to_string()))
    }
    fn int(tys: &Types) -> TyId {
        tys.intern(Ty::Base(BaseType::Int))
    }
    fn string(tys: &Types) -> TyId {
        tys.intern(Ty::Base(BaseType::String))
    }
    fn expr(kind: ExprKind) -> Expr {
        Expr {
            id: ExprId::SYNTHETIC,
            kind,
            span: sp(),
        }
    }
    fn pred(kind: PredKind) -> RefinementPred {
        RefinementPred {
            kind,
            arg_text: None,
            pending: None,
            from_const: Vec::new(),
            span: sp(),
        }
    }
    fn refinement(preds: Vec<PredKind>) -> Refinement {
        Refinement {
            annotations: Vec::new(),
            predicates: preds.into_iter().map(pred).collect(),
            span: sp(),
        }
    }
    fn fbound(value: f64) -> FloatBound {
        FloatBound {
            value,
            lexeme: value.to_string(),
            span: Span::new(0, 0),
        }
    }
    fn ibound(value: i64) -> IntBound {
        IntBound {
            value,
            lexeme: value.to_string(),
            span: Span::new(0, 0),
        }
    }
    /// An `InRange` predicate from two int values (test convenience).
    fn in_range(lo: i64, hi: i64) -> PredKind {
        PredKind::InRange(ibound(lo), ibound(hi))
    }
    fn refined_decl(name: &str, base: BaseType, refinement: Option<Refinement>) -> TypeDecl {
        TypeDecl {
            annotations: Vec::new(),
            derives: Vec::new(),
            derives_kw: None,
            name: ident(name),
            type_params: Vec::new(),
            body: TypeBody::Refined {
                base,
                base_span: sp(),
                refinement,
            },
            documentation: None,
            span: sp(),
            trivia: bynk_syntax::ast::Trivia::default(),
            private: None,
        }
    }
    fn record_decl(name: &str) -> TypeDecl {
        TypeDecl {
            annotations: Vec::new(),
            derives: Vec::new(),
            derives_kw: None,
            name: ident(name),
            type_params: Vec::new(),
            body: TypeBody::Record(bynk_syntax::ast::RecordBody {
                trailing_comments: Default::default(),
                fields: vec![],
                span: sp(),
            }),
            documentation: None,
            span: sp(),
            trivia: bynk_syntax::ast::Trivia::default(),
            private: None,
        }
    }

    // -- unify -------------------------------------------------------------

    #[test]
    fn unify_identical_concrete_types() {
        let tys = &Types::new();
        let mut s = HashMap::new();
        assert!(unify(int(tys), int(tys), &mut s, tys));
        assert!(s.is_empty());
    }

    #[test]
    fn unify_var_binds_in_subst() {
        let tys = &Types::new();
        let mut s = HashMap::new();
        assert!(unify(var(tys, "A"), string(tys), &mut s, tys));
        assert_eq!(s.get("A"), Some(&string(tys)));
    }

    #[test]
    fn unify_nested_generic_binds() {
        let tys = &Types::new();
        // List[A] vs List[Int] binds A := Int.
        let mut s = HashMap::new();
        let pat = tys.intern(Ty::List(var(tys, "A")));
        let act = tys.intern(Ty::List(int(tys)));
        assert!(unify(pat, act, &mut s, tys));
        assert_eq!(s.get("A"), Some(&int(tys)));
    }

    #[test]
    fn unify_surprise_concrete_mismatch_returns_true() {
        let tys = &Types::new();
        // SURPRISING (pinned as-is): `unify`'s catch-all is `_ => true`, so a
        // ground-vs-ground mismatch (Int vs String) and a constructor mismatch
        // (List vs Option) both *succeed* here — `compatible` owns those
        // diagnostics post-substitution, not `unify`.
        let mut s = HashMap::new();
        assert!(unify(int(tys), string(tys), &mut s, tys));
        assert!(unify(
            tys.intern(Ty::List(int(tys))),
            tys.intern(Ty::Option(int(tys))),
            &mut s,
            tys
        ));
        // The only false paths: a Var rebind conflict and an Fn arity mismatch.
        let mut s2 = HashMap::new();
        assert!(unify(var(tys, "A"), int(tys), &mut s2, tys));
        assert!(!unify(var(tys, "A"), string(tys), &mut s2, tys));
        let mut s3 = HashMap::new();
        let f1 = tys.intern(Ty::Fn {
            params: vec![int(tys)],
            ret: int(tys),
        });
        let f2 = tys.intern(Ty::Fn {
            params: vec![int(tys), int(tys)],
            ret: int(tys),
        });
        assert!(!unify(f1, f2, &mut s3, tys));
    }

    // -- substitute --------------------------------------------------------

    #[test]
    fn substitute_replaces_bound_var() {
        let tys = &Types::new();
        let mut s = HashMap::new();
        s.insert("A".to_string(), int(tys));
        assert_eq!(substitute(var(tys, "A"), &s, tys), int(tys));
    }

    #[test]
    fn substitute_recurses_into_nested() {
        let tys = &Types::new();
        let mut s = HashMap::new();
        s.insert("A".to_string(), string(tys));
        let t = tys.intern(Ty::Map(var(tys, "A"), int(tys)));
        assert_eq!(
            substitute(t, &s, tys),
            tys.intern(Ty::Map(string(tys), int(tys))),
        );
    }

    #[test]
    fn substitute_leaves_unbound_var_alone() {
        let tys = &Types::new();
        let s = HashMap::new();
        assert_eq!(substitute(var(tys, "Z"), &s, tys), var(tys, "Z"));
    }

    // -- contains_var / contains_flexible_var ------------------------------

    #[test]
    fn contains_var_positive_and_negative() {
        let tys = &Types::new();
        assert!(contains_var(tys.intern(Ty::Option(var(tys, "A"))), tys));
        assert!(!contains_var(tys.intern(Ty::Option(int(tys))), tys));
        assert!(!contains_var(int(tys), tys));
    }

    #[test]
    fn contains_flexible_var_respects_rigid_set() {
        let tys = &Types::new();
        let mut rigid = HashSet::new();
        rigid.insert("A".to_string());
        // A is rigid → not flexible.
        assert!(!contains_flexible_var(var(tys, "A"), &rigid, tys));
        // B is not rigid → flexible.
        assert!(contains_flexible_var(var(tys, "B"), &rigid, tys));
        // No vars at all → not flexible.
        assert!(!contains_flexible_var(int(tys), &rigid, tys));
    }

    // -- peel_to_* ---------------------------------------------------------

    #[test]
    fn peel_to_result_matches_and_misses() {
        let tys = &Types::new();
        let r = tys.intern(Ty::Result(int(tys), string(tys)));
        assert_eq!(peel_to_result(r, tys), Some((int(tys), string(tys))));
        assert_eq!(peel_to_result(int(tys), tys), None);
        // Pinned: peels through Effect[_].
        assert_eq!(
            peel_to_result(tys.intern(Ty::Effect(r)), tys),
            Some((int(tys), string(tys)))
        );
    }

    #[test]
    fn peel_to_option_matches_and_misses() {
        let tys = &Types::new();
        assert_eq!(
            peel_to_option(tys.intern(Ty::Option(int(tys))), tys),
            Some(int(tys))
        );
        assert_eq!(peel_to_option(int(tys), tys), None);
    }

    #[test]
    fn peel_to_list_matches_and_misses() {
        let tys = &Types::new();
        assert_eq!(
            peel_to_list(tys.intern(Ty::List(string(tys))), tys),
            Some(string(tys))
        );
        assert_eq!(peel_to_list(int(tys), tys), None);
    }

    #[test]
    fn peel_to_map_matches_and_misses() {
        let tys = &Types::new();
        let m = tys.intern(Ty::Map(string(tys), int(tys)));
        assert_eq!(peel_to_map(m, tys), Some((string(tys), int(tys))));
        assert_eq!(peel_to_map(int(tys), tys), None);
    }

    #[test]
    fn peel_to_http_result_matches_and_misses() {
        let tys = &Types::new();
        assert_eq!(
            peel_to_http_result(tys.intern(Ty::HttpResult(int(tys), None)), tys),
            Some(int(tys)),
        );
        assert_eq!(peel_to_http_result(int(tys), tys), None);
    }

    // -- maybe_auto_lift ---------------------------------------------------

    #[test]
    fn maybe_auto_lift_lifts_into_expected_effect() {
        let tys = &Types::new();
        // T lifts to Effect[T] when expected is Effect[T] and T is not effectful.
        let expected = tys.intern(Ty::Effect(int(tys)));
        let lifted = maybe_auto_lift(Some(int(tys)), Some(expected), tys);
        assert_eq!(lifted, Some(tys.intern(Ty::Effect(int(tys)))));
    }

    #[test]
    fn maybe_auto_lift_leaves_non_matching_alone() {
        let tys = &Types::new();
        // Already Effect[_]: untouched.
        let expected = tys.intern(Ty::Effect(int(tys)));
        assert_eq!(
            maybe_auto_lift(Some(tys.intern(Ty::Effect(int(tys)))), Some(expected), tys),
            Some(tys.intern(Ty::Effect(int(tys)))),
        );
        // Expected not an Effect: untouched.
        assert_eq!(
            maybe_auto_lift(Some(int(tys)), Some(int(tys)), tys),
            Some(int(tys))
        );
        // None type: untouched.
        assert_eq!(maybe_auto_lift(None, Some(expected), tys), None);
    }

    // -- const_literal -----------------------------------------------------

    #[test]
    fn const_literal_extracts_literals() {
        assert!(matches!(
            const_literal(&expr(ExprKind::int_lit(7))),
            Some(ConstLit::Int(7)),
        ));
        assert!(matches!(
            const_literal(&expr(ExprKind::BoolLit(true))),
            Some(ConstLit::Bool(true)),
        ));
        assert!(matches!(
            const_literal(&expr(ExprKind::StrLit("hi".into(), None))),
            Some(ConstLit::Str(s)) if s == "hi",
        ));
        assert!(matches!(
            const_literal(&expr(ExprKind::FloatLit {
                value: 1.5,
                lexeme: "1.5".into(),
            })),
            Some(ConstLit::Float(_)),
        ));
        // Unary-neg on an int literal folds.
        let neg = expr(ExprKind::UnaryOp(
            UnaryOp::Neg,
            Box::new(expr(ExprKind::int_lit(3))),
        ));
        assert!(matches!(const_literal(&neg), Some(ConstLit::Int(-3))));
    }

    #[test]
    fn const_literal_rejects_non_literals() {
        assert!(const_literal(&expr(ExprKind::Ident(ident("x")))).is_none());
    }

    // -- eval_predicate ----------------------------------------------------

    #[test]
    fn eval_predicate_int_and_float() {
        assert!(eval_predicate(&PredKind::NonNegative, &ConstLit::Int(0)));
        assert!(!eval_predicate(&PredKind::NonNegative, &ConstLit::Int(-1)));
        assert!(eval_predicate(&PredKind::Positive, &ConstLit::Int(1)));
        assert!(!eval_predicate(&PredKind::Positive, &ConstLit::Int(0)));
        assert!(eval_predicate(&in_range(1, 10), &ConstLit::Int(5),));
        assert!(!eval_predicate(&in_range(1, 10), &ConstLit::Int(11),));
    }

    #[test]
    fn eval_predicate_string() {
        assert!(eval_predicate(
            &PredKind::MinLength(2),
            &ConstLit::Str("ab".into()),
        ));
        assert!(!eval_predicate(
            &PredKind::MinLength(3),
            &ConstLit::Str("ab".into()),
        ));
        assert!(eval_predicate(
            &PredKind::NonEmpty,
            &ConstLit::Str("x".into()),
        ));
        assert!(!eval_predicate(
            &PredKind::NonEmpty,
            &ConstLit::Str(String::new()),
        ));
        assert!(eval_predicate(
            &PredKind::Matches("[a-z]+".into()),
            &ConstLit::Str("abc".into()),
        ));
        assert!(!eval_predicate(
            &PredKind::Matches("[a-z]+".into()),
            &ConstLit::Str("ABC".into()),
        ));
    }

    #[test]
    fn eval_predicate_base_mismatch_is_vacuously_true() {
        // SURPRISING (pinned as-is): a predicate/literal base mismatch returns
        // `true` — base/predicate mismatch is a declaration-time error reported
        // elsewhere, not by construction-time eval.
        assert!(eval_predicate(&PredKind::MinLength(5), &ConstLit::Int(0),));
    }

    // -- literal_matches_base ----------------------------------------------

    #[test]
    fn literal_matches_base_pairs() {
        assert!(literal_matches_base(&ConstLit::Int(1), BaseType::Int));
        assert!(literal_matches_base(
            &ConstLit::Str("x".into()),
            BaseType::String,
        ));
        assert!(!literal_matches_base(&ConstLit::Int(1), BaseType::String));
        assert!(!literal_matches_base(&ConstLit::Unit, BaseType::Int));
    }

    // -- type_decl_base / type_decl_refinement -----------------------------

    #[test]
    fn type_decl_base_refined_vs_record() {
        let refined = refined_decl("Age", BaseType::Int, None);
        assert_eq!(type_decl_base(&refined), Some(BaseType::Int));
        assert_eq!(type_decl_base(&record_decl("Pt")), None);
    }

    #[test]
    fn type_decl_refinement_present_vs_absent() {
        let with = refined_decl(
            "Age",
            BaseType::Int,
            Some(refinement(vec![PredKind::Positive])),
        );
        assert!(type_decl_refinement(&with).is_some());
        let without = refined_decl("Raw", BaseType::Int, None);
        assert!(type_decl_refinement(&without).is_none());
        assert!(type_decl_refinement(&record_decl("Pt")).is_none());
    }

    // -- check_*_refinement_consistency ------------------------------------

    #[test]
    fn int_refinement_consistency() {
        // Consistent: 1..=10 with Positive — no error.
        let mut errs = vec![];
        check_int_refinement_consistency(
            &refinement(vec![PredKind::Positive, in_range(1, 10)]),
            &mut errs,
        );
        assert!(errs.is_empty());
        // Inconsistent: InRange(10, 1) is empty → exactly one error.
        let mut errs = vec![];
        check_int_refinement_consistency(&refinement(vec![in_range(10, 1)]), &mut errs);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].category, "bynk.types.empty_refinement");
    }

    #[test]
    fn float_refinement_consistency() {
        // Consistent range.
        let mut errs = vec![];
        check_float_refinement_consistency(
            &refinement(vec![PredKind::InRangeF(fbound(0.0), fbound(1.0))]),
            &mut errs,
        );
        assert!(errs.is_empty());
        // Empty: 5.0..=1.0 → one error.
        let mut errs = vec![];
        check_float_refinement_consistency(
            &refinement(vec![PredKind::InRangeF(fbound(5.0), fbound(1.0))]),
            &mut errs,
        );
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].category, "bynk.types.empty_refinement");
        // Degenerate-but-exclusive: Positive with InRangeF(0.0, 0.0) → lo==hi
        // and lo_exclusive → one error.
        let mut errs = vec![];
        check_float_refinement_consistency(
            &refinement(vec![
                PredKind::Positive,
                PredKind::InRangeF(fbound(0.0), fbound(0.0)),
            ]),
            &mut errs,
        );
        assert_eq!(errs.len(), 1);
    }

    #[test]
    fn string_refinement_consistency() {
        // Consistent: MinLength(1), MaxLength(10).
        let mut errs = vec![];
        check_string_refinement_consistency(
            &refinement(vec![PredKind::MinLength(1), PredKind::MaxLength(10)]),
            &mut errs,
        );
        assert!(errs.is_empty());
        // min > max → one error.
        let mut errs = vec![];
        check_string_refinement_consistency(
            &refinement(vec![PredKind::MinLength(10), PredKind::MaxLength(2)]),
            &mut errs,
        );
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].category, "bynk.types.empty_refinement");
        // Conflicting exact lengths → TWO errors (pinned as-is): the explicit
        // `Length(3)`/`Length(5)` conflict push, *plus* the subsequent
        // min_len(5) > max_len(3) empty-range push (each `Length` clamps both
        // bounds to itself).
        let mut errs = vec![];
        check_string_refinement_consistency(
            &refinement(vec![PredKind::Length(3), PredKind::Length(5)]),
            &mut errs,
        );
        assert_eq!(errs.len(), 2);
        assert!(
            errs.iter()
                .all(|e| e.category == "bynk.types.empty_refinement")
        );
    }

    /// R12.2/T1.8: `NonEmpty` folds to `MinLength(1)` in `contract::canon_predicate`,
    /// so the two spellings are the same refinement. A strictly *tighter* receiver
    /// still fails (T1.8's `1021_refined_boundary_mismatch`); since #2802 a
    /// strictly tighter *sender* is admitted.
    #[test]
    fn refinements_match_treats_non_empty_and_min_length_one_as_equal() {
        let s = BaseType::String;
        let a = refinement(vec![PredKind::NonEmpty]);
        let b = refinement(vec![PredKind::MinLength(1)]);
        assert!(refinements_match(s, Some(&a), Some(&b)));
        let c = refinement(vec![PredKind::MinLength(2)]);
        assert!(!refinements_match(s, Some(&a), Some(&c)));
        assert!(refinements_match(s, Some(&c), Some(&a)));
    }

    /// #2802: one row of the entailment table per assertion.
    #[test]
    fn refinements_match_admits_a_stronger_sender() {
        let s = BaseType::String;
        let max = |n| refinement(vec![PredKind::MaxLength(n)]);
        assert!(refinements_match(s, Some(&max(4)), Some(&max(8))));
        assert!(!refinements_match(s, Some(&max(8)), Some(&max(4))));
        let len3 = refinement(vec![PredKind::Length(3)]);
        let both = refinement(vec![PredKind::MinLength(1), PredKind::MaxLength(8)]);
        assert!(refinements_match(s, Some(&len3), Some(&both)));
        // Unrefined: anything entails the empty conjunction, nothing entails a refinement.
        assert!(refinements_match(s, Some(&max(4)), None));
        assert!(!refinements_match(s, None, Some(&max(4))));
        let i = BaseType::Int;
        let pos = refinement(vec![PredKind::Positive]);
        let nn = refinement(vec![PredKind::NonNegative]);
        assert!(refinements_match(i, Some(&pos), Some(&nn)));
        assert!(!refinements_match(i, Some(&nn), Some(&pos)));
    }

    // -- numeric_mix -------------------------------------------------------

    #[test]
    fn numeric_mix_int_float_pairs() {
        assert!(numeric_mix(Some(BaseType::Int), Some(BaseType::Float)));
        assert!(numeric_mix(Some(BaseType::Float), Some(BaseType::Int)));
        assert!(!numeric_mix(Some(BaseType::Int), Some(BaseType::Int)));
        assert!(!numeric_mix(Some(BaseType::Float), Some(BaseType::Float)));
        assert!(!numeric_mix(None, Some(BaseType::Int)));
    }
}

/// The shape accessors on [`Ty`] (`as_option`, `as_list`, `as_effect`, `as_result`,
/// `scalar_base`): each answers for the variant it names and `None` for every other.
#[cfg(test)]
mod ty_accessor_tests {
    use super::*;

    #[test]
    fn each_shape_accessor_answers_only_for_its_own_variant() {
        let tys = Types::new();
        let int = tys.intern(Ty::Base(BaseType::Int));
        let string = tys.intern(Ty::Base(BaseType::String));
        let option = Ty::Option(int);
        let list = Ty::List(int);
        let effect = Ty::Effect(int);
        let result = Ty::Result(int, string);

        assert_eq!(option.as_option(), Some(int));
        assert_eq!(list.as_list(), Some(int));
        assert_eq!(effect.as_effect(), Some(int));
        assert_eq!(result.as_result(), Some((int, string)));

        for other in [&list, &effect, &result, &Ty::Unit, &Ty::Base(BaseType::Int)] {
            assert_eq!(other.as_option(), None);
        }
        for other in [&option, &effect, &result, &Ty::Set(int), &Ty::Unit] {
            assert_eq!(other.as_list(), None);
        }
        for other in [&option, &list, &result, &Ty::Query(int), &Ty::Unit] {
            assert_eq!(other.as_effect(), None);
        }
        for other in [&option, &list, &effect, &Ty::Map(int, string), &Ty::Unit] {
            assert_eq!(other.as_result(), None);
        }
    }

    #[test]
    fn scalar_base_reads_base_refined_and_opaque_but_not_records_or_sums() {
        let named = |kind| Ty::Named {
            name: "T".to_string(),
            kind,
            args: vec![],
        };
        assert_eq!(
            Ty::Base(BaseType::String).scalar_base(),
            Some(BaseType::String)
        );
        assert_eq!(
            named(NamedKind::Refined(BaseType::Int)).scalar_base(),
            Some(BaseType::Int)
        );
        assert_eq!(
            named(NamedKind::Opaque(BaseType::Bytes)).scalar_base(),
            Some(BaseType::Bytes)
        );
        assert_eq!(named(NamedKind::Record).scalar_base(), None);
        assert_eq!(named(NamedKind::Sum).scalar_base(), None);
        assert_eq!(Ty::Unit.scalar_base(), None);
        // `base` is the same question minus the opaque case, which does not widen.
        assert_eq!(named(NamedKind::Opaque(BaseType::Bytes)).base(), None);
    }
}
