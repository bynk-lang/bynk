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

use std::collections::{BTreeMap, BTreeSet};

use super::config::{Resources, deploy_command};
use super::ledger::DeployLock;
use super::secrets::{Edge, EdgeKey, edge_keys_of, project_edges};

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

impl DeployLock {
    /// Drop each record of `environment` that `keep` refuses, and each Worker left with none.
    fn retain_edge_keyed(&mut self, environment: &str, keep: impl Fn(&str, &str) -> bool) {
        let Some(env) = self.environments.get_mut(environment) else {
            return;
        };
        for (worker, names) in env.edge_keyed.iter_mut() {
            names.retain(|name, _| keep(worker, name));
        }
        env.edge_keyed.retain(|_, names| !names.is_empty());
    }
}

/// #4713: forget the edge keys a Worker no longer holds. A move that closes leaves its source with
/// the records of the edges it carried (and a Worker it dissolved with all of them), which no edge
/// of the project uses any more. A record is kept for a Worker and key name the project's edges
/// still give it, so the ends that keep their keys (a caller, a surviving callee) still show a
/// move back that the pair changed.
///
/// Only a run that covers every Worker of the project prunes: a `--context` run sees part of the
/// project, and must not drop a record another Worker's edge still needs.
pub(crate) fn prune(
    lock: &mut DeployLock,
    environment: &str,
    resources: &BTreeMap<String, Resources>,
    order: &[String],
) {
    if !resources.keys().all(|worker| order.contains(worker)) {
        return;
    }
    let edges = project_edges(resources);
    let live: BTreeMap<&str, BTreeSet<String>> = resources
        .keys()
        .map(|worker| {
            let names = edge_keys_of(worker, &edges).into_iter().collect();
            (worker.as_str(), names)
        })
        .collect();
    lock.retain_edge_keyed(environment, |worker, name| {
        live.get(worker).is_some_and(|names| names.contains(name))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEB_TO: &str = "BYNK_CALL_TO_SHOP__ORDERS";
    const ORDERS_FROM: &str = "BYNK_CALL_FROM_SHOP__WEB";

    /// `shop-web` calling `shop.orders`, which lives on `host`.
    fn project(host: &str) -> BTreeMap<String, Resources> {
        let mut web = Resources::default().binds(&[host]);
        web.members = vec!["shop.web".to_string()];
        let orders = Resources {
            members: vec!["shop.orders".to_string()],
            ..Resources::default()
        };
        BTreeMap::from([("shop-web".to_string(), web), (host.to_string(), orders)])
    }

    fn edge_to(host: &str) -> Edge {
        project_edges(&project(host))
            .into_iter()
            .next()
            .expect("the project has an edge")
    }

    fn lock_of(records: &[(&str, &str, &str)]) -> DeployLock {
        let mut lock = DeployLock::default();
        for (worker, name, against) in records {
            lock.set_edge_keyed("default", worker, name, against, true);
        }
        lock
    }

    fn records(lock: &DeployLock) -> Vec<String> {
        let mut out: Vec<String> = lock.environments["default"]
            .edge_keyed
            .iter()
            .flat_map(|(w, names)| names.iter().map(move |(n, a)| format!("{w}.{n} = {a}")))
            .collect();
        out.sort();
        out
    }

    fn order(resources: &BTreeMap<String, Resources>) -> Vec<String> {
        resources.keys().cloned().collect()
    }

    /// After a move away and back, the Worker the context left holds no record, and the ends that
    /// keep their keys keep theirs.
    #[test]
    fn a_closed_move_forgets_the_records_of_a_worker_that_no_longer_holds_them() {
        let mut lock = lock_of(&[
            ("shop-orders", ORDERS_FROM, "shop-web"),
            ("shop-web", WEB_TO, "core"),
            ("core", ORDERS_FROM, "shop-web"),
        ]);
        let resources = project("shop-orders");
        prune(&mut lock, "default", &resources, &order(&resources));
        assert_eq!(
            records(&lock),
            [
                "shop-orders.BYNK_CALL_FROM_SHOP__WEB = shop-web",
                "shop-web.BYNK_CALL_TO_SHOP__ORDERS = core",
            ]
        );
    }

    /// A `--context` run sees part of the project and must not drop what another Worker's edge
    /// still needs.
    #[test]
    fn a_run_over_part_of_the_project_prunes_nothing() {
        let mut lock = lock_of(&[("core", ORDERS_FROM, "shop-web")]);
        let resources = project("shop-orders");
        prune(&mut lock, "default", &resources, &["shop-web".to_string()]);
        assert_eq!(records(&lock), ["core.BYNK_CALL_FROM_SHOP__WEB = shop-web"]);
    }

    /// #4700's protection survives the pruning: after away and back, the layout asks for the
    /// context on `core` again, and the caller's record (kept, since the caller still holds the key)
    /// says its key was set against `shop-orders`, so the edge is re-keyed.
    #[test]
    fn the_next_leg_away_is_still_rekeyed_after_the_pruning() {
        let mut lock = lock_of(&[
            ("shop-orders", ORDERS_FROM, "shop-web"),
            ("shop-web", WEB_TO, "shop-orders"),
            ("core", ORDERS_FROM, "shop-web"),
        ]);
        let back = project("shop-orders");
        prune(&mut lock, "default", &back, &order(&back));
        assert!(!records(&lock).iter().any(|r| r.starts_with("core.")));
        assert!(rekey_wanted(&lock, "default", &edge_to("core")));
        // And a layout that still has the pair as recorded is not re-keyed.
        assert!(!rekey_wanted(&lock, "default", &edge_to("shop-orders")));
    }
}
