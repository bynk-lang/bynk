//! #5215, #5216: a test `let` bound to a literal and compared with another literal builds (the
//! emitted `const a = 1` had the literal type `1`, so `expect a == 2` was TS2367), and the
//! comparison printer shows `Instant` and `Duration` as Bynk writes them, as the `is` printer
//! does. Drives the real `bynk test` CLI against `fixtures/behaviour/test_let_literals_and_printers`.
//!
//! Skips on Windows and, loudly, when no TypeScript runner is on `PATH`; `BYNK_REQUIRE_TSC`
//! makes the skip a failure.

use std::path::PathBuf;
use std::process::Command;

#[path = "../require/mod.rs"]
mod require;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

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

#[test]
fn a_literal_let_builds_and_a_comparison_prints_instants_and_durations_as_bynk_does() {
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
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/test_let_literals_and_printers");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("test-let-literals-and-printers")
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(&fixture)
        .arg("--output")
        .arg(&out_root)
        .output()
        .expect("run bynk test");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    // #5215: it builds, and every deliberately failing case fails at run time.
    assert!(
        !all.contains("TS2367") && !all.contains("tsc reported") && !all.contains("tsc_failed"),
        "{all}"
    );
    for failing in [
        "✗ an int literal then another",
        "✗ an instant literal then another",
        "✗ two literals",
        "✗ text, flag and negative literals",
        "✗ a duration",
        "✗ an instant in a record",
        "✗ a duration in an option",
        "✗ the same instant in a record, with is",
    ] {
        assert!(all.contains(failing), "{all}");
    }
    assert!(all.contains("✓ equal literals pass"), "{all}");
    assert!(all.contains("1 passed, 8 failed."), "{all}");
    assert!(!out.status.success(), "{all}");
    // The values the literal `let`s hold are what the failure shows.
    assert!(all.contains("actual:   1 == 2"), "{all}");
    assert!(all.contains("actual:   \"x\" == \"y\""), "{all}");
    // #5216: the comparison printer shows an `Instant` and a `Duration` as Bynk writes them,
    // directly and inside an `Option` and a record.
    for shown in [
        "actual:   Instant.fromEpochMillis(0) == Instant.fromEpochMillis(5)",
        "actual:   3.seconds == 4.seconds",
        "actual:   Some(3.seconds) == Some(4.seconds)",
        "actual:   { order: \"o1\", qty: 3, at: Instant.fromEpochMillis(0), ttl: 1.minute } == { order: \"o1\", qty: 3, at: Instant.fromEpochMillis(5), ttl: 1.minute }",
    ] {
        assert!(all.contains(shown), "missing `{shown}` in:\n{all}");
    }
    // ... as the `is` printer shows the same record.
    assert!(
        all.contains(
            "h was Some({ order: \"o1\", qty: 3, at: Instant.fromEpochMillis(0), ttl: 1.minute })"
        ),
        "{all}"
    );
    // Neither prints a bare millisecond count for one.
    assert!(!all.contains("actual:   0 == 5"), "{all}");
    assert!(!all.contains("3000 == 4000"), "{all}");
}
