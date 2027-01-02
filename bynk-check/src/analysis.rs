//! The project-level analysis entry point (P4.1, #1115): discovery
//! (`bynk-project`) → parse → resolve → check, returning the `bynk-ide`-facing
//! analogue of `bynk-emit`'s `ProjectAnalysis` — without ever emitting.
//!
//! `bynk-ide` is repointed at [`analyse_project`] as of P4.2 (#1122) —
//! `bynk_driver::project::analyse_project_with` was no longer reachable from
//! `bynk-ide` from that point on (it had no `bynk-emit` dependency left).
//! This entry point is what every real caller uses; #1541 deleted
//! `analyse_project_with` and its single-tree wrapper `analyse_project`
//! outright once nothing but `bynk-check/tests/differential_analysis.rs`'s
//! own comparison still called them — that fixture is now a golden test of
//! this entry point alone, not a differential against the retired one.
//!
//! ## The residual gap
//!
//! This entry point was diagnostically faithful to `bynk-emit`'s
//! `run_checks`'s `Mode::Analyse` arm **minus seven categories** of
//! whole-project checking at P4.2 (recorded on the tracking issue's own
//! scope-correction comments, not silently assumed). Categories 2, 3, 4 and 6
//! closed at P5.0/P5.1/P5.2 (`design/tracks/semantics-in-the-checker.md` §6)
//! — [`crate::project_model::phase_messages_bundles`]/
//! [`crate::project_model::phase_locale_bundle_ambiguity`]/
//! [`crate::project_model::phase_event_subscriptions`]/
//! [`crate::project_model::phase_function_type_boundaries`] are now called
//! from [`analyse_project`] at the same points `run_checks` calls them.
//! Categories 1 and 5 closed at P5.3, structurally rather than observably —
//! both were already unreachable from the editor before P4.2 even shipped,
//! so porting them changed nothing observable. Category 7 closed at P5.4, the
//! last of the seven and the one this doc comment's own author flagged as
//! needing more care (§9 of the design doc) — see below. All seven
//! categories are now closed:
//!
//! 1. ~~Schema-registry reconciliation~~ — **closed at P5.3**.
//!    [`crate::schema_registry::reconcile`] is now called from
//!    [`analyse_project`], right after [`crate::project_model::phase_validate_providers`]
//!    (the same relative point `run_checks` calls it). Unreachable on this
//!    path until #2081, which gave [`analyse_project`] a `schema_lock`
//!    argument: the LSP pre-reads `bynk.schema.lock` and passes it in, so a
//!    non-additive change now reaches the editor as it reaches `bynk check`.
//! 2. ~~`messages` bundle validation~~ — **closed at P5.0**, see above.
//! 3. ~~Locale bundle ambiguity~~ — **closed at P5.0**, see above.
//! 4. ~~Event-subscription validation~~ — **closed at P5.1**, see above.
//! 5. ~~Platform-lock enforcement~~ — **closed at P5.3**.
//!    [`crate::project_model::phase_platform_lock`] is now called from
//!    [`analyse_project`], right after the per-unit compose/check loop (the
//!    same relative point `run_checks` calls it, gated the same way on a
//!    clean error sink so far). Still unreachable on this path, for the same
//!    reason as before the relocation: `analyse_project` hardcodes
//!    `Platform::default()` (Cloudflare) and `BuildTarget::Bundle`, and
//!    `bynk.cloudflare` is the only platform-native unit that exists
//!    (`firstparty::platform_of`) — so `lock_violation` can never find a
//!    native platform disagreeing with the selected one, for any project, on
//!    this path. No fixture can observe this category regressing (or
//!    improving) because it never fired through this path to begin with, both
//!    before and after this relocation.
//! 6. ~~Function-type-boundary checks~~ — **closed at P5.2**. Formerly reached,
//!    in `bynk-emit`, only through `phase_group`'s optional boundary-check
//!    hook (`Some` from `run_checks`, `None` here); the hook is gone —
//!    [`crate::project_model::phase_group`] now calls
//!    [`crate::project_model::phase_function_type_boundaries`] directly, at
//!    the exact point the hook used to fire, so both callers see it in the
//!    same diagnostic-ordering position as before.
//! 7. ~~Test/integration-suite processing~~
//!    (`process_tests`/`process_integration_tests`) — **closed at P5.4**.
//!    Unlike categories 2-6, these run *unconditionally* in `run_checks`, in
//!    `Mode::Analyse` too, and push into the same shared error sink (`bynk-emit`'s own
//!    `check_project_reports_a_test_body_error_past_an_earlier_structural_error`
//!    pins a `bynk.types.let_annotation_mismatch` originating inside a
//!    `suite`/`test integration` body). The two functions were emission-coupled
//!    (`Document`, `RunnableTest`, `ImportExt`, `contracts`, a shared
//!    `emitted_barrels` set) deeply enough that P5.4 split them at the
//!    check/emit boundary rather than porting the whole thing: their checking
//!    half relocated to [`crate::test_suites::phase_test_bodies`]/
//!    [`crate::test_suites::phase_integration_bodies`], now called from
//!    [`analyse_project`] right after the per-unit compose/check loop (the
//!    same relative point `run_checks` calls the originals, unconditionally —
//!    unlike categories 2-6, neither is gated on a clean error sink), while
//!    emission itself stays in `bynk-driver::project::tests_emit`, which now
//!    calls the relocated checking phase too rather than duplicating it. Both
//!    functions still take `&mut RefSink`, so every binding edge inside a
//!    `.bynk` suite file is populated here again too — go-to-definition
//!    inside a test file works through this entry point once more.
//!
//! Emission itself is orthogonal rather than a gap: this entry point never
//! emits, by construction (it has no `BuildTarget`/`ImportExt`/`contracts`
//! concept at all), so there is no diagnostic-agreement question to ask of it.
//!
//! A fixture that exercises none of the seven categories above saw identical
//! diagnostics from this entry point and from `analyse_project_with` while
//! both existed — that is why `bynk-check/tests/differential_analysis.rs`'s
//! clean/broken golden cases still avoid all seven (#1541 retired the
//! comparison, not the fixture shape). A third case
//! (`new_entry_point_reports_a_test_bodys_own_type_error`, renamed from
//! `new_entry_point_omits_test_body_diagnostics` at #1541) pinned category
//! 7's divergence directly; now that P5.4 closed it, that test pins parity
//! with what `analyse_project_with` used to report instead (see its own doc
//! comment).
//!
//! ## Two sites outside the seven-category accounting
//!
//! `bynk-check/src/analysis.rs`'s own seven categories were `run_checks`'s
//! whole-project checks; two more registered diagnostics were still
//! constructed in `bynk-emit` and outside that accounting, found and closed
//! at P5.5 (`design/tracks/semantics-in-the-checker.md` §6, §9):
//!
//! - `bynk.project.schema_registry_corrupt` — a malformed on-disk
//!   `bynk.schema.lock`. [`crate::schema_registry::parse_or_diagnose`] now
//!   constructs it. Reachable from this entry point since #2081, under the
//!   caller's `SchemaLock::On`, same as category 1.
//! - `bynk.secrets.computed_name` — see
//!   [`crate::project_model::phase_secrets_computed_name`]'s own doc. Unlike
//!   the seven categories (scoped and confirmed live gaps or confirmed
//!   gap-in-name-only by this settling pass), this one's reachability from
//!   *this* entry point was still open at settling time — §9 named it a risk
//!   rather than a scoped item. It resolved the same way categories 1 and 5
//!   did: gap-in-name-only, since `run_checks`'s own gate
//!   (`target == BuildTarget::Workers`) can never pass against this entry
//!   point's hardcoded `BuildTarget::Bundle`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::capability_paths::FileCapabilityPaths;
use crate::check_pipeline::{
    CrossContextViewsCache, check_file_core, prepare_unit_check_ctx, record_analyse_types,
};
use crate::checker::Types;
use crate::expr_types::{ExprTypeSink, FileExprTypes};
use crate::firstparty::Platform;
use crate::hints::{FileHints, HintSink};
use crate::index::{ProjectIndex, RefSink};
use crate::locals::{FileLocals, LocalsSink};
use crate::project_model::{
    self, ErrorSink, UnitInfo, assemble_unit_info, close_reachable_types, collect_unit_methods,
    compose_unit_symbols, merge_consumed_exports, normalize_service_defaults,
};
use crate::requirements::{FileRequirements, RequirementSink};
use crate::symbols::{ConsumedType, assemble_index, build_cross_context_info};
use crate::unparsed::UnparsedAttribution;
use bynk_project::{AttributedError, ParsedFile, Roots, SchemaLock, UnitKind};
use bynk_syntax::ast::{AgentDecl, ServiceDecl, TypeDecl};

/// #846: the per-unit slice of resolution the sequence-diagram classifier
/// needs — see [`ProjectAnalysis::sequence_info`]. Moved verbatim (Decision
/// C, #1115) from `bynk-emit/src/project/diagnostics.rs`.
#[derive(Debug, Clone, Default)]
pub struct ContextSequenceInfo {
    pub cross_context: crate::resolver::CrossContextInfo,
    pub agents: HashMap<String, Arc<AgentDecl>>,
    /// Parameter names for the calls and constructors the sequence model can
    /// classify. Keys are private to the IDE model; unresolved or ambiguous
    /// names are intentionally absent.
    pub argument_names: HashMap<String, Vec<String>>,
    /// #4768: the project functions a handler's body can call, for the sequence model to walk
    /// into: for the context itself and every commons it reaches through `uses`, the scope a
    /// call in that unit's code resolves in, keyed by the unit's name. Never std or a dependency
    /// package's functions, and never a method (a method needs its receiver's type).
    pub helpers: HashMap<String, Arc<HelperScope>>,
}

/// #4768: a unit's callable project functions, by the spelling a call to one is written with:
/// `f` for its own functions and a `uses`'d commons' public ones, `Y.f` through an alias,
/// `lib.y.f` through the commons' own path, and `g` for `uses lib.y { f as g }`.
pub type HelperScope = HashMap<String, Arc<HelperFn>>;

/// #4768: a project function the sequence model can walk into.
#[derive(Debug, Clone)]
pub struct HelperFn {
    /// The unit that declares it.
    pub unit: String,
    /// The project-relative file it is declared in: its body's spans are in that file.
    pub file: PathBuf,
    pub decl: Arc<bynk_syntax::ast::FnDecl>,
}

