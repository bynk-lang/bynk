//! #3898 (durable event delivery, slice 3c): the compiler-owned event queues, each subscribing
//! service's `bynk-ev-…` queue and its `bynk-dl-…` dead-letter queue, as one [`ResourceKind`],
//! separate from [`Queue`] so the plan says "event delivery" and provisioning and pruning keep
//! their own rules (`design/tracks/durable-event-delivery.md` §7).
//!
//! - **Always Bynk's.** No one else may name a reserved queue (`bynk.queue.reserved_name`), so
//!   one already on the account is adopted and recorded as Bynk's, never as merely reused.
//! - **Made before the push**, both queues of every subscriber, with event delivery's 14-day
//!   message retention (D5). A create Cloudflare refuses for the setting fails the deploy with
//!   Cloudflare's message, and is never retried without it.
//! - **Named per environment** by [`qualify_event_queue`]: the hash is kept and the slug cut to
//!   fit, as the `[env.<name>]` block and the Worker's queue entry name it; the block tells the
//!   Worker its environment (`__BYNK_ENVIRONMENT`), so the entry routes exactly (#4662).
//! - **Pruned only with `--force`.** An orphaned event queue may still hold undelivered events,
//!   and the account's backlog count is not read yet (live check L6), so deleting one is asked
//!   for in so many words.

use super::*;
use crate::cloudflare::rest::Purpose;
use crate::cloudflare::rest::queues::BACKLOG_WINDOW_MINUTES;
use bynk_project::environment::{EVENT_QUEUE_PREFIX, qualify_event_queue, reserved_queue_prefix};

/// The event queue kind.
pub(crate) struct EventQueue;

/// [`EventQueue`]'s records: one environment-wide set, by `default` name.
pub(crate) struct EventQueueTable;

impl LedgerTable for EventQueueTable {
    /// The queue's `default` name: the record is that Bynk provisioned it.
    type Record = String;

    fn get<'l>(env: &'l Environment, _worker: &str, queue: &str) -> Option<&'l String> {
        env.event_queues.get(queue)
    }

    fn insert(env: &mut Environment, _worker: &str, queue: &str, _record: String) {
        env.event_queues.insert(queue.to_string());
    }

    fn remove(env: &mut Environment, _worker: &str, queue: &str) {
        env.event_queues.remove(queue);
    }

    fn entries(env: &Environment) -> Vec<(&str, &str, &String)> {
        env.event_queues
            .iter()
            .map(|queue| ("", queue.as_str(), queue))
            .collect()
    }
}

/// What provisioning and pruning change in [`EventQueue`]'s records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EventQueueChange {
    /// The queue, made or adopted by this run: Bynk's either way.
    Provisioned(String),
    /// The queue, deleted by `--prune --force`.
    Forget(String),
}

impl LedgerChange for EventQueueChange {
    /// Either change also drops the name from the user-queue sets, where a ledger written before
    /// 3c recorded a subscriber's event queues, so it is never pruned as a user queue.
    fn apply(self, lock: &mut DeployLock, environment: &str) -> bool {
        match self {
            EventQueueChange::Provisioned(queue) => {
                let env = lock
                    .environments
                    .entry(environment.to_string())
                    .or_default();
                let moved = forget_as_user_queue(env, &queue);
                env.event_queues.insert(queue) || moved
            }
            EventQueueChange::Forget(queue) => {
                if let Some(env) = lock.environments.get_mut(environment) {
                    forget_as_user_queue(env, &queue);
                    env.event_queues.remove(&queue);
                }
                true
            }
        }
    }
}

/// Drop `queue` from `env`'s user-queue sets: whether it was in either.
fn forget_as_user_queue(env: &mut Environment, queue: &str) -> bool {
    let queued = env.queues.remove(queue);
    env.reused_queues.remove(queue) || queued
}

