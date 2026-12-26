//! The experimental features a package lists (feature gates S4, #5632), for
//! `bynk add` to tell the project and `bynk publish` the author.

use std::collections::HashMap;
use std::path::Path;

use bynk_check::stability::StabilityPolicy;

fn unmet(policy: &StabilityPolicy, package: &Path) -> Vec<String> {
    let listed = bynk_project::read_unstable_config(package, &HashMap::new()).allow;
    policy
        .unmet(&listed)
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// The gates the package at `package` lists. A stale entry is left out.
pub fn listed(package: &Path) -> Vec<String> {
    unmet(
        &StabilityPolicy::for_project(None, &HashMap::new()),
        package,
    )
}

/// The gates that the dependency `alias` of `project` lists and the project does
/// not allow. Empty when the package could not be fetched, which is reported
/// where it fails.
pub fn needed_by_dependency(project: &Path, alias: &str) -> Vec<String> {
    let overlay = HashMap::new();
    let (Some(graph), _) = bynk_project::resolve_graph(project, &overlay) else {
        return Vec::new();
    };
    let Some(package) = graph.root_aliases.get(alias) else {
        return Vec::new();
    };
    unmet(
        &StabilityPolicy::for_project(Some(project), &overlay),
        &graph.packages[*package].dir,
    )
}

/// `` `a`, `b` ``: the gates as a message lists them.
pub fn quoted(gates: &[String]) -> String {
    let quoted: Vec<String> = gates.iter().map(|gate| format!("`{gate}`")).collect();
    quoted.join(", ")
}
