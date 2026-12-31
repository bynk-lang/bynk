//! Test/integration-suite checking (P5.4,
//! `design/tracks/semantics-in-the-checker.md` §6) — closes category 7 of
//! `bynk-check/src/analysis.rs`'s own residual-gap accounting, the last of
//! the seven. `bynk-emit/src/project/tests_emit.rs` held
//! `process_tests`/`process_integration_tests`, real production code (not
//! fixture noise, despite the filename) checking + emitting `suite`/`test
//! integration` bodies — but it ran only inside `bynk-emit::run_checks`
//! (`Mode::Analyse` included), never inside `bynk_check::analysis::analyse_project`,
//! the entry point the LSP now uses. That gap meant no diagnostics *and* no
//! `RefSink` bindings (go-to-definition/find-references) for anything inside
//! a test file, in the editor — see `analysis.rs`'s own module doc for the
//! full accounting this closes.
//!
//! **What moved here** — every check-only helper `process_tests`/
//! `process_integration_tests` used, plus every function that is genuinely
//! **dual-use**: called both by this module's own [`phase_test_bodies`]/
//! [`phase_integration_bodies`] (the checking half, real diagnostic/`RefSink`
//! sinks) *and* by `bynk-emit`'s TypeScript lowering (throwaway sinks, needed
//! only for the resolved-type view a body's emission depends on). Dual-use
//! functions are `pub`, and `bynk-emit` calls them qualified
//! (`bynk_check::test_suites::foo(...)`) rather than duplicating them — see
//! [`build_privileged_resolved`], [`typecheck_case_body`],
//! [`check_history_binding`], [`register_call_record_types`],
//! [`history_handlers`], [`history_variant_name`], [`prop_binding_generable`]
//! and [`infer_participants`] for which and why (each names its own emit-side
//! call sites). Duplicating a dual-use function instead of relocating it is
//! exactly the drift risk this whole design track exists to close (§9,
//! "Relocating checks risks a quiet R4.6/R4.11 regression").
//!
//! **What stayed in `bynk-emit`** (pure TypeScript emission, or verified
//! emit-only by call-site count): `block_uses_observation`,
//! `target_service_handler_kinds`, `contract_attack`,
//! `attackable_contracts`,
//! `json_codec_qual_for_target`, `prop_history_binding`, `prop_is_history`,
//! `SystemCaseInput`, `RunnableTest`, `discovered_location`,
//! `discovery_manifest`, `sanitise_suite`, `emit_integration_module` and its
//! http-driver/harness helpers, and the ~2,600-line TypeScript-codegen tail
//! starting at `emit_test_module` (`emit_stub_class`, `gen_ts_for_ty`,
//! `emit_test_property_function`, `emit_test_history_property_function`, and
//! the rest).
//!
//! `bynk-emit/src/project/tests_emit.rs`'s own `process_tests`/
//! `process_integration_tests` keep their exact signatures (`run_checks`'s
//! callers need no change) — their bodies now call
//! [`phase_test_bodies`]/[`phase_integration_bodies`] for the checking half,
//! then proceed to their existing, unmoved Phase-5 emission logic using the
//! "ready for emission" data these return.
//!
//! `bynk-emit` depends on `bynk-check` (a production dependency, never the
//! reverse), so this move has no circular-dependency subtlety to solve —
//! unlike P5.3's `phase_platform_lock`, which needed a from-scratch pure
//! reimplementation because its old home reached into a `bynk-emit`
//! TypeScript-codegen helper. This is a plain code-motion job, just a large
//! one.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crate::actors::CallSitePrincipal;
use crate::checker::{self, Types};
use crate::context_checks::{build_capability_op_info, ts_type_ref_display};
use crate::hints::HintSink;
use crate::index::{RefSink, SymbolKind};
use crate::locals::LocalsSink;
use crate::requirements::RequirementSink;
use crate::resolver::{self, MethodTable as ResolverMethodTable, ResolvedCommons};
use crate::stub_outcome::stub_outcome_word_errors;
use crate::symbols::{UnitTable, build_cross_context_info};
use bynk_project::ParsedFile;
use bynk_project::UnitKind;
use bynk_project::discovery::{case_effective_tier, suite_effective_tier_is_system};
use bynk_syntax::ast::*;
use bynk_syntax::error::{CompileError, Severity};
use bynk_syntax::span::Span;

/// Which runs of a target's test module a `stub` clause applies to (#291).
/// Every suite targeting a unit is emitted into one module, so a clause's
/// scope is narrowed to its own suite whenever another suite shares the
/// module (#1860).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StubScope {
    /// Every run: a suite-scoped clause of the target's only suite.
    Every,
    /// The run of the case of this name (a case-scoped clause). Case names
    /// are unique across a target's suites (`bynk.suite.duplicate_case_name`).
    Case(String),
    /// Every run of the suite with this ordinal among the target's suites
    /// ([`suite_ordinal`]): its cases and its properties. A suite-scoped
    /// clause, when the target has more than one suite.
    Suite(usize),
}

/// #1860: the ordinal of the suite at `parsed[i]` among the suites in
/// `indices` (each index whose file is a suite), or `None` when `i` is not
/// one. [`StubScope::Suite`] is keyed by it, so emission computes it the same
/// way for each run.
pub fn suite_ordinal(i: usize, indices: &[usize], parsed: &[ParsedFile]) -> Option<usize> {
    indices
        .iter()
        .filter(|&&j| parsed[j].test().is_some())
        .position(|&j| j == i)
}

/// v0.118: a capability seam with one or more `stub` overrides applied
/// (testing track slice 6). Groups every `stub Cap.method(…)` clause — both
/// suite-scoped and case-scoped — targeting the same capability `cap`. The
/// resolved [`CapabilityDecl`] supplies each overridden method's parameter names
/// and return type for stub emission.
#[derive(Debug, Clone)]
pub struct ResolvedStub {
    /// The capability being overridden (a declared/consumed seam of the target).
    pub cap: String,
    /// The capability declaration, for op parameter names and return types.
    pub cap_decl: CapabilityDecl,
    /// #3892: when the seam is a consumed context's services rather than a
    /// capability, that context's qualified name. `cap_decl` is then a synthetic
    /// capability with one operation per stubbed service (its parameters and
    /// return type those of the service's `on call` handler), so the stub
    /// machinery treats a service as an operation.
    pub service_context: Option<String>,
    /// #4215: when the seam is an agent the target context declares rather than a capability,
    /// `cap_decl` is a synthetic capability with one operation per stubbed agent handler (its
    /// parameters and return type those of the handler), and the clauses end `faulted` or
    /// `unreachable` alone. An agent stub is not a `deps` entry: the test runtime intercepts
    /// the agent's own calls (`stubAgents`).
    pub agent: bool,
    /// The `stub` clauses for this capability, in match order (case-scoped
    /// first so they take precedence over suite-scoped in the emitted if-chain).
    pub clauses: Vec<StubClause>,
    /// #291: parallel to `clauses` — which runs each clause applies to.
    pub clause_scopes: Vec<StubScope>,
    /// #2850: parallel to `clauses` — the `fixture`s of the suite declaring each
    /// clause, which its values and argument patterns may name.
    pub clause_fixtures: Vec<Vec<FixtureDecl>>,
    /// #2907: parallel to `clauses` — the helper `fn`s of the suite declaring
    /// each clause, which its values and argument patterns may call.
    pub clause_fns: Vec<Vec<FnDecl>>,
    /// #3111: parallel to `clauses` — the `type`s and `const`s of the suite
    /// declaring each clause, which its values may name.
    pub clause_types: Vec<Vec<TypeDecl>>,
    pub clause_consts: Vec<Vec<ConstDecl>>,
    /// #4348/#4373: parallel to `clauses` — the test file declaring each clause, so a clause's
    /// value is checked and emitted in its own suite's view.
    pub clause_paths: Vec<PathBuf>,
    /// #4373: parallel to `clauses` — what the suite declaring each clause `uses`.
    pub clause_suite_uses: Vec<Vec<String>>,
    /// The test file declaring the first clause — the recording context for
    /// edges in its value expressions (v0.25).
    ///
    /// ADR 0198/0201: a *recording context* is an index key, so this is the
    /// file's **identity** (project-relative), not its `include`-root-relative
    /// unit path. Everything the index keys must name a file the round
    /// analysed.
    pub identity_path: PathBuf,
}

/// P5.4 (`design/tracks/semantics-in-the-checker.md` §6): the checking half
/// of `test <target>` suite processing — target resolution, duplicate-case-
/// name detection, `stub`-clause resolution, and case/property body
/// type-checking. Formerly Phases 2-4 of `bynk-emit`'s own `process_tests`;
/// Phase 5 (TypeScript emission) stays in
/// `bynk-driver::project::tests_emit::process_tests`, which calls this
/// function for its checking half and then emits only for the targets this
/// returns — every target this function resolves, has no duplicate case
/// names, and whose bodies type-check clean is exactly "ready for
/// emission". `bynk_check::analysis::analyse_project` calls this too and
/// discards the returned map — it never emits, so only the diagnostic/
/// `RefSink` side effects matter there. Closes category 7 of
/// `bynk-check/src/analysis.rs`'s own residual-gap accounting, alongside
/// [`phase_integration_bodies`].
#[allow(clippy::too_many_arguments)]
pub fn phase_test_bodies(
    test_groups: &BTreeMap<String, Vec<usize>>,
    parsed: &[ParsedFile],
    kinds: &BTreeMap<String, UnitKind>,
    unit_tables: &HashMap<String, UnitTable>,
    exports_visibility: &HashMap<String, HashMap<String, Visibility>>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
    unit_uses: &HashMap<String, Vec<String>>,
    // #3162: the declarations recovery skipped, per unit. A case that names
    // one of its target's (or a used unit's) skipped declarations is not told
    // the name is unknown: the syntax error already says why.
    broken: &crate::project_model::BrokenDeclNames,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    locals: &mut LocalsSink,
    tys: &Arc<Types>,
    // #3108: the migrations' schemas, which a literal D1 statement in a case or
    // property body is prepared against, as in a production body.
    d1_sql: Option<&crate::d1_sql::D1Sql>,
) -> HashMap<String, HashMap<String, ResolvedStub>> {
    let mut ready: HashMap<String, HashMap<String, ResolvedStub>> = HashMap::new();

    let mut sorted_targets: Vec<&String> = test_groups.keys().collect();
    sorted_targets.sort();

    for target_name in sorted_targets {
        let indices = test_groups.get(target_name).unwrap();
        // -- Phase 2: target resolution --
        let target_kind = match kinds.get(target_name) {
            Some(k) => *k,
            None => {
                let span = first_test_target_span(indices, parsed);
                errors.push(
                    CompileError::new(
                        "bynk.suite.unknown_target",
                        span,
                        format!(
                            "test target `{target_name}` is not a declared commons or context in this project",
                        ),
                    )
                    .with_note(
                        "the target of a `test` declaration must be a commons or context declared elsewhere in the project",
                    ),
                );
                continue;
            }
        };

        // -- Phase 2: duplicate test case names --
        let mut seen_cases: HashMap<String, Span> = HashMap::new();
        let mut had_dup = false;
        for &i in indices {
            if let Some(t) = parsed[i].test() {
                for case in &t.cases {
                    if let Some(prev) = seen_cases.get(&case.name) {
                        had_dup = true;
                        errors.push(
                            CompileError::new(
                                "bynk.suite.duplicate_case_name",
                                case.name_span,
                                format!(
                                    "test case `\"{}\"` is declared more than once in tests targeting `{target_name}`",
                                    case.name
                                ),
                            )
                            .with_label(*prev, "previously declared here"),
                        );
                    } else {
                        seen_cases.insert(case.name.clone(), case.name_span);
                    }
                }
            }
        }

        // -- #2134: each suite's and case's `env` clauses. --
        for &i in indices {
            if let Some(t) = parsed[i].test() {
                crate::test_env::check_env_clauses(t, errors);
            }
        }

        // -- Phase 3: resolve `stub` clauses (v0.118, testing track slice 6).
        // Both suite-scoped and case-scoped `stub` fold into one per-seam
        // override map. Case-scoped clauses are collected first so they take
        // precedence over suite-scoped ones in the emitted first-match if-chain
        // (the case > suite > default order). Each clause applies only to its
        // own case's run, or its own suite's cases (#291, #1860). Runs
        // unconditionally, even when `had_dup` — its own diagnostics still
        // fire, matching `process_tests`'s original Phase 2/3 ordering.
        let target_stubs = resolve_stubs(
            target_name,
            target_kind,
            indices,
            parsed,
            unit_tables,
            unit_consumes,
            unit_consumes_aliases,
            errors,
        );

        crate::stub_agent::refuse_agent_stubs_above_unit(
            unit_tables.get(target_name),
            indices,
            parsed,
            errors,
        );

        if had_dup {
            // Skip body/type-checking for this target; we have name conflicts.
            continue;
        }

        // -- Phase 4: type-check bodies. --
        // (We build a resolved view targeting either commons or context;
        // mock bodies are type-checked with the mocked entity's privileges.)
        let bodies_errs = check_test_bodies(
            target_name,
            target_kind,
            indices,
            parsed,
            &target_stubs,
            unit_tables,
            exports_visibility,
            unit_consumes,
            unit_consumes_aliases,
            unit_uses,
            refs,
            locals,
            tys,
            d1_sql,
        );
        // #2618: the suite sees its target's private declarations, but not
        // those of a commons the target or the suite uses: a reference to one
        // of those reads as `bynk.visibility.private_item`.
        let bodies_errs = match unit_tables.get(target_name) {
            Some(local) => {
                let mut used: Vec<String> = unit_uses.get(target_name).cloned().unwrap_or_default();
                for &i in indices {
                    for u in parsed[i].uses() {
                        let q = u.target.joined();
                        if !used.contains(&q) {
                            used.push(q);
                        }
                    }
                }
                let private = resolver::private_imports_in(
                    local,
                    used.iter()
                        .filter_map(|t| unit_tables.get(t).map(|u| (t, u))),
                );
                resolver::rewrite_private_references(bodies_errs, &private)
            }
            None => bodies_errs,
        };
        // #3162: as `prepare_unit_check_ctx` does for a unit's own files, the
        // names visible to the suite are its target's and those of the units
        // the target `uses` or `consumes`. The echoes still fail the target.
        // The suite's own `uses` count too, as in the private-reference gate
        // above: it may use a commons its target does not.
        let visible_broken = visible_broken_names(
            std::slice::from_ref(target_name),
            indices,
            parsed,
            unit_uses,
            unit_consumes,
            broken,
        );
        let bodies_failed = any_error(&bodies_errs);
        errors.extend(resolver::split_broken_decl_echoes(bodies_errs, &visible_broken).0);

        if bodies_failed {
            continue;
        }

        ready.insert(target_name.clone(), target_stubs);
    }

    ready
}

/// v0.118: resolve every `stub Cap.method(…)` clause targeting a unit into a
/// per-capability [`ResolvedStub`] (testing track slice 6, ADR 0154). Both
/// suite-scoped and case-scoped clauses fold in; a capability that is neither a
/// declared seam of the target nor reachable through a consumed context is
/// `bynk.stub.not_a_seam`, an unknown method is `bynk.stub.unknown_op`,
/// and an empty `returns each []` is `bynk.stub.bad_sequence`.
#[allow(clippy::too_many_arguments)]
fn resolve_stubs(
    target_name: &str,
    target_kind: UnitKind,
    indices: &[usize],
    parsed: &[ParsedFile],
    unit_tables: &HashMap<String, UnitTable>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
    errors: &mut Vec<CompileError>,
) -> HashMap<String, ResolvedStub> {
    let target_table = unit_tables.get(target_name);
    let target_consumed = unit_consumes.get(target_name).cloned().unwrap_or_default();

    // Collect clauses tagged with the declaring file and the cases each
    // applies to. Case-scoped first so they precede suite-scoped clauses in
    // each capability's match order.
    type Collected = (
        StubClause,
        StubScope,
        TestTier,
        PathBuf,
        Vec<FixtureDecl>,
        Vec<FnDecl>,
        Vec<TypeDecl>,
        Vec<ConstDecl>,
    );
    let mut collected: Vec<Collected> = Vec::new();
    for &i in indices {
        let Some(t) = parsed[i].test() else { continue };
        for case in &t.cases {
            for pc in &case.stubs {
                collected.push((
                    pc.clone(),
                    StubScope::Case(case.name.clone()),
                    case_effective_tier(case, t),
                    parsed[i].identity_path(),
                    t.fixtures.clone(),
                    t.fns.clone(),
                    t.types.clone(),
                    t.consts.clone(),
                ));
            }
        }
    }
    // #1860: a suite-scoped clause applies to its own suite's runs, which
    // matters only when another suite targets the same unit: all of them are
    // emitted into one module.
    let suites = indices
        .iter()
        .filter(|&&i| parsed[i].test().is_some())
        .count();
    for &i in indices {
        let Some(t) = parsed[i].test() else { continue };
        let scope = match suite_ordinal(i, indices, parsed) {
            Some(n) if suites > 1 => StubScope::Suite(n),
            _ => StubScope::Every,
        };
        // #5253: a suite-level clause is above `unit` only when every case of its suite runs above it.
        let tier = if !t.cases.is_empty()
            && t.cases
                .iter()
                .all(|c| case_effective_tier(c, t) != TestTier::Unit)
        {
            TestTier::Integration
        } else {
            TestTier::Unit
        };
        for pc in &t.stubs {
            collected.push((
                pc.clone(),
                scope.clone(),
                tier,
                parsed[i].identity_path(),
                t.fixtures.clone(),
                t.fns.clone(),
                t.types.clone(),
                t.consts.clone(),
            ));
        }
    }

    // Resolve a capability name to its declaration (#5253). At `unit` the seams are exactly the
    // ones `expect … called` accepts ([`unit_seam_decl`]): what the target declares, or flattens
    // from an adapter (`consumes bynk { Random }`). Above `unit` the adapters' real bindings run, so
    // a capability a consumed adapter's provider is `given` is a seam too ([`adapter_given_decl`]).
    let resolve_cap = |name: &str, tier: TestTier| -> Option<CapabilityDecl> {
        unit_seam_decl(target_name, name, &target_consumed, unit_tables).or_else(|| {
            (tier != TestTier::Unit)
                .then(|| adapter_given_decl(&target_consumed, name, unit_tables))
                .flatten()
        })
    };

    let mut out: HashMap<String, ResolvedStub> = HashMap::new();
    for (pc, scope, tier, identity_path, fixtures, fns, types, consts) in collected {
        let cap_name = pc.capability.name.clone();
        let resolve_cap = |name: &str| resolve_cap(name, tier);
        // #3892: a consumed context named by its alias or qualified path is a
        // seam for its services.
        let consumed_ctx = resolve_cap(&cap_name).is_none().then(|| {
            unit_consumes_aliases
                .get(target_name)
                .and_then(|a| a.get(&cap_name).cloned())
                .or_else(|| target_consumed.iter().find(|q| **q == cap_name).cloned())
        });
        if let Some(Some(ctx)) = consumed_ctx {
            resolve_service_stub(
                &ctx,
                &cap_name,
                pc,
                scope,
                identity_path,
                fixtures,
                fns,
                types,
                consts,
                unit_tables,
                &mut out,
                errors,
            );
            continue;
        }
        // #4215: an agent the target declares is a seam too, stubbed at the agent's own calls.
        if resolve_cap(&cap_name).is_none() {
            if let Some(agent) = crate::stub_agent::target_agent(target_table, &cap_name) {
                crate::stub_agent::resolve_agent_stub(
                    agent,
                    pc,
                    scope,
                    identity_path,
                    fixtures,
                    fns,
                    types,
                    consts,
                    &mut out,
                    errors,
                );
                continue;
            }
            if let Some(e) =
                crate::stub_agent::other_context_agent_error(&pc, target_name, unit_tables)
            {
                errors.push(e);
                continue;
            }
        }
        let Some(cap_decl) = resolve_cap(&cap_name) else {
            // Commons have no seams at all; contexts may still name a
            // non-existent capability. Either way it is not a seam.
            let note = crate::cap_params::parameter_seam_note(&cap_name, target_kind, unit_tables)
            .or_else(|| unreached_adapter_note(target_name, &cap_name, &target_consumed, unit_tables))
            .unwrap_or_else(|| {
                if target_kind == UnitKind::Commons {
                    "a commons suite's seams are the doubles of the capabilities its commons selects, and its suite-local instances".to_string()
                } else {
                    "a `stub` clause names a capability the target context declares or reaches through a consumed context".to_string()
                }
            });
            errors.push(
                CompileError::new(
                    "bynk.stub.not_a_seam",
                    pc.capability.span,
                    format!("`{cap_name}` is not a capability seam of `{target_name}`",),
                )
                .with_note(note),
            );
            continue;
        };
        let Some(op_decl) = cap_decl.ops.iter().find(|o| o.name.name == pc.method.name) else {
            errors.push(CompileError::new(
                "bynk.stub.unknown_op",
                pc.method.span,
                format!(
                    "`{}` is not an operation of capability `{cap_name}`",
                    pc.method.name
                ),
            ));
            continue;
        };
        // #926 (Decision F), #3945: a generic capability operation is stubbed through its
        // explicit type arguments (`stub Cap.op[T](…)`), the way a call site names them (ADR
        // 0281), so the value is typed with `T` substituted. Without them the stub's value has
        // no type to construct.
        if let Some(why) = stub_type_args_error(op_decl, &pc, &cap_name) {
            errors.push(why);
            continue;
        }
        if let StubRhs::ReturnsEach(outcomes, span) = &pc.rhs
            && outcomes.is_empty()
        {
            errors.push(CompileError::new(
                "bynk.stub.bad_sequence",
                *span,
                format!(
                    "`stub {cap_name}.{} returns each []` has no outcomes — a sequence needs at least one",
                    pc.method.name
                ),
            ));
            continue;
        }
        let entry = out.entry(cap_name.clone()).or_insert_with(|| ResolvedStub {
            cap: cap_name.clone(),
            cap_decl: cap_decl.clone(),
            service_context: None,
            agent: false,
            clauses: Vec::new(),
            clause_scopes: Vec::new(),
            clause_fixtures: Vec::new(),
            clause_fns: Vec::new(),
            clause_types: Vec::new(),
            clause_consts: Vec::new(),
            clause_paths: Vec::new(),
            clause_suite_uses: Vec::new(),
            identity_path: identity_path.clone(),
        });
        entry.clause_paths.push(identity_path);
        entry.clauses.push(pc);
        entry.clause_scopes.push(scope);
        entry.clause_fixtures.push(fixtures);
        entry.clause_fns.push(fns);
        entry.clause_types.push(types);
        entry.clause_consts.push(consts);
    }
    // #4373: what each clause's declaring suite `uses`, for emitting its value in that view.
    for rp in out.values_mut() {
        rp.clause_suite_uses = rp
            .clause_paths
            .iter()
            .map(|path| {
                indices
                    .iter()
                    .filter_map(|&i| {
                        parsed[i]
                            .test()
                            .filter(|_| parsed[i].identity_path() == *path)
                    })
                    .flat_map(|t| t.uses.iter().map(|u| u.target.joined()))
                    .collect()
            })
            .collect();
    }
    out
}

/// #3945: the error a stub's explicit type arguments earn against the operation they name, if
/// any: a generic operation needs all of them, and any other takes none.
fn stub_type_args_error(
    op_decl: &CapabilityOp,
    pc: &StubClause,
    cap_name: &str,
) -> Option<CompileError> {
    let want = op_decl.type_params.len();
    if want == 0 && pc.type_args.is_empty() {
        return None;
    }
    if want == 0 {
        return Some(CompileError::new(
            "bynk.generics.type_arg_mismatch",
            pc.method.span,
            format!(
                "`{cap_name}.{}` takes no type arguments, but the `stub` gives {}",
                pc.method.name,
                pc.type_args.len()
            ),
        ));
    }
    // #4116: only the leading type parameters no operation parameter mentions need writing; the
    // rest (`K` in `claim[K: Key](key: K, …)`) stay open and the clause matches any of them.
    let need = stub_type_args_needed(op_decl);
    if pc.type_args.is_empty() && need > 0 {
        return Some(
            CompileError::new(
                "bynk.stub.generic_op",
                pc.method.span,
                format!(
                    "`{cap_name}.{}` declares its own type parameter, so a `stub` of it names the type argument",
                    pc.method.name
                ),
            )
            .with_note(format!(
                "write `stub {cap_name}.{}[<type>](…) returns …`, naming the type as the call site does; to test through the capability's real (external) provider instead, leave the operation unstubbed",
                pc.method.name
            )),
        );
    }
    if pc.type_args.len() > want || (!pc.type_args.is_empty() && pc.type_args.len() < need) {
        let takes = if need == want {
            need.to_string()
        } else {
            format!("{need} to {want}")
        };
        return Some(CompileError::new(
            "bynk.generics.type_arg_mismatch",
            pc.method.span,
            format!(
                "`{cap_name}.{}` takes {takes} type argument(s), but the `stub` gives {}",
                pc.method.name,
                pc.type_args.len()
            ),
        ));
    }
    None
}

/// #4116: how many leading type arguments a `stub` or call must write: up to the last type
/// parameter that no parameter of the operation mentions (nothing else determines it).
pub fn stub_type_args_needed(op: &CapabilityOp) -> usize {
    op.type_params
        .iter()
        .enumerate()
        .rev()
        .find(|(_, tp)| {
            !op.params.iter().any(|p| {
                crate::checker::codable::mentions_any(
                    &p.type_ref,
                    std::slice::from_ref(&tp.name.name),
                )
            })
        })
        .map_or(0, |(i, _)| i + 1)
}

impl ResolvedStub {
    /// #3945: the operation clause `idx` answers, with the clause's explicit type arguments
    /// substituted for the operation's type parameters (`dedup[Outcome]` is
    /// `fn dedup(key: String) -> Effect[Option[Outcome]]`). The declared operation for a clause
    /// without any; `None` when the clause names no operation of the seam.
    pub fn op_for_clause(&self, idx: usize) -> Option<CapabilityOp> {
        let clause = self.clauses.get(idx)?;
        let op = self
            .cap_decl
            .ops
            .iter()
            .find(|o| o.name.name == clause.method.name)?;
        if op.type_params.is_empty() || clause.type_args.is_empty() {
            return Some(op.clone());
        }
        let subst: HashMap<String, TypeRef> = op
            .type_params
            .iter()
            .zip(&clause.type_args)
            .map(|(p, a)| (p.name.name.clone(), a.clone()))
            .collect();
        let mut out = op.clone();
        out.type_params = op
            .type_params
            .iter()
            .skip(clause.type_args.len())
            .cloned()
            .collect();
        for p in &mut out.params {
            p.type_ref = crate::wire::subst_type_ref(&p.type_ref, &subst);
        }
        out.return_type = crate::wire::subst_type_ref(&out.return_type, &subst);
        Some(out)
    }
}

/// #3892: fold a `stub <context>.<service>(…)` clause into the seam map. The
/// consumed context is the seam and each stubbed service one operation of it,
/// typed from the service's `on call` handler, so the clause is checked and
/// lowered as a capability operation is.
#[allow(clippy::too_many_arguments)]
fn resolve_service_stub(
    ctx: &str,
    seam: &str,
    pc: StubClause,
    scope: StubScope,
    identity_path: PathBuf,
    fixtures: Vec<FixtureDecl>,
    fns: Vec<FnDecl>,
    types: Vec<TypeDecl>,
    consts: Vec<ConstDecl>,
    unit_tables: &HashMap<String, UnitTable>,
    out: &mut HashMap<String, ResolvedStub>,
    errors: &mut Vec<CompileError>,
) {
    // #3945: a service takes no type arguments.
    if !pc.type_args.is_empty() {
        errors.push(CompileError::new(
            "bynk.generics.type_arg_mismatch",
            pc.method.span,
            format!(
                "`{seam}.{}` is a service and takes no type arguments, but the `stub` gives {}",
                pc.method.name,
                pc.type_args.len()
            ),
        ));
        return;
    }
    let handler = unit_tables
        .get(ctx)
        .and_then(|t| t.services.get(&pc.method.name))
        .and_then(|s| s.handlers.iter().find(|h| h.kind == HandlerKind::Call));
    let Some(handler) = handler else {
        errors.push(
            CompileError::new(
                "bynk.stub.unknown_op",
                pc.method.span,
                format!("`{}` is not a service of `{ctx}`", pc.method.name),
            )
            .with_note("a `stub` on a consumed context names one of its services"),
        );
        return;
    };
    if let StubRhs::ReturnsEach(outcomes, span) = &pc.rhs
        && outcomes.is_empty()
    {
        errors.push(CompileError::new(
            "bynk.stub.bad_sequence",
            *span,
            format!(
                "`stub {seam}.{} returns each []` has no outcomes — a sequence needs at least one",
                pc.method.name
            ),
        ));
        return;
    }
    let op = CapabilityOp {
        name: pc.method.clone(),
        type_params: Vec::new(),
        params: handler.params.clone(),
        return_type: handler.return_type.clone(),
        annotations: Vec::new(),
        documentation: None,
        span: handler.span,
        trivia: Default::default(),
    };
    let entry = out.entry(seam.to_string()).or_insert_with(|| ResolvedStub {
        cap: seam.to_string(),
        cap_decl: CapabilityDecl {
            name: pc.capability.clone(),
            ops: Vec::new(),
            derived: None,
            documentation: None,
            span: pc.capability.span,
            trailing_comments: Vec::new(),
            trivia: Default::default(),
        },
        service_context: Some(ctx.to_string()),
        agent: false,
        clauses: Vec::new(),
        clause_scopes: Vec::new(),
        clause_fixtures: Vec::new(),
        clause_fns: Vec::new(),
        clause_types: Vec::new(),
        clause_consts: Vec::new(),
        clause_paths: Vec::new(),
        clause_suite_uses: Vec::new(),
        identity_path: identity_path.clone(),
    });
    entry.clause_paths.push(identity_path);
    if !entry
        .cap_decl
        .ops
        .iter()
        .any(|o| o.name.name == op.name.name)
    {
        entry.cap_decl.ops.push(op);
    }
    entry.clauses.push(pc);
    entry.clause_scopes.push(scope);
    entry.clause_fixtures.push(fixtures);
    entry.clause_fns.push(fns);
    entry.clause_types.push(types);
    entry.clause_consts.push(consts);
}

/// v0.118: infer a `system`-tier suite's wired participants — the target's
/// transitive `consumes` closure (testing track slice 6). A BFS from the target
/// following `consumes` edges; the returned list starts with the target and
/// includes every context reachable through it (deterministic breadth order).
/// #1856: contexts only. A unit consumed for its capabilities alone
/// (`consumes bynk { Clock }`, an adapter) is provided in-process by the
/// composition root: no Worker, no Service Binding, no wire to cross. The
/// walk still passes through one, but it is no participant.
pub fn infer_participants(
    target: &str,
    unit_consumes: &HashMap<String, Vec<String>>,
    kinds: &BTreeMap<String, UnitKind>,
) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut order: Vec<String> = Vec::new();
    let mut queue: Vec<String> = vec![target.to_string()];
    seen.insert(target.to_string());
    let mut head = 0;
    while head < queue.len() {
        let node = queue[head].clone();
        head += 1;
        order.push(node.clone());
        if let Some(deps) = unit_consumes.get(&node) {
            for d in deps {
                if seen.insert(d.clone()) {
                    queue.push(d.clone());
                }
            }
        }
    }
    order.retain(|u| kinds.get(u) == Some(&UnitKind::Context));
    order
}

/// #1959: the contexts a `system`-tier suite's harness stands up as Workers:
/// [`infer_participants`]' set, plus every context subscribing to an event
/// one of them declares, plus *its* `consumes` closure, transitively. A
/// subscriber consumes its publisher, and `consumes` cycles are refused, so
/// no subscriber of the target is ever in the target's own closure; without
/// it here, the fan-out would deliver to nobody. Only the harness widens: a
/// case still reaches just [`infer_participants`]' set. Target first, then
/// breadth order.
pub fn infer_harness_participants(
    target: &str,
    unit_consumes: &HashMap<String, Vec<String>>,
    kinds: &BTreeMap<String, UnitKind>,
    event_subscribers: &BTreeMap<(String, String), Vec<(String, String)>>,
) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut order: Vec<String> = Vec::new();
    let mut queue: Vec<String> = vec![target.to_string()];
    seen.insert(target.to_string());
    let mut head = 0;
    while head < queue.len() {
        let node = queue[head].clone();
        head += 1;
        order.push(node.clone());
        let consumed = unit_consumes.get(&node).into_iter().flatten();
        let subscribers = event_subscribers
            .iter()
            .filter(|((owner, _), _)| *owner == node)
            .flat_map(|(_, subs)| subs.iter().map(|(ctx, _)| ctx));
        for next in consumed.chain(subscribers) {
            if seen.insert(next.clone()) {
                queue.push(next.clone());
            }
        }
    }
    order.retain(|u| kinds.get(u) == Some(&UnitKind::Context));
    order
}

