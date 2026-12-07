//! §6.3: what the two versions' deploy facts say about whether they can run side by side.

use std::collections::BTreeSet;

use crate::deploy::facts::Facts;
use crate::deploy::plan::Entry;

use super::{Findings, Run, Sides, code};

/// Every check that compares the stable's facts with the candidate's.
///
/// A side with no readable facts is `bynk.split.facts_missing` and the comparisons that need it
/// are not made: an unknown is a refusal, never a pass.
pub(crate) fn check_facts(run: &Run<'_>, sides: Sides<'_>) -> Findings {
    let mut findings = Findings::default();
    let worker = run.worker;
    let missing = |side: &str| {
        Entry::new(
            code::FACTS_MISSING,
            format!(
                "the {side} version records no readable deploy facts (a version from before they were recorded, or one too large to carry them): redeploy normally"
            ),
        )
        .with("worker", worker)
        .with("side", side)
    };
    if sides.stable.is_none() {
        findings.refuse(missing("stable"));
    }
    if sides.candidate.is_none() {
        findings.refuse(missing("candidate"));
    }
    if let (Some(stable), Some(candidate)) = (sides.stable, sides.candidate) {
        agents(worker, stable, candidate, &mut findings);
        if stable.classes != candidate.classes {
            findings.refuse(
                Entry::new(
                    code::CLASSES_CHANGED,
                    "the Durable Object class set differs: `versions upload` cannot carry a lifecycle change; deploy it alone with an ordinary `bynk deploy`",
                )
                .with("worker", worker)
                .with("stable", stable.classes.clone())
                .with("candidate", candidate.classes.clone()),
            );
        }
        if stable.contexts != candidate.contexts {
            findings.refuse(
                Entry::new(
                    code::MEMBERSHIP_CHANGED,
                    "the group's members differ (a context moved in or out): deploy it with an ordinary `bynk deploy`",
                )
                .with("worker", worker)
                .with("stable", stable.contexts.clone())
                .with("candidate", candidate.contexts.clone()),
            );
        }
        resources(run, stable, candidate, &mut findings);
        migrations(run, stable, candidate, &mut findings);
    }
    if !run.secret_changes.is_empty() || run.secrets_unreadable {
        let why = if run.secrets_unreadable {
            "the Worker's secrets could not be read, so whether the run would set one cannot be checked"
        } else {
            "the run would set, rotate or delete a secret on a Worker that has or is about to have a split"
        };
        findings.refuse(
            Entry::new(
                code::SECRETS,
                format!(
                    "{why}; Cloudflare refuses a plain `secret put` while a split is open: finish the split first, or set the secret with an ordinary `bynk deploy`"
                ),
            )
            .with("worker", worker)
            .with("secrets", run.secret_changes.to_vec())
            .with("unreadable", run.secrets_unreadable),
        );
    }
    findings
}

/// What a promote judges again with the stable leaving (§8.1 step 3): both versions' facts must be
/// readable, and the candidate's resource ids and D1 migrations (against what the account has
/// applied) are checked as for a start. A promote sets no secret, so none is checked.
pub(crate) fn check_promotion_facts(run: &Run<'_>, sides: Sides<'_>) -> Findings {
    let mut findings = Findings::default();
    let missing = |side: &str| {
        Entry::new(
            code::FACTS_MISSING,
            format!(
                "the {side} version records no readable deploy facts, so promoting it cannot be checked"
            ),
        )
        .with("worker", run.worker)
        .with("side", side)
    };
    if sides.stable.is_none() {
        findings.refuse(missing("stable"));
    }
    if sides.candidate.is_none() {
        findings.refuse(missing("candidate"));
    }
    if let (Some(stable), Some(candidate)) = (sides.stable, sides.candidate) {
        resources(run, stable, candidate, &mut findings);
        migrations(run, stable, candidate, &mut findings);
    }
    findings
}