/// #855: the per-unit slice of resolution the wire-contract peek needs —
/// see [`ProjectAnalysis::boundary_info`]. A sibling of
/// [`ContextSequenceInfo`], not a field on it: that struct is named and
/// documented for #846, and this is a separate retained table serving a
/// separate query (hover/panel over a single handler's boundary, not the
/// sequence-diagram classifier). Moved verbatim (Decision C, #1115).
#[derive(Debug, Clone, Default)]
pub struct ContextBoundaryInfo {
    /// `contract_types_for` (#2073): the unit's own declared types, the types
    /// of every commons it `uses` and those of the contexts it consumes — the
    /// same table `own_contract_hashes` hashes through, so the peek's hash and
    /// the emitted `X-Bynk-Contract` constant cannot disagree.
    pub types: HashMap<String, Arc<TypeDecl>>,
    pub services: HashMap<String, ServiceDecl>,
    pub agents: HashMap<String, Arc<AgentDecl>>,
    /// #3386: the unit's actors, so a document can describe the credential a route needs.
    pub actors: HashMap<String, bynk_syntax::ast::ActorDecl>,
    /// The project functions a handler of this unit can call, as [`ContextSequenceInfo::helpers`]
    /// holds them, so the wire-contract walk can follow a call into a function that answers
    /// an `HttpResult`.
    pub helpers: HashMap<String, Arc<HelperScope>>,
}

/// Where a unit in [`ProjectAnalysis::type_info`] originates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum UnitOrigin {
    /// Declared by the project itself.
    #[default]
    Project,
    /// Declared by a dependency package (`org/package`).
    Package(String),
    /// A toolchain-injected first-party (std) unit, such as `bynk`.
    Std,
}

/// Project-wide declared types, for tooling that builds a domain model.
/// Unlike `ContextBoundaryInfo::types`, this table contains only declarations
/// owned by the unit: imported types and synthetic consumed types are absent.
#[derive(Debug, Clone, Default)]
pub struct UnitTypeInfo {
    pub kind: Option<UnitKind>,
    pub origin: UnitOrigin,
    pub types: HashMap<String, Arc<TypeDecl>>,
    pub events: HashMap<String, bynk_syntax::ast::EventDecl>,
    pub agents: HashMap<String, Arc<AgentDecl>>,
    /// Each type name this unit can write (its own, those `uses` and `consumes` bring in, under
    /// the spelling it reads them by: an alias `Y.Status` or a rename `YStatus`) to the id
    /// (`unit.Name`) of the type that spelling resolves to. The checker's own resolution, kept
    /// so a model never re-derives it from text. Empty for a unit that did not check.
    pub scope: HashMap<String, String>,
}

/// v0.24: the analyse-mode result — every discovered file's analysed text
/// snapshot (positions must convert against the text that was analysed, not
/// a newer buffer) plus the attributed diagnostics. Moved verbatim (Decision
/// C, #1115) from `bynk-emit/src/project/diagnostics.rs`; `bynk-emit`
/// re-exports this type at its old path (`bynk_driver::project::ProjectAnalysis`)
/// so `bynk-ide`'s existing destructuring needs no field-by-field rewrite.
pub struct ProjectAnalysis {
    /// `(project-relative source path, analysed text)` for every file read,
    /// including clean files (the LSP needs them to clear diagnostics).
    pub snapshots: Vec<(PathBuf, String)>,
    pub errors: Vec<AttributedError>,
    /// v0.25 (ADR 0053): the project-wide binding index. Empty when the
    /// pipeline bails before resolution (discovery/parse failures).
    pub index: ProjectIndex,
    /// v0.27 (ADR 0056): per-file inferred-type inlay hints — `(binding-name
    /// span, label)`, span-ordered, harvested from the checker's binding
    /// sites. Empty for files the pipeline never type-checked.
    pub hints: FileHints,
    /// v0.30.2 (ADR 0063): per-file expression types — `(expr span, Ty)`,
    /// for `.`-member completion's and signature help's receiver typing.
    /// Recorded at every per-file exit of the check, clean or not: a file
    /// with errors still carries the best-effort partial types the checker
    /// computed for its other expressions (ADR 0094, which lifted ADR 0063's
    /// clean-file ceiling — see [`record_analyse_types`]).
    /// Empty for files the pipeline never type-checked and for synthetic
    /// files (muted).
    pub expr_types: FileExprTypes,
    /// T3.6b (R4.1): the intern table every `TyId` in `expr_types` resolves
    /// against — one table shared across the whole analysis.
    pub ty_intern: Arc<Types>,
    /// v0.31 (ADR 0064): per-file local bindings with their scope ranges —
    /// `let`/`let <-`, fn/handler/lambda params — for the scope-at-offset
    /// query backing locals completion + navigation. Synthetic files muted.
    pub locals: FileLocals,
    /// v0.99: per-file capability-requirement ledger — every
    /// capability-consuming site (direct call, store op), covered or not,
    /// with its provenance. Empty for files the pipeline never type-checked,
    /// and for synthetic/test files (muted).
    pub requirements: FileRequirements,
    /// #2469: per-file capability paths — for each `given` entry, the shortest
    /// chain to the capability's use, and the facts the full set is computed
    /// from on demand. Muted like `requirements`.
    pub capability_paths: FileCapabilityPaths,
    /// Slice 6b (ADR 0095): qualified unit name → the project source file(s)
    /// that comprise it, in discovery order. Excludes synthetic
    /// (toolchain-injected) units; empty when the pipeline bails before the
    /// checker.
    pub unit_sources: HashMap<String, Vec<PathBuf>>,
    /// #846: qualified context/adapter unit name → the cross-context and
    /// agent tables needed to classify a handler call as a lifeline for the
    /// sequence-diagram query. Only contexts/adapters have an entry; empty
    /// when the pipeline bails before the checker.
    pub sequence_info: HashMap<String, ContextSequenceInfo>,
    /// #3583: event emitters/subscribers, each handler's resolved `given`, and the
    /// suites' `stub`s, for `bynk/architectureModel`'s `events` and `uses` sections.
    pub architecture_facts: crate::architecture_facts::ArchitectureFacts,
    /// #855: qualified context/adapter unit name → the combined type table
    /// and per-context service/agent tables the wire-contract peek needs.
    /// Only contexts/adapters have an entry; empty when the pipeline bails
    /// before the checker.
    pub boundary_info: HashMap<String, ContextBoundaryInfo>,
    /// #4502: the column mapping of each `Analytics` instance written with `writeValue`, keyed
    /// `<unit>.<Instance>`, for the editor's hover on a written field's column and the completion
    /// of a typed read's fields. Empty when no unit writes a typed point.
    pub analytics:
        std::collections::BTreeMap<String, bynk_project::schema_registry::AnalyticsEntry>,
    /// #848: qualified unit name → its doc-comment intra-doc-link search
    /// order — itself first, then its `uses` targets, then its `consumes`
    /// targets, in that order. Empty when the pipeline bails before the
    /// checker.
    pub doc_scope: HashMap<String, Vec<String>>,
    /// #2467: what the contract-diff view lists. See [`ContractDiff`].
    pub contract_diff: ContractDiff,
    /// Qualified unit name -> the declarations owned by that unit.
    pub type_info: HashMap<String, UnitTypeInfo>,
}

/// #2467: the boundary changes since `bynk.schema.lock`, and the contract
/// hashes the project provides now, for the editor's "Show Contract Diff".
///
/// `changes` is [`crate::schema_registry::diff_against_lock`], a report of
/// the verdicts the lock reconciliation itself reaches, never a second
/// classifier. It is empty under [`SchemaLock::Off`] and when the lock is
/// corrupt (the corruption is already a diagnostic).
///
/// `services` is each context's own `on call` contract hash per service
/// ([`crate::contract::own_contract_hashes`], what the deploy gate compares
/// with the ledger). Hashes say *whether* a contract moved, not whether the
/// move is breaking; `ProvidedContracts::shapes` carries the structure the
/// compatibility classifier (`contract_compat`, #2485) needs for that.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContractDiff {
    /// What reading `bynk.schema.lock` gave.
    pub lock: LockState,
    pub changes: Vec<crate::schema_registry::BoundaryChange>,
    /// Live event and agent keys that exist in `bynk.schema.lock`, independent
    /// of whether their shape changed in this round.
    pub locked_events: BTreeSet<String>,
    pub locked_agents: BTreeSet<String>,
    /// #3688: the version the lock records for each locked event (its `@schema`) and agent class
    /// (its state version), by key, changed or not.
    pub event_versions: std::collections::BTreeMap<String, i64>,
    pub agent_versions: std::collections::BTreeMap<String, i64>,
    /// Qualified context name → what it provides now.
    pub services: std::collections::BTreeMap<String, ProvidedContracts>,
    /// #4987/#5021/#5022: what the round's parse failures could be hiding: a recorded class or
    /// service in a declaration recovery skipped, or in a file that yielded no unit.
    pub unparsed: UnparsedAttribution,
    /// #5022: a Worker (by directory, as `bynk.deploy.lock` keys it) that a file with a broken unit
    /// header could belong to, with the project-relative paths of those files. A live Worker no
    /// current context maps to is `unknown`, not removed, when it is here.
    pub unparsed_workers: std::collections::BTreeMap<String, Vec<PathBuf>>,
}

impl ContractDiff {
    /// #4987: the lock read, and the round's changes against it; `unparsed` says which recorded classes
    /// the project's parse failures account for, which are `unknown` and not removed.
    fn record_changes(
        &mut self,
        lock: &bynk_project::schema_registry::SchemaRegistry,
        (tables, uses): (
            &HashMap<String, crate::symbols::UnitTable>,
            &HashMap<String, Vec<String>>,
        ),
        unparsed: &UnparsedAttribution,
    ) {
        self.record_lock(lock);
        self.changes = crate::schema_registry::diff_against_lock_with(lock, tables, uses, unparsed);
    }

    /// #4987: the round's empty diff, carrying what its parse failures could be hiding, for the lock
    /// reconcile and for the readers of the diff (#5021, #5022).
    fn of_round(
        parsed: &[ParsedFile],
        broken: &crate::project_model::BrokenDeclNames,
        errors: &crate::project_model::ErrorSink,
        trees: &[(PathBuf, PathBuf)],
    ) -> Self {
        Self {
            unparsed: UnparsedAttribution::of_round(parsed, broken, errors, trees),
            ..Self::default()
        }
    }

    /// #5022: record which Workers the files with a broken unit header could belong to, through the
    /// layout the contexts are placed by (a context in a `[workers]` group is in the group's Worker).
    fn record_unparsed_workers(&mut self, layout: &bynk_project::worker_layout::WorkerLayout) {
        for (path, units) in self.unparsed.unitless_candidate_units() {
            for unit in units {
                let files = self.unparsed_workers.entry(layout.dir(&unit)).or_default();
                if !files.contains(&path) {
                    files.push(path.clone());
                }
            }
        }
    }

