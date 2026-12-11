//! Tail Worker wiring against the project's Workers (#3517, slice 1c).
//!
//! `[deploy] tail_consumers` (and a worker group's own list) names the Workers that receive a
//! Worker's trace events. What each entry means needs the project's units and its Worker
//! layout, so it is checked here, once both are known, at the level of **Workers** and not of
//! contexts: two contexts in one group share a Worker, so a producer and a consumer in one
//! group are one Worker consuming itself. Each is attributed to the manifest.
//!
//! A `foreign("…")` consumer is a Worker outside the build. Nothing about it is checked: Bynk
//! cannot see its source, so it may consume nothing, or the Worker that names it, and a cycle
//! through it goes unseen.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use bynk_project::UnitKind;
use bynk_project::tail_consumers::TailConsumer;
use bynk_project::worker_layout::WorkerLayout;
use bynk_syntax::CompileError;
use bynk_syntax::ast::ServiceProtocol;
use bynk_syntax::span::Span;

use crate::symbols::UnitTable;

fn has_tail_service(table: &UnitTable) -> bool {
    table
        .services
        .values()
        .any(|s| matches!(s.protocol, ServiceProtocol::Tail))
}

fn error(code: &'static str, message: String) -> CompileError {
    CompileError::new(code, Span::default(), message)
}

/// The diagnostics for the project's Tail Worker wiring. A project that names no consumer, or has
/// no `workers`-target layout, has none.
pub fn diagnostics(
    layout: &WorkerLayout,
    kinds: &BTreeMap<String, UnitKind>,
    unit_tables: &HashMap<String, UnitTable>,
    consumes: &crate::symbols::ConsumeSelections,
) -> Vec<CompileError> {
    let contexts: BTreeSet<&str> = kinds
        .iter()
        .filter(|(name, kind)| {
            matches!(kind, UnitKind::Context) && crate::firstparty::unit(name).is_none()
        })
        .map(|(name, _)| name.as_str())
        .collect();
    let mut out = Vec::new();
    let mut reported: BTreeSet<(&'static str, String)> = BTreeSet::new();
    let mut once =
        |out: &mut Vec<CompileError>, code: &'static str, key: String, e: CompileError| {
            if reported.insert((code, key)) {
                out.push(e);
            }
        };
    // A Worker exports one `tail`, so a group holding two `from tail` services has two handlers
    // for it.
    for (dir, members) in layout.groups() {
        let tails: Vec<&str> = members
            .iter()
            .filter(|m| unit_tables.get(m.as_str()).is_some_and(has_tail_service))
            .map(String::as_str)
            .collect();
        if tails.len() > 1 {
            once(
                &mut out,
                "bynk.tail.duplicate_service",
                dir.to_string(),
                error(
                    "bynk.tail.duplicate_service",
                    format!(
                        "the Worker `{dir}` holds more than one `from tail` service ({}), but a Worker has one `tail` export",
                        tails.join(", ")
                    ),
                ),
            );
        }
    }
    // Worker → the Workers of the project it names as consumers.
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut tail_edges: Vec<(String, String)> = Vec::new();
    for producer in &contexts {
        let from = layout.dir(producer);
        for consumer in layout.tail_consumers(producer) {
            let TailConsumer::Context(name) = consumer else {
                continue;
            };
            if !contexts.contains(name.as_str()) {
                once(
                    &mut out,
                    "bynk.tail.unknown_consumer",
                    name.clone(),
                    error(
                        "bynk.tail.unknown_consumer",
                        format!(
                            "`tail_consumers` names `{name}`, which is not a context the project declares"
                        ),
                    ),
                );
                continue;
            }
            if !unit_tables.get(name.as_str()).is_some_and(has_tail_service) {
                once(
                    &mut out,
                    "bynk.tail.no_handler",
                    name.clone(),
                    error(
                        "bynk.tail.no_handler",
                        format!(
                            "`tail_consumers` names `{name}`, which has no `from tail` service to receive the events"
                        ),
                    ),
                );
                continue;
            }
            let to = layout.dir(name);
            if to == from {
                once(
                    &mut out,
                    "bynk.tail.self_consumer",
                    from.clone(),
                    error(
                        "bynk.tail.self_consumer",
                        format!(
                            "the Worker `{from}` would be its own Tail Worker consumer: it holds the consumer `{name}` and also a context whose events `{name}` is to receive"
                        ),
                    ),
                );
                continue;
            }
            tail_edges.push((from.clone(), to.clone()));
            edges.entry(from.clone()).or_default().insert(to);
        }
    }
    // A consumer that calls a Worker it observes closes the loop the other way: that Worker's
    // invocation is traced back to the consumer, which calls it again. So the Service Binding
    // edges between the project's Workers join the tail edges the cycle is searched in.
    for (caller, clauses) in consumes {
        if !contexts.contains(caller.as_str()) {
            continue;
        }
        for (target, _) in clauses {
            if contexts.contains(target.as_str()) && layout.dir(target) != layout.dir(caller) {
                edges
                    .entry(layout.dir(caller))
                    .or_default()
                    .insert(layout.dir(target));
            }
        }
    }
    if let Some(cycle) = find_cycle_through_tail(&tail_edges, &edges) {
        once(
            &mut out,
            "bynk.tail.cycle",
            cycle.join(" → "),
            error(
                "bynk.tail.cycle",
                format!(
                    "Tail Worker consumers form a cycle ({}), through tail delivery and calls between the Workers: each Worker's trace events would reach the next, and each delivery produces more events",
                    cycle.join(" → ")
                ),
            ),
        );
    }
    out
}

