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
//!   fit, as the `[env.<name>]` block and the Worker's queue entry name it. An environment whose
//!   names a Worker's entry would route to the wrong service is refused (#4662).
//! - **Pruned only with `--force`.** An orphaned event queue may still hold undelivered events,
//!   and the account's backlog count is not read yet (live check L6), so deleting one is asked
//!   for in so many words.

use super::*;
use bynk_project::environment::{
    EVENT_QUEUE_PREFIX, event_queue_misroutes, qualify_event_queue, reserved_queue_prefix,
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
    /// The queue, made or adopted by this run: Bynk's either way.
    Provisioned(String),
    /// The queue, deleted by `--prune --force`.
    Forget(String),
}

impl LedgerChange for EventQueueChange {
    fn apply(self, lock: &mut DeployLock, environment: &str) -> bool {
        match self {
            EventQueueChange::Provisioned(queue) => lock
                .environments
                .entry(environment.to_string())
                .or_default()
                .event_queues
                .insert(queue),
            EventQueueChange::Forget(queue) => {
                if let Some(env) = lock.environments.get_mut(environment) {
                    env.event_queues.remove(&queue);
                }
                true
            }
        }
    }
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

    /// An environment too long for an event queue's name, or one in which a Worker's queue entry
    /// would take a subscriber's batches for another's (#4662), is refused before anything is made.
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
        cx.env
            .event_queues
            .iter()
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
    /// its own write. Those made before a failure are recorded before it is returned.
    fn apply(
        cx: &StepCx<'_, '_, EventQueue>,
        step: &EventQueueStep<'_>,
    ) -> Result<Applied<EventQueue>, DeployFailure> {
        let mut applied = Applied::nothing();
        for queue in &step.declared.event_queues {
            let name = physical(cx.environment, queue);
            if let Err(failure) = provision_event_queue(cx.tools.api, &name) {
                return Ok(applied.stopping(failure));
            }
            applied = applied.with(Commit::recorded(
                EventQueueChange::Provisioned(queue.clone()),
                &format!("provisioned the event queue `{name}`"),
            ));
        }
        Ok(applied)
    }
}

/// A Worker's event queues' step: every event queue and event dead-letter queue it names.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EventQueueStep<'r> {
    pub(crate) declared: &'r Resources,
}

/// Make the event queue `name` unless the account has it: an existing one is adopted, since a
/// reserved name is Bynk's alone. A refused create of a queue the account then lists was a race
/// and is adopted too; any other refusal is the deploy's failure, in Cloudflare's words.
fn provision_event_queue(api: &dyn CloudflareApi, name: &str) -> Result<(), DeployFailure> {
    if queue_exists(api, name) {
        return Ok(());
    }
    match api.event_queue_create(name) {
        Ok(()) => Ok(()),
        Err(e) if e.is_refusal() && matches!(api.queue_find(name), Ok(Some(_))) => Ok(()),
        Err(e) => Err(DeployFailure::driver(format!(
            "could not create the event queue `{name}` with a 14-day message retention: {e}"
        ))),
    }
}

/// #3898 (3c): why `environment` cannot hold the project's event queues, or `None`: a name that
/// does not fit (the environment is too long), or (#4662) a Worker whose queue entry would route
/// one subscriber's batches to another, as only a contrived pair of names can make it.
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
        let routes: Vec<&str> = declared
            .event_queues
            .iter()
            .map(String::as_str)
            .filter(|queue| reserved_queue_prefix(queue) == Some(EVENT_QUEUE_PREFIX))
            .collect();
        if let Some((queue, taken)) = event_queue_misroutes(&routes, environment).first() {
            return Some(format!(
                "in environment `{environment}`, `{worker}`'s event queue `{}` would be read as `{taken}`'s, so its events would reach the wrong subscriber: rename one of the two subscribing services, or deploy to another environment",
                physical(environment, queue)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloudflare::fake::Recording;
    use crate::cloudflare::{CloudflareError, Op};
    use crate::deploy::config::tests::project;

    fn names(queues: &[&str]) -> Vec<String> {
        queues.iter().map(|q| q.to_string()).collect()
    }

    /// §7: an absent event queue is made with event delivery's 14-day retention, and one the
    /// account already has is adopted without a create.
    #[test]
    fn an_event_queue_is_made_with_fourteen_days_of_retention_or_adopted() {
        let absent = Recording::new(|op: &Op<'_>| {
            Ok::<_, CloudflareError>(match op {
                Op::QueueInfo { .. } => "absent".to_string(),
                _ => String::new(),
            })
        });
        provision_event_queue(&absent, "bynk-ev-shop-onplaced-0123abcd").unwrap();
        assert_eq!(
            absent.calls(),
            [
                "queues info bynk-ev-shop-onplaced-0123abcd",
                "queues create bynk-ev-shop-onplaced-0123abcd --message-retention-period-secs 1209600",
            ]
        );
        let present = Recording::new(|_: &Op<'_>| Ok::<_, CloudflareError>(String::new()));
        provision_event_queue(&present, "bynk-ev-shop-onplaced-0123abcd").unwrap();
        assert_eq!(
            present.calls(),
            ["queues info bynk-ev-shop-onplaced-0123abcd"]
        );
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
        let failure = provision_event_queue(&api, "bynk-ev-shop-onplaced-0123abcd").unwrap_err();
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

    /// An environment too long for an event queue's name, and (#4662) one in which a Worker's
    /// entry would take one subscriber's batches for another's, are refused by the plan.
    #[test]
    fn an_environment_that_cannot_hold_the_event_queues_is_refused() {
        let q = bynk_project::environment::event_queue_name("default", "shop", "OnPlaced").unwrap();
        let hash = q[q.len() - 8..].to_string();
        let longer = bynk_project::environment::event_queue_name(
            "default",
            "shop",
            &format!("OnPlaced_{hash}_x"),
        )
        .unwrap();
        let resources = BTreeMap::from([(
            "shop".to_string(),
            Resources::default().event_queues(&[&q, &longer]),
        )]);
        assert_eq!(event_queue_name_problem(&resources, "staging"), None);
        let long = "e".repeat(bynk_project::environment::EVENT_QUEUE_ENVIRONMENT_MAX + 1);
        let too_long = event_queue_name_problem(&resources, &long).unwrap();
        assert!(too_long.contains("too long"), "{too_long}");
        let tail = &longer[q.len() + 1..];
        let misrouted = event_queue_name_problem(&resources, tail).unwrap();
        assert!(misrouted.contains("wrong subscriber"), "{misrouted}");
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
