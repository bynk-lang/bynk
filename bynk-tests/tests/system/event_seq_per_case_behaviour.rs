//! #5319: the default event id (`test-event-N`) a case sees does not depend on the cases that ran
//! before it. The emitted `__bynkEventSeq` counter was module-level and never reset, so the second
//! case of a full run saw `test-event-2` where `--case` alone saw `test-event-1`. Drives the real
//! `bynk test` CLI against `fixtures/behaviour/5319_event_seq_per_case`: every case passes in a full
//! run and, run alone, under `--case`.
//!
//! Skips on Windows and, loudly, when no TypeScript runner is on `PATH`; `BYNK_REQUIRE_TSC`
//! makes the skip a failure.

use std::path::PathBuf;
use std::process::Command;

#[path = "../require/mod.rs"]
mod require;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

const CASES: [&str; 4] = [
    "first",
    "second",
    "third, at integration",
    "two deliveries in one case count on from 1",
];

fn have_runner() -> bool {
    let has = |name: &str| {
        Command::new(if cfg!(windows) { "where" } else { "which" })
            .arg(name)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    has("tsx") || (has("tsc") && has("node")) || has("npx")
}

fn run(out_dir: &str, case: Option<&str>) -> (bool, String) {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/5319_event_seq_per_case");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(out_dir)
        .join("out");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"));
    cmd.arg("test").arg(&fixture).arg("--output").arg(&out_root);
    if let Some(case) = case {
        cmd.arg("--case").arg(case);
    }
    let out = cmd.output().expect("run bynk test");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), all)
}

#[test]
fn the_default_event_id_counts_from_one_in_every_case() {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return;
    }
    if !have_runner() {
        if require::is_required(REQUIRE_ENV) {
            panic!("no TypeScript runner on PATH, but {REQUIRE_ENV} is set");
        }
        eprintln!("skipping: no TypeScript runner (tsx or tsc+node) on PATH");
        return;
    }
    // A full run: every case passes, whatever ran before it.
    let (ok, all) = run("event-seq-full", None);
    assert!(ok && all.contains("4 passed, 0 failed."), "{all}");
    // Each case alone: the same outcome.
    for case in CASES {
        let (ok, all) = run("event-seq-case", Some(case));
        assert!(ok && all.contains("1 passed, 0 failed."), "{case}:\n{all}");
    }
}
