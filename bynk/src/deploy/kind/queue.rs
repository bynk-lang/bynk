//! 1D.1d (#3929): queues, each queue a Worker consumes (`from queue("n")`) or sends to
//! (`capability X = Queue @name("n")`, P2 #2578), as one [`ResourceKind`].
//!
//! A queue is an account resource addressed by name, not something a Worker owns: two contexts
//! consuming `"jobs"` mean one queue, so its records are environment-wide (`Environment::queues`,
//! with the ones only found on the account in `Environment::reused_queues`, #2579), and the run
//! attempts each queue once, across Workers. The ledger is a planning aid here, authoritative for
//! nothing (ADR 0194 D2): every queue is checked against the account on every deploy. A queue
//! nothing names any more is an orphan, which `--prune` deletes unless the project only reused it.

use super::*;
use crate::cloudflare::rest::Purpose;
use crate::cloudflare::rest::queues::BACKLOG_WINDOW_MINUTES;

/// The queue kind.
pub(crate) struct Queue;

/// [`Queue`]'s records: environment-wide sets, by name. The Worker is not part of the key.
pub(crate) struct QueueTable;

impl QueueTable {
    /// Note that this project has created `queue`: whatever the ledger held before is stale, and
    /// the queue is Bynk's to prune now. Whether the ledger changed, so a re-run that provisions
    /// nothing also writes nothing.
    pub(crate) fn created(env: &mut Environment, queue: &str) -> bool {
        let was_reused = env.reused_queues.remove(queue);
        env.queues.insert(queue.to_string()) || was_reused
    }

    /// Note that `queue` was already on the account when this project met it (#2579): confirmed
    /// to exist, so the plan says `reuse`, but not Bynk's to prune. A queue the ledger already
    /// holds is left as it was, whichever way. Whether the ledger changed.
    pub(crate) fn reused(env: &mut Environment, queue: &str) -> bool {
        if !env.queues.insert(queue.to_string()) {
            return false;
        }
        env.reused_queues.insert(queue.to_string());
        true
    }
}

/// What provisioning and pruning change in [`Queue`]'s environment-wide records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum QueueChange {
    /// The queue, provisioned: as Bynk's when this run `created` it, as reused otherwise
    /// ([`record_provisioned_queue`]). Written only when that changed the ledger.
    Provisioned { queue: String, created: bool },
    /// The queue, deleted by `--prune`.
    Forget(String),
}

impl LedgerChange for QueueChange {
    fn apply(self, lock: &mut DeployLock, environment: &str) -> bool {
        match self {
            QueueChange::Provisioned { queue, created } => record_provisioned_queue(
                lock.environments
                    .entry(environment.to_string())
                    .or_default(),
                &queue,
                created,
            ),
            QueueChange::Forget(queue) => {
                if let Some(env) = lock.environments.get_mut(environment) {
                    QueueTable::remove(env, "", &queue);
                }
                true
            }
        }
    }
}

impl LedgerTable for QueueTable {
    /// The queue's name: the record is that the queue is there.
    type Record = String;

    fn get<'l>(env: &'l Environment, _worker: &str, queue: &str) -> Option<&'l String> {
        env.queues.get(queue)
    }

    fn insert(env: &mut Environment, _worker: &str, queue: &str, _record: String) {
        QueueTable::created(env, queue);
    }

    fn remove(env: &mut Environment, _worker: &str, queue: &str) {
        env.queues.remove(queue);
        env.reused_queues.remove(queue);
    }

    fn entries(env: &Environment) -> Vec<(&str, &str, &String)> {
        env.queues
            .iter()
            .map(|queue| ("", queue.as_str(), queue))
            .collect()
    }
}

/// One queue a Worker names: by its logical name, and whether the Worker consumes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QueueDecl<'r> {
    pub(crate) name: &'r str,
    pub(crate) consumed: bool,
}

impl ResourceKind for Queue {
    const ID: KindId = KindId::Queue;

    type Decl<'r> = QueueDecl<'r>;
    type Record = String;
    type Table = QueueTable;
    type Line<'r> = PlanQueue;
    /// The queue's logical name, or (as the plan shows it) its account name.
    type Orphan = String;
    /// The queues this run has already attempted, across Workers.
    type Live<'a> = Option<&'a std::cell::RefCell<BTreeSet<String>>>;
    /// Nothing: the config binds a queue by the name it already carries.
    type Bound = ();
    type Change = QueueChange;
    type Step<'r> = QueueStep<'r>;

    const GUARDS: &'static [&'static str] = &[
        "a queue this run has already attempted, for an earlier Worker, is not made again",
        "a queue is made only when `queues info` finds no queue of its name on the account",
    ];

    /// Every queue the Worker consumes or sends to, in name order, each once
    /// ([`Resources::all_queues`]).
    fn declared(r: &Resources) -> Vec<QueueDecl<'_>> {
        let all: BTreeSet<&String> = r.queues.iter().chain(&r.producer_queues).collect();
        all.into_iter()
            .map(|name| QueueDecl {
                name,
                consumed: r.queues.contains(name),
            })
            .collect()
    }

    fn binding<'r>(decl: Self::Decl<'r>) -> &'r str {
        decl.name
    }

    fn lines<'p, 'r>(context: &'p ContextPlan<'r>) -> &'p [PlanQueue] {
        &context.queues
    }

    fn lines_mut<'p, 'r>(context: &'p mut ContextPlan<'r>) -> &'p mut Vec<PlanQueue> {
        &mut context.queues
    }

    fn live_in<'a>(lives: Lives<'a>) -> Self::Live<'a> {
        lives.queues
    }

    /// P2 (#2578): an unrecorded consumed queue is `create`, a forecast that the first deploy's
    /// record corrects. A queue only sent to is recorded only if Bynk made it, so an adopted one
    /// would read `create` forever: it is `create or reuse` until a record says otherwise.
    fn plan_line<'r>(
        cx: &PlanCx<'_>,
        decl: Self::Decl<'r>,
        _live: Self::Live<'_>,
    ) -> Self::Line<'r> {
        PlanQueue {
            action: if cx.ledger.recorded::<Queue>(cx.worker, decl.name).is_some() {
                "reuse"
            } else if decl.consumed {
                "create"
            } else {
                "create or reuse"
            },
            queue: env_qualify(cx.ledger.environment, decl.name),
            role: if decl.consumed { "consume" } else { "produce" },
        }
    }

    /// #4683: what the Worker consumes as of this push, so its next push can detach a queue it
    /// stops consuming before Cloudflare refuses the version for it.
    fn after_push(env: &mut Environment, worker: &str, declared: &Resources) {
        env.record_consumes(worker, declared.queues.iter().cloned().collect());
    }

    fn short_line(queue: &PlanQueue, out: &mut String) {
        out.push_str(&format!("queue {} {}\n", queue.action, queue.queue));
    }

    fn listing(queue: &PlanQueue) -> Option<on_account::Listing> {
        matches!(queue.action, "create" | "create or reuse").then_some((Self::ID, None))
    }

    /// A queue already on the account is `reuse`; one only sent to that is not is `create`
    /// (#3494).
    fn checked_against(
        queue: &mut PlanQueue,
        _shown_worker: &str,
        on: &on_account::OnAccount,
        _notes: &mut Vec<String>,
    ) {
        queue.action = held_verb(queue.action, on.holds(Self::ID, None, &queue.queue));
    }

    /// #3877: a queue's name (a consumer's, a producer's or a dead-letter queue's) gains `-<environment>`
    /// outside `default`, and Cloudflare takes 63 characters at most. The build can check the name alone;
    /// only the plan knows the environment, so a name that overflows once qualified is refused here, before
    /// anything is created.
    fn name_problem(cx: &ProjectCx<'_>) -> Option<String> {
        queue_name_problem(cx.resources, cx.ledger.environment)
    }

    fn orphans_in(orphans: &Orphans) -> &[String] {
        &orphans.queues
    }

    fn set_orphans(orphans: &mut Orphans, found: Vec<String>) {
        orphans.queues = found;
    }

    /// Every recorded queue no Worker of the project consumes or (P2, #2578) sends to, less the
    /// ones it only reused. A queue two contexts still consume is never an orphan because a third
    /// that used to consume it was removed.
    fn orphans(cx: &OrphanCx<'_>) -> Vec<String> {
        let live_queues: BTreeSet<&str> = cx
            .resources
            .values()
            .flat_map(|r| {
                r.queues
                    .iter()
                    .chain(&r.producer_queues)
                    .map(String::as_str)
            })
            .collect();
        cx.env
            .queues
            .iter()
            .filter(|queue| !live_queues.contains(queue.as_str()))
            .filter(|queue| !cx.env.reused_queues.contains(queue.as_str()))
            // #3898 (3c): a reserved name an older ledger recorded here is an event queue's,
            // pruned only as one ([`EventQueue`]), with `--force`.
            .filter(|queue| bynk_project::environment::reserved_queue_prefix(queue).is_none())
            .cloned()
            .collect()
    }

    /// By the [`env_qualify`]d name `--prune` deletes (#2028).
    fn shown_orphan(queue: &String, environment: &str) -> String {
        env_qualify(environment, queue)
    }

    fn short_orphan(queue: &String, out: &mut String) {
        out.push_str(&format!("orphan queue {queue}\n"));
    }

    /// Environment-wide: no Worker's.
    fn orphan_worker(_queue: &String) -> &str {
        ""
    }

    fn prunable(_queue: &String) -> bool {
        true
    }

    /// The name `--prune` deletes, not the ledger key (#2028).
    fn prune_notice(queue: &String, environment: &str) -> Option<Notice> {
        Some(Notice::Styled(format!(
            "bynk: will delete queue `{}`",
            env_qualify(environment, queue)
        )))
    }

    /// With the project's own Workers the prune detaches first, when it read any (#4601).
    fn prune_notice_in(queue: &String, environment: &str, orphans: &Orphans) -> Option<Notice> {
        let detaching = orphans.queue_detaching.get(queue).filter(|d| !d.is_empty());
        let Some(detaching) = detaching else {
            return Self::prune_notice(queue, environment);
        };
        let named: Vec<String> = detaching.iter().map(|w| format!("`{w}`")).collect();
        Some(Notice::Styled(format!(
            "bynk: will delete queue `{}` (detaching {})",
            env_qualify(environment, queue),
            named.join(", ")
        )))
    }

    fn prune(
        cx: &StepCx<'_, '_, Queue>,
        queue: &String,
    ) -> Result<Option<Commit<QueueChange>>, DeployFailure> {
        let physical = env_qualify(cx.environment, queue);
        let own = own_workers(cx.lock, cx.environment);
        delete_queue(cx.tools.api, &physical, &own).map_err(|e| {
            DeployFailure::driver(format!(
                "could not delete the orphaned queue `{physical}`: {e}"
            ))
        })?;
        Ok(Some(Commit::recorded(
            QueueChange::Forget(queue.clone()),
            &format!("deleted the orphaned queue `{physical}`"),
        )))
    }

    /// One step for every queue the Worker names: each is made before any is recorded.
    fn steps<'r>(
        _cx: &PlanCx<'_>,
        declared: &'r Resources,
        _live: Self::Live<'_>,
    ) -> Vec<QueueStep<'r>> {
        if declared.all_queues().is_empty() {
            return Vec::new();
        }
        vec![QueueStep { declared }]
    }

    fn steps_of<'p, 'r>(steps: &'p WorkerSteps<'r>) -> &'p [QueueStep<'r>] {
        &steps.queues
    }

    fn steps_mut<'p, 'r>(steps: &'p mut WorkerSteps<'r>) -> &'p mut Vec<QueueStep<'r>> {
        &mut steps.queues
    }

    /// Reconciled against the account on every run, never against the ledger (ADR 0194 D2):
    /// each queue this run has not yet attempted is made if the account lacks it, and only then
    /// is any recorded, as Bynk's when this run made it and as reused otherwise (#2579). A queue
    /// only sent to is recorded only when this run made it (P2, #2578). The account-facing name
    /// is environment-qualified (slice 4, DECISION C); the ledger keys by the logical name.
    fn apply(
        cx: &StepCx<'_, '_, Queue>,
        step: &QueueStep<'_>,
    ) -> Result<Applied<Queue>, DeployFailure> {
        apply_queues(cx, step.declared)
    }
}

