//! Back-half paydown 1D.2c (#4001 Decision E): the checks `plan::run` makes before it applies,
//! moved out of it unchanged so that `run` reads as orchestration: the `--context` contract-skew
//! gate, the upload order and its cycle report, the foreign callers' pins, and the edge and
//! managed keys. Each returns `Err` with the code `run` exits with, after printing what it always
//! printed, in the order it always printed it.

use super::edge_slots::{EdgeDecisions, Expired, decide_edge_keys, now_secs};
use super::*;
use bynk_driver::{colour, emsg};

/// Slice 4 (DECISION E), and the first check of all: once `--env` is a
/// real, driver-curated concept, a conflicting `-- --env`/`-- --environment`
/// would otherwise reach `wrangler deploy` as a second, contradictory flag —
/// Wrangler's own last-wins parsing deciding silently which one actually
/// deploys, while the ledger records the driver's choice regardless. Reject
/// before any other work, rather than pick a winner between two explicit,
/// conflicting inputs.
/// Then the project's own refusal of a deployment, and the doctor's deploy checks.
pub(crate) fn preflight(
    tb: &dyn Toolbox,
    project_root: &Path,
    node_floor: (u32, u32),
    opts: &DeployOptions,
) -> Result<(), Stop> {
    if let Some(conflict) = conflicting_env_passthrough(&opts.wrangler_args) {
        return Err(Stop::error(
            Entry::new(
                code::ENV_PASSTHROUGH_CONFLICT,
                format!(
                    "`--env {}` conflicts with `{conflict}` after `--` — pass one or the other, not both",
                    opts.environment
                ),
            )
            .with("environment", opts.environment.as_str())
            .with("flag", conflict),
        ));
    }

    // #3107: no contract checks in a deployment; #3562: no Worker groups yet.
    if let Err(e) = bynk_driver::refuse_undeployable_project(project_root) {
        return Err(Stop::error(Entry::new(code::PROJECT_UNDEPLOYABLE, e)));
    }

    let preflight_opts = DoctorOptions {
        only: Some(Capability::Deploy),
        strict: false,
    };
    let report = doctor::diagnose(
        tb,
        &Context {
            project_root: Some(project_root.to_path_buf()),
            in_repo: false,
            node_floor,
        },
        &preflight_opts,
    );
    if report.exit_nonzero(&preflight_opts) {
        let printed = preflight_failure_message(&report);
        colour::eprint(&printed);
        return Err(Stop::refused(plan::refusals::preflight_failed(
            &printed, &report,
        )));
    }
    Ok(())
}

/// What the `--context` gate reads ([`context_gate`]).
pub(crate) struct ContextGate<'a> {
    pub(crate) opts: &'a DeployOptions,
    pub(crate) project_root: &'a Path,
    pub(crate) build_dir: &'a Path,
    pub(crate) workers_dir: &'a Path,
    pub(crate) graph: &'a BTreeMap<String, Vec<String>>,
    pub(crate) groups: &'a GroupNames,
    pub(crate) lock: &'a DeployLock,
    /// #3898 (4a): every built Worker's declarations, for the event delivery refusal.
    pub(crate) resources: &'a BTreeMap<String, Resources>,
    pub(crate) runner: &'static str,
}

/// #3898 (4a): the subscribers `worker` sends its events to by queue, outside this run, whose last
/// push the ledger does not record as consuming the very queue sent to. Empty for a publisher that
/// sends nothing, or whose subscribers all deploy in this run.
pub(crate) fn unready_event_subscribers(
    worker: &str,
    selected: &[String],
    resources: &BTreeMap<String, Resources>,
    lock: &DeployLock,
    environment: &str,
) -> Vec<String> {
    let Some(r) = resources.get(worker) else {
        return Vec::new();
    };
    let mut unready: Vec<String> = r
        .event_sends
        .iter()
        .filter(|send| send.subscriber != worker && !selected.contains(&send.subscriber))
        .filter(|send| !lock.consumes_event_queue(environment, &send.subscriber, &send.queue))
        .map(|send| send.subscriber.clone())
        .collect();
    unready.sort();
    unready.dedup();
    unready
}