/// P5.4 (`design/tracks/semantics-in-the-checker.md` §6): the checking half
/// of `test integration "name"` suite processing — participant inference,
/// the `system`-needs-a-serialisation-edge gate, duplicate-case-name
/// detection, the harness-root cross-context view, and per-case body
/// type-checking (including the `Wire`/`by Nobody` tier gates). Formerly the
/// pre-emission logic of `bynk-emit`'s own `process_integration_tests`;
/// emission stays in `bynk-driver::project::tests_emit::process_integration_tests`,
/// which calls this function for its checking half and then emits only for
/// the groups this returns. Unlike [`phase_test_bodies`]'s `ResolvedStub`
/// map, the only thing worth handing back here is the harness's
/// [`resolver::CrossContextInfo`] — it's built from clone-heavy maps
/// (`harness_consumes`/`harness_uses`), so recomputing it a second time on
/// the emit side would be wasted work. `participants`/`uses_targets`/
/// `case_inputs` are cheap and pure (a BFS, a linear scan), so the emit-side
/// loop recomputes those itself from `parsed`/`unit_consumes`, using the
/// now-relocated [`infer_participants`]. `bynk_check::analysis::analyse_project`
/// calls this too and discards the returned map — it never emits. Closes
/// category 7 of `bynk-check/src/analysis.rs`'s own residual-gap accounting,
/// alongside [`phase_test_bodies`].
#[allow(clippy::too_many_arguments)]
pub fn phase_integration_bodies(
    integration_groups: &BTreeMap<String, Vec<usize>>,
    parsed: &[ParsedFile],
    kinds: &BTreeMap<String, UnitKind>,
    unit_tables: &HashMap<String, UnitTable>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
    unit_uses: &HashMap<String, Vec<String>>,
    // #3162: the declarations recovery skipped, per unit.
    broken: &crate::project_model::BrokenDeclNames,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    tys: &Arc<Types>,
    // #3147: the migrations' schemas, which a `D1.peek` read is prepared against.
    d1_sql: Option<&crate::d1_sql::D1Sql>,
) -> HashMap<String, resolver::CrossContextInfo> {
    let mut ready: HashMap<String, resolver::CrossContextInfo> = HashMap::new();

    let mut sorted: Vec<&String> = integration_groups.keys().collect();
    sorted.sort();

    for group_name in sorted {
        let indices = integration_groups.get(group_name).unwrap();
        let first = indices[0];
        let Some(decl) = parsed[first].integration() else {
            continue;
        };
        // v0.118: there is no `suite` string any more — the wired suite is named
        // for its target context. The participant set is INFERRED from the
        // target's transitive `consumes` closure (no `wires` list).
        let suite_target = decl.target.joined();
        let participants = infer_participants(&suite_target, unit_consumes, kinds);

        let mut bad = false;

        // v0.118 / testing-the-boundary Slice B: a `system` suite needs a real
        // **serialisation edge** — not merely ≥ 2 participants. The original rule
        // (`participants.len() < 2`) was a proxy for "nothing to serialise
        // across", exact only when the sole edge was cross-context. A single
        // context that exposes an `http` service has a real edge (the public
        // boundary: deserialise → handler → serialise), so it qualifies.
        //
        // `http`, `queue`, `email`, `from websocket` and (#3898) `from Events` qualify; see [`has_serialisation_edge`].
        let has_serialisation_edge = unit_tables
            .get(&suite_target)
            .is_some_and(has_serialisation_edge);
        if participants.len() < 2 && !has_serialisation_edge {
            errors.push(
                CompileError::new(
                    "bynk.tier.system_needs_wire",
                    decl.target.span,
                    format!(
                        "`system`-tier suite for `{suite_target}` has no serialisation edge — the target consumes no other context and exposes no `http`, `queue`, `email` or `from websocket` service",
                    ),
                )
                .with_note(
                    "a `system` case crosses a real serialise → JSON → deserialise boundary; this target has none to cross, so `unit` already covers it",
                ),
            );
            bad = true;
        }

        // -- Duplicate case names within the suite. --
        let mut seen_cases: HashMap<String, Span> = HashMap::new();
        for &i in indices {
            let Some(d) = parsed[i].integration() else {
                continue;
            };
            for case in &d.cases {
                if let Some(prev) = seen_cases.get(&case.name) {
                    errors.push(
                        CompileError::new(
                            "bynk.suite.duplicate_case_name",
                            case.name_span,
                            format!(
                                "test case `\"{}\"` is declared more than once in tests targeting `{suite_target}`",
                                case.name
                            ),
                        )
                        .with_label(*prev, "previously declared here"),
                    );
                    bad = true;
                } else {
                    seen_cases.insert(case.name.clone(), case.name_span);
                }
            }
        }

        // -- #2134: each suite's and case's `env` clauses. --
        for &i in indices {
            if let Some(d) = parsed[i].integration() {
                crate::test_env::check_env_clauses(d, errors);
            }
        }

        // -- #1738: a `system` case can't share a suite with lower-tier ones. --
        // Reported without marking the suite `bad`: the per-case tier gates
        // below (`Wire`, `by Nobody`) still check its bodies, and any error
        // already stops emission.
        // A suite with any `system` case is emitted, whole, as the wired module
        // that drives deployed Workers, where a service is addressed by its
        // context path (`shop.orders.place(…)`), not `place.call(…)`. A lower-
        // tier case there has no in-process target to call (it lowered to
        // `/* unknown */`), so the tiers are kept to separate suites.
        for &i in indices {
            let Some(d) = parsed[i].integration() else {
                continue;
            };
            let suite_is_system = d.tier == Some(bynk_syntax::ast::TestTier::System);
            let has_lower = d
                .cases
                .iter()
                .any(|c| case_effective_tier(c, d) != bynk_syntax::ast::TestTier::System);
            if !has_lower {
                continue;
            }
            for case in &d.cases {
                let tier = case_effective_tier(case, d);
                // In a `system` suite, flag each case that steps down; in any
                // other suite, flag each case that steps up to `system`.
                let flagged = if suite_is_system {
                    tier != bynk_syntax::ast::TestTier::System
                } else {
                    case.tier == Some(bynk_syntax::ast::TestTier::System)
                };
                if !flagged {
                    continue;
                }
                let (message, advice) = if suite_is_system {
                    (
                        format!(
                            "case `\"{}\"` is `{}`-tier, but its suite is `as system`",
                            case.name,
                            tier.as_str()
                        ),
                        format!(
                            "move this case into a separate `suite {suite_target}` without `as system`"
                        ),
                    )
                } else {
                    (
                        format!(
                            "case `\"{}\"` is `as system`, but other cases in its suite run below `system`",
                            case.name
                        ),
                        format!(
                            "move this case into its own `suite {suite_target} as system {{ … }}`, addressing an `http`, `queue` or `email` service by its name (`api.GET(…)`, `jobs.message(…)`) and an `on call` handler by its context path (`<context>.<service>.<handler>(…)`)"
                        ),
                    )
                };
                errors.push(
                    CompileError::new("bynk.tier.mixed_system_suite", case.name_span, message)
                        .with_note(format!(
                            "a `system` case runs against the Workers runtime (a local one, or deployed Workers with `bynk test --against`), so its suite holds `system` cases only; {advice}"
                        )),
                );
            }
        }

        // -- #2026: a `stub` has nothing to override at `system`. --
        refuse_stubs_at_system(indices, parsed, &suite_target, errors);

        if bad {
            continue;
        }

        // -- Build the harness-root cross-context view (consumes all). --
        let harness_name = group_name.clone();
        let uses_targets = suite_uses_targets(indices, parsed);
        // The same key is the target's own, but nothing is lost: `participants` is
        // the target's `consumes` closure (contexts only, and the view reads only
        // contexts), so it is a superset of the entry it replaces (#2832).
        let mut harness_consumes = unit_consumes.clone();
        harness_consumes.insert(harness_name.clone(), participants.clone());
        // #2832: the harness is named for its target, so its entry here is the
        // target's own. The target's `uses` stay (they are what its consumed
        // view, `contract_types_for`, resolves a commons type through) and the
        // suite's own `uses` join them, where an overwrite lost the commons
        // types of the context under test and typed a call to a service
        // returning one as `()`.
        let mut harness_uses = unit_uses.clone();
        let entry = harness_uses.entry(harness_name.clone()).or_default();
        for u in &uses_targets {
            if !entry.contains(u) {
                entry.push(u.clone());
            }
        }
        let cross_context = build_cross_context_info(
            &harness_name,
            &harness_consumes,
            unit_consumes_aliases,
            &harness_uses,
            unit_tables,
        );

        // -- Type-check each case body. --
        let mut body_errs: Vec<CompileError> = Vec::new();
        // #1814: the harness view every case is checked in, closed over the
        // types its declarations reach.
        let view = suite_view(
            indices,
            parsed,
            (&uses_targets, &participants),
            unit_tables,
            unit_uses,
        );
        // Review of #1814: the harness pairs the suite's own `uses` with the
        // participants, which no unit's closure sees together, so a reached
        // name one of them already binds is reported here, at the suite's
        // `uses` the reaching declaration came through (or its target, for a
        // participant's).
        for c in &view.conflicts {
            let span = indices
                .iter()
                .filter_map(|&i| parsed[i].integration())
                .flat_map(|d| &d.uses)
                .find(|u| u.target.joined() == c.via)
                .map(|u| u.target.span)
                .unwrap_or(decl.target.span);
            let names = c
                .bound
                .as_ref()
                .map(|b| format!("`{b}`'s type"))
                .unwrap_or_else(|| "another declaration".to_string());
            body_errs.push(view_conflict_error(c, span, &names));
        }
        // v0.25: the harness root is a synthetic namespace — declare its
        // resolution order (uses first, then participants) for assembly.
        let mut harness_resolution = uses_targets.clone();
        harness_resolution.extend(participants.iter().cloned());
        refs.declare_namespace(&harness_name, harness_resolution);
        for &i in indices {
            let Some(d) = parsed[i].integration() else {
                continue;
            };
            let suite_from = body_errs.len();
            // #2834: as for a unit suite, a system suite's helpers are
            // definitions of their own file's namespace.
            let namespace = if SuiteItems::of(d).is_empty() {
                harness_name.clone()
            } else {
                let ns = suite_helper_namespace(&harness_name, &parsed[i].identity_path());
                let mut resolution = uses_targets.clone();
                resolution.extend(participants.iter().cloned());
                refs.declare_namespace(&ns, resolution);
                ns
            };
            refs.enter_file(
                &parsed[i].identity_path(),
                &namespace,
                parsed[i].is_synthetic(),
            );
            // #1814: a reached type resolves in the view, but the suite may
            // not name it.
            body_errs.extend(resolver::check_hidden_type_names_in_suite(
                d,
                None,
                &view.hidden,
            ));
            // #2834: the suite's helpers, checked once in the harness view.
            let mut helper_view = integration_resolved(&view, &cross_context, SuiteItems::NONE);
            check_suite_fixtures_in(
                d,
                &helper_view,
                participants.first().and_then(|p| unit_tables.get(p)),
                &mut body_errs,
            );
            add_suite_fns(
                &mut helper_view,
                SuiteItems {
                    fns: &[],
                    fixtures: &d.fixtures,
                    types: &[],
                    consts: &[],
                },
            );
            check_suite_decls(
                &d.types,
                &d.consts,
                &mut helper_view,
                participants.first().and_then(|p| unit_tables.get(p)),
                &mut body_errs,
                refs,
                &mut LocalsSink::new(),
                tys,
            );
            check_harness_suite_fns(
                d,
                &mut helper_view,
                &participants,
                unit_tables,
                &mut body_errs,
                refs,
                tys,
            );
            // #2906: a suite mixing `system` with lower tiers is already
            // `bynk.tier.mixed_system_suite`. Its lower-tier cases have no
            // harness to run in, so checking them against the harness view
            // would only add false errors (a consumed capability read as
            // "not a seam"); the tier error stands for them.
            let suite_has_system = has_system_case(d);
            for case in &d.cases {
                let unchecked = suite_has_system
                    && case_effective_tier(case, d) != bynk_syntax::ast::TestTier::System;
                // The tier gates below still run on such a case; only its
                // body type-check, which has no harness to run in, is skipped.
                let case_callees = if unchecked {
                    Default::default()
                } else {
                    let body = IntegrationBody {
                        participants: &participants,
                        view: &view,
                        suite: d,
                        case,
                        cross_context: &cross_context,
                        unit_tables,
                        unit_uses,
                    };
                    check_integration_body(
                        &body,
                        d1_sql,
                        parsed[first].source(),
                        &mut body_errs,
                        refs,
                        tys,
                    )
                };
                check_faults_tier(case, case_effective_tier(case, d), &mut body_errs);
                check_snapshot_placement(case, true, &mut body_errs);
                check_ws_refusal_tier(
                    case,
                    case_effective_tier(case, d),
                    &case_callees,
                    &mut body_errs,
                );
                check_call_address_tier(
                    case,
                    case_effective_tier(case, d),
                    &case_callees,
                    &mut body_errs,
                );
                check_extra_headers_tier(
                    case,
                    case_effective_tier(case, d),
                    &case_callees,
                    &mut body_errs,
                );
                check_extra_headers_let(case, &case_callees, &mut body_errs);
                if case_effective_tier(case, d) == bynk_syntax::ast::TestTier::System {
                    check_system_claims_literal(case, &mut body_errs);
                }
                // Slice C: `Wire(…)` is a `system`-only raw argument (it drives the
                // real wire); in a non-`system` case it has no wire to be raw
                // about, so lowering it would silently pass raw text to a direct
                // in-process handler call. Reject it at the tier where it is known.
                check_wire_tier(case, case_effective_tier(case, d), &mut body_errs);
                // #706: `by Nobody` presents no credential to the real auth seam
                // (the 401 path), which exists only at `system`; at a lower tier
                // the handler just runs with no identity, silently not a 401.
                if !matches!(
                    case_effective_tier(case, d),
                    bynk_syntax::ast::TestTier::System
                ) && block_uses_nobody(&case.body)
                {
                    body_errs.push(CompileError::new(
                        "bynk.test.credential_needs_system",
                        case.name_span,
                        format!(
                            "case `\"{}\"` drives `by Nobody` but is not a `system`-tier case",
                            case.name
                        ),
                    ).with_note(
                        "`by Nobody` presents no credential to the real auth seam (the 401 path), which exists only at `system`; promote the case with `as system`, or supply `by <Actor>(<identity>)`",
                    ));
                }
                check_bad_signature_tier(case, case_effective_tier(case, d), &mut body_errs);
            }
            drop_undecodable_warning(&mut body_errs, suite_from, suite_has_system);
        }
        // #3162: a skipped declaration of any participant (or of what the
        // participants and the suite use) is a known name, not an unknown one.
        let visible_broken = visible_broken_names(
            &participants,
            indices,
            parsed,
            unit_uses,
            unit_consumes,
            broken,
        );
        let bodies_failed = any_error(&body_errs);
        errors.extend(resolver::split_broken_decl_echoes(body_errs, &visible_broken).0);
        if bodies_failed {
            continue;
        }

        ready.insert(group_name.clone(), cross_context);
    }

    ready
}

/// #2026: a `stub` has nothing to override at `system`.
///
/// Each participant runs as the Worker it deploys as, and its composition root
/// builds every capability provider from its own `env`, so the harness has no
/// seam to put a double in. Refused rather than accepted and dropped. Reported
/// without marking the suite `bad`, like #1738.
fn refuse_stubs_at_system(
    indices: &[usize],
    parsed: &[ParsedFile],
    suite_target: &str,
    errors: &mut Vec<CompileError>,
) {
    for &i in indices {
        let Some(d) = parsed[i].integration() else {
            continue;
        };
        let system = bynk_syntax::ast::TestTier::System;
        let suite_stubs = d
            .stubs
            .iter()
            .filter(|_| suite_effective_tier_is_system(d))
            .map(|s| (s, "suite"));
        let case_stubs = d
            .cases
            .iter()
            .filter(|c| case_effective_tier(c, d) == system)
            .flat_map(|c| c.stubs.iter().map(|s| (s, "case")));
        for (stub, scope) in suite_stubs.chain(case_stubs) {
            errors.push(
                    CompileError::new(
                        "bynk.stub.at_system",
                        stub.span,
                        format!(
                            "`stub {}.{}` is in a `system`-tier {scope}, where a `stub` has no effect",
                            stub.capability.name, stub.method.name
                        ),
                    )
                    .with_note(
                        "a `system` case runs each context as the Worker it deploys as, which builds its own capability providers; no seam can be overridden there",
                    )
                    .with_note(format!(
                        "move the case into a `suite {suite_target}` below `system` (`unit`, or `as integration`), where a `stub` overrides the seam"
                    )),
                );
        }
    }
}

/// One integration or `system` case, with what its body is checked against.
struct IntegrationBody<'a> {
    participants: &'a [String],
    view: &'a SuiteView,
    suite: &'a SuiteDecl,
    case: &'a Case,
    cross_context: &'a resolver::CrossContextInfo,
    unit_tables: &'a HashMap<String, UnitTable>,
    unit_uses: &'a HashMap<String, Vec<String>>,
}

/// Type-check an integration or `system` case body, then prepare what it
/// `D1.peek`s (#3147) against its participants' migrations. Returns the body's
/// callees.
fn check_integration_body(
    body: &IntegrationBody<'_>,
    d1_sql: Option<&crate::d1_sql::D1Sql>,
    source: &str,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    tys: &Arc<Types>,
) -> HashMap<ExprId, checker::Callee> {
    crate::violates::check_violates_names(
        body.case,
        body.unit_tables,
        body.unit_uses,
        body.participants,
        errors,
    );
    let callees = typecheck_integration_case_body(
        body.participants,
        body.view,
        SuiteItems::of(body.suite),
        body.case,
        body.cross_context,
        body.unit_tables,
        errors,
        refs,
        tys,
    )
    .1;
    if let Some(d1_sql) = d1_sql {
        errors.extend(d1_sql.check_peek_sites(body.unit_tables, &callees, Some(source)));
    }
    callees
}

/// #3162: the declarations recovery skipped in the units a suite can see: the
/// `roots` (its target, or an integration suite's participants), the units
/// they `use` or `consume`, and the units the suite's own files `use` (a suite
/// may use a commons its target does not, as the private-reference gate also
/// allows). A reference to one is a known name, so its unknown-name echo is not
/// reported; the syntax error already says why.
fn visible_broken_names(
    roots: &[String],
    suite_files: &[usize],
    parsed: &[ParsedFile],
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
    broken: &crate::project_model::BrokenDeclNames,
) -> Vec<String> {
    let suite_uses: Vec<String> = suite_files
        .iter()
        .flat_map(|&i| parsed[i].uses())
        .map(|u| u.target.joined())
        .collect();
    roots
        .iter()
        .chain(
            roots
                .iter()
                .flat_map(|r| unit_uses.get(r).into_iter().chain(unit_consumes.get(r)))
                .flatten(),
        )
        .chain(suite_uses.iter())
        .filter_map(|u| broken.get(u))
        .flatten()
        .cloned()
        .collect()
}

/// Whether `target` exposes a service a `system` case drives over a real wire:
/// `http` (`emit_system_http_support` drives `worker.fetch`), `queue`
/// (`emit_system_job_support`, #2136, drives `worker.queue` with a batch whose
/// message body has been through the platform's JSON serialisation) or `email`
/// (#3328: raw MIME through the Worker's `email()` entry, which parses it).
/// `cron` never qualifies on its own: a scheduled event carries only a cron
/// string and a time, so there is nothing to serialise, but a cron address is
/// legal in a suite that already qualifies, and is driven through
/// `worker.scheduled` there.
fn has_serialisation_edge(target: &UnitTable) -> bool {
    target.services.values().any(|s| {
        matches!(
            s.protocol,
            bynk_syntax::ast::ServiceProtocol::Http
                | bynk_syntax::ast::ServiceProtocol::Queue { .. }
                | bynk_syntax::ast::ServiceProtocol::Email { .. }
                // #3901: a deployed WebSocket is a real upgrade through the Worker, and its frames cross the
                // same serialise, JSON, deserialise boundary.
                | bynk_syntax::ast::ServiceProtocol::WebSocket { .. }
                // #3898 (3b): a subscriber, driven through its event queue.
                | bynk_syntax::ast::ServiceProtocol::Events { .. }
                // #3517: a Tail Worker's trace items are decoded by the real `tail()` entry.
                | bynk_syntax::ast::ServiceProtocol::Tail
        )
    })
}

/// Type-check one integration test case body. The body lives in a synthetic
/// harness root that consumes every participant; entry calls
/// (`ctx.service(args)`) are therefore ordinary cross-context calls. The body
/// has type `Effect[Result[(), ExpectationError]]` (modelled as
/// `Effect[Result[(), ValidationError]]`, as in unit tests).
///
/// Returns the body's `expr_types` and `Callee` classification. As
/// [`typecheck_case_body`] does for the unit tier, the **check** path feeds
/// real sinks and the **emit** path reuses it with throwaway ones. #1855: the
/// emit path once lowered with no types at all, so a literal at a refined
/// record field was never branded and the test module failed `tsc`.
#[allow(clippy::too_many_arguments)]
pub fn typecheck_integration_case_body(
    participants: &[String],
    view: &SuiteView,
    // #2834: the declaring suite's helper `fn`s, callable from the body.
    suite_fns: SuiteItems<'_>,
    case: &Case,
    cross_context: &resolver::CrossContextInfo,
    unit_tables: &HashMap<String, UnitTable>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    tys: &Arc<Types>,
) -> (
    HashMap<ExprId, checker::TypedExpr>,
    HashMap<ExprId, checker::Callee>,
) {
    let resolved = integration_resolved(view, cross_context, suite_fns);

    let unit_span = case.span;
    let synthetic_return = TypeRef::Effect(
        Box::new(TypeRef::Result(
            Box::new(TypeRef::Unit(unit_span)),
            Box::new(TypeRef::ValidationError(unit_span)),
            unit_span,
        )),
        unit_span,
    );
    let return_ty = checker::resolve_type_ref(&synthetic_return, &resolved.types, tys).unwrap();
    let mut expr_types: HashMap<ExprId, checker::TypedExpr> = HashMap::new();
    let mut callees: HashMap<ExprId, checker::Callee> = HashMap::new();
    // Test bodies record no hints (out of v0.27 scope) — a throwaway sink.
    let mut no_hints = HintSink::new();
    let mut no_locals = LocalsSink::new();
    // Test bodies record no capability requirements either — muted sink.
    let mut no_requirements = RequirementSink::new();
    let _ = checker::check_body(
        &resolved,
        &case.body,
        return_ty,
        case.span,
        HashMap::new(),
        checker::CapabilityCtx {
            expect_is_bindings: true,
            // #3147: a case may `D1.peek` its participants' databases.
            peek_env: Some(Arc::new(peek_env(
                participants,
                unit_tables,
                &resolved,
                tys,
            ))),
            ..Default::default()
        },
        // Slice B: a `system` case addresses the target's own service (`api.POST`)
        // and names a principal (`by User(...)`), so the checker needs the
        // target's services and actors — the same resolution the unit tier does.
        target_test_services(
            participants.first().map(String::as_str),
            unit_tables,
            &cross_context.consumed_contexts,
        ),
        target_test_actors(participants.first().and_then(|t| unit_tables.get(t))),
        None,
        checker::CheckSinks {
            tys,
            expr_types: &mut expr_types,
            errors,
            refs,
            hints: &mut no_hints,
            locals: &mut no_locals,
            requirements: &mut no_requirements,
            callees: &mut callees,
        },
    );
    (expr_types, callees)
}

/// #3147: each participant's capabilities, for `D1.peek` to name.
fn peek_env(
    participants: &[String],
    unit_tables: &HashMap<String, UnitTable>,
    resolved: &ResolvedCommons,
    tys: &Arc<Types>,
) -> checker::peek::PeekEnv {
    let mut env = checker::peek::PeekEnv::default();
    for p in participants {
        let Some(table) = unit_tables.get(p) else {
            continue;
        };
        let caps = table
            .capabilities
            .iter()
            .map(|(name, decl)| {
                let ops = decl
                    .ops
                    .iter()
                    .map(|op| build_capability_op_info(op, &resolved.types, tys))
                    .collect();
                let info = checker::CapabilityInfo {
                    name: name.clone(),
                    ops,
                    derived_from: crate::context_checks::derived_from(
                        decl,
                        &resolved.cross_context.flattened_caps,
                    ),
                    tcp_mode: crate::tcp_options::instance_mode(table.derived.get(name)),
                };
                let binding = table.derived.get(name).map(|d| d.binding.clone());
                (name.clone(), checker::peek::PeekCap { info, binding })
            })
            .collect();
        env.participants.insert(p.clone(), caps);
        env.types.insert(p.clone(), table.types.clone());
        if let Some(locks) = &table.agent_locks {
            env.locks.insert(p.clone(), locks.clone());
        }
        env.agents.insert(
            p.clone(),
            table
                .agents
                .iter()
                .map(|(name, decl)| (name.clone(), decl.clone()))
                .collect(),
        );
    }
    env
}

/// The harness-root [`ResolvedCommons`] a `system` case (or a suite helper) is
/// checked in: names from the harness view (#1814: closed over reached types),
/// plus the declaring suite's helper `fn`s (#2834).
pub fn integration_resolved(
    view: &SuiteView,
    cross_context: &resolver::CrossContextInfo,
    suite_fns: SuiteItems<'_>,
) -> ResolvedCommons {
    let SuiteView {
        types,
        fns,
        methods,
        ..
    } = view.clone();

    let synthetic_commons = Commons {
        test_only: false,
        name: QualifiedName {
            parts: vec![Ident {
                name: "integration".to_string(),
                span: Span::default(),
            }],
            span: Span::default(),
        },
        items: Vec::new(),
        uses: Vec::new(),
        consumes: Vec::new(),
        documentation: None,
        form: CommonsForm::Brace,
        span: Span::default(),
        trivia: Trivia::default(),
        trailing_comments: Vec::new(),
    };
    // `synthetic_commons` declares nothing of its own (`items: Vec::new()`
    // above) — every entry in `types`/`fns`/`methods` was merged in from a
    // `uses`/participant unit, so an empty local table (no local types, no
    // local events) is the correct answer here, not a stand-in for one.
    let no_local_types = HashMap::new();
    let no_local_events = HashMap::new();
    let mut resolved = ResolvedCommons::new(
        Arc::new(synthetic_commons),
        types,
        &no_local_types,
        fns,
        methods,
        HashMap::new(),
        &no_local_events,
        cross_context.clone(),
        HashMap::new(),
        // Test-scaffold body, not a real context emission — never rebranded.
        false,
        HashSet::new(),
    )
    // #1883, slice 3: the assets the case may name and fetch.
    .with_assets(view.assets.clone())
    .with_embeds(view.embeds.clone())
    .with_consts(view.consts.clone());
    add_suite_fns(&mut resolved, suite_fns);
    resolved
}

/// #2834/#2841: what a suite declares for its bodies to use besides cases: its
/// helper `fn`s and its `fixture` files.
#[derive(Clone, Copy)]
pub struct SuiteItems<'a> {
    pub fns: &'a [FnDecl],
    pub fixtures: &'a [FixtureDecl],
    /// #3066: the suite's own `type` and `const` declarations.
    pub types: &'a [TypeDecl],
    pub consts: &'a [ConstDecl],
}

impl<'a> SuiteItems<'a> {
    pub const NONE: SuiteItems<'static> = SuiteItems {
        fns: &[],
        fixtures: &[],
        types: &[],
        consts: &[],
    };

    pub fn of(suite: &'a SuiteDecl) -> Self {
        SuiteItems {
            fns: &suite.fns,
            fixtures: &suite.fixtures,
            types: &suite.types,
            consts: &suite.consts,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fns.is_empty()
            && self.fixtures.is_empty()
            && self.types.is_empty()
            && self.consts.is_empty()
    }
}

/// #2841: a fixture, as the `String` constant the checker already knows an
/// `embed` to be (the view's `embeds` map, read at an identifier).
fn fixture_as_embed(f: &FixtureDecl) -> EmbedDecl {
    EmbedDecl {
        name: f.name.clone(),
        path: f.path.clone(),
        path_span: f.path_span,
        template: None,
        documentation: f.documentation.clone(),
        private: None,
        span: f.span,
        trivia: f.trivia.clone(),
    }
}

/// #2834: add a suite's helper `fn`s to the view its bodies are checked in. The
/// helpers are the suite's alone: the unit's own table, and with it everything
/// the deployable emits, never sees them.
pub fn add_suite_fns(resolved: &mut ResolvedCommons, items: SuiteItems<'_>) {
    // #3066: the suite's own types and constants join its view the same way.
    for t in items.types {
        // #3536: a suite type wins over a standard-library type the target's
        // braces leave out, which is not in scope under its own name.
        if resolved.unselected_types.remove(&t.name.name) {
            resolved
                .types
                .insert(t.name.name.clone(), Arc::new(t.clone()));
        } else {
            resolved
                .types
                .entry(t.name.name.clone())
                .or_insert_with(|| Arc::new(t.clone()));
        }
        resolved.local_type_names.insert(t.name.name.clone());
    }
    for c in items.consts {
        resolved
            .consts
            .entry(c.name.name.clone())
            .or_insert_with(|| c.clone());
    }
    for f in items.fixtures {
        resolved
            .embeds
            .entry(f.name.name.clone())
            .or_insert_with(|| fixture_as_embed(f));
    }
    for f in items.fns {
        if let FnName::Free(name) = &f.name {
            resolved
                .fns
                .entry(name.name.clone())
                .or_insert_with(|| Arc::new(f.clone()));
        }
    }
}

/// #2834: the index namespace a suite with helpers records under: its target
/// (or, for a `system` suite, its harness) and the file it is declared in.
pub fn suite_helper_namespace(target: &str, file: &std::path::Path) -> String {
    format!("{target}#helpers:{}", file.display())
}

/// #2841: the fixture-name rules and the unused warning for `suite`, against
/// the case scope `resolved` (the view *before* the suite's own items join it).
pub fn check_suite_fixtures_in(
    suite: &SuiteDecl,
    resolved: &ResolvedCommons,
    target: Option<&UnitTable>,
    errors: &mut Vec<CompileError>,
) {
    if suite.fixtures.is_empty() {
        return;
    }
    let taken = bound_value_names(resolved, target);
    crate::fixtures::check_suite_fixtures(suite, &taken, errors);
}

/// #2834: the typed-commons counterpart of [`add_suite_fns`], for lowering.
pub fn add_suite_fns_to_typed(typed: &mut checker::TypedCommons, suite_fns: &[FnDecl]) {
    for f in suite_fns {
        if let FnName::Free(name) = &f.name {
            typed
                .fns
                .entry(name.name.clone())
                .or_insert_with(|| Arc::new(f.clone()));
        }
    }
}

/// #2834: the value names `resolved` already binds in a case body's scope, so a
/// helper may not shadow one (`bynk.suite.fn_name_clash`).
fn bound_value_names(resolved: &ResolvedCommons, target: Option<&UnitTable>) -> HashSet<String> {
    let mut names: HashSet<String> = HashSet::new();
    names.extend(resolved.fns.keys().cloned());
    // #3536: a type the target's braces leave out is not a name in scope.
    names.extend(
        resolved
            .types
            .keys()
            .filter(|n| !resolved.unselected_types.contains(*n))
            .cloned(),
    );
    names.extend(resolved.consts.keys().cloned());
    names.extend(resolved.embeds.keys().cloned());
    names.extend(resolved.assets.keys().cloned());
    // The runner declares these itself, ahead of the helpers.
    names.insert("deps".to_string());
    if let Some(t) = target {
        names.extend(t.services.keys().cloned());
        names.extend(t.agents.keys().cloned());
    }
    names
}

