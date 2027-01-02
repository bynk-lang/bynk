//! The integration-suite module emitter: one TypeScript module per `suite … as integration`.
//!
//! Crate-hygiene D1 (#2982, PR 2): split out of `tests_emit.rs`.

use super::*;
use crate::emitter::RuntimeUse;
use crate::emitter::bindings::{BindingSource, WorkerBinding};
use bynk_check::firstparty::BYNK_UNIT;
// #1759: every namespace a test module imports, from one definition.
use crate::emitter::emit::test_scaffold_ns as test_ns;
use bynk_check::checker::Types;
use bynk_check::d1_migrations::D1Migrations;
use bynk_check::test_suites::{self};
use bynk_syntax::error::Severity;
use bynk_ts::{SourceMapBuilder, TsBinaryOp, TsDecl, TsExpr, TsProgram, TsStmt, TsType};
use std::sync::Arc;

/// The `try { <body> return { pass: true }; } catch (e) { … }` of an integration case runner. A
/// remote case also reports `retries: __bynkRetries`, how often `--settle` retried it.
fn case_try_stmt(
    body: Vec<TsStmt>,
    tail_span: Option<bynk_syntax::span::Span>,
    remote: bool,
) -> TsStmt {
    let mut guarded = body;
    let outcome = |pass: bool, extra: Vec<(String, TsExpr)>| {
        let mut entries = vec![("pass".to_string(), crate::ts_build::bool_lit(pass))];
        entries.extend(extra);
        if remote {
            entries.push(("retries".to_string(), ident("__bynkRetries")));
        }
        TsStmt::return_stmt(Some(TsExpr::object(entries)), None)
    };
    let mut return_pass = outcome(true, Vec::new());
    // The tail's checkpoint falls on the `return` when the tail added no statement of its own.
    return_pass.span = tail_span;
    guarded.push(return_pass);
    let failure = |message: TsExpr,
                   location: TsExpr,
                   violation: Option<TsExpr>,
                   detail: Option<TsExpr>| {
        let mut error = vec![
            bynk_ts::TsObjectEntry::prop("message".to_string(), message),
            bynk_ts::TsObjectEntry::prop("location".to_string(), location),
        ];
        error.extend(violation.map(|v| bynk_ts::TsObjectEntry::prop("violation".to_string(), v)));
        // #3980, #5217: what the failed expectation carries (`actual`, `failed`, `operands`),
        // from one runtime helper; absent otherwise.
        error.extend(detail.map(bynk_ts::TsObjectEntry::Spread));
        outcome(
            false,
            vec![("error".to_string(), TsExpr::object_entries(error))],
        )
    };
    let expectation_failure = crate::ts_build::if_(
        crate::ts_build::binary(
            TsBinaryOp::InstanceOf,
            ident("e"),
            ident("ExpectationError"),
        ),
        crate::ts_build::block(vec![failure(
            crate::ts_build::member(ident("e"), "message"),
            crate::ts_build::member(ident("e"), "location"),
            None,
            Some(call(ident("__bynkFailureDetail"), vec![ident("e")])),
        )]),
    );
    let other_failure = failure(
        call(ident("String"), vec![ident("e")]),
        crate::ts_build::str_lit("unknown"),
        Some(call(ident("__bynkViolationOf"), vec![ident("e")])),
        None,
    );
    TsStmt::try_catch(
        crate::ts_build::block(guarded),
        Some("e"),
        crate::ts_build::block(vec![expectation_failure, other_failure]),
        None,
    )
}

/// #2073: destructure, from each participant's namespace, the types the lowered case or a helper
/// names. The names are read off the trees the text was printed from (1B.3c), with every
/// participant type `provided` so that one spelled like a global (`Request`) is still found.
fn destructure_named_participant_types(
    case_out: &mut Vec<TsStmt>,
    participant_types: &[(String, Vec<String>)],
    trees: &[&[TsStmt]],
    unit_tables: &HashMap<String, UnitTable>,
) -> bool {
    let is_participant_type = |n: &str| {
        participant_types
            .iter()
            .any(|(_, names)| names.iter().any(|m| m == n))
    };
    // The walk reports a name only where a node uses it, so a participant type named inside
    // opaque text (a `Raw` statement) would not be destructured, and the case would fail to
    // compile. The lowering emits none today; this fails loudly, in tests, if that changes.
    //
    // 1B.5e: over every opaque statement at any depth (`raw_statement_texts`), not only the
    // top-level ones. The shallow form this replaces could not see a raw statement nested in a
    // function body, a `try` or an object method, which is where the harness's remaining two
    // sites sit.
    debug_assert!(
        trees.iter().all(|stmts| {
            bynk_ts::raw_statement_texts(stmts).iter().all(|text| {
                !participant_types
                    .iter()
                    .flat_map(|(_, names)| names)
                    .any(|n| text.contains(n.as_str()))
            })
        }),
        "a raw statement in a lowered case names a participant type, which the tree walk cannot see"
    );
    let used: HashSet<String> = trees
        .iter()
        .flat_map(|stmts| bynk_ts::unbound_names_in(stmts, is_participant_type))
        .collect();
    // #4613: the std `bynk` unit's types are named the same way (`(__x: CloseInfo) => …`), but a
    // name it shares with a TypeScript global (`Request`, `Response`) is left to the global: the
    // case's own drivers spell the global, and the lowering never spells the std one.
    let used_non_global: HashSet<String> = trees
        .iter()
        .flat_map(|stmts| bynk_ts::unbound_names_in(stmts, |_| false))
        .collect();
    let mut bound_std = false;
    for (p, names) in participant_types {
        let std = p == BYNK_UNIT;
        let used = if std { &used_non_global } else { &used };
        let named: Vec<String> = names
            .iter()
            .filter(|n| used.contains(*n))
            .cloned()
            .collect();
        if named.is_empty() {
            continue;
        }
        let Some(t) = unit_tables.get(p) else {
            continue;
        };
        let type_names = aliased_types(t, |n| named.contains(n));
        case_out.extend(emit_ns_destructure(&test_ns(p), &named, &type_names));
        bound_std |= std;
    }
    bound_std
}