/// #3898 (D6, slice 6): the publishers, outside this run, whose compiled routing table holds a
/// guard for a subscriber in this run that differs from the guard the source now compiles to.
/// The table is fixed at the publisher's build, so until the publisher is deployed again it
/// filters by the old pattern: a subscriber whose pattern widened is not sent the events it now
/// accepts. A publisher with no record of the subscriber's queue (never pushed with the route) is
/// not named: the readiness refusal answers for that. Sorted, as `(publisher, subscriber)`.
pub(crate) fn stale_event_guards(
    selected: &[String],
    resources: &BTreeMap<String, Resources>,
    lock: &DeployLock,
    environment: &str,
) -> Vec<(String, String)> {
    let mut stale: Vec<(String, String)> = resources
        .iter()
        .filter(|(publisher, _)| !selected.contains(publisher))
        .flat_map(|(publisher, r)| {
            r.event_sends
                .iter()
                .filter(|send| selected.contains(&send.subscriber))
                .filter(|send| {
                    lock.recorded_event_guard(environment, publisher, &send.queue)
                        .is_some_and(|recorded| recorded != send.guard.as_deref())
                })
                .map(move |send| (publisher.clone(), send.subscriber.clone()))
        })
        .collect();
    stale.sort();
    stale.dedup();
    stale
}

/// #3898 (slice 8, D8): the publishers outside this run that send events to `worker`'s queue but
/// were last pushed before the cut-over: they still deliver through the fan-out to the subscriber's
/// `/_bynk/event/` route, which a current subscriber no longer serves, so deploying `worker` alone
/// would drop every event they emit until they are redeployed.
pub(crate) fn stranded_event_publishers(
    worker: &str,
    selected: &[String],
    resources: &BTreeMap<String, Resources>,
    lock: &DeployLock,
    environment: &str,
) -> Vec<String> {
    // A fan-out delivers only over a Service Binding to a Worker that existed when the publisher was pushed
    // (a push that binds an unpushed Worker is refused), so a subscriber never deployed here cannot be on a
    // pre-cut-over publisher's delivery list: nothing is stranded by its first deploy.
    if !lock.is_deployed(environment, worker) {
        return Vec::new();
    }
    let mut stranded: Vec<String> = resources
        .iter()
        .filter(|(publisher, _)| publisher.as_str() != worker && !selected.contains(publisher))
        .filter(|(_, r)| r.event_sends.iter().any(|send| send.subscriber == worker))
        .filter(|(publisher, _)| lock.is_deployed(environment, publisher))
        .filter(|(publisher, _)| !lock.sent_events_by_queue(environment, publisher))
        .map(|(publisher, _)| publisher.clone())
        .collect();
    stranded.sort();
    stranded
}

/// The stranded publishers whose own `--context` deploy would be refused for want of a recorded consumer of
/// `worker`'s event queue: a project deployed one context at a time before the cut-over has none, so each
/// refusal would name the other as the way out.
pub(crate) fn blocked_stranded_publishers(
    worker: &str,
    stranded: &[String],
    resources: &BTreeMap<String, Resources>,
    lock: &DeployLock,
    environment: &str,
) -> Vec<String> {
    stranded
        .iter()
        .filter(|publisher| {
            unready_event_subscribers(
                publisher,
                std::slice::from_ref(*publisher),
                resources,
                lock,
                environment,
            )
            .iter()
            .any(|subscriber| subscriber == worker)
        })
        .cloned()
        .collect()
}

/// #5133 (§8.4): the pushed `worker`'s `provides` against every live caller's recorded `expects` in
/// `lock`, classified: the half of the callee gate [`context_gate`] runs again against the ledger
/// as if each open split were promoted.
pub(crate) fn callee_skews_against(
    worker: &str,
    manifest: &ContractsManifest,
    lock: &DeployLock,
    (groups, environment): (&GroupNames, &str),
) -> Vec<CalleeSkew> {
    let mut skews = callee_contract_skews(
        worker,
        &manifest.provides,
        lock,
        |context: &str| groups.dir(context),
        environment,
    );
    classify_callee_skews(&mut skews, &manifest.provides_shapes, lock, environment);
    skews
}

/// #5133 (§8.4, D5), #5285 (D9): the stop for a plain deploy of `worker`, which has an open split:
/// `bynk.split.open`, and, when the run also supplies secrets, `bynk.split.secrets` after it, so the
/// refusal names the secret as well as the split. Each is printed, none reaches wrangler.
fn open_split_stop(
    opts: &DeployOptions,
    worker: &str,
    resources: &BTreeMap<String, Resources>,
) -> Stop {
    Stop::coded_all(plan::refusals::open_split_refusals(
        &opts.environment,
        worker,
        &plan::refusals::Supplied::of(opts)
            .for_worker(&plan::worker_secret_names(resources, worker)),
        false,
    ))
}

