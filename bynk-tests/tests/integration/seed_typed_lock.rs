//! #5157: a typed `seed` is checked against the schema lock only in a build that read one.
//!
//! `bynk lock accept-analytics` and the language server's analysis of a project with no lock file read
//! none. They check the project as a whole and must not refuse a typed seed for want of a history they
//! never looked at; `bynk build`, `bynk check` and `bynk test`, which do read it, check the seed (the
//! negative fixtures `5157_seed_*` pin each refusal).

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use bynk_driver::project::BuildTarget;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/locked_behaviour/5157_seed_typed")
}

/// The fixture's files as an in-memory project, with or without its lock.
fn project(with_lock: bool) -> HashMap<PathBuf, String> {
    let root = fixture();
    let mut files = HashMap::new();
    for rel in ["bynk.toml", "src/shop.bynk", "tests/shop.bynk"] {
        files.insert(
            PathBuf::from(rel),
            fs::read_to_string(root.join(rel)).unwrap(),
        );
    }
    if with_lock {
        files.insert(
            PathBuf::from("bynk.schema.lock"),
            fs::read_to_string(root.join("bynk.schema.lock")).unwrap(),
        );
    }
    files
}

fn seed_errors(files: &HashMap<PathBuf, String>) -> Vec<String> {
    bynk_driver::project::analyse_in_memory_project_tables(files)
        .errors
        .iter()
        .map(|a| a.error.category.to_string())
        .filter(|code| code.starts_with("bynk.test.seed_"))
        .collect()
}

#[test]
fn the_editor_does_not_refuse_a_typed_seed_in_a_project_with_no_lock_file() {
    assert_eq!(seed_errors(&project(false)), Vec::<String>::new());
}

#[test]
fn the_editor_accepts_a_valid_typed_seed_in_a_project_with_a_lock_file() {
    assert_eq!(seed_errors(&project(true)), Vec::<String>::new());
}

/// `bynk lock accept-analytics` compiles with no lock read, so a typed seed in the project is not refused.
#[test]
fn a_build_that_reads_no_lock_compiles_a_typed_seed() {
    let compiled = super::e2e::compile_fixture_with(&fixture(), BuildTarget::Bundle, None);
    if let Err(failure) = compiled {
        let codes: Vec<String> = failure
            .errors
            .iter()
            .map(|a| a.error.category.to_string())
            .collect();
        panic!("a build that reads no lock refused the project: {codes:?}");
    }
}