/// One event queue a context's subscriber consumes, or its dead-letter queue.
#[derive(Debug, Serialize)]
pub(crate) struct PlanEventQueue {
    /// `create` when this project has not provisioned it (and, checked, the account lacks it),
    /// `reuse` otherwise. The step looks the queue up and makes it if missing either way.
    pub(crate) action: &'static str,
    /// The queue's account name in the plan's environment ([`qualify_event_queue`]).
    pub(crate) queue: String,
    /// `event delivery` for a subscriber's queue, `event dead letters` for its dead-letter queue.
    pub(crate) role: &'static str,
}

/// An event queue's account name in `environment`: [`qualify_event_queue`], or the name
/// [`env_qualify`] gives when the environment is too long for it, which [`EventQueue::name_problem`]
/// has already refused.
fn physical(environment: &str, queue: &str) -> String {
    qualify_event_queue(environment, queue).unwrap_or_else(|| env_qualify(environment, queue))
}

/// What a queue is for, as the plan says it.
fn role(queue: &str) -> &'static str {
    if queue.starts_with(EVENT_QUEUE_PREFIX) {
        "event delivery"
    } else {
        "event dead letters"
    }
}

impl ResourceKind for EventQueue {
    const ID: KindId = KindId::EventQueue;

    type Decl<'r> = &'r str;
    type Record = String;
    type Table = EventQueueTable;
    type Line<'r> = PlanEventQueue;
    /// The queue's `default` name, or (as the plan shows it) its account name.
    type Orphan = String;
    /// Nothing: each event queue is one service's, so no two Workers attempt it.
    type Live<'a> = ();
    /// Nothing: the config binds an event queue by the name it already carries.
    type Bound = ();
    type Change = EventQueueChange;
    type Step<'r> = EventQueueStep<'r>;

