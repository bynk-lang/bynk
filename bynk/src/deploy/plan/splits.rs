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
    /// The Cloudflare version id serving `percentage` of the traffic.
    candidate: String,
    /// 0 to 99; 0 is "uploaded, not routed".
    percentage: u8,
    /// `ledger`: what `bynk.deploy.lock` records, not what the account was read to say.
    source: &'static str,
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
            candidate: split.candidate.clone(),
            percentage: split.percentage,
            source: "ledger",
        })
        .collect()
}

impl PlanSplit {
    /// The short format's line: `shop-orders  stable 9b1c0000  candidate 4e7a1111  10%  (recorded)`.
    /// A version id is cut to its first eight characters (a shorter one is shown whole), and a
    /// split not yet routed says so (`0% (uploaded, not routed)`).
    pub(super) fn line(&self) -> String {
        let share = if self.percentage == 0 {
            "0% (uploaded, not routed)".to_string()
        } else {
            format!("{}%", self.percentage)
        };
        format!(
            "{}  stable {}  candidate {}  {}  (recorded)",
            self.worker,
            short(&self.stable),
            short(&self.candidate),
            share
        )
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