/// #3066: the `type` and `const` declarations of a suite, checked against the
/// case scope `resolved` (the view *before* they join it). A name already bound
/// in that scope (a target or used-commons declaration, a sum variant), or
/// repeated within the suite, is refused rather than shadowed; the rest join
/// `resolved` and are checked as a unit's own are. Returns the initialisers'
/// `expr_types` and `Callee` classification for the emit path, which re-checks
/// with throwaway sinks.
#[allow(clippy::too_many_arguments)]
pub fn check_suite_decls(
    types: &[TypeDecl],
    consts: &[ConstDecl],
    resolved: &mut ResolvedCommons,
    target: Option<&UnitTable>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    locals: &mut LocalsSink,
    tys: &Arc<Types>,
) -> (
    HashMap<ExprId, checker::TypedExpr>,
    HashMap<ExprId, checker::Callee>,
) {
    if types.is_empty() && consts.is_empty() {
        return Default::default();
    }
    let mut taken = bound_value_names(resolved, target);
    for t in resolved.types.values() {
        if let TypeBody::Sum(s) = &t.body
            && !resolved.unselected_types.contains(&t.name.name)
        {
            taken.extend(s.variants.iter().map(|v| v.name.name.clone()));
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut ok_types: Vec<TypeDecl> = Vec::new();
    let mut ok_consts: Vec<ConstDecl> = Vec::new();
    let mut verdict = |name: &Ident,
                       kind: &str,
                       dup: &'static str,
                       clash: &'static str,
                       errors: &mut Vec<CompileError>|
     -> bool {
        if !seen.insert(name.name.clone()) {
            errors.push(CompileError::new(
                dup,
                name.span,
                format!("this suite declares `{}` twice", name.name),
            ));
            return false;
        }
        if taken.contains(&name.name) || name.name.starts_with("__") {
            errors.push(
                CompileError::new(
                    clash,
                    name.span,
                    format!(
                        "the suite {kind} `{}` has the name of a declaration already in scope in its cases",
                        name.name
                    ),
                )
                .with_note("rename it; a suite `type` or `const` does not shadow the target's or an imported name"),
            );
            return false;
        }
        true
    };
    for t in types {
        if !t.type_params.is_empty() {
            errors.push(
                CompileError::new(
                    "bynk.suite.type_generic",
                    t.name.span,
                    format!("the suite type `{}` is generic", t.name.name),
                )
                .with_note("a suite type is a plain, non-generic shape; declare a generic type in the target or a `commons`"),
            );
            continue;
        }
        if verdict(
            &t.name,
            "type",
            "bynk.suite.duplicate_type",
            "bynk.suite.type_name_clash",
            errors,
        ) {
            ok_types.push(t.clone());
        }
    }
    for c in consts {
        if verdict(
            &c.name,
            "const",
            "bynk.suite.duplicate_const",
            "bynk.suite.const_name_clash",
            errors,
        ) {
            ok_consts.push(c.clone());
        }
    }
    // The variants of the suite's own sum types are values in its cases too: they
    // may not clash with anything in scope, with each other, or with a suite
    // `type` or `const`.
    let item_names: HashSet<&str> = ok_types
        .iter()
        .map(|t| t.name.name.as_str())
        .chain(ok_consts.iter().map(|c| c.name.name.as_str()))
        .collect();
    let mut variant_seen: HashSet<&str> = HashSet::new();
    for t in &ok_types {
        let TypeBody::Sum(sum) = &t.body else {
            continue;
        };
        for v in &sum.variants {
            let name = v.name.name.as_str();
            if taken.contains(name) || item_names.contains(name) || !variant_seen.insert(name) {
                errors.push(
                    CompileError::new(
                        "bynk.suite.type_name_clash",
                        v.name.span,
                        format!(
                            "the variant `{name}` of the suite type `{}` has the name of another value in scope in the suite's cases",
                            t.name.name
                        ),
                    )
                    .with_note("rename the variant; a bare variant name would read as either value"),
                );
            }
        }
    }
    add_suite_fns(
        resolved,
        SuiteItems {
            fns: &[],
            fixtures: &[],
            types: &ok_types,
            consts: &ok_consts,
        },
    );
    // Name resolution over the declarations alone (a field of an unknown type,
    // a constant naming an unknown name), as a unit's own are resolved. Checking
    // goes no further on a failure: the checker assumes names resolve.
    let probe_items: Vec<CommonsItem> = ok_types
        .iter()
        .cloned()
        .map(CommonsItem::Type)
        .chain(ok_consts.iter().cloned().map(CommonsItem::Const))
        .collect();
    let saved = std::mem::replace(&mut Arc::make_mut(&mut resolved.commons).items, probe_items);
    let resolution = resolver::resolve_file_record(resolved, refs);
    Arc::make_mut(&mut resolved.commons).items = saved;
    if let Err(errs) = resolution {
        errors.extend(errs);
        return Default::default();
    }
    checker::check_suite_decls(&ok_types, &ok_consts, resolved, tys, errors, refs, locals)
}

/// #2834/#3983: a `system`-tier or multi-participant suite's helpers, checked in the harness view:
/// no capability for a `given` to name.
fn check_harness_suite_fns(
    d: &bynk_syntax::ast::SuiteDecl,
    helper_view: &mut ResolvedCommons,
    participants: &[String],
    unit_tables: &HashMap<String, UnitTable>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    tys: &Arc<Types>,
) {
    check_suite_fns(
        &d.fns,
        helper_view,
        participants.first().and_then(|p| unit_tables.get(p)),
        None,
        errors,
        refs,
        &mut LocalsSink::new(),
        tys,
    );
}

/// #2834/#3983: a unit suite's helpers, checked in the target's view. A `system` suite's cases
/// name no capability, so its helpers cannot declare `given`.
#[allow(clippy::too_many_arguments)]
fn unit_fns(
    test_decl: &bynk_syntax::ast::SuiteDecl,
    mut helper_view: ResolvedCommons,
    target_name: &str,
    unit_tables: &HashMap<String, UnitTable>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    locals: &mut LocalsSink,
    tys: &Arc<Types>,
) {
    let caps = (test_decl.tier != Some(bynk_syntax::ast::TestTier::System))
        .then(|| target_capability_map(target_name, unit_tables, &helper_view, tys));
    check_suite_fns(
        &test_decl.fns,
        &mut helper_view,
        unit_tables.get(target_name),
        caps.as_ref(),
        errors,
        refs,
        locals,
        tys,
    );
}

/// #2834: check a suite's helper `fn`s. Each must be a free, pure function
/// whose name no value in the case scope already uses and no sibling repeats;
/// the helpers are then added to `resolved` (the suite's view) and their
/// bodies checked in it. Returns the bodies' `expr_types` and
/// `Callee` classification for the emit path, which re-checks with throwaway
/// sinks.
#[allow(clippy::too_many_arguments)]
pub fn check_suite_fns(
    suite_fns: &[FnDecl],
    resolved: &mut ResolvedCommons,
    target: Option<&UnitTable>,
    // #3983: the target's capabilities, which a helper's `given` names.
    caps: Option<&HashMap<String, checker::CapabilityInfo>>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    locals: &mut LocalsSink,
    tys: &Arc<Types>,
) -> (
    HashMap<ExprId, checker::TypedExpr>,
    HashMap<ExprId, checker::Callee>,
) {
    let mut expr_types = HashMap::new();
    let mut callees = HashMap::new();
    if suite_fns.is_empty() {
        return (expr_types, callees);
    }
    let taken = bound_value_names(resolved, target);
    add_suite_fns(
        resolved,
        SuiteItems {
            fns: suite_fns,
            fixtures: &[],
            types: &[],
            consts: &[],
        },
    );
    let resolved = &*resolved;
    let mut seen: HashSet<&str> = HashSet::new();
    for f in suite_fns {
        let FnName::Free(name) = &f.name else {
            errors.push(
                CompileError::new(
                    "bynk.suite.fn_method",
                    f.span,
                    format!(
                        "a suite helper must be a free function, but `{}` is a method",
                        f.name.display()
                    ),
                )
                .with_note("declare the method in the target or a `commons`; a suite `fn` is a plain helper its cases call by name"),
            );
            continue;
        };
        if !seen.insert(name.name.as_str()) {
            errors.push(CompileError::new(
                "bynk.suite.duplicate_fn",
                name.span,
                format!("this suite declares the helper `{}` twice", name.name),
            ));
            continue;
        }
        if taken.contains(&name.name) || name.name.starts_with("__") {
            errors.push(
                CompileError::new(
                    "bynk.suite.fn_name_clash",
                    name.span,
                    format!(
                        "the suite helper `{}` has the name of a declaration already in scope in its cases",
                        name.name
                    ),
                )
                .with_note("rename the helper; a suite `fn` does not shadow the target's or an imported name"),
            );
            continue;
        }
        if f.given.is_empty() && matches!(f.return_type, TypeRef::Effect(..)) {
            errors.push(
                CompileError::new(
                    "bynk.suite.fn_effectful",
                    f.return_type.span(),
                    format!("the suite helper `{}` returns an `Effect`", name.name),
                )
                .with_note("an effectful suite helper declares the capabilities it uses, `fn seed() -> Effect[()] given Stock { … }`; otherwise build the value in the helper and run the effect in the `case`"),
            );
            continue;
        }
        refs.set_owner(f.name.display());
        checker::check_suite_fn(
            f,
            caps,
            resolved,
            &mut expr_types,
            &mut callees,
            errors,
            refs,
            &mut HintSink::new(),
            locals,
            &mut RequirementSink::new(),
            tys,
        );
        refs.clear_owner();
    }
    (expr_types, callees)
}

/// Review of #1814: `bynk.uses.name_conflict` for a reached name a suite's
/// view binds to another declaration, at `span`. `names` says what the view
/// binds the name to. The same diagnostic a unit's closure gives (#1807).
fn view_conflict_error(
    c: &crate::project_model::ViewConflict,
    span: Span,
    names: &str,
) -> CompileError {
    CompileError::new(
        "bynk.uses.name_conflict",
        span,
        format!(
            "`{via}` brings in declarations that use type `{t}` from `{owner}`, but `{t}` in \
             this suite names {names}",
            via = c.via,
            t = c.name,
            owner = c.owner,
        ),
    )
    .with_note(
        "rename one of the two types; the imported declarations cannot be checked against a \
         different type of the same name",
    )
}

fn first_test_target_span(indices: &[usize], parsed: &[ParsedFile]) -> Span {
    indices
        .first()
        .and_then(|&i| parsed[i].test().map(|t| t.target.span))
        .unwrap_or_default()
}

/// #3945: each explicit type argument of a `stub` names a type in scope of its clause.
fn stub_type_arg_errors(
    clause: &StubClause,
    resolved: &ResolvedCommons,
    tys: &Arc<Types>,
    errors: &mut Vec<CompileError>,
) {
    for t in &clause.type_args {
        if checker::resolve_type_ref(t, &resolved.types, tys).is_none() {
            errors.push(CompileError::new(
                "bynk.resolve.unknown_type",
                t.span(),
                format!(
                    "unknown type `{}` in the type arguments of a `stub`",
                    ts_type_ref_display(t)
                ),
            ));
        }
    }
}

/// Type-check test/property bodies for a target and validate `stub` RHS
/// value types (v0.118). Bodies use the target's privileged view; a `stub`
/// value whose type disagrees with the overridden op's return is
/// `bynk.stub.rhs_type`.
#[allow(clippy::too_many_arguments)]
fn check_test_bodies(
    target_name: &str,
    target_kind: UnitKind,
    indices: &[usize],
    parsed: &[ParsedFile],
    stubs: &HashMap<String, ResolvedStub>,
    unit_tables: &HashMap<String, UnitTable>,
    exports_visibility: &HashMap<String, HashMap<String, Visibility>>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
    unit_uses: &HashMap<String, Vec<String>>,
    refs: &mut RefSink,
    locals: &mut LocalsSink,
    tys: &Arc<Types>,
    d1_sql: Option<&crate::d1_sql::D1Sql>,
) -> Vec<CompileError> {
    let mut errors = Vec::new();

    // The target's privileged view, built once for the `stub` check and the
    // #1814 naming gate and conflict report below.
    let privileged = build_privileged_resolved(
        target_name,
        unit_tables,
        unit_uses,
        unit_consumes,
        unit_consumes_aliases,
    );

    // v0.118: validate each `stub` RHS value's type against the overridden
    // op's declared return type, in the target's privileged view. A best-effort
    // check: the value expression is type-checked as if it were the op body's
    // tail; any resulting error surfaces as `bynk.stub.rhs_type`.
    if !stubs.is_empty()
        && let Some((resolved, _)) = &privileged
    {
        for rp in stubs.values() {
            refs.enter_file(&rp.identity_path, target_name, false);
            for (clause_idx, clause) in rp.clauses.iter().enumerate() {
                let Some(op) = rp.op_for_clause(clause_idx) else {
                    continue;
                };
                let op = &op;
                let clause_view = stub_clause_view(
                    rp,
                    clause_idx,
                    (target_name, parsed, indices),
                    (unit_tables, unit_uses, unit_consumes, unit_consumes_aliases),
                );
                let resolved = clause_view.as_ref().unwrap_or(resolved);
                stub_type_arg_errors(clause, resolved, tys, &mut errors);
                let check_value = |e: &Expr, errors: &mut Vec<CompileError>| {
                    let errs = stub_value_errors(e, op, resolved, tys);
                    if errs.is_empty() {
                        return;
                    }
                    let unresolved = stub_name_errors(&errs);
                    if !unresolved.is_empty() {
                        errors.extend(unresolved);
                    } else {
                        // #5062: the throwaway check found the real cause (a missing record
                        // field, a mistyped one); say so rather than only the mismatch.
                        let mut message = format!(
                            "the value provided for `{}.{}` does not match the operation's declared return type `{}`",
                            rp.cap,
                            op.name.name,
                            ts_type_ref_display(&op.return_type),
                        );
                        // Only the first cause is named, and not the checker's own tail
                        // mismatch (`bynk.types.return_mismatch`): that is worded for a handler
                        // body and would restate the mismatch this message already gives.
                        if let Some(cause) = errs
                            .iter()
                            .find(|e| e.category != "bynk.types.return_mismatch")
                        {
                            message.push_str(&format!(": {}", cause.message));
                        }
                        errors.push(CompileError::new("bynk.stub.rhs_type", e.span, message));
                    }
                };
                match &clause.rhs {
                    StubRhs::Returns(e) => check_value(e, &mut errors),
                    StubRhs::ReturnsEach(outcomes, _) => {
                        for o in outcomes {
                            if let SeqOutcome::Value(e) = o {
                                check_value(e, &mut errors);
                            }
                        }
                    }
                    _ => errors.extend(rhs_word_errors(clause, rp, op, resolved, tys)),
                }
                // #2683: `after <d>` is a Duration.
                if let Some(after) = &clause.after
                    && !stub_after_typechecks(after, resolved, tys)
                {
                    errors.push(CompileError::new(
                        "bynk.stub.after_type",
                        after.span,
                        format!(
                            "`after` in a `stub` for `{}.{}` takes a `Duration`, such as `3.seconds`",
                            rp.cap, op.name.name
                        ),
                    ));
                }
            }
        }
    }

    // #1737: which target services reach another context, for the tier gate
    // in the loop below. Computed once per target.
    let crossing = CrossingServices::of(
        target_name,
        unit_tables,
        unit_consumes,
        unit_consumes_aliases,
    );

    // #1814: the types the target's privileged view reaches but does not
    // name. A case resolves them; no suite may write one.
    // #1927: the imported types the target hides behind its own values,
    // with the target's types to find a shadowed sum's variants.
    let target_shadowed = privileged
        .as_ref()
        .map(|(r, _)| (r.shadowed_imports.clone(), r.types.clone()))
        .unwrap_or_default();
    let reach = privileged.map(|(_, r)| r).unwrap_or_default();
    let hidden = reach.hidden;

    // Review of #1814: a reached name the view binds to a consumed context's
    // unexported type. The target's own table holds only that context's
    // exports, so its closure resolved the name to the reached commons type
    // and reported nothing; every other conflict here is the target's own,
    // which its closure already reported as `bynk.uses.name_conflict`.
    for c in &reach.conflicts {
        let Some(bound) = &c.bound else {
            continue;
        };
        let consumed = unit_consumes
            .get(target_name)
            .is_some_and(|cs| cs.contains(bound));
        let exported = exports_visibility
            .get(bound)
            .is_some_and(|e| e.contains_key(&c.name));
        if consumed && !exported {
            errors.push(view_conflict_error(
                c,
                first_test_target_span(indices, parsed),
                &format!("`{bound}`'s unexported type"),
            ));
        }
    }

    // Type-check test case bodies — they live in the target's privileged
    // view, with `stub` overriding individual capability seams.
    for &i in indices {
        let Some(test_decl) = parsed[i].test() else {
            continue;
        };
        let unit_uses = &suite_view_uses(unit_uses, parsed, i);
        let maps = (unit_tables, unit_uses, unit_consumes, unit_consumes_aliases);
        let suite_from = errors.len();
        errors.extend(suite_naming_errors(
            test_decl,
            &parsed[i],
            target_name,
            maps,
            (&hidden, &target_shadowed),
        ));
        // v0.25: test-case edges record in the test file, resolving bare
        // names through the *target* unit's namespace.
        // #2834: a suite with helpers is its own namespace for the index, so
        // its helpers are definitions of its own — two suites of one target
        // may each declare a `gh`. Its bare names resolve as the target's do.
        let namespace = if SuiteItems::of(test_decl).is_empty() {
            target_name.to_string()
        } else {
            let ns = suite_helper_namespace(target_name, &parsed[i].identity_path());
            let mut resolution = vec![target_name.to_string()];
            resolution.extend(unit_uses.get(target_name).into_iter().flatten().cloned());
            resolution.extend(
                unit_consumes
                    .get(target_name)
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            refs.declare_namespace(&ns, resolution);
            ns
        };
        refs.enter_file(
            &parsed[i].identity_path(),
            &namespace,
            parsed[i].is_synthetic(),
        );
        // #2517: and so do the case and property locals.
        locals.enter_file(&parsed[i].identity_path(), parsed[i].is_synthetic());
        if !SuiteItems::of(test_decl).is_empty()
            && let Some((mut helper_view, _)) = build_privileged_resolved(
                target_name,
                unit_tables,
                unit_uses,
                unit_consumes,
                unit_consumes_aliases,
            )
        {
            register_call_record_types(&mut helper_view, target_name, unit_tables);
            check_suite_fixtures_in(
                test_decl,
                &helper_view,
                unit_tables.get(target_name),
                &mut errors,
            );
            add_suite_fns(
                &mut helper_view,
                SuiteItems {
                    fns: &[],
                    fixtures: &test_decl.fixtures,
                    types: &[],
                    consts: &[],
                },
            );
            check_suite_decls(
                &test_decl.types,
                &test_decl.consts,
                &mut helper_view,
                unit_tables.get(target_name),
                &mut errors,
                refs,
                locals,
                tys,
            );
            unit_fns(
                test_decl,
                helper_view,
                target_name,
                unit_tables,
                &mut errors,
                refs,
                locals,
                tys,
            );
        }
        for case in &test_decl.cases {
            let case_callees = check_test_case_body(
                target_name,
                target_kind,
                SuiteItems::of(test_decl),
                case,
                unit_tables,
                unit_uses,
                unit_consumes,
                unit_consumes_aliases,
                &mut errors,
                refs,
                locals,
                tys,
            );
            check_d1_sql_sites(
                d1_sql,
                target_name,
                unit_tables,
                &case_callees,
                parsed[i].source(),
                &mut errors,
            );
            crate::seed_use::check_seed_after_use(&case.body, parsed[i].source(), &mut errors);
            let tier = case_effective_tier(case, test_decl);
            check_extra_headers_tier(case, tier, &case_callees, &mut errors);
            check_extra_headers_let(case, &case_callees, &mut errors);
            check_ws_refusal_tier(case, tier, &case_callees, &mut errors);
            check_faults_tier(case, tier, &mut errors);
            check_snapshot_placement(
                case,
                tier == bynk_syntax::ast::TestTier::System,
                &mut errors,
            );
            check_bad_signature_tier(case, tier, &mut errors);
            check_wire_tier(case, tier, &mut errors);
            if tier != bynk_syntax::ast::TestTier::System {
                crossing.check_case_stubbed(stubs, target_name, case, tier, &mut errors);
            }
        }
        // v0.114: generative `property` blocks — check their `for all` bindings,
        // `where` filter, and predicate body (testing track slice 2).
        // v0.118: a `property` never carries a tier — `as <tier>` is a
        // `case`-only affordance, and the grammar has no property-tier
        // production (`PropertyDecl` has no tier field), so there is nothing to
        // check here (#1662 removed an unreachable guard for it).
        for prop in &test_decl.properties {
            check_property_body(
                target_name,
                target_kind,
                SuiteItems::of(test_decl),
                prop,
                unit_tables,
                unit_uses,
                unit_consumes,
                unit_consumes_aliases,
                &mut errors,
                refs,
                locals,
                tys,
                d1_sql,
                parsed[i].source(),
            );
            crossing.check_property_stubbed(stubs, target_name, prop, &mut errors);
            check_advance_in_property(prop, &mut errors);
            check_seed_in_property(prop, &mut errors);
            check_fire_in_property(prop, &mut errors);
            check_snapshot_in_property(prop, &mut errors);
        }
        drop_consume_hint_for_unknown_variant(&mut errors, suite_from);
    }

    errors
}

/// #2850/#2907/#4348: the view a `stub` clause's value is checked in when it needs more than the
/// target's own: the declaring suite's fixtures, helpers, types and constants, and the test-only
/// commons that suite `uses`. `None` when the target's view will do.
fn stub_clause_view(
    rp: &ResolvedStub,
    clause_idx: usize,
    suites: (&str, &[ParsedFile], &[usize]),
    maps: ProjectMaps<'_>,
) -> Option<ResolvedCommons> {
    let (target_name, parsed, indices) = suites;
    let (unit_tables, unit_uses, unit_consumes, unit_consumes_aliases) = maps;
    let declaring = indices
        .iter()
        .copied()
        .find(|&i| parsed[i].identity_path() == rp.clause_paths[clause_idx]);
    let suite_uses = declaring.map_or_else(
        || unit_uses.clone(),
        |i| suite_view_uses(unit_uses, parsed, i),
    );
    if rp.clause_fixtures[clause_idx].is_empty()
        && rp.clause_fns[clause_idx].is_empty()
        && rp.clause_types[clause_idx].is_empty()
        && rp.clause_consts[clause_idx].is_empty()
        && suite_uses == *unit_uses
    {
        return None;
    }
    build_privileged_resolved(
        target_name,
        unit_tables,
        &suite_uses,
        unit_consumes,
        unit_consumes_aliases,
    )
    .map(|(mut view, _)| {
        add_suite_fns(
            &mut view,
            SuiteItems {
                fns: &rp.clause_fns[clause_idx],
                fixtures: &rp.clause_fixtures[clause_idx],
                types: &rp.clause_types[clause_idx],
                consts: &rp.clause_consts[clause_idx],
            },
        );
        view
    })
}

/// #4348: the `uses` map suite `i` is checked against: a test-only commons is in scope only
/// where that suite `uses` it.
fn suite_view_uses(
    unit_uses: &HashMap<String, Vec<String>>,
    parsed: &[ParsedFile],
    i: usize,
) -> HashMap<String, Vec<String>> {
    crate::project_model::unit_uses_with_suite_uses(unit_uses, parsed, &[i])
}

/// Every `expect … matches snapshot` in `block`, at any depth, in source order
/// (#2842).
pub fn snapshot_expects(block: &Block) -> Vec<&bynk_syntax::ast::ExpectStmt> {
    blocks_deep(block)
        .into_iter()
        .flat_map(flat_statements)
        .filter_map(|s| match s {
            Statement::Expect(e) if e.snapshot.is_some() => Some(e),
            _ => None,
        })
        .collect()
}

/// #2842: where a snapshot may be taken. A snapshot is a stored file per unit
/// suite file, compared in the unit harness, so a `system`-tier case or an
/// integration/system suite has none (`bynk.test.snapshot_needs_unit_suite`);
/// within a case its names are unique (`bynk.test.snapshot_duplicate_name`).
fn check_snapshot_placement(case: &Case, no_store: bool, errors: &mut Vec<CompileError>) {
    let mut seen: HashSet<&str> = HashSet::new();
    for e in snapshot_expects(&case.body) {
        let clause = e.snapshot.as_ref().expect("snapshot_expects filters");
        if no_store {
            errors.push(
                CompileError::new(
                    "bynk.test.snapshot_needs_unit_suite",
                    clause.span,
                    "a snapshot is not available in a `system`-tier case or an integration or system suite",
                )
                .with_note(
                    "snapshots are stored per unit suite file; take the snapshot in a unit-tier `case` of a suite that targets a unit",
                ),
            );
        } else if !seen.insert(clause.name.as_str()) {
            errors.push(
                CompileError::new(
                    "bynk.test.snapshot_duplicate_name",
                    clause.name_span,
                    format!(
                        "case `\"{}\"` already has a snapshot named `\"{}\"`",
                        case.name, clause.name
                    ),
                )
                .with_note("a snapshot is keyed by its case and name, so give each `matches snapshot` in a case its own name"),
            );
        }
    }
}

/// #2842: a `property` runs its body once per generated input, so a snapshot
/// there would be keyed by a case that has no single value.
fn check_snapshot_in_property(
    prop: &bynk_syntax::ast::PropertyDecl,
    errors: &mut Vec<CompileError>,
) {
    for e in snapshot_expects(&prop.forall.body) {
        let clause = e.snapshot.as_ref().expect("snapshot_expects filters");
        errors.push(
            CompileError::new(
                "bynk.test.snapshot_in_property",
                clause.span,
                "a snapshot can only be taken in a `case`, not in a `property`",
            )
            .with_note("a property runs its body for many generated inputs; snapshot a fixed value in a `case`"),
        );
    }
}

/// #2137: `advance Clock by …` moves a `case`'s harness clock. A `property`
/// runs its body once per generated input with no clock of its own, so an
/// `advance` there is `bynk.test.advance_outside_case`, as it is anywhere else
/// outside a `case` body.
fn check_advance_in_property(
    prop: &bynk_syntax::ast::PropertyDecl,
    errors: &mut Vec<CompileError>,
) {
    let spans = statement_spans_in_property(prop, &|s| match s {
        Statement::Advance(a) => Some(a.keyword.merge(a.cap.span)),
        _ => None,
    });
    for span in spans {
        errors.push(
            CompileError::new(
                "bynk.test.advance_outside_case",
                span,
                format!(
                    "`advance` is only valid inside a `case` body, but this is in property `\"{}\"`",
                    prop.name
                ),
            )
            .with_note(
                "a property runs its body once per generated input, with no clock of its own; move the time-dependent check into a `case`",
            ),
        );
    }
}

/// #5157: `seed <instance> raw …` writes an agent instance's stored record for one `case`. A
/// `property` runs its body once per generated input, so a seed there would be written again for
/// each, and is `bynk.test.seed_outside_case`, as it is anywhere else outside a `case` body.
fn check_seed_in_property(prop: &bynk_syntax::ast::PropertyDecl, errors: &mut Vec<CompileError>) {
    let spans = statement_spans_in_property(prop, &|s| match s {
        Statement::Seed(seed) => Some(seed.keyword),
        _ => None,
    });
    for span in spans {
        errors.push(
            CompileError::new(
                "bynk.test.seed_outside_case",
                span,
                format!(
                    "`seed` is only valid inside a `case` body, but this is in property `\"{}\"`",
                    prop.name
                ),
            )
            .with_note(
                "a property runs its body once per generated input, against agent state that is reset for each; seed the record in a `case`",
            ),
        );
    }
}

/// #5733: a `property` runs its body once per generated input, with no clock and no schedule of its
/// own, so a `fire` there is `bynk.test.fire_outside_case`.
fn check_fire_in_property(prop: &bynk_syntax::ast::PropertyDecl, errors: &mut Vec<CompileError>) {
    let spans = statement_spans_in_property(prop, &|s| match s {
        Statement::Fire(f) => Some(f.keyword),
        _ => None,
    });
    for span in spans {
        errors.push(
            CompileError::new(
                "bynk.test.fire_outside_case",
                span,
                format!(
                    "`fire` is only valid inside a `case` body, but this is in property `\"{}\"`",
                    prop.name
                ),
            )
            .with_note(
                "a property runs its body once per generated input, against agent state that is reset for each; run the timer in a `case`",
            ),
        );
    }
}

/// The spans `pick` finds among the statements of a property's body, descending through every
/// nested block, `if` and `match` so each statement is seen once.
fn statement_spans_in_property(
    prop: &bynk_syntax::ast::PropertyDecl,
    pick: &dyn Fn(&Statement) -> Option<Span>,
) -> Vec<Span> {
    fn collect(b: &Block, pick: &dyn Fn(&Statement) -> Option<Span>, out: &mut Vec<Span>) {
        out.extend(b.statements.iter().filter_map(pick));
        let mut exprs = Vec::new();
        for s in &b.statements {
            bynk_syntax::ast::statement_exprs(s, &mut exprs);
        }
        exprs.push(&b.tail);
        for e in exprs {
            walk(e, pick, out);
        }
    }
    // Descend through every expression, entering a nested block through
    // `collect` so its statements are seen once.
    fn walk(e: &Expr, pick: &dyn Fn(&Statement) -> Option<Span>, out: &mut Vec<Span>) {
        match &e.kind {
            ExprKind::Block(inner) => collect(inner, pick, out),
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => {
                walk(cond, pick, out);
                collect(then_block, pick, out);
                collect(else_block, pick, out);
            }
            ExprKind::Match { discriminant, arms } => {
                walk(discriminant, pick, out);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        walk(g, pick, out);
                    }
                    match &arm.body {
                        bynk_syntax::ast::MatchBody::Block(b) => collect(b, pick, out),
                        bynk_syntax::ast::MatchBody::Expr(x) => walk(x, pick, out),
                    }
                }
            }
            _ => {
                for c in bynk_syntax::ast::expr_children(e) {
                    walk(c, pick, out);
                }
            }
        }
    }
    let mut spans = Vec::new();
    collect(&prop.forall.body, pick, &mut spans);
    spans
}

/// v0.118: wrap a single expression as a `{ tail: e }` block, so a `stub`
/// value can be type-checked or lowered in the same op-body position a provider
/// operation's tail occupies.
///
/// Dual-use (found during P5.4's move, not in the original slice plan):
/// `stub_value_typechecks` (in this module) uses it for the checking path;
/// `bynk-emit`'s `lower_stub_value_block` also calls it, qualified, to lower
/// a `stub` RHS value in the same op-body tail position. `pub` for that
/// second caller, same as every other dual-use function in this module.
pub fn value_block(e: &Expr) -> Block {
    Block {
        statements: Vec::new(),
        tail: Box::new(e.clone()),
        span: e.span,
        tail_leading_comments: Vec::new(),
        implicit_tail: false,
    }
}

/// #3983: a `stub … returns` value supplies a value and never runs logic, so it cannot call a
/// suite helper that declares `given`: such a helper runs effects with a case's capabilities.
fn stub_value_given_calls(e: &Expr, resolved: &ResolvedCommons, errors: &mut Vec<CompileError>) {
    if let ExprKind::Call { name, .. } = &e.kind
        && let Some(f) = resolved.fns.get(&name.name).filter(|f| !f.given.is_empty())
    {
        let list = f
            .given
            .iter()
            .map(|c| c.display_name())
            .collect::<Vec<_>>()
            .join(", ");
        errors.push(
            CompileError::new(
                "bynk.given.missing_for_call",
                name.span,
                format!(
                    "`{}` needs `given {list}`, which a `stub` value does not have",
                    name.name
                ),
            )
            .with_note("a `stub … returns` value supplies a value, never runs logic: call the helper in the `case` and stub the value it returns"),
        );
    }
    for child in bynk_syntax::ast::expr_children(e) {
        stub_value_given_calls(child, resolved, errors);
    }
}

/// #2907: a name a `stub` value cannot resolve is that, not a mismatch with
/// the operation's return type. #3344: nor is a variant name several sums
/// declare that the operation's type does not settle.
fn stub_name_errors(errs: &[CompileError]) -> Vec<CompileError> {
    errs.iter()
        .filter(|e| {
            matches!(
                e.category,
                "bynk.resolve.unknown_name"
                    | "bynk.resolve.unknown_function"
                    | "bynk.resolve.ambiguous_variant"
                    | "bynk.given.missing_for_call"
            )
        })
        .cloned()
        .collect()
}

/// v0.118: whether a `stub` value expression type-checks against the
/// overridden capability op's declared return type (best-effort — a throwaway
/// check against the target's privileged view). Any error drives
/// `bynk.stub.rhs_type`, but for an unresolved name (#2907).
fn stub_value_errors(
    e: &Expr,
    op: &CapabilityOp,
    resolved: &ResolvedCommons,
    tys: &Arc<Types>,
) -> Vec<CompileError> {
    let mut errs = value_errors(e, &op.return_type, &op.params, resolved, tys);
    stub_value_given_calls(e, resolved, &mut errs);
    errs
}

/// The errors of a `stub` right-hand side that is not a value: a `connects` script's, or the
/// outcome word of a consumed service's stub.
fn rhs_word_errors(
    clause: &StubClause,
    rp: &ResolvedStub,
    op: &CapabilityOp,
    resolved: &ResolvedCommons,
    tys: &Arc<Types>,
) -> Vec<CompileError> {
    match &clause.rhs {
        StubRhs::Connects(steps, _) => {
            crate::stub_connects::connects_errors(clause, steps, op, rp, resolved, tys)
        }
        _ => stub_outcome_word_errors(clause, rp),
    }
}

/// #5419: whether the value `e` type-checks as `ty` (a `connects` step's `String` or `Bytes`).
pub fn stub_value_typechecks(
    e: &Expr,
    ty: &TypeRef,
    resolved: &ResolvedCommons,
    tys: &Arc<Types>,
) -> bool {
    let effect = TypeRef::Effect(Box::new(ty.clone()), e.span);
    value_errors(e, &effect, &[], resolved, tys).is_empty()
}

/// #2683: whether a `stub … after <d>` duration is a `Duration`.
pub fn stub_after_typechecks(e: &Expr, resolved: &ResolvedCommons, tys: &Arc<Types>) -> bool {
    let duration = TypeRef::Effect(Box::new(TypeRef::Base(BaseType::Duration, e.span)), e.span);
    value_errors(e, &duration, &[], resolved, tys).is_empty()
}

fn value_errors(
    e: &Expr,
    return_type: &TypeRef,
    params: &[Param],
    resolved: &ResolvedCommons,
    tys: &Arc<Types>,
) -> Vec<CompileError> {
    let block = value_block(e);
    let mut expr_types: HashMap<ExprId, checker::TypedExpr> = HashMap::new();
    let mut callees: HashMap<ExprId, checker::Callee> = HashMap::new();
    let mut errs: Vec<CompileError> = Vec::new();
    checker::check_handler_body(
        resolved,
        checker::HandlerBodyCheck {
            test_values: true,
            ..checker::HandlerBodyCheck::new(&block, return_type, params, &[])
        },
        checker::CheckSinks {
            tys,
            expr_types: &mut expr_types,
            errors: &mut errs,
            refs: &mut RefSink::new(),
            hints: &mut HintSink::new(),
            locals: &mut LocalsSink::new(),
            requirements: &mut RequirementSink::new(),
            callees: &mut callees,
        },
    );
    errs
}

/// Slice C: whether a `case` body uses a `Wire(…)` raw argument anywhere. A
/// `Wire` is only meaningful at `system` (it hands pre-validation input to the
/// real boundary); used at any other tier it is `bynk.test.wire_needs_system`.
fn block_uses_wire(block: &Block) -> bool {
    // Ported onto `bynk_syntax::ast::expr_children` (P5.4) — `bynk-emit`'s
    // `crate::emitter::walk_exprs` this used before the move is emission-
    // private and unreachable from `bynk-check`. `expr_children` is the
    // exhaustive total child iterator the checker already walks the same way
    // (see `context_checks.rs`/`checker.rs`); this reimplements the original
    // statement-value + tail walk faithfully, not a rewrite of its behaviour.
    fn contains_wire(e: &Expr) -> bool {
        matches!(e.kind, ExprKind::Wire(_))
            || bynk_syntax::ast::expr_children(e)
                .into_iter()
                .any(contains_wire)
    }
    // #1851: every expression of a statement, a principal's identity
    // included, not a hand-picked value.
    let mut exprs = Vec::new();
    for s in &block.statements {
        bynk_syntax::ast::statement_exprs(s, &mut exprs);
    }
    exprs.into_iter().any(contains_wire) || contains_wire(&block.tail)
}

/// A cross-context service call: `(context, service)`.
type CrossCall = (String, String);

/// A same-context agent handler: `(agent, handler)`.
type AgentHandler = (String, String);

/// #3892: the consumed services a body stubs, as `(context, service)`: every
/// clause that applies to every run or its suite's, plus the case's own when
/// `case` names one.
fn stubbed_services(
    stubs: &HashMap<String, ResolvedStub>,
    case: Option<&str>,
) -> HashSet<CrossCall> {
    let mut out = HashSet::new();
    for rp in stubs.values() {
        let Some(ctx) = &rp.service_context else {
            continue;
        };
        for (clause, scope) in rp.clauses.iter().zip(&rp.clause_scopes) {
            let applies = match scope {
                StubScope::Case(name) => case == Some(name.as_str()),
                _ => true,
            };
            if applies {
                out.insert((ctx.clone(), clause.method.name.clone()));
            }
        }
    }
    out
}

/// What a body that reaches another context below `system` can do instead: `service` is the target
/// service it calls, when it calls one.
fn crossing_note(target_name: &str, service: Option<String>) -> String {
    let promote = match service {
        Some(s) => format!(
            "move it into a `system` suite (`suite {target_name} as system {{ … }}`), where the service is addressed by its context path (`{target_name}.{s}(…)`)"
        ),
        None => format!(
            "move it into a `system` suite (`suite {target_name} as system {{ … }}`) and drive it through one of `{target_name}`'s services (`{target_name}.<service>(…)`), which reaches the other context over the real wire"
        ),
    };
    format!(
        "below `system` a test runs in-process, with no other context stood up to call; stub the service (`stub <context>.<service>(…) returns …`) to substitute it, or {promote}"
    )
}

/// #1737: what in the target reaches another context, for the
/// `bynk.tier.cross_context_needs_system` gate: each service, and each agent
/// handler, that does, with the cross-context call it reaches.
///
/// Below `system` a case runs in-process: a consumed context is not stood up,
/// and `stub` doubles capabilities only, never a context's services. So a case
/// that reaches another context's service (directly, or through a target
/// service or agent handler that calls one) had no collaborator to call, and
/// crashed at runtime on an `undefined` surface. Crossing a context boundary is
/// the `system` tier's job; this finds the test bodies that try it below.
///
/// A cross-context call is recognised the way the resolver resolves one
/// (`CrossContextInfo::resolve_prefix`): a method call whose receiver chain is a
/// consumed context's alias or qualified name, naming a service that context
/// declares. A service or agent handler reaches another context if its own
/// body makes such a call, or dispatches to an agent handler that
/// (transitively) does. An agent call is recognised inline
/// (`Counter(k).bump(…)`) and through a `let`-bound instance
/// (`let c = Counter(k)` then `c.bump(…)`).
struct CrossingServices<'a> {
    /// service name → the cross-context call it reaches.
    services: HashMap<String, CrossCall>,
    /// agent handler → the cross-context call it reaches.
    agents: HashMap<AgentHandler, CrossCall>,
    /// The target's own table, for recognising agent calls in a test body.
    table: Option<&'a UnitTable>,
    /// The target's consumed contexts and aliases, for direct calls in a body.
    consumed: &'a [String],
    aliases: Option<&'a HashMap<String, String>>,
    unit_tables: &'a HashMap<String, UnitTable>,
    /// #3892: the consumed services the body under check stubs. A stub makes the
    /// call legal below `system`: the double answers, no context is reached.
    stubbed: HashSet<CrossCall>,
    /// The maps this was built from, to rebuild it per case's stubs.
    consumes: &'a HashMap<String, Vec<String>>,
    all_aliases: &'a HashMap<String, HashMap<String, String>>,
}

impl<'a> CrossingServices<'a> {
    fn of(
        target_name: &str,
        unit_tables: &'a HashMap<String, UnitTable>,
        unit_consumes: &'a HashMap<String, Vec<String>>,
        unit_consumes_aliases: &'a HashMap<String, HashMap<String, String>>,
    ) -> Self {
        Self::of_stubbed(
            target_name,
            unit_tables,
            unit_consumes,
            unit_consumes_aliases,
            HashSet::new(),
        )
    }

    /// [`Self::of`], with the consumed services a body stubs (#3892): they are
    /// no crossing, whatever reaches them.
    fn of_stubbed(
        target_name: &str,
        unit_tables: &'a HashMap<String, UnitTable>,
        unit_consumes: &'a HashMap<String, Vec<String>>,
        unit_consumes_aliases: &'a HashMap<String, HashMap<String, String>>,
        stubbed: HashSet<CrossCall>,
    ) -> Self {
        let mut this = CrossingServices {
            services: HashMap::new(),
            agents: HashMap::new(),
            table: unit_tables.get(target_name),
            consumed: unit_consumes
                .get(target_name)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            aliases: unit_consumes_aliases.get(target_name),
            unit_tables,
            consumes: unit_consumes,
            all_aliases: unit_consumes_aliases,
            stubbed,
        };
        let Some(table) = this.table else {
            return this;
        };
        if this.consumed.is_empty() {
            return this;
        }
        // Each agent handler's own cross-context call (if any) and the agent
        // handlers it dispatches to, then a fixpoint over the dispatch edges.
        let mut agent_edges: HashMap<AgentHandler, Vec<AgentHandler>> = HashMap::new();
        for (agent, decl) in &table.agents {
            for h in &decl.handlers {
                let Some(method) = &h.method_name else {
                    continue;
                };
                let key = (agent.clone(), method.name.clone());
                let (hit, edges) = this.scan(&h.body);
                if let Some(hit) = hit {
                    this.agents.insert(key.clone(), hit);
                }
                agent_edges.insert(key, edges);
            }
        }
        loop {
            let mut changed = false;
            for (key, edges) in &agent_edges {
                if this.agents.contains_key(key) {
                    continue;
                }
                if let Some(hit) = edges.iter().find_map(|e| this.agents.get(e).cloned()) {
                    this.agents.insert(key.clone(), hit);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for (name, decl) in &table.services {
            for h in &decl.handlers {
                let (hit, edges) = this.scan(&h.body);
                let reached =
                    hit.or_else(|| edges.iter().find_map(|e| this.agents.get(e).cloned()));
                if let Some(reached) = reached {
                    this.services.entry(name.clone()).or_insert(reached);
                }
            }
        }
        this
    }

    /// The consumed context `chain` names, by alias or qualified name.
    fn resolve(&self, chain: &str) -> Option<&String> {
        self.aliases
            .and_then(|a| a.get(chain))
            .or_else(|| self.consumed.iter().find(|c| *c == chain))
    }

    /// `e` as a cross-context service call.
    fn cross_call(&self, e: &Expr) -> Option<CrossCall> {
        let ExprKind::MethodCall {
            receiver, method, ..
        } = &e.kind
        else {
            return None;
        };
        let ctx = self.resolve(&receiver_chain(receiver)?)?;
        let callee = self.unit_tables.get(ctx)?;
        callee
            .services
            .contains_key(&method.name)
            .then(|| (ctx.clone(), method.name.clone()))
    }

    /// `e` as an agent handler call, inline (`Counter(k).bump(…)`) or through
    /// an instance `bound` by a `let` (`c.bump(…)`).
    fn dispatch(&self, e: &Expr, bound: &HashMap<String, String>) -> Option<AgentHandler> {
        let table = self.table?;
        let ExprKind::MethodCall {
            receiver, method, ..
        } = &e.kind
        else {
            return None;
        };
        let agent = match &receiver.kind {
            ExprKind::Call { name, .. } if table.agents.contains_key(&name.name) => {
                name.name.clone()
            }
            ExprKind::Ident(x) => bound.get(&x.name)?.clone(),
            _ => return None,
        };
        Some((agent, method.name.clone()))
    }

    /// The first cross-context call in `block` (in source order), and every
    /// agent handler it dispatches to, itself or through the functions it calls (#5698).
    fn scan(&self, block: &Block) -> (Option<CrossCall>, Vec<AgentHandler>) {
        let mut hit = None;
        let mut edges = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut blocks = vec![block];
        while let Some(block) = blocks.pop() {
            let bound = self.agent_bindings(block);
            for e in exprs_in_order(block) {
                if hit.is_none() {
                    hit = self.cross_call(e).filter(|c| !self.stubbed.contains(c));
                }
                if let Some(edge) = self.dispatch(e, &bound) {
                    edges.push(edge);
                }
                if let Some(f) = self.agent_fn(e)
                    && seen.insert(&f.name.ident().name)
                {
                    blocks.push(&f.body);
                }
            }
        }
        (hit, edges)
    }

    /// The target's function `e` calls or names as a value, when it names an agent in its `given`:
    /// no other function reaches one.
    fn agent_fn(&self, e: &Expr) -> Option<&'a FnDecl> {
        let (ExprKind::Call { name, .. } | ExprKind::Ident(name)) = &e.kind else {
            return None;
        };
        let table = self.table?;
        let f = table.fns.get(&name.name)?;
        table.reaches_agent(&name.name).then_some(&**f)
    }

    /// The names `block` binds, at any depth, to an agent instance
    /// (`let c = Counter(k)`), mapped to the agent.
    fn agent_bindings(&self, block: &Block) -> HashMap<String, String> {
        let mut bound = HashMap::new();
        let Some(table) = self.table else {
            return bound;
        };
        for b in blocks_deep(block) {
            for s in flat_statements(b) {
                if let Statement::Let(l) | Statement::EffectLet(l) = s
                    && let ExprKind::Call { name, .. } = &l.value.kind
                    && table.agents.contains_key(&name.name)
                {
                    bound.insert(l.name.name.clone(), name.name.clone());
                }
            }
        }
        bound
    }

    /// Report each call in a non-`system` test body that reaches another
    /// context: a target service that crosses (`check.call(…)`), an agent
    /// handler that crosses (`Counter(k).bump(…)`), or a consumed context's
    /// service called directly. `subject` names the body (``case `"…"` ``),
    /// and `below` says why it runs in-process.
    fn check_block(
        &self,
        target_name: &str,
        subject: &str,
        below: &str,
        body: &Block,
        errors: &mut Vec<CompileError>,
    ) {
        if self.consumed.is_empty() {
            return;
        }
        let bound = self.agent_bindings(body);
        // A name a `let` in the body rebinds is the binding, not a service.
        let shadowed: HashSet<String> = blocks_deep(body)
            .into_iter()
            .flat_map(flat_statements)
            .filter_map(|s| match s {
                Statement::Let(l) | Statement::EffectLet(l) => Some(l.name.name.clone()),
                _ => None,
            })
            .collect();
        for e in exprs_in_order(body) {
            // #5698: a function of the target whose agents cross.
            if let Some(f) = self.agent_fn(e)
                && !shadowed.contains(&f.name.ident().name)
                && let (_, edges) = self.scan(&f.body)
                && let Some((ctx, svc)) = edges.iter().find_map(|a| self.agents.get(a))
            {
                errors.push(
                    CompileError::new(
                        "bynk.tier.cross_context_needs_system",
                        e.span,
                        format!(
                            "{subject} calls `{}`, which reaches `{ctx}.{svc}` in another context, but {below}",
                            f.name.ident().name
                        ),
                    )
                    .with_note(crossing_note(target_name, None)),
                );
                continue;
            }
            let ExprKind::MethodCall {
                receiver,
                method,
                args,
                ..
            } = &e.kind
            else {
                continue;
            };
            // #1883 (review of #1923): `svc.<VERB>(x)` whose first argument is
            // not a route string reaches no handler — it is an asset fetch
            // (`svc.GET(asset)`, served by the asset tier) or a bad address
            // reported elsewhere — so it crosses into no other context.
            if bynk_syntax::ast::HttpMethod::from_ident(&method.name).is_some()
                && args
                    .first()
                    .is_some_and(|a| !matches!(a.kind, ExprKind::StrLit(..)))
            {
                continue;
            }
            let through = match &receiver.kind {
                // `svc.call(…)` / `svc.GET(…)` / … on a target service.
                ExprKind::Ident(svc) if !shadowed.contains(&svc.name) => self
                    .services
                    .get(&svc.name)
                    .map(|reached| (format!("`{}`", svc.name), Some(svc.name.clone()), reached)),
                _ => None,
            };
            let through = through.or_else(|| {
                let (agent, handler) = self.dispatch(e, &bound)?;
                let reached = self.agents.get(&(agent.clone(), handler.clone()))?;
                Some((format!("`{agent}.{handler}`"), None, reached))
            });
            let message = match through {
                Some((via, _, (ctx, svc))) => {
                    format!(
                        "{subject} calls {via}, which calls `{ctx}.{svc}` in another context, but {below}"
                    )
                }
                None => match self.cross_call(e) {
                    Some((ctx, svc)) => {
                        format!("{subject} calls `{ctx}.{svc}` in another context, but {below}")
                    }
                    None => continue,
                },
            };
            let service = match &receiver.kind {
                ExprKind::Ident(svc) if self.services.contains_key(&svc.name) => {
                    Some(svc.name.clone())
                }
                _ => None,
            };
            errors.push(
                CompileError::new("bynk.tier.cross_context_needs_system", e.span, message)
                    .with_note(crossing_note(target_name, service)),
            );
        }
    }

    /// This gate over the services `case` (or, with `None`, only its suite) stubs.
    fn with_stubs(
        &self,
        target_name: &str,
        stubs: &HashMap<String, ResolvedStub>,
        case: Option<&str>,
    ) -> Option<CrossingServices<'a>> {
        let stubbed = stubbed_services(stubs, case);
        (!stubbed.is_empty()).then(|| {
            Self::of_stubbed(
                target_name,
                self.unit_tables,
                self.consumes,
                self.all_aliases,
                stubbed,
            )
        })
    }

    /// [`Self::check_case`], with the services the case or its suite stubs.
    fn check_case_stubbed(
        &self,
        stubs: &HashMap<String, ResolvedStub>,
        target_name: &str,
        case: &Case,
        tier: TestTier,
        errors: &mut Vec<CompileError>,
    ) {
        let gate = self.with_stubs(target_name, stubs, Some(&case.name));
        gate.as_ref()
            .unwrap_or(self)
            .check_case(target_name, case, tier, errors);
    }

    /// [`Self::check_property`], with the services its suite stubs.
    fn check_property_stubbed(
        &self,
        stubs: &HashMap<String, ResolvedStub>,
        target_name: &str,
        prop: &PropertyDecl,
        errors: &mut Vec<CompileError>,
    ) {
        let gate = self.with_stubs(target_name, stubs, None);
        gate.as_ref()
            .unwrap_or(self)
            .check_property(target_name, prop, errors);
    }

    /// The gate for a non-`system` `case`.
    fn check_case(
        &self,
        target_name: &str,
        case: &Case,
        tier: TestTier,
        errors: &mut Vec<CompileError>,
    ) {
        let tier = tier.as_str();
        // "an integration", but "a unit" (said with a "y" sound).
        let article = if tier == "integration" { "an" } else { "a" };
        self.check_block(
            target_name,
            &format!("case `\"{}\"`", case.name),
            &format!("it is {article} `{tier}`-tier case"),
            &case.body,
            errors,
        );
    }

    /// The gate for a `property`, which has no tier and always runs in-process.
    fn check_property(
        &self,
        target_name: &str,
        prop: &PropertyDecl,
        errors: &mut Vec<CompileError>,
    ) {
        self.check_block(
            target_name,
            &format!("property `\"{}\"`", prop.name),
            "a property runs in-process (it generates, and has no `system` tier)",
            &prop.forall.body,
            errors,
        );
    }
}

/// `e` as a dotted name (`Vault`, `demo.vault`), or `None` for anything that
/// is not a chain of identifiers.
fn receiver_chain(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Ident(id) => Some(id.name.clone()),
        ExprKind::FieldAccess { receiver, field } => {
            Some(format!("{}.{}", receiver_chain(receiver)?, field.name))
        }
        _ => None,
    }
}

