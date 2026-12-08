//! #5127: the gradual deployments a plan shows (`design/tracks/gradual-deployments.md` §4.3).
//!
//! Slice 1 shows only what the ledger records, so every entry is `state: "open"` from
//! `source: "ledger"`: the plan reads the ledger, and the account only when a later slice makes it
//! (ADR 1098). The `would_*` states belong to the slice that plans a split.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::deploy::config::Resources;
use crate::deploy::config::deployed_worker_name;
use crate::deploy::ledger::DeployLock;

/// One open split, as `bynk deploy --plan` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PlanSplit {
    /// The Worker by its deployed name, as the plan's `order` names it.
    worker: String,
    /// The contexts the Worker hosts (more than one for a group); empty when the project no
    /// longer declares the Worker.
    contexts: Vec<String>,
    /// `open` for a recorded split.
    state: &'static str,
    /// The Cloudflare version id serving `100 - percentage` of the traffic.
    stable: String,
    /// The Cloudflare version id serving `percentage` of the traffic; absent for a split that
    /// has not uploaded its candidate yet (`would_start`).
    #[serde(skip_serializing_if = "Option::is_none")]
    candidate: Option<String>,
    /// 0 to 99; 0 is "uploaded, not routed". For `would_start`, the share the run asks for.
    percentage: u8,
    /// `ledger`: what `bynk.deploy.lock` records, not what the account was read to say;
    /// `account`: what it was read to say.
    source: &'static str,
    /// `would_adjust` only: the percentage the run asks for.
    #[serde(skip_serializing_if = "Option::is_none")]
    requested: Option<u8>,
    /// `would_revert` only (`bynk revert --dry-run`, read from the account): whether the ledger
    /// records this very split. `false` when it records none, or another pair or share.
    #[serde(skip_serializing_if = "Option::is_none")]
    ledger_agrees: Option<bool>,
}

/// The splits `lock` records in `environment`, in Worker order.
pub(super) fn recorded(
    lock: &DeployLock,
    environment: &str,
    resources: &BTreeMap<String, Resources>,
) -> Vec<PlanSplit> {
    lock.splits(environment)
        .iter()
        .map(|(worker, split)| PlanSplit {
            worker: deployed_worker_name(environment, worker),
            contexts: resources.get(worker).map_or_else(Vec::new, |declared| {
                if declared.members.is_empty() {
                    vec![bynk_project::paths::context_of_worker_dir(worker)]
                } else {
                    declared.members.clone()
                }
            }),
            state: "open",
            stable: split.stable.clone(),
            candidate: Some(split.candidate.clone()),
            percentage: split.percentage,
            source: "ledger",
            requested: None,
            ledger_agrees: None,
        })
        .collect()
}

/// What a run of `--percentage` would do to one Worker, from what the account said (§4.3).
pub(super) enum Planned {
    /// Upload a candidate and route `percentage` to it (also a resume: route without uploading).
    Start { percentage: u8 },
    /// The same candidate, now at `from`, would be routed `to`.
    Adjust { from: u8, to: u8 },
    /// Already split at the requested percentage.
    Open { percentage: u8 },
    /// The open split, at `percentage`, would be promoted: the candidate alone at 100%.
    Promote { percentage: u8 },
}

impl PlanSplit {
    /// The entry for `worker` (its deployed name, hosting `contexts`) whose stable version is
    /// `stable` and whose candidate, when it exists, is `candidate`.
    pub(super) fn planned(
        (worker, contexts): (String, Vec<String>),
        (stable, candidate): (String, Option<String>),
        planned: Planned,
    ) -> PlanSplit {
        let (state, percentage, requested) = match planned {
            Planned::Start { percentage } => ("would_start", percentage, None),
            Planned::Adjust { from, to } => ("would_adjust", from, Some(to)),
            Planned::Open { percentage } => ("open", percentage, None),
            Planned::Promote { percentage } => ("would_promote", percentage, None),
        };
        PlanSplit {
            worker,
            contexts,
            state,
            stable,
            candidate,
            percentage,
            source: "account",
            requested,
            ledger_agrees: None,
        }
    }

    /// #5133: the entry `bynk revert` reports for a Worker (its deployed name, hosting `contexts`)
    /// it would put back to its `stable`, read from the account, with whether the ledger agrees.
    pub(crate) fn would_revert(
        (worker, contexts): (String, Vec<String>),
        (stable, candidate): (String, String),
        (percentage, ledger_agrees): (u8, bool),
    ) -> PlanSplit {
        PlanSplit {
            worker,
            contexts,
            state: "would_revert",
            stable,
            candidate: Some(candidate),
            percentage,
            source: "account",
            requested: None,
            ledger_agrees: Some(ledger_agrees),
        }
    }

