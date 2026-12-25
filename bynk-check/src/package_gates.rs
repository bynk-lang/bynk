//! Reporting the gates a dependency needs (feature gates S4, #5632).
//!
//! Only the project being built opts in to an experimental feature, for its
//! dependencies too. A use inside a dependency is found where any other is, in
//! the package's own source, which the project can't edit. [`PackageGates`]
//! turns those errors, once a round's are all in, into one for each package and
//! gate, at the `[dependencies]` entry that brings the package in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bynk_project::{AttributedError, PackageGraph};
use bynk_syntax::CompileError;
use bynk_syntax::span::Span;

use crate::firstparty;
use crate::stability::{EXPERIMENTAL, MANIFEST, refused_item};

/// How many of a package's uses an error shows; the rest are counted.
const SHOWN_USES: usize = 3;

/// What an [`crate::project_model::ErrorSink`] needs to report a dependency's
/// gates against the project's manifest.
#[derive(Debug, Clone)]
pub struct PackageGates {
    graph: PackageGraph,
    /// Each dependency file's package, by the identity path its errors carry.
    package_of: HashMap<PathBuf, usize>,
    /// The project's `bynk.toml`, which the reported position is in.
    manifest: Arc<str>,
}

/// One error to report: a package, the entries any of which admits what it
/// uses, and its uses.
struct Need {
    package: usize,
    item: String,
    gates: Vec<String>,
    uses: Vec<(PathBuf, Span, String)>,
}

impl PackageGates {
    pub fn new(graph: PackageGraph, package_of: HashMap<PathBuf, usize>, manifest: String) -> Self {
        Self {
            graph,
            package_of,
            manifest: manifest.into(),
        }
    }

    /// Replace every refused use inside a dependency with one error for each
    /// package and gate, ahead of the rest. The project's own errors, and a
    /// dependency's of any other kind, are left as they are.
    pub fn fold(&self, errors: &mut Vec<AttributedError>) {
        let mut needs: Vec<Need> = Vec::new();
        errors.retain(|ae| {
            let Some((package, path, item)) = self.refused_in_package(ae) else {
                return true;
            };
            let gates = admitting_gates(item);
            let site = (path.to_path_buf(), ae.error.span, item.to_string());
            match needs
                .iter_mut()
                .find(|n| n.package == package && n.gates == gates)
            {
                Some(need) => need.uses.push(site),
                None => needs.push(Need {
                    package,
                    item: item.to_string(),
                    gates,
                    uses: vec![site],
                }),
            }
            false
        });
        merge_choices(&mut needs);
        for (at, need) in needs.into_iter().enumerate() {
            errors.insert(at, self.report(need));
        }
    }

    /// The package, file and item of `ae`, when it refuses an experimental item
    /// inside a dependency.
    fn refused_in_package<'a>(
        &self,
        ae: &'a AttributedError,
    ) -> Option<(usize, &'a Path, &'a str)> {
        if ae.error.category != EXPERIMENTAL {
            return None;
        }
        let path = ae.source_path.as_deref()?;
        let package = *self.package_of.get(path)?;
        Some((package, path, refused_item(&ae.error)?))
    }
}

