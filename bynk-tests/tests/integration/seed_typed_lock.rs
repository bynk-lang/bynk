//! #5157: a typed `seed` is checked against the schema lock only in a build that read one.
//!
//! `bynk lock accept-analytics` and the language server's analysis of a project with no lock file read
//! none. They check the project as a whole and must not refuse a typed seed for want of a history they
//! never looked at; `bynk build`, `bynk check` and `bynk test`, which do read it, check the seed (the
//! negative fixtures `5157_seed_*` pin each refusal).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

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

/// The editor and the web extension's analysis reports what `bynk check` reports of the same project
/// (#5192): a typed seed is checked against the lock the analysis reads.
fn with_bogus_field(mut files: HashMap<PathBuf, String>) -> HashMap<PathBuf, String> {
    let tests = files.get_mut(Path::new("tests/shop.bynk")).unwrap();
    *tests = tests.replacen("owner: \"ann\",", "owner: \"ann\",\n    bogus: 1,", 1);
    files
}

#[test]
fn the_editor_checks_a_typed_seed_against_the_lock_it_reads() {
    assert_eq!(
        seed_errors(&with_bogus_field(project(true))),
        vec!["bynk.test.seed_unknown_field".to_string()]
    );
}

#[test]
fn the_editor_checks_a_typed_seed_at_a_version_the_lock_never_recorded() {
    let mut files = project(true);
    let tests = files.get_mut(Path::new("tests/shop.bynk")).unwrap();
    *tests = tests.replacen("seed Cart(\"a\") at 1", "seed Cart(\"a\") at 9", 1);
    assert_eq!(
        seed_errors(&files),
        vec!["bynk.test.seed_unknown_version".to_string()]
    );
}

#[test]
fn the_editor_reports_no_typed_seed_error_where_no_lock_is_read() {
    assert_eq!(
        seed_errors(&with_bogus_field(project(false))),
        Vec::<String>::new()
    );
}

/// The web extension's whole-project entry (`analyse_in_memory_project`) reads no lock at all, even one
/// in its file map, so it does not check a typed seed against a history it never looked at, as the
/// build under `SchemaLock::Off` does not. Pinned so a change to read the lock is a decision (#5192).
#[test]
fn the_web_extension_entry_reads_no_lock_and_checks_no_typed_seed() {
    let codes = |files: &HashMap<PathBuf, String>| -> Vec<String> {
        bynk_driver::project::analyse_in_memory_project(
            files,
            BuildTarget::Bundle,
            bynk_check::firstparty::Platform::Cloudflare,
        )
        .errors
        .iter()
        .map(|a| a.error.category.to_string())
        .filter(|c| c.starts_with("bynk.test.seed_"))
        .collect()
    };
    assert_eq!(
        codes(&with_bogus_field(project(true))),
        Vec::<String>::new()
    );
    assert_eq!(
        codes(&with_bogus_field(project(false))),
        Vec::<String>::new()
    );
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
