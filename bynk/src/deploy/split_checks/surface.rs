//! §6.1: the audited surface. A Worker splits only if every construct it deploys is one whose
//! behaviour under two concurrent versions is understood; the list is closed and everything else
//! is "unsupported until audited", so a construct nobody has audited is refused by default
//! (ADR "A Worker splits only on an audited surface").

use crate::deploy::config::Resources;
use crate::deploy::plan::Entry;

use super::{Findings, Run, Sides, code};

/// The audited set, by name: the constructs a Worker may carry and still split. It is the whole
/// of what is allowed. An agent or a cron is allowed only while its shape or schedule is
/// unchanged (checked beside this, in `check_facts` and below), and a cron warns.
pub(crate) const AUDITED_SURFACE: &[&str] = &[
    "http routes",
    "on call services",
    "service bindings",
    "kv namespaces",
    "r2 buckets",
    "d1 databases",
    "rate-limit namespaces",
    "agents (class set, schema, layout and surface unchanged)",
    "cron triggers (set unchanged)",
];

/// The refusals of constructs outside [`AUDITED_SURFACE`] the candidate declares, the
/// changed-or-unknown trigger set, and the cron warning.
pub(crate) fn check_surface(run: &Run<'_>, declared: &Resources, sides: Sides<'_>) -> Findings {
    let mut findings = Findings::default();
    // #5733: an instance's alarm runs on whichever version Cloudflare picks, so a timer one version
    // scheduled can fall to a version that does not have it.
    let timers = [sides.stable, sides.candidate]
        .into_iter()
        .flatten()
        .any(|side| !side.agent_timers.is_empty())
        .then_some("an agent with timers");
    for construct in unsupported(declared).into_iter().chain(timers) {
        findings.refuse(
            Entry::new(
                code::UNSUPPORTED_SURFACE,
                format!(
                    "the Worker has {construct}, which a gradual deployment does not support yet (behaviour under two concurrent versions is not audited): deploy it with an ordinary `bynk deploy`"
                ),
            )
            .with("worker", run.worker)
            .with("construct", construct),
        );
    }
    let (Some(stable), Some(candidate)) = (sides.stable, sides.candidate) else {
        return findings;
    };
    match (trigger_set(stable), trigger_set(candidate)) {
        (Some(was), Some(now)) if was == now => {
            if !now.crons.is_empty() {
                findings.warn(
                    Entry::new(
                        code::CRON_BOTH_VERSIONS,
                        "both versions will run scheduled work during the split, each firing on whichever version the percentages pick: a job that must run on one build alone should not be split",
                    )
                    .with("worker", run.worker)
                    .with("crons", now.crons.clone()),
                );
            }
        }
        (Some(was), Some(now)) => {
            let changed: Vec<&str> = [
                ("crons", was.crons != now.crons),
                ("routes", was.routes != now.routes),
                ("custom domains", was.custom_domains != now.custom_domains),
            ]
            .into_iter()
            .filter(|(_, differs)| *differs)
            .map(|(kind, _)| kind)
            .collect();
            findings.refuse(
                Entry::new(
                    code::UNSUPPORTED_SURFACE,
                    format!(
                        "the Worker's trigger set differs from the stable's ({}): `versions upload` does not apply triggers, so the candidate could not own them; deploy it with an ordinary `bynk deploy`",
                        changed.join(", ")
                    ),
                )
                .with("worker", run.worker)
                .with("construct", "changed trigger set")
                .with("changed", changed),
            );
        }
        (was, now) => {
            // Name every side that records none, so one redeploy of each clears it.
            let unrecorded: Vec<&str> = [("stable", was), ("candidate", now)]
                .into_iter()
                .filter(|(_, set)| set.is_none())
                .map(|(side, _)| side)
                .collect();
            findings.refuse(
                Entry::new(
                    code::TRIGGER_SET_UNKNOWN,
                    format!(
                        "the {} version records no trigger set, so a changed one cannot be ruled out: one ordinary `bynk deploy` records it, then split",
                        unrecorded.join(" and the ")
                    ),
                )
                .with("worker", run.worker)
                .with("sides", unrecorded),
            );
        }
    }
    findings
}

/// A version's trigger set: its crons, routes and custom domains, each a sorted set so a reordered
/// manifest is no change. `None` when any of the three is unrecorded.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TriggerSet {
    crons: Vec<String>,
    routes: Vec<String>,
    custom_domains: Vec<String>,
}

fn trigger_set(facts: &crate::deploy::facts::Facts) -> Option<TriggerSet> {
    let sorted = |list: &Option<Vec<String>>| {
        list.as_ref().map(|list| {
            let mut list = list.clone();
            list.sort();
            list.dedup();
            list
        })
    };
    Some(TriggerSet {
        crons: sorted(&facts.crons)?,
        routes: sorted(&facts.routes)?,
        custom_domains: sorted(&facts.custom_domains)?,
    })
}

/// The constructs the candidate declares that are not on the audited list, by name.
fn unsupported(d: &Resources) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut when = |present: bool, construct: &'static str| {
        if present {
            out.push(construct);
        }
    };
    when(!d.queues.is_empty(), "a queue consumer");
    when(
        !d.consumed_event_queues.is_empty(),
        "an event subscriber (a queue consumer)",
    );
    when(
        !d.event_sends.is_empty(),
        "an event publisher (an agent's outbox, or events published on a queue)",
    );
    when(!d.producer_queues.is_empty(), "a queue producer");
    when(
        !d.email_addresses.is_empty() || !d.email_source.is_empty(),
        "an email handler",
    );
    when(!d.email_senders.is_empty(), "an email sending binding");
    when(!d.containers.is_empty(), "a container");
    when(d.static_assets, "a static-assets binding");
    when(!d.hyperdrive.is_empty(), "a Hyperdrive binding");
    when(!d.vectorize_indexes.is_empty(), "a Vectorize binding");
    when(!d.ai_search.is_empty(), "an AI Search binding");
    when(
        !d.mtls_certificates.is_empty(),
        "an mTLS certificate binding",
    );
    when(!d.stored_secrets.is_empty(), "a stored-secret binding");
    when(!d.analytics_datasets.is_empty(), "an Analytics binding");
    out
}