    const GUARDS: &'static [&'static str] = &[
        "an event queue is made only when the account has no queue of its name",
        "an event queue is made with event delivery's 14-day message retention",
        "an event queue is deleted only with `--prune --force`",
    ];

    fn declared(r: &Resources) -> Vec<Self::Decl<'_>> {
        r.event_queues.iter().map(String::as_str).collect()
    }

    fn binding<'r>(decl: Self::Decl<'r>) -> &'r str {
        decl
    }

    fn lines<'p, 'r>(context: &'p ContextPlan<'r>) -> &'p [PlanEventQueue] {
        &context.event_queues
    }

    fn lines_mut<'p, 'r>(context: &'p mut ContextPlan<'r>) -> &'p mut Vec<PlanEventQueue> {
        &mut context.event_queues
    }

    fn live_in(_lives: Lives<'_>) {}

    fn plan_line<'r>(
        cx: &PlanCx<'_>,
        decl: Self::Decl<'r>,
        _live: Self::Live<'_>,
    ) -> Self::Line<'r> {
        PlanEventQueue {
            action: if cx.ledger.recorded::<EventQueue>(cx.worker, decl).is_some() {
                "reuse"
            } else {
                "create"
            },
            queue: physical(cx.ledger.environment, decl),
            role: role(decl),
        }
    }

    fn short_line(queue: &PlanEventQueue, out: &mut String) {
        out.push_str(&format!(
            "event queue {} {} ({})\n",
            queue.action, queue.queue, queue.role
        ));
    }

    /// Event queues are queues to the account: one listing answers both kinds.
    fn listing(queue: &PlanEventQueue) -> Option<on_account::Listing> {
        (queue.action == "create").then_some((KindId::Queue, None))
    }

    fn checked_against(
        queue: &mut PlanEventQueue,
        _shown_worker: &str,
        on: &on_account::OnAccount,
        _notes: &mut Vec<String>,
    ) {
        queue.action = held_verb(queue.action, on.holds(KindId::Queue, None, &queue.queue));
    }

    /// An environment too long for an event queue's name is refused before anything is made.
    fn name_problem(cx: &ProjectCx<'_>) -> Option<String> {
        event_queue_name_problem(cx.resources, cx.ledger.environment)
    }

    fn orphans_in(orphans: &Orphans) -> &[String] {
        &orphans.event_queues
    }

    fn set_orphans(orphans: &mut Orphans, found: Vec<String>) {
        orphans.event_queues = found;
    }

    /// Every recorded event queue no subscribing service of the project names any more.
    fn orphans(cx: &OrphanCx<'_>) -> Vec<String> {
        let live: BTreeSet<&str> = cx
            .resources
            .values()
            .flat_map(|r| r.event_queues.iter().map(String::as_str))
            .collect();
        // A ledger written before 3c recorded a subscriber's event queues as user queues.
        let legacy = cx
            .env
            .queues
            .iter()
            .chain(&cx.env.reused_queues)
            .filter(|queue| reserved_queue_prefix(queue).is_some());
        let recorded: BTreeSet<&String> = cx.env.event_queues.iter().chain(legacy).collect();
        recorded
            .into_iter()
            .filter(|queue| !live.contains(queue.as_str()))
            .cloned()
            .collect()
    }

    fn shown_orphan(queue: &String, environment: &str) -> String {
        physical(environment, queue)
    }

    fn short_orphan(queue: &String, out: &mut String) {
        out.push_str(&format!("orphan event queue {queue}\n"));
    }

    fn orphan_worker(_queue: &String) -> &str {
        ""
    }

    fn prunable(_queue: &String) -> bool {
        true
    }

    fn prune_notice(queue: &String, environment: &str) -> Option<Notice> {
        Some(Notice::Styled(format!(
            "bynk: will delete event queue `{}` (any events still in it are lost)",
            physical(environment, queue)
        )))
    }

    fn prune(
        cx: &StepCx<'_, '_, EventQueue>,
        queue: &String,
    ) -> Result<Option<Commit<EventQueueChange>>, DeployFailure> {
        let name = physical(cx.environment, queue);
        let own = cx
            .lock
            .environments
            .get(cx.environment)
            .map(|env| env.worker_scripts(cx.environment))
            .unwrap_or_default();
        delete_queue(cx.tools.api, &name, &own).map_err(|e| {
            DeployFailure::driver(format!(
                "could not delete the orphaned event queue `{name}`: {e}"
            ))
        })?;
        Ok(Some(Commit::recorded(
            EventQueueChange::Forget(queue.clone()),
            &format!("deleted the orphaned event queue `{name}`"),
        )))
    }

    fn steps<'r>(_cx: &PlanCx<'_>, declared: &'r Resources, _live: ()) -> Vec<EventQueueStep<'r>> {
        if declared.event_queues.is_empty() {
            return Vec::new();
        }
        vec![EventQueueStep { declared }]
    }

    fn steps_of<'p, 'r>(steps: &'p WorkerSteps<'r>) -> &'p [EventQueueStep<'r>] {
        &steps.event_queues
    }

    fn steps_mut<'p, 'r>(steps: &'p mut WorkerSteps<'r>) -> &'p mut Vec<EventQueueStep<'r>> {
        &mut steps.event_queues
    }

    /// Each of the Worker's event queues is made if the account lacks it, then recorded, each with
    /// its own write. Those made before a failure are recorded before it is returned, a queue
    /// made whose listing never caught up among them (#4098).
    fn apply(
        cx: &StepCx<'_, '_, EventQueue>,
        step: &EventQueueStep<'_>,
    ) -> Result<Applied<EventQueue>, DeployFailure> {
        let mut applied = Applied::nothing();
        for queue in &step.declared.event_queues {
            let name = physical(cx.environment, queue);
            let attempt = provision_event_queue(cx.tools.api, &name, cx.tools.visibility);
            let record = || {
                Commit::recorded(
                    EventQueueChange::Provisioned(queue.clone()),
                    &format!("provisioned the event queue `{name}`"),
                )
            };
            match attempt {
                Ok(()) => applied = applied.with(record()),
                Err(EventQueueFailed { made, failure }) => {
                    if made {
                        applied = applied.with(record());
                    }
                    let failure = DeployFailure {
                        message: failure
                            .message
                            .replace("{rerun}", &deploy_command(cx.environment)),
                        ..failure
                    };
                    return Ok(applied.stopping(failure));
                }
            }
        }
        Ok(applied)
    }
}

