//! #5349 (ADR 0057, 0095, amended): navigating into the source of a first-party (`bynk.*`) unit.
//!
//! The standard library's sources are embedded, so a definition, a document link or a hover
//! cannot point at a file until one is written ([`bynk_ide::first_party_source`]). This turns the
//! checker's first-party side table (`ProjectIndex::first_party_sites`, `first_party_refs`) into
//! `file://` locations in those copies. Rename, references and workspace-symbol never come
//! through here: a first-party declaration is still not a project symbol.
//!
//! Everything answers `None` when no copy can be written (no store directory, a failed write),
//! and the caller then does what it did before this existed.

use std::path::Path;

use bynk_check::index::{ProjectIndex, SiteRef};
use tower_lsp::lsp_types::{Location, Url};

/// The first-party unit with this identity path.
fn unit_at(identity_path: &str) -> Option<&'static bynk_check::firstparty::Unit> {
    bynk_check::firstparty::UNITS
        .iter()
        .find(|u| u.identity_path == identity_path)
}

/// The materialised file of the first-party unit named `name` (`bynk.url`), as a URL.
pub fn unit_url(name: &str) -> Option<Url> {
    let unit = bynk_check::firstparty::UNITS
        .iter()
        .find(|u| u.name == name)?;
    Url::from_file_path(crate::first_party_source::materialise(unit.identity_path)?).ok()
}

/// Where a first-party declaration is written: its materialised file, at the declaration.
pub fn site_location(site: &SiteRef) -> Option<Location> {
    let identity_path = site.path.to_str()?;
    let unit = unit_at(identity_path)?;
    let path = crate::first_party_source::materialise(identity_path)?;
    Some(Location {
        uri: Url::from_file_path(path).ok()?,
        range: crate::position::span_to_range(unit.source, site.span),
    })
}

/// A diagnostic label in a first-party unit: its materialised file, at `span` of `source` (the
/// text the span's offsets index). `None` when the unit has no copy to open.
pub fn label_location(
    identity_path: &str,
    source: &str,
    span: bynk_syntax::span::Span,
) -> Option<Location> {
    let path = bynk_ide::first_party_source::materialise(identity_path)?;
    Some(Location {
        uri: Url::from_file_path(path).ok()?,
        range: crate::position::span_to_range(source, span),
    })
}

/// Definition of the first-party declaration the reference at `offset` in `rel` names.
pub fn definition_at(index: &ProjectIndex, rel: &Path, offset: usize) -> Option<Location> {
    let (_, site) = index.first_party_target_at(rel, offset)?;
    site_location(site)
}

/// Hover's "View source": `value` with a link to the declaration it describes appended, when the
/// cursor is on a reference to a first-party declaration whose source can be written.
pub fn with_source_link(value: String, index: &ProjectIndex, rel: &Path, offset: usize) -> String {
    let Some((key, site)) = index.first_party_target_at(rel, offset) else {
        return value;
    };
    let Some(location) = site_location(site) else {
        return value;
    };
    let line = location.range.start.line + 1;
    format!(
        "{value}\n\n[View source](<{}#L{line}>) — `{}`",
        location.uri, key.unit
    )
}

/// Definition from inside a materialised first-party file (`text` is the file as written): the
/// `uses` unit the cursor names, or the declaration of the name under it, first in this unit and
/// then in the units it `uses`, all resolved against the embedded sources, so a reference can be
/// followed from one unit into another. The files carry no project, so there is no index.
pub fn definition_in_source(uri: &Url, text: &str, offset: usize) -> Option<Location> {
    for (unit, span) in bynk_ide::symbols::unit_reference_spans(text) {
        if span.start <= offset && offset <= span.end {
            return Some(Location {
                uri: unit_url(&unit)?,
                range: tower_lsp::lsp_types::Range::default(),
            });
        }
    }
    let name = word_at(text, offset)?;
    if let Some(span) = bynk_ide::symbols::find_declaration_span(text, name)
        && !(span.start..=span.end).contains(&offset)
    {
        return Some(Location {
            uri: uri.clone(),
            range: crate::position::span_to_range(text, span),
        });
    }
    bynk_ide::symbols::unit_reference_spans(text)
        .into_iter()
        .find_map(|(unit, _)| {
            let target = bynk_check::firstparty::UNITS
                .iter()
                .find(|u| u.name == unit)?;
            let span = bynk_ide::symbols::find_declaration_span(target.source, name)?;
            Some(Location {
                uri: unit_url(&unit)?,
                range: crate::position::span_to_range(target.source, span),
            })
        })
}

/// The identifier the offset is on or just after.
fn word_at(text: &str, offset: usize) -> Option<&str> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let start = text
        .get(..offset)?
        .char_indices()
        .rev()
        .find(|&(_, c)| !is_word(c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = text
        .get(offset..)?
        .find(|c: char| !is_word(c))
        .map_or(text.len(), |i| offset + i);
    text.get(start..end).filter(|w| !w.is_empty())
}

/// Document links for the `uses`/`consumes` targets of a materialised file: the same sibling
/// links a project file's first-party `uses` gets.
pub fn links_in_source(text: &str) -> Vec<tower_lsp::lsp_types::DocumentLink> {
    bynk_ide::symbols::unit_reference_spans(text)
        .into_iter()
        .filter_map(|(unit, span)| {
            Some(tower_lsp::lsp_types::DocumentLink {
                range: crate::position::span_to_range(text, span),
                target: Some(unit_url(&unit)?),
                tooltip: Some(format!("Open unit `{unit}`")),
                data: None,
            })
        })
        .collect()
}