/// Every expression in `block` at any depth, in source order: each statement's
/// expressions, then the tail, each visited before its children (via
/// [`bynk_syntax::ast::expr_children`]).
pub(crate) fn exprs_in_order(block: &Block) -> Vec<&Expr> {
    let mut roots: Vec<&Expr> = Vec::new();
    for s in &block.statements {
        bynk_syntax::ast::statement_exprs(s, &mut roots);
    }
    roots.push(&block.tail);
    // A stack popped from the end, so push in reverse to visit in order.
    let mut stack: Vec<&Expr> = roots.into_iter().rev().collect();
    let mut out = Vec::new();
    while let Some(e) = stack.pop() {
        out.push(e);
        stack.extend(bynk_syntax::ast::expr_children(e).into_iter().rev());
    }
    out
}

/// A block's statements with each `par` block (#2640) opened up: its bindings are
/// statements of the case in every respect these scans care about (a name bound,
/// a `by` principal), so they are read as if written in sequence.
fn flat_statements(block: &Block) -> Vec<&Statement> {
    fn push<'a>(s: &'a Statement, out: &mut Vec<&'a Statement>) {
        match s {
            Statement::Par(p) => p.statements.iter().for_each(|inner| push(inner, out)),
            other => out.push(other),
        }
    }
    let mut out = Vec::new();
    block.statements.iter().for_each(|s| push(s, &mut out));
    out
}

/// `block` and every block nested in it (a block expression, an `if`'s
/// branches, a `match` arm's block body), so a `let` at any depth is seen.
fn blocks_deep(block: &Block) -> Vec<&Block> {
    let mut out = vec![block];
    for e in exprs_in_order(block) {
        match &e.kind {
            ExprKind::Block(b) => out.push(b),
            ExprKind::If {
                then_block,
                else_block,
                ..
            } => {
                out.push(then_block);
                out.push(else_block);
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    if let MatchBody::Block(b) = &arm.body {
                        out.push(b);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// #1706: whether a `case` body claims a fault anywhere (`expect <call>
/// faults`). The claim observes a call *throwing*, which only an in-process
/// call does: at `system` a handler's fault crosses the real Worker boundary
/// as an error response, never a throw at the harness, so the claim could
/// never hold there (`bynk.test.faults_needs_in_process`).
fn block_uses_faults(block: &Block) -> bool {
    faults_claims(block).iter().any(|f| f.violates.is_none())
}

/// Every fault claim (`expect <call> faults`) in `block`, at any depth, in
/// source order.
fn faults_claims(block: &Block) -> Vec<&bynk_syntax::ast::FaultsExpr> {
    fn collect<'a>(e: &'a Expr, out: &mut Vec<&'a bynk_syntax::ast::FaultsExpr>) {
        if let ExprKind::Faults(f) = &e.kind {
            out.push(f);
        }
        for c in bynk_syntax::ast::expr_children(e) {
            collect(c, out);
        }
    }
    let mut exprs = Vec::new();
    for s in &block.statements {
        bynk_syntax::ast::statement_exprs(s, &mut exprs);
    }
    exprs.push(&block.tail);
    let mut out = Vec::new();
    for e in exprs {
        collect(e, &mut out);
    }
    out
}

/// #3901: `tc.refusedWith()` reads the status a `system` case's upgrade was refused with, which only a real
/// upgrade through the Worker has. Below `system` there is no upgrade to refuse, so the read would be `None`
/// whatever the case did: `expect tc.refusedWith() == Some(401)` would fail misleadingly, and
/// `expect tc.refusedWith() == None` would pass vacuously. It is refused there rather than answered.
fn check_ws_refusal_tier(
    case: &Case,
    tier: bynk_syntax::ast::TestTier,
    callees: &HashMap<ExprId, checker::Callee>,
    errors: &mut Vec<CompileError>,
) {
    if tier == bynk_syntax::ast::TestTier::System {
        return;
    }
    let reads = callees.values().any(|c| {
        matches!(
            c,
            checker::Callee::Kernel {
                op: crate::kernel_op::KernelOp::TestConnection(
                    crate::kernel_op::TestConnectionOp::RefusedWith
                ),
                ..
            }
        )
    });
    if reads {
        errors.push(
            CompileError::new(
                "bynk.test.ws_refusal_needs_system",
                case.name_span,
                format!(
                    "case `\"{}\"` reads `refusedWith()` of a `TestConnection`, but is not a `system`-tier case",
                    case.name
                ),
            )
            .with_note(
                "only a `system` case performs a real upgrade through the Worker, which can be refused; below `system` the connection is never refused, so there is nothing to read. Assert the refusal in a `suite … as system`",
            ),
        );
    }
}

/// #2910: a trailing `RequestHeaders` sent to a route that declares no
/// `headers:` parameter reaches the route only over a real request, so it is a
/// `system`-tier form. Below `system` it stays the arity error it always was,
/// with a note saying why. #3752 (D20): an `ANY` route's address takes them at
/// every tier below `system`, and is refused at `system`.
fn check_extra_headers_tier(
    case: &Case,
    tier: bynk_syntax::ast::TestTier,
    callees: &HashMap<ExprId, checker::Callee>,
    errors: &mut Vec<CompileError>,
) {
    if tier == bynk_syntax::ast::TestTier::System {
        crate::http_pass_through::refuse_system_addresses(case, callees, errors);
        return;
    }
    for e in exprs_in_order(&case.body) {
        let Some(checker::Callee::TestService {
            address,
            extra_headers: true,
            ..
        }) = callees.get(&e.id)
        else {
            continue;
        };
        // #3752 (D20): an `ANY` route's inbound headers are its `request`'s, at every tier.
        if address.is_pass_through() {
            continue;
        }
        let address = address.describe();
        errors.push(
            CompileError::new(
                "bynk.test.service_call_arity",
                e.span,
                format!(
                    "case `\"{}\"` sends extra request headers to `{address}`, which declares no `headers:` parameter, but is a `{}`-tier case",
                    case.name,
                    tier.as_str()
                ),
            )
            .with_note(
                "extra request headers can only be sent in a `system` case; at lower tiers the route sees only its declared parameters",
            ),
        );
    }
}

/// #2931: the headers value of an extra-headers call may be a top-level `let`
/// bound to the literal `RequestHeaders.of([…])`; run the `Authorization`
/// check on that initialiser, so the common indirection gets the check-time
/// diagnostic rather than the runtime drop.
fn check_extra_headers_let(
    case: &Case,
    callees: &HashMap<ExprId, checker::Callee>,
    errors: &mut Vec<CompileError>,
) {
    use bynk_syntax::ast::ExprKind;
    for e in exprs_in_order(&case.body) {
        // #3752 (D20): an `ANY` route's inbound headers may hold an `Authorization`: the
        // case shows `forward` never sends it on.
        if !matches!(
            callees.get(&e.id),
            Some(checker::Callee::TestService {
                extra_headers: true,
                address,
                ..
            }) if !address.is_pass_through()
        ) {
            continue;
        }
        let ExprKind::MethodCall { args, .. } = &e.kind else {
            continue;
        };
        let Some(ExprKind::Ident(name)) = args.last().map(|a| &a.kind) else {
            continue;
        };
        // The nearest `let` of that name before the call.
        let init = flat_statements(&case.body)
            .into_iter()
            .filter_map(|s| match s {
                Statement::Let(l) | Statement::EffectLet(l) if l.name.name == name.name => {
                    Some(&l.value)
                }
                _ => None,
            })
            .take_while(|v| v.span.start < e.span.start)
            .last();
        if let Some(init) = init {
            errors.extend(checker::extra_headers_authorization_errors(init));
        }
    }
}

/// #2649: report a `system`-tier case that addresses an `on call` service with
/// `svc.call(…)`. An `on call` service has no public route to drive: it is
/// internal to the deployment and its calls are signed per caller (#2004), so
/// the system driver has nothing to send, and lowering would emit an unresolved
/// receiver (`/* unknown */.call(…)`) rather than a real call. The case drives an `http` route that reaches the handler, or runs the
/// call at `unit` or `integration`.
fn check_call_address_tier(
    case: &Case,
    tier: bynk_syntax::ast::TestTier,
    callees: &HashMap<ExprId, checker::Callee>,
    errors: &mut Vec<CompileError>,
) {
    if tier != bynk_syntax::ast::TestTier::System {
        return;
    }
    let mut services: Vec<&str> = callees
        .values()
        .filter_map(|c| match c {
            checker::Callee::TestService {
                service,
                address: checker::HandlerAddress::Call,
                ..
            } => Some(service.as_str()),
            _ => None,
        })
        .collect();
    services.sort_unstable();
    services.dedup();
    for service in services {
        errors.push(
            CompileError::new(
                "bynk.test.call_needs_in_process",
                case.name_span,
                format!(
                    "case `\"{}\"` calls the `on call` service `{service}` with `{service}.call(…)`, but is a `system`-tier case",
                    case.name
                ),
            )
            .with_note(
                "an `on call` service is internal to a deployment and has no public route for a `system` case to drive; drive an `http` route that reaches it, or call it at `unit` or `integration`",
            ),
        );
    }
}

/// #2138 (end-to-end testing track §3.7): what a remote run can't honour.
/// Under `bynk test --against`, a `system` case runs against a real
/// deployment, which only answers on its public `http` routes. Returns the
/// `bynk.test.remote_unsupported_*` refusal for `case`, given the callees its
/// body was checked with, or `None` when it uses only `http` addresses.
///
/// Refused, in this order (the first that applies is reported):
/// - an `on call` address, its own or another context's — internal, and
///   signed per pair (#2004, #2012);
/// - `advance Clock` — the deployed Workers read wall-clock time (§3.4);
/// - a `seed` — a deployment's storage is out of the runner's reach (#5157);
/// - `svc.schedule(…)` and `q.message(…)` — no public wire reaches a cron
///   handler or a queue consumer;
/// - an asset fetch (`svc.GET(asset)`) — answered in process from the files
///   the target ships, not by the deployment.
///
/// - `svc.event(…)` — #3898 (3b): at `system` it is a queue delivery to the
///   subscriber's event queue, refused as `q.message(…)` is.
///
/// The track's other refusal, a direct agent read, is already refused at the
/// `system` tier itself (an agent isn't in a `system` case's scope), so a
/// remote build never sees it.
pub fn remote_unsupported(
    case: &Case,
    callees: &HashMap<ExprId, checker::Callee>,
) -> Option<CompileError> {
    use checker::Callee;
    let callee_list: Vec<&Callee> = callees.values().collect();
    let refusal = |code: &'static str, what: String, note: &str| {
        Some(
            CompileError::new(
                code,
                case.name_span,
                format!(
                    "case `\"{}\"` {what}, which a run against a real runtime can't honour",
                    case.name
                ),
            )
            .with_note(note.to_string())
            .with_note(
                "run it in process (`bynk test` without `--against`), or pass `--skip-unsupported` to skip it with this reason",
            ),
        )
    };
    // `callees` is a hash map: pick deterministically among several hits.
    let named = |pick: &dyn Fn(&Callee) -> Option<String>| -> Option<String> {
        let mut names: Vec<String> = callee_list.iter().filter_map(|c| pick(c)).collect();
        names.sort();
        names.into_iter().next()
    };
    if let Some(svc) = named(&|c| match c {
        Callee::Cross { unit, service } => Some(format!("{unit}.{service}")),
        Callee::TestService {
            service,
            address: checker::HandlerAddress::Call,
            ..
        } => Some(service.clone()),
        _ => None,
    }) {
        return refusal(
            "bynk.test.remote_unsupported_call",
            format!("addresses the `on call` service `{svc}`"),
            "an `on call` service is internal to a deployment, and each call is signed for one caller; drive it through an `http` route",
        );
    }
    if block_has_advance(&case.body) {
        return refusal(
            "bynk.test.remote_unsupported_advance",
            "moves the harness clock with `advance Clock`".to_string(),
            "a deployed Worker reads wall-clock time, which the test can't move",
        );
    }
    // #5733: only a test build has a way to run a timer from outside; a deployed Worker must not.
    if block_has_fire(&case.body) {
        return refusal(
            "bynk.test.remote_unsupported_fire",
            "runs a timer with `fire`".to_string(),
            "a deployed agent's timers run only when they are due; a deployment has no way to run one from outside",
        );
    }
    // #5157: a deployed instance's storage is out of the runner's reach, and reaching it would
    // make a test run write real data. The code is shared with D1 seeding (#3563): the case
    // seeds a participant's storage, which a deployment does not let a test write.
    if block_has_seed(&case.body) {
        return refusal(
            "bynk.test.remote_unsupported_seed",
            "seeds a participant's storage with `seed`".to_string(),
            "a deployment's storage is out of the runner's reach, and reaching it would make a test run write real data",
        );
    }
    for (address, code, what) in [
        (
            "schedule",
            "bynk.test.remote_unsupported_schedule",
            "runs a cron handler",
        ),
        (
            "message",
            "bynk.test.remote_unsupported_queue",
            "delivers a queue message",
        ),
        (
            "batch",
            "bynk.test.remote_unsupported_queue",
            "delivers a queue batch",
        ),
        // #3898 (3b): at `system` an event is delivered through the subscriber's event queue, a
        // queue delivery a deployment exposes no public wire for.
        (
            "event",
            "bynk.test.remote_unsupported_queue",
            "delivers an event",
        ),
    ] {
        if let Some(svc) = named(&|c| match c {
            Callee::TestService {
                service,
                address: checker::HandlerAddress::Schedule { .. },
                ..
            } if address == "schedule" => Some(service.clone()),
            Callee::TestService {
                service,
                address: checker::HandlerAddress::Message { .. },
                ..
            } if address == "message" => Some(service.clone()),
            Callee::TestService {
                service,
                address: checker::HandlerAddress::Batch,
                ..
            } if address == "batch" => Some(service.clone()),
            Callee::TestService {
                service,
                address: checker::HandlerAddress::Event,
                ..
            } if address == "event" => Some(service.clone()),
            _ => None,
        }) {
            return refusal(
                code,
                format!("{what} with `{svc}.{address}(…)`"),
                "a deployment exposes no public wire to that handler; only its `http` routes are reachable",
            );
        }
    }
    // #3147: a read of a participant's in-process test database. A deployment
    // has none, and reaching a deployed D1 would make a test run touch real data.
    if callee_list
        .iter()
        .any(|c| matches!(c, Callee::D1Peek { .. }))
    {
        return refusal(
            "bynk.test.remote_unsupported_peek",
            "reads a participant's database with `D1.peek`".to_string(),
            "a deployment has no in-process test database, and reaching a deployed D1 would make a test run touch real data",
        );
    }
    // #3563: and a write to it, which would, against a deployment, change real data.
    if callee_list
        .iter()
        .any(|c| matches!(c, Callee::D1Seed { .. }))
    {
        return refusal(
            "bynk.test.remote_unsupported_seed",
            "seeds a participant's database with `D1.seed`".to_string(),
            "a deployment has no in-process test database, and seeding a deployed D1 would make a test run write real data",
        );
    }
    if let Some(svc) = named(&|c| match c {
        Callee::TestAssetFetch { service } => Some(service.clone()),
        _ => None,
    }) {
        return refusal(
            "bynk.test.remote_unsupported_asset",
            format!("fetches an asset with `{svc}.GET(…)`"),
            "an asset fetch is answered in process from the files the target ships, not by the deployment",
        );
    }
    None
}

/// #2138 (track §3.4): `bynk.test.remote_clock_dependent`, a warning for a
/// remote run. In process every `Clock` reads the harness clock; a real
/// runtime's Workers read wall-clock time, which the runner can't reach. So an
/// `expect` comparing an `Instant` built from constants can pass in process
/// and fail remotely, and no `--settle` retry fixes that.
///
/// An expression is *constant* when nothing the run produced flows into it:
/// literals, type and static receivers (`Instant.fromEpochMillis(0)`), calls
/// whose receiver and arguments are all constant (`Clock.now()` included: it
/// reads the runner's clock, not a Worker's), and `let`s bound to constants.
/// Anything reached from an address's result (a `<-` binding, a pattern or
/// lambda binding, a field of one, a call on one, or such a value shifted by
/// a `Duration`) is *run-derived*. A comparison with an `Instant`-typed
/// constant side warns; `expect o.expires > o.created` doesn't.
///
/// Every `expect` in the case is scanned: top-level, in `if` and `match`
/// arms, in nested blocks and in the tail (where a `let … else` puts the
/// rest of the case). `let` constness is tracked by name through the case in
/// source order. #2181: a `match` arm's pattern, a lambda parameter and an
/// `is` test's bindings rebind a name to a run-derived value, so each clears
/// it from the constants for its scope (an `is` binding for the whole
/// predicate or `if` it sits in, which errs towards not warning). Reported
/// once per case, at the first such `expect`.
pub fn remote_clock_dependent(
    case: &Case,
    expr_types: &HashMap<ExprId, checker::TypedExpr>,
    tys: &Types,
) -> Option<CompileError> {
    struct Scan<'a> {
        expr_types: &'a HashMap<ExprId, checker::TypedExpr>,
        tys: &'a Types,
        /// The `let` names bound to a constant.
        constants: HashSet<String>,
        found: Option<Span>,
    }
    impl Scan<'_> {
        fn is_instant(&self, e: &Expr) -> bool {
            self.expr_types.get(&e.id).is_some_and(|t| {
                matches!(&*self.tys.get(t.ty), checker::Ty::Base(BaseType::Instant))
            })
        }
        fn constant(&self, e: &Expr) -> bool {
            match &e.kind {
                // A type or static receiver (`Instant`, `Clock`) is constant;
                // a lowercase name is constant only if a `let` bound it to one.
                ExprKind::Ident(id) => {
                    self.constants.contains(&id.name)
                        || id.name.starts_with(|c: char| c.is_ascii_uppercase())
                }
                _ => expr_children(e).into_iter().all(|c| self.constant(c)),
            }
        }
        /// Run `f` with `names` cleared from the constants, then restore them.
        fn without(&mut self, names: Vec<String>, f: impl FnOnce(&mut Self)) {
            let saved = self.constants.clone();
            for n in &names {
                self.constants.remove(n);
            }
            f(self);
            self.constants = saved;
        }
        /// An `expect`'s predicate: any comparison with a constant `Instant`.
        /// The binders inside it (an `is` pattern, a lambda parameter, a
        /// `match` arm) rebind their names for the whole predicate.
        fn check(&mut self, pred: &Expr, span: Span) {
            if self.found.is_some() {
                return;
            }
            let mut binders = Vec::new();
            walk_expr_tree(pred, &mut |e: &Expr| binder_names(e, &mut binders));
            let saved = self.constants.clone();
            for n in &binders {
                self.constants.remove(n);
            }
            let mut hit = false;
            walk_expr_tree(pred, &mut |e: &Expr| {
                if let ExprKind::BinOp(
                    BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq,
                    a,
                    b,
                ) = &e.kind
                    && [a, b]
                        .into_iter()
                        .any(|side| self.is_instant(side) && self.constant(side))
                {
                    hit = true;
                }
            });
            self.constants = saved;
            if hit {
                self.found = Some(span);
            }
        }
        fn block(&mut self, b: &Block) {
            for stmt in &b.statements {
                match stmt {
                    Statement::Let(l) => {
                        if self.constant(&l.value) {
                            self.constants.insert(l.name.name.clone());
                        } else {
                            self.constants.remove(&l.name.name);
                        }
                    }
                    Statement::EffectLet(l) => {
                        self.constants.remove(&l.name.name);
                    }
                    Statement::Expect(x) => self.check(&x.value, x.span),
                    _ => {}
                }
                let mut exprs = Vec::new();
                statement_exprs(stmt, &mut exprs);
                for e in exprs {
                    self.expr(e);
                }
            }
            self.expr(&b.tail);
        }
        /// Find the blocks (and `expect` expressions) nested in `e`.
        fn expr(&mut self, e: &Expr) {
            match &e.kind {
                ExprKind::Block(b) => self.block(b),
                ExprKind::If {
                    cond,
                    then_block,
                    else_block,
                } => {
                    self.expr(cond);
                    let mut names = Vec::new();
                    walk_expr_tree(cond, &mut |e: &Expr| binder_names(e, &mut names));
                    self.without(names, |scan| {
                        scan.block(then_block);
                        scan.block(else_block);
                    });
                }
                ExprKind::Match { discriminant, arms } => {
                    self.expr(discriminant);
                    for arm in arms {
                        let names = arm
                            .pattern
                            .bound_names()
                            .into_iter()
                            .map(|id| id.name.clone())
                            .collect();
                        self.without(names, |scan| {
                            if let Some(guard) = &arm.guard {
                                scan.expr(guard);
                            }
                            match &arm.body {
                                MatchBody::Expr(body) => scan.expr(body),
                                MatchBody::Block(b) => scan.block(b),
                            }
                        });
                    }
                }
                ExprKind::Lambda(l) => {
                    let names = l.params.iter().map(|p| p.name.name.clone()).collect();
                    self.without(names, |scan| scan.expr(&l.body));
                }
                ExprKind::Expect(inner) => {
                    self.check(inner, e.span);
                    self.expr(inner);
                }
                _ => {
                    for c in expr_children(e) {
                        self.expr(c);
                    }
                }
            }
        }
    }
    let mut scan = Scan {
        expr_types,
        tys,
        constants: HashSet::new(),
        found: None,
    };
    scan.block(&case.body);
    let span = scan.found?;
    Some(
        CompileError::new(
            "bynk.test.remote_clock_dependent",
            span,
            format!(
                "case `\"{}\"` compares an `Instant` that isn't derived from the run, which can pass in process and fail against a real runtime",
                case.name
            ),
        )
        .with_note(
            "in process the clock starts at the epoch; a real runtime's Workers read wall-clock time. Assert a relation between instants the run produced (`expires > created`) instead of an absolute instant",
        ),
    )
}

/// #2181: the names `e` itself binds for a scope under it: an `is` test's
/// pattern, a lambda's parameters, a `match`'s arm patterns.
fn binder_names(e: &Expr, out: &mut Vec<String>) {
    match &e.kind {
        ExprKind::Is { pattern, .. } => {
            out.extend(pattern.bound_names().into_iter().map(|id| id.name.clone()));
        }
        ExprKind::Lambda(l) => out.extend(l.params.iter().map(|p| p.name.name.clone())),
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                out.extend(
                    arm.pattern
                        .bound_names()
                        .into_iter()
                        .map(|id| id.name.clone()),
                );
            }
        }
        _ => {}
    }
}

/// Visit `e` and every expression under it — the deep walk over
/// [`expr_children`]. (`bynk_model::walk_exprs` is the same walk, but `bynk-model`
/// depends on this crate, so it can't be reused here.)
fn walk_expr_tree(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(e);
    for c in expr_children(e) {
        walk_expr_tree(c, f);
    }
}

/// #2138: whether `block` (or a block nested in it) holds an `advance`.
fn block_has_advance(block: &Block) -> bool {
    block_has_statement(block, &|s| matches!(s, Statement::Advance(_)))
}

/// #5157: whether `block` (or a block nested in it) holds a `seed`.
fn block_has_seed(block: &Block) -> bool {
    block_has_statement(block, &|s| matches!(s, Statement::Seed(_)))
}

/// #5733: whether `block` (or a block nested in it) holds a `fire`.
fn block_has_fire(block: &Block) -> bool {
    block_has_statement(block, &|s| matches!(s, Statement::Fire(_)))
}

/// Whether `block`, or a block nested in one of its expressions, holds a statement `wanted` accepts.
fn block_has_statement(block: &Block, wanted: &dyn Fn(&Statement) -> bool) -> bool {
    fn walk(e: &Expr, wanted: &dyn Fn(&Statement) -> bool) -> bool {
        match &e.kind {
            ExprKind::Block(b) => block_has_statement(b, wanted),
            ExprKind::If {
                cond,
                then_block,
                else_block,
            } => {
                walk(cond, wanted)
                    || block_has_statement(then_block, wanted)
                    || block_has_statement(else_block, wanted)
            }
            ExprKind::Match { discriminant, arms } => {
                walk(discriminant, wanted)
                    || arms.iter().any(|a| {
                        a.guard.as_ref().is_some_and(|g| walk(g, wanted))
                            || match &a.body {
                                MatchBody::Block(b) => block_has_statement(b, wanted),
                                MatchBody::Expr(x) => walk(x, wanted),
                            }
                    })
            }
            _ => expr_children(e).into_iter().any(|c| walk(c, wanted)),
        }
    }
    if block.statements.iter().any(wanted) {
        return true;
    }
    let mut exprs = Vec::new();
    for s in &block.statements {
        statement_exprs(s, &mut exprs);
    }
    exprs.push(&block.tail);
    exprs.into_iter().any(|e| walk(e, wanted))
}

/// #3052: at `system` the driver mints an `Oidc` actor's token, so the claims
/// a call presents (`by Workload("wid", TokenClaims.of([…]))`) are written into
/// it from their `"name: value"` lines. A `TokenClaims` is opaque (a view with
/// `get`/`has`, never its lines), so only the literal `TokenClaims.of(…)` form
/// can be minted from; any other claims expression is refused rather than
/// sent as an empty set (`bynk.test.system_claims_need_literal`).
fn check_system_claims_literal(case: &Case, errors: &mut Vec<CompileError>) {
    for b in blocks_deep(&case.body) {
        for st in flat_statements(b) {
            let Statement::EffectLet(l) = st else {
                continue;
            };
            let Some(claims) = l.principal.as_ref().and_then(|p| p.claims.as_deref()) else {
                continue;
            };
            let literal = matches!(
                &claims.kind,
                ExprKind::MethodCall { receiver, method, args, .. }
                    if method.name == "of"
                        && args.len() == 1
                        && matches!(&receiver.kind, ExprKind::Ident(id) if id.name == "TokenClaims")
            );
            if !literal {
                errors.push(
                    CompileError::new(
                        "bynk.test.system_claims_need_literal",
                        claims.span,
                        "a `system`-tier case mints the token's claims from the lines of a `TokenClaims.of([…])` written in the principal",
                    )
                    .with_note(
                        "write `by Actor(\"id\", TokenClaims.of([\"name: value\"]))` here, or move the case to a suite `as integration`, where the handler reads the claims value as given",
                    ),
                );
            }
        }
    }
}

/// #1706: report a `system`-tier case that claims a fault — see
/// [`block_uses_faults`].
///
/// #1812: a fault claim driven `by Nobody` is reported too, at any tier.
/// `by Nobody` exercises the auth seam that exists only at `system`, where
/// the claim cannot hold, so it falls under the same code rather than
/// `bynk.test.credential_needs_system`, whose advice (promote the case to
/// `system`) would only lead here.
fn check_faults_tier(
    case: &Case,
    tier: bynk_syntax::ast::TestTier,
    errors: &mut Vec<CompileError>,
) {
    crate::violates::check_violates_tier(case, tier, errors);
    if tier != bynk_syntax::ast::TestTier::System {
        for p in faults_claims(&case.body)
            .into_iter()
            .filter_map(|f| f.principal.as_ref())
            .filter(|p| CallSitePrincipal::of(&p.actor.name).is_reserved())
        {
            // #2135: `by Forged` / `by Stale` likewise drive only the
            // `system`-tier seam.
            let name = &p.actor.name;
            let what = if CallSitePrincipal::of(name) == CallSitePrincipal::Nobody {
                "the missing credential"
            } else {
                "the bad credential"
            };
            errors.push(
                CompileError::new(
                    "bynk.test.faults_needs_in_process",
                    p.span,
                    format!("a fault claim cannot be driven `by {name}`: {what} is rejected only by the `system`-tier auth seam, where a fault is never a throw"),
                )
                .with_note(format!(
                    "assert the rejection instead, in a `system` case: `let r <- <call> by {name}` then `expect r is Rejected(Unauthorized)`"
                )),
            );
        }
        return;
    }
    if block_uses_faults(&case.body) {
        errors.push(
            CompileError::new(
                "bynk.test.faults_needs_in_process",
                case.name_span,
                format!(
                    "case `\"{}\"` claims a fault with `faults`, but is a `system`-tier case",
                    case.name
                ),
            )
            .with_note(
                "at `system` a handler's fault reaches the case as an error response from the deployed Worker, not a throw; claim the fault at `unit` or `integration`, or assert the response at `system`",
            ),
        );
    }
}

/// Whether a suite is `system` or holds a `system` case.
fn has_system_case(d: &SuiteDecl) -> bool {
    d.tier == Some(TestTier::System)
        || d.cases
            .iter()
            .any(|c| case_effective_tier(c, d) == TestTier::System)
}

/// Whether any of a suite's diagnostics is an error; a warning does not fail its bodies (#4279).
fn any_error(errs: &[CompileError]) -> bool {
    errs.iter()
        .any(|e| Severity::for_error(e) == Severity::Error)
}

/// #5292: `bynk.consumes.type_not_selected` advises `consumes bynk { CallOutcome }` wherever a bare
/// `Handled`/`Rejected` is written and `CallOutcome` is not selected, but the gate does not know what
/// the matched value is. Where the checker also reports a variant as unknown for the value, the value
/// is not a `CallOutcome`, so the advice is for a different type and following it would not help: the
/// unknown-variant error stands alone. The checker reports it at the variant of an `is` pattern
/// (`bynk.types.is_unknown_variant`) but at the whole pattern of a `match` arm or a nested pattern
/// (`bynk.types.unknown_variant_in_pattern`), so the hint is dropped when its span lies within either.
/// A pattern that really is matched against a `CallOutcome` is known to the checker and keeps the hint.
fn drop_consume_hint_for_unknown_variant(errors: &mut Vec<CompileError>, from: usize) {
    let unknown: Vec<Span> = errors[from..]
        .iter()
        .filter(|e| {
            matches!(
                e.category,
                "bynk.types.is_unknown_variant" | "bynk.types.unknown_variant_in_pattern"
            )
        })
        .map(|e| e.span)
        .collect();
    if unknown.is_empty() {
        return;
    }
    let mut i = 0;
    errors.retain(|e| {
        i += 1;
        i <= from
            || e.category != "bynk.consumes.type_not_selected"
            || !unknown
                .iter()
                .any(|u| u.start <= e.span.start && e.span.end <= u.end)
    });
}

/// #4279: the checker reports an `Undecodable` pattern of a `QueueResult` in every test body, since
/// it does not know the tier. In a suite that has a `system` case the verdict can be it, so the
/// report is dropped for the suite's cases and helpers alike.
fn drop_undecodable_warning(errors: &mut Vec<CompileError>, from: usize, system: bool) {
    if !system {
        return;
    }
    let mut i = 0;
    errors.retain(|e| {
        i += 1;
        i <= from || e.category != crate::checker::UNDECODABLE_UNREACHABLE
    });
}

/// #5264: whether a case is already refused for its tier by the unit path: below `system` it uses
/// `Wire(…)` (`bynk.test.wire_needs_system`) or a failure principal (`bynk.test.forged_needs_system`).
/// Its `expect`s are written as they would be at `system`, naming `HttpOutcome`'s `Rejected` and
/// `Handled`, which only a `system` address produces; the unselected-type gate must not tell such a
/// case to consume `CallOutcome`, the type of a different call. `by Nobody` is not here: its refusal
/// (`credential_needs_system`) is the integration path's, which the type gate never walks, and a unit
/// suite's `by Nobody` case is not refused at all, so skipping it would leave it with no diagnostic.
pub(crate) fn refused_for_tier(case: &Case, suite: &bynk_syntax::ast::SuiteDecl) -> bool {
    if case_effective_tier(case, suite) == bynk_syntax::ast::TestTier::System {
        return false;
    }
    block_uses_wire(&case.body)
        || blocks_deep(&case.body)
            .into_iter()
            .flat_map(flat_statements)
            .any(|s| {
                matches!(s, Statement::EffectLet(l)
                    if l.principal.as_ref().is_some_and(|p| {
                        matches!(CallSitePrincipal::of(&p.actor.name), CallSitePrincipal::BadCredential(_))
                    }))
            })
}

/// Slice C, #2905: `bynk.test.wire_needs_system` — a case below `system` that
/// uses `Wire(…)`. Shared by the unit and integration paths: the unit path
/// once skipped it, so an http `Wire` in a unit suite reached `tsc`.
fn check_wire_tier(case: &Case, tier: bynk_syntax::ast::TestTier, errors: &mut Vec<CompileError>) {
    if tier == bynk_syntax::ast::TestTier::System || !block_uses_wire(&case.body) {
        return;
    }
    errors.push(CompileError::new(
        "bynk.test.wire_needs_system",
        case.name_span,
        format!(
            "case `\"{}\"` uses `Wire(...)` but is not a `system`-tier case",
            case.name
        ),
    ).with_note(
        "`Wire` hands raw, pre-validation input to the real boundary; promote the case with `as system`, or pass a typed argument",
    ));
}

/// #706: whether a `case` body drives an effect-let `by Nobody` — the "no
/// credential" principal. It is only meaningful at `system` (there is no auth
/// seam to reject a missing credential at `unit`), so a non-`system` case using
/// it is `bynk.test.credential_needs_system`. Every block of the body counts,
/// not just its top level (#1849): a `by Nobody` inside an `if` or a match arm
/// is the same credential-less call.
fn block_uses_nobody(block: &Block) -> bool {
    blocks_deep(block).into_iter().any(|b| {
        flat_statements(b).into_iter().any(|s| {
            matches!(s, Statement::EffectLet(l)
                if l.principal.as_ref().is_some_and(|p| CallSitePrincipal::of(&p.actor.name) == CallSitePrincipal::Nobody))
        })
    })
}

/// #2135: `bynk.test.forged_needs_system` — a case below `system` that drives
/// `by Forged`, `by Stale` or `by Expired`. Only the `system` driver signs a
/// request, so only there does the real `Signature` or `Bearer` seam see the
/// bad credential; in
/// process the seam is skipped and the handler would just run. Every block of
/// the body counts, as for `by Nobody` (#1849).
fn check_bad_signature_tier(
    case: &Case,
    tier: bynk_syntax::ast::TestTier,
    errors: &mut Vec<CompileError>,
) {
    if tier == bynk_syntax::ast::TestTier::System {
        return;
    }
    let mut names: Vec<&str> = blocks_deep(&case.body)
        .into_iter()
        .flat_map(flat_statements)
        .filter_map(|s| match s {
            Statement::EffectLet(l) => {
                l.principal
                    .as_ref()
                    .map(|p| p.actor.name.as_str())
                    .filter(|n| {
                        matches!(
                            CallSitePrincipal::of(n),
                            CallSitePrincipal::BadCredential(_)
                        )
                    })
            }
            _ => None,
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        errors.push(
            CompileError::new(
                "bynk.test.forged_needs_system",
                case.name_span,
                format!(
                    "case `\"{}\"` drives `by {name}` but is a `{}`-tier case",
                    case.name,
                    tier.as_str()
                ),
            )
            .with_note(format!(
                "`by {name}` sends a bad credential to the real `Signature` or `Bearer` seam, which only the `system` driver reaches; in process the seam is skipped. Move the case into a `suite … as system`"
            )),
        );
    }
}

/// #4116: the type a call record's field holds for an operation parameter: the parameter's own,
/// except a first-party `Idempotency` key (`key: K`), which the call site encodes to a `String`.
fn call_record_field_type(
    cap: &str,
    op: &CapabilityOp,
    declared: &TypeRef,
    text_keys: &HashSet<&String>,
) -> TypeRef {
    if let TypeRef::Named(id) = declared
        && text_keys.iter().any(|c| c.as_str() == cap)
        && op
            .type_params
            .iter()
            .any(|tp| tp.name.name == id.name && tp.bounds.iter().any(|b| b.name == "Key"))
    {
        return TypeRef::Base(BaseType::String, id.span);
    }
    declared.clone()
}

/// #4111, #5259: whether a capability operation's parameter of this type is left out of the operation's
/// call record (`__Cap_op_Call`): a `Secret` or `Authorization` is not recorded, so a case that traces a
/// call sees every other argument and never the secret. `types` is the table of the unit reading the
/// operation. A unit that consumes no `bynk` type by name does not have the two in its table, and
/// `bynk`'s own spelling of them is all that is left to go by.
pub fn call_record_omits_param(
    types: &HashMap<String, Arc<bynk_syntax::ast::TypeDecl>>,
    t: &TypeRef,
) -> bool {
    match t {
        TypeRef::Named(id) => match types.get(&id.name) {
            Some(d) => crate::context_checks::is_secret_carrier(d),
            None => matches!(id.name.as_str(), "Secret" | "Authorization"),
        },
        _ => false,
    }
}

/// Register a synthetic call-record type per capability operation of the target
/// context (v0.117, testing track slice 5), so `trace(Cap.op)` — typed
/// `List[<CallRecord>]` — supports field access on its records. The record's
/// fields are the operation's parameters.
pub fn register_call_record_types(
    resolved: &mut ResolvedCommons,
    target_name: &str,
    unit_tables: &HashMap<String, UnitTable>,
) {
    let Some(table) = unit_tables.get(target_name) else {
        return;
    };
    // #291: a consumed adapter's capabilities are seams too (its `trace` and
    // `with` records); the target's own wins a name clash.
    let mut caps: Vec<(&String, &CapabilityDecl)> = table.capabilities.iter().collect();
    // #4116: the first-party `Idempotency`'s key parameter is a `Key` the call site has already
    // encoded, so what a record of its calls holds is a `String`.
    let mut text_keys: HashSet<&String> = HashSet::new();
    for (n, d) in flattened_platform_capabilities(unit_tables, resolved) {
        if !table.capabilities.contains_key(n) {
            if n == "Idempotency" {
                text_keys.insert(n);
            }
            caps.push((n, d));
        }
    }
    // #3892: a consumed context's services, whose `with`/`trace` records read
    // the `on call` parameters.
    let service_seams = consumed_service_seam_decls(
        unit_tables,
        &resolved.cross_context.consumed_contexts,
        &resolved.cross_context.aliases,
    );
    for (n, d) in &service_seams {
        if !table.capabilities.contains_key(n) {
            caps.push((n, d));
        }
    }
    for (cap_name, decl) in caps {
        for op in &decl.ops {
            let fields: Vec<RecordField> = op
                .params
                .iter()
                // #4111: a `Secret` an operation takes is not recorded: a case that traces the
                // call sees every other argument, and never the secret.
                .filter(|p| !call_record_omits_param(&resolved.types, &p.type_ref))
                .map(|p| RecordField {
                    annotations: Vec::new(),
                    replaces: None,
                    documentation: None,
                    trivia: Default::default(),
                    name: p.name.clone(),
                    type_ref: call_record_field_type(cap_name, op, &p.type_ref, &text_keys),
                    refinement: None,
                    init: None,
                    span: p.span,
                })
                .collect();
            let name = checker::call_record_type_name(cap_name, &op.name.name);
            resolved.types.insert(
                name.clone(),
                Arc::new(TypeDecl {
                    annotations: Vec::new(),
                    derives: Vec::new(),
                    derives_kw: None,
                    type_params: Vec::new(),
                    name: Ident {
                        name,
                        span: op.name.span,
                    },
                    body: TypeBody::Record(RecordBody {
                        trailing_comments: Default::default(),
                        fields,
                        span: op.name.span,
                    }),
                    documentation: None,
                    span: op.name.span,
                    trivia: Trivia::default(),
                    private: None,
                }),
            );
        }
    }
}

fn target_test_actors(table: Option<&UnitTable>) -> HashMap<String, bynk_syntax::ast::ActorDecl> {
    table.map(|t| t.actors.clone()).unwrap_or_default()
}

/// #2052 review: the context that publishes `event` to `target`'s
/// subscribers, resolved as the target's `from Events(E)` header resolves
/// `E`: the target's own declaration, else the one context among those it
/// consumes (`consumed`) that declares it. `Err` lists the candidates when
/// there is no unique one (none, or several). A same-named event in a context
/// the target does not consume is never a candidate.
pub fn event_publisher(
    target: &str,
    event: &str,
    unit_tables: &HashMap<String, UnitTable>,
    consumed: &[String],
) -> Result<String, Vec<String>> {
    if unit_tables
        .get(target)
        .is_some_and(|t| t.events.contains_key(event))
    {
        return Ok(target.to_string());
    }
    let mut owners: Vec<String> = consumed
        .iter()
        .filter(|c| c.as_str() != target)
        .filter(|c| {
            unit_tables
                .get(*c)
                .is_some_and(|t| t.events.contains_key(event))
        })
        .cloned()
        .collect();
    owners.sort();
    owners.dedup();
    match owners.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(owners),
    }
}