    /// The lock was read: note it, and which events and agents it holds, whether or not their
    /// shape changed this round.
    fn record_lock(&mut self, lock: &bynk_project::schema_registry::SchemaRegistry) {
        self.lock = LockState::Read;
        self.locked_events = lock.event_keys().into_iter().collect();
        self.locked_agents = lock.agent_keys().into_iter().collect();
        self.event_versions = lock.event_versions();
        self.agent_versions = lock.agent_versions();
    }
}

/// What the analysis found when it read `bynk.schema.lock`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LockState {
    /// No lock (`SchemaLock::Off`): nothing to compare with.
    #[default]
    Absent,
    /// A lock that does not parse (already reported as
    /// `bynk.project.schema_registry_corrupt`).
    Unreadable,
    Read,
}

/// One context's own `on call` contracts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProvidedContracts {
    /// The context's Worker, as `bynk.deploy.lock` keys it: its directory
    /// ([`bynk_project::worker_layout::WorkerLayout::dir`]), the group's key for
    /// a member.
    pub worker: String,
    /// Service → contract hash.
    pub hashes: std::collections::BTreeMap<String, String>,
    /// #2485: service → the structured shape behind that hash
    /// ([`crate::contract_compat::ServiceShape::to_text`]), so a changed hash
    /// can be classified as compatible or breaking against the shape the
    /// ledger recorded.
    pub shapes: std::collections::BTreeMap<String, String>,
}

/// The `ProjectAnalysis` shape for every "bailed before the checker ran"
/// exit — discovery/file-conflict/parse failures. Factored out so the three
/// early-return sites in [`analyse_project`] agree by construction, the same
/// role `RunChecks::Bailed` plays in `bynk-emit`'s `run_checks`.
fn bailed(
    errors: ErrorSink,
    snapshots: Vec<(PathBuf, String)>,
    mut hints: HintSink,
    mut locals: LocalsSink,
    mut exprs: ExprTypeSink,
    mut requirements: RequirementSink,
    tys: &Arc<Types>,
) -> ProjectAnalysis {
    ProjectAnalysis {
        snapshots,
        // ADR 0117: the LSP renders warnings alongside errors (severity is
        // applied downstream), so analyse surfaces the full diagnostic list.
        errors: errors.into_all(),
        index: ProjectIndex::default(),
        hints: hints.take_files(),
        locals: locals.take_files(),
        expr_types: exprs.take_files(),
        ty_intern: Arc::clone(tys),
        capability_paths: requirements.take_paths(),
        requirements: requirements.take_files(),
        unit_sources: HashMap::new(),
        sequence_info: HashMap::new(),
        architecture_facts: Default::default(),
        boundary_info: HashMap::new(),
        analytics: Default::default(),
        doc_scope: HashMap::new(),
        contract_diff: ContractDiff::default(),
        type_info: HashMap::new(),
    }
}

/// What [`check_file_core`] reads for every file of one unit, bundled: the unit's
/// composed symbol space and prelude. [`crate::check_pipeline::file_check_digest`]
/// hashes the same list.
struct UnitCheckInputs<'a> {
    name: &'a str,
    kind: UnitKind,
    unit_info: &'a BTreeMap<String, UnitInfo>,
    combined_types: &'a HashMap<String, Arc<TypeDecl>>,
    combined_fns: &'a HashMap<String, Arc<bynk_syntax::ast::FnDecl>>,
    combined_methods: &'a HashMap<String, crate::resolver::MethodTable>,
    local_names: &'a HashSet<String>,
    local_methods_for_type: &'a HashMap<String, Vec<bynk_syntax::ast::FnDecl>>,
    consumed_types: &'a HashMap<String, ConsumedType>,
    imported_from: &'a HashMap<String, String>,
    ctx: &'a crate::check_pipeline::UnitCheckCtx,
    tys: &'a Arc<Types>,
}

/// A hash of what a unit's files say, folded into each file's digest.
fn unit_files_digest(indices: &[usize], parsed: &[ParsedFile]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for &i in indices {
        parsed[i].identity_path().hash(&mut h);
        parsed[i].source().hash(&mut h);
    }
    h.finish()
}

/// One file's output: replayed from `memo` when its digest is unchanged, checked
/// (and kept) otherwise. Without a memo it is just the check.
fn check_or_replay(
    memo: Option<&mut crate::memo::AnalysisMemo>,
    unit_files_digest: Option<u64>,
    inputs: &UnitCheckInputs<'_>,
    pf: &ParsedFile,
) -> crate::memo::FileRecord {
    let (Some(memo), Some(unit_files_digest)) = (memo, unit_files_digest) else {
        return check_one_file(inputs, pf);
    };
    let digest = crate::check_pipeline::file_check_digest(
        inputs.name,
        inputs.kind,
        pf,
        unit_files_digest,
        inputs.unit_info,
        inputs.combined_types,
        inputs.combined_fns,
        inputs.combined_methods,
        inputs.local_names,
        inputs.local_methods_for_type,
        inputs.consumed_types,
        inputs.imported_from,
        inputs.ctx,
        memo.decls_mut(),
    );
    let path = pf.identity_path();
    if let Some(record) = memo.lookup(&path, digest) {
        return record;
    }
    let record = check_one_file(inputs, pf);
    memo.store(path, digest, record.clone());
    record
}

/// Check one file into its own scratch sinks (#3243 S2.3), returning everything it
/// produced. Today's per-file unit of work; the memo keeps these between rounds.
fn check_one_file(inputs: &UnitCheckInputs<'_>, pf: &ParsedFile) -> crate::memo::FileRecord {
    let mut errors = ErrorSink::new();
    let mut refs = RefSink::new();
    let mut hints = HintSink::new();
    let mut locals = LocalsSink::new();
    let mut exprs = ExprTypeSink::new();
    let mut requirements = RequirementSink::new();
    let typed = check_file_core(
        inputs.name,
        inputs.kind,
        pf,
        inputs.unit_info,
        inputs.combined_types,
        inputs.combined_fns,
        inputs.combined_methods,
        inputs.local_names,
        inputs.local_methods_for_type,
        inputs.consumed_types,
        inputs.imported_from,
        inputs.ctx,
        &mut errors,
        &mut refs,
        &mut hints,
        &mut locals,
        &mut exprs,
        &mut requirements,
        inputs.tys,
    )
    .map(|crate::check_pipeline::FileCheckResult { typed, .. }| {
        // This entry point never emits — every clean file's exit is the
        // Analyse-mode one (record best-effort/final types, move on to the next
        // file). Mirrors `check_unit_files`'s own `mode == Mode::Analyse`
        // clean-path branch.
        record_analyse_types(
            &mut exprs,
            &pf.identity_path(),
            pf.is_synthetic(),
            &typed.expr_types,
        );
        Arc::new(typed)
    });
    crate::memo::FileRecord {
        errors,
        refs,
        hints,
        locals,
        exprs,
        requirements,
        typed,
    }
}

/// The `bynk-check`-native discovery→parse→resolve→check entry point (P4.1,
/// #1115) — see this module's own doc comment for the residual-gap
/// accounting against `bynk-emit`'s now-deleted (#1541) `analyse_project_with`.
/// Mirrored its call shape exactly where the two overlapped:
/// `BuildTarget::Bundle`-equivalent (this entry point has no build target at
/// all — it never emits), `Platform::default()`.
///
/// `schema_lock` (#2081) is `bynk.schema.lock`'s content, pre-read by the
/// caller exactly as `bynk check` pre-reads it (this crate reads no lock from
/// disk). Under [`SchemaLock::On`] every event is reconciled against it and a
/// non-additive change, a corrupt lock or a mismatched `@schema(N)` is
/// reported as the build reports it; under [`SchemaLock::Off`] reconciliation
/// is skipped. Nothing is written either way.
///
/// Identity is project-relative (ADR 0198): a file's `source_path` here is
/// unique across `include` roots, same as `analyse_project_with` used to be.
pub fn analyse_project(
    roots: &Roots,
    overlay: &HashMap<PathBuf, String>,
    schema_lock: &SchemaLock,
) -> ProjectAnalysis {
    // S3 (#1963): the project's `[unstable]` opt-in, read the way the build
    // reads it, so the editor and `bynk` agree about every file.
    let policy =
        crate::stability::StabilityPolicy::for_project(Some(roots.project_root()), overlay);
    analyse_project_with_policy(roots, overlay, policy, schema_lock)
}

/// [`analyse_project`] under a given [`crate::stability::StabilityPolicy`] —
/// how a test treats a shipped item as experimental, since none is yet.
pub fn analyse_project_with_policy(
    roots: &Roots,
    overlay: &HashMap<PathBuf, String>,
    policy: crate::stability::StabilityPolicy,
    schema_lock: &SchemaLock,
) -> ProjectAnalysis {
    analyse_project_inner(roots, overlay, policy, schema_lock, None, None)
}

/// [`analyse_project`] over a project held entirely in memory (#5088): `overlay`
/// holds every file, `discovered` lists each tree's `.bynk` files (one list per
/// [`Roots::trees`] entry, in order) in place of the disk walk, and no path
/// dependency is read: a project in memory has none, so a unit that `uses` a package from a
/// `[dependencies]` path does not resolve, and the type information of any unit in that state
/// is missing. `discovered` pairs with [`Roots::trees`] by position, so it has exactly one list
/// per tree. For the wasm module, which has no filesystem.
pub fn analyse_project_in_memory(
    roots: &Roots,
    overlay: &HashMap<PathBuf, String>,
    discovered: Vec<Vec<PathBuf>>,
    schema_lock: &SchemaLock,
) -> ProjectAnalysis {
    debug_assert_eq!(
        discovered.len(),
        roots.trees().len(),
        "one file list per tree, in the trees' order"
    );
    let policy =
        crate::stability::StabilityPolicy::for_project(Some(roots.project_root()), overlay);
    analyse_project_inner(roots, overlay, policy, schema_lock, None, Some(discovered))
}

/// [`analyse_project`] reusing `memo` (#3243 S2.3b): the language server's entry
/// point, via [`crate::memo::analyse_project_memoised`].
pub(crate) fn analyse_project_cached(
    roots: &Roots,
    overlay: &HashMap<PathBuf, String>,
    schema_lock: &SchemaLock,
    memo: &mut crate::memo::AnalysisMemo,
) -> ProjectAnalysis {
    let policy =
        crate::stability::StabilityPolicy::for_project(Some(roots.project_root()), overlay);
    memo.begin_round();
    let analysis =
        analyse_project_inner(roots, overlay, policy, schema_lock, Some(&mut *memo), None);
    memo.end_round();
    analysis
}

