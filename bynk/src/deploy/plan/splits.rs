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
    /// D11(a): what a run of this start adds to `bynk.contracts.lock`, so the candidate answers
    /// its stable callers; absent when it adds nothing. A run changes a file the user commits.
    #[serde(skip_serializing_if = "Option::is_none")]
    lock_changed: Option<LockChange>,
    /// `would_promote` only: what the split recorded adding to `bynk.contracts.lock` that the lock
    /// on disk lacks (a checkout that never committed it). A promote changes nothing in the lock;
    /// this says the promoted Worker answers callers with entries a build from this checkout would
    /// not. Absent when the lock holds them all.
    #[serde(skip_serializing_if = "Option::is_none")]
    lock_missing: Option<LockChange>,
    /// D11(d): a callee whose candidate callers are pinned to it serves more than `percentage` of
    /// the project's own calls (stable callers meet it by percentage and candidate callers always).
    /// Present only for such a callee. Calculated from the routing rule, never measured by the run.
    #[serde(skip_serializing_if = "Option::is_none")]
    effective_share: Option<EffectiveShare>,
}

/// The share of the project's own calls a pinned callee's candidate serves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EffectiveShare {
    /// `N(2 - N)` of the share, rounded to a whole percent.
    percentage: u8,
    /// How it was found: `calculated` from the routing rule, which the probes confirmed (17.3% at
    /// 10%, 75.8% at 50%), and not read from the account.
    basis: &'static str,
}

impl EffectiveShare {
    /// The share of a pinned callee's candidate routed `callee`%, whose pinned caller's candidate is
    /// routed `caller`%: stable callers (the other `100 - caller`%) reach it by percentage and
    /// candidate callers, being pinned, always do, so `(100 - caller) * callee / 100 + caller`.
    /// With both at `N` this is `N(2 - N)`.
    pub(crate) fn of(callee: u8, caller: u8) -> EffectiveShare {
        let (n, m) = (u32::from(callee.min(100)), u32::from(caller.min(100)));
        let share = ((100 - m) * n + 50) / 100 + m;
        EffectiveShare {
            percentage: u8::try_from(share.min(100)).unwrap_or(100),
            basis: "calculated",
        }
    }
}

/// The change a split makes to `bynk.contracts.lock` (D11(a)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LockChange {
    file: &'static str,
    added: Vec<LockAccept>,
}

/// One older contract a split adds: the callee's context and service, and the hash the stable
/// callers send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LockAccept {
    context: String,
    service: String,
    hash: String,
}

impl LockChange {
    /// `wanted` as `split_accepts::wanted` returns it; `None` when it adds nothing.
    pub(crate) fn of(wanted: &[crate::deploy::split_accepts::Wanted]) -> Option<LockChange> {
        LockChange::of_hashes(
            wanted
                .iter()
                .map(|(context, service, hash, _)| (context.clone(), service.clone(), hash.clone()))
                .collect(),
        )
    }