/// #3877: the first queue of `resources` whose environment-qualified name is longer than Cloudflare's 63
/// characters, as a message naming the Worker and the environment, or `None`.
pub(crate) fn queue_name_problem(
    resources: &BTreeMap<String, Resources>,
    environment: &str,
) -> Option<String> {
    for (worker, declared) in resources {
        if let Some(problem) = consumed_queue_collision(worker, declared, environment) {
            return Some(problem);
        }
        for queue in declared.all_queues() {
            let physical = env_qualify(environment, &queue);
            if physical.len() > 63 {
                return Some(format!(
                    "queue `{physical}` (`{queue}` of `{worker}`) cannot be created in environment `{environment}`: with `-{environment}` added the name is {} characters and Cloudflare takes 63 at most; shorten the queue's name",
                    physical.len()
                ));
            }
        }
    }
    None
}

/// #4661: a Worker that consumes queues `A` and `A-<environment>` cannot be deployed to
/// `environment`. A Worker is built once for every environment, so its queue entry routes a
/// batch by its exact declared name first: there `A`'s queue is named `A-<environment>`, which
/// is `B`'s declared name, and `A`'s messages would reach `B`'s consumer. The Worker's resources
/// span every context of a group, so a group's contexts are checked together.
fn consumed_queue_collision(
    worker: &str,
    declared: &Resources,
    environment: &str,
) -> Option<String> {
    if environment == "default" {
        return None;
    }
    let consumed: BTreeSet<&str> = declared.queues.iter().map(String::as_str).collect();
    consumed.iter().find_map(|queue| {
        let deployed = env_qualify(environment, queue);
        consumed.contains(deployed.as_str()).then(|| {
            format!(
                "`{worker}` consumes queues `{queue}` and `{deployed}`, which cannot be told apart in environment `{environment}`: there `{queue}` is deployed as `{deployed}`, the other queue's name, so its messages would reach the other consumer; rename one of the two queues, or deploy to another environment"
            )
        })
    })
}

/// #4056 Decision E: whether the run's queue steps call the account's REST API. Every queue a
/// Worker declares is looked up on each deploy, recorded or not, so any declared queue does; so
/// does a `--prune` with a queue orphan to delete.
pub(crate) fn queues_calls_the_account(
    cx: &ProjectCx<'_>,
    orphans: &[String],
    prune: bool,
) -> bool {
    // #3898 (3c): a subscriber's event queues are looked up and made the same way.
    cx.order.iter().any(|worker| {
        let r = &cx.resources[worker];
        !r.all_queues().is_empty() || !r.event_queues.is_empty()
    }) || (prune && !orphans.is_empty())
}

/// A Worker's queues' step (1D.2b): every queue it consumes or sends to, read from its
/// declarations, since whether each is made is the account's to say when the step is applied.
#[derive(Debug, Clone, Copy)]
pub(crate) struct QueueStep<'r> {
    pub(crate) declared: &'r Resources,
}

/// [`Queue`]'s step: every queue the run has not yet attempted made first, then each recorded,
/// each with its own write.
fn apply_queues(
    cx: &StepCx<'_, '_, Queue>,
    declared: &Resources,
) -> Result<Applied<Queue>, DeployFailure> {
    let fresh = std::cell::RefCell::new(BTreeSet::new());
    let attempted = cx.live.unwrap_or(&fresh);
    let mut created = BTreeSet::new();
    let mut adopted = BTreeSet::new();
    // Bound first, so the borrow of the run's attempts ends before any queue is made.
    let todo = unattempted_queues(declared, &mut attempted.borrow_mut());
    for queue in todo {
        match attempt_create(cx, &queue) {
            Ok(QueueAttempt::Created) => {
                created.insert(queue);
            }
            Ok(QueueAttempt::AdoptedAfterRefusal) => {
                adopted.insert(queue);
            }
            Ok(QueueAttempt::AlreadyThere) => {}
            // #3999: the queues this step made before the failure are on the account, so they
            // are recorded as Bynk's before the failure is returned, and `--prune` can delete them.
            // #4098: so is one this attempt made before the wait for it gave up.
            Err(AttemptFailed { made, failure }) => {
                if made {
                    created.insert(queue);
                }
                let made = created.iter().map(|queue| record(cx, queue, true));
                let applied = made.fold(Applied::nothing(), Applied::with);
                return Ok(noting_adopted(cx, applied, &adopted).stopping(failure));
            }
        }
    }
    // Recorded before the push, as KV is: what the ledger claims is only ever what it
    // watched succeed. A consumed queue another context already checked this run is
    // recorded here as well, so the order contexts deploy in changes nothing.
    let mut applied = Applied::nothing();
    for queue in queues_to_record(declared, &created) {
        let made = created.contains(&queue);
        applied = applied.with(record(cx, &queue, made));
    }
    Ok(noting_adopted(cx, applied, &adopted))
}

/// #4602: `applied`, saying of each queue adopted after a refused create that it was, as an R2
/// bucket's adoption is said.
fn noting_adopted(
    cx: &StepCx<'_, '_, Queue>,
    applied: Applied<Queue>,
    adopted: &BTreeSet<String>,
) -> Applied<Queue> {
    adopted.iter().fold(applied, |applied, queue| {
        let physical = env_qualify(cx.environment, queue);
        applied.noting(Notice::Plain(queue_adopted_note(&physical)))
    })
}