/// The per-context tables the editor queries resolve against: the sequence
/// view's cross-context info and the wire-contract peek's boundary info, plus
/// each context's provided contracts recorded on `contract_diff`.
fn per_unit_infos(
    kinds: &BTreeMap<String, UnitKind>,
    unit_tables: &HashMap<String, crate::symbols::UnitTable>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_flattened: &HashMap<String, HashMap<String, String>>,
    (layout, contract_diff, parsed): (
        &bynk_project::worker_layout::WorkerLayout,
        &mut ContractDiff,
        &[ParsedFile],
    ),
) -> (
    HashMap<String, ContextSequenceInfo>,
    HashMap<String, ContextBoundaryInfo>,
) {
    let mut sequence_info: HashMap<String, ContextSequenceInfo> = HashMap::new();
    let mut boundary_info: HashMap<String, ContextBoundaryInfo> = HashMap::new();
    let helper_scopes = helper_scopes(parsed, unit_tables);
    contract_diff.record_unparsed_workers(layout);
    for (name, kind) in kinds {
        if !matches!(kind, UnitKind::Context | UnitKind::Adapter) {
            continue;
        }
        let Some(table) = unit_tables.get(name) else {
            continue;
        };
        let mut cross_context = build_cross_context_info(
            name,
            unit_consumes,
            unit_consumes_aliases,
            unit_uses,
            unit_tables,
        );
        cross_context.flattened_caps = unit_flattened.get(name).cloned().unwrap_or_default();
        // Both infos share the table's `Arc`'d agents (#3243: no deep clone per info).
        let agents: HashMap<String, Arc<AgentDecl>> = table.agents.clone();
        let contract_types =
            crate::symbols::contract_types_for(name, unit_tables, unit_uses, unit_consumes).0;
        let argument_names =
            sequence_argument_names(name, table, &cross_context, &contract_types, unit_tables);
        let reachable = reachable_helper_scopes(name, unit_uses, &helper_scopes);
        sequence_info.insert(
            name.clone(),
            ContextSequenceInfo {
                cross_context,
                agents: agents.clone(),
                argument_names,
                helpers: reachable.clone(),
            },
        );
        // Recorded even when empty: a context that dropped its last `on call`
        // service still has a Worker whose live contracts it no longer provides.
        contract_diff.services.insert(
            name.clone(),
            ProvidedContracts {
                worker: layout.dir(name),
                hashes: crate::contract::own_contract_hashes(table, &contract_types),
                shapes: crate::contract_compat::own_contract_shapes(table, &contract_types),
            },
        );
        boundary_info.insert(
            name.clone(),
            ContextBoundaryInfo {
                // #2073: the table `own_contract_hashes` hashes through.
                types: contract_types,
                services: table.services.clone(),
                agents,
                actors: table.actors.clone(),
                helpers: reachable,
            },
        );
    }
    (sequence_info, boundary_info)
}

/// #4768: every project unit's [`HelperScope`], from its parsed files. A file of a dependency
/// package or a toolchain-injected unit (std) is not the project's own and brings none.
fn helper_scopes(
    parsed: &[ParsedFile],
    unit_tables: &HashMap<String, crate::symbols::UnitTable>,
) -> HashMap<String, Arc<HelperScope>> {
    use bynk_syntax::ast::{CommonsItem, FnName, SourceUnit, UsesDecl};
    let mut own: HashMap<String, BTreeMap<String, Arc<HelperFn>>> = HashMap::new();
    let mut uses: HashMap<String, Vec<UsesDecl>> = HashMap::new();
    for pf in parsed {
        if pf.is_synthetic() || pf.package().is_some() {
            continue;
        }
        let (name, items, file_uses) = match pf.unit() {
            SourceUnit::Commons(c) => (c.name.joined(), &c.items, &c.uses),
            SourceUnit::Context(c) => (c.name.joined(), &c.items, &c.uses),
            _ => continue,
        };
        let fns = own.entry(name.clone()).or_default();
        for item in items {
            // The declaration is the unit table's own `Arc`, not a copy of its body.
            if let CommonsItem::Fn(f) = item
                && let FnName::Free(id) = &f.name
                && let Some(decl) = unit_tables.get(&name).and_then(|t| t.fns.get(&id.name))
            {
                fns.insert(
                    id.name.clone(),
                    Arc::new(HelperFn {
                        unit: name.clone(),
                        file: pf.identity_path(),
                        decl: decl.clone(),
                    }),
                );
            }
        }
        uses.entry(name)
            .or_default()
            .extend(file_uses.iter().cloned());
    }
    let mut scopes = HashMap::new();
    for (unit, fns) in &own {
        let mut scope: HelperScope = fns.iter().map(|(n, h)| (n.clone(), h.clone())).collect();
        for decl in uses.get(unit).into_iter().flatten() {
            let target = decl.target.joined();
            let Some(theirs) = own.get(&target) else {
                continue;
            };
            // What a unit's importers reach: not what it keeps `private`.
            let public = theirs.iter().filter(|(_, h)| h.decl.private.is_none());
            for (name, helper) in public {
                let mut spell = |s: String| {
                    scope.entry(s).or_insert_with(|| helper.clone());
                };
                spell(format!("{target}.{name}"));
                match (&decl.alias, &decl.selected) {
                    (Some(alias), _) => spell(format!("{}.{name}", alias.name)),
                    (None, Some(selected)) => {
                        for item in selected.iter().filter(|i| i.name.name == *name) {
                            spell(item.alias.as_ref().unwrap_or(&item.name).name.clone());
                        }
                    }
                    (None, None) => spell(name.clone()),
                }
            }
        }
        scopes.insert(unit.clone(), Arc::new(scope));
    }
    scopes
}

/// #4768: the scopes a context's body reaches: its own and those of every commons it `uses`,
/// through however many commons.
fn reachable_helper_scopes(
    unit: &str,
    unit_uses: &HashMap<String, Vec<String>>,
    scopes: &HashMap<String, Arc<HelperScope>>,
) -> HashMap<String, Arc<HelperScope>> {
    let mut found = HashMap::new();
    let mut todo = vec![unit.to_string()];
    while let Some(next) = todo.pop() {
        if found.contains_key(&next) {
            continue;
        }
        if let Some(scope) = scopes.get(&next) {
            found.insert(next.clone(), scope.clone());
        }
        todo.extend(unit_uses.get(&next).into_iter().flatten().cloned());
    }
    found
}

fn sequence_argument_names(
    unit: &str,
    table: &crate::symbols::UnitTable,
    cross_context: &crate::resolver::CrossContextInfo,
    types: &HashMap<String, Arc<TypeDecl>>,
    unit_tables: &HashMap<String, crate::symbols::UnitTable>,
) -> HashMap<String, Vec<String>> {
    let mut names = std::collections::HashMap::new();
    let mut ambiguous_variants = std::collections::HashSet::new();
    let mut variants = HashMap::<String, Vec<String>>::new();
    let mut consumed_capabilities = HashMap::<String, Vec<String>>::new();
    let mut ambiguous_capabilities = std::collections::HashSet::new();

    let mut local_capabilities: std::collections::HashSet<String> =
        table.capabilities.keys().cloned().collect();
    local_capabilities.extend(cross_context.flattened_caps.keys().cloned());
    for capability in local_capabilities {
        let mut visited = std::collections::HashSet::new();
        if let Some(ops) = resolved_capability_ops(unit, &capability, unit_tables, &mut visited) {
            for (op, params) in ops {
                names.insert(format!("capability:{capability}.{op}"), params);
            }
        }
    }
    for (consumed_unit, capabilities) in &cross_context.consumed_capabilities {
        for (capability, declaration) in capabilities {
            for op in &declaration.ops {
                let params: Vec<String> = op.params.iter().map(|(name, _)| name.clone()).collect();
                names.insert(
                    format!("capability:{consumed_unit}.{capability}.{}", op.name),
                    params.clone(),
                );
                record_unique_name(
                    &mut consumed_capabilities,
                    &mut ambiguous_capabilities,
                    format!("{capability}.{}", op.name),
                    params,
                );
            }
        }
    }
    for (capability_op, params) in consumed_capabilities {
        let key = format!("capability:{capability_op}");
        if !names.contains_key(&key) && !ambiguous_capabilities.contains(&capability_op) {
            names.insert(key, params);
        }
    }
    for (agent, declaration) in &table.agents {
        for handler in &declaration.handlers {
            if let Some(method) = &handler.method_name {
                names.insert(
                    format!("agent:{agent}.{}", method.name),
                    handler
                        .params
                        .iter()
                        .map(|param| param.name.name.clone())
                        .collect(),
                );
            }
        }
    }
    for (unit, services) in &cross_context.consumed_services {
        for (service, declaration) in services {
            names.insert(
                format!("service:{unit}.{service}"),
                declaration
                    .params
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect(),
            );
        }
    }
    for (type_name, declaration) in types {
        if let bynk_syntax::ast::TypeBody::Sum(sum) = &declaration.body {
            for variant in &sum.variants {
                let params: Vec<String> = variant
                    .payload
                    .iter()
                    .map(|field| field.name.name.clone())
                    .collect();
                names.insert(
                    format!("variant:{type_name}:{}", variant.name.name),
                    params.clone(),
                );
                names.insert(
                    format!("variant:{}:{}", declaration.name.name, variant.name.name),
                    params.clone(),
                );
                let key = format!("variant:{}", variant.name.name);
                record_unique_name(&mut variants, &mut ambiguous_variants, key, params);
            }
        }
    }
    for variant in bynk_syntax::ast::HTTP_VARIANTS {
        let params: Vec<String> = variant
            .payload
            .field_names()
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        names.insert(
            format!("variant:HttpResult:{}", variant.name),
            params.clone(),
        );
        let key = format!("variant:{}", variant.name);
        record_unique_name(&mut variants, &mut ambiguous_variants, key, params);
    }
    for variant in bynk_syntax::ast::QUEUE_VARIANTS {
        let params = match variant.payload {
            bynk_syntax::ast::QueueVariantPayload::None => vec![],
            bynk_syntax::ast::QueueVariantPayload::Message => vec!["message".to_string()],
            bynk_syntax::ast::QueueVariantPayload::MessageDelay => {
                vec!["message".to_string(), "delay".to_string()]
            }
        };
        names.insert(
            format!("variant:QueueResult:{}", variant.name),
            params.clone(),
        );
        record_unique_name(
            &mut variants,
            &mut ambiguous_variants,
            format!("variant:{}", variant.name),
            params,
        );
    }
    names.insert("variant:Result:Ok".to_string(), vec!["value".to_string()]);
    names.insert("variant:Result:Err".to_string(), vec!["error".to_string()]);
    variants.insert("variant:Some".to_string(), vec!["value".to_string()]);
    names.insert("variant:Option:Some".to_string(), vec!["value".to_string()]);
    names.insert("variant:Option:None".to_string(), vec![]);
    names.extend(variants);
    names
}

