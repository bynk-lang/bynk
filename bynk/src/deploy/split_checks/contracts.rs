//! §6.2: contracts, every pair that can meet. With a split on either side of a service-binding
//! edge, a caller's candidate may call a callee's stable (a call between Workers is a
//! service-binding `fetch`, and nothing here pins the callee's version), so every (caller version,
//! callee version) pair is checked with `check_call`.
//!
//! A pair must have the **identical** hash, even one `check_call` calls compatible (#5284): the
//! callee accepts a caller's `X-Bynk-Contract` only when it equals its own hash or one
//! `bynk.contracts.lock` records it as accepting (`--accept-compatible-skew`), and a split records
//! none, so a pair whose hashes differ fails every call that crosses it at run time. A compatible
//! change is therefore refused as `contract_changed`, a breaking one as `contract_breaking`, and one
//! whose shapes are not on record as `contract_unknown`.

use std::collections::BTreeSet;

use bynk_check::contract_compat::{ServiceShape, Verdict, check_call};

use crate::deploy::ledger::Expects;
use crate::deploy::plan::Entry;

use super::{Findings, code};

/// One version of one Worker that can serve: what it provides and what it was compiled against.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Version<'a> {
    /// `stable` or `candidate`, for the message.
    pub(crate) label: &'static str,
    /// Service → contract hash it provides.
    pub(crate) provides: &'a std::collections::BTreeMap<String, String>,
    /// Dependency → service → hash it was compiled against.
    pub(crate) expects: &'a Expects,
}

/// The two sides of one service-binding edge, by Worker name, with the callee's qualified
/// context as the caller names it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ContractCheck<'a> {
    pub(crate) caller: &'a str,
    pub(crate) callee: &'a str,
    /// The callee as the caller's `expects` names it (its qualified context).
    pub(crate) dependency: &'a str,
}

/// Every pair of `callers` x `callees` versions: refuse a breaking one (`contract_breaking`), a
/// compatible one whose hashes still differ (`contract_changed`) and one whose shapes are not on
/// record (`contract_unknown`: silence is not a verdict). Only an identical pair passes. `shape`
/// looks a contract hash up in the ledger's filed shapes.
pub(crate) fn check_pair(
    edge: ContractCheck<'_>,
    callers: &[Version<'_>],
    callees: &[Version<'_>],
    shape: &dyn Fn(&str) -> Option<ServiceShape>,
) -> Findings {
    let mut findings = Findings::default();
    let mut seen = BTreeSet::new();
    for caller in callers {
        let Some(wanted) = caller.expects.get(edge.dependency) else {
            continue;
        };
        for callee in callees {
            for (service, expected) in wanted {
                let provided = callee.provides.get(service);
                if provided == Some(expected) {
                    continue;
                }
                let pair = format!(
                    "{} {} against {} {}",
                    edge.caller, caller.label, edge.callee, callee.label
                );
                let key = (pair.clone(), service.clone());
                if !seen.insert(key) {
                    continue;
                }
                let entry = |code: &str, why: String| {
                    Entry::new(code, format!("{pair}: `{service}` {why}"))
                        .with("caller", edge.caller)
                        .with("callee", edge.callee)
                        .with("service", service.as_str())
                };
                let Some(provided) = provided else {
                    findings.refuse(entry(
                        code::CONTRACT_BREAKING,
                        "is called but the callee version does not provide it".into(),
                    ));
                    continue;
                };
                match (shape(expected), shape(provided)) {
                    (Some(caller_shape), Some(callee_shape)) => {
                        let verdict = check_call(&caller_shape, &callee_shape);
                        if verdict.verdict == Verdict::Breaking {
                            findings.refuse(entry(
                                code::CONTRACT_BREAKING,
                                format!(
                                    "is breaking between these versions ({})",
                                    verdict.lines().join("; ")
                                ),
                            ));
                        } else {
                            findings.refuse(entry(
                                code::CONTRACT_CHANGED,
                                format!(
                                    "differs between these versions ({}). The check a callee makes at run time is exact, so a call from one version to the other would fail with a contract mismatch even though the change is compatible; ship the contract change with an ordinary `bynk deploy` (`--accept-compatible-skew` if callers lag behind) and split changes that leave every contract the same. A fuller fix is tracked in #5284",
                                    verdict.lines().join("; ")
                                ),
                            ));
                        }
                    }
                    _ => findings.refuse(entry(
                        code::CONTRACT_UNKNOWN,
                        "differs between these versions and a contract shape is not on record, so compatibility cannot be shown".into(),
                    )),
                }
            }
        }
    }
    findings
}

/// Foreign callers (I4) against the callee's versions: `actor → service → hash` each may call at.
/// A foreign caller records no shape, so a hash that differs is unknown, never compatible.
pub(crate) fn check_foreign(
    callee: &str,
    foreign: &std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
    callees: &[Version<'_>],
) -> Findings {
    let mut findings = Findings::default();
    for (actor, services) in foreign {
        for version in callees {
            for (service, expected) in services {
                if version.provides.get(service) != Some(expected) {
                    findings.refuse(
                        Entry::new(
                            code::CONTRACT_UNKNOWN,
                            format!(
                                "foreign caller `{actor}` calls `{service}` at a contract the {} version of {callee} does not provide, and a foreign caller records no shape to compare",
                                version.label
                            ),
                        )
                        .with("caller", actor.as_str())
                        .with("callee", callee)
                        .with("service", service.as_str()),
                    );
                }
            }
        }
    }
    findings
}
