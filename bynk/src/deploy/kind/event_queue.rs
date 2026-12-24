//! #3898 (durable event delivery, slice 3c): the compiler-owned event queues, each subscribing
//! service's `bynk-ev-…` queue and its `bynk-dl-…` dead-letter queue, as one [`ResourceKind`],
//! separate from [`Queue`] so the plan says "event delivery" and provisioning and pruning keep
//! their own rules (`design/tracks/durable-event-delivery.md` §7).
//!
//! - **Always Bynk's.** No one else may name a reserved queue (`bynk.queue.reserved_name`), so
//!   one already on the account is adopted and recorded as Bynk's, never as merely reused.
//! - **Made before the push**, both queues of every subscriber, with event delivery's 14-day
//!   message retention (D5). #4679 (live check L6.1): where Workers Free refuses 14 days
//!   (`100128`) the create is asked once more with the 1 day Free allows, and the deploy says so;
//!   any other refusal fails the deploy with Cloudflare's message and is never retried. A queue's
//!   retention is fixed when it is made (it is never patched), and is recorded in the ledger.
//! - **Named per environment** by [`qualify_event_queue`]: the hash is kept and the slug cut to
//!   fit, as the `[env.<name>]` block and the Worker's queue entry name it; the block tells the
//!   Worker its environment (`__BYNK_ENVIRONMENT`), so the entry routes exactly (#4662).
//! - **Pruned only with `--force`.** An orphaned event queue may still hold undelivered events,
//!   so deleting one is asked for in so many words, and only after its backlog (an approximate
//!   GraphQL average, live check L6.3) was read and found empty: one with a backlog, or whose
//!   backlog cannot be read, needs `--prune-backlog` as well (#4680).

use super::*;
use crate::cloudflare::rest::queues::{
    EVENT_QUEUE_RETENTION_SECONDS, FREE_PLAN_EVENT_QUEUE_RETENTION_SECONDS, RETENTION_OUT_OF_RANGE,
};
use bynk_project::environment::{
    EVENT_DEAD_LETTER_PREFIX, EVENT_QUEUE_PREFIX, qualify_event_queue, reserved_queue_prefix,
};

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
    /// The queue, made or adopted by this run: Bynk's either way, with the message retention it
    /// was made with when this run made it (#4679: 1 day on Workers Free, 14 days otherwise).
    Provisioned(String, Option<u64>),
    /// The queue, deleted by `--prune --force`.
    Forget(String),
}

