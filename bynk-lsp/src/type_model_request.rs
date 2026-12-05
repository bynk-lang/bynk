//! `bynk/typeModel` — the project-wide declared-type graph.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeModelParams {
    pub text_document: tower_lsp::lsp_types::TextDocumentIdentifier,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireLoc {
    pub uri: tower_lsp::lsp_types::Url,
    pub range: tower_lsp::lsp_types::Range,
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
    pub loc: tower_lsp::lsp_types::Range,
    pub targets: Vec<WireTypeTarget>,
    #[serde(rename = "where", skip_serializing_if = "Vec::is_empty")]
    pub predicates: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireTypeVariant {
    pub name: String,
    pub loc: tower_lsp::lsp_types::Range,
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

fn wire_loc(
    project_root: &Path,
    snapshots: &HashMap<PathBuf, String>,
    loc: &bynk_ide::types::Located,
) -> Option<WireLoc> {
    let text = snapshots.get(&loc.file)?;
    let uri = tower_lsp::lsp_types::Url::from_file_path(project_root.join(&loc.file)).ok()?;
    Some(WireLoc {
        uri,
        range: crate::position::span_to_range(text, loc.span),
    })
}

fn wire_targets(targets: &[bynk_ide::types::TypeTarget]) -> Vec<WireTypeTarget> {
    targets
        .iter()
        .map(|target| WireTypeTarget {
            id: target.id.clone(),
            multiplicity: target.multiplicity,
            arg_of: target.arg_of.clone(),
        })
        .collect()
}

fn wire_field(text: &str, field: &bynk_ide::types::TypeField) -> WireTypeField {
    WireTypeField {
        name: field.name.clone(),
        type_text: field.type_text.clone(),
        default: field.default,
        loc: crate::position::span_to_range(text, field.loc),
        targets: wire_targets(&field.targets),
        predicates: field.predicates.clone(),
    }
}

fn wire_boundary(
    boundary: &bynk_ide::types::TypeBoundary,
    project_root: &Path,
    snapshots: &HashMap<PathBuf, String>,
) -> WireTypeBoundary {
    WireTypeBoundary {
        wire: boundary.wire,
        locked: boundary.locked,
        store: boundary.store.clone(),
        wire_roots: boundary
            .wire_roots
            .iter()
            .map(|root| match root {
                bynk_ide::types::WireRoot::Handler {
                    context,
                    service,
                    handler,
                    loc,
                } => WireBoundaryRoot::Handler {
                    context: context.clone(),
                    service: service.clone(),
                    handler: handler.clone(),
                    loc: loc
                        .as_ref()
                        .and_then(|l| wire_loc(project_root, snapshots, l)),
                },
                bynk_ide::types::WireRoot::Event { event } => WireBoundaryRoot::Event {
                    event: event.clone(),
                },
            })
            .collect(),
        locked_by: boundary
            .locked_by
            .iter()
            .map(|root| match root {
                bynk_ide::types::LockedRoot::Event { id } => {
                    WireLockedRoot::Event { id: id.clone() }
                }
                bynk_ide::types::LockedRoot::Agent { id } => {
                    WireLockedRoot::Agent { id: id.clone() }
                }
            })
            .collect(),
    }
}

pub fn to_wire(
    model: &bynk_ide::types::TypeModel,
    project_root: &Path,
    snapshots: &HashMap<PathBuf, String>,
) -> WireTypeModel {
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
        let Some(text) = snapshots.get(&ty.loc.file) else {
            omitted.push(WireOmittedType {
                id: ty.id.clone(),
                reason: "unmapped_location",
            });
            continue;
        };
        let (Some(loc), Some(extent)) = (
            wire_loc(project_root, snapshots, &ty.loc),
            wire_loc(project_root, snapshots, &ty.extent),
        ) else {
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
            fields: ty.fields.iter().map(|f| wire_field(text, f)).collect(),
            variants: ty
                .variants
                .iter()
                .map(|variant| WireTypeVariant {
                    name: variant.name.clone(),
                    loc: crate::position::span_to_range(text, variant.loc),
                    fields: variant.fields.iter().map(|f| wire_field(text, f)).collect(),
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
            boundary: wire_boundary(&ty.boundary, project_root, snapshots),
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
