//! The wire shape of `bynk/typeModel`: the project-wide declared-type graph, as JSON.
//!
//! Shared by the language server (`bynk-lsp`) and the wasm module (`bynk-wasm`), so the two
//! answer with one shape. Only the `uri` fields differ between them (see [`WireContext`]).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireLoc {
    pub uri: String,
    pub range: WireRange,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WireTypeTarget {
    pub id: String,
    pub multiplicity: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arg_of: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireTypeParam {
    pub name: String,
    pub bounds: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireExternalRef {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unresolved: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireOmittedType {
    pub id: String,
    pub reason: &'static str,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireTypeField {
    pub name: String,
    #[serde(rename = "type")]
    pub type_text: String,
    pub default: bool,
    pub loc: WireRange,
    pub targets: Vec<WireTypeTarget>,
    #[serde(rename = "where", skip_serializing_if = "Vec::is_empty")]
    pub predicates: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireTypeVariant {
    pub name: String,
    pub loc: WireRange,
    pub fields: Vec<WireTypeField>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireRefinedInfo {
    pub base: String,
    pub predicates: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<WireTypeTarget>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WireBoundaryRoot {
    Handler {
        context: String,
        service: String,
        handler: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        loc: Option<WireLoc>,
    },
    Event {
        event: String,
    },
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WireLockedRoot {
    Event { id: String },
    Agent { id: String },
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireTypeBoundary {
    pub wire: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<&'static str>,
    pub store: Vec<String>,
    #[serde(rename = "wireRoots", skip_serializing_if = "Vec::is_empty")]
    pub wire_roots: Vec<WireBoundaryRoot>,
    #[serde(rename = "lockedBy", skip_serializing_if = "Vec::is_empty")]
    pub locked_by: Vec<WireLockedRoot>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireDeclaredType {
    pub id: String,
    pub unit: String,
    pub name: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub event: bool,
    #[serde(rename = "typeParams")]
    pub type_params: Vec<WireTypeParam>,
    pub fields: Vec<WireTypeField>,
    pub variants: Vec<WireTypeVariant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refines: Option<WireRefinedInfo>,
    pub references: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub external: Vec<WireExternalRef>,
    pub boundary: WireTypeBoundary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    pub loc: WireLoc,
    pub extent: WireLoc,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireTypeModel {
    pub types: Vec<WireDeclaredType>,
    pub units: Vec<String>,
    #[serde(rename = "unitKinds")]
    pub unit_kinds: BTreeMap<String, &'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub omitted: Vec<WireOmittedType>,
}

/// A position, as the language server's wire carries it: 0-based, columns in UTF-16 code units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct WirePosition {
    pub line: u32,
    pub character: u32,
}

/// A range, shaped as `lsp_types::Range` serialises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct WireRange {
    pub start: WirePosition,
    pub end: WirePosition,
}

/// A file's text with its line index, built once so each span converts without a scan.
struct FileView<'a> {
    text: &'a str,
    index: bynk_syntax::span::LineIndex,
}

impl<'a> FileView<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            index: bynk_syntax::span::LineIndex::new(text),
        }
    }

    fn range(&self, span: bynk_syntax::span::Span) -> WireRange {
        let at = |offset: usize| {
            let (line, character) = self.index.utf16_line_col(self.text, offset);
            WirePosition { line, character }
        };
        WireRange {
            start: at(span.start),
            end: at(span.end),
        }
    }
}

/// Where the wire's `uri` fields come from: `uri_of` names a project file (its project-relative
/// path) as the caller's URI, or `None` when it has none; `snapshots` holds the text every span
/// is an offset into. The language server maps a file to its `file://` URL, the wasm module to
/// the file's key.
pub struct WireContext<'a> {
    views: HashMap<&'a Path, FileView<'a>>,
    uri_of: &'a dyn Fn(&Path) -> Option<String>,
}

impl<'a> WireContext<'a> {
    pub fn new(
        snapshots: &'a HashMap<PathBuf, String>,
        uri_of: &'a dyn Fn(&Path) -> Option<String>,
    ) -> Self {
        let views = snapshots
            .iter()
            .map(|(file, text)| (file.as_path(), FileView::new(text)))
            .collect();
        Self { views, uri_of }
    }
}

fn wire_loc(cx: &WireContext<'_>, loc: &crate::types::Located) -> Option<WireLoc> {
    let view = cx.views.get(loc.file.as_path())?;
    let uri = (cx.uri_of)(&loc.file)?;
    Some(WireLoc {
        uri,
        range: view.range(loc.span),
    })
}

fn wire_targets(targets: &[crate::types::TypeTarget]) -> Vec<WireTypeTarget> {
    targets
        .iter()
        .map(|target| WireTypeTarget {
            id: target.id.clone(),
            multiplicity: target.multiplicity,
            arg_of: target.arg_of.clone(),
        })
        .collect()
}

fn wire_field(view: &FileView<'_>, field: &crate::types::TypeField) -> WireTypeField {
    WireTypeField {
        name: field.name.clone(),
        type_text: field.type_text.clone(),
        default: field.default,
        loc: view.range(field.loc),
        targets: wire_targets(&field.targets),
        predicates: field.predicates.clone(),
    }
}

fn wire_boundary(boundary: &crate::types::TypeBoundary, cx: &WireContext<'_>) -> WireTypeBoundary {
    WireTypeBoundary {
        wire: boundary.wire,
        locked: boundary.locked,
        store: boundary.store.clone(),
        wire_roots: boundary
            .wire_roots
            .iter()
            .map(|root| match root {
                crate::types::WireRoot::Handler {
                    context,
                    service,
                    handler,
                    loc,
                } => WireBoundaryRoot::Handler {
                    context: context.clone(),
                    service: service.clone(),
                    handler: handler.clone(),
                    loc: loc.as_ref().and_then(|l| wire_loc(cx, l)),
                },
                crate::types::WireRoot::Event { event } => WireBoundaryRoot::Event {
                    event: event.clone(),
                },
            })
            .collect(),
        locked_by: boundary
            .locked_by
            .iter()
            .map(|root| match root {
                crate::types::LockedRoot::Event { id } => WireLockedRoot::Event { id: id.clone() },
                crate::types::LockedRoot::Agent { id } => WireLockedRoot::Agent { id: id.clone() },
            })
            .collect(),
    }
}

/// The `bynk/typeModel` response for `model`.
pub fn to_wire(model: &crate::types::TypeModel, cx: &WireContext<'_>) -> WireTypeModel {
    let mut types = Vec::with_capacity(model.types.len());
    let mut omitted: Vec<WireOmittedType> = model
        .omitted
        .iter()
        .map(|o| WireOmittedType {
            id: o.id.clone(),
            reason: o.reason,
        })
        .collect();

    for ty in &model.types {
        let Some(view) = cx.views.get(ty.loc.file.as_path()) else {
            omitted.push(WireOmittedType {
                id: ty.id.clone(),
                reason: "unmapped_location",
            });
            continue;
        };
        let (Some(loc), Some(extent)) = (wire_loc(cx, &ty.loc), wire_loc(cx, &ty.extent)) else {
            omitted.push(WireOmittedType {
                id: ty.id.clone(),
                reason: "unmapped_location",
            });
            continue;
        };

        types.push(WireDeclaredType {
            id: ty.id.clone(),
            unit: ty.unit.clone(),
            name: ty.name.clone(),
            kind: ty.kind,
            event: ty.event,
            type_params: ty
                .type_params
                .iter()
                .map(|param| WireTypeParam {
                    name: param.name.clone(),
                    bounds: param.bounds.clone(),
                })
                .collect(),
            fields: ty.fields.iter().map(|f| wire_field(view, f)).collect(),
            variants: ty
                .variants
                .iter()
                .map(|variant| WireTypeVariant {
                    name: variant.name.clone(),
                    loc: view.range(variant.loc),
                    fields: variant.fields.iter().map(|f| wire_field(view, f)).collect(),
                })
                .collect(),
            refines: ty.refines.as_ref().map(|info| WireRefinedInfo {
                base: info.base.clone(),
                predicates: info.predicates.clone(),
                targets: wire_targets(&info.targets),
            }),
            references: ty.references.clone(),
            external: ty
                .external
                .iter()
                .map(|ext| WireExternalRef {
                    name: ext.name.clone(),
                    package: ext.package.clone(),
                    unit: ext.unit.clone(),
                    unresolved: ext.unresolved,
                })
                .collect(),
            boundary: wire_boundary(&ty.boundary, cx),
            doc: ty.doc.clone(),
            loc,
            extent,
        });
    }

    omitted.sort_by(|a, b| a.id.cmp(&b.id));
    WireTypeModel {
        types,
        units: model.units.clone(),
        unit_kinds: model.unit_kinds.clone(),
        omitted,
    }
}
