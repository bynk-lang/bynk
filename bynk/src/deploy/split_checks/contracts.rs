//! §6.2: contracts, every pair that can meet. With a split on either side of a service-binding
//! edge, a caller can meet either version of its callee (a call between Workers is a
//! service-binding `fetch`, routed by percentage unless the caller sets a version override), so
//! every (caller version, callee version) pair is checked with `check_call`.
//!
//! The callee accepts a caller's `X-Bynk-Contract` only when it is a hash that version provides
//! or one `bynk.contracts.lock` records it as accepting (#5284), so a pair whose hashes differ,
//! even one `check_call` calls compatible, is judged by who covers it (D11):
//!
//! - **stable caller, candidate callee**: passes. The candidate is built accepting what its
//!   stable callers were compiled against (`split_accepts`, D11(a));
//! - **candidate caller, stable callee**, with a candidate callee: not judged. The candidate
//!   caller is pinned to the candidate callee (the version-override header, D11(b)), so the pair
//!   does not occur; without a candidate callee it is refused as `contract_callee_fixed`, since a
//!   stable callee cannot learn a hash it was built without;
//! - **candidate caller, candidate callee**: passes when the hash is one a stable caller expects
//!   (the candidate accepts it) and is refused as `contract_not_accepted` otherwise.
//!
//! A breaking pair is refused as `contract_breaking`, and one whose shapes are not on record as
//! `contract_unknown`.
//!
//! A differing pair that is **already live** is left alone: when the stable caller and the stable
//! callee meet at a hash pair that differs (a callee deployed ahead of a lagging caller with
//! `--accept-compatible-skew`), the callee accepts that caller hash today, and a pair of the same
//! two hashes, however the versions are combined, sends the same request the account serves now. The
//! stable callee's accepted list is not recorded in the ledger or the deploy facts, and the
//! candidate's is not read here, so "the same hashes as the live pair" is as much as can be shown.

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
    /// What a candidate was **built** to accept beyond what it provides, as its split recorded it
    /// (context → service → hashes), for a candidate already built; `None` for one a run is about to
    /// build (the apply adds what its stable callers need) and for a stable version.
    pub(crate) accepts: Option<&'a crate::deploy::ledger::Accepts>,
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
/// compatible one nothing covers (`contract_callee_fixed`, `contract_not_accepted`; see the module
/// docs) and one whose shapes are not on record (`contract_unknown`: silence is not a verdict). An
/// identical pair, one a split covers, or one with the hashes the stable versions already meet at,
/// passes. `shape` looks a contract hash up in the ledger's filed shapes.
pub(crate) fn check_pair(
    edge: ContractCheck<'_>,
    callers: &[Version<'_>],
    callees: &[Version<'_>],
    shape: &dyn Fn(&str) -> Option<ServiceShape>,
) -> Findings {
    let mut findings = Findings::default();
    let mut seen = BTreeSet::new();
    let stable_caller = callers.iter().find(|v| v.label == "stable");
    let stable_callee = callees.iter().find(|v| v.label == "stable");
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
                // D11(b): with a candidate callee, a candidate caller is pinned to it (the
                // override header, set when it is uploaded), so it never meets the stable
                // callee: the pair does not occur and is not judged.
                if caller.label == "candidate"
                    && callee.label == "stable"
                    && callees.iter().any(|v| v.label == "candidate")
                {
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
                        } else if caller.label == "stable"
                            && callee.label == "candidate"
                            && !built_without(callee, edge.dependency, service, expected)
                        {
                            // D11(a): the candidate callee is built accepting what its stable
                            // callers were compiled against (`split_accepts`), so this pair passes
                            // the callee's run-time check. The invariant that keeps the two in step:
                            // this branch is reached only after both shapes were found by hash
                            // (`shape(expected)` and `shape(provided)` above), the apply adds the
                            // caller's hash from the ledger's recorded `expects` (the same hash,
                            // filed under the same ledger shape table) and `split_accepts::wanted`
                            // skips a hash only when its shape is not filed, which is the case that
                            // is refused above as `contract_unknown`. A disagreement would surface
                            // at the apply as a candidate built without the accept, and the
                            // `gates.rs` skew filter would then refuse the split's skew.
                        } else if caller.label == "stable"
                            && callee.label == "candidate"
                            && live_pair(stable_caller, stable_callee, edge.dependency, service)
                                != Some((expected.as_str(), provided.as_str()))
                        {
                            // The candidate callee was built before this stable caller expected
                            // `expected` (it was deployed since): it does not accept it, so every call
                            // from the caller that reaches the candidate fails at run time.
                            findings.refuse(entry(
                                code::CONTRACT_NOT_ACCEPTED,
                                format!(
                                    "is not accepted by the callee's candidate ({}): it was built before this caller expected that contract, so the stable caller's calls that reach it would fail with a contract mismatch even though the change is compatible. Revert the callee's split and split it again, so its candidate is built accepting the caller",
                                    verdict.lines().join("; ")
                                ),
                            ));
                        } else if caller.label == "candidate" && callee.label == "candidate" {
                            // The candidate callee accepts what its candidate caller expects only
                            // when that is what a stable caller expects (the hash the candidate was
                            // built to accept) or what it provides itself.
                            if stable_caller.and_then(|c| c.expects.get(edge.dependency)?.get(service))
                                != Some(expected)
                            {
                                findings.refuse(entry(
                                    code::CONTRACT_NOT_ACCEPTED,
                                    format!(
                                        "is not provided or accepted by the callee's candidate ({}). The candidate callee was built before this caller's candidate, against a different contract, so a call from one to the other would fail with a contract mismatch even though the change is compatible: revert the callee's split and split both again, so the two are built together",
                                        verdict.lines().join("; ")
                                    ),
                                ));
                            }
                        } else if live_pair(stable_caller, stable_callee, edge.dependency, service)
                            != Some((expected.as_str(), provided.as_str()))
                        {
                            // A candidate caller against a stable callee, with no candidate callee
                            // to pin it to: the stable callee cannot learn a hash it was built
                            // without, so every call across the pair would fail.
                            findings.refuse(entry(
                                code::CONTRACT_CALLEE_FIXED,
                                format!(
                                    "differs between these versions ({}), and the callee is not split. The check a callee makes at run time is exact: it accepts a caller's hash only if it provides it or the contracts lock records it as accepted, and a callee already serving cannot learn a hash it was built without, so the candidate caller's calls to it would fail with a contract mismatch even though the change is compatible. Split the callee in the same run (a project-wide `bynk deploy --percentage` does, callee first), or deploy it first with an ordinary `bynk deploy` (`--accept-compatible-skew` if callers lag behind)",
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

/// Whether `callee`, a candidate already built, was built **without** accepting `expected` for
/// `service` of `dependency`: its recorded accepts are known and do not name it.
fn built_without(callee: &Version<'_>, dependency: &str, service: &str, expected: &str) -> bool {
    callee.accepts.is_some_and(|accepts| {
        !accepts
            .get(dependency)
            .and_then(|services| services.get(service))
            .is_some_and(|hashes| hashes.iter().any(|h| h == expected))
    })
}

/// The hashes the stable caller and the stable callee meet at for `service`: what the account
/// serves today, so a pair of the same two hashes adds no new mismatch.
fn live_pair<'a>(
    caller: Option<&Version<'a>>,
    callee: Option<&Version<'a>>,
    dependency: &str,
    service: &str,
) -> Option<(&'a str, &'a str)> {
    let expected = caller?.expects.get(dependency)?.get(service)?;
    let provided = callee?.provides.get(service)?;
    Some((expected.as_str(), provided.as_str()))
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