/// D11(b), #5316: a compatible skew of a candidate caller against its callee is judged by the
/// split's own plan, which pins it to the callee's candidate when the callee is split and refuses
/// it (`bynk.split.contract_callee_fixed`) when it is not. A breaking skew, or one whose shape is
/// not on record, is still refused here.
fn drop_caller_skews_the_plan_judges(skews: &mut Vec<ContractSkew>, opts: &DeployOptions) {
    if opts.percentage.is_some() {
        skews.retain(|s| {
            !s.compat
                .as_ref()
                .is_some_and(|c| c.verdict == bynk_check::contract_compat::Verdict::Compatible)
        });
    }
}

/// D11(a), #5315: the callee skews a gradual deployment of `worker` answers, which are no refusal
/// here.
///
/// A split of the callee builds its candidate accepting the older contracts its stable callers
/// were compiled against (`split_accepts`), so a skew that is compatible for such a caller is
/// dropped: the stable keeps serving it as it does, and the candidate answers it. A breaking skew,
/// one whose shape is not on record, and any skew of a caller that is itself split (its
/// candidate's contract is not accepted by this callee; D11-2, #5316) are still refused.
///
/// A promote makes the candidate the only version. It was built accepting what the split
/// recorded in the ledger (`accepts`), and a promote does not rebuild, so a skew whose caller
/// hash is one of those is answered too.
fn drop_skews_a_split_answers(
    skews: &mut Vec<CalleeSkew>,
    opts: &DeployOptions,
    lock: &DeployLock,
    worker: &str,
) {
    let env = opts.environment.as_str();
    if opts.percentage.is_some() {
        skews.retain(|s| {
            let compatible = s
                .compat
                .as_ref()
                .is_some_and(|c| c.verdict == bynk_check::contract_compat::Verdict::Compatible);
            !(compatible && !lock.splits(env).contains_key(s.caller.as_str()))
        });
    }
    if opts.promote
        && let Some(record) = lock.splits(env).get(worker)
    {
        skews.retain(|s| {
            !record
                .accepts
                .get(&s.dependency)
                .and_then(|services| services.get(&s.service))
                .is_some_and(|hashes| hashes.contains(&s.expected))
        });
    }
}

