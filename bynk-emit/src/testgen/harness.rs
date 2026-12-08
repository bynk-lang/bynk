//! The integration and remote harness, runnable-test records and the attack/property predicates.
//!
//! Crate-hygiene D1 (#2982, PR 2): split out of `tests_emit.rs`.

use super::*;
use crate::emitter::bindings::{BindingSource, WorkerBinding};
// #1759: every namespace a test module imports, from one definition.
use crate::emitter::emit::test_scaffold_ns as test_ns;
use bynk_check::checker::Types;
use bynk_check::d1_migrations::{D1Migrations, d1_database_name};
use bynk_check::test_suites::{self};
use bynk_check::wire_format;
use bynk_syntax::ast::{
    BaseType, Block, Commons, CommonsForm, Expr, ExprKind, FnDecl, FnName, Ident, PropertyDecl,
    QualifiedName, Trivia, TypeBody, TypeDecl, TypeRef,
};
use bynk_syntax::span::Span;
use bynk_ts::{TsArrowBody, TsBindingName, TsDecl, TsExpr, TsStmt, TsType};
use std::sync::Arc;

/// Emit the `__makeHarness()` factory: an in-process env per participant whose
/// Service Bindings call the sibling participants' real Worker `fetch` and whose
/// Durable-Object namespaces back the participant's own agents in memory, plus a
/// root env binding every participant (the test cases call in through it). A
/// fresh harness per case gives each case clean agent state.
/// #1479: returns the real [`TsStmt`] itself (was pre-printed `String`) —
/// the one real declaration this function ever built; its caller now prints
/// it directly, the same shape `emit_test_deps`'s own identical conversion
/// used.
///
/// #1959: each participant's `env` holds the bindings its own Worker declares
/// (`bindings_of`, the list its `wrangler.toml` is written from), by the same
/// names: a Service Binding forwards to that participant's Worker, the KV
/// namespace is a fresh in-memory namespace of the participant's own (each
/// deployed Worker gets its own: `bynk deploy` provisions one per Worker), and
/// each agent and the events fan-out is an in-memory Durable Object namespace
/// constructed with the participant's `env`.
///
/// #2136: `__buildHarness` builds it, and `__makeHarness` memoises it per case
/// in `__bynkHarness` (the case resets it before its first call), so every
/// driver a case calls reaches the same
/// participants and agent state. `exposed` names the participants whose own
/// `env` the harness also returns, for a driver that calls that Worker's
/// `scheduled` or `queue` entry directly.
pub(super) fn emit_integration_harness<'a>(
    participants: &[String],
    bindings_of: &dyn Fn(&String) -> &'a Vec<WorkerBinding>,
    sends: &dyn Fn(&String) -> bool,
    foreign_secrets: &dyn Fn(&String) -> Vec<String>,
    exposed: &[String],
    // #2134: put the running case's `env` entries (`__bynkEnv`) on each
    // participant's `env`, first, so the harness's own keys and bindings
    // below are never replaced by one.
    with_env: bool,
    // P4b (#2608): each `D1` database's migrations, run on each participant's
    // fresh database.
    d1_migrations: &D1Migrations,
) -> Vec<TsStmt> {
    let mut body = Vec::new();
    // Declare every participant env first so sibling references resolve.
    //
    // P7.2: deferred, not narrowed. `env_{ns}` is later passed positionally into
    // `worker_{dns}.fetch(req, env_{dns})`, whose own generated `Env` interface
    // (`emitter/workers.rs`'s `export interface Env { ... }`) types each binding
    // precisely (`ServiceBinding`, `DurableObjectNamespace`, ...) — `Record<string,
    // unknown>` would not structurally satisfy that on assignment, and correctly
    // referencing each participant's own generated `Env` type from this shared
    // harness scope needs its own naming/qualification scheme this slice hasn't
    // worked out. Left as `any`, named here rather than guessed at.
    for p in participants {
        let ns = test_ns(p);
        body.push(TsStmt::const_stmt(
            TsBindingName::Ident(env_binding(&ns)),
            Some(TsType::named("any")),
            TsExpr::object(vec![]),
            None,
        ));
    }
    for p in participants {
        let ns = test_ns(p);
        let env = env_binding(&ns);
        if with_env {
            body.push(expr_stmt(call(
                ident("globalThis.Object.assign"),
                vec![ident(env.clone()), ident("__bynkEnv")],
            )));
        }
        // #2137: the harness clock the participant's test-build `Clock` reads.
        body.push(TsStmt::assign(
            member(ident(env.clone()), "__bynkClock"),
            ident("__bynkClock"),
            None,
        ));
        body.extend(local_edge_and_route_stmts(
            (p, &env),
            participants,
            bindings_of,
            foreign_secrets,
        ));
        for binding in bindings_of(p) {
            let value = match &binding.source {
                // #1856: a context that is no participant has no Worker here.
                BindingSource::Service { context } => {
                    if !participants.contains(context) {
                        continue;
                    }
                    let dns = test_ns(context);
                    service_binding_forward(
                        &worker_binding_name(&dns),
                        &env_binding(&dns),
                        sends(context),
                    )
                }
                // S4a (#1966): each instance its own fresh namespace.
                BindingSource::Kv | BindingSource::KvInstance { .. } => {
                    call(ident("__makeIntegrationKv"), vec![])
                }
                // P5 (#2323): each instance its own fresh bucket.
                BindingSource::R2Instance { .. } => call(ident("__makeIntegrationR2"), vec![]),
                // P3 (#2342): each instance its own fresh limiter, counting on
                // the harness clock this module always carries, so a case can
                // recover one with `advance Clock by`.
                BindingSource::RateLimitInstance { limit, period, .. } => call(
                    ident("__makeIntegrationRateLimit"),
                    vec![
                        num_lit(limit.to_string()),
                        num_lit(period.to_string()),
                        TsExpr::Arrow {
                            params: Vec::new(),
                            is_async: false,
                            generics: Vec::new(),
                            return_type: None,
                            body: Box::new(TsArrowBody::Expr(Box::new(ident("__bynkClockNow")))),
                        },
                    ],
                ),
                // P2 (#2578): each instance its own recorder; nothing is
                // delivered to a consumer participant.
                BindingSource::QueueProducer { .. } | BindingSource::QueueDeadLetter { .. } => {
                    call(ident("__makeIntegrationQueue"), vec![])
                }
                // #3898 (4b): a publisher's producer to a subscriber's event queue delivers each
                // message, as the platform would, to the subscriber's real `queue` entry (a
                // subscriber that is no participant has no Worker here: a recorder).
                BindingSource::EventQueueProducer {
                    queue, signs_to, ..
                } => {
                    if participants.contains(signs_to) {
                        event_queue_double(queue, signs_to)
                    } else {
                        call(ident("__makeIntegrationQueue"), vec![])
                    }
                }
                // P3b (#2582): each instance its own fresh recorder.
                BindingSource::AnalyticsDataset { .. } => {
                    call(ident("__makeIntegrationAnalytics"), vec![])
                }
                // P4a (#2602): each instance its own in-memory database, and
                // P4b (#2608) runs its migrations on it first.
                BindingSource::D1Database { .. } => call(
                    ident("__makeIntegrationD1"),
                    d1_migrations_args(Some(&bynk_check::d1_migrations::migrations_of(
                        d1_migrations,
                        &d1_database_name(&bynk_project::worker_dir_name(p), &binding.name),
                        binding,
                    ))),
                ),
                // #3301: the account's store is never reached in a test, so
                // the binding faults, naming itself, until the case stubs it.
                BindingSource::StoredSecret { .. } => call(
                    ident("__makeIntegrationSecretsStoreSecret"),
                    vec![str_lit(&binding.name)],
                ),
                // #3318: a test never reaches Postgres, so reading the
                // connection string faults, naming the binding, until the case
                // stubs the instance.
                // Hyperdrive H5 (#3322): a `MySql` participant the same, with
                // no double to opt in to.
                BindingSource::MySql { .. } => call(
                    ident("__makeIntegrationHyperdrive"),
                    vec![str_lit(&binding.name)],
                ),
                BindingSource::Postgres { .. } => {
                    match d1_migrations.get(bynk_check::d1_migrations::PG_TEST_KEY) {
                        // #3321: `[test] postgres = "pglite"`: a database of its own
                        // for the participant's binding, reset for each case and
                        // given the project's `schema.sql`.
                        Some(schema) => call(
                            ident("__makeIntegrationPgliteBinding"),
                            vec![
                                str_lit(format!(
                                    "{}-{}",
                                    bynk_project::worker_dir_name(p),
                                    binding.name
                                )),
                                str_lit(schema.iter().map(|f| f.sql.as_str()).collect::<String>()),
                            ],
                        ),
                        None => call(
                            ident("__makeIntegrationHyperdrive"),
                            vec![str_lit(&binding.name)],
                        ),
                    }
                }
                // #3302: an in-memory outbox per participant.
                BindingSource::Email { .. } => call(ident("__makeIntegrationEmail"), vec![]),
                // #3479: each instance its own in-memory exact index, built from
                // its declaration.
                BindingSource::VectorizeIndex {
                    dimensions,
                    metric,
                    indexed,
                    ..
                } => call(
                    ident("__makeIntegrationVectorize"),
                    vec![
                        num_lit(dimensions.to_string()),
                        str_lit(metric),
                        TsExpr::Array {
                            items: indexed.iter().map(str_lit).collect(),
                            multiline: false,
                        },
                    ],
                ),
                // #3480: a test never reaches AI Search, so the binding faults,
                // naming itself, until the case stubs the instance.
                BindingSource::AiSearchInstance { .. } => call(
                    ident("__makeIntegrationAiSearch"),
                    vec![str_lit(&binding.name)],
                ),
                // #3513 A: a test never reaches the origin, so the binding faults,
                // naming the instance, until the case stubs its `send`.
                BindingSource::MtlsCertificate { capability, .. } => {
                    call(ident("__makeIntegrationMtls"), vec![str_lit(capability)])
                }
                // #3477: there is no in-process container, so the binding faults,
                // naming itself, until the case stubs the instance.
                BindingSource::ContainerInstance { .. } => call(
                    ident("__makeIntegrationContainer"),
                    vec![str_lit(&binding.name)],
                ),
                // One-per-Worker bindings: a fixed version (#3300), and Workers AI
                // (#3478) and Images (#3515), which fault until stubbed.
                BindingSource::Singleton { capability } => singleton_integration_double(capability),
                // Interop I5 (#1972): the foreign Worker is not here, so its
                // binding answers as `bynk dev`'s default double does.
                BindingSource::ForeignService { worker, .. } => {
                    foreign_service_double(&binding.name, worker)
                }
                BindingSource::Agent { class_name, .. } => call(
                    ident("__makeIntegrationDoNamespace"),
                    vec![member(ident(ns.clone()), class_name), ident(env.clone())],
                ),
            };
            body.push(TsStmt::assign(
                member(ident(env.clone()), &binding.name),
                value,
                None,
            ));
            push_dataset_var(&mut body, &env, binding, p);
        }
    }
    // Root env binds to every participant.
    // P7.2: deferred, same reason as `env_{ns}` above.
    body.push(TsStmt::const_stmt(
        TsBindingName::Ident("rootEnv".to_string()),
        Some(TsType::named("any")),
        TsExpr::object(vec![]),
        None,
    ));
    // I2 (#1971): the test cases call in through `rootEnv`, as
    // [`HARNESS_CALLER`], so it holds the key for the edge to each participant.
    for key in participants
        .iter()
        .filter_map(|p| wire_format::edge_key_to(p))
    {
        body.push(TsStmt::assign(
            member(ident("rootEnv"), &key),
            str_lit(crate::LOCAL_CALL_KEY),
            None,
        ));
    }
    for p in participants {
        let ns = test_ns(p);
        let binding = crate::emitter::bindings::service_binding(p).name;
        body.push(TsStmt::assign(
            member(ident("rootEnv"), binding),
            service_binding_forward(&worker_binding_name(&ns), &env_binding(&ns), sends(p)),
            None,
        ));
    }
    let mut fields = vec![("env".to_string(), ident("rootEnv"))];
    for p in exposed {
        let env = env_binding(&test_ns(p));
        fields.push((env.clone(), ident(env)));
    }
    body.push(TsStmt::return_stmt(Some(TsExpr::object(fields)), None));
    let build = TsStmt::decl(
        TsDecl::Function {
            name: "__buildHarness".to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body,
            is_async: false,
            inline: false,
        },
        None,
    );
    let mut stmts = vec![build];
    stmts.extend(harness_memo());
    stmts
}