/// Schema, layout and surface of each agent class.
fn agents(worker: &str, stable: &Facts, candidate: &Facts, findings: &mut Findings) {
    // A class on both sides whose schema version differs, or a storage layout that differs.
    let mut schema = Vec::new();
    for (class, was) in &stable.agents {
        if let Some(now) = candidate.agents.get(class)
            && was != now
        {
            schema.push(format!("{class} (schema {was} to {now})"));
        }
    }
    if stable.layout() != candidate.layout() {
        schema.push(format!(
            "storage layout {} to {}",
            stable.layout(),
            candidate.layout()
        ));
    }
    if !schema.is_empty() {
        findings.refuse(
            Entry::new(
                code::AGENT_SCHEMA,
                format!(
                    "the agent schema or storage layout differs ({}): an instance on one build would fault on the other's records; deploy it alone with an ordinary `bynk deploy`",
                    schema.join(", ")
                ),
            )
            .with("worker", worker),
        );
    }
    // Surface: a hash for every class either side declares, or it is unknown.
    let classes: BTreeSet<&String> = stable
        .agents
        .keys()
        .chain(candidate.agents.keys())
        .collect();
    let mut unknown = Vec::new();
    let mut changed = Vec::new();
    for class in classes {
        let (was, now) = (
            stable.agent_shapes.get(class),
            candidate.agent_shapes.get(class),
        );
        for (side, facts, hash) in [("stable", stable, was), ("candidate", candidate, now)] {
            if facts.agents.contains_key(class) && hash.is_none() {
                unknown.push(format!("{class} ({side})"));
            }
        }
        if let (Some(was), Some(now)) = (was, now)
            && was != now
        {
            changed.push(class.clone());
        }
    }
    if !unknown.is_empty() {
        findings.refuse(
            Entry::new(
                code::AGENT_SURFACE_UNKNOWN,
                format!(
                    "no agent surface hash is recorded for {}: one ordinary `bynk deploy` records it, then split",
                    unknown.join(", ")
                ),
            )
            .with("worker", worker)
            .with("classes", unknown),
        );
    }
    if !changed.is_empty() {
        findings.refuse(
            Entry::new(
                code::AGENT_SURFACE_CHANGED,
                format!(
                    "an agent's surface differs between the stable and the candidate ({}): two builds with different handlers would meet on one object; deploy it alone, or make the change in two releases",
                    changed.join(", ")
                ),
            )
            .with("worker", worker)
            .with("classes", changed),
        );
    }
}

/// A binding whose pushed id differs between the versions, or one the run would create.
fn resources(run: &Run<'_>, stable: &Facts, candidate: &Facts, findings: &mut Findings) {
    let bindings: BTreeSet<&String> = stable.ids.keys().chain(candidate.ids.keys()).collect();
    let mut changed: Vec<String> = bindings
        .into_iter()
        .filter(|b| stable.ids.get(*b) != candidate.ids.get(*b))
        .cloned()
        .collect();
    for created in run.would_create {
        if !changed.contains(created) {
            changed.push(created.clone());
        }
    }
    if !changed.is_empty() {
        changed.sort();
        findings.refuse(
            Entry::new(
                code::RESOURCE_CHANGED,
                format!(
                    "the candidate's resource id differs from the stable's, or the run would create one ({}): the stable would not have it",
                    changed.join(", ")
                ),
            )
            .with("worker", run.worker)
            .with("bindings", changed),
        );
    }
}

/// D1 migrations the candidate has that no database the stable also uses has applied.
fn migrations(run: &Run<'_>, stable: &Facts, candidate: &Facts, findings: &mut Findings) {
    let mut pending = Vec::new();
    for (binding, files) in &candidate.migrations {
        // Only a database the stable also uses can be hurt by a migration the stable never saw.
        if !stable.migrations.contains_key(binding) && !stable.ids.contains_key(binding) {
            continue;
        }
        if run.accepted_schema_ahead.contains(binding) {
            continue;
        }
        match run.applied.get(binding) {
            // The applied migrations could not be read: an unknown, so pending.
            None => pending.push(binding.clone()),
            Some(applied) => {
                if files.iter().any(|f| !applied.contains(f)) {
                    pending.push(binding.clone());
                }
            }
        }
    }
    for binding in pending {
        findings.refuse(
            Entry::new(
                code::MIGRATIONS_PENDING,
                format!(
                    "the candidate has D1 migrations not yet applied to `{binding}`, which the stable also uses (or they could not be read); migrations only move forward, so this applies them under the stable"
                ),
            )
            .with("worker", run.worker)
            .with("binding", binding.clone())
            .overridden_by(format!("--accept-schema-ahead {binding}")),
        );
    }
}
