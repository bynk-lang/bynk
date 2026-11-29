//! #4700: which Workers an edge key was last set between.
//!
//! An edge key's name belongs to the *contexts* (`BYNK_CALL_TO_<callee>` on the caller,
//! `BYNK_CALL_FROM_<caller>` on the callee), and Cloudflare never returns a value, so "both ends
//! hold the name" says nothing about whether they hold the same key. A move changes the Worker a
//! context lives on: moving `shop.orders` into `core` keys `shop-web → core` and overwrites the
//! caller's `BYNK_CALL_TO_SHOP__ORDERS`, while the old `shop-orders` keeps its now-stale
//! `BYNK_CALL_FROM_SHOP__WEB`. Moving back finds both names on both ends and keeps them: a 401.
//!
//! So the ledger records, for each Worker, the Worker each of its edge key names was last keyed
//! against (names only, never a key). An edge whose ends differ from what either end recorded is
//! re-keyed, with both ends in the run, like any other re-key.

use std::collections::BTreeMap;

use super::config::deploy_command;
use super::ledger::DeployLock;
use super::secrets::{Edge, EdgeKey};

impl DeployLock {
    /// The Worker `worker`'s edge key `name` was last keyed against, if recorded.
    fn edge_keyed_against(&self, environment: &str, worker: &str, name: &str) -> Option<&str> {
        self.environments
            .get(environment)?
            .edge_keyed
            .get(worker)?
            .get(name)
            .map(String::as_str)
    }

    fn set_edge_keyed(
        &mut self,
        environment: &str,
        worker: &str,
        name: &str,
        against: &str,
        overwrite: bool,
    ) {
        let held = self
            .environments
            .entry(environment.to_string())
            .or_default()
            .edge_keyed
            .entry(worker.to_string())
            .or_default();
        if overwrite || !held.contains_key(name) {
            held.insert(name.to_string(), against.to_string());
        }
    }
}

/// The key names each end of `edge` holds, with the Worker at the other end.
fn ends_of(edge: &Edge) -> Vec<(&str, String, &str)> {
    let Ok(ends) = edge.ends() else {
        return Vec::new();
    };
    ends.into_iter()
        .map(|(worker, name)| {
            let other = if worker == edge.callee {
                edge.caller.as_str()
            } else {
                edge.callee.as_str()
            };
            (worker, name, other)
        })
        .collect()
}

/// Whether the ledger says an end of `edge` was last keyed against a different Worker than the
/// one it is planned with now: a key one end holds is not the other end's.
pub(crate) fn rekey_wanted(lock: &DeployLock, environment: &str, edge: &Edge) -> bool {
    ends_of(edge).into_iter().any(|(worker, name, other)| {
        lock.edge_keyed_against(environment, worker, &name)
            .is_some_and(|recorded| recorded != other)
    })
}

/// What a run records of the edge keys `worker` holds once its secrets have landed: a key set
/// (`Set`) is now shared with the other end; a kept key is recorded only if nothing was, which
/// adopts a ledger from before this record without ever hiding a difference.
///
/// Records outlive the Worker they describe, on purpose (#4713): a record says a secret on that
/// Worker's script was last keyed against another Worker, and bynk never deletes an edge secret, so
/// a dissolved source keeps its secret (and stays live on its commit version, and a later move
/// back pushes to the same script). Forgetting the record would forget a fact that is still true,
/// and a move that brings both ends back in one run would keep two keys that no longer match. A
/// stale record costs at most one extra re-key; a missing one can cost a 401.
pub(crate) fn record(
    lock: &mut DeployLock,
    environment: &str,
    worker: &str,
    decisions: &BTreeMap<Edge, EdgeKey>,
) {
    for (edge, decision) in decisions {
        let set = match decision {
            EdgeKey::Set { .. } => true,
            EdgeKey::Keep => false,
            EdgeKey::Refused(_) => continue,
        };
        for (end, name, other) in ends_of(edge) {
            if end == worker {
                lock.set_edge_keyed(environment, worker, &name, other, set);
            }
        }
    }
}

/// The warning for an edge the ledger says needs a new key but this run cannot re-key, because
/// it does not deploy both ends.
pub(crate) fn unrepaired_warning(environment: &str, edge: &Edge) -> String {
    format!(
        "bynk: warning: the edge key {} was last set between other Workers (an agent move changed one end), so the key one end holds is not the other's and calls along it are refused. This run does not deploy both ends, so it leaves it; a whole-project `{}` re-keys it.\n",
        edge.describe(environment),
        deploy_command(environment)
    )
}