/// What [`attempt_create`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueAttempt {
    /// This call made the queue.
    Created,
    /// The account already listed it, so nothing was asked of it.
    AlreadyThere,
    /// #4602: the create was refused, and the account lists the queue now: this run adopted it.
    AdoptedAfterRefusal,
}

/// An attempt that failed: its failure, and whether the queue was made before it. #4098: a queue
/// this run created that the account then never listed is still Bynk's, so it is recorded.
struct AttemptFailed {
    made: bool,
    failure: DeployFailure,
}

/// Make `queue` unless the account has it. Whether this call made it (a race-loser that finds it
/// made in between did not, and says it adopted it).
fn attempt_create(cx: &StepCx<'_, '_, Queue>, queue: &str) -> Result<QueueAttempt, AttemptFailed> {
    let physical = env_qualify(cx.environment, queue);
    if queue_exists(cx.tools.api, &physical) {
        return Ok(QueueAttempt::AlreadyThere);
    }
    let made = create_queue(cx.tools.api, &physical).map_err(|e| AttemptFailed {
        made: false,
        failure: DeployFailure::driver(format!("could not create the queue `{physical}`: {e}")),
    })?;
    if made {
        // #4098: wrangler's own provisioning looks the queue up and creates it again when the
        // listing lags behind this create, and that second create is refused.
        let slept = wait_for_queue(
            cx.tools.api,
            &physical,
            cx.tools.visibility,
            &mut std::thread::sleep,
        )
        .map_err(|e| AttemptFailed {
            made: true,
            failure: DeployFailure::driver(e.replace("{rerun}", &deploy_command(cx.environment))),
        })?;
        if let Some(note) = crate::deploy::visible::shown(&format!("the queue `{physical}`"), slept)
        {
            bynk_driver::emsg!("{note}");
        }
    }
    Ok(if made {
        QueueAttempt::Created
    } else {
        QueueAttempt::AdoptedAfterRefusal
    })
}

/// #4098: wait until the account lists `physical`, which this run just created: how long was
/// slept first. The failure is a lookup's, or the lag message with `{rerun}` for the command to
/// run again.
pub(crate) fn wait_for_queue(
    api: &dyn CloudflareApi,
    physical: &str,
    pacing: crate::deploy::vectorize::Pacing,
    sleep: &mut dyn FnMut(std::time::Duration),
) -> Result<std::time::Duration, String> {
    let seen = crate::deploy::visible::wait_until(
        || api.queue_find(physical).map(|id| id.is_some()),
        pacing,
        sleep,
    )
    .map_err(|e| format!("created the queue `{physical}`, but could not look it up: {e}"))?;
    seen.ok_or_else(|| {
        crate::deploy::visible::lagging(&format!("the queue `{physical}`"), pacing, "{rerun}")
    })
}

/// Record `queue`, as Bynk's when this run `created` it and as reused otherwise: written when that
/// changes the ledger.
fn record(cx: &StepCx<'_, '_, Queue>, queue: &str, created: bool) -> Commit<QueueChange> {
    let physical = env_qualify(cx.environment, queue);
    Commit::recorded(
        QueueChange::Provisioned {
            queue: queue.to_string(),
            created,
        },
        &format!("provisioned the queue `{physical}`"),
    )
}

/// #4602: what the apply says of a queue whose create was refused and which the account lists now.
/// That is all the run knows: a concurrent deploy, another tool or a hand-made queue behind a lookup
/// that failed first all look the same, so the note does not name the cause.
fn queue_adopted_note(physical: &str) -> String {
    format!(
        "bynk: note: adopted the queue `{physical}` already on the account (the create was refused and the queue was then listed: it was made outside this run)"
    )
}

/// #2579: record one queue in `env`, as Bynk's own when this run `created` it and as merely
/// reused otherwise. Whether the ledger changed. Pure, so the decision that keeps `--prune` off
/// another Worker's queue is tested without spawning wrangler.
pub(crate) fn record_provisioned_queue(env: &mut Environment, queue: &str, created: bool) -> bool {
    if created {
        QueueTable::created(env, queue)
    } else {
        QueueTable::reused(env, queue)
    }
}

/// One queue a context consumes or sends to.
#[derive(Debug, Serialize)]
pub(crate) struct PlanQueue {
    /// `create` when this project has never made the queue, `reuse` when the
    /// ledger has it (or #3494 the account does), `create or reuse` for a queue
    /// only sent to when the account was not asked. Either way the provision step attempts the create and
    /// treats an existing queue as success, so `reuse` is a forecast — "expect
    /// nothing new" — not a promise to stay silent (ADR 0194 D2).
    pub(crate) action: &'static str,
    /// The queue's account name, [`env_qualify`]d as the provision step
    /// creates it (#2028).
    pub(crate) queue: String,
    /// #3786: `consume` when the Worker has a queue handler for it (a `[[queues.consumers]]`
    /// binding), `produce` when it only sends to it. A queue the Worker both consumes and sends
    /// to is `consume`: the entry is one per queue.
    pub(crate) role: &'static str,
}

/// #4683: the queues `worker` stops consuming with this push, by logical name: those its last
/// push recorded consuming that `declared` no longer consumes, in name order. `None` when the
/// ledger has no record of what it consumed (never pushed, or pushed before the record).
pub(crate) fn dropped_consumers(
    env: Option<&Environment>,
    worker: &str,
    declared: &Resources,
) -> Option<Vec<String>> {
    let consumed = env?.consumed_by(worker)?;
    Some(
        consumed
            .iter()
            .filter(|queue| !declared.queues.contains(queue))
            .cloned()
            .collect(),
    )
}

/// #4683: for a Worker the ledger has no `consumes` record of, the queues it may still be a
/// consumer of: every queue the environment records, made or reused, that `declared` no longer
/// consumes. The account answers which of them still lists the Worker.
pub(crate) fn maybe_dropped_consumers(env: &Environment, declared: &Resources) -> Vec<String> {
    env.queues
        .iter()
        .chain(&env.reused_queues)
        .filter(|queue| !declared.queues.contains(queue))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// #4683: before `worker` is pushed again, detach it from each queue it stops consuming, since
/// Cloudflare refuses a version without a queue handler while the queue still lists the Worker
/// as its consumer (`11001`). Only the consumer whose script is exactly this Worker's, as it was
/// last pushed in `environment`, is removed; any other consumer of the queue is left alone. The
/// queues are those its last push recorded consuming, or, for a Worker pushed before that record
/// existed, every queue the environment records that it no longer consumes, asked of the account
/// once (the push then writes the record). A queue or consumer already gone is the end state, so
/// a run that stops after the detach detaches nothing the next time. A Worker never pushed has
/// no consumer to detach.
pub(crate) fn detach_dropped_consumers(
    api: &dyn CloudflareApi,
    lock: &DeployLock,
    environment: &str,
    worker: &str,
    declared: &Resources,
) -> Result<(), DeployFailure> {
    let Some(env) = lock.environments.get(environment) else {
        return Ok(());
    };
    let Some(script) = env.worker_script(environment, worker) else {
        return Ok(());
    };
    let (queues, recorded) = match dropped_consumers(Some(env), worker, declared) {
        Some(queues) => (queues, true),
        None => (maybe_dropped_consumers(env, declared), false),
    };
    for queue in queues {
        let physical = env_qualify(environment, &queue);
        match api.queue_detach(&physical, &script) {
            Ok(true) => bynk_driver::emsg!(
                "bynk: note: detached the Worker `{script}` as a consumer of the queue `{physical}`, which it no longer consumes, before pushing it{}",
                if recorded {
                    ""
                } else {
                    " (the ledger had no record of what it consumed, so the account was asked)"
                }
            ),
            Ok(false) => {}
            Err(e) => {
                return Err(DeployFailure::driver(format!(
                    "could not detach the Worker `{script}` as a consumer of the queue `{physical}`, which it no longer consumes, so it was not pushed (Cloudflare refuses a version without the queue's handler while the queue lists the Worker): {e}. Run `{}` again to retry the detach, or detach it by hand (`wrangler queues consumer remove {physical} {script}`)",
                    deploy_command(environment)
                )));
            }
        }
    }
    Ok(())
}

/// #4683: one consumer a kept Worker's push detaches first, as the plan shows it.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct PlanConsumerDetach {
    /// The queue's account name, [`env_qualify`]d.
    pub(crate) queue: String,
    /// The Worker's script, as the queue lists it.
    pub(crate) worker: String,
}

/// #4601: the script of every Worker the ledger records for `environment`: the project's own,
/// the only queue consumers `--prune` detaches.
pub(crate) fn own_workers(lock: &DeployLock, environment: &str) -> BTreeSet<String> {
    lock.environments
        .get(environment)
        .map(|env| env.worker_scripts(environment))
        .unwrap_or_default()
}