fn target_test_services(
    target: Option<&str>,
    unit_tables: &HashMap<String, UnitTable>,
    consumed: &[String],
) -> HashMap<String, checker::TestServiceSig> {
    use bynk_syntax::ast::ServiceProtocol;
    let Some((target, t)) = target.and_then(|n| unit_tables.get(n).map(|t| (n, t))) else {
        return HashMap::new();
    };
    // #2052: the events in the target's scope, its own and its consumed
    // contexts', for an events service's `bynk.test.event_not_subscribed`.
    let scope_events: std::collections::BTreeSet<String> = std::iter::once(target)
        .chain(consumed.iter().map(String::as_str))
        .filter_map(|u| unit_tables.get(u))
        .flat_map(|u| u.events.keys().cloned())
        .collect();
    t.services
        .iter()
        .map(|(name, decl)| {
            let protocol = match &decl.protocol {
                ServiceProtocol::Call => None,
                ServiceProtocol::Http => Some("http".to_string()),
                ServiceProtocol::Cron => Some("cron".to_string()),
                ServiceProtocol::Queue { .. } => Some("queue".to_string()),
                ServiceProtocol::WebSocket { .. } => Some("websocket".to_string()),
                ServiceProtocol::Events { .. } => Some("events".to_string()),
                ServiceProtocol::Email { .. } => Some("email".to_string()),
                ServiceProtocol::Tail => Some("tail".to_string()),
            };
            let handlers = decl
                .handlers
                .iter()
                .map(|h| checker::TestHandler {
                    kind: h.kind.clone(),
                    params: h.params.clone(),
                    by_clause: h.by_clause.clone(),
                    return_type: h.return_type.clone(),
                    span: h.span,
                })
                .collect();
            let (known_events, event_publisher) = match &decl.protocol {
                ServiceProtocol::Events {
                    event_type: TypeRef::Named(e),
                    ..
                } => (
                    scope_events.clone(),
                    Some(event_publisher(target, &e.name, unit_tables, consumed)),
                ),
                _ => (Default::default(), None),
            };
            let ws_frames = match &decl.protocol {
                ServiceProtocol::WebSocket {
                    in_type, out_type, ..
                } => Some((in_type.clone(), out_type.clone())),
                _ => None,
            };
            (
                name.clone(),
                checker::TestServiceSig {
                    protocol,
                    handlers,
                    known_events,
                    event_publisher,
                    ws_frames,
                },
            )
        })
        .collect()
}

/// #5253: the note for a `stub` of a capability a consumed adapter has but the target does not
/// reach: at `unit` the adapter is one seam, stubbed by its own capability.
fn unreached_adapter_note(
    target_name: &str,
    name: &str,
    consumed: &[String],
    unit_tables: &HashMap<String, UnitTable>,
) -> Option<String> {
    // An adapter whose own provider is given it: how the target reaches it.
    if let Some(owner) = consumed
        .iter()
        .find(|q| adapter_given_decl(std::slice::from_ref(*q), name, unit_tables).is_some())
    {
        return Some(format!(
            "`{name}` is reached through the adapter `{owner}`, not by `{target_name}` itself: at `unit` stub the adapter's own capability, or test the adapter in its own suite (`suite {owner}`); a case above `unit` runs the adapter's binding and takes the stub (a suite-level `stub` counts as `unit` while any case of its suite does)"
        ));
    }
    // An adapter that has it, which the target did not list.
    let owner = consumed.iter().find(|q| {
        unit_tables
            .get(*q)
            .is_some_and(|t| t.kind == Some(UnitKind::Adapter) && t.capabilities.contains_key(name))
    })?;
    Some(format!(
        "`{name}` is a capability of `{owner}`, which `{target_name}` consumes without naming it: list it (`consumes {owner} {{ {name} }}`) to stub and observe it"
    ))
}

/// #5253: the capability `name` as a seam of `target_name` at the `unit` tier, the one answer
/// `stub` and `expect … called` share: a capability the target declares, or flattens in from a
/// consumed adapter (`consumes bynk { Random }`). One reached only through an adapter's own
/// provider, or an adapter the target consumes without naming it, is not.
pub(crate) fn unit_seam_decl(
    target_name: &str,
    name: &str,
    consumed: &[String],
    unit_tables: &HashMap<String, UnitTable>,
) -> Option<CapabilityDecl> {
    let table = unit_tables.get(target_name)?;
    table
        .capabilities
        .get(name)
        .cloned()
        .or_else(|| {
            flattened_adapter_decls(unit_tables, &table.flattened_caps)
                .into_iter()
                .find(|(cap, _)| cap.as_str() == name)
                .map(|(_, decl)| decl.clone())
        })
        .or_else(|| consumed_context_capabilities(unit_tables, consumed).remove(name))
}

/// #5253: the capabilities of the contexts a target consumes (not adapters, whose capabilities
/// reach it only when it names them), which it names as `given Ctx.Cap` and a case stubs and
/// observes by the capability's own name. Sorted by name; the first context to declare one wins.
pub fn consumed_context_capabilities(
    unit_tables: &HashMap<String, UnitTable>,
    consumed: &[String],
) -> std::collections::BTreeMap<String, CapabilityDecl> {
    let mut out = std::collections::BTreeMap::new();
    for q in consumed {
        let Some(table) = unit_tables.get(q) else {
            continue;
        };
        if table.kind == Some(UnitKind::Adapter) {
            continue;
        }
        for (name, decl) in &table.capabilities {
            out.entry(name.clone()).or_insert_with(|| decl.clone());
        }
    }
    out
}

/// #5253: above `unit` a consumed adapter's real binding runs, and the capabilities its provider
/// is `given` come from the same test doubles the target's own seams do, so a `stub` of one reaches
/// the binding. The first consumed adapter whose providers are given `name` answers.
fn adapter_given_decl(
    consumed: &[String],
    name: &str,
    unit_tables: &HashMap<String, UnitTable>,
) -> Option<CapabilityDecl> {
    consumed.iter().find_map(|q| {
        let table = unit_tables.get(q)?;
        if table.kind != Some(UnitKind::Adapter) {
            return None;
        }
        table
            .providers
            .values()
            .any(|p| {
                p.given
                    .iter()
                    .any(|g| g.context.is_none() && g.name.name == name)
            })
            .then(|| {
                // The binding's own `given` takes the tier's test double, which only a first-party
                // platform capability has: one flattened from another adapter is not a seam here.
                let owner = table.flattened_caps.get(name)?;
                (owner == "bynk" || owner.starts_with("bynk."))
                    .then(|| unit_tables.get(owner)?.capabilities.get(name).cloned())
                    .flatten()
            })
            .flatten()
    })
}

/// The adapter capabilities a `flattened` map (capability to owning unit) names, sorted by name.
fn flattened_adapter_decls<'a>(
    unit_tables: &'a HashMap<String, UnitTable>,
    flattened: &HashMap<String, String>,
) -> Vec<(&'a String, &'a CapabilityDecl)> {
    let mut out: Vec<_> = flattened
        .iter()
        .filter_map(|(cap, owner)| {
            let t = unit_tables.get(owner)?;
            if t.kind != Some(UnitKind::Adapter) {
                return None;
            }
            t.capabilities.get_key_value(cap)
        })
        .collect();
    out.sort_by_key(|(cap, _)| cap.as_str());
    out
}

/// #291: the platform capabilities the target flattens in from a consumed
/// adapter (`consumes bynk { Logger }`) — seams of the unit under test, like
/// the capabilities it declares — with their declarations, sorted by name.
fn flattened_platform_capabilities<'a>(
    unit_tables: &'a HashMap<String, UnitTable>,
    resolved: &ResolvedCommons,
) -> Vec<(&'a String, &'a CapabilityDecl)> {
    flattened_adapter_decls(unit_tables, &resolved.cross_context.flattened_caps)
}

/// #291: a platform capability the target flattens in from a consumed
/// **adapter** (`bynk`'s `Logger`, by `consumes bynk { Logger }`) is a seam of
/// the unit under test too, so a test body may observe it (`expect Logger.info
/// called once`), as it may already `stub` it. A capability the target declares
/// itself wins on a name clash.
fn add_consumed_adapter_capabilities(
    map: &mut HashMap<String, checker::CapabilityInfo>,
    unit_tables: &HashMap<String, UnitTable>,
    resolved: &ResolvedCommons,
    tys: &Arc<Types>,
) {
    for (name, decl) in flattened_platform_capabilities(unit_tables, resolved) {
        if map.contains_key(name) {
            continue;
        }
        let ops = decl
            .ops
            .iter()
            .map(|op| build_capability_op_info(op, &resolved.types, tys))
            .collect();
        map.insert(
            name.clone(),
            checker::CapabilityInfo {
                name: name.clone(),
                ops,
                derived_from: None,
                tcp_mode: None,
            },
        );
    }
}

/// #3892: a consumed context's services as seams, one synthetic capability per
/// context named by what the target calls it (its alias, else its last path
/// segment, the key its surface double sits under in the test `deps`), with one
/// operation per service: the parameters and return type of its `on call`
/// handler. Observation (`expect Pay.authorise called …`), `with` and `trace`
/// read them as they read a capability's.
pub fn consumed_service_seam_decls(
    unit_tables: &HashMap<String, UnitTable>,
    consumed: &[String],
    aliases: &HashMap<String, String>,
) -> std::collections::BTreeMap<String, CapabilityDecl> {
    let mut out = std::collections::BTreeMap::new();
    for ctx in consumed {
        let Some(table) = unit_tables.get(ctx) else {
            continue;
        };
        if table.kind == Some(UnitKind::Adapter) || table.services.is_empty() {
            continue;
        }
        let mut names: Vec<String> = aliases
            .iter()
            .filter(|(_, q)| *q == ctx)
            .map(|(alias, _)| alias.clone())
            .collect();
        if names.is_empty() {
            names.push(ctx.rsplit('.').next().unwrap_or(ctx).to_string());
        }
        let mut ops: Vec<CapabilityOp> = table
            .services
            .values()
            .filter_map(|svc| {
                let h = svc.handlers.iter().find(|h| h.kind == HandlerKind::Call)?;
                Some(CapabilityOp {
                    name: svc.name.clone(),
                    type_params: Vec::new(),
                    params: h.params.clone(),
                    return_type: h.return_type.clone(),
                    annotations: Vec::new(),
                    documentation: None,
                    span: h.span,
                    trivia: Default::default(),
                })
            })
            .collect();
        ops.sort_by(|a, b| a.name.name.cmp(&b.name.name));
        for name in names {
            out.entry(name.clone()).or_insert_with(|| CapabilityDecl {
                name: Ident {
                    name: name.clone(),
                    span: Span::default(),
                },
                ops: ops.clone(),
                derived: None,
                documentation: None,
                span: Span::default(),
                trailing_comments: Vec::new(),
                trivia: Default::default(),
            });
        }
    }
    out
}

/// #3892: the seams of [`consumed_service_seam_decls`] as the observation
/// checker reads capabilities.
fn add_consumed_service_seams(
    map: &mut HashMap<String, checker::CapabilityInfo>,
    resolved: &ResolvedCommons,
    unit_tables: &HashMap<String, UnitTable>,
    tys: &Arc<Types>,
) {
    let cross = &resolved.cross_context;
    for (name, decl) in
        consumed_service_seam_decls(unit_tables, &cross.consumed_contexts, &cross.aliases)
    {
        let ops = decl
            .ops
            .iter()
            .map(|op| build_capability_op_info(op, &resolved.types, tys))
            .collect();
        map.entry(name.clone())
            .or_insert_with(|| checker::CapabilityInfo {
                name,
                ops,
                derived_from: None,
                tcp_mode: None,
            });
    }
}

/// #5253: the capabilities of the contexts the target consumes ([`consumed_context_capabilities`]),
/// as the observation checker reads them, so `expect Fees.fee called` accepts what `stub Fees.fee()`
/// does.
fn add_consumed_context_capabilities(
    map: &mut HashMap<String, checker::CapabilityInfo>,
    resolved: &ResolvedCommons,
    unit_tables: &HashMap<String, UnitTable>,
    tys: &Arc<Types>,
) {
    for (name, decl) in
        consumed_context_capabilities(unit_tables, &resolved.cross_context.consumed_contexts)
    {
        let ops = decl
            .ops
            .iter()
            .map(|op| build_capability_op_info(op, &resolved.types, tys))
            .collect();
        map.entry(name.clone())
            .or_insert_with(|| checker::CapabilityInfo {
                name,
                ops,
                derived_from: None,
                tcp_mode: None,
            });
    }
}

/// Type-check a test `case`/`property` body against the target unit's privileges,
/// returning the inferred `expr_types` map and the `Callee` classification
/// recorded alongside it. The **check** path feeds real diagnostic/ref sinks;
/// the **emit** path reuses it with throwaway sinks to give the case-body
/// lowering full type information (so collection kernels — notably
/// `trace(Cap.op)`'s `List[…]` methods — dispatch on the receiver's checked
/// type) *and* full `Callee` information (P6.21 review: the emit path's own
/// `callees` accumulator was previously built here and silently discarded —
/// `bynk-emit`'s `synthetic_typed_commons_for_target` never received it, so
/// `Callee::Intrinsic`/`Store`/etc. were never recorded for anything inside a
/// `.test.bynk` body, even though this function computed them correctly all
/// along).
#[allow(clippy::too_many_arguments)]
pub fn typecheck_case_body(
    target_name: &str,
    body: &Block,
    unit_span: Span,
    unit_tables: &HashMap<String, UnitTable>,
    resolved: &ResolvedCommons,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    // v0.119: bindings already in scope for the body — empty for a `case`, the
    // `run: List[Step]` binding for a history property.
    initial_scope: HashMap<String, checker::TyId>,
    tys: &Arc<Types>,
) -> (
    HashMap<ExprId, checker::TypedExpr>,
    HashMap<ExprId, checker::Callee>,
) {
    // The emitter has no use for the body's locals — a throwaway sink.
    typecheck_case_body_recording(
        target_name,
        body,
        unit_span,
        unit_tables,
        resolved,
        errors,
        refs,
        &mut LocalsSink::new(),
        initial_scope,
        tys,
    )
}

/// The capabilities of `target_name`: its own, and its consumed adapters'. A case has them in
/// scope, and (#3983) a suite helper's `given` names them; a consumed service's seam, which a case
/// stubs and observes but never calls as a capability, is not one.
pub fn target_capability_map(
    target_name: &str,
    unit_tables: &HashMap<String, UnitTable>,
    resolved: &ResolvedCommons,
    tys: &Arc<Types>,
) -> HashMap<String, checker::CapabilityInfo> {
    let mut capability_info_map: HashMap<String, checker::CapabilityInfo> = HashMap::new();
    if let Some(table) = unit_tables.get(target_name) {
        for (name, decl) in &table.capabilities {
            let ops = decl
                .ops
                .iter()
                .map(|op| build_capability_op_info(op, &resolved.types, tys))
                .collect();
            capability_info_map.insert(
                name.clone(),
                checker::CapabilityInfo {
                    name: name.clone(),
                    ops,
                    derived_from: crate::context_checks::derived_from(
                        decl,
                        &resolved.cross_context.flattened_caps,
                    ),
                    tcp_mode: crate::tcp_options::instance_mode(table.derived.get(name)),
                },
            );
        }
    }
    add_consumed_adapter_capabilities(&mut capability_info_map, unit_tables, resolved, tys);
    capability_info_map
}

/// [`typecheck_case_body`], recording the body's local bindings into `locals`
/// (#2517) so the language server can offer inline values inside a test.
#[allow(clippy::too_many_arguments)]
fn typecheck_case_body_recording(
    target_name: &str,
    body: &Block,
    unit_span: Span,
    unit_tables: &HashMap<String, UnitTable>,
    resolved: &ResolvedCommons,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    locals: &mut LocalsSink,
    initial_scope: HashMap<String, checker::TyId>,
    tys: &Arc<Types>,
) -> (
    HashMap<ExprId, checker::TypedExpr>,
    HashMap<ExprId, checker::Callee>,
) {
    let mut expr_types: HashMap<ExprId, checker::TypedExpr> = HashMap::new();
    let mut callees: HashMap<ExprId, checker::Callee> = HashMap::new();
    // Synthesise an Effect[Result[(), ValidationError]] return type as a
    // stand-in for Effect[Result[(), ExpectationError]]. v0.7 doesn't model an
    // explicit ExpectationError type — the runtime catches it instead.
    let synthetic_return = TypeRef::Effect(
        Box::new(TypeRef::Result(
            Box::new(TypeRef::Unit(unit_span)),
            Box::new(TypeRef::ValidationError(unit_span)),
            unit_span,
        )),
        unit_span,
    );

    // Capabilities of the target context, if any (so the test body can
    // call capabilities directly when targeting a context).
    let mut capability_info_map = target_capability_map(target_name, unit_tables, resolved, tys);
    add_consumed_service_seams(&mut capability_info_map, resolved, unit_tables, tys);
    add_consumed_context_capabilities(&mut capability_info_map, resolved, unit_tables, tys);

    // All declared capabilities are implicitly "given" inside a test body;
    // the test runner wires them via the mocked deps. We feed the same map
    // to both `capabilities` (in-scope) and `declared_capabilities`.
    let given_declared: Vec<String> = capability_info_map.keys().cloned().collect();

    let return_ty = checker::resolve_type_ref(&synthetic_return, &resolved.types, tys).unwrap();
    let return_ty_span = unit_span;
    // Test bodies record no hints (out of v0.27 scope) — a throwaway sink.
    let mut no_hints = HintSink::new();
    // Test bodies record no capability requirements either — muted sink.
    let mut no_requirements = RequirementSink::new();
    let _ = checker::check_body(
        resolved,
        body,
        return_ty,
        return_ty_span,
        initial_scope,
        checker::CapabilityCtx {
            expect_is_bindings: true,
            capabilities: capability_info_map.clone(),
            declared_capabilities: capability_info_map,
            given_remaining: given_declared.iter().cloned().collect(),
            given_used: HashSet::new(),
            given_entries: Vec::new(),
            given_anchor: None,
            agent_locks: unit_tables
                .get(target_name)
                .and_then(|t| t.agent_locks.clone()),
            ..Default::default()
        },
        target_test_services(
            Some(target_name),
            unit_tables,
            &resolved.cross_context.consumed_contexts,
        ),
        target_test_actors(unit_tables.get(target_name)),
        None,
        checker::CheckSinks {
            tys,
            expr_types: &mut expr_types,
            errors,
            refs,
            hints: &mut no_hints,
            locals,
            requirements: &mut no_requirements,
            callees: &mut callees,
        },
    );
    #[cfg(test)]
    crate::testkit::note_callees(target_name, callees.iter());
    (expr_types, callees)
}

/// #3108: prepare the literal D1 statements a test body recorded against the
/// schema of the target's migrations, as a production body's are.
fn check_d1_sql_sites(
    d1_sql: Option<&crate::d1_sql::D1Sql>,
    target_name: &str,
    unit_tables: &HashMap<String, UnitTable>,
    callees: &HashMap<ExprId, checker::Callee>,
    // The suite file's source, so an error can point inside the SQL literal.
    source: &str,
    errors: &mut Vec<CompileError>,
) {
    if let (Some(d1_sql), Some(table)) = (d1_sql, unit_tables.get(target_name)) {
        errors.extend(d1_sql.check_unit(target_name, table, callees, Some(source)));
    }
}

#[allow(clippy::too_many_arguments)]
fn check_test_case_body(
    target_name: &str,
    target_kind: UnitKind,
    suite_fns: SuiteItems<'_>,
    case: &Case,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    locals: &mut LocalsSink,
    tys: &Arc<Types>,
) -> HashMap<ExprId, checker::Callee> {
    let Some((mut resolved, _)) = build_privileged_resolved(
        target_name,
        unit_tables,
        unit_uses,
        unit_consumes,
        unit_consumes_aliases,
    ) else {
        return HashMap::new();
    };
    register_call_record_types(&mut resolved, target_name, unit_tables);
    add_suite_fns(&mut resolved, suite_fns);
    let _ = target_kind;
    let (_, case_callees) = typecheck_case_body_recording(
        target_name,
        &case.body,
        case.span,
        unit_tables,
        &resolved,
        errors,
        refs,
        locals,
        HashMap::new(),
        tys,
    );
    // Don't enforce return-type equality; the test runner discards the
    // tail expression and recovers success/failure from expectation outcome.
    // Don't enforce "every given used" — capabilities are implicitly
    // available in a test body.

    // v0.115: flag a `case` that merely restates a contract already declared at
    // the source (`bynk.contract.restated_by_test`) — an `expect` that is
    // α-equivalent to an `ensures` clause over the same bound arguments. The dev
    // guard and the runner attack already check it. Conservative: under-flagging
    // is acceptable, over-flagging is not.
    check_restated_contract(&case.body, &resolved, errors);
    crate::violates::check_violates_names(
        case,
        unit_tables,
        unit_uses,
        &[target_name.to_string()],
        errors,
    );
    case_callees
}

/// v0.115: within a test body (a `case`, or a `property`'s `for all` body), flag
/// an `expect` that re-states a contract's `ensures`. Fires only on the clearest
/// restatement: either a binding `let r = f(args)` (or `r <- f(args)`) of a
/// contracted free function's result followed by an `expect E`, or a direct
/// `expect E` that calls `f(args)` itself (the call stands for `result`, as if
/// it had been bound first). `E` must be α-equivalent to one of `f`'s `ensures`
/// predicates under the substitution `result → r` (or the call), `params →
/// args`. Syntactic — never semantic — so a merely-equivalent (but differently
/// written) test is not flagged.
fn check_restated_contract(
    body: &Block,
    resolved: &ResolvedCommons,
    errors: &mut Vec<CompileError>,
) {
    let contracted = |value| contracted_call(value, resolved);
    // Each locally-bound name → the contracted free function + call args it was
    // bound from (`let r = f(a, b)`).
    let mut bound: HashMap<String, (&FnDecl, &[Expr])> = HashMap::new();
    for stmt in &body.statements {
        let (name, value) = match stmt {
            Statement::Let(l) | Statement::EffectLet(l) => (&l.name.name, &l.value),
            _ => continue,
        };
        if let Some(found) = contracted(value) {
            bound.insert(name.clone(), found);
        }
    }
    'expects: for stmt in &body.statements {
        let Statement::Expect(e) = stmt else { continue };
        // The candidate `result` stand-ins: each bound name, and each contracted
        // call written directly inside the `expect`.
        let mut candidates: Vec<(Expr, &FnDecl, &[Expr])> = Vec::new();
        for (result_name, (f, args)) in &bound {
            candidates.push((
                Expr {
                    id: ExprId::SYNTHETIC,
                    kind: ExprKind::Ident(Ident {
                        name: result_name.clone(),
                        span: e.span,
                    }),
                    span: e.span,
                },
                f,
                args,
            ));
        }
        let mut direct: Vec<&Expr> = Vec::new();
        collect_contracted_calls(&e.value, &mut direct);
        for call in direct {
            if let Some((f, args)) = contracted(call) {
                candidates.push((call.clone(), f, args));
            }
        }
        for (result_expr, f, args) in &candidates {
            // subst: result → r (or the call), each param → its call argument.
            let mut subst: HashMap<&str, &Expr> = HashMap::new();
            subst.insert("result", result_expr);
            for (p, a) in f.params.iter().zip(args.iter()) {
                subst.insert(p.name.name.as_str(), a);
            }
            for c in &f.ensures {
                if expr_alpha_eq_subst(&c.predicate, &e.value, &subst) {
                    let FnName::Free(fname) = &f.name else {
                        continue;
                    };
                    errors.push(
                        CompileError::new(
                            "bynk.contract.restated_by_test",
                            e.span,
                            format!(
                                "this `expect` restates the `ensures {}` contract of `{}`, which is already checked at every call and by the runner",
                                c.name.name, fname.name
                            ),
                        )
                        .with_note(
                            "a contract is checked everywhere for free — delete the restating test, or keep a `case` only for a specific witnessed value",
                        ),
                    );
                    continue 'expects;
                }
            }
        }
    }
}

/// `f(args)` where `f` is a contracted free function called with its full arity.
fn contracted_call<'a>(
    value: &'a Expr,
    resolved: &'a ResolvedCommons,
) -> Option<(&'a FnDecl, &'a [Expr])> {
    if let ExprKind::Call {
        name: callee, args, ..
    } = &value.kind
        && let Some(f) = resolved.fns.get(&callee.name)
        && matches!(&f.name, FnName::Free(_))
        && !f.ensures.is_empty()
        && f.params.len() == args.len()
    {
        Some((f, args.as_slice()))
    } else {
        None
    }
}

/// The calls reachable through the operators a contract predicate can contain —
/// the places a direct `expect f(args) …` can name the call.
fn collect_contracted_calls<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
    match &e.kind {
        ExprKind::Call { .. } => out.push(e),
        ExprKind::Paren(x) | ExprKind::UnaryOp(_, x) => collect_contracted_calls(x, out),
        ExprKind::FieldAccess { receiver, .. } => collect_contracted_calls(receiver, out),
        ExprKind::BinOp(_, l, r) => {
            collect_contracted_calls(l, out);
            collect_contracted_calls(r, out);
        }
        ExprKind::Is { value, .. } => collect_contracted_calls(value, out),
        ExprKind::MethodCall { receiver, args, .. } => {
            collect_contracted_calls(receiver, out);
            for a in args {
                collect_contracted_calls(a, out);
            }
        }
        _ => {}
    }
}

/// Structural equality of two `is` patterns, ignoring spans. Bindings must carry
/// the same name (so a name used later in the predicate means the same thing on
/// both sides) and must not shadow a substituted name. Only the plain forms are
/// compared — wildcard, binding, literal, variant (positional and named
/// payloads, nested); anything else is unequal.
fn pattern_struct_eq(a: &Pattern, b: &Pattern, subst: &HashMap<&str, &Expr>) -> bool {
    match (a, b) {
        (Pattern::Wildcard(_), Pattern::Wildcard(_)) => true,
        (Pattern::Binding(x), Pattern::Binding(y)) => {
            x.name == y.name && !subst.contains_key(x.name.as_str())
        }
        (Pattern::Literal { value: x, .. }, Pattern::Literal { value: y, .. }) => x == y,
        (
            Pattern::Variant {
                type_name: ta,
                variant: va,
                bindings: ba,
                ..
            },
            Pattern::Variant {
                type_name: tb,
                variant: vb,
                bindings: bb,
                ..
            },
        ) => {
            ta.as_ref().map(|i| &i.name) == tb.as_ref().map(|i| &i.name)
                && va.name == vb.name
                && ba.len() == bb.len()
                && ba
                    .iter()
                    .zip(bb.iter())
                    .all(|(x, y)| match (&x.kind, &y.kind) {
                        (
                            PatternBindingKind::Positional { pattern: px },
                            PatternBindingKind::Positional { pattern: py },
                        ) => pattern_struct_eq(px, py, subst),
                        (
                            PatternBindingKind::Named {
                                field: fx,
                                pattern: px,
                            },
                            PatternBindingKind::Named {
                                field: fy,
                                pattern: py,
                            },
                        ) => fx.name == fy.name && pattern_struct_eq(px, py, subst),
                        _ => false,
                    })
        }
        _ => false,
    }
}

/// Structural (α-)equality of two predicate expressions, ignoring spans, where a
/// bare identifier in `pattern` that appears in `subst` must match the
/// corresponding substituted expression in `actual` (the rest compares by shape).
/// Deliberately conservative — only the operators/leaves a contract predicate can
/// contain are compared; anything unrecognised is unequal.
fn expr_alpha_eq_subst(pattern: &Expr, actual: &Expr, subst: &HashMap<&str, &Expr>) -> bool {
    if let ExprKind::Ident(id) = &pattern.kind
        && let Some(replacement) = subst.get(id.name.as_str())
    {
        return expr_struct_eq(replacement, actual);
    }
    match (&pattern.kind, &actual.kind) {
        (ExprKind::Ident(a), ExprKind::Ident(b)) => a.name == b.name,
        (ExprKind::IntLit { value: a, .. }, ExprKind::IntLit { value: b, .. }) => a == b,
        (ExprKind::BoolLit(a), ExprKind::BoolLit(b)) => a == b,
        (ExprKind::StrLit(a, ..), ExprKind::StrLit(b, ..)) => a == b,
        (ExprKind::Paren(a), _) => expr_alpha_eq_subst(a, actual, subst),
        (_, ExprKind::Paren(b)) => expr_alpha_eq_subst(pattern, b, subst),
        (ExprKind::BinOp(oa, la, ra), ExprKind::BinOp(ob, lb, rb)) => {
            oa == ob && expr_alpha_eq_subst(la, lb, subst) && expr_alpha_eq_subst(ra, rb, subst)
        }
        (ExprKind::UnaryOp(oa, a), ExprKind::UnaryOp(ob, b)) => {
            oa == ob && expr_alpha_eq_subst(a, b, subst)
        }
        (
            ExprKind::Is {
                value: va,
                pattern: pa,
            },
            ExprKind::Is {
                value: vb,
                pattern: pb,
            },
        ) => expr_alpha_eq_subst(va, vb, subst) && pattern_struct_eq(pa, pb, subst),
        (ExprKind::Some(a), ExprKind::Some(b))
        | (ExprKind::Ok(a), ExprKind::Ok(b))
        | (ExprKind::Err(a), ExprKind::Err(b)) => expr_alpha_eq_subst(a, b, subst),
        (ExprKind::None, ExprKind::None) => true,
        (
            ExprKind::FieldAccess {
                receiver: ra,
                field: fa,
            },
            ExprKind::FieldAccess {
                receiver: rb,
                field: fb,
            },
        ) => fa.name == fb.name && expr_alpha_eq_subst(ra, rb, subst),
        (
            ExprKind::MethodCall {
                receiver: ra,
                method: ma,
                args: aa,
                ..
            },
            ExprKind::MethodCall {
                receiver: rb,
                method: mb,
                args: ab,
                ..
            },
        ) => {
            ma.name == mb.name
                && aa.len() == ab.len()
                && expr_alpha_eq_subst(ra, rb, subst)
                && aa
                    .iter()
                    .zip(ab.iter())
                    .all(|(x, y)| expr_alpha_eq_subst(x, y, subst))
        }
        _ => false,
    }
}

/// Plain structural equality of two expressions ignoring spans — used to compare
/// a substituted argument against its use in the test predicate.
fn expr_struct_eq(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Ident(x), ExprKind::Ident(y)) => x.name == y.name,
        (ExprKind::IntLit { value: x, .. }, ExprKind::IntLit { value: y, .. }) => x == y,
        (ExprKind::BoolLit(x), ExprKind::BoolLit(y)) => x == y,
        (ExprKind::StrLit(x, ..), ExprKind::StrLit(y, ..)) => x == y,
        (ExprKind::Paren(x), _) => expr_struct_eq(x, b),
        (_, ExprKind::Paren(y)) => expr_struct_eq(a, y),
        (ExprKind::BinOp(oa, la, ra), ExprKind::BinOp(ob, lb, rb)) => {
            oa == ob && expr_struct_eq(la, lb) && expr_struct_eq(ra, rb)
        }
        (ExprKind::UnaryOp(oa, x), ExprKind::UnaryOp(ob, y)) => oa == ob && expr_struct_eq(x, y),
        (
            ExprKind::Call {
                name: na, args: aa, ..
            },
            ExprKind::Call {
                name: nb, args: ab, ..
            },
        ) => {
            na.name == nb.name
                && aa.len() == ab.len()
                && aa.iter().zip(ab.iter()).all(|(x, y)| expr_struct_eq(x, y))
        }
        (
            ExprKind::FieldAccess {
                receiver: ra,
                field: fa,
            },
            ExprKind::FieldAccess {
                receiver: rb,
                field: fb,
            },
        ) => fa.name == fb.name && expr_struct_eq(ra, rb),
        (
            ExprKind::MethodCall {
                receiver: ra,
                method: ma,
                args: aa,
                ..
            },
            ExprKind::MethodCall {
                receiver: rb,
                method: mb,
                args: ab,
                ..
            },
        ) => {
            ma.name == mb.name
                && aa.len() == ab.len()
                && expr_struct_eq(ra, rb)
                && aa.iter().zip(ab.iter()).all(|(x, y)| expr_struct_eq(x, y))
        }
        _ => false,
    }
}

/// v0.114: the recursion cap for property-binding generability (mirrors the
/// checker's `MOCK_DEPTH` for bare `Val`).
pub const PROP_GEN_DEPTH: u32 = 12;

/// Whether a `for all x: T` binding's type is refinement-generable: refined
/// types must not carry a `Cron` predicate or a `Matches` pattern the walk cannot honour (no
/// refinement-driven generator, #4121),
/// and sums/records must have every component recursively generable within the
/// depth cap. Mirrors the checker's `can_mock_bare`.
pub fn prop_binding_generable(
    ty: checker::TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    depth: u32,
    tys: &Arc<Types>,
) -> bool {
    if depth == 0 {
        return false;
    }
    match &*tys.get(ty) {
        checker::Ty::Base(_) => true,
        checker::Ty::Named { name, .. } => {
            let Some(decl) = types.get(name) else {
                return false;
            };
            match &decl.body {
                TypeBody::Refined { refinement, .. } | TypeBody::Opaque { refinement, .. } => {
                    !refinement_lacks_generator(refinement.as_ref())
                }
                // #3806: a refined collection is generable when its elements are, as the collection
                // is; the generator draws a count within the bound.
                TypeBody::RefinedCollection { shape, .. } => {
                    checker::resolve_type_ref(shape, types, tys)
                        .is_some_and(|t| prop_binding_generable(t, types, depth - 1, tys))
                }
                TypeBody::Sum(s) => s.variants.first().is_some_and(|v| {
                    v.payload.iter().all(|f| {
                        checker::resolve_type_ref(&f.type_ref, types, tys)
                            .is_some_and(|t| prop_binding_generable(t, types, depth - 1, tys))
                    })
                }),
                TypeBody::Record(r) => r.fields.iter().all(|f| {
                    // #2668: an inline `where Matches(…)` on a field is as
                    // ungenerable as a declared `Matches` type.
                    !refinement_lacks_generator(f.refinement.as_ref())
                        && checker::resolve_type_ref(&f.type_ref, types, tys)
                            .is_some_and(|t| prop_binding_generable(t, types, depth - 1, tys))
                }),
            }
        }
        // #4120: a collection or an option is generable when its elements are.
        // The empty collection, or `None`, ends a recursion through one (`Tree = { children:
        // List[Tree] }`), so an element out of depth does not refuse the type.
        checker::Ty::List(t) | checker::Ty::Set(t) | checker::Ty::Option(t) => {
            depth == 1 || prop_binding_generable(*t, types, depth - 1, tys)
        }
        checker::Ty::Map(k, v) => {
            depth == 1
                || (prop_binding_generable(*k, types, depth - 1, tys)
                    && prop_binding_generable(*v, types, depth - 1, tys))
        }
        _ => false,
    }
}

/// Whether a (field-inline) refinement has no refinement-driven generator: a `Cron`, or a
/// `Matches` pattern the walk cannot honour (#4121). `Val[T]` still pins every `Matches`,
/// `IsoDate` and `Cron` (`refinement_needs_pin`); a `for all` draws a `Matches` and an `IsoDate`.
fn refinement_lacks_generator(refinement: Option<&Refinement>) -> bool {
    refinement_pin_reason(refinement).is_some()
}

/// #4121: why a refinement cannot be drawn from, naming the construct, if it cannot.
fn refinement_pin_reason(refinement: Option<&Refinement>) -> Option<String> {
    refinement?.predicates.iter().find_map(|p| match &p.kind {
        PredKind::Cron => Some("a `Cron` refinement has no generator".to_string()),
        PredKind::Matches(pattern) => crate::regex_walk::unwalkable_reason(pattern).map(|why| {
            format!("`Matches(\"{pattern}\")` uses {why}, which a generator cannot honour")
        }),
        _ => None,
    })
}

/// #4121/#4120: the reason a `for all` binding's type cannot be generated, for the diagnostic,
/// with the path to the part that cannot be (`Order.lines: Slug: …`): the first construct
/// `prop_binding_generable` refuses.
pub fn prop_binding_pin_reason(
    ty: checker::TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    depth: u32,
    tys: &Arc<Types>,
) -> Option<String> {
    if depth == 0 {
        return None;
    }
    let component = |t: &bynk_syntax::ast::TypeRef| {
        checker::resolve_type_ref(t, types, tys)
            .and_then(|t| prop_binding_pin_reason(t, types, depth - 1, tys))
    };
    match &*tys.get(ty) {
        checker::Ty::Base(_) => None,
        checker::Ty::List(t) | checker::Ty::Set(t) | checker::Ty::Option(t) => {
            prop_binding_pin_reason(*t, types, depth - 1, tys)
        }
        checker::Ty::Map(k, v) => prop_binding_pin_reason(*k, types, depth - 1, tys)
            .or_else(|| prop_binding_pin_reason(*v, types, depth - 1, tys)),
        checker::Ty::Named { name, .. } => match &types.get(name)?.body {
            TypeBody::Refined { refinement, .. } | TypeBody::Opaque { refinement, .. } => {
                refinement_pin_reason(refinement.as_ref()).map(|why| format!("`{name}`: {why}"))
            }
            // #3806: what stops the collection's elements stops the refined collection.
            TypeBody::RefinedCollection { shape, .. } => {
                checker::resolve_type_ref(shape, types, tys)
                    .and_then(|t| prop_binding_pin_reason(t, types, depth - 1, tys))
                    .map(|why| format!("`{name}`: {why}"))
            }
            TypeBody::Sum(s) => s
                .variants
                .first()
                .and_then(|v| v.payload.iter().find_map(|f| component(&f.type_ref))),
            TypeBody::Record(r) => r.fields.iter().find_map(|f| {
                refinement_pin_reason(f.refinement.as_ref())
                    .or_else(|| component(&f.type_ref))
                    .map(|why| format!("`{name}.{}`: {why}", f.name.name))
            }),
        },
        _ => Some(format!("`{}` has no generator", ty.display(tys))),
    }
}