fn record_unique_name(
    variants: &mut HashMap<String, Vec<String>>,
    ambiguous_variants: &mut std::collections::HashSet<String>,
    key: String,
    params: Vec<String>,
) {
    match variants.entry(key.clone()) {
        std::collections::hash_map::Entry::Occupied(entry) => {
            entry.remove();
            ambiguous_variants.insert(key);
        }
        std::collections::hash_map::Entry::Vacant(entry) => {
            if !ambiguous_variants.contains(&key) {
                entry.insert(params);
            }
        }
    }
}

fn resolved_capability_ops(
    unit: &str,
    capability: &str,
    unit_tables: &HashMap<String, crate::symbols::UnitTable>,
    visited: &mut std::collections::HashSet<(String, String)>,
) -> Option<Vec<(String, Vec<String>)>> {
    if !visited.insert((unit.to_string(), capability.to_string())) {
        return None;
    }
    let table = unit_tables.get(unit)?;
    if let Some(declaration) = table.capabilities.get(capability) {
        if let Some(derived) = &declaration.derived {
            return resolved_capability_ops(unit, &derived.base.name, unit_tables, visited);
        }
        return Some(
            declaration
                .ops
                .iter()
                .map(|op| {
                    (
                        op.name.name.clone(),
                        op.params
                            .iter()
                            .map(|param| param.name.name.clone())
                            .collect(),
                    )
                })
                .collect(),
        );
    }
    let provider = table.flattened_caps.get(capability)?;
    resolved_capability_ops(provider, capability, unit_tables, visited)
}

/// The lock's registry as read, and as the round reconciled it so far; neither is written anywhere.
type LockRegistries = (
    bynk_project::schema_registry::SchemaRegistry,
    bynk_project::schema_registry::SchemaRegistry,
);

/// What each unit declares itself, for [`ProjectAnalysis::type_info`], with the names it can
/// write for types (`scopes`, from the composed tables the unit was checked against).
fn unit_type_info(
    unit_tables: &HashMap<String, crate::symbols::UnitTable>,
    parsed: &[ParsedFile],
    mut scopes: HashMap<String, TypeScope>,
) -> HashMap<String, UnitTypeInfo> {
    let mut origins: HashMap<String, UnitOrigin> = HashMap::new();
    for pf in parsed {
        let name = pf.unit().name().joined();
        if pf.is_synthetic() {
            origins.insert(name, UnitOrigin::Std);
        } else if let Some(pkg) = pf.package() {
            origins.insert(name, UnitOrigin::Package(pkg.name()));
        } else {
            origins.entry(name).or_insert(UnitOrigin::Project);
        }
    }
    unit_tables
        .iter()
        .map(|(unit, table)| {
            // The id of a provider's type: its own name for it, which a rename or an alias spelling
            // (`YStatus`, `Y.Status`) does not change; found by the declaration's span.
            let scope = scopes.remove(unit).unwrap_or_default();
            let scope = scope
                .into_iter()
                .map(|(written, (owner, span))| {
                    let own = unit_tables
                        .get(&owner)
                        .and_then(|t| t.types.iter().find(|(_, d)| d.span == span).map(|(n, _)| n));
                    let id = format!("{owner}.{}", own.unwrap_or(&written));
                    (written, id)
                })
                .collect();
            let origin = origins.get(unit).cloned().unwrap_or_else(|| {
                bynk_project::split_canonical(unit)
                    .map(|(pkg, _)| UnitOrigin::Package(pkg.name()))
                    .unwrap_or(UnitOrigin::Project)
            });
            (
                unit.clone(),
                UnitTypeInfo {
                    kind: table.kind,
                    origin,
                    types: table.types.clone(),
                    events: table.events.clone(),
                    agents: table.agents.clone(),
                    scope,
                },
            )
        })
        .collect()
}

/// Each name a unit can write for a type, with its provider and the declaration's span.
type TypeScope = HashMap<String, (String, bynk_syntax::span::Span)>;

/// Record, for each name `unit` can write for a type, its provider (`imported_from`, which
/// `consumes` fills too; a name with none is the unit's own, as a local declaration shadows an
/// imported one) and the declaration's span, under the spelling the composed table keys it by,
/// so an alias or a rename resolves as the checker resolved it.
fn scope_types(
    scopes: &mut HashMap<String, TypeScope>,
    unit: &str,
    combined_types: &HashMap<String, Arc<TypeDecl>>,
    imported_from: &HashMap<String, String>,
) {
    let scope = combined_types
        .iter()
        .map(|(written, decl)| {
            let owner = imported_from.get(written).map_or(unit, String::as_str);
            (written.clone(), (owner.to_string(), decl.span))
        })
        .collect();
    scopes.insert(unit.to_string(), scope);
}

/// #4502: the Analytics column mappings the checked units write, for the editor, and the lock's
/// check of them (which needs the checked units, so it runs after them and not with the
/// declaration-only passes). The registry is the scratch copy the round already reconciled; the
/// lock is never written.
fn analytics_round(
    lock_state: Option<LockRegistries>,
    unit_callees: &project_model::UnitCallees,
    parsed: &[ParsedFile],
    errors: &mut ErrorSink,
) -> std::collections::BTreeMap<String, bynk_project::schema_registry::AnalyticsEntry> {
    if let Some((existing, mut scratch)) = lock_state {
        let mut analytics_errors: Vec<bynk_syntax::error::CompileError> = Vec::new();
        crate::analytics_lock::reconcile_analytics(
            &existing,
            &mut scratch,
            unit_callees,
            &mut analytics_errors,
        );
        errors.extend_attributed_by_span(parsed, analytics_errors);
    }
    crate::analytics_lock::live_mappings(unit_callees)
        .into_iter()
        .map(|(key, live)| (key, live.entry))
        .collect()
}

/// The callees later project passes read (KV writes, queue sends, event emits, cross-context
/// service calls and agent calls), merged into the project-wide accumulator.
fn retain_unit_callees(
    unit_callees: &mut project_model::UnitCallees,
    name: &str,
    checked: &[Arc<crate::checker::TypedCommons>],
) {
    unit_callees.entry(name.to_string()).or_default().extend(
        checked
            .iter()
            .flat_map(|t| &t.callees)
            .filter(|(_, c)| {
                project_model::is_events_emit(c)
                    || crate::queue_producers::is_queue_send(c)
                    || matches!(
                        c,
                        crate::checker::Callee::Capability { op, .. }
                            if matches!(
                                op.as_str(),
                                "put" | "putTtl" | "putWith" | "putBytes" | "putValue"
                            )
                    )
                    || matches!(
                        c,
                        crate::checker::Callee::Cross { .. }
                            | crate::checker::Callee::Agent { .. }
                            | crate::checker::Callee::AnalyticsWrite { .. }
                    )
            })
            .map(|(id, c)| (*id, c.clone())),
    );
    #[cfg(test)]
    crate::testkit::note_callees(name, checked.iter().flat_map(|t| &t.callees));
}

/// What a unit's checks leave for the units after it: the needs-context set (#2719), and the commons
/// functions a context can bind a database to (#5775).
type UnitPlans = (
    crate::exec_plan::ExecPlan,
    crate::d1_forwarded::ForwardedSql,
);

/// Add a unit's `checked` files to `plans`, and report what that shows: a call that would carry the
/// execution context where none exists, and the SQL of a commons function wrong for a database this
/// unit (when it is a `context`) binds to it.
fn settle(
    (exec_plan, forwarded_sql): &mut UnitPlans,
    unit: &str,
    context: Option<&crate::symbols::UnitTable>,
    checked: &[Arc<crate::checker::TypedCommons>],
    d1_sql: &Option<Arc<crate::d1_sql::D1Sql>>,
    parsed: &[ParsedFile],
) -> Vec<bynk_syntax::error::CompileError> {
    let files: Vec<_> = checked.iter().map(|t| &**t).collect();
    let mut errors = exec_plan.extend(&files);
    errors.extend(forwarded_sql.extend(unit, &files, context, d1_sql.as_deref(), parsed));
    errors
}

/// Each tree's `.bynk` files: the caller's list for a project held in memory, else the disk walk.
fn given_or_discovered(
    given: Option<Vec<Vec<PathBuf>>>,
    trees: &[(PathBuf, PathBuf)],
    excludes: &[PathBuf],
    errors: &mut ErrorSink,
) -> Result<Vec<Vec<PathBuf>>, ()> {
    match given {
        Some(files) => Ok(files),
        None => project_model::phase_discovery(trees, excludes, errors),
    }
}

