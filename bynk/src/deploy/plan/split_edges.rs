//! #5130 (slice 3b-2): the four-way contract check over a project's service-binding edges
//! (`design/tracks/gradual-deployments.md` §6.2). For every edge with a split on either side, every
//! (caller version, callee version) pair that can meet is checked by `split_checks::check_pair`.
//! This gathers each Worker's versions that can serve: the stable and candidate of a Worker being
//! split, a recorded split's two versions, or the one live version.

use std::collections::{BTreeMap, BTreeSet};

use bynk_check::contract_compat::ServiceShape;

use crate::deploy::config::{Resources, deployed_worker_name};
use crate::deploy::facts::Facts;
use crate::deploy::ledger::{DeployLock, Expects};
use crate::deploy::plan::Entry;
use crate::deploy::split_checks::{ContractCheck, Findings, Version, check_foreign, check_pair};

/// One version of one Worker that can serve, as the contract check reads it.
#[derive(Debug, Clone, Default)]
pub(super) struct Side {
    pub(super) label: &'static str,
    pub(super) provides: BTreeMap<String, String>,
    pub(super) expects: Expects,
    /// What the Worker's foreign callers may call it at.
    pub(super) foreign: BTreeMap<String, BTreeMap<String, String>>,
    /// D11(a): what a candidate already built was built to accept (its split's recorded
    /// `accepts`); `None` for a stable and for a candidate a run is about to build.
    pub(super) accepts: Option<crate::deploy::ledger::Accepts>,
}

impl Side {
    pub(super) fn of_facts(label: &'static str, facts: &Facts) -> Side {
        Side {
            label,
            provides: facts.provides.clone(),
            expects: facts.expects.clone(),
            foreign: facts.foreign.clone(),
            accepts: None,
        }
    }

    /// This side, a candidate already built, with what it was built to accept.
    pub(super) fn built_accepting(mut self, accepts: crate::deploy::ledger::Accepts) -> Side {
        self.accepts = Some(accepts);
        self
    }
}

/// The versions that can serve, by Worker key. A Worker missing has no record to judge.
pub(super) type Served = BTreeMap<String, Vec<Side>>;

/// What the ledger says serves `worker`: its recorded split's two versions, or the one live
/// version; `None` when it records no contracts (a push from before they were recorded).
pub(super) fn ledger_sides(
    lock: &DeployLock,
    environment: &str,
    worker: &str,
    project_root: &std::path::Path,
) -> Option<Vec<Side>> {
    let (provides, expects) = lock.live_contract_record(environment, worker)?;
    let foreign = lock
        .live_foreign(environment, worker)
        .cloned()
        .unwrap_or_default();
    let stable = Side {
        label: "stable",
        provides: provides.clone(),
        expects: expects.clone(),
        foreign: foreign.clone(),
        accepts: None,
    };
    match lock.splits(environment).get(worker) {
        // A split record's contracts are left out of the ledger when empty, so an empty set beside
        // a stable that has some is "not recorded" (slice 4 writes them), never "provides nothing".
        Some(split)
            if (split.contracts.is_empty() && !provides.is_empty())
                || (split.expects.is_empty() && !expects.is_empty()) =>
        {
            None
        }
        Some(split) => Some(vec![
            stable,
            Side {
                label: "candidate",
                provides: split.contracts.clone(),
                expects: split.expects.clone(),
                foreign,
                // What a built candidate accepts is what its split added and what the lock held.
                accepts: (!split.is_pending())
                    .then(|| crate::deploy::split_accepts::built_with(project_root, &split.accepts))
                    .flatten(),
            },
        ]),
        None => Some(vec![stable]),
    }
}

fn versions_of(sides: &[Side]) -> Vec<Version<'_>> {
    sides
        .iter()
        .map(|s| Version {
            label: s.label,
            provides: &s.provides,
            expects: &s.expects,
            accepts: s.accepts.as_ref(),
        })
        .collect()
}

/// Every pair of versions that can meet across an edge with a split on either side. `shapes`
/// looks a contract hash up (the ledger's filed shapes, and the candidate build's own); `touched`
/// names the Workers a run changes.
pub(super) fn check_edges(
    (resources, environment): (&BTreeMap<String, Resources>, &str),
    (served, touched): (&Served, &BTreeSet<String>),
    shapes: &dyn Fn(&str) -> Option<ServiceShape>,
) -> Findings {
    let mut findings = Findings::default();
    // An edge is judged when a split is on either side, or an end is one the run changes (a
    // promote leaves one version, whose pairs with its peers are new).
    let split =
        |worker: &str| served.get(worker).is_some_and(|v| v.len() > 1) || touched.contains(worker);
    for (caller, caller_resources) in resources {
        for callee in &caller_resources.binds_to {
            let Some(callee_resources) = resources.get(callee) else {
                continue;
            };
            if !split(caller) && !split(callee) {
                continue;
            }
            let (caller_name, callee_name) = (
                deployed_worker_name(environment, caller),
                deployed_worker_name(environment, callee),
            );
            let (Some(callers), Some(callees)) = (served.get(caller), served.get(callee)) else {
                let missing = if served.contains_key(caller) {
                    callee
                } else {
                    caller
                };
                findings.refusals.push(
                    Entry::new(
                        "bynk.split.contract_unknown",
                        format!(
                            "{caller_name} calls {callee_name} and no contracts are recorded for {}, so the pair of versions that can meet cannot be judged",
                            deployed_worker_name(environment, missing)
                        ),
                    )
                    .with("caller", caller_name.as_str())
                    .with("callee", callee_name.as_str()),
                );
                continue;
            };
            let (caller_versions, callee_versions) = (versions_of(callers), versions_of(callees));
            let contexts: Vec<String> = if callee_resources.members.is_empty() {
                vec![bynk_project::paths::context_of_worker_dir(callee)]
            } else {
                callee_resources.members.clone()
            };
            for dependency in &contexts {
                findings.extend(check_pair(
                    ContractCheck {
                        caller: &caller_name,
                        callee: &callee_name,
                        dependency,
                    },
                    &caller_versions,
                    &callee_versions,
                    shapes,
                ));
            }
        }
    }
    // Foreign callers are not split: each is checked against every version of the callee.
    for (worker, sides) in served {
        if sides.len() < 2 {
            continue;
        }
        let Some(stable) = sides.first() else {
            continue;
        };
        if stable.foreign.is_empty() {
            continue;
        }
        findings.extend(check_foreign(
            &deployed_worker_name(environment, worker),
            &stable.foreign,
            &versions_of(sides),
        ));
    }
    findings
}