/// #4613: the std `bynk` unit's types, as a `(unit, names)` entry for `participant_types`: a
/// lowered case names one when it annotates a lambda over a `CloseInfo` (`(__x: CloseInfo) => …`),
/// and the test module binds it from the unit's namespace as it does a participant's type. Pushed
/// after the participants, which keep any name they share with it; the names are reserved in
/// `harness_bound`, and destructured only when the lowered body names one.
fn std_unit_types(
    unit_tables: &HashMap<String, UnitTable>,
    view: &test_suites::SuiteView,
    harness_bound: &mut HashSet<String>,
) -> Option<(String, Vec<String>)> {
    let t = unit_tables.get(BYNK_UNIT)?;
    let mut names: Vec<String> = t
        .types
        .keys()
        .filter(|n| {
            !harness_bound.contains(*n)
                && view.types.get(*n).is_some_and(|d| {
                    let mine = &t.types[*n];
                    Arc::ptr_eq(d, mine) || d.span == mine.span
                })
        })
        .cloned()
        .collect();
    names.sort();
    harness_bound.extend(names.iter().cloned());
    Some((BYNK_UNIT.to_string(), names))
}

/// #3147, #3517: the `bynk.cloudflare` types a lowered case names though that unit is no participant:
/// the `D1` value types a peeked statement's parameters name, and the `TraceEvent` family a case
/// driving a `from tail` service builds. `(peeks, traces)` says which apply.
fn cloudflare_case_types(
    unit_tables: &HashMap<String, UnitTable>,
    (peeks, traces): (bool, bool),
    harness_bound: &mut HashSet<String>,
) -> Option<(String, Vec<String>)> {
    if !(peeks || traces) {
        return None;
    }
    let cloudflare = unit_tables.get(bynk_check::firstparty::CLOUDFLARE_UNIT)?;
    let d1: &[&str] = if peeks {
        &[
            "SqlError",
            "SqlReadError",
            "SqlRun",
            "SqlStatement",
            "SqlValue",
        ]
    } else {
        &[]
    };
    let trace: &[&str] = if traces {
        &[
            "TraceEvent",
            "TraceException",
            "TraceLevel",
            "TraceLog",
            "TraceOutcome",
            "TraceRequest",
            "TraceSchedule",
        ]
    } else {
        &[]
    };
    let names: Vec<String> = d1
        .iter()
        .chain(trace)
        .copied()
        .filter(|n| cloudflare.types.contains_key(*n) && !harness_bound.contains(*n))
        .map(str::to_string)
        .collect();
    harness_bound.extend(names.iter().cloned());
    Some((bynk_check::firstparty::CLOUDFLARE_UNIT.to_string(), names))
}

/// `import * as __ns_bynk_cloudflare from "../bynk/cloudflare.js"`, the namespace a case's
/// `bynk.cloudflare` types come from.
fn cloudflare_namespace_import() -> TsStmt {
    let cloudflare = bynk_check::firstparty::CLOUDFLARE_UNIT;
    TsStmt::decl(
        TsDecl::ImportNamespace {
            type_only: false,
            alias: test_ns(cloudflare),
            from: sibling_specifier(
                &relative_import_for_test(&commons_dir_for(cloudflare)),
                "js",
            ),
        },
        None,
    )
}

/// #4613: `import * as __ns_bynk from "../bynk.js"`, the namespace a case's std types come from.
fn std_namespace_import() -> TsStmt {
    TsStmt::decl(
        TsDecl::ImportNamespace {
            type_only: false,
            alias: test_ns(BYNK_UNIT),
            from: sibling_specifier(&relative_import_for_test(&commons_dir_for(BYNK_UNIT)), "js"),
        },
        None,
    )
}

/// Whether the finished tree names `name` and nothing in it binds it, so the module must import it.
fn tree_names(stmts: &[TsStmt], name: &str) -> bool {
    bynk_ts::unbound_names_in(stmts, |_| true)
        .iter()
        .any(|n| n == name)
}

/// #5760: `import type { Cookie as bynk__Cookie } from "../bynk.js"`, for a case whose cookies are held under
/// a key of their own because a participant's type is also named `Cookie`
/// ([`test_suites::STD_COOKIE_KEY`]).
fn keyed_cookie_import(stmts: &[TsStmt]) -> Option<TsStmt> {
    tree_names(stmts, test_suites::STD_COOKIE_KEY).then(|| {
        TsStmt::decl(
            TsDecl::Import {
                type_only: true,
                names: vec![test_suites::STD_COOKIE_IMPORT.to_string()],
                from: "../bynk.js".to_string(),
            },
            None,
        )
    })
}

/// The `Cookie` type imports a module needs: `Cookie` itself where a case `holds` cookies and names it,
/// and [`keyed_cookie_import`].
fn cookie_imports(holds: bool, stmts: &[TsStmt]) -> impl Iterator<Item = TsStmt> {
    // #4619: a case that binds its own `Cookie` (the std `bynk` types a case destructures, #4613)
    // shadows the import and leaves it unused.
    let plain = (holds && tree_names(stmts, "Cookie")).then(cookie_type_import);
    plain.into_iter().chain(keyed_cookie_import(stmts))
}