/// #4601 (the ruling for this area with #4097): read each orphaned queue's consumers before
/// `--prune` asks. A queue only the project's own Workers consume is pruned, its Workers named
/// in the confirmation and detached first. A queue a foreign Worker or an HTTP pull consumer
/// reads (or whose consumers cannot be read) is refused: dropped from what is pruned, with why,
/// so nothing is deleted for it and it stays reported. The other orphans are untouched.
pub(crate) fn vet_orphan_queues(
    api: &dyn CloudflareApi,
    lock: &DeployLock,
    environment: &str,
    orphans: &Orphans,
) -> (Orphans, Vec<String>) {
    let own = own_workers(lock, environment);
    let mut vetted = orphans.clone();
    let mut refused = Vec::new();
    let mut detaching_of = BTreeMap::new();
    vetted.queues.retain(|queue| {
        let physical = env_qualify(environment, queue);
        match consumers_to_detach(api, &own, &physical) {
            Ok(None) => true,
            Ok(Some(detaching)) => {
                detaching_of.insert(queue.clone(), detaching);
                true
            }
            Err(why) => {
                refused.push(why);
                false
            }
        }
    });
    vetted.queue_detaching = detaching_of;
    (vetted, refused)
}

/// #4680: the queue a backlog verdict is for, and the words it is told in.
pub(crate) struct BacklogOf<'a> {
    /// `queue` or `event queue`.
    pub(crate) noun: &'a str,
    /// The deployed name.
    pub(crate) name: &'a str,
    /// What a delete loses: `messages` or `events`.
    pub(crate) undone: &'a str,
    /// The command that deletes it regardless.
    pub(crate) command: &'a str,
}

/// #4680: whether an orphaned queue may be pruned given its backlog over the last
/// [`BACKLOG_WINDOW_MINUTES`] minutes. Cloudflare deletes a queue's messages without warning
/// (live check L6.4), so a queue with any backlog is refused, as is one whose backlog cannot be
/// read (fail closed), unless `allow` (`--prune-backlog`). `refused` and `notes` gain why.
pub(crate) fn backlog_verdict(
    api: &dyn CloudflareApi,
    of: &BacklogOf<'_>,
    allow: bool,
    refused: &mut Vec<String>,
    notes: &mut Vec<String>,
) -> bool {
    let BacklogOf {
        noun,
        name,
        undone,
        command,
    } = *of;
    let window = BACKLOG_WINDOW_MINUTES;
    match api.queue_backlog(name) {
        Ok(Some(backlog)) if backlog.any() => {
            let seen = format!(
                "the {noun} `{name}` held a backlog of {} in the last {window} minutes (approximate)",
                backlog.shown()
            );
            if allow {
                notes.push(format!("{seen}; deleting it anyway (`--prune-backlog`)"));
                true
            } else {
                refused.push(format!(
                    "{seen}, and deleting it loses those {undone} for good: wait for it to drain, or run `{command}` to delete it"
                ));
                false
            }
        }
        Ok(None) => {
            notes.push(format!("the {noun} `{name}` is no longer on the account"));
            true
        }
        Ok(Some(_)) => {
            notes.push(format!(
                "the {noun} `{name}` had no backlog in the last {window} minutes (approximate)"
            ));
            true
        }
        Err(e) if allow => {
            notes.push(format!(
                "the backlog of the {noun} `{name}` could not be read ({e}); deleting it anyway (`--prune-backlog`)"
            ));
            true
        }
        Err(e) => {
            // The permission is named only when the answer looks like a refusal of the token: a
            // transport error or a 5xx is no reason to change a token that is fine.
            let text = e.to_string();
            let lower = text.to_ascii_lowercase();
            let hint = if e.is_denied()
                || [
                    "authoriz",
                    "authoris",
                    "permission",
                    "forbidden",
                    "unauthenticated",
                ]
                .iter()
                .any(|word| lower.contains(word))
            {
                format!(
                    "; reading it needs an API token with \"{}\"",
                    Purpose::Analytics.permission()
                )
            } else {
                String::new()
            };
            refused.push(format!(
                "the backlog of the {noun} `{name}` could not be read ({e}), so whether it holds {undone} is not known and it was not deleted{hint}; run `{command}` to delete it regardless"
            ));
            false
        }
    }
}

/// #4680: `orphans` without the user queues that may hold messages, as
/// [`super::event_queue::vet_event_queue_backlog`] does for event queues.
pub(crate) fn vet_orphan_queue_backlog(
    api: &dyn CloudflareApi,
    environment: &str,
    orphans: &Orphans,
    allow: bool,
) -> (Orphans, Vec<String>, Vec<String>) {
    let mut vetted = orphans.clone();
    let (mut refused, mut notes) = (Vec::new(), Vec::new());
    vetted.queues.retain(|queue| {
        let name = env_qualify(environment, queue);
        backlog_verdict(
            api,
            &BacklogOf {
                noun: "queue",
                name: &name,
                undone: "messages",
                command: "bynk deploy --prune --prune-backlog",
            },
            allow,
            &mut refused,
            &mut notes,
        )
    });
    (vetted, refused, notes)
}

/// #4601: whether `physical` may be pruned. `Ok(None)` when it has no consumers, `Ok(Some(..))`
/// with the scripts of the project's own Workers that consume it (detached first), and why not
/// when a foreign Worker or an HTTP pull consumer reads it or its consumers cannot be read.
pub(crate) fn consumers_to_detach<T: FromIterator<String>>(
    api: &dyn CloudflareApi,
    own: &BTreeSet<String>,
    physical: &str,
) -> Result<Option<T>, String> {
    match api.queue_consumers(physical) {
        Ok(None) => Ok(None),
        Ok(Some(consumers)) => {
            let foreign: Vec<_> = consumers.iter().filter(|c| !c.is_own(own)).collect();
            if foreign.is_empty() {
                Ok(Some(
                    consumers.iter().filter_map(|c| c.script.clone()).collect(),
                ))
            } else {
                Err(crate::cloudflare::rest::queues::foreign_consumers(
                    physical, &foreign,
                ))
            }
        }
        Err(e) => Err(format!(
            "the consumers of the queue `{physical}` could not be read, so nothing was \
             deleted for it: {e}"
        )),
    }
}

#[cfg(test)]
mod tests {
    // ---- 1D.1d (#3929): the `Queue` impl ----

    use super::*;
    use crate::cloudflare::Op;
    use crate::cloudflare::fake::Recording;
    use crate::deploy::config::tests::project;

