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

/// The fixture with a field the lock never recorded added to its typed seed (#5192).
fn with_bogus_field(mut files: HashMap<PathBuf, String>) -> HashMap<PathBuf, String> {
    let tests = files.get_mut(Path::new("tests/shop.bynk")).unwrap();
    *tests = tests.replacen("owner: \"ann\",", "owner: \"ann\",\n    bogus: 1,", 1);
    files
}

// The editor and the web extension's analysis report what `bynk check` reports of the same project
// (#5192): a typed seed is checked against the lock the analysis reads.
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

/// The web extension's whole-project entry (`analyse_in_memory_project`) reads the lock in its file map as
/// the editor's does (#5202): present, a typed seed is checked against it; absent, none is.
fn web_seed_errors(files: &HashMap<PathBuf, String>) -> Vec<String> {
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
}

#[test]
fn the_web_extension_entry_checks_a_typed_seed_against_the_lock_in_its_file_map() {
    assert_eq!(
        web_seed_errors(&with_bogus_field(project(true))),
        vec!["bynk.test.seed_unknown_field".to_string()]
    );
    assert_eq!(web_seed_errors(&project(true)), Vec::<String>::new());
}

#[test]
fn the_web_extension_entry_reports_no_typed_seed_error_without_a_lock() {
    assert_eq!(
        web_seed_errors(&with_bogus_field(project(false))),
        Vec::<String>::new()
    );
}

/// Every lock-related and typed-seed diagnostic of a project, by the entry named.
fn lock_diagnostics(files: &HashMap<PathBuf, String>, web: bool) -> Vec<String> {
    let all: Vec<String> = if web {
        bynk_driver::project::analyse_in_memory_project(
            files,
            BuildTarget::Bundle,
            bynk_check::firstparty::Platform::Cloudflare,
        )
        .errors
        .iter()
        .map(|a| a.error.category.to_string())
        .collect()
    } else {
        bynk_driver::project::analyse_in_memory_project_tables(files)
            .errors
            .iter()
            .map(|a| a.error.category.to_string())
            .collect()
    };
    let mut kept: Vec<String> = all
        .into_iter()
        .filter(|c| {
            c.starts_with("bynk.test.seed_")
                || c.starts_with("bynk.agent.")
                || c == "bynk.project.schema_registry_corrupt"
        })
        .collect();
    kept.sort();
    kept
}

/// The web extension reports the typed-seed and lock diagnostics the language server's analysis does,
/// for the same project (#5202), and each scenario is pinned to the codes it must report, so the lock
/// being read is shown and not merely agreed on: with a lock and a bad seed, with a lock the source has
/// drifted from, with a lock that is corrupt, and with no lock.
#[test]
fn the_web_extension_and_the_editor_report_the_same_lock_diagnostics() {
    let drifted = {
        let mut files = project(true);
        let src = files.get_mut(Path::new("src/shop.bynk")).unwrap();
        // A stored field changes type, which the lock records as a non-additive change.
        let changed = src.replacen(
            "store total: Cell[Int] = 0",
            "store total: Cell[String] = \"\"",
            1,
        );
        assert_ne!(*src, changed, "the drift edit must apply");
        *src = changed;
        files
    };
    let corrupt = {
        let mut files = project(true);
        files.insert(PathBuf::from("bynk.schema.lock"), "not a lock".to_string());
        files
    };
    let scenarios: [(&str, HashMap<PathBuf, String>, &[&str]); 4] = [
        (
            "a lock and a bad seed",
            with_bogus_field(project(true)),
            &["bynk.test.seed_unknown_field"],
        ),
        (
            "a lock and source that drifted from it",
            drifted,
            &["bynk.agent.migrate_incomplete"],
        ),
        (
            "a corrupt lock",
            corrupt,
            &["bynk.project.schema_registry_corrupt"],
        ),
        ("no lock", with_bogus_field(project(false)), &[]),
    ];
    for (name, files, expected) in scenarios {
        let web = lock_diagnostics(&files, true);
        assert_eq!(web, lock_diagnostics(&files, false), "{name}");
        assert_eq!(web, expected, "{name}: the codes it reports");
    }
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
