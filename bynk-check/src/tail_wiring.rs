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
            edges.entry(from.clone()).or_default().insert(to);
        }
    }
    if let Some(cycle) = find_cycle(&edges) {
        once(
            &mut out,
            "bynk.tail.cycle",
            cycle.join(" → "),
            error(
                "bynk.tail.cycle",
                format!(
                    "Tail Worker consumers form a cycle ({}): each Worker's trace events would be delivered to the other, and each delivery produces more",
                    cycle.join(" → ")
                ),
            ),
        );
    }
    out
}

/// The first cycle in `edges`, closed onto its first Worker (`a → b → a`), in Worker order.
fn find_cycle(edges: &BTreeMap<String, BTreeSet<String>>) -> Option<Vec<String>> {
    fn visit(
        node: &str,
        edges: &BTreeMap<String, BTreeSet<String>>,
        done: &mut BTreeSet<String>,
        path: &mut Vec<String>,
    ) -> Option<Vec<String>> {
        if let Some(at) = path.iter().position(|p| p == node) {
            let mut cycle = path[at..].to_vec();
            cycle.push(node.to_string());
            return Some(cycle);
        }
        if !done.insert(node.to_string()) {
            return None;
        }
        path.push(node.to_string());
        for next in edges.get(node).into_iter().flatten() {
            if let Some(cycle) = visit(next, edges, done, path) {
                return Some(cycle);
            }
        }
        path.pop();
        None
    }
    let mut done = BTreeSet::new();
    for node in edges.keys() {
        if let Some(cycle) = visit(node, edges, &mut done, &mut Vec::new()) {
            return Some(cycle);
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

    #[test]
    fn a_two_worker_cycle_is_found_and_closed() {
        let e = edges(&[("a", &["b"]), ("b", &["a"])]);
        assert_eq!(find_cycle(&e).unwrap(), ["a", "b", "a"]);
    }

    #[test]
    fn a_chain_is_not_a_cycle() {
        let e = edges(&[("a", &["b"]), ("b", &["c"])]);
        assert!(find_cycle(&e).is_none());
    }

    #[test]
    fn a_fan_in_is_not_a_cycle() {
        let e = edges(&[("a", &["c"]), ("b", &["c"])]);
        assert!(find_cycle(&e).is_none());
    }
}