fn analyse_project_inner(
    roots: &Roots,
    overlay: &HashMap<PathBuf, String>,
    policy: crate::stability::StabilityPolicy,
    schema_lock: &SchemaLock,
    mut memo: Option<&mut crate::memo::AnalysisMemo>,
    discovered: Option<Vec<Vec<PathBuf>>>,
) -> ProjectAnalysis {
    let tys = &match memo.as_deref() {
        Some(m) => Arc::clone(m.types()),
        None => Arc::new(Types::new()),
    };
    // #2223: a manifest-backed project's path dependencies are walked too.
    let packages = matches!(roots, Roots::Split { .. }) && discovered.is_none();
    let mut trees = roots.trees();
    if packages {
        trees.extend(bynk_project::dependency_trees(
            roots.project_root(),
            overlay,
        ));
    }
    let excludes = roots.excludes();
    let policy = Arc::new(policy);

    let mut errors = ErrorSink::new();
    for err in policy.manifest_diagnostics() {
        errors.push_for(Some(Path::new(crate::stability::MANIFEST)), err);
    }
    let mut refs = RefSink::new();
    let mut hints = HintSink::new();
    let mut locals = LocalsSink::new();
    let mut requirements = RequirementSink::new();
    let mut exprs = ExprTypeSink::new();
    let mut snapshots: Vec<(PathBuf, String)> = Vec::new();

    crate::phase_timing::begin(crate::phase_timing::Level::File);
    // -- 1. Discovery. --
    let file_lists = match given_or_discovered(discovered, &trees, &excludes, &mut errors) {
        Ok(files) => files,
        Err(()) => return bailed(errors, snapshots, hints, locals, exprs, requirements, tys),
    };
    if project_model::check_discovered_files(&trees, &file_lists, &mut errors).is_err() {
        return bailed(errors, snapshots, hints, locals, exprs, requirements, tys);
    }

    // -- 2. Parse. --
    let (mut parsed, injected, broken) =
        match project_model::phase_parse(&trees, &file_lists, overlay, &mut errors, &mut snapshots)
        {
            Ok(out) => out,
            Err(()) => return bailed(errors, snapshots, hints, locals, exprs, requirements, tys),
        };

    crate::phase_timing::mark(crate::phase_timing::Level::Unit);
    // -- 2a. #2223: fold the project's path dependencies in. --
    if packages {
        crate::packages::apply_graph(
            Some(roots.project_root()),
            overlay,
            &mut parsed,
            true,
            &mut errors,
        );
    }

    // -- 2b. Normalize service-level `by`/`given` defaults (v0.155). --
    normalize_service_defaults(&mut parsed);
    // #3941: `env(NAME)` constants take the default environment's values.
    project_model::resolve_env_consts(&mut parsed, roots.project_root(), overlay, &mut errors);
    // #3243: `parsed` is final here. Register its files once, so the per-unit
    // attribution below does not re-register every file for every unit.
    errors.register_parsed(&parsed);

    // -- 3. Group. P5.2: closes category 6 of this module's own residual-gap
    //       accounting (see doc comment above) — `phase_group` now also
    //       confines function types to non-boundary positions directly, at
    //       the point its old optional hook used to fire. --
    let (groups, kinds, test_groups, integration_groups, _adapter_bindings, _npm_deps) =
        project_model::phase_group(
            &parsed,
            &trees,
            Platform::default(),
            &injected,
            overlay,
            &mut errors,
        );
    // #2207: `[package] exports` names only commons and adapters this project
    // declares, read the way the build reads it.
    for err in crate::exports::manifest_diagnostics(Some(roots.project_root()), overlay, &kinds) {
        errors.push_for(Some(Path::new(crate::stability::MANIFEST)), err);
    }

    // #3562: `[deploy.workers]` groups name only contexts the project declares,
    // read the way the build reads them.
    for err in
        crate::worker_groups::manifest_diagnostics(Some(roots.project_root()), overlay, &kinds)
    {
        errors.push_for(Some(Path::new(crate::stability::MANIFEST)), err);
    }

    // -- 4. Per-unit combined symbol tables. --
    // -- 4-5. Symbol tables, `uses` resolution, and (#3445) the constants named by
    //         literal-only annotation arguments, resolved ahead of every reader. --
    let (unit_tables, unit_uses) = project_model::phase_tables_uses_consts(
        &groups,
        &kinds,
        &mut parsed,
        &policy,
        &mut errors,
        &mut refs,
    );

    // -- 5b. `consumes` resolution. --
    let (unit_consumes, unit_flattened, unit_type_aliases) = project_model::phase_resolve_consumes(
        &groups,
        &kinds,
        &parsed,
        &unit_tables,
        &policy,
        &mut errors,
        &mut refs,
    );
    let mut unit_tables = unit_tables;
    crate::symbols::record_flattened_caps(&mut unit_tables, &unit_flattened, &unit_type_aliases);
    // The editor reads the groups as a Workers build does.
    let layout =
        bynk_project::worker_layout::WorkerLayout::for_project(roots.project_root(), overlay);
    crate::project_model::phase_resolve_derived(
        &groups,
        &kinds,
        &parsed,
        &layout,
        &mut unit_tables,
        &mut errors,
    );
    let unit_tables = unit_tables;

    // -- 5b'. `consumes` aliases. --
    let unit_consumes_aliases =
        project_model::phase_consumes_aliases(&groups, &kinds, &parsed, &unit_tables, &mut errors);

    // -- 5b''. v0.173 (ADR 0196 D1), P5.5 (`design/tracks/semantics-in-the-checker.md`
    //          §6, §9): warn where a `bynk.Secrets` read names its secret with
    //          a computed expression — closes the "ninth gap" that §9 flagged
    //          as unresolved risk rather than a scoped relocation. Mirrors
    //          `run_checks`'s own call at the same relative point. Gated on
    //          the Workers target, same as `run_checks`; this entry point
    //          hardcodes `BuildTarget::Bundle` (inherited from the
    //          now-deleted `analyse_project_with`'s own hardcoding, see this
    //          function's doc comment), so the call
    //          closes the category structurally (R3.5 — the diagnostic now
    //          originates in `bynk-check`), not observably, the same as
    //          categories 1 and 5. --
    project_model::phase_secrets_computed_name(
        project_model::BuildTarget::Bundle,
        &parsed,
        &groups,
        &unit_flattened,
        &mut errors,
    );
    // #1822, #3328, #2306: the project-wide topology checks.
    project_model::phase_topology(
        project_model::BuildTarget::Bundle,
        &parsed,
        &groups,
        &kinds,
        &unit_tables,
        &mut errors,
    );
    // #2959: Workers-only as well.
    project_model::phase_workers_ws_open_key(
        project_model::BuildTarget::Bundle,
        &parsed,
        &groups,
        &kinds,
        &unit_tables,
        &unit_uses,
        &mut errors,
    );
    // #2355 follow-up: Workers-only as well.
    project_model::phase_workers_provider_agent_cross_context(
        project_model::BuildTarget::Bundle,
        &parsed,
        &groups,
        &kinds,
        &unit_tables,
        &unit_consumes,
        &unit_consumes_aliases,
        &unit_flattened,
        &mut errors,
    );

    crate::phase_timing::mark(crate::phase_timing::Level::Project);
    // -- 5c. `consumes` cycles. --
    project_model::phase_detect_consumes_cycles(&groups, &parsed, &unit_consumes, &mut errors);

    // -- 6. `uses` views: selection, renames, aliases, qualified names, and the
    //       names two used commons share (#4045). --
    let mut unit_tables = unit_tables;
    crate::uses_view::phase_use_views(&unit_uses, &parsed, &groups, &mut unit_tables, &mut errors);
    let unit_tables = unit_tables;
    // -- 6.1. #2618: a public signature naming a private type. --
    project_model::phase_private_in_public(&parsed, &groups, &mut errors);

    // -- 6a0. #1883, slice 1b: every declared asset names a file in the `assets/` folder, listed
    //         from disk as discovery already reads it. An unreadable folder skips the check.
    let available_assets = bynk_project::assets::list_asset_files(roots.project_root()).ok();
    crate::assets::phase_asset_files(&parsed, available_assets.as_ref(), &mut errors);
    // #2387, #3927: every embed names a file in `embeds/`, and each template's text is checked.
    let root = roots.project_root();
    let at = (root, overlay, &*parsed, &unit_tables, &unit_uses);
    crate::templates::editor_phase(at, &policy, &mut snapshots, &mut errors, &mut refs);
    // #2841: and every suite `fixture` names a file in `fixtures/`.
    let available_fixtures = bynk_project::assets::list_fixture_files(roots.project_root()).ok();
    crate::fixtures::phase_fixture_files(&parsed, available_fixtures.as_ref(), &mut errors);
    crate::assets::phase_asset_routes(&parsed, &groups, (&kinds, &layout), &unit_uses, &mut errors);
    // #3070: the D1 migrations' schemas, which literal D1 SQL is prepared
    // against below, as `bynk check` does. A throwaway sink: the migrations'
    // own file diagnostics are not (yet) an editor surface.
    let d1_sql = if bynk_project::read_check_config(roots.project_root(), overlay).d1_sql {
        bynk_project::assets::AssetFolder::migrations_on_disk(roots.project_root())
            .ok()
            .and_then(|folder| {
                let layout = bynk_project::worker_layout::WorkerLayout::for_project(
                    roots.project_root(),
                    overlay,
                );
                let mut scratch = ErrorSink::new();
                let migrations = crate::d1_migrations::phase_d1_migrations(
                    Some(&folder),
                    &crate::d1_migrations::declared_databases(&kinds, &unit_tables, &layout),
                    &mut scratch,
                );
                // Its `migration_invalid` warning is keyed to a path the editor has
                // no document for, so it stays in the scratch sink too.
                crate::d1_sql::D1Sql::build(&migrations, &layout, &mut scratch)
            })
    } else {
        None
    };

    // -- 6a'. message-bundles slice 1 (#859): messages-block legality,
    //         @reference cardinality, within-block duplicate codes, and the
    //         `uses bynk.locale` dependency. P5.0: closes category 2 of this
    //         module's own residual-gap accounting. --
    project_model::phase_messages_bundles(&parsed, &groups, &kinds, &unit_uses, &mut errors);

    // -- 6a''. Locale capability track, slice 2 (#882): a context reaching
    //          two or more message-bundle commons while consuming `Locale`
    //          has no single bundle to negotiate against. P5.0: closes
    //          category 3. --
    project_model::phase_locale_bundle_ambiguity(
        &parsed,
        &groups,
        &kinds,
        &unit_uses,
        &unit_flattened,
        &mut errors,
    );

    // -- 6a'''. Events track, slice 0 (spine #936): a `from Events(E)`
    //           subscription must name a real, declared event — needs
    //           `unit_tables` + `unit_consumes` together, so it runs here
    //           rather than in the per-context `check_service_protocols`.
    //           P5.1: closes category 4. --
    project_model::phase_event_subscriptions(
        &parsed,
        &groups,
        &kinds,
        &unit_tables,
        &unit_consumes,
        &unit_uses,
        &mut errors,
    );

    // -- 6b. Type exports. --
    let exports_visibility = project_model::phase_validate_type_exports(
        &groups,
        &kinds,
        &parsed,
        &unit_tables,
        &mut errors,
        &mut refs,
    );

    // -- 6b'. Capability exports. --
    project_model::phase_validate_capability_exports(
        &groups,
        &kinds,
        &parsed,
        &unit_tables,
        &mut errors,
        &mut refs,
    );

    // -- 6c. Provider matching. --
    project_model::phase_validate_providers(
        &unit_tables,
        &groups,
        &parsed,
        &broken,
        &mut errors,
        tys,
    );

    // -- 6d. Events track, slice 3c (#980): schema-registry reconciliation,
    //        at the same point `run_checks` calls it and with the same two
    //        arms. #2081: the caller (the LSP) now pre-reads
    //        `bynk.schema.lock` and hands it in, so a non-additive change, a
    //        corrupt lock or a mismatched `@schema(N)` reaches the editor as
    //        it reaches `bynk check`. `Off` (no lock, or a caller with none)
    //        skips the sweep entirely rather than reconciling against an
    //        empty registry, which can report nothing — closing review
    //        #1133's cost note about paying for it on every keystroke. The
    //        reconciled registry is discarded: analysis never writes. --
    let mut contract_diff = ContractDiff::of_round(&parsed, &broken, &errors, &trees);
    let mut lock_state: Option<LockRegistries> = None; // for `analytics_round` (#4502)
    if let SchemaLock::On { existing } = schema_lock {
        match crate::schema_registry::parse_or_diagnose(existing.as_deref(), roots.project_root()) {
            Ok(existing_reg) => {
                // #2467: the same registry, reported as a diff (read-only); #4987: a class in a
                // file that does not parse is unknown, not removed.
                let unparsed = contract_diff.unparsed.clone();
                contract_diff.record_changes(&existing_reg, (&unit_tables, &unit_uses), &unparsed);
                let mut schema_errors: Vec<bynk_syntax::error::CompileError> = Vec::new();
                let (mut updated, _) = crate::schema_registry::reconcile(
                    &existing_reg,
                    (&unit_tables, &unit_uses),
                    &mut schema_errors,
                );
                errors.extend_attributed_by_span(&parsed, schema_errors);
                // State-migrations S0 (#2204): agent state shapes, as
                // `run_checks` reconciles them.
                let mut agent_errors: Vec<bynk_syntax::error::CompileError> = Vec::new();
                crate::schema_registry::reconcile_agents(
                    &existing_reg,
                    &mut updated,
                    &unit_tables,
                    &unit_uses,
                    &mut agent_errors,
                );
                unparsed.drop_class_removed(&mut agent_errors); // #4987
                errors.extend_attributed_by_span(&parsed, agent_errors);
                // #3956: the order of each `derives Ord` type.
                let mut order_errors: Vec<bynk_syntax::error::CompileError> = Vec::new();
                crate::ord_order::reconcile_orders(
                    &existing_reg,
                    &mut updated,
                    &parsed,
                    &mut order_errors,
                );
                errors.extend_attributed_by_span(&parsed, order_errors);
                lock_state = Some((existing_reg, updated));
            }
            Err(err) => {
                contract_diff.lock = LockState::Unreadable;
                errors.push_for(None, err)
            }
        }
    }

    // No bail gate: this entry point never bails after discovery (mirrors
    // `Mode::Analyse` — independent unit groups resolve/check past another
    // group's errors).

    crate::phase_timing::mark(crate::phase_timing::Level::Unit);
    // -- 7. Per-unit file index. --
    let unit_file_index = project_model::phase_file_index(&groups, &parsed);

    // -- 7b. Assemble per-unit info. --
    let unit_info = assemble_unit_info(
        &groups,
        &kinds,
        &unit_tables,
        &unit_uses,
        &unit_consumes,
        &unit_flattened,
        &unit_consumes_aliases,
        &exports_visibility,
        &unit_file_index,
    );

    // -- 8. For each unit, compose the symbol space and resolve+check every
    //       file. Test/integration processing is the residual gap after this
    //       loop — see this module's own doc comment. Category 5
    //       (platform-lock) closes right after, below the loop, at the same
    //       relative point `run_checks` calls it (after its own per-unit
    //       checking, gated on a clean error sink so far). --
    // #1702 review: `uses` targets first, so a generic callee's compared type
    // parameters are known before an importer's calls are checked.
    crate::checker::reset_compared_cache();
    // #2719: the needs-context set, extended unit by unit in dependency order.
    let mut plans = UnitPlans::default();
    // #3229: one set of cross-context views for the whole project, not one per unit.
    let views = CrossContextViewsCache::default();
    // Each unit's `Events.emit` calls, for the bundle's composition-root check
    // below, as `run_checks` keeps them in its own `unit_callees`; and its
    // service and agent calls, for the architecture facts (model-diagrams
    // slice 5).
    let mut unit_callees = project_model::UnitCallees::new();
    let mut type_scopes = HashMap::new();
    for name in project_model::uses_first_order(unit_info.keys(), &unit_uses) {
        let info = &unit_info[name];
        let kind = info.kind;
        let indices = info.files.as_slice();
        let local_table = &info.table;
        let group_error_baseline = errors.len();

        let (
            mut combined_types,
            combined_fns,
            mut combined_methods,
            mut imported_from,
            mut imported_from_kind,
        ) = compose_unit_symbols(name, local_table, &unit_info);
        let consumed_types = merge_consumed_exports(
            name,
            &parsed,
            &unit_info,
            &mut combined_types,
            &mut combined_methods,
            &mut imported_from,
            &mut imported_from_kind,
            &mut errors,
        );
        // #1807: close over the types the imported declarations reach.
        let reached_types = close_reachable_types(
            name,
            &parsed,
            &unit_info,
            &mut combined_types,
            &combined_fns,
            &mut combined_methods,
            &mut imported_from,
            &mut imported_from_kind,
            &mut errors,
        );

        if errors.len() > group_error_baseline {
            continue;
        }

        let local_names: HashSet<String> = local_table.types.keys().cloned().collect();
        scope_types(&mut type_scopes, name, &combined_types, &imported_from);
        let local_methods_for_type = collect_unit_methods(indices, &parsed);
        let mut ctx = prepare_unit_check_ctx(
            name,
            kind,
            &broken,
            &unit_info,
            &views,
            &combined_types,
            &imported_from_kind,
            &reached_types,
            &policy,
        );
        ctx.d1_sql = d1_sql.clone();

        crate::phase_timing::mark(crate::phase_timing::Level::Definition);
        let mut checked: Vec<Arc<crate::checker::TypedCommons>> = Vec::new();
        // #3243 S2.3b: what the unit's files say, for the digest of each (a
        // diagnostic's label can point into a sibling).
        let unit_files_digest = memo.as_ref().map(|_| unit_files_digest(indices, &parsed));
        let inputs = UnitCheckInputs {
            name,
            kind,
            unit_info: &unit_info,
            combined_types: &combined_types,
            combined_fns: &combined_fns,
            combined_methods: &combined_methods,
            local_names: &local_names,
            local_methods_for_type: &local_methods_for_type,
            consumed_types: &consumed_types,
            imported_from: &imported_from,
            ctx: &ctx,
            tys,
        };
        for &i in indices {
            let record =
                check_or_replay(memo.as_deref_mut(), unit_files_digest, &inputs, &parsed[i]);
            let crate::memo::FileRecord {
                errors: file_errors,
                refs: file_refs,
                hints: file_hints,
                locals: file_locals,
                exprs: file_exprs,
                requirements: file_requirements,
                typed,
            } = record;
            errors.absorb(file_errors);
            refs.absorb(file_refs);
            hints.absorb(file_hints);
            locals.absorb(file_locals);
            exprs.absorb(file_exprs);
            requirements.absorb(file_requirements);
            checked.extend(typed);
        }
        crate::phase_timing::mark(crate::phase_timing::Level::Unit);
        retain_unit_callees(&mut unit_callees, name, &checked);
        let context = (kind == UnitKind::Context).then(|| &unit_tables[name]);
        errors.extend_attributed(settle(
            &mut plans, name, context, &checked, &d1_sql, &parsed,
        ));
    }
    errors.extend_attributed(plans.0.issues.safe_method_warnings());

    // P5.4 (`design/tracks/semantics-in-the-checker.md` §6): test/
    // integration-suite processing — closes category 7 of this module's own
    // residual-gap accounting, the last of the seven. Mirrors `run_checks`'s
    // own call shape: both run unconditionally (unlike categories 2-6 above,
    // `run_checks` never gates these on a clean error sink), right after its
    // own per-unit `check_unit_files` loop and before platform-lock — the
    // same relative point this loop just occupied. Neither function's
    // returned "ready for emission" map is needed here — this entry point
    // never emits — only the diagnostic/`RefSink` side effects matter, so
    // both are discarded. Diagnostics are file-unattributed (`extend_for(None,
    // ...)`), matching `run_checks`'s own `#696`-noted gap (attributing them
    // means threading a file through many internal push sites — out of scope
    // here, same as there).
    let unit_tables = crate::schema_registry::with_agent_locks(unit_tables, lock_state.as_ref());
    crate::phase_timing::mark(crate::phase_timing::Level::Definition);
    let test_errors = unit_suite_errors(
        (&test_groups, &parsed, &kinds, &unit_tables, &policy),
        (
            &exports_visibility,
            &unit_consumes,
            &unit_consumes_aliases,
            &unit_uses,
        ),
        &broken,
        (&mut refs, &mut locals),
        tys,
        d1_sql.as_deref(),
    );
    errors.extend_attributed_by_span(&parsed, test_errors);

    let mut integration_errors: Vec<bynk_syntax::error::CompileError> = Vec::new();
    let _ready_integration = crate::test_suites::phase_integration_bodies(
        &integration_groups,
        &parsed,
        &kinds,
        &unit_tables,
        &unit_consumes,
        &unit_consumes_aliases,
        &unit_uses,
        &broken,
        &mut integration_errors,
        &mut refs,
        tys,
        d1_sql.as_deref(),
    );
    errors.extend_attributed_by_span(&parsed, integration_errors);

    phase_clean_program_checks(
        &parsed,
        &groups,
        &kinds,
        &unit_tables,
        &unit_consumes,
        &unit_consumes_aliases,
        &unit_flattened,
        (&unit_callees, &unit_uses, tys),
        &mut errors,
    );

    crate::phase_timing::mark(crate::phase_timing::Level::Project);
    // -- Assemble the `ProjectAnalysis`. Mirrored the now-deleted
    //    `analyse_project_with`'s own `RunChecks::Checked` arm exactly. --
    let index = assemble_index(
        &parsed,
        &unit_uses,
        &unit_consumes,
        &unit_type_aliases,
        &unit_tables,
        std::mem::take(&mut refs),
    );

    let mut unit_sources: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for pf in &parsed {
        if pf.is_synthetic() {
            continue;
        }
        unit_sources
            .entry(pf.unit().name().joined())
            .or_default()
            .push(pf.identity_path());
    }

    let (sequence_info, boundary_info) = per_unit_infos(
        &kinds,
        &unit_tables,
        &unit_consumes,
        &unit_consumes_aliases,
        &unit_uses,
        &unit_flattened,
        (&layout, &mut contract_diff, &parsed),
    );

    let architecture_facts =
        crate::architecture_facts::architecture_facts(&crate::architecture_facts::FactInputs {
            parsed: &parsed,
            groups: &groups,
            test_groups: &test_groups,
            kinds: &kinds,
            unit_tables: &unit_tables,
            unit_consumes: &unit_consumes,
            unit_consumes_aliases: &unit_consumes_aliases,
            unit_flattened: &unit_flattened,
            callees: &unit_callees,
            tys,
        });

    let mut doc_scope: HashMap<String, Vec<String>> = HashMap::new();
    for name in unit_sources.keys() {
        let mut scope = vec![name.clone()];
        scope.extend(unit_uses.get(name).cloned().unwrap_or_default());
        scope.extend(unit_consumes.get(name).cloned().unwrap_or_default());
        doc_scope.insert(name.clone(), scope);
    }

    let analytics = analytics_round(lock_state, &unit_callees, &parsed, &mut errors);
    let type_info = unit_type_info(&unit_tables, &parsed, type_scopes);
    crate::phase_timing::finish();
    ProjectAnalysis {
        snapshots,
        errors: errors.into_all(),
        index,
        hints: hints.take_files(),
        locals: locals.take_files(),
        expr_types: exprs.take_files(),
        ty_intern: Arc::clone(tys),
        capability_paths: requirements.take_paths(),
        requirements: requirements.take_files(),
        unit_sources,
        sequence_info,
        architecture_facts,
        boundary_info,
        analytics,
        doc_scope,
        contract_diff,
        type_info,
    }
}

