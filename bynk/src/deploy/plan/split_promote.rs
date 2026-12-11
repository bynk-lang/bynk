//! #5130 (slice 3b-2): the plan of `bynk deploy --promote` (`design/tracks/gradual-deployments.md`
//! §8.1 steps 2 and 3): for each Worker in the run, an open split the ledger records and the
//! account has, judged again with the stable leaving. Nothing is built or uploaded: the candidate
//! is the version already on the account, and its facts are read from it.

use std::collections::{BTreeMap, BTreeSet};

use crate::cloudflare::CloudflareError;
use crate::deploy::Deployment;
use crate::deploy::config::deployed_worker_name;
use crate::deploy::facts::Facts;
use crate::deploy::plan::Entry;
use crate::deploy::split_checks::{self, AccountState, Run, Sides};

use super::split_edges::{self, Side};
use super::split_plan::{Cx, Report, SplitReads};
use super::splits::{PlanSplit, Planned};

/// The plan of `--promote` for every Worker in `cx.order`, against `reads` (or the reason there
/// are none). A Worker with no open split is `bynk.split.none`; one the ledger does not record,
/// or whose account state does not match it, is refused as `unrecorded` or `ledger_stale`.
pub(super) fn plan_promote(
    cx: &Cx<'_>,
    reads: Result<&dyn SplitReads, &CloudflareError>,
) -> Report {
    let mut report = Report::default();
    let none = BTreeSet::new();
    let mut serving = split_edges::Served::new();
    let mut promoted = BTreeSet::new();
    // Workers with no split anywhere: `none` for each, unless the run promotes others.
    let mut without_split = BTreeSet::new();
    for worker in cx.order {
        let Some(declared) = cx.resources.get(worker) else {
            continue;
        };
        let name = deployed_worker_name(cx.environment, worker);
        let ledger = cx.lock.splits(cx.environment).get(worker);
        let newest: Result<Option<Deployment>, String> = match reads {
            Ok(reads) => reads
                .deployments(&name)
                .map(|d| d.into_iter().next())
                .map_err(|e| format!("could not read `{name}`'s deployments ({e})")),
            Err(_) => Ok(None),
        };
        if let (Ok(_), Err(why)) = (&reads, &newest) {
            report.refusals.push(
                Entry::new(
                    "bynk.split.no_stable",
                    format!("no stable version could be established: {why}"),
                )
                .with("worker", name.as_str()),
            );
            continue;
        }
        let newest = newest.unwrap_or(None);
        let facts_of = |version: &str| -> Option<Facts> {
            reads
                .ok()?
                .version_facts(&name, version)
                .ok()
                .flatten()
                .and_then(|text| Facts::decode(&text))
        };
        let stable = ledger.and_then(|l| facts_of(&l.stable));
        let candidate = ledger.and_then(|l| facts_of(&l.candidate));
        let mut applied = BTreeMap::new();
        if let (Some(candidate), Ok(reads)) = (&candidate, reads) {
            for binding in candidate.migrations.keys() {
                if let Some(Ok(done)) = candidate
                    .ids
                    .get(binding)
                    .map(|database| reads.applied_migrations(database))
                {
                    applied.insert(binding.clone(), done);
                }
            }
        }
        let run = Run {
            worker: &name,
            credentials: reads.is_ok(),
            wrangler_ok: true,
            secret_changes: &[],
            secrets_unreadable: false,
            would_create: &[],
            agent_move_open: false,
            accepted_schema_ahead: &none,
            applied: &applied,
        };
        let state = match &newest {
            Some(deployment) => AccountState::Newest(deployment),
            None => AccountState::NotDeployed,
        };
        let verdict = split_checks::check_promote(
            &run,
            Sides {
                stable: stable.as_ref(),
                candidate: candidate.as_ref(),
            },
            state,
            ledger,
        );
        if ledger.is_none() {
            without_split.insert(name.clone());
        }
        report.refusals.extend(verdict.findings.refusals);
        report.warnings.extend(verdict.findings.warnings);
        if let (true, Some(split), Some(candidate)) = (verdict.promotes, ledger, &candidate) {
            // With the stable leaving, the candidate alone serves.
            serving.insert(
                worker.clone(),
                vec![{
                    let side = Side::of_facts("candidate", candidate);
                    match crate::deploy::split_accepts::built_with(cx.project_root, &split.accepts)
                    {
                        Some(built) => side.built_accepting(built),
                        None => side,
                    }
                }],
            );
            promoted.insert(worker.clone());
            // D11(a): a promote leaves the lock alone, and says so when the lock on disk lacks
            // what the split added (a checkout that never committed it). An unreadable lock is
            // said too: it may lack them.
            let missing = match crate::deploy::split_accepts::missing_from_lock(
                cx.project_root,
                &split.accepts,
            ) {
                Ok(missing) => missing,
                Err(why) => {
                    if !split.accepts.is_empty() {
                        report.warnings.push(
                            Entry::new(
                                crate::deploy::split_checks::code::LOCK_UNREADABLE,
                                format!(
                                    "bynk.contracts.lock could not be read ({why}), so it may lack the accepted contracts the split of {name} added: the promoted Worker answers its callers with them, but a build from this checkout would not"
                                ),
                            )
                            .with("worker", name.as_str()),
                        );
                    }
                    Vec::new()
                }
            };
            report.splits.push(
                PlanSplit::planned(
                    (name.clone(), super::split_plan::members(declared, worker)),
                    (split.stable.clone(), Some(split.candidate.clone())),
                    Planned::Promote {
                        percentage: split.percentage,
                    },
                )
                .with_lock_missing(super::splits::LockChange::of_hashes(missing)),
            );
        }
    }
    // §8.1: with no selector a run promotes every open split, so a Worker with none is passed
    // over (it was promoted by an earlier run, or never split) as long as some Worker promotes;
    // when none does, every `bynk.split.none` stands.
    if !promoted.is_empty() {
        report.refusals.retain(|e| {
            let worker = e.subject.get("worker").and_then(|w| w.as_str());
            !(e.code == "bynk.split.none" && worker.is_some_and(|w| without_split.contains(w)))
        });
    }
    // §6.2, again: every pair that can meet once the stable has left.
    for worker in cx.resources.keys() {
        if !serving.contains_key(worker)
            && let Some(sides) =
                split_edges::ledger_sides(cx.lock, cx.environment, worker, cx.project_root)
        {
            serving.insert(worker.clone(), sides);
        }
    }
    let lookup = |hash: &str| cx.lock.shape_of(hash);
    let found = split_edges::check_edges(
        (cx.resources, cx.environment),
        (&serving, &promoted),
        &lookup,
    );
    report.refusals.extend(found.refusals);
    report.warnings.extend(found.warnings);
    report
}
