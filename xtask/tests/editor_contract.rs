//! The editor contract's shape. That the committed snapshot equals what the compiler renders
//! (`the_committed_editor_contract_snapshot_is_current`) is a release-time check (S1.2, #4946;
//! D7.2): it is in `tests/release_checks.rs`, run by the release dry run and the release, and the
//! release derives the snapshot (`cargo xtask editor-contract`) before it is compared. The
//! extension checks itself against the released contract.

use std::path::PathBuf;

use bynk_syntax::semantic_tokens::{STANDARD_MODIFIERS, STANDARD_TYPES};
use serde_json::Value;
use xtask::editor_contract::{generate, render_release};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn custom_entries_are_exactly_the_legend_minus_the_standard_ones() {
    let contract = generate();
    let tokens = &contract["semanticTokens"];
    for (all, custom, standard) in [
        ("types", "customTypes", STANDARD_TYPES),
        ("modifiers", "customModifiers", STANDARD_MODIFIERS),
    ] {
        let expected: Vec<String> = strings(&tokens[all])
            .into_iter()
            .filter(|n| !standard.contains(&n.as_str()))
            .collect();
        assert!(!expected.is_empty(), "the legend has Bynk-custom {all}");
        assert_eq!(strings(&tokens[custom]), expected, "{custom}");
    }
}

#[test]
fn the_release_asset_is_the_snapshot_plus_a_version() {
    let release: Value = serde_json::from_str(&render_release("v1.2.3")).unwrap();
    assert_eq!(release["version"], "v1.2.3");
    let mut without = release.as_object().unwrap().clone();
    without.remove("version");
    assert_eq!(Value::Object(without), generate());
}

#[test]
fn every_reserved_keyword_is_listed() {
    let contract = generate();
    let words = contract["reservedKeywords"].as_array().unwrap();
    assert_eq!(words.len(), bynk_syntax::keywords::KEYWORDS.len());
    assert!(!words.is_empty());
}

#[test]
fn the_goldens_are_the_files_the_driver_tests_pin() {
    let contract = generate();
    for (key, file) in [
        ("doctor", "bynk/tests/golden/doctor.json"),
        ("migrateStatus", "bynk/tests/golden/migrate-status.json"),
    ] {
        let text = std::fs::read_to_string(repo().join(file)).unwrap();
        let golden: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(contract["goldens"][key], golden, "goldens.{key}");
    }
}