/// The namespace each type of the module's codecs is named through. First claim wins: `uses`
/// commons, then reached-type owners, then participants (the view keeps the first declaration of a
/// name). #5765: last, the std `bynk` unit, whose types a case reaches with no `uses` (`r.cookies()`).
fn codec_qualifiers(
    uses_targets: &[String],
    hidden: &BTreeMap<String, Vec<String>>,
    participants: &[String],
    view: &test_suites::SuiteView,
    unit_tables: &HashMap<String, UnitTable>,
) -> HashMap<String, String> {
    let std_unit = BYNK_UNIT.to_string();
    let owners = uses_targets
        .iter()
        .chain(hidden.keys())
        .chain(participants)
        .chain([&std_unit]);
    let mut qual: HashMap<String, String> = HashMap::new();
    for u in owners {
        if let Some(table) = unit_tables.get(u) {
            let ns = test_ns(u);
            for n in table.types.keys() {
                qual.entry(n.clone()).or_insert_with(|| ns_qualifier(&ns));
            }
        }
    }
    for (n, owner) in &view.hidden {
        qual.insert(n.clone(), ns_qualifier(&test_ns(owner)));
    }
    qual
}

/// Emit a single integration-test module plus its [`RunnableTest`] pointer.
/// The module imports each participant's workers-mode handler namespace (for
/// serialise/deserialise) and Worker entry (for dispatch), builds an in-process
/// env graph wiring the Service Bindings, and runs each case across the wire.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_integration_module(
    suite: &str,
    // The contexts a case reaches (`infer_participants`).
    participants: &[String],
    // #1959: the contexts the harness stands up as Workers
    // (`infer_harness_participants`): `participants` plus event subscribers.
    harness_participants: &[String],
    context_bindings: Option<&BTreeMap<String, Vec<WorkerBinding>>>,
    uses_targets: &[String],
    view: &test_suites::SuiteView,
    cross_context: &resolver::CrossContextInfo,
    unit_tables: &HashMap<String, UnitTable>,
    cases: &[SystemCaseInput],
    // #1883, slice 3: `asset_harness`'s text, when the target ships assets.
    asset_harness: Option<Vec<TsStmt>>,
    // #2841: the module-level `string` constant for each fixture file a suite
    // here declares ([`fixture_consts`]).
    fixture_consts: Option<Vec<TsStmt>>,
    // #2138: a remote test build — drivers reach the target's URLs, and a case
    // a remote run can't honour is refused (into `errors`) or skipped.
    remote: Option<&crate::emit_model::RemoteTests>,
    // P4b (#2608): each `D1` database's migrations.
    d1_migrations: &D1Migrations,
    // #5368: where each context's Worker is, so a member of a `[deploy.workers]` group is
    // imported from its group's directory and named by it.
    layout: &bynk_project::worker_layout::WorkerLayout,
    errors: &mut Vec<CompileError>,
    tys: &Arc<Types>,
    // #3032 / #2991: whether any suite source calls `Json.encodePlain`.
    plain_json: bool,
    runtime_use: &RuntimeUse,
) -> Option<(PathBuf, TsProgram, Option<String>, RunnableTest)> {
    // #914: the test-scaffold module's runtime import list is emitted below as a
    // fixed set, but the bodies spliced into it lower through the ordinary `Bytes`
    // and boundary-codec paths. What those reach for is recorded here as they emit
    // and injected into the import line as a post-pass, the same shape
    // `emit_project` and `emit_worker_entry` use.
    //
    // #917 / #3032: a case body here can call `Json.decode[T]`/`Json.encode` on a
    // named type; `lower_json_codec_call` records the root on this `runtime_use`,
    // and the codec closure is generated for those roots after the cases lower
    // (below), as `emit_test_module` does for a unit suite.
    // #2991: a suite calling `Json.encodePlain` needs its own `Option` encoders to
    // carry the plain branch.
    runtime_use.set_plain_json(plain_json);
    // #5733: a participant's agent with timers goes by the harness clock (a remote run has none).
    let agent_timers = remote.is_none()
        && harness_participants.iter().any(|p| {
            unit_tables
                .get(p)
                .is_some_and(|t| t.agents.values().any(|a| a.has_timers()))
        });
    if agent_timers {
        runtime_use.note_agent_timers();
    }
    let sanitized = sanitise_suite(suite);
    let module_path = PathBuf::from(format!("tests/integration_{sanitized}.test.ts"));
    // #1486: `stmts` collects the module's own real top-level nodes instead of
    // `out: String` — printed once at the boundary via `bynk_ts::print_multi_
    // source`, which builds the source map itself (per-statement `nested_map`/
    // `nested_map_source_id` merges) rather than this function driving a
    // `SourceMapBuilder` by hand through `print_stmt_and_merge`.
    let mut stmts: Vec<TsStmt> = Vec::new();
    // v0.70: the integration module's own aggregate map. A `system` suite may
    // span several fragment files, so it is multi-source; each case's body is
    // registered under its own source (on first sight, in the case loop below)
    // and merged there via that case's own top-level `nested_map_source_id`.
    // v0.72: keyed on each fragment's absolute path so an editor breakpoint on
    // the real `.bynk` binds; the per-case `rel_path` stays the test-runner
    // location.
    let mut map = SourceMapBuilder::new();
    stmts.push(TsStmt::comment(
        "Generated by bynk — do not edit by hand.",
        None,
    ));
    stmts.push(TsStmt::comment(format!("system test: {suite}"), None));

    // Runtime imports. When a participant owns agents, also pull in the
    // Durable-Object namespace helper + types for the in-memory DO stubs.
    // #1486: this import statement's own final `names` depend on `runtime_use`,
    // which the case-body lowering loop below still populates as it runs — its
    // real construction is deferred to the end of this function (the same
    // reordering `emit_project`'s own `write_header` already does) and spliced
    // in at this fixed position (index 2, right after the two header comments
    // above) once every case has lowered.
    // #1959: what the harness binds, from each harness participant's own
    // Worker bindings.
    // `None` only when earlier errors stop the build, so nothing runs this
    // module; otherwise every context has a list (review of #1964).
    let empty = Vec::new();
    let bindings_of = |p: &String| {
        debug_assert!(
            context_bindings.is_none_or(|all| all.contains_key(p)),
            "harness participant `{p}` has no binding list"
        );
        context_bindings
            .and_then(|all| all.get(p))
            .unwrap_or(&empty)
    };
    let runtime_import = emitter::runtime_import_for(&module_path, ImportExt::Js);
    let import_idx = stmts.len();

    // Per-participant: workers handler namespace + Worker entry default export,
    // and the events fan-out class of one that emits (#1959).
    for p in harness_participants {
        let ns = test_ns(p);
        let dir = layout.dir(p);
        // A case's codecs and the agent classes come from here; a subscriber
        // the harness only stands up, with no agent, needs neither.
        let has_agent = bindings_of(p)
            .iter()
            .any(|b| matches!(b.source, BindingSource::Agent { .. }));
        if participants.contains(p) || has_agent {
            stmts.push(TsStmt::decl(
                TsDecl::ImportNamespace {
                    type_only: false,
                    alias: ns.clone(),
                    from: member_specifier(layout, p, "handlers"),
                },
                None,
            ));
        }
        stmts.push(TsStmt::decl(
            TsDecl::import_default(worker_binding_name(&ns), worker_specifier(&dir, "index")),
            None,
        ));
    }

    // `uses` commons (for constructing arguments).
    let mut uses_imports: Vec<(String, String)> = Vec::new();
    for u in uses_targets {
        let ns = test_ns(u);
        let path = relative_import_for_test(&commons_dir_for(u));
        uses_imports.push((ns, path));
    }
    // #1814: and the commons owning each type the harness view reaches.
    let hidden = hidden_by_owner(&view.hidden);
    for owner in hidden.keys() {
        let path = relative_import_for_test(&commons_dir_for(owner));
        uses_imports.push((test_ns(owner), path));
    }
    // #1883, slice 3: the unit owning each asset a case may name. A
    // participant's own assets are exported by its `handlers.js` (already
    // imported above); a commons' come from that commons' module.
    let asset_owners = system_asset_owners(view, participants, unit_tables);
    for owner in asset_owners.keys() {
        if !participants.contains(owner) {
            let path = relative_import_for_test(&commons_dir_for(owner));
            uses_imports.push((test_ns(owner), path));
        }
    }
    uses_imports.sort();
    uses_imports.dedup();
    for (ns, path) in &uses_imports {
        stmts.push(TsStmt::decl(
            TsDecl::ImportNamespace {
                type_only: false,
                alias: ns.clone(),
                from: sibling_specifier(path, "js"),
            },
            None,
        ));
    }
    // #4613: where the std `bynk` namespace is imported, when a case names one of its types.
    let std_import_at = stmts.len();
    let mut std_namespace_used = false;

    // Expectation helper used by lowered `expect` statements — committed `.ts`
    // source (Decision C), carried as one `Raw` statement. Its own text already
    // ends in a blank line, so the harness statement right after it suppresses
    // the printer's own automatic lead-in blank (`no_blank_before`) rather than
    // stacking a second one on top.
    stmts.extend(expectation_runtime(
        cases.iter().any(|c| c.case.name == super::EVAL_CASE),
    ));
    // #1883, slice 3: the embedded files and `__bynkAssetGet`, for an asset
    // fetch in a case.
    if let Some(assets) = &asset_harness {
        stmts.extend(assets.iter().cloned());
    }
    if let Some(consts) = &fixture_consts {
        stmts.extend(consts.iter().cloned());
    }

    // #1994: a participant whose handlers send with `detach` is driven with a
    // collecting execution context, settled before its response returns.
    // L7 (#2414): so is one with an `EdgeCache` instance, which purges
    // through that context's `cache` double.
    // #5368: and a member of a `[deploy.workers]` group, whose entry routes to its members
    // through a loopback that takes the context as `fetch`'s third argument whatever they send.
    let sends = |p: &String| {
        target_hands_off_to_exec(p, UnitKind::Context, unit_tables)
            || unit_tables
                .get(p)
                .is_some_and(|t| t.derived.values().any(|d| d.is_edge_cache()))
            || layout.is_member(p)
    };
    if harness_participants.iter().any(sends) {
        stmts.push(TestRuntimeModule::Send.splice());
    }
    // #5157: the helper a `seed` writes an instance's record with.
    if cases
        .iter()
        .any(|c| super::test_module::case_seeds_agent(&c.case.body))
    {
        stmts.push(TestRuntimeModule::AgentSeed.splice());
    }
    // #2138: `run.id`, for a module whose cases read it.
    if cases.iter().any(|c| case_reads_run_id(&c.case.body)) {
        stmts.push(run_id_stmt(remote.is_some()));
    }
    // #2137: the harness clock every participant's `Clock` reads.
    stmts.push(TestRuntimeModule::Clock.splice());

    // The env-graph harness: stand each participant up as an in-process Worker
    // and wire its Service Bindings to its siblings; the root env binds to all.
    // I3 (#1971): the secrets a participant's foreign callers sign under, so
    // a case calling `by <ForeignActor>` signs as that actor.
    let foreign_secrets = |p: &String| foreign_caller_secrets(p, unit_tables);
    // #2136: the target's cron and queue services, driven through the
    // participant Worker's `scheduled` / `queue` entry points.
    // A remote run drives neither (`remote_unsupported` refuses both).
    let job_support = if remote.is_some() {
        SystemJobSupport {
            code: Vec::new(),
            services: emitter::ctx::SystemJobServices::default(),
        }
    } else {
        emit_system_job_support(
            suite,
            unit_tables,
            runtime_use,
            participants.first().is_some_and(sends),
        )
    };
    // #3147: a case that `D1.peek`s reaches each participant's database through
    // that participant's `env`, so the harness hands those back too, and the
    // module imports the `D1` binding the handle is built on.
    // #3563: and one that `D1.seed`s does, for the same reason.
    let peeks = cases
        .iter()
        .any(|c| c.source.contains("D1.peek(") || c.source.contains("D1.seed("));
    // #3517: a target with a `from tail` service has cases that build `TraceEvent`s, whose enum
    // values (`OutcomeOk`) come from `bynk.cloudflare`, which is no participant.
    let traces = !job_support.services.tail.is_empty();
    if traces && !peeks {
        stmts.push(cloudflare_namespace_import());
    }
    let mut exposed: Vec<String> = if job_support.code.is_empty() {
        Vec::new()
    } else {
        participants.first().cloned().into_iter().collect()
    };
    // #3938: a `sessions = true` actor's drivers record the acting principal's session in the agent
    // through the participant's `env`, so the harness hands it back.
    if unit_tables.get(suite).is_some_and(|t| {
        t.actors
            .values()
            .any(|a| bynk_check::actors::signed_cookie_seam_of(a, None).is_some_and(|s| s.sessions))
    }) && !exposed.contains(&suite.to_string())
    {
        exposed.push(suite.to_string());
    }
    // #3939: an `ApiKey` actor's drivers mint the acting principal's key into its key store through
    // the participant's `env`, and count the store's comparisons.
    if super::api_key_driver::suite_has_api_key(unit_tables.get(suite)) {
        if !exposed.contains(&suite.to_string()) {
            exposed.push(suite.to_string());
        }
        stmts.extend(super::api_key_driver::preamble());
    }
    expose_seeded_agents(cases, harness_participants, &bindings_of, &mut exposed);
    if peeks {
        for p in harness_participants {
            let has_d1 = bindings_of(p)
                .iter()
                .any(|b| matches!(b.source, BindingSource::D1Database { .. }));
            if has_d1 && !exposed.contains(p) {
                exposed.push(p.clone());
            }
        }
        // The `D1` value types a statement's parameters name (`SqlValue.Text`).
        let cloudflare = bynk_check::firstparty::CLOUDFLARE_UNIT;
        stmts.push(TsStmt::decl(
            TsDecl::ImportNamespace {
                type_only: false,
                alias: test_ns(cloudflare),
                from: sibling_specifier(
                    &relative_import_for_test(&commons_dir_for(cloudflare)),
                    "js",
                ),
            },
            None,
        ));
        stmts.push(TsStmt::decl(
            TsDecl::ImportNamespace {
                type_only: false,
                alias: "bynk_cloudflare__binding".to_string(),
                from: parent_specifier(
                    bynk_check::firstparty::CLOUDFLARE_BINDING_FILENAME.trim_end_matches(".ts"),
                    "js",
                ),
            },
            None,
        ));
    }
    // #2134: when a case runs with `env` entries, the running case's map is
    // held in a module-level `__bynkEnv`, which each case runner sets first:
    // the case's harness puts it on each participant's `env`, and a Bearer
    // driver signs with its secret.
    let with_env = cases.iter().any(|c| !c.env_values.is_empty());
    if with_env {
        stmts.extend(env_declaration(
            "#2134: the running case's `env` entries, set by each case runner.",
        ));
    }
    // #2138: a remote run's harness binds each participant to its URL in the
    // test target instead of standing it up in process.
    let harness = if remote.is_some() {
        emit_remote_harness(participants, layout)
    } else {
        emit_integration_harness(
            harness_participants,
            &bindings_of,
            &sends,
            &foreign_secrets,
            &exposed,
            with_env,
            (d1_migrations, layout),
        )
    };
    for (i, stmt) in harness.into_iter().enumerate() {
        let mut stmt = stmt;
        stmt.no_blank_before = !(with_env && i == 0);
        stmts.push(stmt);
    }

    // Slice B: the test-only signer + per-route drivers for the target's http
    // service, and the set of http service names so the lowering calls a driver.
    // #2685: a smoke suite (the synthesised `<stem>.smoke.bynk`) names each typed
    // route to the decoder, so a run can compare an answer with what the route
    // declares. No other build is changed by it.
    let smoke = cases
        .iter()
        .any(|c| c.map_source.ends_with(crate::testgen::SMOKE_SUITE_SUFFIX));
    let http_support = emit_system_http_support(
        suite,
        unit_tables,
        runtime_use,
        with_env,
        remote.is_some(),
        smoke,
    );
    // #1486: `http_support.code`'s own elements print glued (no blank between
    // any of them — the same shape `extend_printed_at` gave them pre-
    // conversion), so every element but the first suppresses the printer's
    // automatic lead-in; the first relies on it (exactly one blank after the
    // harness above, matching the pre-conversion manual blank).
    for (i, mut stmt) in http_support.code.into_iter().enumerate() {
        if i > 0 {
            stmt.no_blank_before = true;
        }
        stmts.push(stmt);
    }
    for (i, mut stmt) in job_support.code.into_iter().enumerate() {
        if i > 0 {
            stmt.no_blank_before = true;
        }
        stmts.push(stmt);
    }

    // #2138: under a remote run, a case that uses what a real runtime can't
    // honour is refused, or, under `--skip-unsupported`, skipped with its
    // reason (`RunnableTest::skipped`).
    let mut skipped: Vec<crate::emit_model::RemoteSkip> = Vec::new();
    let mut envs: Vec<BTreeMap<String, String>> = Vec::new();
    let cases: Vec<&SystemCaseInput> = cases
        .iter()
        .filter(|input| {
            let Some(remote) = remote else {
                return true;
            };
            let mut throwaway_errors: Vec<CompileError> = Vec::new();
            let mut throwaway_refs = RefSink::new();
            let (expr_types, callees) = test_suites::typecheck_integration_case_body(
                participants,
                view,
                input.suite_fns,
                input.case,
                cross_context,
                unit_tables,
                &mut throwaway_errors,
                &mut throwaway_refs,
                tys,
            );
            // #2138 (§3.4): a warning for an `expect` on an absolute instant.
            if let Some(warning) = test_suites::remote_clock_dependent(input.case, &expr_types, tys)
            {
                errors.push(warning);
            }
            // #2138 (§3.7): and, against a named target, its `env` must agree
            // with the target's `vars`. Under `dev` the runner applies `env`
            // itself, one `bynk dev` per distinct map.
            let refusal = test_suites::remote_unsupported(input.case, &callees)
                .or_else(|| {
                    suite_refusal(
                        input.case,
                        &callees,
                        unit_tables.get(suite)?,
                        &remote.target,
                    )
                })
                .or_else(|| {
                    (!remote.dev)
                        .then(|| {
                            bynk_check::test_env::remote_env_disagreement(
                                &input.case.name,
                                input.case.name_span,
                                &input.env,
                                &remote.vars,
                                &remote.secrets,
                            )
                        })
                        .flatten()
                });
            let Some(refusal) = refusal else {
                if remote.dev {
                    if !envs.contains(&input.env) {
                        envs.push(input.env.clone());
                    }
                    if let Some(only) = &remote.only_env {
                        return &input.env == only;
                    }
                }
                return true;
            };
            if remote.skip_unsupported {
                skipped.push(crate::emit_model::RemoteSkip {
                    case: input.case.name.clone(),
                    code: refusal.category.to_string(),
                    reason: refusal.message.clone(),
                });
            } else {
                errors.push(refusal);
            }
            false
        })
        .collect();

    // One async function per case.
    let mut typed = integration_typed_commons(view, tys);
    if let Some(t) = unit_tables.values().next() {
        typed.exec_plan = Arc::clone(&t.exec_plan);
    }
    let mut case_runners: Vec<String> = Vec::new();
    let mut discovered: Vec<DiscoveredCase> = Vec::new();
    for input in cases.iter().copied() {
        let case = input.case;
        discovered.push(DiscoveredCase {
            name: case.name.clone(),
            location: Some(discovered_location(
                input.source,
                &input.rel_path,
                case.name_span,
            )),
            tier: Some(input.tier.as_str()),
            generative: None,
            doc: false,
        });
        let runner_name = sanitise_case_name(&case.name, &mut case_runners.len());
        case_runners.push(runner_name.clone());
        // #1484: everything below builds into a local `case_out`/`case_smb`
        // pair instead of this module's own top-level state directly — the
        // same local-buffer-then-wrap shape `emit_test_case_function`'s own
        // (separate-callee) sibling uses, needed here too since this is a
        // real `TsDecl::Function` (`async_test_runner_fn`) rather than
        // hand-templated text spliced straight into the module.
        let mut case_out: Vec<TsStmt> = Vec::new();
        if with_env {
            let entries = env_entries(&input.env_values);
            case_out.push(TsStmt::assign(
                ident("__bynkEnv"),
                TsExpr::object(entries),
                None,
            ));
        }
        // #2136: the drivers and the case share one harness, so state a
        // call leaves behind is what the next call in the case reads.
        case_out.push(TsStmt::assign(
            ident("__bynkHarness"),
            ident("undefined"),
            None,
        ));
        // #2138 (track §3.6): a remote case reports how often `--settle`
        // retried it.
        if remote.is_some() {
            case_out.push(TsStmt::assign(ident("__bynkRetries"), num_lit(0), None));
        }
        // #2137: each case's harness clock starts at the epoch.
        case_out.push(TsStmt::assign(ident("__bynkClockNow"), num_lit(0), None));
        if agent_timers {
            case_out.push(super::test_deps::use_timers_stmt());
        }
        // #3147: a case that peeks at D1 holds the handles on `deps` (`deps.db`), so `deps` is
        // declared `any`. Typing the body comes first: the declaration is written once, knowing.
        // #1855: the lowering reads the case's checked types (a literal at a
        // refined record field is branded only when its type says so), so
        // type the body here as the check pass did, into throwaway sinks.
        let mut throwaway_errors: Vec<CompileError> = Vec::new();
        let mut throwaway_refs = RefSink::new();
        (typed.expr_types, typed.callees) = test_suites::typecheck_integration_case_body(
            participants,
            view,
            input.suite_fns,
            case,
            cross_context,
            unit_tables,
            &mut throwaway_errors,
            &mut throwaway_refs,
            tys,
        );
        let peeks_d1 = typed.callees.values().any(|c| {
            matches!(
                c,
                bynk_check::checker::Callee::D1Peek { .. }
                    | bynk_check::checker::Callee::D1Seed { .. }
                    | bynk_check::checker::Callee::AgentSeed { .. }
            )
        });
        case_out.push(crate::ts_build::const_typed(
            "deps",
            peeks_d1.then(|| TsType::named("any")),
            call(ident("__makeHarness"), Vec::new()),
        ));
        // #2024: every name this scaffold binds in the case's scope, so the
        // body's lowering renames a `let` that would redeclare one.
        let mut harness_bound: HashSet<String> = HashSet::from(["deps".to_string()]);
        // Bring `uses` commons names into scope for argument construction.
        // #2618: a used commons' `private` declarations stay in it, as the
        // checker's harness view leaves them out (`integration_view`).
        for u in uses_targets {
            let ns = test_ns(u);
            if let Some(table) = unit_tables.get(u) {
                let mut names: Vec<String> = public_types(table)
                    .chain(public_fns(table))
                    .cloned()
                    .collect();
                names.sort();
                names.dedup();
                let type_names = aliased_types(table, |n| is_public_type(table, n));
                harness_bound.extend(names.iter().cloned());
                case_out.extend(emit_ns_destructure(&ns, &names, &type_names));
            }
        }
        case_out.extend(hidden_destructures(&hidden, unit_tables));
        harness_bound.extend(hidden.values().flatten().cloned());
        // #1883, slice 3: the assets a case may name, from their owners.
        for (owner, names) in &asset_owners {
            harness_bound.extend(names.iter().cloned());
            case_out.extend(emit_ns_destructure(&test_ns(owner), names, &[]));
        }
        // #2073: a participant's type the case names (`Region.Domestic`, a
        // consumed context's enum the view brings in), from the namespace of
        // the participant declaring it. Reserved here, before the lowering, so
        // a `let` of the same name is renamed; destructured below only when
        // the lowered body names it, so a case that names none is unchanged.
        let mut participant_types: Vec<(String, Vec<String>)> = Vec::new();
        for p in participants {
            let Some(t) = unit_tables.get(p) else {
                continue;
            };
            let mut names: Vec<String> = t
                .types
                .keys()
                // The view keeps the first participant's declaration of a
                // name (`integration_view`), so only that one binds it.
                .filter(|n| {
                    !harness_bound.contains(*n)
                        && view.types.get(*n).is_some_and(|d| {
                            let mine = &t.types[*n];
                            Arc::ptr_eq(d, mine) || d.span == mine.span
                        })
                })
                .cloned()
                .collect();
            names.sort();
            harness_bound.extend(names.iter().cloned());
            participant_types.push((p.clone(), names));
        }
        // #4613: the std `bynk` unit's types a lowered case names (see `std_unit_types`).
        if let Some(entry) = std_unit_types(unit_tables, view, &mut harness_bound) {
            participant_types.push(entry);
        }
        // #3147: the `D1` value types a peeked statement's parameters name,
        // from `bynk.cloudflare`, which is no participant.
        if let Some(entry) = cloudflare_case_types(unit_tables, (peeks, traces), &mut harness_bound)
        {
            participant_types.push(entry);
        }
        let roots_mark = runtime_use.json_codec_roots_len();
        // #2834: the suite's helpers, declared ahead of the body.
        let helper = suite_fn_decls(
            input.suite_fns,
            test_suites::integration_resolved(view, cross_context, test_suites::SuiteItems::NONE),
            participants.first().and_then(|p| unit_tables.get(p)),
            None,
            &mut typed,
            runtime_use,
            &mut harness_bound,
            tys,
        );
        case_out.extend(helper.iter().cloned());
        // #1875 review: the check pass accepted this body from the same
        // inputs, so an error here means the two have drifted, and the
        // lowering would silently fall back to untyped output.
        // #2906: except a lower-tier case in a suite that also has `system`
        // ones, which the check pass leaves unchecked (`mixed_system_suite`).
        // #4279: a warning is not drift.
        throwaway_errors.retain(|e| Severity::for_error(e) == Severity::Error);
        debug_assert!(
            throwaway_errors.is_empty() || input.tier != bynk_syntax::ast::TestTier::System,
            "a system case re-typed for emission reported errors the check pass did not: {:?}",
            throwaway_errors
                .iter()
                .map(|e| e.category)
                .collect::<Vec<_>>()
        );
        let body = case_body::lower_integration_case_body(
            &case.body,
            &mut typed,
            cross_context,
            http_support.http_services.clone(),
            http_support.declared_routes.clone(),
            http_support.route_body.clone(),
            http_support.type_ns.clone(),
            http_support.claims.clone(),
            {
                let mut jobs = job_support.services.clone();
                jobs.ws = http_support.ws.clone();
                jobs
            },
            harness_bound,
            input.source,
            &input.rel_path,
            runtime_use,
            remote.is_some(),
            case.name == super::EVAL_CASE,
        );
        case_out.extend(suite_late_codec_stmts(
            input.suite_fns,
            &typed,
            runtime_use,
            roots_mark,
        ));
        std_namespace_used |= destructure_named_participant_types(
            &mut case_out,
            &participant_types,
            &[&body.stmts, &helper],
            unit_tables,
        );
        let src_id = map.add_source(input.map_source.clone(), input.source.to_string());
        case_out.extend(body.stmts);
        let try_stmt = case_try_stmt(case_out, body.tail_span, remote.is_some());
        let mut case_stmt = async_runner_fn(&runner_name, vec![try_stmt]);
        case_stmt.nested_map_source_id = src_id;
        stmts.push(case_stmt);
    }

    // Module runner. v0.127: `only` filters to a single case by name (the
    // per-case run lens); undefined runs every case.
    let run_entries: Vec<(String, String)> = cases
        .iter()
        .enumerate()
        .map(|(idx, input)| (input.case.name.clone(), case_runners[idx].clone()))
        .collect();
    stmts.extend(build_run_function(&run_entries, false));

    // #3032: every case body above has now lowered, so every
    // `Json.decode[T]`/`Json.encode` root it reached for is in hand. Generate
    // the module's own codec closure over the harness view's types, naming each
    // through the namespace it is imported under (participants, `uses` commons
    // and the owners of reached types). Function declarations hoist.
    // #3066: a root naming the suite's own type is served by its runner's local
    // codecs.
    let suite_type_names: std::collections::HashSet<String> = cases
        .iter()
        .flat_map(|c| c.suite_fns.types.iter().map(|t| t.name.name.clone()))
        .filter(|n| !view.types.contains_key(n))
        .collect();
    let json_codec_roots: Vec<bynk_syntax::ast::TypeRef> = runtime_use
        .take_json_codec_roots()
        .into_iter()
        .filter_map(|ty| crate::emitter::ty_to_type_ref(ty, tys))
        .filter(|r| !crate::emitter::serialisation::root_names_any(r, &suite_type_names))
        .collect();
    if !json_codec_roots.is_empty() {
        let (codec_names, codec_insts) =
            crate::emitter::serialisation::collect_codec_closure(&json_codec_roots, &view.types);
        if !codec_names.is_empty() || !codec_insts.is_empty() {
            let qual = codec_qualifiers(uses_targets, &hidden, participants, view, unit_tables);
            stmts.extend(crate::emitter::serialisation::decls_as_stmts_block(
                crate::emitter::serialisation::emit_helpers_for_owner_qualified(
                    &codec_names,
                    &view.types,
                    "",
                    &qual,
                    runtime_use,
                ),
            ));
            stmts.extend(crate::emitter::serialisation::decls_as_stmts(
                crate::emitter::serialisation::emit_generic_helpers_qualified(
                    &codec_insts,
                    &view.types,
                    &qual,
                    runtime_use,
                ),
            ));
        }
    }

    // #4613: a case destructured a type of the std `bynk` unit, or (#5765) a codec names one, so
    // the module imports its namespace.
    if (std_namespace_used || tree_names(&stmts, &test_ns(BYNK_UNIT)))
        && !uses_imports.iter().any(|(ns, _)| *ns == test_ns(BYNK_UNIT))
    {
        stmts.insert(std_import_at, std_namespace_import());
    }

    // The runtime import is what the finished tree uses (1B.5e, #4054 Decision E).
    let runtime_names = emitter::runtime_header::derived_test_runtime_names(&stmts);
    let mut head =
        emitter::runtime_files::runtime_import_stmts(false, &runtime_names, &runtime_import);
    // #3277: a case that reads a result's cookies names the `Cookie` type.
    head.extend(cookie_imports(runtime_use.http_result_cookie(), &stmts));
    stmts.splice(import_idx..import_idx, head);

    let module_file = module_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "module.ts".to_string());
    let program = checked_program(stmts);
    let printed = bynk_ts::print_multi_source(&program, map, &module_file);
    Some((
        module_path.clone(),
        program,
        printed.source_map,
        RunnableTest {
            snapshot_files: Vec::new(),
            // #2185: headed by the suite's tier, `system` — the runner's
            // `PREFIX` (`emit_test_main`) strips the same text back off.
            target_name: format!("system · {suite}"),
            module_path,
            kind: "integration",
            suite_name: suite.to_string(),
            cases: discovered,
            skipped,
            guard_only: Vec::new(),
            envs,
            remote: remote.is_some(),
            generative: false,
            detach_reports: harness_participants.iter().any(sends),
        },
    ))
}