impl LedgerChange for EventQueueChange {
    /// Either change also drops the name from the user-queue sets, where a ledger written before
    /// 3c recorded a subscriber's event queues, so it is never pruned as a user queue.
    fn apply(self, lock: &mut DeployLock, environment: &str) -> bool {
        match self {
            EventQueueChange::Provisioned(queue, retention) => {
                let env = lock
                    .environments
                    .entry(environment.to_string())
                    .or_default();
                let moved = forget_as_user_queue(env, &queue);
                let retained = retention.is_some_and(|seconds| {
                    env.event_queue_retention.insert(queue.clone(), seconds) != Some(seconds)
                });
                env.event_queues.insert(queue) || moved || retained
            }
            EventQueueChange::Forget(queue) => {
                if let Some(env) = lock.environments.get_mut(environment) {
                    forget_as_user_queue(env, &queue);
                    env.event_queue_retention.remove(&queue);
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
    /// `create` when this project has not provisioned it or (checked) the account lacks it,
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
        "an event queue is made with event delivery's 14-day message retention, or 1 day where Workers Free refuses 14",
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
        // #4751: a recorded queue is listed too, as the account may have lost it.
        matches!(queue.action, "create" | "reuse").then_some((KindId::Queue, None))
    }

    fn checked_against(
        queue: &mut PlanEventQueue,
        _shown_worker: &str,
        on: &on_account::OnAccount,
        _notes: &mut Vec<String>,
    ) {
        let held = on.holds(KindId::Queue, None, &queue.queue);
        queue.action = match (queue.action, held) {
            // #4751: recorded, but deleted out of band: the push makes it again.
            ("reuse", Some(false)) => "create",
            (action, held) => held_verb(action, held),
        };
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
            "bynk: will delete event queue `{}`: deleting drops any queued events; Cloudflare doesn't refuse it",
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
        let mut noted_free = false;
        let mut noted_kept = false;
        let recorded = cx
            .lock
            .environments
            .get(cx.environment)
            .map(|env| env.event_queue_retention.clone())
            .unwrap_or_default();
        for queue in &step.declared.event_queues {
            let name = physical(cx.environment, queue);
            let attempt = provision_event_queue(cx.tools.api, &name, cx.tools.visibility);
            let record = |retention: Option<u64>| {
                Commit::recorded(
                    EventQueueChange::Provisioned(queue.clone(), retention),
                    &format!("provisioned the event queue `{name}`"),
                )
            };
            match attempt {
                Ok(made) => {
                    if made == Some(FREE_PLAN_EVENT_QUEUE_RETENTION_SECONDS) && !noted_free {
                        noted_free = true;
                        applied =
                            applied.noting(Notice::Plain(FREE_PLAN_RETENTION_NOTE.to_string()));
                    }
                    // bynk-bot's review of #4685: a queue made with 1 day keeps it after the
                    // account moves to a paid plan, so each later deploy says so.
                    let kept_one_day = made.is_none()
                        && recorded.get(queue) == Some(&FREE_PLAN_EVENT_QUEUE_RETENTION_SECONDS);
                    if kept_one_day && !noted_kept {
                        noted_kept = true;
                        applied = applied.noting(Notice::Plain(KEPT_ONE_DAY_NOTE.to_string()));
                    }
                    applied = applied.with(record(made));
                }
                Err(EventQueueFailed { made, failure }) => {
                    if let Some(retention) = made {
                        applied = applied.with(record(Some(retention)));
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
    /// The retention the queue was made with, when this run made it.
    made: Option<u64>,
    failure: DeployFailure,
}

/// #4679: what the deploy says, once, when Workers Free refused event delivery's 14 days and an
/// event queue was made with the 1 day Free allows.
pub(crate) const FREE_PLAN_RETENTION_NOTE: &str =
    "bynk: note: Workers Free keeps undelivered events for 1 day at most (14 days on paid plans)";

/// bynk-bot's review of #4685: what a later deploy says, once per Worker, when the ledger records
/// that one of its event queues was made with 1 day: a queue's retention is fixed when it is made.
pub(crate) const KEPT_ONE_DAY_NOTE: &str = "bynk: note: this Worker's event queues were made on Workers Free and keep undelivered events for 1 day; a queue's retention is fixed when it is made, so on a paid plan delete each drained queue on Cloudflare and deploy again to remake it with 14 days";

/// Make the event queue `name` unless the account has it: an existing one is adopted, since a
/// reserved name is Bynk's alone, and `Ok(None)` says so. A made queue answers the retention it was
/// made with: 14 days (D5), or (#4679, live check L6.1) the 1 day Workers Free allows when Cloudflare
/// refuses 14 with `100128`, asked once more and never by changing a queue's retention after it is
/// made. A refused create of a queue the account then lists was a race and is adopted too; any
/// other refusal is the deploy's failure, in Cloudflare's words. A queue this call made is waited
/// for until the account lists it, as a user queue is (#4098); the lag message keeps `{rerun}` for
/// the caller to fill in.
fn provision_event_queue(
    api: &dyn CloudflareApi,
    name: &str,
    visibility: crate::deploy::vectorize::Pacing,
) -> Result<Option<u64>, EventQueueFailed> {
    if queue_exists(api, name) {
        return Ok(None);
    }
    let mut retention = EVENT_QUEUE_RETENTION_SECONDS;
    let created = match api.event_queue_create(name, retention) {
        Err(e) if retention_out_of_range(&e) => {
            retention = FREE_PLAN_EVENT_QUEUE_RETENTION_SECONDS;
            api.event_queue_create(name, retention)
        }
        other => other,
    };
    match created {
        Ok(()) => {
            let slept =
                wait_for_queue(api, name, visibility, &mut std::thread::sleep).map_err(|e| {
                    EventQueueFailed {
                        made: Some(retention),
                        failure: DeployFailure::driver(e),
                    }
                })?;
            if let Some(note) =
                crate::deploy::visible::shown(&format!("the event queue `{name}`"), slept)
            {
                bynk_driver::emsg!("{note}");
            }
            Ok(Some(retention))
        }
        Err(e) if e.is_refusal() && matches!(api.queue_find(name), Ok(Some(_))) => Ok(None),
        Err(e) if retention_out_of_range(&e) => Err(EventQueueFailed {
            made: None,
            failure: DeployFailure::driver(format!(
                "could not create the event queue `{name}`: Cloudflare refused a message retention of {} (code {RETENTION_OUT_OF_RANGE}), so this account allows less than the 1 day Workers Free keeps, and Bynk has no shorter retention to ask for; check the account's Queues plan and limits in the Cloudflare dashboard, and report it if they allow 1 day: {e}",
                retention_words(retention)
            )),
        }),
        Err(e) => Err(EventQueueFailed {
            made: None,
            failure: DeployFailure::driver(format!(
                "could not create the event queue `{name}` with a message retention of {}: {e}",
                retention_words(retention)
            )),
        }),
    }
}

/// Whether Cloudflare refused a create's `message_retention_period` for the account's plan.
fn retention_out_of_range(e: &CloudflareError) -> bool {
    e.rest().is_some_and(|r| r.has_code(RETENTION_OUT_OF_RANGE))
}

/// A retention as the deploy says it.
fn retention_words(seconds: u64) -> String {
    match seconds {
        EVENT_QUEUE_RETENTION_SECONDS => "14 days".to_string(),
        FREE_PLAN_EVENT_QUEUE_RETENTION_SECONDS => "1 day".to_string(),
        other => format!("{other} seconds"),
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
        super::queue::backlog_verdict(
            api,
            &super::queue::BacklogOf {
                noun: "event queue",
                name: &name,
                undone: "events",
                command: "bynk deploy --prune --force --prune-backlog",
            },
            allow,
            &mut refused,
            &mut notes,
        )
    });
    // A kept delivery queue keeps its dead-letter queue: events that run out of retries while it
    // drains are headed for it, so deleting it now would lose them (bynk-bot's review of #4691).
    let kept: BTreeSet<&str> = orphans
        .event_queues
        .iter()
        .filter(|queue| !vetted.event_queues.contains(queue))
        .filter_map(|queue| queue.strip_prefix(EVENT_QUEUE_PREFIX))
        .collect();
    vetted.event_queues.retain(|queue| {
        let Some(rest) = queue.strip_prefix(EVENT_DEAD_LETTER_PREFIX) else {
            return true;
        };
        if !kept.contains(rest) {
            return true;
        }
        refused.push(format!(
            "the event dead-letter queue `{}` was kept because its delivery queue `{}` was: events that run out of retries while it drains are headed for it",
            physical(environment, queue),
            physical(environment, &format!("{EVENT_QUEUE_PREFIX}{rest}"))
        ));
        false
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

    /// #4751: a queue the ledger records but the account lacks (deleted out of band) is
    /// `create`, as the push makes it again; one the account holds stays `reuse`; an unread
    /// listing leaves what the ledger says.
    #[test]
    fn a_recorded_event_queue_the_account_lacks_is_planned_as_create() {
        struct Account(&'static [&'static str]);
        impl on_account::Listings for Account {
            fn names(
                &self,
                _kind: KindId,
                _jurisdiction: Option<&str>,
            ) -> Result<BTreeSet<String>, CloudflareError> {
                Ok(self.0.iter().map(|n| n.to_string()).collect())
            }
        }
        let line = |action| PlanEventQueue {
            action,
            queue: "bynk-ev-shop-onplaced-0123abcd".to_string(),
            role: "event delivery",
        };
        let listed = |recorded: &'static str| {
            let wanted = EventQueue::listing(&line(recorded)).expect("a recorded queue is listed");
            BTreeSet::from([wanted])
        };
        let checked = |held: &'static [&'static str], action| {
            let on = on_account::OnAccount::read(&listed(action), &Account(held));
            let mut queue = line(action);
            EventQueue::checked_against(&mut queue, "shop", &on, &mut Vec::new());
            queue.action
        };
        assert_eq!(checked(&[], "reuse"), "create", "deleted out of band");
        assert_eq!(
            checked(&["bynk-ev-shop-onplaced-0123abcd"], "reuse"),
            "reuse"
        );
        assert_eq!(
            checked(&["bynk-ev-shop-onplaced-0123abcd"], "create"),
            "reuse",
            "unrecorded but held is adopted"
        );
        assert_eq!(checked(&[], "create"), "create");
        let unread = on_account::OnAccount::default();
        let mut queue = line("reuse");
        EventQueue::checked_against(&mut queue, "shop", &unread, &mut Vec::new());
        assert_eq!(
            queue.action, "reuse",
            "an unread listing keeps the ledger's word"
        );
    }

    /// §7: an absent event queue is made with event delivery's 14-day retention, and one the
    /// account already has is adopted without a create.
    #[test]
    fn an_event_queue_is_made_with_fourteen_days_of_retention_or_adopted() {
        let mut made = false;
        let absent = Recording::new(move |op: &Op<'_>| {
            Ok::<_, CloudflareError>(
                if let Op::QueueInfo { .. } = op
                    && !made
                {
                    "absent".to_string()
                } else if let Op::EventQueueCreate { .. } = op {
                    made = true;
                    String::new()
                } else {
                    String::new()
                },
            )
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
            Ok::<_, CloudflareError>(if let Op::QueueInfo { .. } = op {
                "absent".to_string()
            } else {
                String::new()
            })
        });
        let failed =
            provision_event_queue(&api, "bynk-ev-shop-onplaced-0123abcd", NO_WAIT).unwrap_err();
        assert_eq!(failed.made, Some(EVENT_QUEUE_RETENTION_SECONDS));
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
        assert!(EventQueueChange::Provisioned(ev.clone(), None).apply(&mut lock, "default"));
        assert!(EventQueueChange::Provisioned(dl.clone(), None).apply(&mut lock, "default"));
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
        let api = Recording::new(|op: &Op<'_>| {
            if let Op::QueueConsumers { name } = op
                && name.contains("-ours-")
            {
                Ok::<_, CloudflareError>("c1=shop-jobs-staging".to_string())
            } else if let Op::QueueConsumers { .. } = op {
                Ok("c2=billing".to_string())
            } else {
                panic!("vetting only reads consumers, not {op:?}")
            }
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
        let reply = |op: &Op<'_>| {
            if let Op::QueueBacklog { name } = op
                && name.contains("-busy-")
            {
                Ok::<_, CloudflareError>("3 21".to_string())
            } else if let Op::QueueBacklog { .. } = op {
                Ok(String::new())
            } else {
                panic!("vetting reads only backlogs, not {op:?}")
            }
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

    /// bynk-bot's review of #4691: a delivery queue kept for its backlog keeps its dead-letter
    /// queue too, and a dead-letter queue of an idle delivery queue is still deleted.
    #[test]
    fn a_kept_delivery_queue_keeps_its_dead_letter_queue() {
        let api = Recording::new(|op: &Op<'_>| {
            if let Op::QueueBacklog { name } = op
                && name.starts_with("bynk-ev-shop-busy-")
            {
                Ok::<_, CloudflareError>("1 7".to_string())
            } else if let Op::QueueBacklog { .. } = op {
                Ok(String::new())
            } else {
                panic!("vetting reads only backlogs, not {op:?}")
            }
        });
        let orphans = Orphans {
            event_queues: names(&[
                "bynk-ev-shop-busy-0123abcd",
                "bynk-dl-shop-busy-0123abcd",
                "bynk-ev-shop-idle-0123abcd",
                "bynk-dl-shop-idle-0123abcd",
            ]),
            ..Orphans::default()
        };
        let (vetted, refused, _) = vet_event_queue_backlog(&api, "default", &orphans, false);
        assert_eq!(
            vetted.event_queues,
            ["bynk-ev-shop-idle-0123abcd", "bynk-dl-shop-idle-0123abcd"]
        );
        assert_eq!(refused.len(), 2, "{refused:?}");
        assert!(
            refused
                .iter()
                .any(|r| r.contains("dead-letter queue")
                    && r.contains("`bynk-dl-shop-busy-0123abcd`")),
            "{refused:?}"
        );
    }

    /// #4680: a backlog that cannot be read is not an empty one. The queue is refused, the reason
    /// names the token permission, and only `--prune-backlog` deletes it.
    #[test]
    fn an_unreadable_backlog_fails_closed_and_names_the_permission() {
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

    /// The coordinator's ruling for §7: a create Cloudflare refuses for any reason but the plan's
    /// retention range (#4679's `100128`) fails the deploy with Cloudflare's message, and is
    /// never retried.
    #[test]
    fn a_refused_event_queue_create_fails_with_cloudflares_message_and_no_retry() {
        let api = Recording::new(|op: &Op<'_>| {
            if let Op::EventQueueCreate { .. } = op {
                Err(crate::cloudflare::RestError::answered(
                "POST",
                "/queues",
                400,
                r#"[{"code":11010,"message":"message_retention_period exceeds the plan's limit"}]"#,
            )
            .into())
            } else {
                Ok::<_, CloudflareError>("absent".to_string())
            }
        });
        let failed =
            provision_event_queue(&api, "bynk-ev-shop-onplaced-0123abcd", NO_WAIT).unwrap_err();
        assert_eq!(failed.made, None);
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

    /// #4679 (live check L6.1): Workers Free refuses 14 days with `100128`. The create is asked
    /// once more with the 1 day Free allows, and the made queue answers that retention.
    #[test]
    fn a_free_plan_refusal_of_fourteen_days_is_made_with_one_day() {
        let mut made = false;
        let api = Recording::new(move |op: &Op<'_>| {
            if let Op::QueueInfo { .. } = op
                && !made
            {
                Ok::<_, CloudflareError>("absent".to_string())
            } else if let Op::EventQueueCreate {
                retention_seconds: 1_209_600,
                ..
            } = op
            {
                Err(free_plan_refusal())
            } else if let Op::EventQueueCreate { .. } = op {
                made = true;
                Ok(String::new())
            } else {
                Ok(String::new())
            }
        });
        let made = provision_event_queue(&api, "bynk-ev-shop-onplaced-0123abcd", NO_WAIT).unwrap();
        assert_eq!(made, Some(86_400));
        assert_eq!(
            api.calls(),
            [
                "queues info bynk-ev-shop-onplaced-0123abcd",
                "queues create bynk-ev-shop-onplaced-0123abcd --message-retention-period-secs 1209600",
                "queues create bynk-ev-shop-onplaced-0123abcd --message-retention-period-secs 86400",
                "queues info bynk-ev-shop-onplaced-0123abcd",
            ]
        );
    }

    /// #4679: a `100128` for the 1 day too is the deploy's failure, said in Bynk's words with
    /// Cloudflare's, and nothing is asked a third time.
    #[test]
    fn a_refusal_of_one_day_too_fails_readably() {
        let api = Recording::new(|op: &Op<'_>| {
            if let Op::EventQueueCreate { .. } = op {
                Err(free_plan_refusal())
            } else {
                Ok::<_, CloudflareError>("absent".to_string())
            }
        });
        let failed =
            provision_event_queue(&api, "bynk-ev-shop-onplaced-0123abcd", NO_WAIT).unwrap_err();
        assert_eq!(failed.made, None);
        let message = failed.failure.message;
        assert!(
            message.contains("Cloudflare refused a message retention of 1 day (code 100128)"),
            "{message}"
        );
        assert!(
            message.contains("must be between 60 and 86400 seconds"),
            "{message}"
        );
        let creates = api.calls().iter().filter(|c| c.contains("create")).count();
        assert_eq!(creates, 2, "{:?}", api.calls());
    }

    /// #4679 and bynk-bot's review of #4685: the step notes Workers Free's 1 day once when it makes
    /// a queue with it, and a later deploy of a queue the ledger records at 1 day says, once,
    /// that it keeps it.
    #[test]
    fn the_step_notes_one_day_when_it_makes_it_and_when_a_queue_keeps_it() {
        let ev = "bynk-ev-shop-onplaced-0123abcd".to_string();
        let dl = "bynk-dl-shop-onplaced-0123abcd".to_string();
        let resources = project(vec![(
            "shop",
            Resources::default().event_queues(&[&ev, &dl]),
        )]);
        let step = EventQueueStep {
            declared: &resources["shop"],
        };
        let apply = |api: &Recording, lock: &DeployLock| {
            EventQueue::apply(
                &StepCx {
                    environment: "default",
                    worker: "shop",
                    project: &resources,
                    lock,
                    live: (),
                    tools: Tools {
                        api,
                        project_root: std::path::Path::new("/nonexistent"),
                        visibility: NO_WAIT,
                    },
                },
                &step,
            )
            .expect("the step runs")
        };
        // On Free: both queues are made with 1 day, and the note is said once.
        let mut made = BTreeSet::new();
        let free = Recording::new(move |op: &Op<'_>| {
            if let Op::QueueInfo { name } = op
                && !made.contains(*name)
            {
                Ok::<_, CloudflareError>("absent".to_string())
            } else if let Op::EventQueueCreate {
                retention_seconds: 1_209_600,
                ..
            } = op
            {
                Err(free_plan_refusal())
            } else if let Op::EventQueueCreate { name, .. } = op {
                made.insert(name.to_string());
                Ok(String::new())
            } else {
                Ok(String::new())
            }
        });
        let done = apply(&free, &DeployLock::default());
        assert!(done.stopped.is_none(), "{:?}", done.stopped);
        assert_eq!(
            done.notes,
            [Notice::Plain(FREE_PLAN_RETENTION_NOTE.to_string())]
        );
        let mut lock = DeployLock::default();
        for commit in done.commits {
            for change in commit.changes {
                change.apply(&mut lock, "default");
            }
        }
        assert_eq!(
            lock.environments["default"].event_queue_retention,
            BTreeMap::from([(dl.clone(), 86_400), (ev.clone(), 86_400)])
        );
        // A later deploy finds both on the account and says, once, that they keep 1 day.
        let present = Recording::new(|_: &Op<'_>| Ok::<_, CloudflareError>(String::new()));
        let later = apply(&present, &lock);
        assert_eq!(later.notes, [Notice::Plain(KEPT_ONE_DAY_NOTE.to_string())]);
        // A queue the ledger records at no retention says nothing.
        let fresh = apply(&present, &DeployLock::default());
        assert!(fresh.notes.is_empty(), "{:?}", fresh.notes);
    }

    /// #4679: the retention a made queue was made with is recorded, and forgotten with it.
    #[test]
    fn the_retention_a_queue_was_made_with_is_recorded() {
        let mut lock = DeployLock::default();
        let q = "bynk-ev-shop-onplaced-0123abcd".to_string();
        assert!(EventQueueChange::Provisioned(q.clone(), Some(86_400)).apply(&mut lock, "default"));
        assert_eq!(
            lock.environments["default"].event_queue_retention,
            BTreeMap::from([(q.clone(), 86_400)])
        );
        // Recording the same again changes nothing.
        assert!(
            !EventQueueChange::Provisioned(q.clone(), Some(86_400)).apply(&mut lock, "default")
        );
        assert!(EventQueueChange::Forget(q).apply(&mut lock, "default"));
        assert!(
            lock.environments["default"]
                .event_queue_retention
                .is_empty()
        );
    }

    /// #4679: a stub of the account's Queues API over HTTP. `max_retention` is the longest
    /// retention the plan allows (Workers Free's 86400, or Paid's 1209600): a create asking for
    /// more is refused as Cloudflare refuses it (400 `100128`), and a create within it makes the
    /// queue, which every later listing shows. Each request is logged with its body.
    fn queues_stub(max_retention: u64) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = log.clone();
        std::thread::spawn(move || {
            let mut made: Option<String> = None;
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let request: Vec<&str> = line.split_whitespace().take(2).collect();
                let (method, path) = (request[0].to_string(), request[1].to_string());
                let mut length = 0usize;
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                    if let Some(n) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; length];
                let _ = reader.read_exact(&mut body);
                let body = String::from_utf8_lossy(&body).to_string();
                seen.lock()
                    .unwrap()
                    .push(format!("{method} {path} {body}").trim().to_string());
                let (status, answer) = match method.as_str() {
                    "POST" => {
                        let asked: serde_json::Value = serde_json::from_str(&body).unwrap();
                        let retention = asked["settings"]["message_retention_period"]
                            .as_u64()
                            .unwrap();
                        if retention > max_retention {
                            (
                                400,
                                r#"{"success":false,"errors":[{"code":100128,"message":"message_retention_period must be between 60 and 86400 seconds"}],"result":null}"#.to_string(),
                            )
                        } else {
                            made = asked["queue_name"].as_str().map(str::to_string);
                            (
                                200,
                                r#"{"success":true,"errors":[],"result":{"queue_id":"4e5f6a7b"}}"#
                                    .to_string(),
                            )
                        }
                    }
                    _ => {
                        let listed = made
                            .as_ref()
                            .map(|q| format!(r#"{{"queue_id":"4e5f6a7b","queue_name":"{q}"}}"#))
                            .unwrap_or_default();
                        (
                            200,
                            format!(
                                r#"{{"success":true,"result":[{listed}],"result_info":{{"page":1,"per_page":100,"total_pages":1}}}}"#
                            ),
                        )
                    }
                };
                let mut stream = stream;
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            }
        });
        (base, log)
    }

    /// The account the stub at `base` serves.
    fn stub_account(base: String, root: &std::path::Path) -> crate::cloudflare::Account<'_> {
        crate::cloudflare::Account::with_rest(
            crate::cloudflare::Wrangler::scripted("echo \"wrangler ran: $*\" >&2; exit 1", root),
            crate::cloudflare::rest::tests::rest(base),
        )
    }

    /// The POSTs the stub was sent, by the retention each asked for.
    fn asked(log: &std::sync::Mutex<Vec<String>>) -> Vec<u64> {
        log.lock()
            .unwrap()
            .iter()
            .filter(|l| l.starts_with("POST "))
            .map(|l| {
                let body: serde_json::Value =
                    serde_json::from_str(l.splitn(3, ' ').nth(2).unwrap()).unwrap();
                body["settings"]["message_retention_period"]
                    .as_u64()
                    .unwrap()
            })
            .collect()
    }

    /// #4679 over HTTP, Workers Free: 14 days is refused with `100128`, and the queue is made
    /// with 1 day by a second create; no `PATCH` is ever sent.
    #[test]
    fn over_rest_workers_free_refuses_fourteen_days_and_one_day_is_made() {
        let (base, log) = queues_stub(86_400);
        let root = std::env::temp_dir();
        let account = stub_account(base, &root);
        let made =
            provision_event_queue(&account, "bynk-ev-shop-onplaced-0123abcd", NO_WAIT).unwrap();
        assert_eq!(made, Some(86_400));
        assert_eq!(asked(&log), [1_209_600, 86_400]);
        assert!(
            !log.lock().unwrap().iter().any(|l| l.starts_with("PATCH ")),
            "{:?}",
            log.lock().unwrap()
        );
    }

    /// #4679 over HTTP, a Paid-style account: 14 days is accepted at the first create.
    #[test]
    fn over_rest_a_paid_account_takes_fourteen_days() {
        let (base, log) = queues_stub(1_209_600);
        let root = std::env::temp_dir();
        let account = stub_account(base, &root);
        let made =
            provision_event_queue(&account, "bynk-ev-shop-onplaced-0123abcd", NO_WAIT).unwrap();
        assert_eq!(made, Some(1_209_600));
        assert_eq!(asked(&log), [1_209_600]);
    }

    /// Cloudflare's answer to 14 days on Workers Free (L6.1).
    fn free_plan_refusal() -> CloudflareError {
        crate::cloudflare::RestError::answered(
            "POST",
            "/queues",
            400,
            r#"[{"code":100128,"message":"message_retention_period must be between 60 and 86400 seconds"}]"#,
        )
        .into()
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