/// What a participant's `env` holds before its bindings: the routing table of the events it
/// publishes (#3898, 4b: as its `wrangler.toml` carries it in `vars`), and the local key for each
/// edge it is on (I2, #1971: as under `bynk dev`, from the test cases' caller, from each participant
/// that binds to it (a caller or an event publisher), and to each participant it binds to).
fn local_edge_and_route_stmts<'a>(
    (p, env): (&String, &String),
    participants: &[String],
    bindings_of: &dyn Fn(&String) -> &'a Vec<WorkerBinding>,
    foreign_secrets: &dyn Fn(&String) -> Vec<String>,
) -> Vec<TsStmt> {
    let mut out = Vec::new();
    // #3898 (4b): a publisher's routing table, as its `wrangler.toml` carries it in `vars`.
    if let Some(routes) = crate::emitter::event_queues::event_routes_json(bindings_of(p)) {
        out.push(TsStmt::assign(
            member(
                ident(env.clone()),
                crate::emitter::event_queues::EVENT_ROUTES_VAR,
            ),
            str_lit(routes),
            None,
        ));
    }
    // I2 (#1971): every participant holds the local key for each edge it
    // is on, as under `bynk dev`: from the test cases' caller, from each
    // participant that binds to it (a caller or an event publisher), and
    // to each participant it binds to.
    // #3898 (4b): an event publisher signs for the subscriber's queue under the edge key to the
    // subscriber's context, which the subscriber verifies under as from the publisher: both
    // ends hold the local key, as the two ends of a call do.
    let callers = std::iter::once(HARNESS_CALLER).chain(
        participants
            .iter()
            .filter(|q| {
                bindings_of(q).iter().any(|b| {
                    matches!(&b.source, BindingSource::Service { context } if context == p)
                        || matches!(
                            &b.source,
                            BindingSource::EventQueueProducer { signs_to, .. } if signs_to == p
                        )
                })
            })
            .map(String::as_str),
    );
    let callees = bindings_of(p).iter().filter_map(|b| {
        let (BindingSource::Service { context }
        | BindingSource::EventQueueProducer {
            signs_to: context, ..
        }) = &b.source
        else {
            return None;
        };
        participants.contains(context).then_some(context.as_str())
    });
    for key in callers
        .filter_map(wire_format::edge_key_from)
        .chain(callees.filter_map(wire_format::edge_key_to))
        .chain(foreign_secrets(p))
    {
        out.push(TsStmt::assign(
            member(ident(env.clone()), &key),
            str_lit(crate::LOCAL_CALL_KEY),
            None,
        ));
    }
    out
}

