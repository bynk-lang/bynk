//! #4987: which recorded names a project's parse failures could be hiding.
//!
//! A file that fails to parse is not absent from the project: the analysis recovers what it can
//! (`phase_parse`), and a recorded agent class that the source "no longer declares" may simply sit
//! in a declaration recovery skipped, or in a file that yielded no unit at all. Reading that as a
//! removal is a false claim ("recorded in the lock but no longer declared" for a class in the middle
//! of a `migrate` step). [`UnparsedAttribution::hides`] says when a recorded class is accounted for
//! by a parse failure, so a reader can say so instead (`bynk/contractDiff`'s `unknown` row, and the
//! `bynk.agent.class_removed` diagnostic it suppresses).
//!
//! Two routes, in order, and nothing else is guessed:
//!
//! 1. **The declaration.** The unit was recovered and its name is among the declarations recovery
//!    skipped there ([`crate::project_model::BrokenDeclNames`]). Exact.
//! 2. **The path.** A file with a syntax error that yielded no unit (a broken unit header) could
//!    declare the class's unit by the layout rule: a unit's qualified name must match its path
//!    (`shop/cart.bynk` declares `shop.cart`; `shop/cart/…` is a multi-file `shop.cart`), so the
//!    unit's name segments must be a prefix of the file's path segments. A path rule, not a reading of
//!    the file's text, and it only ever chooses "unknown" over "removed". A class no unparsed file
//!    could hold is not hidden: it stays removed.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use crate::project_model::BrokenDeclNames;
use bynk_project::ParsedFile;

/// The recorded names a project's parse failures could be hiding.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnparsedAttribution {
    /// Unit → the declarations recovery skipped in it.
    broken: BrokenDeclNames,
    /// Unit → the project-relative paths of the files that declare it.
    unit_files: HashMap<String, Vec<PathBuf>>,
    /// The files that have a syntax error and yielded no unit: their project-relative path, and
    /// the segments of their tree-relative path (directories, then the file's stem).
    unitless: Vec<(PathBuf, Vec<String>)>,
}

impl UnparsedAttribution {
    /// Nothing is hidden.
    pub fn none() -> Self {
        Self::default()
    }

    /// From a round's parse results. `syntax_error_files` are the project-relative paths of the files
    /// with a syntax error (`ErrorSink::files_with_syntax_errors`); `trees` the `(root, prefix)` pair of
    /// each `include` tree, so a path can be read relative to its tree, the way a unit's name is.
    pub fn new(
        parsed: &[ParsedFile],
        broken: &BrokenDeclNames,
        syntax_error_files: &[PathBuf],
        trees: &[(PathBuf, PathBuf)],
    ) -> Self {
        let mut unit_files: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let mut parsed_paths = std::collections::HashSet::new();
        for pf in parsed.iter().filter(|pf| !pf.is_synthetic()) {
            let path = pf.identity_path();
            // Only a file with a syntax error can hold a declaration recovery skipped.
            if syntax_error_files.contains(&path) {
                let files = unit_files.entry(pf.unit().name().joined()).or_default();
                if !files.contains(&path) {
                    files.push(path.clone());
                }
            }
            parsed_paths.insert(path);
        }
        let mut unitless: Vec<(PathBuf, Vec<String>)> = Vec::new();
        for path in syntax_error_files {
            if parsed_paths.contains(path) || unitless.iter().any(|(p, _)| p == path) {
                continue;
            }
            unitless.push((path.clone(), tree_segments(path, trees)));
        }
        Self {
            broken: broken.clone(),
            unit_files,
            unitless,
        }
    }

    /// From a round's parse results: `errors` is the sink `phase_parse` filled.
    pub fn of_round(
        parsed: &[ParsedFile],
        broken: &BrokenDeclNames,
        errors: &crate::project_model::ErrorSink,
        trees: &[(PathBuf, PathBuf)],
    ) -> Self {
        Self::new(parsed, broken, &errors.files_with_syntax_errors(), trees)
    }

    /// Drop the reconcile's `bynk.agent.class_removed` for the classes this attributes to a parse
    /// failure: they are not known to be removed.
    pub fn drop_class_removed(&self, errors: &mut Vec<bynk_syntax::error::CompileError>) {
        errors.retain(|e| {
            e.category != "bynk.agent.class_removed"
                || e.message
                    .split('`')
                    .nth(1)
                    .is_none_or(|key| self.hides(key).is_none())
        });
    }

    /// #5022: each unparsed file that yielded no unit, with every unit name its path could declare
    /// (each prefix of its tree-relative path segments, joined with `.`): what a recorded Worker
    /// whose context is no longer in the project could belong to.
    pub fn unitless_candidate_units(&self) -> Vec<(PathBuf, Vec<String>)> {
        self.unitless
            .iter()
            .map(|(path, segments)| {
                let units = (1..=segments.len())
                    .map(|n| segments[..n].join("."))
                    .collect();
                (path.clone(), units)
            })
            .collect()
    }

