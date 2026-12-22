//! #5572: the multiplications of a build that can leave the `Int` range, for
//! `bynk check --int-overflow`.
//!
//! The checker records each one its operands' types do not keep in range as a
//! `Callee::IntProduct` (`bynk_check::checker`'s `int_products` says which); this reads those back
//! with the file, the line, the source and the package the file belongs to.

use std::collections::HashMap;
use std::path::PathBuf;

use bynk_check::checker::Callee;
use bynk_project::ParsedFile;
use bynk_syntax::ast::ExprId;

/// One multiplication that can overflow.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct IntOverflowSite {
    /// The dependency package it is in as `org/package`, or `None` for the project's own file.
    pub package: Option<String>,
    /// The file, as the project names it: relative to the project root.
    pub file: PathBuf,
    /// 1-based line and column of the product.
    pub line: usize,
    pub column: usize,
    /// The product as written, on one line.
    pub source: String,
}

/// Every such product the checked units hold, the project's own first, then each package by name,
/// each in file and position order.
pub fn int_overflow_sites(
    parsed: &[ParsedFile],
    unit_callees: &HashMap<String, HashMap<ExprId, Callee>>,
) -> Vec<IntOverflowSite> {
    let files: HashMap<_, _> = parsed
        .iter()
        .filter_map(|pf| {
            let abs = pf.abs_path()?;
            Some((bynk_project::parse_cache::file_id_for(&abs), pf))
        })
        .collect();
    let mut out: Vec<IntOverflowSite> = unit_callees
        .values()
        .flat_map(HashMap::values)
        .filter_map(|callee| {
            let Callee::IntProduct(site) = callee else {
                return None;
            };
            let pf = files.get(&site.span.file)?;
            let (line, column) = bynk_syntax::span::line_col(pf.source(), site.span.start);
            let text = pf.source().get(site.span.start..site.span.end)?;
            Some(IntOverflowSite {
                package: pf.package().map(|p| p.name()),
                file: pf.identity_path(),
                line,
                column,
                source: text.split_whitespace().collect::<Vec<_>>().join(" "),
            })
        })
        .collect();
    out.sort();
    out.dedup();
    out
}