/// The suites, their targets' kinds and tables, and the stability policy.
type SuiteTargets<'a> = (
    &'a BTreeMap<String, Vec<usize>>,
    &'a [ParsedFile],
    &'a BTreeMap<String, UnitKind>,
    &'a HashMap<String, crate::symbols::UnitTable>,
    &'a crate::stability::StabilityPolicy,
);

/// The project's exports, `consumes` (with aliases) and `uses`, per unit.
type SuiteMaps<'a> = (
    &'a HashMap<String, HashMap<String, bynk_syntax::ast::Visibility>>,
    &'a HashMap<String, Vec<String>>,
    &'a HashMap<String, HashMap<String, String>>,
    &'a HashMap<String, Vec<String>>,
);

/// The unit suites' diagnostics (category 7 of `analyse_project_inner`). #3959:
/// a commons suite's suite-local instances join its target's table first, in a
/// copy the suites alone are checked against.
fn unit_suite_errors(
    (test_groups, parsed, kinds, unit_tables, policy): SuiteTargets<'_>,
    (exports_visibility, unit_consumes, unit_consumes_aliases, unit_uses): SuiteMaps<'_>,
    broken: &crate::project_model::BrokenDeclNames,
    (refs, locals): (&mut RefSink, &mut LocalsSink),
    tys: &Arc<Types>,
    d1_sql: Option<&crate::d1_sql::D1Sql>,
) -> Vec<bynk_syntax::error::CompileError> {
    let (suite_tables, mut test_errors) = crate::suite_instances::suite_instance_tables(
        test_groups,
        parsed,
        kinds,
        unit_tables,
        policy,
    );
    crate::test_suites::phase_test_bodies(
        test_groups,
        parsed,
        kinds,
        suite_tables.as_ref().unwrap_or(unit_tables),
        exports_visibility,
        unit_consumes,
        unit_consumes_aliases,
        unit_uses,
        broken,
        &mut test_errors,
        refs,
        locals,
        tys,
        d1_sql,
    );
    test_errors
}