/// A Worker's event queues' step: every event queue and event dead-letter queue it names.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EventQueueStep<'r> {
    pub(crate) declared: &'r Resources,
}

/// An event queue that could not be provisioned: why, and whether this run made it first (a
/// queue made whose listing lags is still Bynk's, and recorded, #4098).
#[derive(Debug)]
struct EventQueueFailed {
    made: bool,
    failure: DeployFailure,
}

/// Make the event queue `name` unless the account has it: an existing one is adopted, since a
/// reserved name is Bynk's alone. A refused create of a queue the account then lists was a race
/// and is adopted too; any other refusal is the deploy's failure, in Cloudflare's words. A queue
/// this call made is waited for until the account lists it, as a user queue is (#4098); the
/// lag message keeps `{rerun}` for the caller to fill in.
fn provision_event_queue(
    api: &dyn CloudflareApi,
    name: &str,
    visibility: crate::deploy::vectorize::Pacing,
) -> Result<(), EventQueueFailed> {
    if queue_exists(api, name) {
        return Ok(());
    }
    match api.event_queue_create(name) {
        Ok(()) => {
            let slept =
                wait_for_queue(api, name, visibility, &mut std::thread::sleep).map_err(|e| {
                    EventQueueFailed {
                        made: true,
                        failure: DeployFailure::driver(e),
                    }
                })?;
            if let Some(note) =
                crate::deploy::visible::shown(&format!("the event queue `{name}`"), slept)
            {
                bynk_driver::emsg!("{note}");
            }
            Ok(())
        }
        Err(e) if e.is_refusal() && matches!(api.queue_find(name), Ok(Some(_))) => Ok(()),
        Err(e) => Err(EventQueueFailed {
            made: false,
            failure: DeployFailure::driver(format!(
                "could not create the event queue `{name}` with a 14-day message retention: {e}"
            )),
        }),
    }
}

/// #3898 (3c): why `environment` cannot hold the project's event queues, or `None`: a name that
/// does not fit, the environment's name being too long. Two subscribers whose names would meet in
/// some environment are already refused by the compiler (`bynk.event.queue_name_collision`).
pub(crate) fn event_queue_name_problem(
    resources: &BTreeMap<String, Resources>,
    environment: &str,
) -> Option<String> {
    for (worker, declared) in resources {
        if let Some(queue) = declared
            .event_queues
            .iter()
            .find(|queue| qualify_event_queue(environment, queue).is_none())
        {
            return Some(format!(
                "the event queue `{queue}` of `{worker}` cannot be created in environment `{environment}`: the environment's name is too long to fit in Cloudflare's 63 characters with the queue's; use an environment name of at most {} characters",
                bynk_project::environment::EVENT_QUEUE_ENVIRONMENT_MAX
            ));
        }
    }
    None
}

/// #3898 (3c): `orphans` without its event queues when the run has no `--force`, with why each
/// was kept. An orphaned event queue may hold undelivered events, and the account's backlog
/// count is not read yet (live check L6), so its deletion must be asked for in so many words.
pub(crate) fn vet_orphan_event_queues(
    orphans: &Orphans,
    environment: &str,
    force: bool,
) -> (Orphans, Vec<String>) {
    if force || orphans.event_queues.is_empty() {
        return (orphans.clone(), Vec::new());
    }
    let mut vetted = orphans.clone();
    let kept = std::mem::take(&mut vetted.event_queues)
        .into_iter()
        .map(|queue| {
            format!(
                "the orphaned event queue `{}` may still hold undelivered events, and its backlog is not read: run `bynk deploy --prune --force` to delete it",
                physical(environment, &queue)
            )
        })
        .collect();
    (vetted, kept)
}