/// #3898 (4b): `__makeIntegrationEventQueue("<queue>", (batch, exec) => Reflect.apply(worker_<sub>.queue, worker_<sub>, [batch, env_<sub>, exec]))`:
/// the publisher's producer to a subscriber's event queue, delivering each message to the
/// subscriber's own Worker.
fn event_queue_double(queue: &str, subscriber: &str) -> TsExpr {
    let ns = test_ns(subscriber);
    // `Reflect.apply(worker.queue, worker, [batch, env, exec])`: the entry is called with the
    // arguments it was given, whether or not it takes `exec` (which depends on the subscriber's own
    // handlers, which the publisher's harness does not read), with no cast to `any`.
    let worker = ident(worker_binding_name(&ns));
    call(
        ident("__makeIntegrationEventQueue"),
        vec![
            crate::ts_build::str_lit(queue.to_string()),
            crate::ts_build::arrow(
                vec![
                    bynk_ts::TsParam::new("batch".to_string(), None),
                    bynk_ts::TsParam::new("exec".to_string(), None),
                ],
                call(
                    ident("globalThis.Reflect.apply"),
                    vec![
                        crate::ts_build::member(worker.clone(), "queue"),
                        worker,
                        TsExpr::array(vec![ident("batch"), ident(env_binding(&ns)), ident("exec")]),
                    ],
                ),
            ),
        ],
    )
}

/// #2134: the module-level `__bynkEnv`, the running case's `env` entries, under `comment` (which
/// says who sets it). The comment sits flush above the `let`, and both directly after the
/// preceding statement.
pub(super) fn env_declaration(comment: &str) -> Vec<TsStmt> {
    let mut note = TsStmt::comment(comment, None);
    let mut slot = crate::ts_build::let_decl(
        "__bynkEnv",
        Some(TsType::named_with_args(
            "globalThis.Record",
            vec![TsType::named("string"), TsType::named("string")],
        )),
        Some(TsExpr::object(Vec::new())),
    );
    note.no_blank_before = true;
    slot.no_blank_before = true;
    vec![note, slot]
}

