//! What a computed Content-Security-Policy blocks (typed-HTML track, §12), for the second section of
//! `bynk check --unsafe-html`.
//!
//! `security { csp: computed }` lists the inline scripts and styles the compiler read by hash and
//! allows nothing else inline. Some markup the compiler accepts is therefore refused by a browser: a
//! `style` attribute, an event handler, a `<base href>`, a plugin element, inline speculation rules,
//! and whatever markup `Html.unsafe` carries, which the compiler does not read. This finds them, for
//! each service that has a computed policy, in the pages that service can serve: the templates and
//! `html"…"` fragments of its unit and of the commons it `uses`.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use bynk_check::checker::Callee;
use bynk_check::html_template::{analyse_template, blocked_constructs};
use bynk_emit::emitter::computed_csp::reachable_units;
use bynk_project::ParsedFile;
use bynk_syntax::ast::{CommonsItem, Expr, ExprId, ExprKind};

/// One construct a computed policy blocks, in the pages of one service.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CspBlockedSite {
    /// The service that sends the computed policy, as `unit.service`.
    pub service: String,
    /// The dependency package it is in as `org/package`, or `None` for the project's own file.
    pub package: Option<String>,
    /// The file, relative to the project root: a template's or the source's.
    pub file: PathBuf,
    /// 1-based line and column.
    pub line: usize,
    pub column: usize,
    /// A stable word for the construct (`style_attribute`, `event_handler`, `base_href`, `plugin`, `cross_origin_script`, `cross_origin_stylesheet`, `javascript_url`,
    /// `speculation_rules`, `unsafe_html`).
    pub kind: String,
    /// What it is, for a reader.
    pub what: String,
}

/// A construct found in a unit, before it is attributed to the services whose pages carry it.
type Found = (Option<String>, PathBuf, usize, usize, String, String);

fn fragments_of(items: &[CommonsItem], f: &mut impl FnMut(&Expr)) {
    for item in items {
        match item {
            CommonsItem::Fn(d) => bynk_model::vocabulary::walk_block_exprs(&d.body, f),
            CommonsItem::Service(s) => s
                .handlers
                .iter()
                .for_each(|h| bynk_model::vocabulary::walk_block_exprs(&h.body, f)),
            CommonsItem::Agent(a) => a
                .handlers
                .iter()
                .for_each(|h| bynk_model::vocabulary::walk_block_exprs(&h.body, f)),
            CommonsItem::Provider(p) => p
                .ops
                .iter()
                .for_each(|o| bynk_model::vocabulary::walk_block_exprs(&o.body, f)),
            CommonsItem::Const(c) => bynk_model::vocabulary::walk_exprs(&c.init, f),
            CommonsItem::Type(_)
            | CommonsItem::Capability(_)
            | CommonsItem::Actor(_)
            | CommonsItem::Messages(_)
            | CommonsItem::Event(_)
            | CommonsItem::Asset(_)
            | CommonsItem::Embed(_) => {}
        }
    }
}

/// The blocked constructs of the files of one unit.
fn found_in_unit(
    indices: &[usize],
    parsed: &[ParsedFile],
    snapshots: &HashMap<PathBuf, &str>,
    unsafe_calls: Option<&HashMap<ExprId, Callee>>,
) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for &i in indices {
        let pf = &parsed[i];
        let package = pf.package().map(|p| p.name());
        for item in pf.items() {
            let CommonsItem::Embed(e) = item else {
                continue;
            };
            if !e.is_template() {
                continue;
            }
            let key = PathBuf::from(bynk_project::assets::normalise_asset_path(&e.path));
            let Some(text) = snapshots.get(&key) else {
                continue;
            };
            for b in blocked_constructs(&analyse_template(text).analysis) {
                let (line, column) = bynk_syntax::span::line_col(text, b.at);
                out.push((
                    package.clone(),
                    key.clone(),
                    line,
                    column,
                    b.kind.code().to_string(),
                    b.kind.describe(),
                ));
            }
        }
        let mut at = |e: &Expr| {
            let (line, column) = bynk_syntax::span::line_col(pf.source(), e.span.start);
            match &e.kind {
                ExprKind::HtmlLit(parts) => {
                    let a = bynk_check::checker::fragment_analysis(parts);
                    for b in blocked_constructs(&a.analysis) {
                        out.push((
                            package.clone(),
                            pf.identity_path(),
                            line,
                            column,
                            b.kind.code().to_string(),
                            format!("{} in an `html\"…\"` fragment", b.kind.describe()),
                        ));
                    }
                }
                _ => {
                    if let Some(Callee::HtmlUnsafe(site)) = unsafe_calls.and_then(|m| m.get(&e.id))
                    {
                        out.push((
                            package.clone(),
                            pf.identity_path(),
                            line,
                            column,
                            "unsafe_html".to_string(),
                            format!(
                                "`Html.unsafe` markup, which the compiler does not read: {:?}",
                                site.reason
                            ),
                        ));
                    }
                }
            }
        };
        fragments_of(pf.items(), &mut at);
    }
    out
}

/// Every construct a computed policy blocks, for each service with `csp: computed`, in the project's
/// own files first and then each package, each in service, file and position order.
pub fn csp_blocked_sites(
    parsed: &[ParsedFile],
    groups: &BTreeMap<String, Vec<usize>>,
    unit_uses: &HashMap<String, Vec<String>>,
    snapshots: &[(PathBuf, String)],
    unit_callees: &HashMap<String, HashMap<ExprId, Callee>>,
) -> Vec<CspBlockedSite> {
    let texts: HashMap<PathBuf, &str> = snapshots
        .iter()
        .map(|(p, t)| (p.clone(), t.as_str()))
        .collect();
    let mut per_unit: HashMap<String, Vec<Found>> = HashMap::new();
    let mut out: Vec<CspBlockedSite> = Vec::new();
    for pf in parsed {
        for item in pf.items() {
            let CommonsItem::Service(s) = item else {
                continue;
            };
            if !s.security.as_ref().is_some_and(|p| p.csp_computed()) {
                continue;
            }
            let unit = pf.unit().name().joined();
            let service = format!("{unit}.{}", s.name.name);
            for u in reachable_units(&unit, unit_uses) {
                let found = per_unit.entry(u.clone()).or_insert_with(|| {
                    let Some(indices) = groups.get(&u) else {
                        return Vec::new();
                    };
                    found_in_unit(indices, parsed, &texts, unit_callees.get(&u))
                });
                for (package, file, line, column, kind, what) in found.iter().cloned() {
                    out.push(CspBlockedSite {
                        service: service.clone(),
                        package,
                        file,
                        line,
                        column,
                        kind,
                        what,
                    });
                }
            }
        }
    }
    // Every row stays: two constructs of one kind in one fragment share a position (the literal's),
    // and are two constructs. Sorted, so the listing is the same on every run.
    out.sort();
    out
}