/// The refinement of a resolved refined/opaque named type, if any — used by the
/// conservative restates-refinement check.
fn named_refinement<'a>(
    ty: checker::TyId,
    types: &'a HashMap<String, Arc<TypeDecl>>,
    tys: &Arc<Types>,
) -> Option<&'a Refinement> {
    let node = tys.get(ty);
    let checker::Ty::Named { name, .. } = &*node else {
        return None;
    };
    match &types.get(name)?.body {
        TypeBody::Refined { refinement, .. } | TypeBody::Opaque { refinement, .. } => {
            refinement.as_ref()
        }
        _ => None,
    }
}

/// v0.114 (DECISION P), widened by #5261: does `pred` merely restate a refinement `bound_var`
/// already guarantees? A **conservative, syntactic** check: it fires only when the predicate is
/// exactly an end of the refinement over the bound variable, or the `&&` of such ends, never
/// guessing (under-flagging is acceptable; over-flagging is not). What it reads:
///
/// - an `Int` bound, as `v >= x` / `v > x - 1` for a lower end and `v <= x` / `v < x + 1` for an
///   upper one (the literal as evaluated), where `x` is an end `Positive` (1), `NonNegative` (0),
///   `InRange(lo, hi)` or `AtLeast(lo)` / `AtMost(hi)` declares;
/// - a length, the same four forms over `v.length()` against `MinLength`, `MaxLength`, `NonEmpty`
///   (a lower end of 1) and `Length` (both ends), and `v.length() == n` against `Length(n)`;
/// - `v != ""` against a refinement whose lower length end is 1 (`NonEmpty`, `MinLength(1)`);
/// - `A && B` when each of `A` and `B` is one of those.
///
/// One end alone counts, as `v > 0` alone does for `Positive`: it is implied by the refinement and
/// says nothing it does not. A weaker bound (`v <= 1001` over `InRange(1, 1000)`), a stronger one,
/// an off-by-one, an `||` and a mirrored comparison (`1 <= v`) are not restatements.
fn predicate_restates_refinement(pred: &Expr, bound_var: &str, refinement: &Refinement) -> bool {
    match &pred.kind {
        ExprKind::Paren(inner) => predicate_restates_refinement(inner, bound_var, refinement),
        ExprKind::BinOp(BinOp::And, left, right) => {
            predicate_restates_refinement(left, bound_var, refinement)
                && predicate_restates_refinement(right, bound_var, refinement)
        }
        ExprKind::BinOp(op, lhs, rhs) => comparison_restates(*op, lhs, rhs, bound_var, refinement),
        _ => false,
    }
}

/// An integer literal as evaluated, `-5` included.
fn int_literal(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::IntLit { value, .. } => Some(*value),
        ExprKind::UnaryOp(UnaryOp::Neg, inner) => match &inner.kind {
            ExprKind::IntLit { value, .. } => value.checked_neg(),
            _ => None,
        },
        ExprKind::Paren(inner) => int_literal(inner),
        _ => None,
    }
}

/// The ends a refinement declares, as `(lower ends, upper ends)`, over a value (`length: false`)
/// or over its length (`length: true`).
fn refinement_ends(refinement: &Refinement, length: bool) -> (Vec<i64>, Vec<i64>) {
    let mut lower = Vec::new();
    let mut upper = Vec::new();
    for p in &refinement.predicates {
        match (&p.kind, length) {
            (PredKind::Positive, false) => lower.push(1),
            (PredKind::NonNegative, false) => lower.push(0),
            (PredKind::InRange(lo, hi), false) => {
                lower.push(lo.value);
                upper.push(hi.value);
            }
            (PredKind::AtLeast(PredBound::Int(b)), false) => lower.push(b.value),
            (PredKind::AtMost(PredBound::Int(b)), false) => upper.push(b.value),
            (PredKind::MinLength(n), true) => lower.push(*n),
            (PredKind::MaxLength(n), true) => upper.push(*n),
            (PredKind::Length(n), true) => {
                lower.push(*n);
                upper.push(*n);
            }
            (PredKind::NonEmpty, true) => lower.push(1),
            _ => {}
        }
    }
    (lower, upper)
}

/// Whether the comparison `<subject> <op> <literal>` is exactly one end of `ends`.
fn comparison_is_an_end(op: BinOp, n: i64, ends: &(Vec<i64>, Vec<i64>)) -> bool {
    let (lower, upper) = ends;
    match op {
        BinOp::GtEq => lower.contains(&n),
        BinOp::Gt => n.checked_add(1).is_some_and(|x| lower.contains(&x)),
        BinOp::LtEq => upper.contains(&n),
        BinOp::Lt => n.checked_sub(1).is_some_and(|x| upper.contains(&x)),
        _ => false,
    }
}

/// One comparison `lhs op rhs` over the bound variable (or its `length()`) against `refinement`.
fn comparison_restates(
    op: BinOp,
    lhs: &Expr,
    rhs: &Expr,
    bound_var: &str,
    refinement: &Refinement,
) -> bool {
    let is_var = |e: &Expr| matches!(&e.kind, ExprKind::Ident(id) if id.name == bound_var);
    // `v.length()`: the bound variable's length, no arguments.
    let is_length = |e: &Expr| {
        matches!(&e.kind, ExprKind::MethodCall { receiver, method, args, .. }
            if method.name == "length" && args.is_empty() && is_var(receiver))
    };
    if is_var(lhs) {
        // `v != ""`: a string that is not empty restates a lower length end of 1.
        if op == BinOp::NotEq
            && let ExprKind::StrLit(s, ..) = &rhs.kind
        {
            return s.is_empty() && refinement_ends(refinement, true).0.contains(&1);
        }
        return int_literal(rhs)
            .is_some_and(|n| comparison_is_an_end(op, n, &refinement_ends(refinement, false)));
    }
    if is_length(lhs) {
        let ends = refinement_ends(refinement, true);
        let Some(n) = int_literal(rhs) else {
            return false;
        };
        // `v.length() == n` restates `Length(n)`, whose two ends are both `n`.
        if op == BinOp::Eq {
            return ends.0.contains(&n) && ends.1.contains(&n);
        }
        return comparison_is_an_end(op, n, &ends);
    }
    false
}

/// v0.119 (DECISION D): which state-projection rewrite maps a history predicate
/// back into the space an `invariant` / `transition` is written in.
#[derive(Clone, Copy)]
enum HistoryRestate {
    /// An `invariant` reads bare state fields: `s.new.F` ≡ `F`.
    Invariant,
    /// A `transition` reads `old` / `new`: `s.old` ≡ `old`, `s.new` ≡ `new`.
    Transition,
}

/// `Some(field)` when `e` is `s.new.<field>` (the reached-state projection an
/// invariant-restating history predicate uses).
fn as_new_field<'a>(e: &'a Expr, s: &str) -> Option<&'a str> {
    let ExprKind::FieldAccess { receiver, field } = &e.kind else {
        return None;
    };
    let ExprKind::FieldAccess {
        receiver: inner,
        field: which,
    } = &receiver.kind
    else {
        return None;
    };
    let ExprKind::Ident(id) = &inner.kind else {
        return None;
    };
    (id.name == s && which.name == "new").then_some(field.name.as_str())
}

/// `Some("old"|"new")` when `e` is `s.old` / `s.new` (the step projections a
/// transition-restating history predicate uses).
fn as_step_root<'a>(e: &'a Expr, s: &str) -> Option<&'a str> {
    let ExprKind::FieldAccess { receiver, field } = &e.kind else {
        return None;
    };
    let ExprKind::Ident(id) = &receiver.kind else {
        return None;
    };
    (id.name == s && (field.name == "old" || field.name == "new")).then_some(field.name.as_str())
}

/// Conservative, span-insensitive structural match (DECISION D): does the history
/// predicate `body` (over the step binding `s`) restate the declared predicate
/// `decl`, modulo the `mode` state-projection rewrite? Under-flags by design — any
/// construct not modelled here compares unequal, so a valid test is never blocked.
///
/// `bound` holds the names `decl`'s own patterns bind (#5745). A bare name in `decl` that is one of
/// them may not be the state field, so the invariant rewrite leaves it alone.
fn history_pred_matches(
    body: &Expr,
    s: &str,
    decl: &Expr,
    mode: HistoryRestate,
    bound: &HashSet<String>,
) -> bool {
    // Leaf equivalences the rewrite establishes.
    match mode {
        HistoryRestate::Invariant => {
            if let (Some(f), ExprKind::Ident(id)) = (as_new_field(body, s), &decl.kind) {
                return f == id.name && !bound.contains(f);
            }
        }
        HistoryRestate::Transition => {
            if let (Some(root), ExprKind::Ident(id)) = (as_step_root(body, s), &decl.kind) {
                return root == id.name;
            }
        }
    }
    match (&body.kind, &decl.kind) {
        (ExprKind::Paren(x), _) => history_pred_matches(x, s, decl, mode, bound),
        (_, ExprKind::Paren(y)) => history_pred_matches(body, s, y, mode, bound),
        (ExprKind::IntLit { value: x, .. }, ExprKind::IntLit { value: y, .. }) => x == y,
        (ExprKind::BoolLit(x), ExprKind::BoolLit(y)) => x == y,
        (ExprKind::StrLit(x, ..), ExprKind::StrLit(y, ..)) => x == y,
        (ExprKind::Ident(x), ExprKind::Ident(y)) => x.name == y.name,
        (ExprKind::None, ExprKind::None) => true,
        (ExprKind::Some(x), ExprKind::Some(y)) => history_pred_matches(x, s, y, mode, bound),
        (ExprKind::UnaryOp(o1, x), ExprKind::UnaryOp(o2, y)) => {
            o1 == o2 && history_pred_matches(x, s, y, mode, bound)
        }
        // #2018: `x is Variant` — a transition over an enum state (`old.status is
        // Closed implies new.status is Closed`) is written with `is`.
        (
            ExprKind::Is {
                value: v1,
                pattern: p1,
            },
            ExprKind::Is {
                value: v2,
                pattern: p2,
            },
        ) => history_pattern_matches(p1, p2) && history_pred_matches(v1, s, v2, mode, bound),
        (ExprKind::BinOp(o1, l1, r1), ExprKind::BinOp(o2, l2, r2)) => {
            o1 == o2
                && history_pred_matches(l1, s, l2, mode, bound)
                && history_pred_matches(r1, s, r2, mode, bound)
        }
        (
            ExprKind::FieldAccess {
                receiver: r1,
                field: f1,
            },
            ExprKind::FieldAccess {
                receiver: r2,
                field: f2,
            },
        ) => f1.name == f2.name && history_pred_matches(r1, s, r2, mode, bound),
        (
            ExprKind::MethodCall {
                receiver: r1,
                method: m1,
                args: a1,
                ..
            },
            ExprKind::MethodCall {
                receiver: r2,
                method: m2,
                args: a2,
                ..
            },
        ) => {
            m1.name == m2.name
                && a1.len() == a2.len()
                && history_pred_matches(r1, s, r2, mode, bound)
                && a1
                    .iter()
                    .zip(a2)
                    .all(|(x, y)| history_pred_matches(x, s, y, mode, bound))
        }
        (
            ExprKind::Call {
                name: n1, args: a1, ..
            },
            ExprKind::Call {
                name: n2, args: a2, ..
            },
        ) => {
            n1.name == n2.name
                && a1.len() == a2.len()
                && a1
                    .iter()
                    .zip(a2)
                    .all(|(x, y)| history_pred_matches(x, s, y, mode, bound))
        }
        _ => false,
    }
}

/// #2018: span-insensitive equality of the pattern in an `is` test, for
/// [`history_pred_matches`]. Conservative like the rest of the restate check: two
/// patterns are equal when they are written alike, with the same alternatives in
/// the same order, the same payload form and the same bound names (#5745). A
/// `where` refinement always compares unequal.
fn history_pattern_matches(a: &Pattern, b: &Pattern) -> bool {
    let all = |xs: &[Pattern], ys: &[Pattern]| {
        xs.len() == ys.len()
            && xs
                .iter()
                .zip(ys)
                .all(|(x, y)| history_pattern_matches(x, y))
    };
    match (a, b) {
        (Pattern::Wildcard(_), Pattern::Wildcard(_)) => true,
        (Pattern::Binding(x), Pattern::Binding(y)) => x.name == y.name,
        (Pattern::Literal { value: x, .. }, Pattern::Literal { value: y, .. }) => x == y,
        (Pattern::Range(x), Pattern::Range(y)) => x.lo == y.lo && x.hi == y.hi,
        (Pattern::Or(xs, _), Pattern::Or(ys, _)) => all(xs, ys),
        (
            Pattern::As {
                inner: i1,
                name: n1,
                ..
            },
            Pattern::As {
                inner: i2,
                name: n2,
                ..
            },
        ) => n1.name == n2.name && history_pattern_matches(i1, i2),
        (
            Pattern::List {
                elems: e1,
                rest: r1,
                ..
            },
            Pattern::List {
                elems: e2,
                rest: r2,
                ..
            },
        ) => {
            let rest = |r: &Option<ListRest>| {
                r.as_ref()
                    .map(|r| r.binder.as_ref().map(|b| b.name.clone()))
            };
            rest(r1) == rest(r2) && all(e1, e2)
        }
        (
            Pattern::Record {
                type_name: t1,
                fields: f1,
                ..
            },
            Pattern::Record {
                type_name: t2,
                fields: f2,
                ..
            },
        ) => {
            t1.name == t2.name
                && f1.len() == f2.len()
                && f1.iter().zip(f2).all(|((n1, p1), (n2, p2))| {
                    n1.name == n2.name
                        && match (p1, p2) {
                            (None, None) => true,
                            (Some(p1), Some(p2)) => history_pattern_matches(p1, p2),
                            _ => false,
                        }
                })
        }
        (
            Pattern::Variant {
                type_name: t1,
                variant: v1,
                bindings: b1,
                ..
            },
            Pattern::Variant {
                type_name: t2,
                variant: v2,
                bindings: b2,
                ..
            },
        ) => {
            v1.name == v2.name
                && t1.as_ref().map(|t| &t.name) == t2.as_ref().map(|t| &t.name)
                && b1.len() == b2.len()
                && b1.iter().zip(b2).all(|(x, y)| {
                    let field = |b: &PatternBinding| match &b.kind {
                        PatternBindingKind::Positional { .. } => None,
                        PatternBindingKind::Named { field, .. } => Some(field.name.clone()),
                    };
                    field(x) == field(y) && history_pattern_matches(x.pattern(), y.pattern())
                })
        }
        _ => false,
    }
}

/// Whether the history predicate `body` restates the declared predicate `decl`
/// ([`history_pred_matches`]). A declaration whose own pattern binds `s`, `old` or
/// `new` compares unequal: the rewrite reads those names as the step's.
fn history_restates(body: &Expr, s: &str, decl: &Expr, mode: HistoryRestate) -> bool {
    let mut bound = HashSet::new();
    walk_expr_tree(decl, &mut |e| {
        if let ExprKind::Is { pattern, .. } = &e.kind {
            bound.extend(pattern.bound_names().iter().map(|n| n.name.clone()));
        }
    });
    ![s, "old", "new"].iter().any(|n| bound.contains(*n))
        && history_pred_matches(body, s, decl, mode, &bound)
}

/// v0.119 (DECISION D): a history property that merely restates a snapshot/step
/// invariant is redundant — the driver only commits states the invariants already
/// admit. Recognise the canonical shape `for all run: History[A] { expect
/// run.all((s) => P) }` (or `.any`) whose `P` α-matches a declared
/// `invariant` (over `s.new`) or `transition` (over `s.old`/`s.new`). Returns the
/// body span to flag. Conservative — near-duplicates slip through by design.
fn history_restates_invariant(prop: &PropertyDecl, run_var: &str, agent: &AgentDecl) -> bool {
    let [stmt] = prop.forall.body.statements.as_slice() else {
        return false;
    };
    let Statement::Expect(e) = stmt else {
        return false;
    };
    // `run.all((s) => P)` / `run.any((s) => P)`.
    let ExprKind::MethodCall {
        receiver,
        method,
        args,
        ..
    } = &e.value.kind
    else {
        return false;
    };
    if method.name != "all" && method.name != "any" {
        return false;
    }
    let ExprKind::Ident(recv) = &receiver.kind else {
        return false;
    };
    if recv.name != run_var {
        return false;
    }
    let [arg] = args.as_slice() else {
        return false;
    };
    let ExprKind::Lambda(lam) = &arg.kind else {
        return false;
    };
    let [param] = lam.params.as_slice() else {
        return false;
    };
    let s = &param.name.name;
    agent
        .invariants
        .iter()
        .any(|inv| history_restates(&lam.body, s, &inv.predicate, HistoryRestate::Invariant))
        || agent
            .transitions
            .iter()
            .any(|tr| history_restates(&lam.body, s, &tr.predicate, HistoryRestate::Transition))
}

/// v0.119 (ADR 0155): the synthetic type names a `History[Agent]` binding
/// registers — a call sum, a step record, and a state record — all keyed off the
/// agent name so distinct agents never collide.
fn history_call_type_name(agent: &str) -> String {
    format!("__History_{agent}_Call")
}
fn history_step_type_name(agent: &str) -> String {
    format!("__History_{agent}_Step")
}
fn history_state_type_name(agent: &str) -> String {
    format!("__History_{agent}_State")
}

/// The `.call` variant tag for a handler: the handler name with its first letter
/// upper-cased (`spend` → `Spend`, `topUp` → `TopUp`). The reader matches this
/// with `is` / `match` (`s.call is Spend`).
pub fn history_variant_name(handler: &str) -> String {
    let mut chars = handler.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => handler.to_string(),
    }
}

/// The agent's drivable `on call` handlers — the ones a history sequences. Other
/// handler kinds (`http`/`cron`/`message`/`open`/`close`) are not RPC entry points
/// and are never part of a generated call-history.
pub fn history_handlers(agent: &AgentDecl) -> Vec<&Handler> {
    agent
        .handlers
        .iter()
        .filter(|h| matches!(h.kind, HandlerKind::Call) && h.method_name.is_some())
        .collect()
}

/// v0.119 (testing track slice 7, ADR 0155): type-check a `for all run:
/// History[Agent]` binding. The subject is a *run* of the agent — a generated,
/// driven call-history — bound as an ordinary `List[Step]`. Validates the
/// DECISION-B rules (agent-only, every handler parameter generable), registers the
/// synthetic call-sum / step / state record types into `resolved.types` so the
/// predicate's `List` + value surface (`.call is …`, `.old`/`.new`, `.accepted`)
/// type-checks, and returns the bound `List[Step]` type.
pub fn check_history_binding(
    inner: &TypeRef,
    span: Span,
    resolved: &mut ResolvedCommons,
    refs: &mut RefSink,
    tys: &Arc<Types>,
) -> Result<checker::Ty, CompileError> {
    // DECISION B: only an agent has handlers to sequence and reachable states to
    // observe. `History[Value]` / `History[List[…]]` is `not_an_agent`.
    let TypeRef::Named(agent_id) = inner else {
        return Err(CompileError::new(
            "bynk.history.not_an_agent",
            span,
            format!(
                "`for all` cannot generate `History[{}]` — only an agent has handlers to sequence",
                ts_type_ref_display(inner)
            ),
        )
        .with_note("generate a driven call-history over an agent: `for all run: History[Agent]`"));
    };
    let Some(agent) = resolved.agents.get(&agent_id.name).cloned() else {
        return Err(CompileError::new(
            "bynk.history.not_an_agent",
            span,
            format!(
                "`for all run: History[{}]` names `{}`, which is not an agent in scope",
                agent_id.name, agent_id.name
            ),
        )
        .with_note(
            "only an agent (with handlers and reachable state) can be driven as a history",
        ));
    };
    refs.record(agent_id.span, SymbolKind::Type, &agent_id.name);

    let handlers = history_handlers(&agent);
    // DECISION B: the agent must be *drivable* — every handler parameter must be
    // refinement-generable (the same rule a value `for all` binding obeys), else
    // the runner cannot synthesise a call.
    for h in &handlers {
        for p in &h.params {
            let generable = checker::resolve_type_ref(&p.type_ref, &resolved.types, tys)
                .is_some_and(|t| prop_binding_generable(t, &resolved.types, PROP_GEN_DEPTH, tys));
            if !generable {
                return Err(CompileError::new(
                    "bynk.history.not_generable",
                    span,
                    format!(
                        "`History[{}]` cannot be driven — handler `{}`'s parameter `{}: {}` is not generable (e.g. a `Cron` refinement)",
                        agent_id.name,
                        h.method_name.as_ref().map(|m| m.name.as_str()).unwrap_or(""),
                        p.name.name,
                        ts_type_ref_display(&p.type_ref),
                    ),
                )
                .with_note(
                    "every handler parameter must be refinement-generable for the run to be seeded",
                ));
            }
        }
    }

    // Register the synthetic types (mirrors `register_call_record_types`). The
    // driver returns plain objects of exactly these shapes; the checker sees them
    // as ordinary record/sum types so `is`, field access, and `implies` apply
    // unchanged (the typed-step shape resolving the track's open question).
    let state_name = history_state_type_name(&agent_id.name);
    let call_name = history_call_type_name(&agent_id.name);
    let step_name = history_step_type_name(&agent_id.name);

    // `<Agent>State` — the agent's `Cell` fields, exactly as the emitted state
    // record (so `.old.balance` / `.new.balance` read a reached state).
    let state_fields: Vec<RecordField> = agent
        .store_fields
        .iter()
        .filter(|f| f.kind.head.name == "Cell" && f.kind.args.len() == 1)
        .map(|f| RecordField {
            annotations: Vec::new(),
            replaces: None,
            documentation: None,
            trivia: Default::default(),
            name: f.name.clone(),
            type_ref: f.kind.args[0].clone(),
            refinement: None,
            init: None,
            span: f.span,
        })
        .collect();
    resolved.types.insert(
        state_name.clone(),
        Arc::new(TypeDecl {
            annotations: Vec::new(),
            derives: Vec::new(),
            derives_kw: None,
            type_params: Vec::new(),
            name: Ident {
                name: state_name.clone(),
                span,
            },
            body: TypeBody::Record(RecordBody {
                trailing_comments: Default::default(),
                fields: state_fields,
                span,
            }),
            documentation: None,
            span,
            trivia: Trivia::default(),
            private: None,
        }),
    );

    // `.call` — a sum over the agent's handlers, each variant carrying the
    // handler's generated arguments (`Spend { amount }`, `TopUp { amount }`).
    let variants: Vec<Variant> = handlers
        .iter()
        .map(|h| {
            let hname = h.method_name.as_ref().expect("call handler has a name");
            Variant {
                annotations: Vec::new(),
                documentation: None,
                trivia: Default::default(),
                name: Ident {
                    name: history_variant_name(&hname.name),
                    span: hname.span,
                },
                payload: h
                    .params
                    .iter()
                    .map(|p| VariantField {
                        annotations: Vec::new(),
                        documentation: None,
                        name: p.name.clone(),
                        type_ref: p.type_ref.clone(),
                        span: p.span,
                    })
                    .collect(),
                span: hname.span,
            }
        })
        .collect();
    resolved.types.insert(
        call_name.clone(),
        Arc::new(TypeDecl {
            annotations: Vec::new(),
            derives: Vec::new(),
            derives_kw: None,
            type_params: Vec::new(),
            name: Ident {
                name: call_name.clone(),
                span,
            },
            body: TypeBody::Sum(SumBody {
                trailing_comments: Default::default(),
                variants,
                embeds: Vec::new(),
                span,
            }),
            documentation: None,
            span,
            trivia: Trivia::default(),
            private: None,
        }),
    );

    // A `Step` — the driven edge: which call ran (`.call`), whether it committed
    // (`.accepted`), and the committed `old` → `new` state pair.
    let step_fields = vec![
        RecordField {
            annotations: Vec::new(),
            replaces: None,
            documentation: None,
            trivia: Default::default(),
            name: Ident {
                name: "call".to_string(),
                span,
            },
            type_ref: TypeRef::Named(Ident {
                name: call_name.clone(),
                span,
            }),
            refinement: None,
            init: None,
            span,
        },
        RecordField {
            annotations: Vec::new(),
            replaces: None,
            documentation: None,
            trivia: Default::default(),
            name: Ident {
                name: "accepted".to_string(),
                span,
            },
            type_ref: TypeRef::Base(BaseType::Bool, span),
            refinement: None,
            init: None,
            span,
        },
        RecordField {
            annotations: Vec::new(),
            replaces: None,
            documentation: None,
            trivia: Default::default(),
            name: Ident {
                name: "old".to_string(),
                span,
            },
            type_ref: TypeRef::Named(Ident {
                name: state_name.clone(),
                span,
            }),
            refinement: None,
            init: None,
            span,
        },
        RecordField {
            annotations: Vec::new(),
            replaces: None,
            documentation: None,
            trivia: Default::default(),
            name: Ident {
                name: "new".to_string(),
                span,
            },
            type_ref: TypeRef::Named(Ident {
                name: state_name.clone(),
                span,
            }),
            refinement: None,
            init: None,
            span,
        },
    ];
    resolved.types.insert(
        step_name.clone(),
        Arc::new(TypeDecl {
            annotations: Vec::new(),
            derives: Vec::new(),
            derives_kw: None,
            type_params: Vec::new(),
            name: Ident {
                name: step_name.clone(),
                span,
            },
            body: TypeBody::Record(RecordBody {
                trailing_comments: Default::default(),
                fields: step_fields,
                span,
            }),
            documentation: None,
            span,
            trivia: Trivia::default(),
            private: None,
        }),
    );

    Ok(checker::Ty::List(tys.intern(checker::Ty::Named {
        name: step_name,
        kind: checker::NamedKind::Record,
        args: Vec::new(),
    })))
}

/// v0.114: type-check a generative `property` — its `for all` bindings, the
/// optional `where` filter, and the predicate body — in the target's privileged
/// view. Bindings type each `x: T`; `where`/`expect` predicates type as pure
/// `Bool`; each binding's `T` must be refinement-generable (agents are rejected;
/// a `Matches` type must pin); and the body is flagged if it merely restates a
/// refinement (DECISION P). v0.119: a `for all run: History[Agent]` binding is a
/// driven call-history (the history rung — see [`check_history_binding`]).
#[allow(clippy::too_many_arguments)]
fn check_property_body(
    target_name: &str,
    target_kind: UnitKind,
    suite_fns: SuiteItems<'_>,
    prop: &PropertyDecl,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
    errors: &mut Vec<CompileError>,
    refs: &mut RefSink,
    locals: &mut LocalsSink,
    tys: &Arc<Types>,
    d1_sql: Option<&crate::d1_sql::D1Sql>,
    source: &str,
) {
    let Some((mut resolved, _)) = build_privileged_resolved(
        target_name,
        unit_tables,
        unit_uses,
        unit_consumes,
        unit_consumes_aliases,
    ) else {
        return;
    };
    register_call_record_types(&mut resolved, target_name, unit_tables);
    add_suite_fns(&mut resolved, suite_fns);
    let _ = target_kind;

    // Bind each `for all x: T` into the predicate scope, checking generability.
    let mut binding_scope: HashMap<String, checker::TyId> = HashMap::new();
    let mut binding_types: Vec<(String, Option<checker::TyId>)> = Vec::new();
    // v0.119: the single `History[Agent]` binding (run-var, agent), for the
    // post-body `restates_invariant` check (DECISION D).
    let mut history_binding: Option<(String, AgentDecl)> = None;
    for b in &prop.forall.bindings {
        // v0.119 (ADR 0155): `for all run: History[Agent]` — the history rung. A
        // driven call-history, bound as an ordinary `List[Step]`.
        if let TypeRef::History(inner, hspan) = &b.type_ref {
            match check_history_binding(inner, *hspan, &mut resolved, refs, tys) {
                Ok(step_ty) => {
                    if let TypeRef::Named(agent_id) = &**inner
                        && let Some(agent) = resolved.agents.get(&agent_id.name)
                    {
                        history_binding = Some((b.name.name.clone(), AgentDecl::clone(agent)));
                    }
                    binding_scope.insert(b.name.name.clone(), tys.intern(step_ty.clone()));
                    binding_types.push((b.name.name.clone(), Some(tys.intern(step_ty))));
                }
                Err(err) => {
                    errors.push(err);
                    binding_types.push((b.name.name.clone(), None));
                    // #1708: rejected, but still in scope (error-typed), so
                    // its uses in the body do not echo as unknown names.
                    binding_scope.insert(b.name.name.clone(), tys.intern(checker::Ty::Error));
                }
            }
            continue;
        }
        // Agents are not a value type — a fabricated state that satisfies every
        // invariant need not be reachable (DECISION P); reject up front.
        if let TypeRef::Named(id) = &b.type_ref
            && resolved.agents.contains_key(&id.name)
        {
            errors.push(
                CompileError::new(
                    "bynk.val.agent_not_generable",
                    b.type_ref.span(),
                    format!(
                        "`for all {}: {}` cannot generate an agent — a fabricated agent state need not be reachable",
                        b.name.name, id.name
                    ),
                )
                .with_note(
                    "generate behaviour over an agent via handler sequences (the history rung), not fabricated states",
                ),
            );
            binding_types.push((b.name.name.clone(), None));
            // #1708: rejected, but still in scope (error-typed), so
            // its uses in the body do not echo as unknown names.
            binding_scope.insert(b.name.name.clone(), tys.intern(checker::Ty::Error));
            continue;
        }
        let ty = match checker::resolve_type_ref(&b.type_ref, &resolved.types, tys) {
            Some(t) => {
                record_type_refs_in_property(&b.type_ref, &resolved, refs);
                t
            }
            None => {
                errors.push(CompileError::new(
                    "bynk.val.unknown_type",
                    b.type_ref.span(),
                    format!(
                        "`for all {}: {}` names a type that does not resolve",
                        b.name.name,
                        ts_type_ref_display(&b.type_ref)
                    ),
                ));
                binding_types.push((b.name.name.clone(), None));
                // #1708: rejected, but still in scope (error-typed), so
                // its uses in the body do not echo as unknown names.
                binding_scope.insert(b.name.name.clone(), tys.intern(checker::Ty::Error));
                continue;
            }
        };
        if !prop_binding_generable(ty, &resolved.types, PROP_GEN_DEPTH, tys) {
            errors.push(
                CompileError::new(
                    "bynk.val.needs_pin",
                    b.type_ref.span(),
                    format!(
                        "`for all {}: {}` cannot generate a value{}; a property cannot bind it",
                        b.name.name,
                        ts_type_ref_display(&b.type_ref),
                        prop_binding_pin_reason(ty, &resolved.types, PROP_GEN_DEPTH, tys)
                            .map_or_else(String::new, |why| format!(": {why}"))
                    ),
                )
                .with_note("supply the witness in a `case` with a pinned `Val[T](...)` instead"),
            );
        }
        binding_scope.insert(b.name.name.clone(), ty);
        binding_types.push((b.name.name.clone(), Some(ty)));
    }

    // Type the `where`/body predicates in the target's privileged view with the
    // bindings in scope — mirroring the `case` body context.
    let mut expr_types: HashMap<ExprId, checker::TypedExpr> = HashMap::new();
    let mut callees: HashMap<ExprId, checker::Callee> = HashMap::new();
    let unit_span = prop.span;
    let synthetic_return = TypeRef::Effect(
        Box::new(TypeRef::Result(
            Box::new(TypeRef::Unit(unit_span)),
            Box::new(TypeRef::ValidationError(unit_span)),
            unit_span,
        )),
        unit_span,
    );
    let mut capability_info_map: HashMap<String, checker::CapabilityInfo> = HashMap::new();
    if let Some(table) = unit_tables.get(target_name) {
        for (name, decl) in &table.capabilities {
            let ops = decl
                .ops
                .iter()
                .map(|op| build_capability_op_info(op, &resolved.types, tys))
                .collect();
            capability_info_map.insert(
                name.clone(),
                checker::CapabilityInfo {
                    name: name.clone(),
                    ops,
                    derived_from: crate::context_checks::derived_from(
                        decl,
                        &resolved.cross_context.flattened_caps,
                    ),
                    tcp_mode: crate::tcp_options::instance_mode(table.derived.get(name)),
                },
            );
        }
    }
    add_consumed_adapter_capabilities(&mut capability_info_map, unit_tables, &resolved, tys);
    add_consumed_service_seams(&mut capability_info_map, &resolved, unit_tables, tys);
    let given_declared: Vec<String> = capability_info_map.keys().cloned().collect();
    let return_ty = checker::resolve_type_ref(&synthetic_return, &resolved.types, tys).unwrap();
    let return_ty_span = prop.span;
    let mut no_hints = HintSink::new();
    let mut no_requirements = RequirementSink::new();
    // The optional `where` filter is checked first (against `Bool`), sharing
    // `check_body`'s `Ctx` with the body below; the body is the one predicate
    // surface: `expect`s self-check as `Bool`.
    let _ = checker::check_body(
        &resolved,
        &prop.forall.body,
        return_ty,
        return_ty_span,
        binding_scope,
        checker::CapabilityCtx {
            capabilities: capability_info_map.clone(),
            declared_capabilities: capability_info_map,
            given_remaining: given_declared.iter().cloned().collect(),
            given_used: HashSet::new(),
            given_entries: Vec::new(),
            given_anchor: None,
            ..Default::default()
        },
        target_test_services(
            Some(target_name),
            unit_tables,
            &resolved.cross_context.consumed_contexts,
        ),
        target_test_actors(unit_tables.get(target_name)),
        prop.forall.where_pred.as_ref(),
        checker::CheckSinks {
            tys,
            expr_types: &mut expr_types,
            errors,
            refs,
            hints: &mut no_hints,
            locals,
            requirements: &mut no_requirements,
            callees: &mut callees,
        },
    );

    check_d1_sql_sites(d1_sql, target_name, unit_tables, &callees, source, errors);

    // A property that restates a contract clause over its `for all` binders.
    check_restated_contract(&prop.forall.body, &resolved, errors);

    // Conservative restates-refinement flag: a single-binding property whose
    // body is exactly `expect <pred>` restating the bound var's refinement.
    if let [(var, Some(ty))] = binding_types.as_slice()
        && let Some(refinement) = named_refinement(*ty, &resolved.types, tys)
        && let [stmt] = prop.forall.body.statements.as_slice()
        && let Statement::Expect(e) = stmt
        && predicate_restates_refinement(&e.value, var, refinement)
    {
        errors.push(
            CompileError::new(
                "bynk.property.restates_refinement",
                prop.forall.body.span,
                format!(
                    "property `{}` merely re-checks a refinement type `{}` already guarantees",
                    prop.name,
                    ty.display(tys)
                ),
            )
            .with_note(
                "a property earns its keep by asserting behaviour over valid inputs, not by restating the type's refinement",
            ),
        );
    }

    // v0.119 (DECISION D): a history property that merely restates a declared
    // `invariant` / `transition` re-checks a guarantee every reached state already
    // has (the driver only commits admissible states). Conservative — near-
    // duplicates slip through by design.
    if let Some((run_var, agent)) = &history_binding
        && history_restates_invariant(prop, run_var, agent)
    {
        errors.push(
            CompileError::new(
                "bynk.history.restates_invariant",
                prop.forall.body.span,
                format!(
                    "history property `{}` merely re-checks a guarantee agent `{}`'s `invariant`/`transition` already enforces on every reached state",
                    prop.name, agent.name.name
                ),
            )
            .with_note(
                "a history property earns its keep by asserting a cross-step protocol, not by restating a per-state invariant",
            ),
        );
    }
}

/// Record type references named by a `for all` binding so cross-file edges and
/// go-to-definition resolve for a property's generated types.
fn record_type_refs_in_property(
    type_ref: &TypeRef,
    resolved: &ResolvedCommons,
    refs: &mut RefSink,
) {
    checker::record_type_refs(type_ref, &resolved.types, &HashSet::new(), refs);
}

/// #1814: a test suite's composed symbol tables, closed over the types its
/// imported declarations reach. `hidden` names each type the closure added,
/// with its owning commons: resolvable in the view, never nameable by the
/// suite (`resolver::check_hidden_type_names_in_suite`), and imported by the
/// test scaffold from that commons.
#[derive(Clone, Default)]
pub struct SuiteView {
    pub types: HashMap<String, Arc<TypeDecl>>,
    pub fns: HashMap<String, Arc<FnDecl>>,
    pub methods: HashMap<String, ResolverMethodTable>,
    pub hidden: BTreeMap<String, String>,
    /// Review of #1814: each reached name the view already binds to another
    /// declaration (`project_model::close_view_types`).
    pub conflicts: Vec<crate::project_model::ViewConflict>,
    /// #1883, slice 3 ([DECISION F]): the assets a case may name — those the
    /// target's Worker ships: the target's own and its `uses`d commons'
    /// (content-hashed and fixed-path), plus the content-hashed assets of the
    /// contexts it consumes. An asset name types as `Asset`;
    /// `svc.GET(asset)` fetches the file.
    pub assets: HashMap<String, bynk_syntax::ast::AssetDecl>,
    /// #2387, slice 2: the embeds a unit-tier case may name — the target's
    /// own and its `uses`d commons', `String` constants of the target's
    /// module. Empty for a `system` view: an embed is code, not something
    /// served by a Worker.
    pub embeds: HashMap<String, bynk_syntax::ast::EmbedDecl>,
    /// #2617: the constants a unit-tier case may name — the target's own and
    /// its `uses`d commons', exported `const`s of the target's module, like
    /// an embed. Empty for a `system` view.
    pub consts: HashMap<String, bynk_syntax::ast::ConstDecl>,
}

impl SuiteView {
    /// #2617: add the constants `unit` sees — its own and those of the
    /// commons it `uses`, one level, as for embeds — first name winning.
    fn merge_consts(
        &mut self,
        unit: &str,
        unit_tables: &HashMap<String, UnitTable>,
        unit_uses: &HashMap<String, Vec<String>>,
    ) {
        // `unit`'s own `private` constants are visible; a used commons' stay
        // in it.
        let own = unit_tables.get(unit).into_iter().map(|t| (unit, t, true));
        let used = unit_uses
            .get(unit)
            .into_iter()
            .flatten()
            .filter_map(|u| unit_tables.get(u).map(|t| (u.as_str(), t, false)));
        for (owner, table, is_own) in own.chain(used) {
            for (name, decl) in table
                .consts
                .iter()
                .filter(|(_, d)| is_own || d.private.is_none())
            {
                self.consts.entry(name.clone()).or_insert_with(|| {
                    let mut decl = decl.clone();
                    // #3065: an imported alias names its target in the
                    // declaring unit's scope (see `compose_unit_consts`).
                    if !is_own
                        && matches!(decl.init.kind, ExprKind::Ident(_))
                        && let Some(text) = crate::consts::alias_literal(
                            |u| {
                                unit_tables
                                    .get(u)
                                    .map(|t| (t, unit_uses.get(u).map_or(&[][..], Vec::as_slice)))
                            },
                            owner,
                            &decl,
                        )
                    {
                        decl.init.kind = ExprKind::StrLit(text, None);
                    }
                    decl
                });
            }
        }
    }

