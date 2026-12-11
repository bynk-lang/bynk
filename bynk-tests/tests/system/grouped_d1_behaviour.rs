//! #5390: a `D1` database of a context in a `[deploy.workers]` group has one name everywhere: the
//! group's directory plus the capability (`core-notes`), as `bynk build --target workers` and
//! `bynk deploy` write it. `bynk check` and `bynk test` used to read the migrations under the
//! member's name (`shop-pricing-notes`) because their bundle compile knows no groups, so no
//! directory name served both a test run and a deploy.
//!
//! Drives the real CLI against `behaviour/5390_grouped_d1`, whose `migrations/core-notes/` creates
//! the table a `system` case reads; skips loudly without `tsc` and `node`, as
//! `worker_group_system_suite_behaviour` does.

use std::path::{Path, PathBuf};
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

fn tool_exists(name: &str) -> bool {
    let finder = if cfg!(windows) { "where" } else { "which" };
    Command::new(finder)
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn can_run() -> bool {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return false;
    }
    if !(tool_exists("tsc") && tool_exists("node")) {
        assert!(
            std::env::var(REQUIRE_ENV).is_err(),
            "no tsc+node on PATH, but {REQUIRE_ENV} is set"
        );
        eprintln!("skipping: no tsc+node on PATH");
        return false;
    }
    true
}

/// Copy `from` to `to`, files and directories alike.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn project(scratch: &str) -> (PathBuf, PathBuf) {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/behaviour/5390_grouped_d1");
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    let project = scratch.join("project");
    copy_tree(&fixture, &project);
    (scratch, project)
}

#[test]
fn check_finds_the_groups_migrations_for_the_groups_database() {
    let (_, project) = project("grouped-d1-check");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(&project)
        .output()
        .expect("run bynk check");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(
        !text.contains("migrations_unused"),
        "`migrations/core-notes/` belongs to the group's database:\n{text}"
    );
}

#[test]
fn a_system_case_reads_the_table_the_groups_migration_creates() {
    if !can_run() {
        return;
    }
    let (scratch, project) = project("grouped-d1-test");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(&project)
        .arg("--output")
        .arg(scratch.join("out"))
        .args(["--format", "json"])
        .output()
        .expect("run bynk test");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!(
            "a JSON document: {e}\n{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    assert!(doc.get("error").is_none(), "{doc:#}");
    assert_eq!(doc["passed"], 1, "{doc:#}");
    assert_eq!(doc["failed"], 0, "{doc:#}");
}