    /// `(context, service, hash)` entries; `None` when there are none.
    pub(crate) fn of_hashes(entries: Vec<(String, String, String)>) -> Option<LockChange> {
        (!entries.is_empty()).then(|| LockChange {
            file: crate::deploy::split_accepts::LOCK_FILE_NAME,
            added: entries
                .into_iter()
                .map(|(context, service, hash)| LockAccept {
                    context,
                    service,
                    hash,
                })
                .collect(),
        })
    }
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
            candidate: (!split.is_pending()).then(|| split.candidate.clone()),
            percentage: split.percentage,
            source: "ledger",
            requested: None,
            ledger_agrees: None,
            lock_changed: None,
            lock_missing: None,
            effective_share: None,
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
            lock_changed: None,
            lock_missing: None,
            effective_share: None,
        }
    }

    /// This entry, with what its start adds to `bynk.contracts.lock`.
    pub(super) fn with_lock_change(mut self, change: Option<LockChange>) -> PlanSplit {
        self.lock_changed = change;
        self
    }

    /// This entry, with the share of the project's own calls its candidate serves because a
    /// candidate caller routed `caller`% is pinned to it (D11(d)): its own share is the one it is
    /// routed, or is asked to be.
    pub(super) fn with_effective_share(mut self, caller: u8) -> PlanSplit {
        let routed = self.requested.unwrap_or(self.percentage);
        self.effective_share = Some(EffectiveShare::of(routed, caller));
        self
    }

    /// The Worker's deployed name and the state of this entry, for the plan to match on.
    pub(super) fn state(&self) -> &'static str {
        self.state
    }

    /// This entry, with what its promote finds missing from `bynk.contracts.lock`.
    pub(super) fn with_lock_missing(mut self, missing: Option<LockChange>) -> PlanSplit {
        self.lock_missing = missing;
        self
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
            lock_changed: None,
            lock_missing: None,
            effective_share: None,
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
        let line = self.line_without_lock();
        if let Some(change) = &self.lock_changed {
            return format!(
                "{line}; adds {} accepted contract(s) to {}",
                change.added.len(),
                change.file
            );
        }
        match &self.lock_missing {
            Some(missing) => format!(
                "{line}; {} lacks {} accepted contract(s) the split recorded: commit the lock the split changed",
                missing.file,
                missing.added.len()
            ),
            None => line,
        }
    }

    fn line_without_lock(&self) -> String {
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

    /// D11(a): a start that adds contracts to `bynk.contracts.lock` says so in the plan's JSON, as
    /// `lock_changed` (the file and what is added), and in its line; one that adds nothing says
    /// nothing, so a plan with no contract change reads exactly as before.
    #[test]
    fn a_start_that_adds_contracts_reports_the_lock_it_changes() {
        let worker = || ("shop-orders".to_string(), vec!["shop.orders".to_string()]);
        let plain = PlanSplit::planned(
            worker(),
            ("9b1c0000aaaa".to_string(), None),
            Planned::Start { percentage: 10 },
        );
        let value = serde_json::to_value(&plain).unwrap();
        assert!(value.get("lock_changed").is_none(), "{value}");
        let change = LockChange::of(&[(
            "shop.orders".to_string(),
            "price".to_string(),
            "ab12".to_string(),
            "shape".to_string(),
        )]);
        let adding = plain.with_lock_change(change);
        let value = serde_json::to_value(&adding).unwrap();
        assert_eq!(
            value["lock_changed"],
            serde_json::json!({
                "file": "bynk.contracts.lock",
                "added": [{"context": "shop.orders", "service": "price", "hash": "ab12"}]
            })
        );
        assert!(
            adding
                .line()
                .ends_with("; adds 1 accepted contract(s) to bynk.contracts.lock"),
            "{}",
            adding.line()
        );
        assert!(LockChange::of(&[]).is_none());
    }

    /// D11(d): the share a pinned callee's candidate serves is `(100 - M) * N / 100 + M` for its
    /// caller routed `M`% (`N(2 - N)` when both are at `N`), labelled as calculated, and absent from
    /// an entry that has none (so a plan with no pinned edge reads as before).
    #[test]
    fn a_pinned_callees_effective_share_is_calculated_and_additive() {
        assert_eq!(EffectiveShare::of(10, 10).percentage, 19);
        assert_eq!(EffectiveShare::of(50, 50).percentage, 75);
        assert_eq!(EffectiveShare::of(1, 1).percentage, 2);
        assert_eq!(EffectiveShare::of(99, 99).percentage, 100);
        // The callee adjusted to 50% while its pinned caller stays at 10%: 55%, not 75%.
        assert_eq!(EffectiveShare::of(50, 10).percentage, 55);
        let entry = PlanSplit::planned(
            ("shop-orders".to_string(), vec!["shop.orders".to_string()]),
            ("9b1c0000aaaa".to_string(), None),
            Planned::Start { percentage: 10 },
        );
        let plain = serde_json::to_value(&entry).unwrap();
        assert!(plain.get("effective_share").is_none(), "{plain}");
        let shared = serde_json::to_value(entry.with_effective_share(10)).unwrap();
        assert_eq!(
            shared["effective_share"],
            serde_json::json!({"percentage": 19, "basis": "calculated"})
        );
        // An adjustment is judged at the share it asks for, not the one it has.
        let adjust = PlanSplit::planned(
            ("shop-orders".to_string(), vec!["shop.orders".to_string()]),
            ("9b1c".to_string(), Some("4e7a".to_string())),
            Planned::Adjust { from: 10, to: 50 },
        )
        .with_effective_share(10);
        assert_eq!(
            serde_json::to_value(adjust).unwrap()["effective_share"]["percentage"],
            55
        );
    }

    /// A promote changes nothing in the lock: what the lock on disk lacks is its own field
    /// (`lock_missing`), never `lock_changed.added`, which would read as the promote writing it.
    #[test]
    fn a_promote_reports_what_the_lock_lacks_apart_from_what_a_start_adds() {
        let worker = || ("shop-orders".to_string(), vec!["shop.orders".to_string()]);
        let missing = LockChange::of_hashes(vec![(
            "shop.orders".to_string(),
            "price".to_string(),
            "ab12".to_string(),
        )]);
        let promote = PlanSplit::planned(
            worker(),
            ("9b1c0000aaaa".to_string(), Some("4e7a1111bbbb".to_string())),
            Planned::Promote { percentage: 10 },
        )
        .with_lock_missing(missing);
        let value = serde_json::to_value(&promote).unwrap();
        assert!(value.get("lock_changed").is_none(), "{value}");
        assert_eq!(value["lock_missing"]["added"][0]["hash"], "ab12");
        assert!(
            promote
                .line()
                .contains("bynk.contracts.lock lacks 1 accepted contract(s) the split recorded"),
            "{}",
            promote.line()
        );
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