    /// #2387, slice 2: add the embeds `unit` sees — its own and those of the
    /// commons it `uses`, one level, as for functions — first name winning.
    fn merge_embeds(
        &mut self,
        unit: &str,
        unit_tables: &HashMap<String, UnitTable>,
        unit_uses: &HashMap<String, Vec<String>>,
    ) {
        // #2618: `unit`'s own `private` embeds are visible; a used commons'
        // stay in it.
        let own = unit_tables.get(unit).into_iter().map(|t| (t, true));
        let used = unit_uses
            .get(unit)
            .into_iter()
            .flatten()
            .filter_map(|u| unit_tables.get(u))
            .map(|t| (t, false));
        for (table, is_own) in own.chain(used) {
            for (name, decl) in table
                .embeds
                .iter()
                .filter(|(_, d)| is_own || d.private.is_none())
            {
                self.embeds
                    .entry(name.clone())
                    .or_insert_with(|| decl.clone());
            }
        }
    }

    /// #1883, slice 3: add the assets `unit` sees — its own and those of the
    /// commons it `uses`, one level, as for functions — first name winning.
    fn merge_assets(
        &mut self,
        unit: &str,
        unit_tables: &HashMap<String, UnitTable>,
        unit_uses: &HashMap<String, Vec<String>>,
    ) {
        self.merge_assets_where(unit, unit_tables, unit_uses, |_| true);
    }

    /// [`Self::merge_assets`], keeping only the declarations `keep` admits.
    fn merge_assets_where(
        &mut self,
        unit: &str,
        unit_tables: &HashMap<String, UnitTable>,
        unit_uses: &HashMap<String, Vec<String>>,
        keep: impl Fn(&bynk_syntax::ast::AssetDecl) -> bool,
    ) {
        // #2618: `unit`'s own `private` assets are visible; a used commons'
        // stay in it.
        let own = unit_tables.get(unit).into_iter().map(|t| (t, true));
        let used = unit_uses
            .get(unit)
            .into_iter()
            .flatten()
            .filter_map(|u| unit_tables.get(u))
            .map(|t| (t, false));
        for (table, is_own) in own.chain(used) {
            for (name, decl) in table
                .assets
                .iter()
                .filter(|(_, d)| keep(d) && (is_own || d.private.is_none()))
            {
                self.assets
                    .entry(name.clone())
                    .or_insert_with(|| decl.clone());
            }
        }
    }

    /// What the closure found, without the tables.
    pub fn reach(&self) -> crate::project_model::ViewReach {
        crate::project_model::ViewReach {
            hidden: self.hidden.clone(),
            conflicts: self.conflicts.clone(),
        }
    }

    /// Merge `t`'s types and methods (and its fns, when `with_fns`) into the
    /// view, first declaration of a name winning; `with_statics` brings static
    /// methods too.
    fn merge(&mut self, t: &UnitTable, with_fns: bool, with_statics: bool) {
        for (n, d) in &t.types {
            self.types.entry(n.clone()).or_insert_with(|| d.clone());
        }
        if with_fns {
            for (n, f) in &t.fns {
                self.fns.entry(n.clone()).or_insert_with(|| f.clone());
            }
        }
        for (n, mt) in &t.methods {
            let entry = self.methods.entry(n.clone()).or_default();
            for (m, decl) in &mt.instance {
                entry
                    .instance
                    .entry(m.clone())
                    .or_insert_with(|| decl.clone());
            }
            if with_statics {
                for (m, decl) in &mt.statics {
                    entry
                        .statics
                        .entry(m.clone())
                        .or_insert_with(|| decl.clone());
                }
            }
        }
    }

    /// #3400: add the first-party types the view's declarations still name.
    ///
    /// The closure ([`SuiteView::close`]) adds only types a commons owns, and
    /// the first-party units a unit `consumes` (`bynk`'s `File`, `bynk.cloudflare`'s
    /// email types) are adapters, so a `@multipart` body's `File` was never in a
    /// `system` harness view. A case that built one then had its fields left
    /// unchecked (`check_record_construction` skips a type the view lacks), so a
    /// `Bytes` static inside it recorded no callee and lowered to `/* unknown */`.
    /// A name no declaration of the view binds, which a first-party unit does, can
    /// only have come from that unit's `consumes`, so it is that unit's type.
    ///
    /// The walk starts from what the view's types and fns name, and from the
    /// participants' service handlers' parameters and results, as a type a
    /// handler names without any record around it (a JSON `body: Cookie`) is
    /// reached by neither.
    fn reach_first_party_types(
        &mut self,
        participants: &[String],
        unit_tables: &HashMap<String, UnitTable>,
    ) {
        let no_vars = HashSet::new();
        let mut queue: Vec<String> = self
            .types
            .values()
            .flat_map(|d| crate::project_model::type_decl_ref_names(d))
            .collect();
        for f in self.fns.values() {
            for p in &f.params {
                crate::project_model::type_ref_names(&p.type_ref, &no_vars, &mut queue);
            }
            crate::project_model::type_ref_names(&f.return_type, &no_vars, &mut queue);
        }
        for table in participants.iter().filter_map(|p| unit_tables.get(p)) {
            for h in table.services.values().flat_map(|s| &s.handlers) {
                for p in &h.params {
                    crate::project_model::type_ref_names(&p.type_ref, &no_vars, &mut queue);
                }
                crate::project_model::type_ref_names(&h.return_type, &no_vars, &mut queue);
            }
        }
        // #4619: a type a participant takes by name (`consumes bynk { CloseInfo }`) is in scope
        // for a case that names it, whether or not any service signature does. Without it a
        // case building a `CloseInfo` had the record left unchecked, and a method on a list
        // of them recorded no callee. A braced list leaves the types it does not name out.
        for table in participants.iter().filter_map(|p| unit_tables.get(p)) {
            for unit in &table.first_party_consumes {
                let Some(t) = unit_tables.get(unit) else {
                    continue;
                };
                // Filed from the unit it was consumed from, so a name two first-party units
                // share is the consumed one's. `unlisted_consumed_types` is every type the
                // braces do not list, including those a listed capability's signature reaches,
                // which the target cannot name.
                let mut names: Vec<&String> = t
                    .types
                    .keys()
                    .filter(|n| !table.unlisted_consumed_types.contains(*n))
                    .collect();
                names.sort();
                for n in names {
                    if let Some(decl) = t.types.get(n)
                        && !self.types.contains_key(n)
                    {
                        queue.extend(crate::project_model::type_decl_ref_names(decl));
                        self.types.insert(n.clone(), decl.clone());
                    }
                }
            }
        }
        // The first-party units a participant consumes, and `bynk` and `bynk.cloudflare`, whose
        // types a handler's signature may name through a commons. Read in name order: a name two
        // of them declare is taken from the first, which `consumes` would have refused unrenamed.
        let mut first_party: Vec<&str> = vec![
            crate::firstparty::BYNK_UNIT,
            crate::firstparty::CLOUDFLARE_UNIT,
        ];
        for table in participants.iter().filter_map(|p| unit_tables.get(p)) {
            first_party.extend(table.first_party_consumes.iter().map(String::as_str));
        }
        first_party.sort_unstable();
        first_party.dedup();
        while let Some(name) = queue.pop() {
            if self.types.contains_key(&name) {
                continue;
            }
            let found = first_party
                .iter()
                .find_map(|u| unit_tables.get(*u).and_then(|t| t.types.get(&name)));
            if let Some(decl) = found {
                queue.extend(crate::project_model::type_decl_ref_names(decl));
                self.types.insert(name, decl.clone());
            }
        }
    }

    /// #1814: close the view over what the declarations of `imported` reach
    /// (`project_model::close_view_types`), recording what it adds.
    fn close(
        &mut self,
        imported: &[String],
        unit_tables: &HashMap<String, UnitTable>,
        unit_uses: &HashMap<String, Vec<String>>,
        actor_identities: bool,
    ) {
        let reach = crate::project_model::close_view_types(
            imported,
            unit_tables,
            unit_uses,
            &mut self.types,
            &self.fns,
            &mut self.methods,
            actor_identities,
        );
        self.hidden = reach.hidden;
        self.conflicts = reach.conflicts;
    }
}

/// `owning_unit`'s privileged view: its types, fns, methods, plus those of
/// every commons it `uses`, plus the types and instance methods of every
/// consumed context. #1814: closed over the types those imported declarations
/// reach, as the unit's own table is, so a case is checked against the same
/// types the target is.
pub fn privileged_view(
    owning_unit: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
) -> Option<SuiteView> {
    let local = unit_tables.get(owning_unit)?;
    let mut view = SuiteView {
        types: local.types.clone(),
        fns: local.fns.clone(),
        methods: local.methods.clone(),
        ..SuiteView::default()
    };
    let mut imported: Vec<String> = Vec::new();
    for t in unit_uses.get(owning_unit).into_iter().flatten() {
        if let Some(used) = unit_tables.get(t) {
            // #2618: the target's own `private` declarations are in the view
            // (its table, above); a commons it uses keeps its own.
            // #4403: through the target's own view of it, so a name its `uses`
            // clauses qualify (`lib.x.Status`) or rename is in the view under
            // the spelling the target writes.
            // Then the commons' own names, so a suite still reaches one the target's
            // clauses leave out (the first spelling of a name wins).
            let plain = used.importable();
            view.merge(local.seen_through(t, &plain), true, true);
            view.merge(&plain, true, true);
            imported.push(t.clone());
        }
    }
    // Consumed-context types come in too: every one, not only the exported
    // ones, since the view is privileged. Review of #1814: so a reached name
    // can bind here to an unexported type the target's own table never
    // binds; `check_test_bodies` reports that.
    for t in unit_consumes.get(owning_unit).into_iter().flatten() {
        if let Some(used) = unit_tables.get(t) {
            view.merge(used, false, false);
            imported.push(t.clone());
        }
    }
    unalias_own_declarations(&mut view, local, unit_tables);
    view.merge_assets(owning_unit, unit_tables, unit_uses);
    view.merge_embeds(owning_unit, unit_tables, unit_uses);
    view.merge_consts(owning_unit, unit_tables, unit_uses);
    // Review of #1923: the content-hashed assets of each consumed context
    // too — the target's Worker ships them (`assets::deployed_assets`), so a
    // fragment a consumed service returns resolves. Its fixed paths stay
    // with its own Worker, so they are not nameable here.
    for consumed in unit_consumes.get(owning_unit).into_iter().flatten() {
        view.merge_assets_where(consumed, unit_tables, unit_uses, |d| d.at.is_none());
    }
    // #1925: a function or asset the target hides behind its own declaration
    // of another kind is out of scope here too, as in the target's module
    // (`project_model::shadowed_imports`): a case names the target's own.
    let hidden_by_local = |n: &String| crate::symbols::local_value_kind(local, n).is_some();
    view.fns
        .retain(|n, _| local.fns.contains_key(n) || !hidden_by_local(n));
    view.assets
        .retain(|n, _| local.assets.contains_key(n) || !hidden_by_local(n));
    view.embeds
        .retain(|n, _| local.embeds.contains_key(n) || !hidden_by_local(n));
    view.consts
        .retain(|n, _| local.consts.contains_key(n) || !hidden_by_local(n));
    view.close(&imported, unit_tables, unit_uses, false);
    Some(view)
}

/// #4261: a suite is not a consuming context (#2890), so it names a consumed
/// type by the name its unit declares and never by the target's alias. The
/// target's own declarations, though, are written with its aliases
/// (`consumes shapes { Code as Tag }`, `fn tag() -> Tag`). They enter the view
/// with each alias replaced by the key the view files the aliased declaration
/// under, so a case calling one gets a type instead of `Ty::Error`, which the
/// emitter cannot render.
///
/// The key is the declared name when the view holds that same declaration under
/// it. When the target has a different type of that name (the usual reason to
/// alias), or another alias names the same original, the bare name is not the
/// aliased type's: it is filed under `{target}__{original}`, as
/// [`crate::symbols`] files a clashing borrowed type (#2087, #2901).
fn unalias_own_declarations(
    view: &mut SuiteView,
    local: &UnitTable,
    unit_tables: &HashMap<String, UnitTable>,
) {
    if local.consumed_type_aliases.is_empty() {
        return;
    }
    let mut renames: HashMap<String, String> = HashMap::new();
    for (alias, a) in &local.consumed_type_aliases {
        let Some(decl) = unit_tables
            .get(&a.target)
            .and_then(|t| t.types.get(&a.original))
        else {
            continue;
        };
        let same = |d: &Arc<TypeDecl>| Arc::ptr_eq(d, decl) || d.span == decl.span;
        let key = if view.types.get(&a.original).is_some_and(same) {
            a.original.clone()
        } else {
            let key = format!("{}__{}", a.target.replace('.', "_"), a.original);
            let mut renamed = (**decl).clone();
            renamed.name.name = key.clone();
            view.types
                .entry(key.clone())
                .or_insert_with(|| Arc::new(renamed));
            key
        };
        renames.insert(alias.clone(), key);
    }
    let unalias = |decl: &Arc<FnDecl>| {
        let mut out = (**decl).clone();
        for p in &mut out.params {
            crate::symbols::rename_type_ref(&mut p.type_ref, &renames);
        }
        crate::symbols::rename_type_ref(&mut out.return_type, &renames);
        Arc::new(out)
    };
    for name in local.fns.keys() {
        if let Some(decl) = view.fns.get_mut(name) {
            *decl = unalias(decl);
        }
    }
    for (ty, table) in &local.methods {
        let Some(mine) = view.methods.get_mut(ty) else {
            continue;
        };
        for (m, decl) in &table.instance {
            mine.instance.insert(m.clone(), unalias(decl));
        }
        for (m, decl) in &table.statics {
            mine.statics.insert(m.clone(), unalias(decl));
        }
    }
    for (name, decl) in &local.types {
        let own = decl.name.name.clone();
        view.types.insert(
            name.clone(),
            crate::symbols::rename_consumed_decl(decl, &own, &renames),
        );
    }
}

/// #5760: the key [`integration_view`] files `bynk`'s `Cookie` under where a participant's own type has the
/// name.
pub const STD_COOKIE_KEY: &str = "bynk__Cookie";

/// How a system module imports `Cookie` under [`STD_COOKIE_KEY`].
pub const STD_COOKIE_IMPORT: &str = "Cookie as bynk__Cookie";

/// #1814: a `system` case's harness view: types, fns and methods from the
/// suite's `uses` commons (for constructing arguments), plus each
/// participant's types and methods (so return types rebrand and variant
/// patterns resolve), closed over the types those declarations reach.
pub fn integration_view(
    uses_targets: &[String],
    participants: &[String],
    suite_consumes: &[SuiteConsume],
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
) -> SuiteView {
    let mut view = SuiteView::default();
    let mut imported: Vec<String> = Vec::new();
    for (units, with_fns) in [(uses_targets, true), (participants, false)] {
        for u in units {
            if let Some(t) = unit_tables.get(u) {
                // #2618: a commons the suite uses keeps its `private`
                // declarations; a participant is the system under test.
                if with_fns {
                    view.merge(&t.importable(), with_fns, true);
                } else {
                    view.merge(t, with_fns, true);
                }
                imported.push(u.clone());
            }
        }
    }
    // #1883, slice 3: the assets the target's Worker ships, mirroring
    // `assets::deployed_assets` — the target's own and its `uses`d commons'
    // (hashed and fixed), plus each other participant's content-hashed ones
    // (a consumed context, whose fragment may carry its `.url`). Review of
    // #1922: a participant's fixed path, or an asset of the suite's own
    // `uses` commons, is not served by the target's Worker, so it is not
    // nameable either (an ordinary unknown name rather than a `NotFound`).
    if let Some((target, others)) = participants.split_first() {
        view.merge_assets(target, unit_tables, unit_uses);
        for other in others {
            view.merge_assets_where(other, unit_tables, unit_uses, |d| d.at.is_none());
        }
        // #1925: an asset the target hides behind its own declaration of
        // another kind is not nameable, as in `privileged_view`. Its file
        // still ships: the commons that declares it may use it.
        if let Some(local) = unit_tables.get(target) {
            view.assets.retain(|n, _| {
                local.assets.contains_key(n) || crate::symbols::local_value_kind(local, n).is_none()
            });
        }
    }
    // #3328: a `system` case drives an email service through the Worker's
    // `email()` entry and reads back the `EmailVerdict` it applied, so the
    // first-party email types a participant's handler names are in scope, or the
    // result would read as an untyped value and `expect r is Forward(…)` could not
    // find the variant's fields.
    let has_email = participants.iter().any(|p| {
        unit_tables.get(p).is_some_and(|t| {
            t.services
                .values()
                .any(|s| matches!(s.protocol, bynk_syntax::ast::ServiceProtocol::Email { .. }))
        })
    });
    if has_email && let Some(cloudflare) = unit_tables.get(crate::firstparty::CLOUDFLARE_UNIT) {
        for name in [
            "InboundEmail",
            "InboundAttachment",
            "EmailHeader",
            "EmailVerdict",
            "EmailActions",
            "EmailReply",
            "DmarcVerdict",
            "SenderIdentity",
        ] {
            if let Some(decl) = cloudflare.types.get(name) {
                view.types
                    .entry(name.to_string())
                    .or_insert_with(|| decl.clone());
            }
        }
    }
    // #3147: a case `D1.peek`s a participant's database and binds the values of
    // its statements, so the `D1` types are in scope where a participant has one.
    let has_d1 = participants.iter().any(|p| {
        unit_tables.get(p).is_some_and(|t| {
            t.derived
                .values()
                .any(|d| d.base_unit == crate::firstparty::CLOUDFLARE_UNIT && d.base_cap == "D1")
        })
    });
    if has_d1 && let Some(cloudflare) = unit_tables.get(crate::firstparty::CLOUDFLARE_UNIT) {
        for name in [
            "SqlValue",
            "SqlError",
            "SqlReadError",
            "SqlRun",
            "SqlStatement",
        ] {
            if let Some(decl) = cloudflare.types.get(name) {
                view.types
                    .entry(name.to_string())
                    .or_insert_with(|| decl.clone());
            }
        }
    }
    // #3064: a participant's actors' identity types are reached too.
    view.close(&imported, unit_tables, unit_uses, true);
    // #4644: a type the suite itself consumes (`consumes bynk { EventEnvelope }`) is in the
    // view, whether or not a participant consumes it. A record built from one that the view
    // lacked was left unchecked, so a static call among its fields (`Instant.fromEpochMillis`)
    // recorded no callee and the code generator found no receiver namespace for it.
    for (unit, names) in suite_consumes {
        let Some(t) = unit_tables.get(unit) else {
            continue;
        };
        // #4659: a selected type is filed under the name the suite gives it, its alias if any.
        for (n, decl) in &t.types {
            match names {
                None => {
                    view.types.entry(n.clone()).or_insert_with(|| decl.clone());
                }
                Some(names) => {
                    for (_, local) in names.iter().filter(|(exported, _)| exported == n) {
                        view.types
                            .entry(local.clone())
                            .or_insert_with(|| decl.clone());
                    }
                }
            }
        }
    }
    // #5760: `r.cookies()` answers `bynk`'s `Cookie` whatever the case has in scope. Where a
    // participant's own type has that name, `bynk`'s is filed under a key of its own, as
    // `unalias_own_declarations` files a clashing one, so the result is not read as the other. Before the walk below, which adds the types it
    // names (`SameSite`).
    if let Some(cookie) = unit_tables
        .get(crate::firstparty::BYNK_UNIT)
        .and_then(|t| t.types.get("Cookie"))
        && view
            .types
            .get("Cookie")
            .is_some_and(|own| own.span != cookie.span)
    {
        let key = STD_COOKIE_KEY.to_string();
        let mut renamed = (**cookie).clone();
        renamed.name.name = key.clone();
        view.types.insert(key, Arc::new(renamed));
    }
    view.reach_first_party_types(participants, unit_tables);
    view
}

/// The units the `system` suite files `indices` of `parsed` `uses`, each once, in order.
fn suite_uses_targets(indices: &[usize], parsed: &[ParsedFile]) -> Vec<String> {
    let mut uses_targets: Vec<String> = Vec::new();
    for &i in indices {
        if let Some(d) = parsed[i].integration() {
            for u in &d.uses {
                let q = u.target.joined();
                if !uses_targets.contains(&q) {
                    uses_targets.push(q);
                }
            }
        }
    }
    uses_targets
}

/// [`integration_view`] for the suite files `indices` of `parsed`, seeded with what they consume of
/// the first-party units (#4644). `targets` is the suite's `uses` units and its participants.
pub fn suite_view(
    indices: &[usize],
    parsed: &[ParsedFile],
    targets: (&[String], &[String]),
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
) -> SuiteView {
    let suite_consumes = suite_first_party_consumes(indices, parsed);
    integration_view(
        targets.0,
        targets.1,
        &suite_consumes,
        unit_tables,
        unit_uses,
    )
}

/// A `system` suite's `consumes` of a first-party unit: the unit, and for a braced selection each
/// item as (exported name, name in the suite); `None` for the whole-unit form.
pub type SuiteConsume = (String, Option<Vec<(String, String)>>);

/// #4644: the first-party units the suite files `indices` consume, each with the names its braces
/// list (`None` for the whole-unit form), for [`integration_view`].
pub fn suite_first_party_consumes(indices: &[usize], parsed: &[ParsedFile]) -> Vec<SuiteConsume> {
    let mut out: Vec<SuiteConsume> = Vec::new();
    for &i in indices {
        let Some(d) = parsed[i].integration() else {
            continue;
        };
        for c in &d.consumes {
            let unit = c.target.joined();
            if !crate::symbols::is_first_party_name(&unit) {
                continue;
            }
            let names = c.selected.as_ref().map(|items| {
                items
                    .iter()
                    .map(|i| {
                        let local = i.alias.as_ref().unwrap_or(&i.name);
                        (i.name.name.clone(), local.name.clone())
                    })
                    .collect()
            });
            out.push((unit, names));
        }
    }
    out
}

/// Build a [`resolver::ResolvedCommons`] backed by `owning_unit`'s
/// [`privileged_view`]. The same shape used by the production pipeline.
/// Returns the [`ResolvedCommons`] plus what the view's closure found (#1814):
/// its hidden types and its conflicts.
pub fn build_privileged_resolved(
    owning_unit: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
) -> Option<(ResolvedCommons, crate::project_model::ViewReach)> {
    let local = unit_tables.get(owning_unit)?;
    let view = privileged_view(owning_unit, unit_tables, unit_uses, unit_consumes)?;
    let reach = view.reach();
    let assets = view.assets.clone();
    let embeds = view.embeds.clone();
    let consts = view.consts.clone();
    let SuiteView {
        types,
        fns,
        methods,
        ..
    } = view;
    let cross_context = build_cross_context_info(
        owning_unit,
        unit_consumes,
        unit_consumes_aliases,
        unit_uses,
        unit_tables,
    );
    let synthetic_commons = Commons {
        test_only: false,
        name: QualifiedName {
            parts: owning_unit
                .split('.')
                .map(|part| Ident {
                    name: part.to_string(),
                    span: Span::default(),
                })
                .collect(),
            span: Span::default(),
        },
        items: Vec::new(),
        uses: Vec::new(),
        consumes: Vec::new(),
        documentation: None,
        form: CommonsForm::Brace,
        span: Span::default(),
        trivia: Trivia::default(),
        trailing_comments: Vec::new(),
    };
    let agents_for_resolved = unit_tables
        .get(owning_unit)
        .map(|t| t.agents.clone())
        .unwrap_or_default();
    let no_local_events = HashMap::new();
    let resolved = ResolvedCommons::new(
        Arc::new(synthetic_commons),
        types,
        &local.types,
        fns,
        methods,
        agents_for_resolved,
        // "Privileged" test/stub-body resolved — deliberately relaxed, not a
        // real context emission subject to the rebrand — so events stay
        // empty rather than reading `local`'s.
        &no_local_events,
        cross_context,
        HashMap::new(),
        false,
        HashSet::new(),
    )
    // #911: a suite is part of the unit it tests, so a literal `message("code")` in a case
    // names a code of that unit's own bundle.
    .with_message_scope(crate::symbols::message_scope(owning_unit, &[], |u| {
        unit_tables.get(u)
    }))
    .with_context_actors(&local.actors)
    // #1883, slice 3: the target's assets, nameable and fetchable in a case.
    .with_assets(assets)
    .with_embeds(embeds)
    .with_consts(consts)
    // #3536: the first-party types the target's braces leave out.
    .with_unselected_types(local.unselected_consumed_types.iter().cloned().collect())
    // #1925: the imports the target hides, so a case naming one reports the
    // conflict as the target's own code would.
    .with_shadowed_imports(crate::project_model::shadowed_imports_in(
        local,
        unit_uses
            .get(owning_unit)
            .into_iter()
            .flatten()
            .filter_map(|t| unit_tables.get(t).map(|u| (t, u))),
    ));
    Some((resolved, reach))
}

/// #3536: each type a unit the suite's target consumes exports, with that unit,
/// leaving out the names the target (or a commons it `uses`) or the suite
/// declares itself, which win.
fn suite_import_owners(
    suite: &SuiteDecl,
    target: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
) -> std::collections::BTreeMap<String, String> {
    let own = |n: &String| {
        unit_tables
            .get(target)
            .is_some_and(|t| t.types.contains_key(n))
            || unit_uses
                .get(target)
                .into_iter()
                .flatten()
                .any(|u| unit_tables.get(u).is_some_and(|t| t.types.contains_key(n)))
            || suite.types.iter().any(|t| t.name.name == *n)
    };
    let mut owners = std::collections::BTreeMap::new();
    // #4784 (ADR 0936): a type a consumed context exports beats an unselected export of the
    // same name from a first-party unit (`bynk`'s `Refusal`), so the context owns it here and
    // the suite is asked to select it from there.
    let is_first_party = |u: &&String| u.as_str() == "bynk" || u.starts_with("bynk.");
    let consumed: Vec<&String> = unit_consumes.get(target).into_iter().flatten().collect();
    let ordered = consumed
        .iter()
        .filter(|u| !is_first_party(u))
        .chain(consumed.iter().filter(|u| is_first_party(u)));
    for unit in ordered.copied() {
        let Some(table) = unit_tables.get(unit) else {
            continue;
        };
        // Two consumed units exporting one name is a clash the target itself
        // reports; here the first unit owns it, so a suite that consumes the
        // other's version is reported (a rare edge, listed as open in ADR 0849).
        for name in table.types.keys().filter(|n| !own(n)) {
            owners.entry(name.clone()).or_insert_with(|| unit.clone());
        }
    }
    owners
}

/// The project's unit tables, `uses`, `consumes` and `consumes` aliases.
type ProjectMaps<'a> = (
    &'a HashMap<String, UnitTable>,
    &'a HashMap<String, Vec<String>>,
    &'a HashMap<String, Vec<String>>,
    &'a HashMap<String, HashMap<String, String>>,
);

/// What a target hides behind its own values: the shadowed imports, and the
/// target's types.
type TargetShadowed = (
    HashMap<String, crate::resolver::ShadowedImport>,
    HashMap<String, Arc<TypeDecl>>,
);

/// The naming gates a unit suite goes through before its cases are checked: a
/// type reached only through an imported declaration is hidden (#1814), one the
/// target hides behind its own value is shadowed (#1927), and (#3536) a type,
/// capability or service the suite's own `consumes` does not bring in is an error.
fn suite_naming_errors(
    suite: &SuiteDecl,
    pf: &ParsedFile,
    target: &str,
    maps: ProjectMaps<'_>,
    (hidden, shadowed): (&std::collections::BTreeMap<String, String>, &TargetShadowed),
) -> Vec<CompileError> {
    let mut errors = resolver::check_hidden_type_names_in_suite(suite, Some(target), hidden);
    errors.extend(resolver::check_shadowed_type_names_in_suite(
        suite,
        &shadowed.0,
        &shadowed.1,
    ));
    errors.extend(check_suite_selection_conflicts(suite, maps.0));
    errors.extend(check_unselected_suite_imports(
        suite,
        pf,
        target,
        maps,
        &shadowed.1,
    ));
    errors
}

/// #4784: `bynk.consumes.name_conflict` for a suite whose own `consumes` lists select one type
/// name from two units (`consumes bynk { Refusal }` beside `consumes registry.admission {
/// Refusal }`), as a context's clauses are refused (ADR 0936): the two would be one binding.
fn check_suite_selection_conflicts(
    suite: &SuiteDecl,
    unit_tables: &HashMap<String, UnitTable>,
) -> Vec<CompileError> {
    let mut first: HashMap<String, String> = HashMap::new();
    let mut errors = Vec::new();
    for clause in &suite.consumes {
        let target = clause.target.joined();
        let Some(items) = &clause.selected else {
            continue;
        };
        for item in items {
            let exported = unit_tables
                .get(&target)
                .is_some_and(|t| t.types.contains_key(&item.name.name));
            if !exported {
                continue;
            }
            let name = item.alias.as_ref().unwrap_or(&item.name).name.clone();
            match first.get(&name) {
                Some(other) if *other != target => {
                    errors.push(
                        CompileError::new(
                            "bynk.consumes.name_conflict",
                            item.name.span,
                            format!(
                                "suite `{}` consumes `{target}` which exports type `{name}`, but a type of the same name is already in scope from `{other}`",
                                suite.target.joined()
                            ),
                        )
                        .with_note(format!(
                            "a suite can't alias a consumed type: select `{name}` from one unit only, the one the target selects it from (`{target}` if the target consumes it from there)"
                        )),
                    );
                }
                _ => {
                    first.entry(name).or_insert(target.clone());
                }
            }
        }
    }
    errors
}

/// #3536: [`check_unselected_suite_types`] for the suite `suite` of `target`,
/// reading what it consumes from the project's maps (tables, `uses`,
/// `consumes`, aliases).
fn check_unselected_suite_imports(
    suite: &SuiteDecl,
    pf: &ParsedFile,
    target: &str,
    maps: ProjectMaps<'_>,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> Vec<CompileError> {
    let (unit_tables, unit_uses, unit_consumes, unit_consumes_aliases) = maps;
    let owners = suite_import_owners(suite, target, unit_tables, unit_uses, unit_consumes);
    let consumed = unit_consumes.get(target).map_or(&[][..], Vec::as_slice);
    let none = HashMap::new();
    let caps = unit_tables.get(target).map_or(&none, |t| &t.flattened_caps);
    let aliases = unit_consumes_aliases.get(target).unwrap_or(&none);
    check_unselected_suite_types(suite, pf, &owners, types, consumed, caps, aliases)
}

/// #3536: `bynk.consumes.type_not_selected` for a suite file: its own `consumes`
/// clauses are what bring a name from another unit into scope, not the target's.
fn check_unselected_suite_types(
    suite: &SuiteDecl,
    pf: &ParsedFile,
    owners: &std::collections::BTreeMap<String, String>,
    types: &HashMap<String, Arc<TypeDecl>>,
    consumed: &[String],
    caps: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) -> Vec<CompileError> {
    let consumed: std::collections::BTreeSet<String> = consumed.iter().cloned().collect();
    let file = resolver::FileConsumes {
        consumed: &consumed,
        // A suite-side alias (`consumes x { T as U }`) is not modelled in the
        // first stage: an alias names a type of the target's table, so naming
        // one in a suite is not reported. A follow-up if suites may alias.
        aliases: &HashMap::new(),
        clauses: &suite.consumes,
        insert_at: new_suite_consumes_position(suite, pf.source()),
        suite_braced: Some(suite.form == CommonsForm::Brace),
    };
    let mut found = resolver::check_unselected_type_names_in_suite(suite, owners, types, &file);
    let caps = caps.iter().map(|(n, o)| (n.clone(), o.clone())).collect();
    found.extend(resolver::check_unselected_capabilities_in_suite(
        suite, &caps, &file,
    ));
    let prefixes = consumed
        .iter()
        .map(|u| (u.clone(), u.clone()))
        .chain(aliases.iter().map(|(a, u)| (a.clone(), u.clone())))
        .collect();
    found.extend(resolver::check_unconsumed_unit_calls_in_suite(
        suite, &prefixes, &file,
    ));
    found
}

