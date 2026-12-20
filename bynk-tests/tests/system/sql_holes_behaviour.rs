//! The sql-prefix track, S2: a `sql"…"` statement with holes runs against D1 and binds its values.
//!
//! Drives the real CLI against `behaviour/5497_sql_holes`: a `system` case runs a holed `Ledger.run`
//! and `Ledger.all` against a real D1 database and reads back what bound (an `Int`, a `Bool` as 1, a
//! `None` as NULL), and a unit case reads the `(text, params)` an `activatedSql`-shaped function
//! lowers to, and a `select[T]` and a `firstAs[T]` over a holed `Sql` tail. Skips loudly without `tsc` and `node`.
//!
//! The Postgres half (`behaviour/5498_sql_postgres`) does the same through `Postgres.run`, `all`,
//! `first` and `transaction` against a real PGlite database, where a `Bool` binds as a boolean, an
//! `Option` as NULL and a hand-written `PgJson` as itself; it also needs `npm`, which installs PGlite.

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

fn project(fixture: &str, scratch: &str) -> (PathBuf, PathBuf) {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour")
        .join(fixture);
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    let project = scratch.join("project");
    copy_tree(&fixture, &project);
    (scratch, project)
}

/// Run `bynk test` over a copy of the fixture and assert `passed` cases and no failure.
fn run_fixture(fixture: &str, scratch: &str, passed: u64) {
    let (scratch, project) = project(fixture, scratch);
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
    assert_eq!(doc["passed"], passed, "{doc:#}");
    assert_eq!(doc["failed"], 0, "{doc:#}");
}

#[test]
fn a_holed_statement_binds_its_values_in_order() {
    if can_run() {
        run_fixture("5497_sql_holes", "sql-holes-test", 3);
    }
}

#[test]
fn a_holed_statement_binds_its_values_for_postgres() {
    if can_run() && tool_exists("npm") {
        run_fixture("5498_sql_postgres", "sql-holes-postgres-test", 2);
    }
}
