//! The editor contract: the compiler-owned facts a language-client extension
//! must stay in step with, as one JSON document.
//!
//! The VS Code extension keeps a TextMate grammar (it highlights by keyword
//! list) and declares the custom semantic-token types the server emits. Both
//! must follow the compiler, and both used to be checked by Rust tests that read
//! the extension's files from a sibling directory (`legend_drift`, `textmate_keywords`).
//! That only worked while the extension lived in this repository. This document is the same data,
//! published: the extension checks itself against the contract of the server
//! release it pins (see `design/vscode-extension-extraction.md`, §4).
//!
//! Besides the keywords and legend it carries the two JSON documents the
//! extension parses and keeps a fixture copy of: `bynk doctor --json` and
//! `bynk status --json`, as their golden files pin them. The extension checks
//! its fixtures equal the released ones, so a change to either output shape
//! fails there instead of surfacing as a runtime parse error in the editor.
//!
//! It also records the input contract of the language-model tools the extension
//! registers over `bynk` (today `bynk_search_book`): the extension's tool
//! schema must accept the fields the toolchain's does. `bynk/tests/mcp.rs`
//! holds the MCP tool's own schema to this record, so the two cannot drift.
//!
//! Two forms:
//! - the **snapshot**, committed at [`SNAPSHOT_PATH`]. It omits the version, so
//!   a release bump never makes it stale; a change to the keywords or legend
//!   shows up as a diff in the compiler PR that makes it, which is the signal
//!   that the extension needs a matching change. `tests/editor_contract.rs`
//!   fails when it is stale;
//! - the **release asset** `bynk-editor-contract-<tag>.json`, the snapshot plus
//!   the release's version ([`render_release`]).

use std::path::Path;

use bynk_syntax::keywords::KEYWORDS;
use bynk_syntax::semantic_tokens::{
    STANDARD_MODIFIERS, STANDARD_TYPES, TOKEN_MODIFIERS, TOKEN_TYPES,
};
use serde_json::{Value, json};

/// `bynk doctor --json`'s golden, which `bynk/tests/doctor.rs` pins.
const DOCTOR_GOLDEN: &str = include_str!("../../bynk/tests/golden/doctor.json");

/// `bynk status --json`'s golden, which `bynk/src/migrate.rs` pins.
const MIGRATE_STATUS_GOLDEN: &str = include_str!("../../bynk/tests/golden/migrate-status.json");

/// Where the snapshot is committed, relative to the repo root.
pub const SNAPSHOT_PATH: &str = "bynk-lsp/editor-contract.json";

fn custom(names: &[String], standard: &[&str]) -> Vec<String> {
    names
        .iter()
        .filter(|n| !standard.contains(&n.as_str()))
        .cloned()
        .collect()
}

/// The contract without a version.
pub fn generate() -> Value {
    let types: Vec<String> = TOKEN_TYPES.iter().map(|t| (*t).to_string()).collect();
    let modifiers: Vec<String> = TOKEN_MODIFIERS.iter().map(|m| (*m).to_string()).collect();
    let golden = |name: &str, text: &str| -> Value {
        serde_json::from_str(text).unwrap_or_else(|e| panic!("the {name} golden is JSON: {e}"))
    };
    json!({
        "goldens": {
            "doctor": golden("doctor", DOCTOR_GOLDEN),
            "migrateStatus": golden("migrate-status", MIGRATE_STATUS_GOLDEN),
        },
        // The inputs of `bynk_search_book` (S1, #4995), as `bynk mcp` declares them. Exactly
        // one of `query` and `section` is given; `detail` and `releases` go with `query`.
        "languageModelTools": {
            "bynk_search_book": {
                "properties": {
                    "detail": { "enum": ["full", "titles"], "type": "string" },
                    "query": { "type": "string" },
                    "releases": { "type": "boolean" },
                    "section": { "type": "string" },
                },
                "oneOf": [["query"], ["section"]],
                "required": [],
            },
        },
        "reservedKeywords": KEYWORDS.iter().map(|k| k.word).collect::<Vec<_>>(),
        "semanticTokens": {
            // Full, in wire order (the legend is append-only).
            "types": types,
            "modifiers": modifiers,
            // The entries the extension must declare in package.json.
            "customTypes": custom(&types, STANDARD_TYPES),
            "customModifiers": custom(&modifiers, STANDARD_MODIFIERS),
        },
    })
}

fn pretty(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("a JSON value serialises");
    text.push('\n');
    text
}

/// The snapshot as committed: pretty-printed, with a trailing newline.
pub fn render() -> String {
    pretty(&generate())
}

/// The release asset: the snapshot plus the release `tag`.
pub fn render_release(tag: &str) -> String {
    let Value::Object(mut fields) = generate() else {
        unreachable!("the contract is an object")
    };
    fields.insert("version".into(), json!(tag));
    pretty(&Value::Object(fields))
}

/// Write the snapshot to [`SNAPSHOT_PATH`] under `root`.
pub fn write(root: &Path) -> std::io::Result<()> {
    std::fs::write(root.join(SNAPSHOT_PATH), render())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// `generate` builds objects with `json!` and relies on `serde_json`'s map
    /// being key-sorted. A crate anywhere in the workspace build enabling
    /// `preserve_order` would reorder the snapshot (differently under
    /// `--workspace` than `-p xtask`); this fails first, naming the cause.
    #[test]
    fn serde_json_maps_are_key_sorted() {
        assert_eq!(json!({"b": 1, "a": 2}).to_string(), r#"{"a":2,"b":1}"#);
    }
}
