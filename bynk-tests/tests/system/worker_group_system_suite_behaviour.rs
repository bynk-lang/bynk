//! #5368: a `system` suite over a context in a `[deploy.workers]` group compiles and runs.
//!
//! The generated test module imports the Worker the suite drives. A group member's Worker is its
//! group's (`workers/core/shop-stock.handlers.js`, `workers/core/index.js`), not a per-context
//! `workers/shop-stock/` directory, which a group does not have: the import failed with TS2307.
//!
//! Drives the real `bynk test` against `behaviour/5368_system_suite_worker_group`, a two-context
//! group with a `system` suite over one member; skips loudly without `tsc` and `node`, as
//! `mutate_requires_claim_behaviour` does. It is a behaviour fixture, not a `positive/` one, because
//! the positive corpus's generic sweeps read every `workers/<dir>/index.ts` as a standalone
//! Worker's entry, which a group's is not.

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

#[test]
fn a_system_suite_over_a_worker_group_member_compiles_and_passes() {
    if !can_run() {
        return;
    }
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/5368_system_suite_worker_group");
    let scratch = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("worker-group-system-suite");
    let _ = std::fs::remove_dir_all(&scratch);
    let project = scratch.join("project");
    copy_tree(&fixture, &project);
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
    assert!(
        doc.get("error").is_none(),
        "the suite compiles (no TS2307 on a per-context Worker directory):\n{doc:#}"
    );
    assert_eq!(doc["passed"], 3, "{doc:#}");
    assert_eq!(doc["failed"], 0, "{doc:#}");
    // Every case of both suites runs at the system tier and passes: the first-listed member,
    // the first calling the second (which runs with its own KV namespace, not the caller's), and
    // the second-listed member.
    let cases: Vec<&serde_json::Value> = doc["suites"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["cases"].as_array().unwrap())
        .collect();
    assert_eq!(cases.len(), 3, "{doc:#}");
    for case in cases {
        assert_eq!(case["tier"], "system", "{doc:#}");
        assert_eq!(case["outcome"], "pass", "{doc:#}");
    }
}