    /// The Worker this entry is for, by its deployed name.
    pub(super) fn worker(&self) -> &str {
        &self.worker
    }

    /// The stable version a run applies for `worker` (its deployed name), when this entry is
    /// the plan of one: what the account was read to say, not what the ledger records.
    pub(super) fn to_apply(&self, worker: &str) -> Option<&str> {
        (self.source == "account" && self.worker == worker).then_some(self.stable.as_str())
    }
}

impl PlanSplit {
    /// The short format's line: `shop-orders  stable 9b1c0000  candidate 4e7a1111  10%  (recorded)`.
    /// A version id is cut to its first eight characters (a shorter one is shown whole), and a
    /// split not yet routed says so (`0% (uploaded, not routed)`).
    pub(super) fn line(&self) -> String {
        let stable = short(&self.stable);
        let candidate = self.candidate.as_deref().map(short);
        match (self.state, candidate) {
            ("would_start", None) => format!(
                "{}  would upload a candidate and route {}% to it (stable {stable})",
                self.worker, self.percentage
            ),
            // A resume: the candidate is already uploaded (recorded at 0%), so it is routed to.
            ("would_start", Some(candidate)) => format!(
                "{}  would route {}% to the uploaded candidate {candidate} (stable {stable})",
                self.worker, self.percentage
            ),
            ("would_adjust", Some(candidate)) => format!(
                "{}  stable {stable}  candidate {candidate}  {}%  would route {}% to the candidate",
                self.worker,
                self.percentage,
                self.requested.unwrap_or(self.percentage)
            ),
            ("would_revert", Some(candidate)) => format!(
                "{}  stable {stable}  candidate {candidate}  {}%  would go back to the stable",
                self.worker, self.percentage
            ),
            ("would_promote", Some(candidate)) => format!(
                "{}  stable {stable}  candidate {candidate}  {}%  would promote the candidate to 100%",
                self.worker, self.percentage
            ),
            (_, candidate) => {
                let share = if self.percentage == 0 {
                    "0% (uploaded, not routed)".to_string()
                } else {
                    format!("{}%", self.percentage)
                };
                let how = if self.source == "ledger" {
                    "recorded"
                } else {
                    "on the account"
                };
                format!(
                    "{}  stable {stable}  candidate {}  {share}  ({how})",
                    self.worker,
                    candidate.unwrap_or("-")
                )
            }
        }
    }
}

fn short(id: &str) -> &str {
    id.char_indices().nth(8).map_or(id, |(at, _)| &id[..at])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy::ledger::SplitRecord;

    fn lock_with_split(percentage: u8) -> DeployLock {
        let mut lock: DeployLock = toml::from_str("version = 1\n").unwrap();
        lock.record_split(
            "default",
            "shop-orders",
            SplitRecord {
                stable: "9b1c0000aaaa".into(),
                candidate: "4e7a".into(),
                percentage,
                ..SplitRecord::default()
            },
        );
        lock
    }

    #[test]
    fn a_recorded_split_is_an_open_entry_from_the_ledger() {
        let resources = BTreeMap::from([("shop-orders".to_string(), Resources::default())]);
        let splits = recorded(&lock_with_split(10), "default", &resources);
        let json = serde_json::to_value(&splits).unwrap();
        assert_eq!(json[0]["state"], "open");
        assert_eq!(json[0]["source"], "ledger");
        assert_eq!(json[0]["stable"], "9b1c0000aaaa");
        assert_eq!(json[0]["candidate"], "4e7a");
        assert_eq!(json[0]["percentage"], 10);
        assert_eq!(json[0]["worker"], "shop-orders");
        assert_eq!(json[0]["contexts"], serde_json::json!(["shop.orders"]));
        assert_eq!(
            splits[0].line(),
            "shop-orders  stable 9b1c0000  candidate 4e7a  10%  (recorded)"
        );
    }

    #[test]
    fn a_split_not_yet_routed_says_so() {
        let splits = recorded(&lock_with_split(0), "default", &BTreeMap::new());
        assert!(splits[0].line().contains("0% (uploaded, not routed)"));
        assert!(splits[0].contexts.is_empty());
    }

    #[test]
    fn another_environments_splits_are_not_shown() {
        assert!(recorded(&lock_with_split(10), "staging", &BTreeMap::new()).is_empty());
    }
}