/// #4680: `orphans` without the event queues that may hold undelivered events, with why each was
/// kept and a line for each queue whose backlog was read. Cloudflare deletes a queue's messages
/// without warning (live check L6.4), so each orphaned event queue's backlog over the last
/// [`BACKLOG_WINDOW_MINUTES`] minutes is read (GraphQL, approximate, lagging) and a queue with
/// any is refused, as is one whose backlog cannot be read (fail closed), unless `allow` is
/// `--prune-backlog`. The notes say what was read, whichever way it went.
pub(crate) fn vet_event_queue_backlog(
    api: &dyn CloudflareApi,
    environment: &str,
    orphans: &Orphans,
    allow: bool,
) -> (Orphans, Vec<String>, Vec<String>) {
    let mut vetted = orphans.clone();
    let (mut refused, mut notes) = (Vec::new(), Vec::new());
    vetted.event_queues.retain(|queue| {
        let name = physical(environment, queue);
        let window = BACKLOG_WINDOW_MINUTES;
        match api.queue_backlog(&name) {
            Ok(Some(backlog)) if backlog.any() => {
                let seen = format!(
                    "the event queue `{name}` held a backlog of {} in the last {window} minutes (approximate)",
                    backlog.shown()
                );
                if allow {
                    notes.push(format!("{seen}; deleting it anyway (`--prune-backlog`)"));
                    true
                } else {
                    refused.push(format!(
                        "{seen}, and deleting it loses those events for good: wait for it to drain, or run `bynk deploy --prune --force --prune-backlog` to delete it"
                    ));
                    false
                }
            }
            Ok(_) => {
                notes.push(format!(
                    "the event queue `{name}` had no backlog in the last {window} minutes (approximate)"
                ));
                true
            }
            Err(e) if allow => {
                notes.push(format!(
                    "the backlog of the event queue `{name}` could not be read ({e}); deleting it anyway (`--prune-backlog`)"
                ));
                true
            }
            Err(e) => {
                refused.push(format!(
                    "the backlog of the event queue `{name}` could not be read ({e}), so whether it holds undelivered events is not known and it was not deleted; reading it needs an API token with \"{}\"; run `bynk deploy --prune --force --prune-backlog` to delete it regardless",
                    Purpose::Analytics.permission()
                ));
                false
            }
        }
    });
    (vetted, refused, notes)
}

