//! `bynk/typeModel` — the project-wide declared-type graph.

use std::collections::HashMap;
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
pub struct WireTypeField {
    pub name: String,
    #[serde(rename = "type")]
    pub type_text: String,
    pub default: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireTypeVariant {
    pub name: String,
    pub fields: Vec<WireTypeField>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireRefinedInfo {
    pub base: String,
    pub predicates: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireTypeBoundary {
    pub wire: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<&'static str>,
    pub store: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WireDeclaredType {
    pub id: String,
    pub unit: String,
    pub name: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub event: bool,
    pub fields: Vec<WireTypeField>,
    pub variants: Vec<WireTypeVariant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refines: Option<WireRefinedInfo>,
    pub references: Vec<String>,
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

pub fn to_wire(
    model: &bynk_ide::types::TypeModel,
    project_root: &Path,
    snapshots: &HashMap<PathBuf, String>,
) -> WireTypeModel {
    WireTypeModel {
        types: model
            .types
            .iter()
            .filter_map(|ty| {
                Some(WireDeclaredType {
                    id: ty.id.clone(),
                    unit: ty.unit.clone(),
                    name: ty.name.clone(),
                    kind: ty.kind,
                    event: ty.event,
                    fields: ty
                        .fields
                        .iter()
                        .map(|field| WireTypeField {
                            name: field.name.clone(),
                            type_text: field.type_text.clone(),
                            default: field.default,
                        })
                        .collect(),
                    variants: ty
                        .variants
                        .iter()
                        .map(|variant| WireTypeVariant {
                            name: variant.name.clone(),
                            fields: variant
                                .fields
                                .iter()
                                .map(|field| WireTypeField {
                                    name: field.name.clone(),
                                    type_text: field.type_text.clone(),
                                    default: field.default,
                                })
                                .collect(),
                        })
                        .collect(),
                    refines: ty.refines.as_ref().map(|info| WireRefinedInfo {
                        base: info.base.clone(),
                        predicates: info.predicates.clone(),
                    }),
                    references: ty.references.clone(),
                    boundary: WireTypeBoundary {
                        wire: ty.boundary.wire,
                        locked: ty.boundary.locked,
                        store: ty.boundary.store.clone(),
                    },
                    doc: ty.doc.clone(),
                    loc: wire_loc(project_root, snapshots, &ty.loc)?,
                    extent: wire_loc(project_root, snapshots, &ty.extent)?,
                })
            })
            .collect(),
        units: model.units.clone(),
    }
}