/// (D4) `--context` does not deploy a dependency closure. A binding to a
/// Worker that has never been pushed fails at upload, so say which one
/// rather than letting Cloudflare's own error carry it. Then the contract
/// skews, either way round, of the one context selected.
pub(crate) fn context_gate(gate: &ContextGate<'_>, selected: &[String]) -> Result<(), Stop> {
    let ContextGate {
        opts,
        project_root,
        build_dir,
        workers_dir,
        graph,
        groups,
        lock,
        resources,
        runner,
    } = *gate;
    let env = opts.environment.as_str();
    // #5133 (§8.4): a plain deploy of a Worker with an open split is refused before anything else
    // is judged, so the refusal that names the remedies is the one the user sees.
    if !opts.dry_run
        && opts.percentage.is_none()
        && !opts.promote
        && let Some(worker) = selected.iter().find(|w| lock.splits(env).contains_key(*w))
    {
        return Err(open_split_stop(opts, worker, resources));
    }
    if opts.context.is_some()
        && let [worker] = selected
    {
        let absent = absent_dependencies(worker, graph, lock, &opts.environment);
        if !absent.is_empty() {
            return Err(Stop::printed(
                code::DEPENDENCY_NOT_DEPLOYED,
                &absent_dependencies_refusal(env, worker, &absent),
                &[
                    ("worker", deployed_worker_name(env, worker).into()),
                    (
                        "dependencies",
                        absent
                            .iter()
                            .map(|a| deployed_worker_name(env, a))
                            .collect::<Vec<_>>()
                            .into(),
                    ),
                ],
            ));
        }

        // #3898 (4a): a publisher that sends by queue must not run ahead of a subscriber that has no
        // consumer, or its messages wait only as long as the queue's retention.
        let unready = unready_event_subscribers(worker, selected, resources, lock, env);
        if !unready.is_empty() {
            if !opts.force {
                return Err(Stop::printed(
                    code::EVENT_SUBSCRIBER_NOT_READY,
                    &event_subscribers_not_ready_refusal(env, worker, &unready),
                    &[
                        ("worker", deployed_worker_name(env, worker).into()),
                        (
                            "subscribers",
                            unready
                                .iter()
                                .map(|a| deployed_worker_name(env, a))
                                .collect::<Vec<_>>()
                                .into(),
                        ),
                    ],
                ));
            }
            colour::eprint(&event_subscribers_forced_note(env, worker, &unready));
        }

        // #3898 (slice 8, D8): a subscriber no longer serves the legacy event route, so a publisher
        // still on the fan-out would drop its events to it.
        let stranded = stranded_event_publishers(worker, selected, resources, lock, env);
        if !stranded.is_empty() {
            if !opts.force {
                return Err(Stop::printed(
                    code::EVENT_PUBLISHER_PRE_CUTOVER,
                    &event_publishers_pre_cutover_refusal(
                        env,
                        worker,
                        &stranded,
                        &blocked_stranded_publishers(worker, &stranded, resources, lock, env),
                    ),
                    &[
                        ("worker", deployed_worker_name(env, worker).into()),
                        (
                            "publishers",
                            stranded
                                .iter()
                                .map(|a| deployed_worker_name(env, a))
                                .collect::<Vec<_>>()
                                .into(),
                        ),
                    ],
                ));
            }
            colour::eprint(&event_publishers_pre_cutover_forced_note(
                env, worker, &stranded,
            ));
        }

        // #3898 (D6): a subscriber deployed alone with a pattern its publishers were not compiled
        // with is under-served until they are deployed again; say which.
        let stale = stale_event_guards(selected, resources, lock, env);
        if !stale.is_empty() {
            colour::eprint(&event_guard_stale_warning(env, &stale));
        }

        // v0.177 (#643): the other half of D4. The dependency exists — but does
        // it still provide the contract this worker was compiled against?
        // Without this, the push succeeds and production discovers the skew by
        // 409ing. `--context` is precisely the flag that makes this reachable.
        let mut manifest = match read_contracts_manifest(&workers_dir.join(worker)) {
            Ok(m) => m,
            Err(e) => return Err(manifest_unreadable(worker, &e)),
        };
        let mut skews = contract_skews(
            &manifest.expects,
            lock,
            |context: &str| groups.dir(context),
            &opts.environment,
        );
        classify_contract_skews(
            &mut skews,
            &manifest.expects_shapes,
            lock,
            |context: &str| groups.dir(context),
            &opts.environment,
        );
        // #5133 (§8.4): a Worker it calls may be split, and then both its versions can answer.
        let promoted = lock.as_if_promoted(&opts.environment).map_err(|why| {
            Stop::error(Entry::new(
                crate::deploy::split_checks::code::LEDGER_STALE,
                why,
            ))
        })?;
        if let Some(promoted) = &promoted {
            let mut more = contract_skews(
                &manifest.expects,
                promoted,
                |context: &str| groups.dir(context),
                &opts.environment,
            );
            classify_contract_skews(
                &mut more,
                &manifest.expects_shapes,
                promoted,
                |context: &str| groups.dir(context),
                &opts.environment,
            );
            merge_skews(&mut skews, more);
        }
        drop_caller_skews_the_plan_judges(&mut skews, opts);
        if !skews.is_empty() {
            let printed = contract_skew_refusal(&opts.environment, worker, &skews);
            colour::eprint(&printed);
            return Err(Stop::refused(contract_skew_entry(
                &opts.environment,
                worker,
                &skews,
                &printed,
            )));
        }

        // #2077: and the callee half. Does this build still provide what every
        // *other* live Worker was compiled against? Without this, pushing a
        // callee whose contract changed answers each live caller 409.
        let mut callee_skews = callee_contract_skews(
            worker,
            &manifest.provides,
            lock,
            |context: &str| groups.dir(context),
            &opts.environment,
        );
        classify_callee_skews(
            &mut callee_skews,
            &manifest.provides_shapes,
            lock,
            &opts.environment,
        );
        if let Some(promoted) = &promoted {
            merge_skews(
                &mut callee_skews,
                callee_skews_against(worker, &manifest, promoted, (groups, &opts.environment)),
            );
        }
        // #2554: a callee ahead of its callers may answer the older contract
        // they were compiled against, when the change is compatible for them.
        // The older contracts are recorded in `bynk.contracts.lock` and the
        // callee rebuilt to carry them.
        let mut recorded = false;
        if opts.accept_compatible_skew {
            let wanted =
                shapes_to_accept(&callee_skews, &manifest.accepts, lock, &opts.environment);
            if !wanted.is_empty() && opts.dry_run {
                // A dry run writes nothing and builds nothing: it reports what
                // the real run would record, and treats it as accepted.
                for (_, service, hash, _) in &wanted {
                    manifest
                        .accepts
                        .entry(service.clone())
                        .or_default()
                        .push(hash.clone());
                }
            } else if !wanted.is_empty() {
                match record_accepted(project_root, &wanted) {
                    Ok(()) => recorded = true,
                    Err(e) => {
                        let path = bynk_driver::contracts_lock::lock_path(project_root);
                        return Err(Stop::error(plan::refusals::lock_unwritable(&path, &e)));
                    }
                }
                // The build reads the lock, so the callee carries what was just
                // recorded.
                if !rebuild(project_root, build_dir, opts) {
                    let path = bynk_driver::contracts_lock::lock_path(project_root);
                    return Err(Stop::error(plan::refusals::rebuild_failed(&path)));
                }
                manifest = match read_contracts_manifest(&workers_dir.join(worker)) {
                    Ok(m) => m,
                    Err(e) => return Err(manifest_unreadable(worker, &e)),
                };
                callee_skews = callee_contract_skews(
                    worker,
                    &manifest.provides,
                    lock,
                    |context: &str| groups.dir(context),
                    &opts.environment,
                );
                classify_callee_skews(
                    &mut callee_skews,
                    &manifest.provides_shapes,
                    lock,
                    &opts.environment,
                );
                if let Some(promoted) = &promoted {
                    merge_skews(
                        &mut callee_skews,
                        callee_skews_against(
                            worker,
                            &manifest,
                            promoted,
                            (groups, &opts.environment),
                        ),
                    );
                }
            }
        }
        drop_skews_a_split_answers(&mut callee_skews, opts, lock, worker);
        let callee_skews = if opts.accept_compatible_skew {
            let (accepted, refused) = partition_accepted(callee_skews, &manifest.accepts);
            if !accepted.is_empty() {
                eprint!(
                    "{}",
                    accepted_skew_notice(
                        &opts.environment,
                        worker,
                        &accepted,
                        recorded,
                        opts.dry_run
                    )
                );
            }
            refused
        } else {
            callee_skews
        };
        if !callee_skews.is_empty() {
            let entries = report_callee_skews(
                callee_skews,
                graph,
                (&opts.environment, worker),
                (runner, lock),
            );
            return Err(Stop {
                refusals: entries,
                ..Stop::from(ExitCode::FAILURE)
            });
        }
        // #2554: older contracts the lock still accepts that no live caller
        // was compiled against any more are noise; say so.
        if let Ok(existing) = bynk_driver::contracts_lock::read(project_root)
            && let Ok(contracts) =
                bynk_project::contracts_lock::parse(existing.as_deref(), project_root)
        {
            let dir_of = |context: &str| groups.dir(context);
            let unused = unused_accepted(&contracts, (worker, &dir_of), lock, &opts.environment);
            if !unused.is_empty() {
                colour::eprint(&unused_accepted_notice(&unused));
            }
        }
        for caller in unrecorded_callers(worker, graph, lock, &opts.environment) {
            colour::eprint(&unrecorded_caller_warning(env, worker, &caller));
        }
    }
    Ok(())
}