/// The per-case memo of the harness: `let __bynkHarness: … | undefined;` and `__makeHarness`, which
/// builds it on first use. The two sit on consecutive lines, directly after `__buildHarness`.
fn harness_memo() -> Vec<TsStmt> {
    use crate::ts_build::{ident, let_typed, paren, ret};
    let mut slot = let_typed(
        "__bynkHarness",
        TsType::union(vec![
            TsType::named_with_args("ReturnType", vec![TsType::type_of(ident("__buildHarness"))]),
            TsType::named("undefined"),
        ]),
    );
    let mut make = TsStmt::decl(
        TsDecl::Function {
            name: "__makeHarness".to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body: vec![ret(paren(TsExpr::NullishAssign {
                target: Box::new(ident("__bynkHarness")),
                value: Box::new(crate::ts_build::call(ident("__buildHarness"), Vec::new())),
            }))],
            is_async: false,
            inline: false,
        },
        None,
    );
    slot.no_blank_before = true;
    make.no_blank_before = true;
    vec![slot, make]
}

/// #2138: the harness of a remote run — each participant's binding reaches
/// its URL in the test target (`BYNK_TEST_TARGETS`, keyed by worker name)
/// through `__bynkRemoteBinding`, so every driver's request goes to the real
/// runtime. Memoised per case like the in-process harness, so a case body
/// lowers identically against either.
pub(super) fn emit_remote_harness(participants: &[String]) -> Vec<TsStmt> {
    use crate::ts_build::{assign, const_typed, ident, member, ret, str_lit};
    let mut body = vec![const_typed(
        "rootEnv",
        TsType::named("{ [binding: string]: __ServiceBinding }"),
        TsExpr::object(Vec::new()),
    )];
    for p in participants {
        let binding = crate::emitter::bindings::service_binding(p).name;
        body.push(assign(
            member(ident("rootEnv"), binding),
            crate::ts_build::call(
                ident("__bynkRemoteBinding"),
                vec![str_lit(worker_dir_name(p))],
            ),
        ));
    }
    body.push(ret(TsExpr::object(vec![(
        "env".to_string(),
        ident("rootEnv"),
    )])));
    let build = TsStmt::decl(
        TsDecl::Function {
            name: "__buildHarness".to_string(),
            generics: Vec::new(),
            params: Vec::new(),
            return_type: None,
            body,
            is_async: false,
            inline: false,
        },
        None,
    );
    let mut stmts = vec![
        TestRuntimeModule::Remote.splice(),
        // #2138 (track §3.6): the `--settle` retry the case bodies use.
        TestRuntimeModule::Settle.splice(),
        build,
    ];
    stmts.extend(harness_memo());
    stmts
}