/// #4601 for event queues: an orphaned event queue that a foreign Worker or an HTTP pull consumer
/// reads, or whose consumers cannot be read, is refused under `--force` as a user queue is, with
/// why; the project's own subscribers are detached by the delete.
pub(crate) fn vet_event_queue_consumers(
    api: &dyn CloudflareApi,
    lock: &DeployLock,
    environment: &str,
    orphans: &Orphans,
) -> (Orphans, Vec<String>) {
    let own = super::queue::own_workers(lock, environment);
    let mut vetted = orphans.clone();
    let mut refused = Vec::new();
    vetted.event_queues.retain(|queue| {
        let name = physical(environment, queue);
        match super::queue::consumers_to_detach::<Vec<String>>(api, &own, &name) {
            Ok(_) => true,
            Err(why) => {
                refused.push(why);
                false
            }
        }
    });
    (vetted, refused)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloudflare::fake::Recording;
    use crate::cloudflare::{CloudflareError, Op};
    use crate::deploy::config::tests::project;
    use crate::deploy::visible::NO_WAIT;

    fn names(queues: &[&str]) -> Vec<String> {
        queues.iter().map(|q| q.to_string()).collect()
    }

    /// §7: an absent event queue is made with event delivery's 14-day retention, and one the
    /// account already has is adopted without a create.
    #[test]
    fn an_event_queue_is_made_with_fourteen_days_of_retention_or_adopted() {
        let mut made = false;
        let absent = Recording::new(move |op: &Op<'_>| {
            Ok::<_, CloudflareError>(match op {
                Op::QueueInfo { .. } if !made => "absent".to_string(),
                Op::EventQueueCreate { .. } => {
                    made = true;
                    String::new()
                }
                _ => String::new(),
            })
        });
        provision_event_queue(&absent, "bynk-ev-shop-onplaced-0123abcd", NO_WAIT).unwrap();
        assert_eq!(
            absent.calls(),
            [
                "queues info bynk-ev-shop-onplaced-0123abcd",
                "queues create bynk-ev-shop-onplaced-0123abcd --message-retention-period-secs 1209600",
                "queues info bynk-ev-shop-onplaced-0123abcd",
            ]
        );
        let present = Recording::new(|_: &Op<'_>| Ok::<_, CloudflareError>(String::new()));
        provision_event_queue(&present, "bynk-ev-shop-onplaced-0123abcd", NO_WAIT).unwrap();
        assert_eq!(
            present.calls(),
            ["queues info bynk-ev-shop-onplaced-0123abcd"]
        );
    }

    /// #4098 for event queues (bynk-bot's review of #4674): a queue this run made is waited for
    /// until the account lists it, and one whose listing never catches up fails the step as made,
    /// so it is still recorded as Bynk's; the message keeps `{rerun}` for the step to fill in.
    #[test]
    fn a_made_event_queue_the_listing_never_shows_fails_as_made() {
        let api = Recording::new(|op: &Op<'_>| {
            Ok::<_, CloudflareError>(match op {
                Op::QueueInfo { .. } => "absent".to_string(),
                _ => String::new(),
            })
        });
        let failed =
            provision_event_queue(&api, "bynk-ev-shop-onplaced-0123abcd", NO_WAIT).unwrap_err();
        assert!(failed.made);
        assert!(
            failed.failure.message.contains("{rerun}"),
            "{}",
            failed.failure.message
        );
    }

    /// bynk-bot's review of #4674 (blocking): a ledger written before 3c records a subscriber's
    /// `bynk-ev-…` and `bynk-dl-…` under `queues` (or `reused_queues`). A plain `--prune` must
    /// not delete them as user queues: they are event queues' orphans, kept without `--force`,
    /// and provisioning one moves its record out of the user-queue sets.
    #[test]
    fn an_older_ledgers_event_queues_are_never_pruned_as_user_queues() {
        let ev = "bynk-ev-shop-onplaced-0123abcd".to_string();
        let dl = "bynk-dl-shop-onplaced-0123abcd".to_string();
        let mut env = Environment::default();
        env.queues = BTreeSet::from([ev.clone(), "jobs".to_string()]);
        env.reused_queues = BTreeSet::from([dl.clone()]);
        let resources = BTreeMap::new();
        let cx = OrphanCx {
            env: &env,
            resources: &resources,
        };
        assert_eq!(super::super::Queue::orphans(&cx), ["jobs"]);
        assert_eq!(EventQueue::orphans(&cx), [dl.clone(), ev.clone()]);
        let live = project(vec![(
            "shop",
            Resources::default().event_queues(&[&ev, &dl]),
        )]);
        let still = OrphanCx {
            env: &env,
            resources: &live,
        };
        assert!(EventQueue::orphans(&still).is_empty());

        let mut lock = DeployLock::default();
        lock.environments.insert("default".to_string(), env);
        assert!(EventQueueChange::Provisioned(ev.clone()).apply(&mut lock, "default"));
        assert!(EventQueueChange::Provisioned(dl.clone()).apply(&mut lock, "default"));
        let moved = &lock.environments["default"];
        assert_eq!(moved.queues, BTreeSet::from(["jobs".to_string()]));
        assert!(moved.reused_queues.is_empty());
        assert_eq!(moved.event_queues, BTreeSet::from([dl, ev]));
    }

    /// bynk-bot's review of #4674: under `--force`, an orphaned event queue a foreign Worker
    /// consumes is refused as a user queue is (#4601), and one only the project's own Worker
    /// consumes is kept for the prune.
    #[test]
    fn a_forced_prune_refuses_an_event_queue_a_foreign_worker_consumes() {
        let api = Recording::new(|op: &Op<'_>| match op {
            Op::QueueConsumers { name } if name.contains("-ours-") => {
                Ok::<_, CloudflareError>("c1=shop-jobs-staging".to_string())
            }
            Op::QueueConsumers { .. } => Ok("c2=billing".to_string()),
            other => panic!("vetting only reads consumers, not {other:?}"),
        });
        let mut lock = DeployLock::default();
        lock.record_deployed("staging", "shop-jobs", None);
        let orphans = Orphans {
            event_queues: names(&["bynk-ev-shop-ours-0123abcd", "bynk-ev-shop-theirs-0123abcd"]),
            ..Orphans::default()
        };
        let (vetted, refused) = vet_event_queue_consumers(&api, &lock, "staging", &orphans);
        assert_eq!(vetted.event_queues, ["bynk-ev-shop-ours-0123abcd"]);
        assert_eq!(refused.len(), 1);
        assert!(refused[0].contains("`billing`"), "{}", refused[0]);
    }

    /// #4680: the backlog of each orphaned event queue is read; one with any is refused, an idle
    /// one is kept for the prune, and `--prune-backlog` deletes the first anyway, saying so.
    #[test]
    fn an_event_queue_with_a_backlog_is_refused_unless_prune_backlog() {
        let reply = |op: &Op<'_>| match op {
            Op::QueueBacklog { name } if name.contains("-busy-") => {
                Ok::<_, CloudflareError>("3 21".to_string())
            }
            Op::QueueBacklog { .. } => Ok(String::new()),
            other => panic!("vetting reads only backlogs, not {other:?}"),
        };
        let orphans = Orphans {
            event_queues: names(&["bynk-ev-shop-busy-0123abcd", "bynk-ev-shop-idle-0123abcd"]),
            ..Orphans::default()
        };
        let (vetted, refused, notes) =
            vet_event_queue_backlog(&Recording::new(reply), "staging", &orphans, false);
        assert_eq!(vetted.event_queues, ["bynk-ev-shop-idle-0123abcd"]);
        assert_eq!(refused.len(), 1);
        assert!(
            refused[0].contains("~3 messages, 21 bytes"),
            "{}",
            refused[0]
        );
        assert!(refused[0].contains("--prune-backlog"), "{}", refused[0]);
        assert!(refused[0].contains("approximate"), "{}", refused[0]);
        assert!(notes.iter().any(|n| n.contains("no backlog")), "{notes:?}");

        let (vetted, refused, notes) =
            vet_event_queue_backlog(&Recording::new(reply), "staging", &orphans, true);
        assert_eq!(vetted.event_queues.len(), 2, "both are deleted");
        assert!(refused.is_empty());
        assert!(
            notes.iter().any(|n| n.contains("deleting it anyway")),
            "{notes:?}"
        );
    }

    /// #4680: a backlog that cannot be read is not an empty one. The queue is refused, the reason
    /// names the token permission, and only `--prune-backlog` deletes it.
    #[test]
    fn an_unreadable_backlog_fails_closed_and_names_the_permission() {
        let api = Recording::new(|op: &Op<'_>| match op {
            Op::QueueBacklog { .. } => Err(crate::cloudflare::RestError::answered(
                "POST",
                "/graphql",
                200,
                r#"[{"message":"not authorized"}]"#,
            )),
            other => panic!("vetting reads only backlogs, not {other:?}"),
        });
        let orphans = Orphans {
            event_queues: names(&["bynk-ev-shop-a-0123abcd"]),
            ..Orphans::default()
        };
        let (vetted, refused, _) = vet_event_queue_backlog(&api, "staging", &orphans, false);
        assert!(vetted.event_queues.is_empty(), "kept, not deleted");
        assert!(
            refused[0].contains("Account Analytics: Read"),
            "{}",
            refused[0]
        );
        assert!(refused[0].contains("not known"), "{}", refused[0]);
        let (vetted, refused, notes) = vet_event_queue_backlog(&api, "staging", &orphans, true);
        assert_eq!(vetted.event_queues.len(), 1);
        assert!(refused.is_empty());
        assert!(notes[0].contains("could not be read"), "{notes:?}");
    }

    /// The coordinator's ruling for §7: a create Cloudflare refuses (the Free plan's fixed
    /// retention, L6) fails the deploy with Cloudflare's message, and is never retried without
    /// the setting.
    #[test]
    fn a_refused_event_queue_create_fails_with_cloudflares_message_and_no_retry() {
        let api = Recording::new(|op: &Op<'_>| match op {
            Op::EventQueueCreate { .. } => Err(crate::cloudflare::RestError::answered(
                "POST",
                "/queues",
                400,
                r#"[{"code":11010,"message":"message_retention_period exceeds the plan's limit"}]"#,
            )
            .into()),
            _ => Ok::<_, CloudflareError>("absent".to_string()),
        });
        let failed =
            provision_event_queue(&api, "bynk-ev-shop-onplaced-0123abcd", NO_WAIT).unwrap_err();
        assert!(!failed.made);
        let failure = failed.failure;
        assert!(
            failure
                .message
                .contains("message_retention_period exceeds the plan's limit"),
            "{}",
            failure.message
        );
        let creates = api.calls().iter().filter(|c| c.contains("create")).count();
        assert_eq!(creates, 1, "{:?}", api.calls());
    }

    /// An environment too long for an event queue's name is refused by the plan.
    #[test]
    fn an_environment_too_long_for_the_event_queues_is_refused() {
        let q = bynk_project::environment::event_queue_name("default", "shop", "OnPlaced").unwrap();
        let resources =
            BTreeMap::from([("shop".to_string(), Resources::default().event_queues(&[&q]))]);
        assert_eq!(event_queue_name_problem(&resources, "staging"), None);
        let long = "e".repeat(bynk_project::environment::EVENT_QUEUE_ENVIRONMENT_MAX + 1);
        let too_long = event_queue_name_problem(&resources, &long).unwrap();
        assert!(too_long.contains("too long"), "{too_long}");
    }

    /// An orphaned event queue is pruned only with `--force`, since its backlog is not read (L6).
    #[test]
    fn an_orphaned_event_queue_is_kept_without_force() {
        let orphans = Orphans {
            event_queues: names(&["bynk-ev-shop-gone-0123abcd"]),
            queues: names(&["jobs"]),
            ..Orphans::default()
        };
        let (kept, why) = vet_orphan_event_queues(&orphans, "staging", false);
        assert!(kept.event_queues.is_empty());
        assert_eq!(kept.queues, ["jobs"]);
        assert_eq!(why.len(), 1);
        assert!(
            why[0].contains("bynk-ev-shop-gone-0123abcd-staging"),
            "{}",
            why[0]
        );
        assert!(why[0].contains("--prune --force"), "{}", why[0]);
        let (forced, why) = vet_orphan_event_queues(&orphans, "staging", true);
        assert_eq!(forced, orphans);
        assert!(why.is_empty());
    }

    /// The reserved names leave the queue kind: a subscriber's `bynk-ev-…` and `bynk-dl-…` are
    /// event queues, and the project's own queues stay queues.
    #[test]
    fn a_subscribers_queues_are_event_queues_not_queues() {
        let built = project(vec![(
            "shop",
            Resources::default()
                .event_queues(&["bynk-dl-shop-a-0123abcd", "bynk-ev-shop-a-0123abcd"]),
        )]);
        let declared = EventQueue::declared(&built["shop"]);
        assert_eq!(
            declared,
            ["bynk-dl-shop-a-0123abcd", "bynk-ev-shop-a-0123abcd"]
        );
        assert_eq!(role("bynk-ev-shop-a-0123abcd"), "event delivery");
        assert_eq!(role("bynk-dl-shop-a-0123abcd"), "event dead letters");
    }
}