/// The upload order of `selected` over `graph`, or the cycle that prevents one, reported.
pub(crate) fn ordered(
    selected: &[String],
    graph: &BTreeMap<String, Vec<String>>,
) -> Result<Vec<String>, Stop> {
    match deploy_order(selected, graph) {
        Ok(order) => Ok(order
            .into_iter()
            // A whole-project run orders every worker; `--context` orders only
            // the selection, but the DFS reaches its (already-live) targets —
            // drop them, D4 having already checked them.
            .filter(|worker| selected.contains(worker))
            .collect::<Vec<_>>()),
        Err(e) => {
            emsg!("bynk: error: {e}");
            let OrderError::Cycle(path) = &e;
            let entry =
                Entry::new(code::UPLOAD_ORDER_CYCLE, e.to_string()).with("cycle", path.clone());
            Err(Stop::refused(entry))
        }
    }
}

/// A Worker's contracts manifest that cannot be read: the run stops, naming the Worker.
fn manifest_unreadable(worker: &str, cause: &dyn std::fmt::Display) -> Stop {
    Stop::error(plan::refusals::manifest_unreadable(worker, cause))
}

/// I4 (#1970, track §11 Q6): a declared foreign caller's pin. Refused
/// before the plan, `--dry-run` included, as a Bynk caller's skew is: the
/// foreign caller's client would be refused on every call.
pub(crate) fn check_foreign_pins(
    project_root: &Path,
    workers_dir: &Path,
    order: &[String],
    opts: &DeployOptions,
) -> Result<(), Stop> {
    let pins = match read_pins(project_root) {
        Ok(pins) => pins,
        Err(e) => {
            return Err(Stop::error(plan::refusals::pins_unreadable(PIN_FILE, &e)));
        }
    };
    let mut built_foreign: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>> =
        BTreeMap::new();
    for worker in order {
        match read_contracts_manifest(&workers_dir.join(worker)) {
            Ok(m) if !m.foreign.is_empty() => {
                built_foreign.insert(context_of(worker), m.foreign);
            }
            Ok(_) => {}
            Err(e) => return Err(manifest_unreadable(worker, &e)),
        }
    }
    let in_run: BTreeSet<String> = order.iter().map(|w| context_of(w)).collect();
    let (broken, unpinned) = check_pins(&pins, &built_foreign, &in_run, opts.context.is_none());
    if !broken.is_empty() {
        let printed = refusal_message(&broken);
        colour::eprint(&printed);
        return Err(Stop::refused(broken_pins_entry(&broken, &printed)));
    }
    if !unpinned.is_empty() {
        colour::eprint(&unpinned_message(&unpinned));
    }
    Ok(())
}