    /// If the recorded agent class `key` (`unit.Agent`) is accounted for by a parse failure, the
    /// files that could declare it: its unit's files (the declaration recovery skipped) or the
    /// unparsed files whose path could declare the unit. `None` when no parse failure accounts for
    /// it. One file in the answer is where to point; several are ambiguous.
    pub fn hides(&self, key: &str) -> Option<Vec<PathBuf>> {
        let (unit, name) = key.rsplit_once('.')?;
        if self
            .broken
            .get(unit)
            .is_some_and(|names| names.iter().any(|n| n == name))
        {
            return Some(self.unit_files.get(unit).cloned().unwrap_or_default());
        }
        let unit_segments: Vec<&str> = unit.split('.').collect();
        let candidates: Vec<PathBuf> = self
            .unitless
            .iter()
            .filter(|(_, segments)| {
                segments.len() >= unit_segments.len()
                    && unit_segments.iter().zip(segments).all(|(u, s)| u == s)
            })
            .map(|(path, _)| path.clone())
            .collect();
        (!candidates.is_empty()).then_some(candidates)
    }
}

/// The segments of `path` read relative to its `include` tree (the longest prefix that matches), the
/// last without its extension: what a unit's name is matched against.
fn tree_segments(path: &Path, trees: &[(PathBuf, PathBuf)]) -> Vec<String> {
    let rel = trees
        .iter()
        .filter(|(_, prefix)| !prefix.as_os_str().is_empty())
        .filter_map(|(_, prefix)| path.strip_prefix(prefix).ok().map(|r| (prefix, r)))
        .max_by_key(|(prefix, _)| prefix.components().count())
        .map_or(path, |(_, r)| r);
    let mut segments: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if let Some(last) = segments.last_mut()
        && let Some(stem) = Path::new(last.as_str()).file_stem()
    {
        *last = stem.to_string_lossy().into_owned();
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attribution(
        broken: &[(&str, &[&str])],
        unitless: &[&str],
        trees: &[(&str, &str)],
    ) -> UnparsedAttribution {
        let trees: Vec<(PathBuf, PathBuf)> = trees
            .iter()
            .map(|(r, p)| (PathBuf::from(r), PathBuf::from(p)))
            .collect();
        UnparsedAttribution {
            broken: broken
                .iter()
                .map(|(u, names)| {
                    (
                        (*u).to_string(),
                        names.iter().map(|n| (*n).to_string()).collect(),
                    )
                })
                .collect(),
            unit_files: HashMap::from([(
                "shop.cart".to_string(),
                vec![PathBuf::from("shop/cart.bynk")],
            )]),
            unitless: unitless
                .iter()
                .map(|p| (PathBuf::from(p), tree_segments(Path::new(p), &trees)))
                .collect(),
        }
    }

    #[test]
    fn a_skipped_declaration_hides_its_agent_and_names_the_units_files() {
        let a = attribution(&[("shop.cart", &["Cart"])], &[], &[("src", "")]);
        assert_eq!(
            a.hides("shop.cart.Cart"),
            Some(vec![PathBuf::from("shop/cart.bynk")])
        );
        // Another class of the unit, a class of another unit, and a bare name are not hidden.
        assert_eq!(a.hides("shop.cart.Basket"), None);
        assert_eq!(a.hides("shop.other.Cart"), None);
        assert_eq!(a.hides("Cart"), None);
    }

    #[test]
    fn an_unparsed_file_hides_a_class_only_where_its_path_can_declare_the_unit() {
        let trees = [("src", "")];
        // `shop/cart.bynk` can declare `shop.cart` (single-file) and `shop` (a file of its tree).
        let a = attribution(&[], &["shop/cart.bynk"], &trees);
        assert!(a.hides("shop.cart.Cart").is_some());
        assert!(a.hides("shop.Cart").is_some());
        // A multi-file unit's file: `shop/cart/lines.bynk` can declare `shop.cart`, not `shop.cart.lines`.
        let b = attribution(&[], &["shop/cart/lines.bynk"], &trees);
        assert!(b.hides("shop.cart.Cart").is_some());
        assert!(b.hides("shop.cart.lines.Cart").is_some());
        assert!(b.hides("shop.cart.lines.deeper.Cart").is_none());
        // An unrelated unparsed file cannot hold the class's unit: the class stays removed.
        let c = attribution(&[], &["billing/invoices.bynk", "shop/orders.bynk"], &trees);
        assert_eq!(c.hides("shop.cart.Cart"), None);
        assert!(
            c.hides("shop.Cart").is_some(),
            "`shop/orders.bynk` is in `shop`'s tree"
        );
        // Two candidate files: both are returned, so the reader does not pick one.
        let d = attribution(&[], &["shop/cart.bynk", "shop/cart/lines.bynk"], &trees);
        assert_eq!(d.hides("shop.cart.Cart").map(|f| f.len()), Some(2));
    }

    #[test]
    fn a_path_is_read_relative_to_its_include_tree() {
        // A file in a prefixed tree: `deps/lib/shop/cart.bynk` is `shop/cart.bynk` of the `deps/lib` tree.
        let trees = [("src", ""), ("lib", "deps/lib")];
        let a = attribution(&[], &["deps/lib/shop/cart.bynk"], &trees);
        assert!(a.hides("shop.cart.Cart").is_some());
        assert!(a.hides("deps.lib.shop.cart.Cart").is_none());
    }
}
