//! `bynk/typeModel` — the project-wide declared-type graph.
//!
//! The wire shape lives in `bynk-ide` ([`bynk_ide::type_model_wire`]), shared with the wasm
//! module; this file adds the request and maps a file to its `file://` URI.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub use bynk_ide::type_model_wire::WireTypeModel;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeModelParams {
    pub text_document: tower_lsp::lsp_types::TextDocumentIdentifier,
}

pub fn to_wire(
    model: &bynk_ide::types::TypeModel,
    project_root: &Path,
    snapshots: &HashMap<PathBuf, String>,
) -> WireTypeModel {
    let uri_of = |file: &Path| {
        tower_lsp::lsp_types::Url::from_file_path(project_root.join(file))
            .ok()
            .map(String::from)
    };
    bynk_ide::type_model_wire::to_wire(
        model,
        &bynk_ide::type_model_wire::WireContext {
            snapshots,
            uri_of: &uri_of,
        },
    )
}