/// The first cycle that uses a tail edge: for each tail edge `from → to`, a path back from `to` to
/// `from` over `edges` (tail and call edges both), closed onto `from`. A cycle of calls alone is
/// the group and `consumes` checks' to report, not this one's.
fn find_cycle_through_tail(
    tail_edges: &[(String, String)],
    edges: &BTreeMap<String, BTreeSet<String>>,
) -> Option<Vec<String>> {
    fn path_to(
        node: &str,
        goal: &str,
        edges: &BTreeMap<String, BTreeSet<String>>,
        seen: &mut BTreeSet<String>,
        path: &mut Vec<String>,
    ) -> bool {
        path.push(node.to_string());
        if node == goal {
            return true;
        }
        if seen.insert(node.to_string()) {
            for next in edges.get(node).into_iter().flatten() {
                if path_to(next, goal, edges, seen, path) {
                    return true;
                }
            }
        }
        path.pop();
        false
    }
    let mut sorted = tail_edges.to_vec();
    sorted.sort();
    for (from, to) in sorted {
        let mut path = vec![from.clone()];
        if path_to(&to, &from, edges, &mut BTreeSet::new(), &mut path) {
            return Some(path);
        }
    }
    None
}

/// Where the wiring's diagnostics are attributed.
pub fn manifest_path() -> &'static Path {
    Path::new(crate::stability::MANIFEST)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edges(list: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
        list.iter()
            .map(|(from, to)| (from.to_string(), to.iter().map(|t| t.to_string()).collect()))
            .collect()
    }

    fn tails(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn two_workers_naming_each_other_are_a_cycle_closed_onto_the_first() {
        let e = edges(&[("a", &["b"]), ("b", &["a"])]);
        let cycle = find_cycle_through_tail(&tails(&[("a", "b"), ("b", "a")]), &e);
        assert_eq!(cycle.unwrap(), ["a", "b", "a"]);
    }

    /// A consumer that calls a Worker it observes: `shop` tails to `logs`, and `logs` calls `shop`.
    #[test]
    fn a_consumer_that_calls_a_worker_it_observes_is_a_cycle() {
        let e = edges(&[("shop", &["logs"]), ("logs", &["shop"])]);
        let cycle = find_cycle_through_tail(&tails(&[("shop", "logs")]), &e);
        assert_eq!(cycle.unwrap(), ["shop", "logs", "shop"]);
    }

    #[test]
    fn a_chain_and_a_fan_in_are_not_cycles() {
        let chain = edges(&[("a", &["b"]), ("b", &["c"])]);
        assert!(find_cycle_through_tail(&tails(&[("a", "b")]), &chain).is_none());
        let fan = edges(&[("a", &["c"]), ("b", &["c"])]);
        assert!(find_cycle_through_tail(&tails(&[("a", "c"), ("b", "c")]), &fan).is_none());
    }

    /// Calls alone that loop are the group and `consumes` checks' to report, not this one's.
    #[test]
    fn a_cycle_of_calls_alone_is_not_this_checks() {
        let e = edges(&[("a", &["b"]), ("b", &["a"]), ("c", &["d"])]);
        assert!(find_cycle_through_tail(&tails(&[("c", "d")]), &e).is_none());
    }
}