/// Build the [`checker::TypedCommons`] used to lower integration case bodies —
/// the harness view ([`test_suites::integration_view`]: `uses` commons plus
/// participant types/fns/methods, closed over the types they reach, #1814),
/// so static calls and constructors resolve.
pub(super) fn integration_typed_commons(
    view: &test_suites::SuiteView,
    tys: &Arc<checker::Types>,
) -> checker::TypedCommons {
    let test_suites::SuiteView {
        types,
        fns,
        methods,
        ..
    } = view.clone();
    checker::TypedCommons {
        commons: Arc::new(Commons {
            test_only: false,
            name: QualifiedName {
                parts: vec![Ident {
                    name: HARNESS_CALLER.to_string(),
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
        }),
        types,
        fns,
        methods,
        expr_types: HashMap::new(),
        callees: HashMap::new(),
        warnings: vec![],
        // T3.6b (R4.1): the *caller's* table, not a fresh one. A synthesised
        // commons starts with an empty `expr_types`, but the case/property
        // checks below fill it in — interning into the table they were handed
        // — and the lowering then resolves those ids back through this field.
        // A table of its own would make every one of those reads a
        // wrong-table lookup.
        ty_intern: Arc::clone(tys),
        actor_bindings: HashMap::new(),
        assets: HashMap::new(),
        embeds: HashMap::new(),
        consts: HashMap::new(),
        shadowed_imports: HashMap::new(),
        extensible_enums: Default::default(),
        unselected_types: Default::default(),
        stability: Default::default(),
        exec_plan: Default::default(),
        default_scopes: HashMap::new(),
    }
}

pub(super) fn sanitise_suite(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "suite".to_string()
    } else {
        trimmed
    }
}

/// Discovered, named test ready to be invoked from the top-level runner.
pub struct RunnableTest {
    /// Joined target name (e.g., `commerce.payment`), or `system · <suite>`
    /// for a wired (`system`) suite — the runner's module identity and sort key.
    pub(super) target_name: String,
    /// The module's output path relative to the project root.
    pub(super) module_path: PathBuf,
    /// v0.67: `"unit"` or `"integration"` — the suite kind for discovery, mirrors
    /// the runner's `suite-begin` `kind`.
    pub(super) kind: &'static str,
    /// v0.67: the JSON suite name for discovery — the joined target name (unit)
    /// or the bare suite name (integration). Differs from `target_name` only for
    /// integration, which the runner prefixes with `system · ` (#2185).
    pub(super) suite_name: String,
    /// #2138: the cases a remote build skipped (`--skip-unsupported`), and why.
    pub(super) skipped: Vec<crate::emit_model::RemoteSkip>,
    /// #2138: under `--against dev`, the distinct `env` maps of its cases.
    pub(super) envs: Vec<BTreeMap<String, String>>,
    /// #2138: a remote build's module, whose cases report `retries`.
    pub(super) remote: bool,
    /// The module inlines the generative-property runtime (it declares a
    /// `property` or attacks a contract), so its failed cases report `kind`,
    /// `seed` and `counterexample`.
    pub(super) generative: bool,
    /// #5214: the contracted functions the runner does not attack, with why. They are
    /// listed in the run, not counted as cases.
    pub(super) guard_only: Vec<GuardOnly>,
    /// #3437: the module carries the execution-context double (`send.ts`), whose
    /// `report` records a detached effect's failures; the runner drains them
    /// after each case.
    pub(super) detach_reports: bool,
    /// v0.67: the suite's cases, in declaration (emission) order, retained for
    /// `--no-run` discovery.
    pub(super) cases: Vec<DiscoveredCase>,
    /// #2842: the snapshot files (`snapshots/…snap.json`) the module's suites take
    /// a snapshot into. The module exports `__bynkSnapshotReport` iff non-empty.
    pub snapshot_files: Vec<String>,
}

/// v0.67: the `path:line:col` of a test-name literal, structured for discovery.
/// Reuses [`bynk_syntax::span::line_col`] and the same forward-slash
/// normalisation `assert_location` applies (bynk-emit/src/emitter/lower.rs), so a
/// discovered case and a run-failure resolve to consistent coordinates.
pub(super) fn discovered_location(source: &str, rel_path: &str, span: Span) -> TestLocation {
    let (line, col) = bynk_syntax::span::line_col(source, span.start);
    TestLocation {
        path: rel_path.replace('\\', "/"),
        line: line as u32,
        col: col as u32,
    }
}

/// v0.67: fold the combined runnable manifest into the discovery suites, ordered
/// by the runner's sort key (`target_name`) so the discovery document matches a
/// run's suite order.
pub fn discovery_manifest(tests: &[RunnableTest]) -> Vec<DiscoveredSuite> {
    let mut sorted: Vec<&RunnableTest> = tests.iter().collect();
    sorted.sort_by(|a, b| a.target_name.cmp(&b.target_name));
    sorted
        .into_iter()
        .map(|t| DiscoveredSuite {
            name: t.suite_name.clone(),
            kind: t.kind,
            cases: t.cases.clone(),
            skipped: t.skipped.clone(),
            envs: t.envs.clone(),
            guard_only: t.guard_only.clone(),
        })
        .collect()
}

/// Whether a `case` body uses an observation (`Cap.op called …`) or
/// `trace(Cap.op)` anywhere (v0.117) — the signal to wrap `deps` with the
/// recording proxy. Bodies that don't observe emit unchanged.
pub(super) fn case_observes(block: &Block) -> bool {
    let mut found = false;
    let mut check = |e: &Expr| {
        if matches!(e.kind, ExprKind::Observation(_) | ExprKind::Trace { .. }) {
            found = true;
        }
    };
    // #1851: every expression of a statement, a principal's identity
    // included, not a hand-picked value.
    let mut exprs = Vec::new();
    for s in &block.statements {
        bynk_syntax::ast::statement_exprs(s, &mut exprs);
    }
    for e in exprs {
        bynk_model::walk_exprs(e, &mut check);
    }
    bynk_model::walk_exprs(&block.tail, &mut check);
    found
}

/// v0.178 (#662): build the target's service table for a test-body check —
/// each service's protocol word and its `on call` handler signature, so a
/// `svc.call(args)` in a case can be resolved rather than string-matched. A
/// service with no `on call` handler carries `None`, which turns `svc.call(...)`
/// into `bynk.test.service_no_call_handler` instead of a silent runtime crash.
pub(super) fn target_service_handler_kinds(
    table: Option<&UnitTable>,
) -> HashMap<String, Vec<bynk_model::IrHandlerKind>> {
    let Some(t) = table else {
        return HashMap::new();
    };
    t.services
        .iter()
        .map(|(name, decl)| {
            (
                name.clone(),
                decl.handlers
                    .iter()
                    .map(|h| bynk_model::lower_handler_kind_ir(&h.kind))
                    .collect(),
            )
        })
        .collect()
}

/// I3 (#1971), #2020: the target's handlers that bind an actor sum, whose
/// `deps.who` a call-site principal builds: an `on call` sum (`by who: Caller
/// | Legacy`), keyed `(service, "call")`, and an http sum (`by who: User |
/// Visitor`), keyed `(service, <emitted method name>)`. Mirrors the order
/// `bynk_model::lower_actor_seam_ir` resolves a handler's seam in.
pub(super) fn target_sum_handlers(table: Option<&UnitTable>) -> HashSet<(String, String)> {
    let Some(t) = table else {
        return HashSet::new();
    };
    let mut out = HashSet::new();
    for (name, decl) in &t.services {
        for h in &decl.handlers {
            let key = match bynk_model::lower_handler_kind_ir(&h.kind) {
                bynk_model::IrHandlerKind::Call
                    if bynk_check::actors::call_admission_for(h, &t.actors)
                        .is_some_and(|a| a.sum.is_some()) =>
                {
                    "call".to_string()
                }
                bynk_model::IrHandlerKind::Http { method, path }
                    if bynk_check::actors::sum_members_for(h, &t.actors).is_some() =>
                {
                    crate::emitter::http_handler_method_name_ir(method, &path)
                }
                // #5189: a WebSocket `on open`'s sum, keyed `open` as the address names it: the connection remembers
                // the principal for the lifecycle addresses that follow.
                bynk_model::IrHandlerKind::Open
                    if bynk_check::actors::sum_members_for(h, &t.actors).is_some() =>
                {
                    "open".to_string()
                }
                // #3899: a queue consumer's sum of `Foreign` senders, keyed by its handler method.
                bynk_model::IrHandlerKind::Message
                    if bynk_check::actors::queue_admission_for(h, &decl.protocol, &t.actors)
                        .is_some_and(|a| a.sum.is_some()) =>
                {
                    crate::emitter::queue_handler_method_name(name, 0)
                }
                bynk_model::IrHandlerKind::Call
                | bynk_model::IrHandlerKind::Http { .. }
                | bynk_model::IrHandlerKind::Cron { .. }
                | bynk_model::IrHandlerKind::Message
                | bynk_model::IrHandlerKind::Batch
                | bynk_model::IrHandlerKind::Open
                | bynk_model::IrHandlerKind::Close
                | bynk_model::IrHandlerKind::Event
                | bynk_model::IrHandlerKind::Rejected => continue,
            };
            out.insert((name.clone(), key));
        }
        // #2856: a Bearer/Oidc route whose `by` has no binder mints no
        // identity (`deps` carries no `identity` field), so an in-process call
        // must not pass one; recorded under a `nobinder:` key.
        for h in &decl.handlers {
            if let bynk_model::IrHandlerKind::Http { method, path } =
                bynk_model::lower_handler_kind_ir(&h.kind)
                && (bynk_check::actors::bearer_seam_for(h, &t.actors)
                    .is_some_and(|s| s.binder.is_none())
                    || bynk_check::actors::oidc_seam_for(h, &t.actors)
                        .is_some_and(|s| s.binder.is_none()))
            {
                out.insert((
                    name.clone(),
                    format!(
                        "nobinder:{}",
                        crate::emitter::http_handler_method_name_ir(method, &path)
                    ),
                ));
            }
        }
        // #2380 (L5), #3937: an `Oidc` or `Bearer` route that binds its actor, recorded under a
        // `claims:` key, so an in-process call gives it `deps.claims`.
        for h in &decl.handlers {
            if let bynk_model::IrHandlerKind::Http { method, path } =
                bynk_model::lower_handler_kind_ir(&h.kind)
                && bynk_check::actors::claims_binder_for(h, &t.actors).is_some()
            {
                out.insert((
                    name.clone(),
                    format!(
                        "claims:{}",
                        crate::emitter::http_handler_method_name_ir(method, &path)
                    ),
                ));
            }
        }
        // #4344: a `Bearer` arm of an http actor sum, recorded under a `claimsarm:` key (route,
        // then actor), so an in-process call gives that arm `claims` beside its identity.
        for h in &decl.handlers {
            if let bynk_model::IrHandlerKind::Http { method, path } =
                bynk_model::lower_handler_kind_ir(&h.kind)
            {
                let route = crate::emitter::http_handler_method_name_ir(method, &path);
                for arm in bynk_check::actors::claims_sum_arms_for(h, &t.actors) {
                    out.insert((name.clone(), ["claimsarm", &route, &arm].join(":")));
                }
            }
        }
    }
    out
}

/// v0.119: `Some((run_var, agent_name))` when `prop` is a history property — its
/// single `for all` binding is `run: History[Agent]`.
pub(super) fn prop_history_binding(prop: &PropertyDecl) -> Option<(&str, &str)> {
    prop.forall.bindings.iter().find_map(|b| {
        let TypeRef::History(inner, _) = &b.type_ref else {
            return None;
        };
        let TypeRef::Named(id) = &**inner else {
            return None;
        };
        Some((b.name.name.as_str(), id.name.as_str()))
    })
}

pub(super) fn prop_is_history(prop: &PropertyDecl) -> bool {
    prop_history_binding(prop).is_some()
}

/// #5214: a contracted function the runner does not attack, and why. Re-exported
/// from the emit model, where a discovery document reads it.
pub(super) use crate::emit_model::GuardOnly;

/// Why a contracted function is not attacked, as it reads in a run's
/// `contract <fn> (guard only: <reason>)` line (#5214). The function's `ensures`
/// are still asserted at every call a test makes — the dev guard — but the runner
/// generates no arguments for it.
pub(super) const GUARD_ONLY_EFFECT: &str = "an effectful return";
pub(super) const GUARD_ONLY_UNNAMED: &str = "an unnamed `_` parameter";
pub(super) const GUARD_ONLY_UNRESOLVED: &str = "a parameter whose type does not resolve";
pub(super) const GUARD_ONLY_METHOD: &str = "a method";

/// v0.115 (testing track slice 3): the runner's verdict on one contracted
/// function — *a contract is a property that is always on.* The runner generates
/// arguments over the parameters' refinement domains, filters by the `requires`
/// (inputs failing a precondition are discarded, exactly as a `for all … where`
/// does), calls the function, and the dev/test call-site guard asserts each
/// `ensures`, throwing a shrinkable `BynkContractError` on violation.
pub(super) enum ContractAttack {
    /// Nothing to report: no `ensures`, or no parameter to generate.
    NotContracted,
    /// Attacked.
    Attacked,
    /// Contracted but not attacked, with why (#5214): an effectful return (its
    /// inputs include the world), a non-primitive parameter (its generated fields
    /// are `bigint` and could mix with `number` arithmetic), or a parameter the
    /// generator cannot inhabit (an over-narrow / `Matches`-pinned refinement) —
    /// never a false error, mirroring an over-narrow `where`.
    GuardOnly(String),
}

/// What kind of non-primitive parameter this is, in the words of a guard-only line.
fn composite_param_reason(
    ty: checker::TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Arc<Types>,
) -> String {
    let kind = match &*tys.get(ty) {
        checker::Ty::Named { name, .. } => match types.get(name).map(|d| &d.body) {
            Some(TypeBody::Record(_)) => "a record",
            Some(TypeBody::Sum(_)) => "a sum-type",
            Some(TypeBody::RefinedCollection { .. }) => "a refined-collection",
            _ => "a composite",
        },
        checker::Ty::List(_) => "a list",
        checker::Ty::Map(..) => "a map",
        checker::Ty::Set(_) => "a set",
        checker::Ty::Option(_) => "an `Option`",
        checker::Ty::Result(..) => "a `Result`",
        checker::Ty::Error
        | checker::Ty::Never
        | checker::Ty::Base(_)
        | checker::Ty::Effect(_)
        | checker::Ty::HttpResult(..)
        | checker::Ty::QueueResult
        | checker::Ty::HttpOutcome(_)
        | checker::Ty::BoundaryRejection
        | checker::Ty::Asset
        | checker::Ty::RequestHeaders
        | checker::Ty::RequestQuery
        | checker::Ty::RequestCookies
        | checker::Ty::TokenClaims
        | checker::Ty::Query(_)
        | checker::Ty::Stream(_)
        | checker::Ty::Connection(_)
        | checker::Ty::TestConnection(_)
        | checker::Ty::ValidationError
        | checker::Ty::DecodeError
        | checker::Ty::Unit
        | checker::Ty::Actor(_)
        | checker::Ty::ActorSum(_)
        | checker::Ty::Fn { .. }
        | checker::Ty::Var(_) => "a composite",
    };
    [kind, " parameter"].concat()
}

pub(super) fn contract_attack(
    f: &FnDecl,
    resolved: &ResolvedCommons,
    tys: &Arc<Types>,
) -> ContractAttack {
    if f.ensures.is_empty() {
        return ContractAttack::NotContracted;
    }
    if !matches!(&f.name, FnName::Free(_)) {
        return ContractAttack::GuardOnly(GUARD_ONLY_METHOD.to_string());
    }
    if f.params.is_empty() {
        return ContractAttack::NotContracted;
    }
    if matches!(&f.return_type, TypeRef::Effect(_, _)) {
        return ContractAttack::GuardOnly(GUARD_ONLY_EFFECT.to_string());
    }
    if f.params.iter().any(|p| p.name.name == "_") {
        return ContractAttack::GuardOnly(GUARD_ONLY_UNNAMED.to_string());
    }
    for p in &f.params {
        let Some(ty) = checker::resolve_type_ref(&p.type_ref, &resolved.types, tys) else {
            return ContractAttack::GuardOnly(GUARD_ONLY_UNRESOLVED.to_string());
        };
        // Restrict to primitive (or refined-over-primitive) parameters: a
        // generated composite carries `bigint` fields that would mix with the
        // function's `number` arithmetic. Composite-param contracts are covered
        // by the dev guard.
        if numeric_or_scalar_base(ty, &resolved.types, tys).is_none() {
            return ContractAttack::GuardOnly(composite_param_reason(ty, &resolved.types, tys));
        }
        if !test_suites::prop_binding_generable(
            ty,
            &resolved.types,
            test_suites::PROP_GEN_DEPTH,
            tys,
        ) {
            // What the generator cannot draw is named when it can say (`a \`Cron\` refinement has no
            // generator`), so the line is as specific as the `for all` diagnostic for the same type.
            let why = test_suites::prop_binding_pin_reason(
                ty,
                &resolved.types,
                test_suites::PROP_GEN_DEPTH,
                tys,
            );
            return ContractAttack::GuardOnly(match why {
                Some(why) => ["a parameter the generator cannot inhabit (", &why, ")"].concat(),
                None => "a parameter the generator cannot inhabit".to_string(),
            });
        }
    }
    ContractAttack::Attacked
}

/// The primitive base type a parameter erases to — `Some(base)` for a base type
/// or a refinement/opaque over one, `None` for a composite (record/sum/list/map/
/// option/result/etc.). Used to gate a contract as attackable — every param
/// must erase to a primitive `binding_gen`/`destructure_vals` can actually
/// generate/coerce. (Previously also used to conditionally `Number(…)`-wrap a
/// call argument at the attacked function's own call site — v0.114's
/// generator/erasure split; #1426 made that redundant: `destructure_vals`
/// coerces every `Int`-drawing local at the bind site now, so every argument
/// reaching the call is already a real `number`.)
pub(super) fn numeric_or_scalar_base(
    ty: checker::TyId,
    types: &HashMap<String, Arc<TypeDecl>>,
    tys: &Arc<Types>,
) -> Option<BaseType> {
    match &*tys.get(ty) {
        checker::Ty::Base(b) => Some(*b),
        checker::Ty::Named { name, .. } => match &types.get(name)?.body {
            TypeBody::Refined { base, .. } | TypeBody::Opaque { base, .. } => Some(*base),
            TypeBody::Record(_) | TypeBody::Sum(_) | TypeBody::RefinedCollection { .. } => None,
        },
        checker::Ty::Error
        | checker::Ty::Never
        | checker::Ty::Result(..)
        | checker::Ty::Option(_)
        | checker::Ty::Effect(_)
        | checker::Ty::HttpResult(_, _)
        | checker::Ty::QueueResult
        | checker::Ty::HttpOutcome(_)
        | checker::Ty::BoundaryRejection
        | checker::Ty::Asset
        | checker::Ty::RequestHeaders
        | checker::Ty::RequestQuery
        | checker::Ty::RequestCookies
        | checker::Ty::TokenClaims
        | checker::Ty::List(_)
        | checker::Ty::Map(..)
        | checker::Ty::Set(_)
        | checker::Ty::Query(_)
        | checker::Ty::Stream(_)
        | checker::Ty::Connection(_)
        | checker::Ty::TestConnection(_)
        | checker::Ty::ValidationError
        | checker::Ty::DecodeError
        | checker::Ty::Unit
        | checker::Ty::Actor(_)
        | checker::Ty::ActorSum(_)
        | checker::Ty::Fn { .. }
        | checker::Ty::Var(_) => None,
    }
}

/// v0.115: the target unit's contracted free functions the runner can attack, in
/// deterministic (name) order, paired with the resolved view for gen/coercion.
pub(super) fn attackable_contracts(
    target_name: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
    unit_consumes_aliases: &HashMap<String, HashMap<String, String>>,
    tys: &Arc<Types>,
) -> Option<(ResolvedCommons, Vec<FnDecl>, Vec<GuardOnly>)> {
    let (resolved, _) = test_suites::build_privileged_resolved(
        target_name,
        unit_tables,
        unit_uses,
        unit_consumes,
        unit_consumes_aliases,
    )?;
    let table = unit_tables.get(target_name)?;
    let mut fns: Vec<FnDecl> = Vec::new();
    let mut guard_only: Vec<GuardOnly> = Vec::new();
    let methods = table
        .methods
        .values()
        .flat_map(|m| m.instance.values().chain(m.statics.values()));
    for f in table
        .fns
        .values()
        .chain(methods)
        .map(std::sync::Arc::as_ref)
    {
        match contract_attack(f, &resolved, tys) {
            ContractAttack::Attacked => fns.push(f.clone()),
            ContractAttack::GuardOnly(reason) => guard_only.push(GuardOnly {
                function: f.name.display(),
                reason,
            }),
            ContractAttack::NotContracted => {}
        }
    }
    fns.sort_by_key(|a| a.name.display());
    guard_only.sort_by(|a, b| a.function.cmp(&b.function));
    Some((resolved, fns, guard_only))
}

/// #917: the type-only namespace qualifier every named type reachable from
/// `target_name` renders through inside the test module that targets it. A
/// test module imports the target, the contexts it consumes and its `uses`
/// commons only as namespaces (`import * as orders from …`), never inlining
/// their declarations the way a `uses`r module's own production emission does,
/// so *every* name here is foreign and needs one.
///
/// #2075: the precedence is `synthetic_typed_commons_for_target`'s, so a name
/// qualifies through the declaration the case was checked against: the
/// target's own type, then a consumed unit's (#2062: a consumed *context*'s
/// too, whose codecs a `Json.decode[Order]` in a case now generates), then a
/// `uses`d commons'. A consumed type that collides with a `uses`d one never
/// reaches here: the checker refuses that unit (`bynk.consumes.name_conflict`).
pub(super) fn json_codec_qual_for_target(
    target_name: &str,
    unit_tables: &HashMap<String, UnitTable>,
    unit_uses: &HashMap<String, Vec<String>>,
    unit_consumes: &HashMap<String, Vec<String>>,
    // #3536: the suites' own `type`s; one named like a first-party type the
    // target's braces leave out is the suite's, never that type's namespace.
    suite_types: &[bynk_syntax::ast::TypeDecl],
) -> HashMap<String, String> {
    let mut qual = HashMap::new();
    let left_out = |n: &String| {
        unit_tables.get(target_name).is_some_and(|t| {
            t.unselected_consumed_types.contains(n) && suite_types.iter().any(|s| s.name.name == *n)
        })
    };
    // #2702: only the target's own types are all visible (a unit-tier suite sees
    // its target's private declarations, ADR 0683 decision I); another unit's
    // `private` type is not in scope, so it must not claim a name.
    let mut qualify = |units: Option<&Vec<String>>, own: bool| {
        for u in units.into_iter().flatten() {
            let ns = test_ns(u);
            if let Some(table) = unit_tables.get(u) {
                for n in table.types.keys() {
                    if own || (is_public_type(table, n) && !left_out(n)) {
                        qual.entry(n.clone()).or_insert_with(|| ns_qualifier(&ns));
                    }
                }
            }
        }
    };
    // Highest precedence first; `or_insert` keeps the first claim.
    qualify(Some(&vec![target_name.to_string()]), true);
    qualify(unit_consumes.get(target_name), false);
    qualify(unit_uses.get(target_name), false);
    qual
}

/// The integration double of a one-per-Worker binding, as the participant's
/// `env` holds it: the same for every participant, or faulting until the case
/// stubs the operation.
/// #3513 B: `Analytics.dataset()` reads the dataset's name from the variable the deployed
/// Worker's `[vars]` carries, so the harness sets it beside an `Analytics` binding.
fn push_dataset_var(body: &mut Vec<TsStmt>, env: &str, binding: &WorkerBinding, context: &str) {
    if !matches!(binding.source, BindingSource::AnalyticsDataset { .. }) {
        return;
    }
    body.push(TsStmt::assign(
        member(
            ident(env.to_string()),
            crate::emitter::wrangler::dataset_var_name(&binding.name),
        ),
        str_lit(crate::emitter::wrangler::analytics_dataset_name(
            &bynk_project::worker_dir_name(context),
            &binding.name,
        )),
        None,
    ));
}

fn singleton_integration_double(capability: &str) -> TsExpr {
    let factory = match capability {
        // #3300: a fixed version.
        "Version" => "__makeIntegrationVersionMetadata",
        // #3478: a Workers AI binding that faults until stubbed.
        "Ai" => "__makeIntegrationAi",
        // #3515: an Images binding that faults until stubbed.
        "Images" => "__makeIntegrationImages",
        // #3513 B: Analytics SQL never answers in a test; it faults until stubbed.
        "AnalyticsSql" => "__makeIntegrationAnalyticsSql",
        other => unreachable!("singleton `{other}` has no integration binding"),
    };
    call(ident(factory), vec![])
}

#[cfg(test)]
mod tests {
    use super::*;

    // -- sanitise_suite / sanitise_case_name ----------------------------------
    #[test]
    fn sanitise_suite_lowercases_collapses_and_trims() {
        assert_eq!(sanitise_suite("My Suite"), "my_suite");
        assert_eq!(sanitise_suite("Foo__Bar"), "foo_bar");
        assert_eq!(sanitise_suite("  Hello  "), "hello");
        assert_eq!(sanitise_suite("a1B2"), "a1b2");
        assert_eq!(sanitise_suite("!!!"), "suite"); // empty after trim -> fallback
        assert_eq!(sanitise_suite(""), "suite");
    }

    /// No stored golden holds a remote harness, so its text is pinned here: the build, then the
    /// memo, exactly as they were written as text before they were nodes (1B.5a).
    #[test]
    fn the_remote_harness_prints_as_it_always_did() {
        let stmts = emit_remote_harness(&["shop".to_string(), "pay".to_string()]);
        let printed: String = stmts[2..]
            .iter()
            .map(|s| bynk_ts::print_stmt(s, 0))
            .collect();
        let shop = crate::emitter::bindings::service_binding("shop").name;
        let pay = crate::emitter::bindings::service_binding("pay").name;
        assert_eq!(
            printed,
            format!(
                "function __buildHarness() {{\n  const rootEnv: {{ [binding: string]: __ServiceBinding }} = {{}};\n  rootEnv.{shop} = __bynkRemoteBinding(\"{}\");\n  rootEnv.{pay} = __bynkRemoteBinding(\"{}\");\n  return {{ env: rootEnv }};\n}}\nlet __bynkHarness: ReturnType<typeof __buildHarness> | undefined;\nfunction __makeHarness() {{\n  return (__bynkHarness ??= __buildHarness());\n}}\n",
                worker_dir_name("shop"),
                worker_dir_name("pay"),
            )
        );
    }
}
