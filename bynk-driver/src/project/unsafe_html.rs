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

/// How `bynk check --unsafe-html` prints its two sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// Headed sections, grouped, as a reader scans them.
    Text,
    /// One `path:line:col: …` line per site, for a problem matcher or a script.
    Short,
    /// One JSON document on stdout.
    Json,
}

fn shown(display_root: &std::path::Path, file: &std::path::Path) -> String {
    display_root.join(file).display().to_string()
}

/// The `Html.unsafe` calls, and the constructs a computed policy blocks, in `form`.
pub fn render_listing(
    sites: &[UnsafeHtmlSite],
    blocked: &[super::csp_blocked::CspBlockedSite],
    display_root: &std::path::Path,
    form: Form,
) -> String {
    match form {
        Form::Text => {
            let mut out = render(sites, display_root);
            out.push('\n');
            out.push_str(&render_blocked(blocked, display_root));
            out
        }
        Form::Short => {
            let mut out = String::new();
            for s in sites {
                out.push_str(&format!(
                    "{}:{}:{}: unsafe-html: {:?}\n",
                    shown(display_root, &s.file),
                    s.line,
                    s.column,
                    s.reason
                ));
            }
            for b in blocked {
                out.push_str(&format!(
                    "{}:{}:{}: csp-blocked[{}]: {} ({})\n",
                    shown(display_root, &b.file),
                    b.line,
                    b.column,
                    b.kind,
                    b.what,
                    b.service
                ));
            }
            out
        }
        Form::Json => {
            let unsafe_html: Vec<_> = sites
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "package": s.package,
                        "file": shown(display_root, &s.file),
                        "line": s.line,
                        "column": s.column,
                        "reason": s.reason,
                    })
                })
                .collect();
            let csp_blocked: Vec<_> = blocked
                .iter()
                .map(|b| {
                    serde_json::json!({
                        "service": b.service,
                        "package": b.package,
                        "file": shown(display_root, &b.file),
                        "line": b.line,
                        "column": b.column,
                        "kind": b.kind,
                        "what": b.what,
                    })
                })
                .collect();
            let doc = serde_json::json!({ "unsafe_html": unsafe_html, "csp_blocked": csp_blocked });
            let mut out = serde_json::to_string_pretty(&doc).unwrap_or_default();
            out.push('\n');
            out
        }
    }
}

/// The second section: what each `csp: computed` service's policy blocks, grouped by service.
fn render_blocked(
    blocked: &[super::csp_blocked::CspBlockedSite],
    display_root: &std::path::Path,
) -> String {
    if blocked.is_empty() {
        return "no `style` attribute, event handler, `<base href>`, plugin element, inline speculation rules or `Html.unsafe` call in the pages of a `csp: computed` service\n".to_string();
    }
    let mut by_service: BTreeMap<&str, Vec<&super::csp_blocked::CspBlockedSite>> = BTreeMap::new();
    for b in blocked {
        by_service.entry(b.service.as_str()).or_default().push(b);
    }
    let mut out = format!(
        "{} construct{} blocked by `csp: computed` in this build\n\
         (the policy allows no inline code the compiler did not hash, so a browser refuses these)\n",
        blocked.len(),
        if blocked.len() == 1 { "" } else { "s" }
    );
    for (service, group) in by_service {
        out.push_str(&format!("\n{service}\n"));
        for b in group {
            out.push_str(&format!(
                "  {}:{}:{}: {}\n",
                shown(display_root, &b.file),
                b.line,
                b.column,
                b.what
            ));
        }
    }
    out
}