impl PackageGates {
    /// The error for `need`, at the project's own entry for the package.
    fn report(&self, need: Need) -> AttributedError {
        let name = self.graph.packages[need.package].id.name();
        let (what, entry) = match need.gates.as_slice() {
            [gate] => (gate.as_str(), format!("\"{gate}\"")),
            several => {
                let quoted: Vec<String> = several.iter().map(|g| format!("\"{g}\"")).collect();
                (need.item.as_str(), format!("one of {}", quoted.join(", ")))
            }
        };
        let route = self.graph.chain_to(need.package);
        let span = self
            .graph
            .root_alias_of(route.first().map_or(name.as_str(), String::as_str))
            .and_then(|alias| bynk_project::dependency_entry_span(&self.manifest, alias));
        let mut error = CompileError::new(
            EXPERIMENTAL,
            span.unwrap_or_default(),
            format!("the package `{name}` uses `{what}`, which is experimental"),
        );
        let mut uses = need.uses;
        uses.sort_by(|a, b| (&a.0, a.1.start, a.1.end).cmp(&(&b.0, b.1.start, b.1.end)));
        uses.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
        for (_, span, item) in uses.iter().take(SHOWN_USES) {
            error = error.with_label(*span, format!("`{item}` is used here"));
        }
        if let Some(more) = uses.len().checked_sub(SHOWN_USES).filter(|n| *n > 0) {
            let places = if more == 1 { "place" } else { "places" };
            error = error.with_note(format!("`{name}` uses it in {more} more {places}"));
        }
        if route.len() > 1 {
            let links: Vec<String> = route
                .windows(2)
                .map(|w| format!("`{}` depends on `{}`", w[0], w[1]))
                .collect();
            error = error.with_note(links.join(", and "));
        }
        error = error
            .with_note(format!(
                "it may change or disappear in any release, and `{name}` may then stop compiling"
            ))
            .with_note(format!(
                "to accept that, add {entry} to `[unstable] allow` in this project's `bynk.toml`"
            ));
        let mut reported = AttributedError::new(Some(PathBuf::from(MANIFEST)), error);
        if span.is_some() {
            reported.text = Some(Arc::clone(&self.manifest));
        }
        reported
    }
}

/// The `[unstable] allow` entries any one of which admits `item`: the gates
/// themselves, so two operations of one experimental capability need one entry.
fn admitting_gates(item: &str) -> Vec<String> {
    let open = firstparty::experimental_items();
    let mut out: Vec<String> = Vec::new();
    for gate in firstparty::gates_of(item) {
        let name = open
            .iter()
            .filter(|g| firstparty::covers(g, gate))
            .min_by_key(|g| g.len())
            .map_or(gate, String::as_str);
        if !out.iter().any(|g| g == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// Fold a need that several entries admit into one the package has anyway for
/// one of them: `FetchOptions` beside `Fetch.sendWith` asks for nothing more.
fn merge_choices(needs: &mut Vec<Need>) {
    let mut at = 0;
    while at < needs.len() {
        let into = (needs[at].gates.len() > 1)
            .then(|| {
                needs.iter().position(|n| {
                    n.package == needs[at].package
                        && n.gates.len() == 1
                        && needs[at].gates.contains(&n.gates[0])
                })
            })
            .flatten();
        match into {
            Some(into) => {
                let uses = std::mem::take(&mut needs[at].uses);
                needs[into].uses.extend(uses);
                needs.remove(at);
            }
            None => at += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn need(gates: &[&str]) -> Need {
        Need {
            package: 0,
            item: gates[0].to_string(),
            gates: gates.iter().map(|g| g.to_string()).collect(),
            uses: vec![(PathBuf::from("a.bynk"), Span::new(0, 1), "x".to_string())],
        }
    }

    #[test]
    fn an_item_asks_for_the_gate_that_covers_it() {
        assert_eq!(admitting_gates("bynk.html.Html"), ["bynk.html.typed"]);
        assert_eq!(
            admitting_gates("bynk.cloudflare.R2.get"),
            ["bynk.cloudflare.R2"]
        );
    }

    /// A choice of entries folds into the one the package needs anyway, and
    /// stays a choice when it needs none of them.
    #[test]
    fn a_choice_folds_into_a_gate_already_needed() {
        let mut needs = vec![need(&["a", "b"]), need(&["b"]), need(&["c", "d"])];
        merge_choices(&mut needs);
        let left: Vec<_> = needs
            .iter()
            .map(|n| (n.gates.join("|"), n.uses.len()))
            .collect();
        assert_eq!(left, [("b".to_string(), 2), ("c|d".to_string(), 1)]);
    }
}