/// What [`decide_keys`] reads.
pub(crate) struct KeysCx<'a> {
    pub(crate) order: &'a [String],
    pub(crate) resources: &'a BTreeMap<String, Resources>,
    pub(crate) api: &'a dyn CloudflareApi,
    pub(crate) workers_dir: &'a Path,
    pub(crate) lock: &'a DeployLock,
    pub(crate) opts: &'a DeployOptions,
}

/// What the run decided of the secrets it manages: each Worker's `secret list`, each edge's key,
/// and each foreign caller's secret and session key.
pub(crate) struct Keys {
    pub(crate) listed: BTreeMap<String, Option<BTreeSet<String>>>,
    pub(crate) edge_keys: BTreeMap<Edge, EdgeKey>,
    /// #4526: the retiring edge-key slots whose window has passed, by callee Worker, to clean up.
    pub(crate) expired: BTreeMap<String, Vec<Expired>>,
    /// #4526: the retiring slots (worker, first-slot name) the run cleaned up, as it goes.
    pub(crate) cleaned: std::cell::RefCell<BTreeSet<(String, String)>>,
    pub(crate) foreign_secrets: BTreeSet<String>,
    pub(crate) foreign_keys: BTreeMap<(String, String), ForeignKey>,
}

/// #4697: the Workers a `--cancel-move` run pushes: the receivers of the move under way that moves
/// the context it names. `None` for any other run.
fn cancel_receivers(lock: &DeployLock, opts: &DeployOptions) -> Option<Vec<String>> {
    let record = super::cancel_manifest::cancelled_record(lock, opts)?;
    Some(record.moves.iter().map(|m| m.to_worker.clone()).collect())
}

/// I2 (#1971): each edge's key is decided over both its ends at once, so
/// each Worker's `secret list` is asked here, before anything is pushed,
/// and the per-context step reuses the answer. That covers every Worker
/// this run deploys and the far end of each edge it touches, which a
/// `--context` run does not deploy. Asked before the KV ids are
/// materialised and any `[env.<name>]` table is synthesised: wrangler loads
/// that config (a placeholder id included) and addresses the same Worker
/// either way, since the `name` the synthesised table sets (#2028) is the
/// one Wrangler's `--env` default gives a table without one.
pub(crate) fn decide_keys(cx: &KeysCx<'_>, secret_source: &SecretSource) -> Result<Keys, ExitCode> {
    let KeysCx {
        order,
        resources,
        api,
        workers_dir,
        lock,
        opts,
    } = *cx;
    let in_run: BTreeSet<&str> = order.iter().map(String::as_str).collect();
    let edges: Vec<Edge> = project_edges(resources)
        .into_iter()
        .filter(|e| in_run.contains(e.caller.as_str()) || in_run.contains(e.callee.as_str()))
        .collect();
    let mut asked: BTreeSet<&str> = in_run.clone();
    for e in &edges {
        asked.insert(&e.caller);
        asked.insert(&e.callee);
    }
    let listed: BTreeMap<String, Option<BTreeSet<String>>> = asked
        .iter()
        .map(|worker| {
            let answer = list_secrets(api, &workers_dir.join(worker), &opts.environment);
            (worker.to_string(), answer)
        })
        .collect();
    let EdgeDecisions {
        keys: edge_keys,
        expired,
    } = decide_edge_keys(
        &edges,
        &in_run,
        &listed,
        lock,
        (opts, now_secs()),
        cancel_receivers(lock, opts).as_deref(),
    )?;
    // I3 (#1971): each foreign caller's secret, and (#3386) each `SignedCookie` actor's signing
    // key, on the context in the run that holds it. Only that end is ours, so a `--context` run
    // decides them too.
    let managed = ManagedKeys {
        order,
        resources,
        listed: &listed,
    };
    let foreign_secrets = managed.names();
    let foreign_keys = match managed.decide(lock, opts, secret_source) {
        Ok(keys) => keys,
        Err(e) => {
            colour::eprint(&e);
            return Err(ExitCode::FAILURE);
        }
    };
    // #3939: `--force` keeps a set `ApiKey` pepper, and the plan says so.
    for note in managed.pepper_kept_under_force(lock, opts, secret_source) {
        colour::eprint(&note);
    }
    Ok(Keys {
        listed,
        edge_keys,
        expired,
        cleaned: std::cell::RefCell::new(BTreeSet::new()),
        foreign_secrets,
        foreign_keys,
    })
}