    /// #4680: an orphaned user queue is read for a backlog before `--prune` deletes it: one with
    /// any is refused, an idle one is kept for the prune, and `--prune-backlog` deletes both.
    #[test]
    fn an_orphaned_queue_with_a_backlog_is_refused_unless_prune_backlog() {
        let reply = |op: &Op<'_>| {
            if let Op::QueueBacklog { name } = op
                && *name == "busy-staging"
            {
                Ok::<_, CloudflareError>("2 14".to_string())
            } else if let Op::QueueBacklog { .. } = op {
                Ok(String::new())
            } else {
                panic!("vetting reads only backlogs, not {op:?}")
            }
        };
        let orphans = Orphans {
            queues: vec!["busy".to_string(), "idle".to_string()],
            ..Orphans::default()
        };
        let (vetted, refused, notes) =
            vet_orphan_queue_backlog(&Recording::new(reply), "staging", &orphans, false);
        assert_eq!(vetted.queues, ["idle"]);
        assert_eq!(refused.len(), 1);
        assert!(refused[0].contains("`busy-staging`"), "{}", refused[0]);
        assert!(
            refused[0].contains("~2 messages, 14 bytes"),
            "{}",
            refused[0]
        );
        assert!(refused[0].contains("approximate"), "{}", refused[0]);
        assert!(
            refused[0].contains("bynk deploy --prune --prune-backlog"),
            "{}",
            refused[0]
        );
        assert!(notes.iter().any(|n| n.contains("no backlog")), "{notes:?}");
        let (vetted, refused, notes) =
            vet_orphan_queue_backlog(&Recording::new(reply), "staging", &orphans, true);
        assert_eq!(vetted.queues, ["busy", "idle"]);
        assert!(refused.is_empty());
        assert!(
            notes.iter().any(|n| n.contains("deleting it anyway")),
            "{notes:?}"
        );
    }

    /// #4680: a user queue whose backlog cannot be read fails closed, naming the permission.
    #[test]
    fn an_orphaned_queue_whose_backlog_cannot_be_read_is_refused() {
        let api = Recording::new(|op: &Op<'_>| {
            if let Op::QueueBacklog { .. } = op {
                Err(crate::cloudflare::RestError::answered(
                    "POST",
                    "/graphql",
                    200,
                    r#"[{"message":"not authorized"}]"#,
                ))
            } else {
                panic!("vetting reads only backlogs, not {op:?}")
            }
        });
        let orphans = Orphans {
            queues: vec!["jobs".to_string()],
            ..Orphans::default()
        };
        let (vetted, refused, _) = vet_orphan_queue_backlog(&api, "default", &orphans, false);
        assert!(vetted.queues.is_empty(), "kept, not deleted");
        assert!(
            refused[0].contains("Account Analytics: Read"),
            "{}",
            refused[0]
        );
        assert!(refused[0].contains("is not known"), "{}", refused[0]);
        let (vetted, refused, notes) = vet_orphan_queue_backlog(&api, "default", &orphans, true);
        assert_eq!(vetted.queues, ["jobs"]);
        assert!(refused.is_empty());
        assert!(notes[0].contains("could not be read"), "{notes:?}");
    }

    /// bynk-bot's review of #4691: the token's permission is named only for an answer that looks
    /// like a refusal of it, and a queue gone from the account is not "had no backlog".
    #[test]
    fn the_permission_is_named_only_for_a_refusal_and_a_vanished_queue_says_so() {
        let orphans = Orphans {
            queues: vec!["jobs".to_string()],
            ..Orphans::default()
        };
        let api = Recording::new(|op: &Op<'_>| {
            if let Op::QueueBacklog { .. } = op {
                Err(crate::cloudflare::RestError::answered(
                    "POST",
                    "/graphql",
                    503,
                    r#"[{"message":"upstream unavailable"}]"#,
                ))
            } else {
                panic!("vetting reads only backlogs, not {op:?}")
            }
        });
        let (_, refused, _) = vet_orphan_queue_backlog(&api, "default", &orphans, false);
        assert!(refused[0].contains("could not be read"), "{}", refused[0]);
        assert!(
            !refused[0].contains("Account Analytics"),
            "a 503 is no reason to change the token: {}",
            refused[0]
        );
        let gone = Recording::new(|op: &Op<'_>| {
            if let Op::QueueBacklog { .. } = op {
                Ok::<_, CloudflareError>("absent".to_string())
            } else {
                panic!("vetting reads only backlogs, not {op:?}")
            }
        });
        let (vetted, refused, notes) = vet_orphan_queue_backlog(&gone, "default", &orphans, false);
        assert_eq!(vetted.queues, ["jobs"]);
        assert!(refused.is_empty());
        assert!(notes[0].contains("no longer on the account"), "{notes:?}");
    }

    // ---- #4683: a kept Worker lets go of a queue it no longer consumes ----

    /// A ledger where `shop` was pushed in `environment` as the script `acme-shop`, consuming
    /// `consumes` (or with no record of it, `None`), with `queues` and `reused` recorded.
    fn kept(
        environment: &str,
        consumes: Option<&[&str]>,
        queues: &[&str],
        reused: &[&str],
    ) -> DeployLock {
        let mut lock = DeployLock::default();
        lock.record_deployed(environment, "shop", None);
        lock.record_script(environment, "shop", "acme-shop");
        let env = lock.environments.get_mut(environment).unwrap();
        if let Some(consumes) = consumes {
            env.record_consumes("shop", consumes.iter().map(|q| q.to_string()).collect());
        }
        env.queues = queues.iter().map(|q| q.to_string()).collect();
        env.reused_queues = reused.iter().map(|q| q.to_string()).collect();
        lock
    }

    /// The queues `shop`'s last push recorded and its source no longer consumes are detached, by
    /// the script it was pushed as (a group's `name`, with the environment's suffix), and only
    /// those: a queue it still consumes is not asked about.
    #[test]
    fn a_kept_worker_is_detached_from_the_queues_it_stops_consuming() {
        let lock = kept("staging", Some(&["jobs", "mail"]), &["jobs", "mail"], &[]);
        let api = Recording::new(|_: &Op<'_>| Ok::<_, CloudflareError>("detached".to_string()));
        let declared = Resources::default().consumes(&["mail"]);
        detach_dropped_consumers(&api, &lock, "staging", "shop", &declared).unwrap();
        assert_eq!(
            api.calls(),
            ["queues consumer detach jobs-staging acme-shop-staging"]
        );
        // The plan's line for it, from the ledger alone.
        assert_eq!(
            dropped_consumers(lock.environments.get("staging"), "shop", &declared),
            Some(vec!["jobs".to_string()])
        );
        // Nothing dropped: nothing asked.
        let api = Recording::new(|_: &Op<'_>| Ok::<_, CloudflareError>("detached".to_string()));
        let both = Resources::default().consumes(&["jobs", "mail"]);
        detach_dropped_consumers(&api, &lock, "staging", "shop", &both).unwrap();
        assert!(api.calls().is_empty(), "{:?}", api.calls());
    }

    /// A Worker pushed before the record existed is checked against the account once: every
    /// queue the environment records, made or reused, that it no longer consumes. A Worker never
    /// pushed has no consumer to detach and nothing is asked.
    #[test]
    fn a_worker_with_no_record_is_checked_against_the_account_and_one_never_pushed_is_not() {
        let lock = kept("default", None, &["feed", "jobs", "mail"], &["shared"]);
        let api = Recording::new(|op: &Op<'_>| {
            Ok::<_, CloudflareError>(
                if let Op::QueueDetach { name: "jobs", .. } = op {
                    "detached"
                } else {
                    ""
                }
                .to_string(),
            )
        });
        let declared = Resources::default().consumes(&["mail"]);
        assert_eq!(
            dropped_consumers(lock.environments.get("default"), "shop", &declared),
            None,
            "no record: the plan cannot tell"
        );
        detach_dropped_consumers(&api, &lock, "default", "shop", &declared).unwrap();
        assert_eq!(
            api.calls(),
            [
                "queues consumer detach feed acme-shop",
                "queues consumer detach jobs acme-shop",
                "queues consumer detach shared acme-shop",
            ]
        );

        let api = Recording::new(|_: &Op<'_>| Ok::<_, CloudflareError>("detached".to_string()));
        detach_dropped_consumers(&api, &lock, "default", "never-pushed", &declared).unwrap();
        detach_dropped_consumers(&api, &DeployLock::default(), "default", "shop", &declared)
            .unwrap();
        assert!(api.calls().is_empty(), "{:?}", api.calls());
    }

    /// A detach that fails stops the Worker's push, and says which Worker, which queue and why.
    #[test]
    fn a_detach_that_fails_stops_the_push_and_says_why() {
        let lock = kept("default", Some(&["jobs"]), &["jobs"], &[]);
        let api = Recording::new(|_: &Op<'_>| {
            Err(crate::cloudflare::CloudflareError::Other(
                "Cloudflare answered 403".to_string(),
            ))
        });
        let failed =
            detach_dropped_consumers(&api, &lock, "default", "shop", &Resources::default())
                .unwrap_err();
        assert_eq!(
            failed.message,
            "could not detach the Worker `acme-shop` as a consumer of the queue `jobs`, which it no longer consumes, so it was not pushed (Cloudflare refuses a version without the queue's handler while the queue lists the Worker): Cloudflare answered 403. Run `bynk deploy` again to retry the detach, or detach it by hand (`wrangler queues consumer remove jobs acme-shop`)"
        );
    }

    /// Over the real REST client: the queue is found by name, its consumers listed, and only the
    /// consumer whose script is exactly this Worker's is deleted. Another Worker's, one whose name
    /// only starts with it, and an HTTP pull consumer are left as they are.
    #[test]
    fn over_rest_only_the_workers_own_consumer_is_deleted() {
        use crate::cloudflare::rest::tests::answering_in_turn;
        let (base, seen) = answering_in_turn(&[
            (
                200,
                r#"{"success":true,"result":[{"queue_id":"4e5f6a7b","queue_name":"jobs"}],"result_info":{"page":1,"per_page":100,"total_pages":1}}"#,
            ),
            (
                200,
                r#"{"success":true,"result":[{"consumer_id":"1a1a1a","script":"acme-shop-old","type":"worker"},{"consumer_id":"2b2b2b","script":"other","type":"worker"},{"consumer_id":"3c3c3c","type":"http_pull"},{"consumer_id":"9f8e7d","script":"acme-shop","type":"worker"}]}"#,
            ),
            (200, r#"{"success":true,"result":null}"#),
        ]);
        let root = std::env::temp_dir();
        let api = crate::cloudflare::Account::with_rest(
            crate::cloudflare::Wrangler::scripted("echo \"wrangler ran: $*\" >&2; exit 1", &root),
            crate::cloudflare::rest::tests::rest(base),
        );
        let lock = kept("default", Some(&["jobs"]), &["jobs"], &[]);
        detach_dropped_consumers(&api, &lock, "default", "shop", &Resources::default()).unwrap();
        assert_eq!(
            seen.join().unwrap(),
            [
                "GET /accounts/acct/queues?per_page=100&page=1",
                "GET /accounts/acct/queues/4e5f6a7b/consumers",
                "DELETE /accounts/acct/queues/4e5f6a7b/consumers/9f8e7d",
            ]
        );
    }

    /// #4661: queues `jobs` and `jobs-staging` in one Worker (one context, or two contexts of a
    /// group) are refused under `--env staging`, and deploy anywhere else.
    #[test]
    fn a_worker_consuming_a_and_a_dash_environment_is_refused_there() {
        for worker in ["jobs-runner", "group-of-two"] {
            let resources = project(vec![(
                worker,
                Resources::default().consumes(&["jobs", "jobs-staging"]),
            )]);
            let problem = queue_name_problem(&resources, "staging").expect("refused");
            assert!(problem.contains("`jobs` and `jobs-staging`"), "{problem}");
            assert!(problem.contains("environment `staging`"), "{problem}");
            assert_eq!(queue_name_problem(&resources, "default"), None);
            assert_eq!(queue_name_problem(&resources, "production"), None);
        }
        // Across Workers the names do not meet: each Worker routes only its own queues.
        let apart = project(vec![
            ("a", Resources::default().consumes(&["jobs"])),
            ("b", Resources::default().consumes(&["jobs-staging"])),
        ]);
        assert_eq!(queue_name_problem(&apart, "staging"), None);
    }

    /// #4602: a create refused because the name was taken in the meantime, with the queue listed
    /// now, is adopted, and the run says so; a queue made cleanly or already listed says nothing.
    #[test]
    fn a_queue_adopted_after_a_refused_create_says_so() {
        use crate::cloudflare::Op;
        use crate::cloudflare::fake::Recording;
        use std::cell::Cell;
        let run = |taken_in_race: bool, listed_first: bool| {
            let lookups = Cell::new(0);
            let api = Recording::new(move |op: &Op<'_>| {
                if let Op::QueueInfo { .. } = op {
                    lookups.set(lookups.get() + 1);
                    // The first lookup is the "is it there" check; a later one follows a refusal,
                    // or is #4098's wait for a queue made cleanly, and either way finds it.
                    let there = listed_first || lookups.get() > 1;
                    Ok::<_, CloudflareError>(if there { "" } else { "absent" }.to_string())
                } else if let Op::QueueCreate { .. } = op
                    && taken_in_race
                {
                    Err(crate::cloudflare::RestError::answered(
                        "POST",
                        "/queues",
                        409,
                        r#"[{"code":11009,"message":"stand-in"}]"#,
                    )
                    .into())
                } else {
                    Ok(String::new())
                }
            });
            let tools = Tools {
                api: &api,
                project_root: std::path::Path::new("/nonexistent"),
                // A queue made cleanly is listed at the wait's first look, so none is needed.
                visibility: crate::deploy::visible::NO_WAIT,
            };
            let resources = project(vec![("shop", Resources::default().consumes(&["jobs"]))]);
            let lock = DeployLock::default();
            let step = QueueStep {
                declared: &resources["shop"],
            };
            let done = Queue::apply(
                &StepCx {
                    environment: "default",
                    worker: "shop",
                    project: &resources,
                    lock: &lock,
                    live: None,
                    tools,
                },
                &step,
            )
            .expect("the queue is provisioned");
            assert!(done.stopped.is_none(), "{:?}", done.stopped);
            (done.notes, api.calls())
        };
        let (notes, calls) = run(true, false);
        assert_eq!(
            notes,
            [Notice::Plain(
                "bynk: note: adopted the queue `jobs` already on the account (the create was refused and the queue was then listed: it was made outside this run)"
                    .to_string()
            )],
            "{calls:?}"
        );
        assert_eq!(
            calls,
            ["queues info jobs", "queues create jobs", "queues info jobs"]
        );
        // Made cleanly: nothing to add to the plan line. Already listed: nothing was asked.
        assert!(run(false, false).0.is_empty());
        assert!(run(false, true).0.is_empty());
    }

    /// #4602: the deploy says a note once its step's commits are written, never before: a ledger
    /// write that fails ends the step with that failure and says nothing.
    #[test]
    fn a_note_is_said_after_the_commits_are_written_and_not_when_the_write_fails() {
        use crate::cloudflare::Op;
        use crate::cloudflare::fake::Recording;
        use crate::deploy::kind::PRINTED;
        let declared = Resources::default().consumes(&["jobs"]);
        let run = |lock_path: &Path| {
            let lookups = std::cell::Cell::new(0);
            let api = Recording::new(move |op: &Op<'_>| {
                if let Op::QueueInfo { .. } = op {
                    lookups.set(lookups.get() + 1);
                    Ok::<_, CloudflareError>(if lookups.get() > 1 { "" } else { "absent" }.into())
                } else if let Op::QueueCreate { .. } = op {
                    Err(crate::cloudflare::RestError::answered(
                        "POST",
                        "/queues",
                        409,
                        r#"[{"code":11009,"message":"stand-in"}]"#,
                    )
                    .into())
                } else {
                    Ok(String::new())
                }
            });
            let project = BTreeMap::new();
            let site = Site {
                tools: Tools {
                    api: &api,
                    project_root: Path::new("/nonexistent"),
                    visibility: crate::deploy::visible::VISIBILITY_PACING,
                },
                environment: "default",
                worker: "shop",
                project: &project,
            };
            let mut lock = DeployLock::default();
            PRINTED.with(|printed| printed.borrow_mut().clear());
            let outcome = provision_kind::<Queue>(
                site,
                &declared,
                &mut LedgerWriter::new(&mut lock, lock_path),
                Lives::default(),
            );
            (
                outcome.is_ok(),
                PRINTED.with(|printed| printed.borrow().clone()),
            )
        };
        let dir = std::env::temp_dir().join(format!("bynk-queue-note-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (ok, said) = run(&dir.join(LOCK_FILE));
        assert!(ok);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("adopted the queue `jobs`"), "{said:?}");
        // The ledger cannot be written (its directory is gone): the step fails, and no note.
        let (ok, said) = run(&dir.join("missing").join(LOCK_FILE));
        assert!(!ok);
        assert!(said.is_empty(), "{said:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_queue_bynk_made_is_its_own_and_one_it_found_is_reused_until_made() {
        let mut env = Environment::default();
        assert!(QueueTable::reused(&mut env, "theirs"));
        assert!(!QueueTable::reused(&mut env, "theirs"), "already held");
        assert!(
            QueueTable::created(&mut env, "theirs"),
            "made since: Bynk's now"
        );
        assert!(!env.reused_queues.contains("theirs"));
        assert!(!QueueTable::created(&mut env, "theirs"));
        assert_eq!(
            QueueTable::get(&env, "any-worker", "theirs").map(String::as_str),
            Some("theirs")
        );
        QueueTable::remove(&mut env, "", "theirs");
        assert_eq!(env, Environment::default());
    }

    #[test]
    fn a_plan_line_reuses_creates_or_forecasts_by_whether_the_queue_is_consumed() {
        let mut lock = DeployLock::default();
        QueueTable::created(
            lock.environments.entry("staging".to_string()).or_default(),
            "jobs",
        );
        let declared = Resources::default()
            .consumes(&["intake", "jobs"])
            .produces(&["outbound"]);
        let cx = PlanCx {
            ledger: LedgerView::of(&lock, "staging"),
            worker: "shop",
        };
        let lines: Vec<_> = Queue::declared(&declared)
            .into_iter()
            .map(|decl| Queue::plan_line(&cx, decl, None))
            .collect();
        let mut out = String::new();
        for line in &lines {
            Queue::short_line(line, &mut out);
        }
        assert_eq!(
            out,
            "queue create intake-staging\nqueue reuse jobs-staging\nqueue create or reuse outbound-staging\n"
        );
        assert_eq!(Queue::listing(&lines[1]), None);
        assert_eq!(Queue::listing(&lines[2]), Some((KindId::Queue, None)));
    }

    #[test]
    fn an_orphan_is_a_queue_no_worker_names_unless_only_reused() {
        let mut env = Environment::default();
        QueueTable::created(&mut env, "intake");
        QueueTable::created(&mut env, "old");
        QueueTable::reused(&mut env, "shared");
        let resources = project(vec![
            ("shop", Resources::default().consumes(&["intake"])),
            ("cart", Resources::default().produces(&["intake"])),
        ]);
        let orphans = Queue::orphans(&OrphanCx {
            env: &env,
            resources: &resources,
        });
        assert_eq!(orphans, vec!["old".to_string()]);
        assert_eq!(Queue::shown_orphan(&orphans[0], "staging"), "old-staging");
        assert!(Queue::prunable(&orphans[0]));
        assert_eq!(
            Queue::prune_notice(&orphans[0], "staging"),
            Some(Notice::Styled(
                "bynk: will delete queue `old-staging`".to_string()
            ))
        );
    }

    /// A Worker's queue step records a consumed queue another Worker already checked this run as
    /// reused, and a queue only sent to that this run did not make not at all. Each queue counts
    /// as attempted already this run, so nothing asks wrangler.
    #[test]
    fn a_workers_queue_step_records_a_consumed_queue_and_not_an_unmade_produced_one() {
        let declared = Resources::default()
            .consumes(&["jobs"])
            .produces(&["outbound"]);
        let provenance = Provenance::Path("/nonexistent/wrangler".into());
        let project = BTreeMap::new();
        let dir = std::env::temp_dir().join(format!("bynk-queue-one-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(LOCK_FILE);
        let attempted =
            std::cell::RefCell::new(BTreeSet::from(["jobs".to_string(), "outbound".to_string()]));
        let site = Site {
            tools: Tools {
                api: &crate::cloudflare::Account::new(Wrangler::new(
                    &provenance,
                    Path::new("/nonexistent"),
                )),
                project_root: Path::new("/nonexistent"),
                visibility: crate::deploy::visible::VISIBILITY_PACING,
            },
            environment: "default",
            worker: "shop",
            project: &project,
        };
        let lives = Lives {
            queues: Some(&attempted),
            ..Lives::default()
        };
        let mut lock = DeployLock::default();
        provision_kind::<Queue>(
            site,
            &declared,
            &mut LedgerWriter::new(&mut lock, &path),
            lives,
        )
        .unwrap();
        let env = &lock.environments["default"];
        // Consumed and found: reused. Only sent to and not made by this run: not recorded.
        assert!(env.reused_queues.contains("jobs"));
        assert!(!env.queues.contains("outbound") && !env.reused_queues.contains("outbound"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #4056 Decision E (#4582 review): every deploy of a declared queue calls the account,
    /// recorded or not and consumed or only sent to; a queue orphan does only under `--prune`;
    /// a project with neither asks nothing.
    #[test]
    fn the_account_is_called_for_every_declared_queue_and_a_pruned_orphan() {
        let mut lock = DeployLock::default();
        QueueTable::created(
            lock.environments.entry("default".into()).or_default(),
            "jobs",
        );
        let resources = project(vec![
            ("shop", Resources::default().consumes(&["jobs"])),
            ("cart", Resources::default().produces(&["events"])),
            ("plain", Resources::default()),
        ]);
        let calls = |workers: &[&str], orphans: &[&str], prune: bool| {
            let order: Vec<String> = workers.iter().map(|w| w.to_string()).collect();
            let orphans: Vec<String> = orphans.iter().map(|o| o.to_string()).collect();
            queues_calls_the_account(
                &ProjectCx {
                    ledger: LedgerView::of(&lock, "default"),
                    resources: &resources,
                    order: &order,
                },
                &orphans,
                prune,
            )
        };
        assert!(
            calls(&["shop"], &[], false),
            "a recorded queue is still checked"
        );
        assert!(calls(&["cart"], &[], false), "so is a queue only sent to");
        assert!(
            calls(&["plain"], &["old-jobs"], true),
            "a queue orphan under --prune"
        );
        assert!(
            !calls(&["plain"], &["old-jobs"], false),
            "only under --prune"
        );
        assert!(
            !calls(&["plain"], &[], true),
            "no queue and no orphan: nothing asked"
        );
    }

    // ---- #4601: an orphaned queue's consumers, read before `--prune` asks ----

    /// A ledger whose `environment` records the Worker `shop-jobs` (the project's own).
    fn with_own_worker(environment: &str) -> DeployLock {
        let mut lock = DeployLock::default();
        lock.record_deployed(environment, "shop-jobs", None);
        lock
    }

    /// The fake account: each orphan's consumers, as [`Recording`]'s `queue_consumers` reads them.
    fn consumers_by_queue(by_queue: &'static [(&'static str, &'static str)]) -> Recording {
        Recording::new(move |op: &Op<'_>| {
            if let Op::QueueConsumers { name } = op {
                Ok::<_, CloudflareError>(
                    by_queue
                        .iter()
                        .find(|(q, _)| q == name)
                        .map_or("absent", |(_, c)| c)
                        .to_string(),
                )
            } else {
                panic!("vetting only reads consumers, not {op:?}")
            }
        })
    }

    fn queues(names: &[&str]) -> Orphans {
        Orphans {
            queues: names.iter().map(|n| n.to_string()).collect(),
            ..Orphans::default()
        }
    }

    /// The ruling (#4097, #4601 review): a queue a foreign Worker or an HTTP pull consumer reads
    /// is refused, naming each with the command that detaches it; a queue only the project's own
    /// Workers consume is kept, its Workers named; one with no consumers, or already gone, is kept
    /// as it was. Vetting only reads: nothing is deleted here.
    #[test]
    fn a_foreign_or_pull_consumer_refuses_its_queue_and_the_others_are_kept() {
        let api = consumers_by_queue(&[
            ("clean", ""),
            ("theirs", "c1=billing"),
            ("pulled", "c2=pull"),
            ("ours", "c3=shop-jobs"),
            ("mixed", "c3=shop-jobs c4=billing"),
        ]);
        let lock = with_own_worker("default");
        let orphans = queues(&["clean", "theirs", "pulled", "ours", "mixed", "gone"]);
        let (vetted, refused) = vet_orphan_queues(&api, &lock, "default", &orphans);
        assert_eq!(vetted.queues, ["clean", "ours", "gone"]);
        assert_eq!(
            vetted.queue_detaching,
            BTreeMap::from([
                ("clean".to_string(), vec![]),
                ("ours".to_string(), vec!["shop-jobs".to_string()]),
            ])
        );
        assert_eq!(
            refused,
            [
                "the queue `theirs` is consumed by the Worker `billing` (not one of this \
                 project's Workers), so nothing was deleted for it: detach it by hand (`wrangler \
                 queues consumer remove theirs billing`) or keep the queue",
                "the queue `pulled` is consumed by the HTTP pull consumer `c2`, so nothing was \
                 deleted for it: detach it by hand (`wrangler queues consumer http remove \
                 pulled`) or keep the queue",
                "the queue `mixed` is consumed by the Worker `billing` (not one of this \
                 project's Workers), so nothing was deleted for it: detach it by hand (`wrangler \
                 queues consumer remove mixed billing`) or keep the queue",
            ]
        );
        let (notices, count) = prune_notices(&vetted, "default");
        assert_eq!(count, 3);
        assert!(notices.contains(&Notice::Styled(
            "bynk: will delete queue `ours` (detaching `shop-jobs`)".to_string()
        )));
        assert!(notices.contains(&Notice::Styled(
            "bynk: will delete queue `clean`".to_string()
        )));
    }

    /// In a named environment the queue and the project's Workers are both the qualified names
    /// the account holds: `shop-jobs-staging` is the project's own there, `shop-jobs` is not.
    #[test]
    fn a_named_environment_vets_the_qualified_queue_against_its_own_qualified_workers() {
        let api = consumers_by_queue(&[
            ("ours-staging", "c1=shop-jobs-staging"),
            ("theirs-staging", "c2=shop-jobs"),
        ]);
        let lock = with_own_worker("staging");
        let (vetted, refused) =
            vet_orphan_queues(&api, &lock, "staging", &queues(&["ours", "theirs"]));
        assert_eq!(vetted.queues, ["ours"]);
        assert_eq!(refused.len(), 1);
        assert!(
            refused[0].starts_with(
                "the queue `theirs-staging` is consumed by the Worker `shop-jobs` (not one of"
            ),
            "{}",
            refused[0]
        );
        assert_eq!(
            Queue::prune_notice_in(&"ours".to_string(), "staging", &vetted),
            Some(Notice::Styled(
                "bynk: will delete queue `ours-staging` (detaching `shop-jobs-staging`)"
                    .to_string()
            ))
        );
    }

    /// Consumers that cannot be read are not taken as none: the queue is refused, in
    /// Cloudflare's words.
    #[test]
    fn consumers_that_cannot_be_read_refuse_the_queue() {
        let api = Recording::new(|_: &Op<'_>| {
            Err::<String, _>(CloudflareError::Other("Cloudflare answered 500".into()))
        });
        let (vetted, refused) =
            vet_orphan_queues(&api, &DeployLock::default(), "default", &queues(&["jobs"]));
        assert!(vetted.queues.is_empty());
        assert_eq!(
            refused,
            [
                "the consumers of the queue `jobs` could not be read, so nothing was deleted for it: \
              Cloudflare answered 500"
            ]
        );
    }

    /// #3999: a queue create that fails after an earlier one succeeded leaves that earlier queue
    /// recorded as Bynk's, so `--prune` can delete it, and the failure still stops the deploy.
    #[test]
    fn the_queues_made_before_a_failed_create_are_recorded_as_created() {
        use crate::cloudflare::{CloudflareError, Op, fake::Recording};
        let declared = Resources::default().consumes(&["a-jobs", "b-jobs", "c-jobs"]);
        // The account lists what it was made to create (#4098 waits for that).
        let made = std::cell::RefCell::new(BTreeSet::<String>::new());
        let api = Recording::new(move |op: &Op<'_>| {
            if let Op::QueueInfo { name } = op
                && made.borrow().contains(*name)
            {
                Ok(String::new())
            } else if let Op::QueueInfo { .. } = op {
                Ok("absent".to_string())
            } else if let Op::QueueCreate { name: "b-jobs" } = op {
                Err(CloudflareError::from(
                    crate::cloudflare::rest::RestError::answered("POST", "/queues", 500, "[]"),
                ))
            } else if let Op::QueueCreate { name } = op {
                made.borrow_mut().insert(name.to_string());
                Ok(String::new())
            } else {
                Ok(String::new())
            }
        });
        let project = BTreeMap::new();
        let dir = std::env::temp_dir().join(format!("bynk-queue-3999-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(LOCK_FILE);
        let site = Site {
            tools: Tools {
                api: &api,
                project_root: Path::new("/nonexistent"),
                visibility: crate::deploy::visible::VISIBILITY_PACING,
            },
            environment: "default",
            worker: "shop",
            project: &project,
        };
        let mut lock = DeployLock::default();
        let failed = provision_kind::<Queue>(
            site,
            &declared,
            &mut LedgerWriter::new(&mut lock, &path),
            Lives::default(),
        )
        .unwrap_err();
        assert!(
            failed
                .message
                .contains("could not create the queue `b-jobs`"),
            "{}",
            failed.message
        );
        assert_eq!(
            api.calls(),
            [
                "queues info a-jobs",
                "queues create a-jobs",
                "queues info a-jobs",
                "queues info b-jobs",
                "queues create b-jobs"
            ],
            "nothing is asked after the failure"
        );
        let env = &lock.environments["default"];
        assert!(env.queues.contains("a-jobs"), "{:?}", env.queues);
        assert!(!env.queues.contains("b-jobs") && !env.queues.contains("c-jobs"));
        assert!(env.reused_queues.is_empty());
        // Written to disk too, not only held in memory.
        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(on_disk.contains("a-jobs"), "{on_disk}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #4612 review: when the queues made before a failed create cannot be recorded either, both
    /// failures are reported, the create's first, so neither is lost.
    #[test]
    fn a_stopped_step_whose_record_fails_reports_both_failures() {
        use crate::cloudflare::{CloudflareError, Op, fake::Recording};
        let declared = Resources::default().consumes(&["a-jobs", "b-jobs"]);
        // The account lists what it was made to create (#4098 waits for that).
        let made = std::cell::RefCell::new(BTreeSet::<String>::new());
        let api = Recording::new(move |op: &Op<'_>| {
            if let Op::QueueInfo { name } = op
                && made.borrow().contains(*name)
            {
                Ok(String::new())
            } else if let Op::QueueInfo { .. } = op {
                Ok("absent".to_string())
            } else if let Op::QueueCreate { name: "b-jobs" } = op {
                Err(CloudflareError::from(
                    crate::cloudflare::rest::RestError::answered("POST", "/queues", 500, "[]"),
                ))
            } else if let Op::QueueCreate { name } = op {
                made.borrow_mut().insert(name.to_string());
                Ok(String::new())
            } else {
                Ok(String::new())
            }
        });
        let project = BTreeMap::new();
        // A lock file in a directory that does not exist: every write fails.
        let path = std::env::temp_dir()
            .join(format!("bynk-queue-4612-missing-{}", std::process::id()))
            .join("nested")
            .join(LOCK_FILE);
        let site = Site {
            tools: Tools {
                api: &api,
                project_root: Path::new("/nonexistent"),
                visibility: crate::deploy::visible::VISIBILITY_PACING,
            },
            environment: "default",
            worker: "shop",
            project: &project,
        };
        let mut lock = DeployLock::default();
        let failed = provision_kind::<Queue>(
            site,
            &declared,
            &mut LedgerWriter::new(&mut lock, &path),
            Lives::default(),
        )
        .unwrap_err();
        let created = failed
            .message
            .find("could not create the queue `b-jobs`")
            .expect(&failed.message);
        let recorded = failed
            .message
            .find("could not record it in")
            .expect(&failed.message);
        assert!(
            created < recorded,
            "the create's failure first: {}",
            failed.message
        );
    }

    /// #4098 review: a queue this run created that the account never lists is still recorded as
    /// Bynk's when the wait gives up, so the re-run the lag message asks for finds it in the ledger
    /// as created, not reused, and `--prune` can delete it. A lookup that fails during the wait
    /// records it the same way.
    #[test]
    fn a_created_queue_the_wait_gives_up_on_is_recorded_as_created() {
        use crate::cloudflare::{CloudflareError, Op, fake::Recording};
        for denied in [false, true] {
            let declared = Resources::default().consumes(&["a-jobs", "b-jobs"]);
            let created = std::cell::Cell::new(false);
            // `b-jobs` is made, then the listing never shows it (or refuses to be read).
            let api = Recording::new(move |op: &Op<'_>| {
                if let Op::QueueInfo { name: "a-jobs" } = op {
                    Ok(String::new())
                } else if let Op::QueueInfo { .. } = op
                    && created.get()
                    && denied
                {
                    Err(CloudflareError::from(
                        crate::cloudflare::rest::RestError::answered("GET", "/queues", 403, "[]"),
                    ))
                } else if let Op::QueueInfo { .. } = op {
                    Ok("absent".to_string())
                } else if let Op::QueueCreate { .. } = op {
                    created.set(true);
                    Ok(String::new())
                } else {
                    Ok(String::new())
                }
            });
            let project = BTreeMap::new();
            let dir = std::env::temp_dir()
                .join(format!("bynk-queue-4098-{denied}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(LOCK_FILE);
            let site = Site {
                tools: Tools {
                    api: &api,
                    project_root: Path::new("/nonexistent"),
                    visibility: crate::deploy::visible::NO_WAIT,
                },
                environment: "default",
                worker: "shop",
                project: &project,
            };
            let mut lock = DeployLock::default();
            let failed = provision_kind::<Queue>(
                site,
                &declared,
                &mut LedgerWriter::new(&mut lock, &path),
                Lives::default(),
            )
            .unwrap_err();
            let expected = if denied {
                "created the queue `b-jobs`, but could not look it up"
            } else {
                "Cloudflare has not shown the queue `b-jobs`"
            };
            assert!(failed.message.contains(expected), "{}", failed.message);
            assert_eq!(
                api.calls(),
                [
                    "queues info a-jobs",
                    "queues info b-jobs",
                    "queues create b-jobs",
                    "queues info b-jobs"
                ],
                "one look and no more with no wait, and nothing after the failure"
            );
            let env = &lock.environments["default"];
            assert!(env.queues.contains("b-jobs"), "{:?}", env.queues);
            assert!(
                !env.reused_queues.contains("b-jobs"),
                "{:?}",
                env.reused_queues
            );
            let on_disk = std::fs::read_to_string(&path).unwrap();
            assert!(on_disk.contains("b-jobs"), "{on_disk}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// #4098: a queue this run created is waited for until the listing shows it, a lookup that
    /// fails fails at once, and one never listed says the platform is lagging.
    #[test]
    fn a_created_queue_is_waited_for_until_the_listing_shows_it() {
        use crate::cloudflare::{CloudflareError, Op, fake::Recording};
        let refused = |status: u16| -> CloudflareError {
            crate::cloudflare::rest::RestError::answered("GET", "/queues", status, "[]").into()
        };
        let pacing = crate::deploy::visible::VISIBILITY_PACING;
        let answers = std::cell::RefCell::new(vec!["absent", "absent"]);
        let lagging = Recording::new(move |_: &Op<'_>| {
            Ok::<_, CloudflareError>(answers.borrow_mut().pop().unwrap_or("").to_string())
        });
        let mut slept = Vec::new();
        assert_eq!(
            wait_for_queue(&lagging, "jobs", pacing, &mut |d| slept.push(d.as_secs())),
            Ok(std::time::Duration::from_secs(3))
        );
        assert_eq!(slept, [1, 2]);
        assert_eq!(lagging.calls().len(), 3);

        let never = Recording::new(|_: &Op<'_>| Ok::<_, CloudflareError>("absent".to_string()));
        let said = wait_for_queue(&never, "jobs", pacing, &mut |_| {}).unwrap_err();
        assert!(
            said.starts_with("Cloudflare has not shown the queue `jobs` 30 s after it was created"),
            "{said}"
        );
        assert!(said.contains("Run `{rerun}` again"), "{said}");

        let denied = Recording::new(move |_: &Op<'_>| Err(refused(403)));
        let mut polls = 0;
        let said = wait_for_queue(&denied, "jobs", pacing, &mut |_| polls += 1).unwrap_err();
        assert!(
            said.starts_with("created the queue `jobs`, but could not look it up"),
            "{said}"
        );
        assert_eq!(polls, 0);
    }
}