/// Where a `consumes` line a suite lacks is inserted: after its last `uses` or
/// `consumes`, else after its `suite <target> [as <tier>]` header
/// ([`resolver::new_consumes_position`]).
fn new_suite_consumes_position(suite: &SuiteDecl, source: &str) -> Option<(usize, String)> {
    let last = suite
        .uses
        .iter()
        .map(|u| u.span.end)
        .chain(suite.consumes.iter().map(|c| c.span.end))
        .max();
    let mut end = suite.target.span.end;
    let rest = source.get(end..)?;
    let after_blank = rest.trim_start_matches([' ', '\t']);
    if let Some(tier) = after_blank
        .strip_prefix("as")
        .filter(|t| t.starts_with([' ', '\t']))
    {
        let word = tier.trim_start_matches([' ', '\t']);
        let len = word
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(word.len());
        end = source.len() - word.len() + len;
    }
    let braced = suite.form == CommonsForm::Brace;
    resolver::new_consumes_position(source, last, end, braced)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> TypeRef {
        TypeRef::Named(Ident {
            name: name.to_string(),
            span: Default::default(),
        })
    }

    /// #5259: a unit that holds no `Secret` by name still leaves the secret out of a call record,
    /// by `bynk`'s own spelling; a user type that merely shares the name, or any other type, is kept.
    #[test]
    fn a_call_record_omits_a_secret_the_unit_does_not_hold_by_name() {
        let none = HashMap::new();
        assert!(call_record_omits_param(&none, &named("Secret")));
        assert!(call_record_omits_param(&none, &named("Authorization")));
        assert!(!call_record_omits_param(&none, &named("String")));
        assert!(!call_record_omits_param(
            &none,
            &TypeRef::Base(BaseType::Int, Default::default())
        ));
    }

    /// The body of `service svc`'s single handler in a parsed context.
    fn handler_body(src: &str) -> Block {
        let tokens = bynk_syntax::lexer::tokenize(src).expect("lex");
        let unit = bynk_syntax::parser::parse_unit(&tokens, src).expect("parse");
        let SourceUnit::Context(ctx) = unit else {
            panic!("expected a context unit");
        };
        ctx.items
            .into_iter()
            .find_map(|item| match item {
                bynk_syntax::ast::CommonsItem::Service(s) => s.handlers.into_iter().next(),
                _ => None,
            })
            .expect("a service handler")
            .body
    }

    const SRC: &str = "context demo\n\
        service svc {\n\
          on call(n: Int) -> Effect[Int] by Caller {\n\
            let a <- first(n)\n\
            let b = if n > 0 { let c = second(n)\n c } else { third(n) }\n\
            fourth(a + b)\n\
          }\n\
        }\n";

    /// #1740 review: the walk is in source order (it used to run bottom-up), so
    /// "the first cross-context call" and the order errors are reported in
    /// both read top to bottom.
    #[test]
    fn exprs_in_order_is_source_order() {
        let body = handler_body(SRC);
        let calls: Vec<&str> = exprs_in_order(&body)
            .into_iter()
            .filter_map(|e| match &e.kind {
                ExprKind::Call { name, .. } => Some(name.name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(calls, ["first", "second", "third", "fourth"]);
    }

    /// `blocks_deep` reaches a block nested in an `if` branch, so a `let` there
    /// (an agent binding, or a name that shadows a service) is seen.
    #[test]
    fn blocks_deep_reaches_nested_lets() {
        let body = handler_body(SRC);
        let lets: Vec<String> = blocks_deep(&body)
            .iter()
            .flat_map(|b| &b.statements)
            .filter_map(|s| match s {
                Statement::Let(l) | Statement::EffectLet(l) => Some(l.name.name.clone()),
                _ => None,
            })
            .collect();
        assert!(lets.contains(&"c".to_string()), "{lets:?}");
        assert!(lets.contains(&"a".to_string()) && lets.contains(&"b".to_string()));
    }

    /// The context of negative fixture `388_credential_needs_system`.
    const CART_API: &str = "context shop.api

type UserId = String where NonEmpty
actor User { auth = Bearer(secret = \"AUTH_SECRET\"), identity = UserId }

type Item = { sku: String }

service api from http {
  on POST(\"/cart\") (body: Item) -> Effect[HttpResult[Item]] by u: User {
    Created(body)
  }
}
";

    fn nobody_case(body: &str) -> crate::testkit::Analysed {
        crate::testkit::analyse(&[
            ("shop/api.bynk", CART_API),
            (
                "shop/tests/api.test.bynk",
                &format!(
                    "suite shop.api as system {{\n  case \"c\" as unit {{\n{body}\n  }}\n}}\n"
                ),
            ),
        ])
    }

    #[test]
    fn a_unit_case_calling_by_nobody_needs_system() {
        nobody_case(
            "    let r <- api.POST(\"/cart\", Item { sku: \"w\" }) by Nobody\n    expect r is Rejected(Unauthorized)",
        )
        .assert_reports("bynk.test.credential_needs_system");
    }

    /// #2135: a `Signature`-secured context, for the bad-signature principals.
    const HOOKS: &str = "context pay.hooks

actor Processor { auth = Signature(secret = \"HOOK\", header = \"X-Sig\", timestamp = \"X-Ts\", tolerance = 300) }

service webhooks from http {
  on POST(\"/hook\") (body: String) -> Effect[HttpResult[String]] by Processor {
    Ok(body)
  }
}

service jobs {
  on call(n: Int) -> Effect[Int] by Caller { Effect.pure(n) }
}
";

    fn hooks_case(tier: &str, body: &str) -> crate::testkit::Analysed {
        crate::testkit::analyse(&[
            ("pay/hooks.bynk", HOOKS),
            (
                "pay/tests/hooks.test.bynk",
                &format!("suite pay.hooks{tier} {{\n  case \"c\" {{\n{body}\n  }}\n}}\n"),
            ),
        ])
    }

    /// #2155: a `Signature` actor with a timestamp but no tolerance, a sum
    /// with a `Signature` member, and a sum with none.
    const SUMS: &str = "context pay.sums

type UserId = String where NonEmpty

actor User { auth = Bearer(secret = \"AUTH\"), identity = UserId }

actor Untimed { auth = Signature(secret = \"HOOK\", header = \"X-Sig\", timestamp = \"X-Ts\") }

actor Timed { auth = Signature(secret = \"HOOK\", header = \"X-Sig\", timestamp = \"X-Ts\", tolerance = 300) }

service api from http {
  on POST(\"/untimed\") (body: String) -> Effect[HttpResult[String]] by Untimed {
    Ok(body)
  }

  on POST(\"/mixed\") (body: String) -> Effect[HttpResult[String]] by who: User | Timed {
    match who {
      User(u) => Ok(u)
      Timed => Ok(body)
    }
  }

  on POST(\"/open\") (body: String) -> Effect[HttpResult[String]] by who: Timed | Visitor {
    match who {
      Timed => Ok(body)
      Visitor => Ok(\"stranger\")
    }
  }

  on GET(\"/greet\") () -> Effect[HttpResult[String]] by who: User | Visitor {
    match who {
      User(u) => Ok(u)
      Visitor => Ok(\"stranger\")
    }
  }
}
";

    fn sums_case(body: &str) -> crate::testkit::Analysed {
        crate::testkit::analyse(&[
            ("pay/sums.bynk", SUMS),
            (
                "pay/tests/sums.test.bynk",
                &format!("suite pay.sums as system {{\n  case \"c\" {{\n{body}\n  }}\n}}\n"),
            ),
        ])
    }

    #[test]
    fn a_stale_call_needs_a_tolerance_not_just_a_timestamp() {
        sums_case(
            "    let r <- api.POST(\"/untimed\", \"x\") by Stale\n    expect r is Rejected(Unauthorized)",
        )
        .assert_reports("bynk.test.stale_needs_timestamp");
    }

    #[test]
    fn forged_stale_and_nobody_are_admitted_on_a_sum_with_a_signature_member() {
        // #4385: `Forged` could refuse either member, so it names one; `Stale` reaches the one
        // `Signature` member without a name.
        sums_case(
            "    let a <- api.POST(\"/mixed\", \"x\") by Forged(Timed)\n    let b <- api.POST(\"/mixed\", \"x\") by Stale\n    let c <- api.POST(\"/mixed\", \"x\") by Nobody\n    let d <- api.POST(\"/mixed\", \"x\") by Forged(User)\n    expect a is Rejected(Unauthorized)\n    expect b is Rejected(Unauthorized)\n    expect c is Rejected(Unauthorized)\n    expect d is Rejected(Unauthorized)",
        )
        .assert_clean();
    }

    #[test]
    fn a_bare_forged_call_must_name_the_member_when_two_could_refuse_it() {
        sums_case(
            "    let r <- api.POST(\"/mixed\", \"x\") by Forged\n    expect r is Rejected(Unauthorized)",
        )
        .assert_reports("bynk.test.bad_principal_needs_arm");
    }

    /// A sum with `Visitor` resolves a bad or missing credential as
    /// `Visitor`, so its seam never answers `401`.
    #[test]
    fn forged_and_stale_are_refused_on_a_sum_with_visitor() {
        for who in ["Forged", "Stale"] {
            sums_case(&format!(
                "    let r <- api.POST(\"/open\", \"x\") by {who}\n    expect r is Rejected(Unauthorized)"
            ))
            .assert_reports("bynk.test.forged_needs_signature_route");
        }
    }

    #[test]
    fn nobody_is_refused_on_a_sum_with_visitor() {
        sums_case(
            "    let r <- api.GET(\"/greet\") by Nobody\n    expect r is Rejected(Unauthorized)",
        )
        .assert_reports("bynk.test.nobody_needs_secured_route");
        sums_case(
            "    let r <- api.POST(\"/open\", \"x\") by Nobody\n    expect r is Rejected(Unauthorized)",
        )
        .assert_reports("bynk.test.nobody_needs_secured_route");
    }

    #[test]
    fn a_forged_call_needs_a_signature_member_on_a_sum() {
        sums_case(
            "    let r <- api.GET(\"/greet\") by Forged\n    expect r is Rejected(Unauthorized)",
        )
        .assert_reports("bynk.test.forged_needs_signature_route");
    }

    #[test]
    fn an_expired_call_is_refused_off_a_bearer_route() {
        sums_case(
            "    let r <- api.POST(\"/mixed\", \"x\") by Expired\n    expect r is Rejected(Unauthorized)",
        )
        .assert_clean();
        for route in ["/untimed", "/open"] {
            sums_case(&format!(
                "    let r <- api.POST(\"{route}\", \"x\") by Expired\n    expect r is Rejected(Unauthorized)"
            ))
            .assert_reports("bynk.test.expired_needs_bearer_route");
        }
        hooks_case(" as system", "    let r <- webhooks.POST(\"/hook\", \"x\") by Expired\n    expect r is Rejected(Unauthorized)")
            .assert_reports("bynk.test.expired_needs_bearer_route");
        hooks_case(
            " as system",
            "    let r <- jobs.call(1) by Expired\n    expect r == 1",
        )
        .assert_reports("bynk.test.expired_needs_bearer_route");
    }

    #[test]
    fn an_expired_call_at_unit_needs_system() {
        hooks_case(
            "",
            "    let r <- webhooks.POST(\"/hook\", \"x\") by Expired\n    expect r is Rejected(Unauthorized)",
        )
        .assert_reports("bynk.test.forged_needs_system");
    }

    #[test]
    fn a_forged_fault_claim_below_system_is_refused() {
        hooks_case(
            "",
            "    expect webhooks.POST(\"/hook\", \"x\") by Forged faults",
        )
        .assert_reports("bynk.test.faults_needs_in_process");
    }

    #[test]
    fn a_stale_call_at_unit_needs_system() {
        hooks_case(
            "",
            "    let r <- webhooks.POST(\"/hook\", \"x\") by Stale\n    expect r is Rejected(Unauthorized)",
        )
        .assert_reports("bynk.test.forged_needs_system");
    }

    #[test]
    fn a_forged_call_service_needs_a_signature_route() {
        hooks_case("", "    let r <- jobs.call(1) by Forged\n    expect r == 1")
            .assert_reports("bynk.test.forged_needs_signature_route");
    }

    #[test]
    fn a_by_nobody_nested_in_a_block_needs_system_too() {
        // #1849: only the top-level statements used to be searched.
        nobody_case(
            "    let ok = if true {\n      let r <- api.POST(\"/cart\", Item { sku: \"w\" }) by Nobody\n      r is Rejected(Unauthorized)\n    } else { false }\n    expect ok",
        )
        .assert_reports("bynk.test.credential_needs_system");
    }
}

/// #1934: a case's service call is typed by what its handler yields
/// (re-opening ADR 0203), and a `system`-tier call that reaches past the
/// handler's types by what the wire yields.
#[cfg(test)]
mod typed_outcome_tests {
    const API: &str = "context app.web

type Item = { sku: String }

service api from http {
  on GET(\"/x\") () -> Effect[HttpResult[()]] by Visitor {
    Raw(Bytes.fromUtf8(\"hi\"), \"text/plain\")
  }
  on GET(\"/name\") () -> Effect[HttpResult[String]] by Visitor {
    Ok(\"ada\")
  }
  on GET(\"/item\") () -> Effect[HttpResult[Item]] by Visitor {
    Ok(Item { sku: \"w\" })
  }
}

service calc {
  on call(n: Int) -> Effect[Int] by Caller {
    n
  }
}

service sweeper from cron {
  on schedule(\"0 0 * * *\") () -> Effect[Result[(), String]] {
    Ok(())
  }
}

service intake from queue(\"orders\") {
  delivery { deadLetter: None }
  on message(item: Item) -> Effect[QueueResult] by Producer {
    Ack
  }
}
";

    fn case(body: &str) -> crate::testkit::Analysed {
        crate::testkit::analyse(&[
            ("app/web.bynk", API),
            (
                "app/tests/web.test.bynk",
                &format!("suite app.web {{\n  case \"c\" {{\n{body}\n  }}\n}}\n"),
            ),
        ])
    }

    /// #5297: a `trace` record holds an operation's arguments except a `Secret` or an `Authorization`.
    /// A field that is one of those says so; a misspelt field of the same record does not.
    #[test]
    fn only_the_field_of_an_unrecorded_argument_gets_the_note_about_secrets() {
        const VAULT: &str = "context app.vault

consumes bynk { Secret }

capability Vault {
  fn charge(amount: Int, token: Secret) -> Effect[()]
}

provides Vault = NoVault {
  fn charge(amount: Int, token: Secret) -> Effect[()] {
    Effect.pure(())
  }
}
";
        let trace = |field: &str| {
            crate::testkit::analyse(&[
                ("app/vault.bynk", VAULT),
                (
                    "app/tests/vault.test.bynk",
                    &format!(
                        "suite app.vault {{\n  case \"c\" {{\n    let calls = trace(Vault.charge)\n    expect calls.all((c) => c.{field} == 1)\n  }}\n}}\n"
                    ),
                ),
            ])
        };
        let note = "which are not recorded";
        let secret = trace("token");
        secret.assert_reports("bynk.types.unknown_field");
        assert!(
            secret.notes().iter().any(|n| n.contains(note)),
            "{:?}",
            secret.notes()
        );
        let typo = trace("amout");
        typo.assert_reports("bynk.types.unknown_field");
        assert!(
            !typo.notes().iter().any(|n| n.contains(note)),
            "{:?}",
            typo.notes()
        );
        // A field the record holds is read as before.
        trace("amount").assert_clean();
    }

    /// The case of #1931 and #1934: a method on a value of the handler's
    /// result type checks, and a wrong one is reported against that type.
    #[test]
    fn an_http_outcome_has_the_handlers_result_type() {
        let get = "    let r <- api.GET(\"/name\") by Visitor\n";
        case(&format!("{get}    match r {{\n      Ok(v) => expect v.length() == 3\n      _ => expect false\n    }}"))
            .assert_clean();
        case(&format!("{get}    match r {{\n      Ok(v) => expect v.nosuch() == 3\n      _ => expect false\n    }}"))
            .assert_reports("bynk.types.method_not_found");
        case(&format!(
            "{get}    expect r is Ok(v) && v.startsWith(\"a\")"
        ))
        .assert_clean();
        case(&format!("{get}    expect r == Ok(\"ada\")")).assert_clean();
        let item = "    let r <- api.GET(\"/item\") by Visitor\n";
        case(&format!(
            "{item}    expect r is Ok(i) && i.sku.length() == 1"
        ))
        .assert_clean();
        case(&format!("{item}    expect r is Ok(i) && i.nosuch == 1"))
            .assert_reports("bynk.types.unknown_field");
    }

    /// A payload of fixed type binds it, as before; the arms are checked by
    /// the ordinary rules.
    #[test]
    fn fixed_payloads_and_arms_are_checked() {
        let get = "    let r <- api.GET(\"/x\") by Visitor\n";
        case(&format!("{get}    match r {{\n      Raw(body, ct) => expect body.length() == 2 && ct.startsWith(\"text/\")\n      _ => expect false\n    }}"))
            .assert_clean();
        case(&format!("{get}    match r {{\n      Raw(_, _) => expect nope == 1\n      _ => expect false\n    }}"))
            .assert_reports("bynk.resolve.unknown_name");
        case(&format!("{get}    match r {{\n      BadRequest(m) | NotFound => expect m.length() == 9\n      _ => expect false\n    }}"))
            .assert_reports("bynk.types.or_pattern_binding_mismatch");
        // #4550: a case body's patterns are checked for a name bound twice.
        case(&format!("{get}    match r {{\n      Raw(b, b) => expect b.length() == 2\n      _ => expect false\n    }}"))
            .assert_reports("bynk.types.duplicate_pattern_binding");
        case(&format!("{get}    expect r is Bogus(_)"))
            .assert_reports("bynk.types.is_unknown_variant");
    }

    /// An `on call` handler's return type is what the case binds.
    #[test]
    fn a_call_outcome_has_the_handlers_return_type() {
        case("    let n <- calc.call(2)\n    expect n.abs() == 2").assert_clean();
        case("    let n <- calc.call(2)\n    expect n.length() == 2")
            .assert_reports("bynk.types.method_not_found");
    }

    /// cron and queue handlers are typed by their return types too, so a
    /// queue verdict is matchable.
    #[test]
    fn cron_and_queue_outcomes_are_typed() {
        case("    let r <- sweeper.schedule(\"0 0 * * *\")\n    match r {\n      Ok(_) => expect true\n      Err(e) => expect e.length() > 0\n    }")
            .assert_clean();
        case("    let r <- intake.message(Item { sku: \"x\" })\n    expect r is Ack")
            .assert_clean();
        case("    let r <- intake.message(Item { sku: \"x\" })\n    match r {\n      Retry(why) => expect why.length() > 0\n      RetryAfter(_, _) => expect false\n      Ack => expect true\n      _ => expect false\n    }")
            .assert_clean();
        case("    let r <- intake.message(Item { sku: \"x\" })\n    expect r is Ok(_)")
            .assert_reports("bynk.types.is_unknown_variant");
    }

    /// #4279: only a `system` case's verdict can be `Undecodable`, so a lower tier's arm or `is`
    /// test of it warns.
    #[test]
    fn an_undecodable_pattern_warns_below_system() {
        for body in [
            "    let r <- intake.message(Item { sku: \"x\" })\n    expect !(r is Undecodable)",
            "    let r <- intake.message(Item { sku: \"x\" })\n    match r {\n      Ack => expect true\n      Undecodable => expect false\n      _ => expect false\n    }",
        ] {
            case(body).assert_reports("bynk.queue.undecodable_unreachable");
        }
    }

    /// The context of `385_system_wire_rejection`, cut down.
    const CART_API: &str = "context shop.api

type UserId = String where NonEmpty
actor User { auth = Bearer(secret = \"AUTH_SECRET\"), identity = UserId }

type Item = { sku: String }

service api from http {
  on POST(\"/cart\") (body: Item) -> Effect[HttpResult[Item]] by u: User {
    Created(body)
  }
}
";

    fn system_case(body: &str) -> crate::testkit::Analysed {
        crate::testkit::analyse(&[
            ("shop/api.bynk", CART_API),
            (
                "shop/tests/api.test.bynk",
                &format!("suite shop.api as system {{\n  case \"c\" {{\n{body}\n  }}\n}}\n"),
            ),
        ])
    }

    /// A typed `system`-tier call decodes the handler's `HttpResult`.
    #[test]
    fn a_typed_system_call_is_the_handlers_result() {
        system_case("    let r <- api.POST(\"/cart\", Item { sku: \"w\" }) by User(\"a\")\n    expect r is Created(i) && i.sku == \"w\"")
            .assert_clean();
        system_case("    let r <- api.POST(\"/cart\", Item { sku: \"w\" }) by User(\"a\")\n    expect r is Rejected(_)")
            .assert_reports("bynk.types.is_unknown_variant");
    }

    /// `Wire`, `by Nobody` and a wrong method observe the boundary, so they
    /// yield an `HttpOutcome`: its kinds are checked, and `Handled` carries
    /// the handler's `HttpResult`.
    #[test]
    fn a_call_past_the_handlers_types_is_an_http_outcome() {
        let wire = "    let r <- api.POST(\"/cart\", Wire(\"{}\")) by User(\"a\")\n";
        system_case(&format!("{wire}    match r {{\n      Rejected(RefinementViolation(d)) => expect d.length() > 0\n      Rejected(_) => expect false\n      Handled(Created(i)) => expect i.sku == \"w\"\n      Handled(_) => expect false\n    }}"))
            .assert_clean();
        system_case(&format!("{wire}    match r {{\n      Rejected(Unauthorized(d)) => expect true\n      _ => expect false\n    }}"))
            .assert_reports("bynk.types.pattern_arity");
        system_case(&format!("{wire}    expect r is Rejected(Refinement(_))"))
            .assert_reports("bynk.types.unknown_variant_in_pattern");
        system_case(&format!("{wire}    expect r is Created(_)"))
            .assert_reports("bynk.types.is_unknown_variant");
        system_case("    let r <- api.POST(\"/cart\", Item { sku: \"w\" }) by Nobody\n    expect r is Rejected(Unauthorized)")
            .assert_clean();
        // Both at once (the raw no-auth driver) is still an `HttpOutcome`.
        system_case("    let r <- api.POST(\"/cart\", Wire(\"{}\")) by Nobody\n    expect r is Rejected(Unauthorized)")
            .assert_clean();
        system_case(
            "    let r <- api.POST(\"/cart\", Wire(\"{}\")) by Nobody\n    expect r is Created(_)",
        )
        .assert_reports("bynk.types.is_unknown_variant");
        system_case(
            "    let r <- api.DELETE(\"/cart\")\n    expect r is Rejected(MethodNotAllowed)",
        )
        .assert_clean();
        system_case("    let r <- api.DELETE(\"/cart\")\n    expect r is NotFound")
            .assert_reports("bynk.types.is_unknown_variant");
    }
}

#[cfg(test)]
mod prelude_result_tests {
    /// #4618: a context whose services return `bynk` prelude records, which it takes with
    /// `consumes bynk`. The `http` service gives a `system` suite its serialisation edge.
    const ORDERS: &str = "context shop.orders

consumes bynk { CloseInfo, Cookie }

type UserId = String where NonEmpty
actor User { auth = Bearer(secret = \"AUTH_SECRET\"), identity = UserId }

service api from http {
  on GET(\"/ping\") () -> Effect[HttpResult[String]] by u: User {
    Ok(\"pong\")
  }
}

service one {
  on call() -> Effect[CloseInfo] by Caller {
    Effect.pure(CloseInfo { code: 1000, reason: \"done\", clean: true })
  }
}

service many {
  on call() -> Effect[List[CloseInfo]] by Caller {
    Effect.pure([CloseInfo { code: 1000, reason: \"done\", clean: true }])
  }
}

service session {
  on call() -> Effect[Cookie] by Caller {
    Effect.pure(Cookie { name: \"sid\", value: \"a\" })
  }
}
";

    fn system(body: &str) -> crate::testkit::Analysed {
        crate::testkit::analyse(&[
            ("shop/orders.bynk", ORDERS),
            (
                "shop/tests/orders.test.bynk",
                &format!("suite shop.orders as system {{\n  case \"c\" {{\n{body}\n  }}\n}}\n"),
            ),
        ])
    }

    /// A `system` case binds the result of a service whose signature names a prelude record, a
    /// list of one, or the prelude `Cookie`, and reads it as the type the service declares.
    #[test]
    fn a_system_call_has_the_prelude_type_its_service_declares() {
        for body in [
            "    let c <- shop.orders.one()\n    expect c.code == 1000",
            "    let cs <- shop.orders.many()\n    expect cs.length() == 1",
            "    let k <- shop.orders.session()\n    expect k.name == \"sid\"",
        ] {
            system(body).assert_clean();
        }
        // It is the declared type, not any type: a field the record lacks is refused.
        system("    let c <- shop.orders.one()\n    expect c.nope == 1")
            .assert_reports("bynk.types.unknown_field");
    }

    /// A prelude type a record of the context's own holds is resolved as well: the walk goes
    /// through the context's own types, not only the ones a signature names.
    const WRAPPED: &str = "context shop.orders

consumes bynk { Cookie }

type UserId = String where NonEmpty
actor User { auth = Bearer(secret = \"AUTH_SECRET\"), identity = UserId }

service api from http {
  on GET(\"/ping\") () -> Effect[HttpResult[String]] by u: User {
    Ok(\"pong\")
  }
}

type Session = { cookie: Cookie, user: String }

service session {
  on call() -> Effect[Session] by Caller {
    Effect.pure(Session { cookie: Cookie { name: \"sid\", value: \"a\" }, user: \"ada\" })
  }
}
";

    #[test]
    fn a_prelude_type_inside_a_record_of_the_context_resolves() {
        let suite = "suite shop.orders as system {\n  case \"c\" {\n    let s <- shop.orders.session()\n    expect s.cookie.name == \"sid\"\n  }\n}\n";
        crate::testkit::analyse(&[
            ("shop/orders.bynk", WRAPPED),
            ("shop/tests/orders.test.bynk", suite),
        ])
        .assert_clean();
        crate::testkit::analyse(&[
            ("shop/orders.bynk", WRAPPED),
            (
                "shop/web.bynk",
                "context shop.web\n\nconsumes shop.orders\n\nservice w {\n  on call() -> Effect[String] by Caller {\n    let s <- shop.orders.session()\n    Effect.pure(s.cookie.name)\n  }\n}\n",
            ),
        ])
        .assert_clean();
    }

    /// `bynk.crypto` is a first-party adapter too.
    #[test]
    fn a_crypto_type_in_a_signature_resolves() {
        let orders = "context shop.orders

consumes bynk.crypto { CryptoError }

type UserId = String where NonEmpty
actor User { auth = Bearer(secret = \"AUTH_SECRET\"), identity = UserId }

service api from http {
  on GET(\"/ping\") () -> Effect[HttpResult[String]] by u: User {
    Ok(\"pong\")
  }
}

service check {
  on call() -> Effect[Result[String, CryptoError]] by Caller {
    Effect.pure(Ok(\"fine\"))
  }
}
";
        let suite = "suite shop.orders as system {\n  case \"c\" {\n    let r <- shop.orders.check()\n    expect r is Ok(_)\n  }\n}\n";
        let a = crate::testkit::analyse(&[
            ("shop/orders.bynk", orders),
            ("shop/tests/orders.test.bynk", suite),
        ]);
        // `bynk.crypto` is experimental, which is reported; the call's result is not read as `()`.
        assert!(
            !a.categories().contains(&"bynk.effect.bind_on_non_effect"),
            "{:?}",
            a.categories()
        );
    }

    /// #4619: a prelude type the target consumes is in scope for a `system` case when no service
    /// signature names it. The record is checked like any other (a wrong field is refused), where
    /// it was left unchecked and a method on a list of them recorded no callee.
    #[test]
    fn a_consumed_prelude_type_no_signature_names_is_checked_in_a_system_case() {
        let orders = ORDERS.replace(
            "consumes bynk { CloseInfo, Cookie }",
            "consumes bynk { CloseInfo }",
        );
        let orders = orders
            .split("service one {")
            .next()
            .expect("the part before `one`")
            .to_string();
        let suite = |body: &str| {
            format!("suite shop.orders as system {{\n  case \"c\" {{\n{body}\n  }}\n}}\n")
        };
        let good = suite(
            "    let cs = [CloseInfo { code: 1000, reason: \"d\", clean: true }]\n    expect cs.length() == 1",
        );
        crate::testkit::analyse(&[
            ("shop/orders.bynk", &orders),
            ("shop/tests/orders.test.bynk", &good),
        ])
        .assert_clean();
        let bad = suite(
            "    let cs = [CloseInfo { code: 1000, reason: \"d\", clean: true, nope: 1 }]\n    expect cs.length() == 1",
        );
        crate::testkit::analyse(&[
            ("shop/orders.bynk", &orders),
            ("shop/tests/orders.test.bynk", &bad),
        ])
        .assert_reports("bynk.resolve.unknown_field");
    }

    /// A braced `consumes` brings in only the names it lists: the view holds `CloseInfo`, which
    /// the target consumed, and not `Cookie`, a `bynk` type the braces leave out, so a wrong
    /// field is refused on the one and the other record is not seeded into the view.
    #[test]
    fn a_prelude_type_a_braced_consumes_leaves_out_is_not_seeded_into_a_system_view() {
        let orders = ORDERS.replace(
            "consumes bynk { CloseInfo, Cookie }",
            "consumes bynk { CloseInfo }",
        );
        let orders = orders
            .split("service one {")
            .next()
            .expect("the part before `one`")
            .to_string();
        let case = |record: &str| {
            let suite = format!(
                "suite shop.orders as system {{\n  case \"c\" {{\n    let r = {record}\n    expect true\n  }}\n}}\n"
            );
            crate::testkit::analyse(&[
                ("shop/orders.bynk", &orders),
                ("shop/tests/orders.test.bynk", &suite),
            ])
            .categories()
            .contains(&"bynk.resolve.unknown_field")
        };
        assert!(case(
            "CloseInfo { code: 1, reason: \"r\", clean: true, nope: 1 }"
        ));
        assert!(
            !case("Cookie { name: \"a\", value: \"b\", nope: 1 }"),
            "`Cookie` is not in the view, so its record is not checked"
        );
    }

    /// #4644: a type the `system` suite itself consumes (and the target does not) is in the view,
    /// so a record built from it is checked: a wrong field is refused, and a static call among
    /// its fields (`Instant.fromEpochMillis`) records its callee.
    #[test]
    fn a_first_party_type_only_the_system_suite_consumes_is_checked() {
        let orders = ORDERS.replace(
            "consumes bynk { CloseInfo, Cookie }",
            "consumes bynk { CloseInfo }",
        );
        let orders = orders
            .split("service one {")
            .next()
            .expect("the part before `one`")
            .to_string();
        let suite = |fields: &str| {
            format!(
                "suite shop.orders as system {{\n  consumes bynk {{ EventEnvelope }}\n\n  case \"c\" {{\n    let e = EventEnvelope {{ eventId: \"e\", publisherId: \"p\", emittedAt: Instant.fromEpochMillis(0), schemaVersion: 1{fields} }}\n    expect e.schemaVersion == 1\n  }}\n}}\n"
            )
        };
        crate::testkit::analyse(&[
            ("shop/orders.bynk", &orders),
            ("shop/tests/orders.test.bynk", &suite("")),
        ])
        .assert_clean();
        crate::testkit::analyse(&[
            ("shop/orders.bynk", &orders),
            ("shop/tests/orders.test.bynk", &suite(", nope: 1")),
        ])
        .assert_reports("bynk.resolve.unknown_field");
    }

    /// The same holds for a consuming context: a call is typed by the callee's signature
    /// whether or not the caller names the prelude record itself.
    #[test]
    fn a_consumers_call_has_the_prelude_type_the_service_declares() {
        for consumes in [
            "consumes shop.orders",
            "consumes shop.orders\nconsumes bynk { CloseInfo }",
        ] {
            crate::testkit::analyse(&[
                ("shop/orders.bynk", ORDERS),
                (
                    "shop/web.bynk",
                    &format!(
                        "context shop.web\n\n{consumes}\n\nservice w {{\n  on call() -> Effect[Int] by Caller {{\n    let c <- shop.orders.one()\n    Effect.pure(c.code)\n  }}\n}}\n"
                    ),
                ),
            ])
            .assert_clean();
        }
    }
}

#[cfg(test)]
mod participant_tests {
    use super::*;

    /// `(publisher, event)` → its subscribers, as
    /// `symbols::discover_event_subscribers` builds it.
    type Subscribers = BTreeMap<(String, String), Vec<(String, String)>>;

    /// `ops.hub` consumes `ops.store` and the `bynk` adapter, and publishes
    /// `Ping`. `ops.audit` subscribes to it and consumes `ops.archive`, a
    /// context outside `ops.hub`'s closure. `ops.store` publishes `Saved`, to
    /// which `ops.mirror` subscribes, and `ops.audit` publishes `Noted`, to
    /// which `ops.digest` subscribes.
    fn project() -> (
        HashMap<String, Vec<String>>,
        BTreeMap<String, UnitKind>,
        Subscribers,
    ) {
        let edges = [
            ("ops.hub", &["ops.store", "bynk"][..]),
            ("ops.audit", &["ops.hub", "ops.archive"][..]),
            ("ops.mirror", &["ops.store"][..]),
            ("ops.digest", &["ops.audit"][..]),
        ];
        let unit_consumes = edges
            .iter()
            .map(|(u, ds)| (u.to_string(), ds.iter().map(|d| d.to_string()).collect()))
            .collect();
        let mut kinds: BTreeMap<String, UnitKind> = [
            "ops.hub",
            "ops.store",
            "ops.audit",
            "ops.archive",
            "ops.mirror",
            "ops.digest",
        ]
        .iter()
        .map(|c| (c.to_string(), UnitKind::Context))
        .collect();
        kinds.insert("bynk".to_string(), UnitKind::Adapter);
        let sub = |owner: &str, event: &str, ctx: &str| {
            (
                (owner.to_string(), event.to_string()),
                vec![(ctx.to_string(), "On".to_string())],
            )
        };
        let subscribers = [
            sub("ops.hub", "Ping", "ops.audit"),
            sub("ops.store", "Saved", "ops.mirror"),
            sub("ops.audit", "Noted", "ops.digest"),
        ]
        .into_iter()
        .collect();
        (unit_consumes, kinds, subscribers)
    }

    /// A case reaches the target's `consumes` closure: contexts only, the
    /// target first.
    #[test]
    fn participants_are_the_consumes_closure() {
        let (consumes, kinds, _) = project();
        assert_eq!(
            infer_participants("ops.hub", &consumes, &kinds),
            ["ops.hub", "ops.store"]
        );
    }

    /// #1959: the harness also stands up the target's subscriber and its own
    /// closure (`ops.archive`), a non-target participant's subscriber
    /// (`ops.mirror`), and a subscriber's subscriber (`ops.digest`).
    #[test]
    fn the_harness_adds_subscribers_and_their_closures_transitively() {
        let (consumes, kinds, subscribers) = project();
        assert_eq!(
            infer_harness_participants("ops.hub", &consumes, &kinds, &subscribers),
            [
                "ops.hub",
                "ops.store",
                "ops.audit",
                "ops.mirror",
                "ops.archive",
                "ops.digest"
            ]
        );
    }

    /// With no subscribers the two sets agree.
    #[test]
    fn without_subscribers_the_harness_is_the_case_set() {
        let (consumes, kinds, _) = project();
        assert_eq!(
            infer_harness_participants("ops.hub", &consumes, &kinds, &BTreeMap::new()),
            infer_participants("ops.hub", &consumes, &kinds)
        );
    }
}

/// #2018: the `is`-pattern comparison the history restate check uses. It is
/// conservative: two patterns are equal only when they are written alike.
#[cfg(test)]
mod history_pattern_tests {
    use super::*;

    fn ident(name: &str) -> Ident {
        Ident {
            name: name.to_string(),
            span: Span::default(),
        }
    }

    fn variant(type_name: Option<&str>, name: &str) -> Pattern {
        Pattern::Variant {
            type_name: type_name.map(ident),
            variant: ident(name),
            bindings: Vec::new(),
            span: Span::default(),
        }
    }

    fn payload_variant(name: &str) -> Pattern {
        Pattern::Variant {
            type_name: None,
            variant: ident(name),
            bindings: vec![PatternBinding {
                kind: PatternBindingKind::Positional {
                    pattern: Pattern::Wildcard(Span::default()),
                },
                span: Span::default(),
            }],
            span: Span::default(),
        }
    }

    fn int(n: i64) -> Pattern {
        Pattern::Literal {
            value: LiteralValue::Int(n),
            text: None,
            span: Span::default(),
        }
    }

    #[test]
    fn same_payload_free_variant_matches() {
        assert!(history_pattern_matches(
            &variant(None, "Closed"),
            &variant(None, "Closed")
        ));
        assert!(history_pattern_matches(
            &variant(Some("Status"), "Closed"),
            &variant(Some("Status"), "Closed")
        ));
    }

    #[test]
    fn different_variant_names_do_not_match() {
        assert!(!history_pattern_matches(
            &variant(None, "Open"),
            &variant(None, "Closed")
        ));
    }

    #[test]
    fn qualifier_present_vs_absent_does_not_match() {
        assert!(!history_pattern_matches(
            &variant(Some("Status"), "Closed"),
            &variant(None, "Closed")
        ));
        assert!(!history_pattern_matches(
            &variant(None, "Closed"),
            &variant(Some("Status"), "Closed")
        ));
        assert!(!history_pattern_matches(
            &variant(Some("Status"), "Closed"),
            &variant(Some("Other"), "Closed")
        ));
    }

    #[test]
    fn literals_match_by_value() {
        assert!(history_pattern_matches(&int(3), &int(3)));
        assert!(!history_pattern_matches(&int(3), &int(4)));
        assert!(!history_pattern_matches(&int(3), &variant(None, "Closed")));
    }

    #[test]
    fn payload_variants_match_by_their_payload_patterns() {
        assert!(history_pattern_matches(
            &payload_variant("Some"),
            &payload_variant("Some")
        ));
        assert!(!history_pattern_matches(
            &payload_variant("Some"),
            &variant(None, "Some")
        ));
    }

    #[test]
    fn alternatives_match_in_the_order_written() {
        let or = |names: &[&str]| {
            Pattern::Or(
                names.iter().map(|n| variant(None, n)).collect(),
                Span::default(),
            )
        };
        assert!(history_pattern_matches(&or(&["A", "B"]), &or(&["A", "B"])));
        assert!(!history_pattern_matches(&or(&["A", "B"]), &or(&["B", "A"])));
        assert!(!history_pattern_matches(&or(&["A", "B"]), &or(&["A"])));
        assert!(!history_pattern_matches(
            &or(&["A", "B"]),
            &variant(None, "A")
        ));
    }

    #[test]
    fn a_name_the_invariant_binds_is_not_the_state_field() {
        let parse = |text: &str| {
            let tokens = bynk_syntax::lexer::tokenize(text).expect("lexes");
            bynk_syntax::parser::parse_unit(&tokens, text).expect("parses")
        };
        // Whether `body` over the step restates the invariant `declared`.
        let restates = |declared: &str, body: &str| {
            let context = parse(&format!(
                "context a\n\nagent A {{\n\tkey id: String\n\n\tstore x: Cell[Option[Int]] = None\n\tstore n: Cell[Int] = 0\n\n\tinvariant i: {declared}\n\n\ton call go() -> Effect[()] {{ () }}\n}}\n"
            ));
            let suite = parse(&format!(
                "suite a\n\nproperty \"p\" {{\n\tfor all run: History[A] {{\n\t\texpect run.all((s) => {body})\n\t}}\n}}\n"
            ));
            let (SourceUnit::Context(c), SourceUnit::Suite(t)) = (&context, &suite) else {
                panic!("a context and a suite");
            };
            let Some(CommonsItem::Agent(agent)) = c.items.first() else {
                panic!("an agent");
            };
            history_restates_invariant(&t.properties[0], "run", agent)
        };
        let declared = "!(x is Some(n) && n < 0)";
        assert!(restates(declared, "!(s.new.x is Some(n) && n < 0)"));
        assert!(!restates(declared, "!(s.new.x is Some(n) && s.new.n < 0)"));
        assert!(!restates(declared, "!(s.new.x is Some(m) && m < 0)"));
        assert!(restates("n >= 0", "s.new.n >= 0"));
    }
}

/// #2052: the `svc.event(e)` address's checks that the fixtures don't pin
/// (a note's text) or that need a project shape of their own.
#[cfg(test)]
mod event_address_tests {
    use crate::testkit::analyse;

    const ORDER: &str =
        "context shop.order\n\nexports transparent { Placed }\n\nevent Placed = { id: String }\n";

    fn ledger(consumes: &str, extra: &str) -> String {
        format!(
            "context shop.ledger\n\n{consumes}\n{extra}\nservice OnPlaced from Events(Placed) {{\n  on event(e: Placed) -> Effect[()] {{\n    ()\n  }}\n}}\n"
        )
    }

    fn suite(body: &str) -> String {
        format!("suite shop.ledger {{\n  case \"c\" {{\n{body}\n  }}\n}}\n")
    }

    #[test]
    fn an_envelope_the_suite_cannot_name_notes_consumes_bynk() {
        let a = analyse(&[
            ("shop/order.bynk", ORDER),
            ("shop/ledger.bynk", &ledger("consumes shop.order", "")),
            (
                "shop/tests/ledger.test.bynk",
                &suite("    let _ <- OnPlaced.event(Placed { id: \"o1\" }, \"evt-1\")"),
            ),
        ]);
        let e = a
            .analysis
            .errors
            .iter()
            .find(|e| e.error.category == "bynk.types.argument_mismatch")
            .expect("an argument mismatch on the envelope");
        assert!(
            e.error
                .notes
                .iter()
                .any(|n| n.contains("must `consumes bynk`")),
            "expected the `consumes bynk` note, got {:?}",
            e.error.notes
        );
    }

    #[test]
    fn a_same_named_event_outside_the_targets_scope_is_a_plain_mismatch() {
        // `shop.archive` declares an event `Note`, but the target doesn't
        // consume it; the target's own `Note` is a record, not an event.
        let a = analyse(&[
            ("shop/order.bynk", ORDER),
            (
                "shop/archive.bynk",
                "context shop.archive\n\nevent Note = { text: String }\n",
            ),
            (
                "shop/ledger.bynk",
                &ledger("consumes shop.order", "\ntype Note = { text: String }\n"),
            ),
            (
                "shop/tests/ledger.test.bynk",
                &suite("    let _ <- OnPlaced.event(Note { text: \"n\" })"),
            ),
        ]);
        a.assert_reports("bynk.types.argument_mismatch");
        assert!(
            !a.categories().contains(&"bynk.test.event_not_subscribed"),
            "a record named like an unconsumed context's event is not an event: {:?}",
            a.categories()
        );
    }

    #[test]
    fn a_same_named_event_in_an_unconsumed_context_leaves_the_publisher_unique() {
        let a = analyse(&[
            ("shop/order.bynk", ORDER),
            (
                "shop/archive.bynk",
                "context shop.archive\n\nexports transparent { Placed }\n\nevent Placed = { id: String }\n",
            ),
            ("shop/ledger.bynk", &ledger("consumes shop.order", "")),
            (
                "shop/tests/ledger.test.bynk",
                // #3536: a suite consumes what it names.
                &suite("    let _ <- OnPlaced.event(Placed { id: \"o1\" })")
                    .replace("{\n  case", "{\n  consumes shop.order\n  case"),
            ),
        ]);
        a.assert_clean();
    }

    #[test]
    fn two_consumed_publishers_refuse_a_default_envelope() {
        let a = analyse(&[
            ("shop/order.bynk", ORDER),
            (
                "shop/archive.bynk",
                "context shop.archive\n\nexports transparent { Placed }\n\nevent Placed = { id: String }\n",
            ),
            (
                "shop/ledger.bynk",
                &ledger("consumes shop.order\nconsumes shop.archive", ""),
            ),
            (
                "shop/tests/ledger.test.bynk",
                &suite("    let _ <- OnPlaced.event(Placed { id: \"o1\" })"),
            ),
        ]);
        a.assert_reports("bynk.test.event_publisher_ambiguous");
    }
}

/// #5157: a case that holds a `seed` is refused in a run against a real runtime
/// (`bynk.test.remote_unsupported_seed`): a deployment's storage is out of the runner's reach. The
/// code has no compiled explain example (a remote run needs a live deployment), so it is held here.
#[cfg(test)]
mod remote_seed_tests {
    use super::*;

    fn suite_case(body: &str) -> Case {
        let source = format!("suite app.cart {{\n  case \"c\" as system {{\n{body}\n  }}\n}}\n");
        let tokens = bynk_syntax::lexer::tokenize(&source).expect("lexes");
        let unit = bynk_syntax::parser::parse_unit(&tokens, &source).expect("parses");
        let bynk_syntax::ast::SourceUnit::Suite(suite) = unit else {
            panic!("a suite")
        };
        suite.cases.into_iter().next().expect("one case")
    }

    #[test]
    fn a_seed_is_refused_under_against() {
        let case = suite_case("    seed Cart(\"a\") raw \"{}\"\n    expect true");
        let refusal = remote_unsupported(&case, &HashMap::new()).expect("refused");
        assert_eq!(refusal.category, "bynk.test.remote_unsupported_seed");
    }

    #[test]
    fn a_seed_nested_in_a_branch_is_refused_too() {
        let case = suite_case(
            "    let _ = if true {\n      seed Cart(\"a\") raw \"{}\"\n      1\n    } else {\n      2\n    }\n    expect true",
        );
        assert!(block_has_seed(&case.body));
        assert!(remote_unsupported(&case, &HashMap::new()).is_some());
    }

    #[test]
    fn a_case_with_no_seed_is_not_refused_for_one() {
        let case = suite_case("    expect true");
        assert!(!block_has_seed(&case.body));
        assert!(remote_unsupported(&case, &HashMap::new()).is_none());
    }
}