/// What [`account_checks`] reads: the plan the run confirms, and what it was derived from.
pub(crate) struct AccountCx<'a> {
    pub(crate) project_root: &'a Path,
    pub(crate) opts: &'a DeployOptions,
    pub(crate) plan: &'a Plan<'a>,
    pub(crate) order: &'a [String],
    pub(crate) resources: &'a BTreeMap<String, Resources>,
    pub(crate) lock: &'a DeployLock,
    pub(crate) hyperdrive_wants: &'a hyperdrive::Wants,
}

/// #4056 Decision E: a run whose steps will call the account's REST API for a resource kind
/// (KV since 1D.4a, R2 and D1 since 1D.4b, Vectorize since 1D.4c, queues since 1D.4d) needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, checked here, after
/// the plan and before the confirmation, so a missing one is refused before anything is created.
/// The first kind in list order that needs them reports, in its own words. A run that needs
/// nothing asks nothing: a redeploy with everything recorded still works with `wrangler login`.
fn account_resource_credentials(cx: &AccountCx<'_>) -> Result<(), ExitCode> {
    let project = ProjectCx {
        ledger: LedgerView::of(cx.lock, &cx.opts.environment),
        resources: cx.resources,
        order: cx.order,
    };
    let orphans = &cx.plan.orphans;
    // #3898 (3c): an event queue is a queue to the account, and its prune the same call.
    let queue_orphans: Vec<String> = orphans
        .queues
        .iter()
        .chain(&orphans.event_queues)
        .cloned()
        .collect();
    let checked = resource_credentials(
        &project,
        &orphans.kv,
        &orphans.vectorize,
        &queue_orphans,
        cx.opts.prune,
        |purpose| crate::cloudflare::rest::for_kind(purpose).map(drop),
    );
    checked.map_err(|refusal| {
        emsg!("bynk: error: {refusal}");
        ExitCode::FAILURE
    })
}

