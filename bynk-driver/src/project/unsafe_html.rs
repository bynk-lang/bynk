//! Typed HTML (#3927, slice 3): the `Html.unsafe` call sites of a build, for
//! `bynk check --unsafe-html`.
//!
//! `Html.unsafe(markup, reason)` is the one way markup reaches a page unescaped, and it is allowed
//! in dependencies, so a project's trust in them has to be visible. The checker records each call
//! it accepts as a `Callee::HtmlUnsafe`; this reads those back with the file, the line and the
//! package the file belongs to.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use bynk_check::checker::Callee;
use bynk_project::ParsedFile;
use bynk_syntax::ast::ExprId;

/// One `Html.unsafe` call.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnsafeHtmlSite {
    /// The dependency package it is in as `org/package`, or `None` for the project's own file.
    pub package: Option<String>,
    /// The file, as the project names it: relative to the project root.
    pub file: PathBuf,
    /// 1-based line and column of the call.
    pub line: usize,
    pub column: usize,
    /// The reason the call gives.
    pub reason: String,
}

/// Every `Html.unsafe` call the checked units hold, the project's own first, then each package
/// by name, each in file and position order.
pub fn unsafe_html_sites(
    parsed: &[ParsedFile],
    unit_callees: &HashMap<String, HashMap<ExprId, Callee>>,
) -> Vec<UnsafeHtmlSite> {
    let files: HashMap<_, _> = parsed
        .iter()
        .filter_map(|pf| {
            let abs = pf.abs_path()?;
            Some((bynk_project::parse_cache::file_id_for(&abs), pf))
        })
        .collect();
    let mut out: Vec<UnsafeHtmlSite> = unit_callees
        .values()
        .flat_map(HashMap::values)
        .filter_map(|callee| {
            let Callee::HtmlUnsafe(site) = callee else {
                return None;
            };
            let pf = files.get(&site.span.file)?;
            let (line, column) = bynk_syntax::span::line_col(pf.source(), site.span.start);
            Some(UnsafeHtmlSite {
                package: pf.package().map(|p| p.name()),
                file: pf.identity_path(),
                line,
                column,
                reason: site.reason.clone(),
            })
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The listing `bynk check --unsafe-html` prints: a heading, then the call sites grouped by
/// package, the project's own first.
pub fn render(sites: &[UnsafeHtmlSite], display_root: &std::path::Path) -> String {
    if sites.is_empty() {
        return "no `Html.unsafe` calls in this build\n".to_string();
    }
    let mut groups: BTreeMap<(bool, &str), Vec<&UnsafeHtmlSite>> = BTreeMap::new();
    for s in sites {
        let key = (s.package.is_some(), s.package.as_deref().unwrap_or(""));
        groups.entry(key).or_default().push(s);
    }
    let mut out = format!(
        "{} `Html.unsafe` call{} in this build\n",
        sites.len(),
        if sites.len() == 1 { "" } else { "s" }
    );
    for ((dependency, name), group) in groups {
        out.push('\n');
        out.push_str(&if dependency {
            format!("{name}\n")
        } else {
            "this project\n".to_string()
        });
        for s in group {
            out.push_str(&format!(
                "  {}:{}:{}: {:?}\n",
                display_root.join(&s.file).display(),
                s.line,
                s.column,
                s.reason
            ));
        }
    }
    out
}