/// #5157: a case that seeds a participant's agent reaches its Durable Object namespace through that
/// participant's `env`, so the harness hands the `env` back for each participant that has an agent.
fn expose_seeded_agents<'a>(
    cases: &[SystemCaseInput],
    harness_participants: &[String],
    bindings_of: &dyn Fn(&String) -> &'a Vec<WorkerBinding>,
    exposed: &mut Vec<String>,
) {
    if !cases.iter().any(|c| {
        super::test_module::case_seeds_agent(&c.case.body)
            || super::test_module::case_fires_timer(&c.case.body)
    }) {
        return;
    }
    for p in harness_participants {
        let has_agent = bindings_of(p)
            .iter()
            .any(|b| matches!(b.source, BindingSource::Agent { .. }));
        if has_agent && !exposed.contains(p) {
            exposed.push(p.clone());
        }
    }
}

/// #3277: `import type { Cookie } from "../bynk.js"`, for a case that reads a result's cookies.
fn cookie_type_import() -> TsStmt {
    TsStmt::decl(
        TsDecl::Import {
            type_only: true,
            names: vec!["Cookie".to_string()],
            from: "../bynk.js".to_string(),
        },
        None,
    )
}

/// What the target suite's own declarations make a remote run refuse: an `ApiKey` actor's in-process key
/// store (#3939) and an `Oidc` actor's JWKS, which a real target fetches itself (#5271).
fn suite_refusal(
    case: &bynk_syntax::ast::Case,
    callees: &HashMap<bynk_syntax::ast::ExprId, bynk_check::checker::Callee>,
    table: &UnitTable,
    target: &str,
) -> Option<CompileError> {
    bynk_check::api_key::remote_unsupported_api_key(case, callees, table)
        .or_else(|| bynk_check::actors::remote_unsupported_oidc(case, callees, table, target))
}