/// [`account_resource_credentials`]'s decision over `credentials`, the run's client check for a
/// kind (a test's stand-in): the refusal, in the first needing kind's words, or `Ok` when no
/// step needs the account or the credentials are there.
pub(crate) fn resource_credentials(
    project: &ProjectCx<'_>,
    kv_orphans: &[OrphanKv],
    vectorize_orphans: &[OrphanVectorize],
    queue_orphans: &[String],
    prune: bool,
    credentials: impl Fn(
        crate::cloudflare::rest::Purpose,
    ) -> Result<(), crate::cloudflare::CloudflareError>,
) -> Result<(), String> {
    use crate::cloudflare::rest::Purpose;
    let needed = [
        (
            Purpose::Kv,
            kv_calls_the_account(project, kv_orphans, prune),
        ),
        (Purpose::R2, r2_calls_the_account(project)),
        (Purpose::D1, d1_calls_the_account(project)),
        (
            Purpose::Vectorize,
            vectorize_calls_the_account(project, vectorize_orphans, prune),
        ),
        (
            Purpose::Queues,
            queues_calls_the_account(project, queue_orphans, prune),
        ),
    ];
    for (purpose, _) in needed.into_iter().filter(|(_, needed)| *needed) {
        credentials(purpose).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// What the account checks found, for the apply: the wrangler to run, the ids each stored secret
/// and certificate is linked to, and the Hyperdrive API.
pub(crate) struct AccountChecked {
    pub(crate) probe: probe::Probe,
    pub(crate) linked_stores: BTreeMap<(String, String), String>,
    pub(crate) hyperdrive_api: Option<hyperdrive::RestHyperdrive>,
}

/// The checks after the plan and before the confirmation: whether a CI job may deploy it, the
/// wrangler that will, authentication, the foreign Workers it binds, the linked stores, AI Search
/// instances and certificates, and the Hyperdrive API.
pub(crate) fn account_checks(
    tb: &dyn Toolbox,
    cx: &AccountCx<'_>,
) -> Result<AccountChecked, ExitCode> {
    let AccountCx {
        project_root,
        opts,
        plan,
        order,
        resources,
        lock,
        hyperdrive_wants,
    } = *cx;
    if unrecordable_in_ci(order, resources, lock, &opts.environment, hyperdrive_wants) {
        return Err(ExitCode::FAILURE);
    }
    let (manager, probe) = probe::detect_in_project(tb, "wrangler", project_root);
    // #1796: before authenticating, so the refusal costs no network call.
    if let Some(refusal) = preflight_refusal(tb, &probe, manager, order, resources) {
        colour::eprintln(&refusal);
        return Err(ExitCode::FAILURE);
    }
    let api = Account::new(Wrangler::new(&probe.provenance, project_root));
    if !whoami(&api) {
        emsg!(
            "bynk: error: Cloudflare authentication is unavailable; run `wrangler login` or set CLOUDFLARE_API_TOKEN"
        );
        return Err(ExitCode::FAILURE);
    }
    // Interop I5 (#1972, track §11 Q8): a foreign Worker a Service Binding
    // names is not Bynk's to create, so a missing one is a warning, never a
    // refusal from the driver. Asked once per Worker, before the
    // confirmation, so the user decides with it in view.
    for warning in foreign_worker_warnings(order, resources, |name| worker_presence(&api, name)) {
        colour::eprintln(&warning);
    }
    // A first deploy under a name the account already has would replace that Worker unannounced.
    // An agent move pushes to Workers the ledger names only once it goes live, so it is left out.
    let moving = !opts.move_agent.is_empty() || opts.cancel_move.is_some();
    let recorded = lock.deployed_workers(&opts.environment);
    let first: Vec<_> = (order.iter().zip(&plan.contexts))
        .filter(|(worker, _)| !moving && !recorded.contains(worker))
        .map(|(_, context)| context.worker.clone())
        .collect();
    for warning in taken_name_warnings(&first, |name| worker_presence(&api, name)) {
        colour::eprintln(&warning);
    }
    // #3301: a stored secret is linked, never created, so a missing store or
    // secret stops the run here, before the confirmation and before anything
    // is provisioned or pushed.
    let Some(linked_stores) = link_for_run(order, resources) else {
        return Err(ExitCode::FAILURE);
    };
    // #3480: an AI Search instance too: found by name, never created.
    if !link_ai_search_for_run(order, resources) {
        return Err(ExitCode::FAILURE);
    }
    // #3319: the Hyperdrive API client, checked here, before the confirmation,
    // so a missing token costs nothing.
    let Ok(hyperdrive_api) = hyperdrive::api_for_run(
        order,
        resources,
        lock,
        &opts.environment,
        hyperdrive_wants,
        &plan.orphans,
        opts.prune,
    ) else {
        return Err(ExitCode::FAILURE);
    };
    account_resource_credentials(cx)?;
    Ok(AccountChecked {
        probe,
        linked_stores,
        hyperdrive_api,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #3797: a cycle in the Service Bindings is a refusal entry naming the cycle, with the
    /// stderr line unchanged.
    #[test]
    fn a_cycle_in_the_upload_order_is_a_refusal_entry_naming_it() {
        let graph = BTreeMap::from([
            ("a".to_string(), vec!["b".to_string()]),
            ("b".to_string(), vec!["a".to_string()]),
        ]);
        let stop = ordered(&["a".to_string(), "b".to_string()], &graph)
            .expect_err("a cycle has no upload order");
        assert_eq!(stop.refusals.len(), 1);
        let entry = &stop.refusals[0];
        assert_eq!(entry.code, "bynk.deploy.upload_order_cycle");
        let cycle = entry.subject["cycle"]
            .as_array()
            .expect("the cycle is listed");
        assert!(
            cycle.iter().any(|w| w == "a") && cycle.iter().any(|w| w == "b"),
            "{entry:?}"
        );
        assert!(entry.override_flag.is_none());
    }

    #[test]
    fn an_unreadable_manifest_names_its_worker() {
        let stop = manifest_unreadable("shop-orders", &"no such file");
        assert_eq!(stop.refusals.len(), 1);
        let entry = &stop.refusals[0];
        assert_eq!(entry.code, "bynk.deploy.contracts_manifest_unreadable");
        assert_eq!(entry.subject["worker"], "shop-orders");
        assert!(
            entry.message.starts_with("could not read `shop-orders`'s "),
            "{}",
            entry.message
        );
    }
}