/// The whole-program checks that run after the per-unit checks, each only on an
/// otherwise-clean program, at the point `run_checks` runs them.
#[allow(clippy::too_many_arguments)]
fn phase_clean_program_checks(
    parsed: &[ParsedFile],
    groups: &BTreeMap<String, Vec<usize>>,
    kinds: &BTreeMap<String, UnitKind>,
    unit_tables: &HashMap<String, crate::symbols::UnitTable>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
    unit_flattened: &HashMap<String, HashMap<String, String>>,
    facts: project_model::CallFacts<'_>,
    errors: &mut ErrorSink,
) {
    // On the bundle target, a context's required capability with no provider
    // once the bundle has a composition root (`compose.ts`), at the same point
    // `run_checks` raises it and on the same otherwise-clean program. Unlike
    // the Workers form, this one is live here: this entry point analyses as
    // `BuildTarget::Bundle`.
    project_model::phase_bundle_composition_unprovided(
        project_model::BuildTarget::Bundle,
        parsed,
        groups,
        kinds,
        unit_consumes,
        unit_consumes_aliases,
        unit_tables,
        facts,
        unit_flattened,
        errors,
    );

    // v0.19 (decisions 0017/0024), P5.3: platform-lock enforcement — closes
    // category 5 of this module's own residual-gap accounting. Inherited from
    // the now-deleted `analyse_project_with`'s own hardcoded
    // `Platform::default()` (Cloudflare) and `BuildTarget::Bundle`:
    // `bynk.cloudflare` is the only
    // platform-native unit that exists, and it matches the default
    // selection, so `lock_violation` can never fire here, for any project
    // (see `bynk-lsp/tests/analysis_residual_gap.rs`'s
    // `platform_lock_diagnostic_stays_absent`) — this call closes the
    // category structurally (R3.5), not observably.
    //
    // Cost (review #1133): a full provider-closure walk per context, same
    // shape as `run_checks`'s own gate, for a diagnostic that is provably
    // dead here. `collect_given_closure` is also unmemoised — a
    // diamond-shaped provider graph re-walks shared subtrees, so this is
    // worse than linear in the closure's depth, not just wasted. Same
    // trade-off and same "worth profiling if it ever shows up" note as the
    // schema-registry reconciliation in
    // [`analyse_project_inner`].
    if errors.is_empty() {
        project_model::phase_platform_lock(
            project_model::BuildTarget::Bundle,
            Platform::default(),
            parsed,
            groups,
            kinds,
            unit_tables,
            unit_consumes,
            unit_consumes_aliases,
            unit_flattened,
            &bynk_project::worker_groups::WorkerGroups::new(),
            errors,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::record_unique_name;
    use crate::testkit::analyse;
    use std::collections::HashMap;

    #[test]
    fn duplicate_unqualified_capability_signatures_are_ambiguous() {
        let mut names = HashMap::new();
        let mut ambiguous = std::collections::HashSet::new();
        record_unique_name(
            &mut names,
            &mut ambiguous,
            "capability:Clock.now".to_string(),
            vec!["instant".to_string()],
        );
        record_unique_name(
            &mut names,
            &mut ambiguous,
            "capability:Clock.now".to_string(),
            vec!["time".to_string()],
        );

        assert!(!names.contains_key("capability:Clock.now"));
        assert!(ambiguous.contains("capability:Clock.now"));
    }

    const MONEY: &str = "commons demo.money\n\ntype Cents = Int where NonNegative\n";

    const PAYMENT: &str = "context demo.payment\n\n\
exports transparent { Receipt }\n\n\
type Receipt = { id: String }\n\n\
service authorise {\n  on call(id: String) -> Effect[Result[Receipt, Int]] by Caller {\n    Ok(Receipt { id: id })\n  }\n}\n";

    const CHECKOUT: &str = "context demo.checkout\n\n\
uses demo.money\n\nconsumes demo.payment\n\n\
fn price() -> Cents { 100 }\n\n\
service pay {\n  on call(id: String) -> Effect[Result[Receipt, Int]] by Caller {\n    demo.payment.authorise(id)\n  }\n}\n";

    #[test]
    fn a_consuming_context_checks_clean_against_its_uses_and_consumes() {
        let a = analyse(&[
            ("demo/money.bynk", MONEY),
            ("demo/payment.bynk", PAYMENT),
            ("demo/checkout.bynk", CHECKOUT),
        ]);
        a.assert_clean();
        assert_eq!(
            a.type_at("demo/checkout.bynk", "demo.payment.authorise(id)"),
            "Effect[Result[Receipt, Int]]"
        );
    }

    #[test]
    fn doc_scope_is_the_unit_then_its_uses_then_its_consumes() {
        let a = analyse(&[
            ("demo/money.bynk", MONEY),
            ("demo/payment.bynk", PAYMENT),
            ("demo/checkout.bynk", CHECKOUT),
        ]);
        assert_eq!(
            a.analysis.doc_scope["demo.checkout"],
            ["demo.checkout", "demo.money", "demo.payment"]
        );
        assert_eq!(a.analysis.doc_scope["demo.money"], ["demo.money"]);
    }

    #[test]
    fn unit_sources_name_each_unit_s_own_files_and_no_synthetic_unit() {
        let a = analyse(&[("demo/money.bynk", MONEY), ("demo/payment.bynk", PAYMENT)]);
        let mut units: Vec<&str> = a.analysis.unit_sources.keys().map(String::as_str).collect();
        units.sort();
        assert_eq!(units, ["demo.money", "demo.payment"]);
        assert!(a.analysis.unit_sources["demo.money"][0].ends_with("demo/money.bynk"));
    }

    #[test]
    fn sequence_and_boundary_info_cover_contexts_only() {
        let a = analyse(&[
            ("demo/money.bynk", MONEY),
            ("demo/payment.bynk", PAYMENT),
            ("demo/checkout.bynk", CHECKOUT),
        ]);
        for info in [
            a.analysis.sequence_info.keys().collect::<Vec<_>>(),
            a.analysis.boundary_info.keys().collect::<Vec<_>>(),
        ] {
            let mut units: Vec<&str> = info.into_iter().map(String::as_str).collect();
            units.sort();
            assert_eq!(units, ["demo.checkout", "demo.payment"]);
        }
    }

    #[test]
    fn a_broken_unit_does_not_stop_an_independent_unit_from_checking() {
        let a = analyse(&[
            ("demo/money.bynk", MONEY),
            (
                "demo/broken.bynk",
                "commons demo.broken\n\nfn f() -> Int { \"not an int\" }\n",
            ),
            (
                "demo/fine.bynk",
                "commons demo.fine\n\nuses demo.money\n\nfn price() -> Cents { 100 }\n",
            ),
        ]);
        assert!(
            a.analysis.errors.iter().all(|e| e
                .source_path
                .as_deref()
                .is_some_and(|p| p.ends_with("demo/broken.bynk"))),
            "only the broken unit reports:\n{}",
            a.render()
        );
        assert_eq!(a.type_at("demo/fine.bynk", "100"), "Cents");
    }

    #[test]
    fn every_file_read_is_snapshotted_clean_or_not() {
        let a = analyse(&[
            ("demo/money.bynk", MONEY),
            (
                "demo/broken.bynk",
                "commons demo.broken\n\nfn f() -> Int { \"x\" }\n",
            ),
        ]);
        let mut paths: Vec<&std::path::Path> = a
            .analysis
            .snapshots
            .iter()
            .map(|(p, _)| p.as_path())
            .collect();
        paths.sort();
        assert_eq!(paths.len(), 2, "{paths:?}");
        assert!(paths[0].ends_with("demo/broken.bynk") && paths[1].ends_with("demo/money.bynk"));
    }
}
