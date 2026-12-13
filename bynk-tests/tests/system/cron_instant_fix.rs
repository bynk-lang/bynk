//! #5366: `bynk check --fix` migrates the v0.644.0 cron change, where the scheduled time became an
//! `Instant`: a handler's `at: Int` parameter, and an `Int` address in a test's `svc.schedule(…)`.
//!
//! Each case copies a negative fixture, runs the real `bynk check --fix`, and holds the rewritten file
//! to the exact text the Upgrading entry prescribes. A form with no mechanical rewrite is left alone, and
//! its diagnostic stays.

use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/negative/{name}"))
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

/// A scratch copy of fixture `name`.
fn copy(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("cron-instant-fix")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    copy_tree(&fixture(name), &dir);
    dir
}

/// Run `bynk check` on `dir` (with `--fix` when asked): its success and its combined output.
fn check(dir: &Path, fix: bool) -> (bool, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"));
    cmd.arg("check");
    if fix {
        cmd.arg("--fix");
    }
    let out = cmd.arg(dir).output().expect("run bynk check");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap_or_else(|e| panic!("read {file}: {e}"))
}

/// Fix fixture `name` and return the text of `file` before and after, asserting that the fixed project
/// checks clean.
fn fixed(name: &str, file: &str) -> (String, String) {
    let dir = copy(name);
    let before = read(&dir, file);
    check(&dir, true);
    let (clean, text) = check(&dir, false);
    assert!(clean, "{name} checks clean once fixed:\n{text}");
    (before, read(&dir, file))
}

#[test]
fn an_int_time_parameter_becomes_an_instant_and_its_reads_become_milliseconds() {
    let (before, after) = fixed("5366_cron_at_int", "src/jobs.bynk");
    let want = before
        .replace("(at: Int)", "(at: Instant)")
        .replace(
            "let next = at + 86400000",
            "let next = at.toEpochMillis() + 86400000",
        )
        .replace("if next > at {", "if next > at.toEpochMillis() {");
    assert_eq!(after, want);
}

#[test]
fn a_field_shorthand_an_interpolation_and_an_argument_are_all_read_as_milliseconds() {
    let (before, after) = fixed("5366_cron_at_int_reads", "src/jobs.bynk");
    let want = before
        .replace("(at: Int) -> Effect", "(at: Instant) -> Effect")
        .replace(
            "Job { at, label: \"sweep\" }",
            "Job { at: at.toEpochMillis(), label: \"sweep\" }",
        )
        .replace("\"at \\(at) done\"", "\"at \\(at.toEpochMillis()) done\"")
        .replace("describe(at)", "describe(at.toEpochMillis())");
    assert_eq!(after, want);
}

#[test]
fn an_unread_int_time_parameter_is_only_its_type() {
    let (before, after) = fixed("5366_cron_at_int_unused", "src/jobs.bynk");
    assert_eq!(after, before.replace("at: Int)", "at: Instant)"));
}

#[test]
fn a_body_that_binds_the_name_again_is_left_alone() {
    let dir = copy("5366_cron_at_int_rebound");
    let before = read(&dir, "src/jobs.bynk");
    check(&dir, true);
    assert_eq!(read(&dir, "src/jobs.bynk"), before, "no mechanical rewrite");
    let (clean, text) = check(&dir, false);
    assert!(
        !clean && text.contains("bynk.cron.bad_params"),
        "the diagnostic stays:\n{text}"
    );
}

/// Each form that binds the parameter's name again, so a read after it may mean the new binding: the
/// body is left as it is, and the diagnostic stays.
#[test]
fn a_pattern_that_binds_the_name_again_is_left_alone() {
    for name in ["5366_cron_at_int_let_else", "5366_cron_at_int_destructured"] {
        let dir = copy(name);
        let before = read(&dir, "src/jobs.bynk");
        check(&dir, true);
        assert_eq!(
            read(&dir, "src/jobs.bynk"),
            before,
            "{name}: no mechanical rewrite"
        );
        let (clean, text) = check(&dir, false);
        assert!(
            !clean && text.contains("bynk.cron.bad_params"),
            "{name}: the diagnostic stays:\n{text}"
        );
    }
}

#[test]
fn an_int_schedule_address_is_wrapped_whole() {
    let (before, after) = fixed("5366_schedule_int_address", "tests/jobs.bynk");
    let want = before
        .replace(
            "\"0 0 * * *\", 3600000)",
            "\"0 0 * * *\", Instant.fromEpochMillis(3600000))",
        )
        .replace(
            "\"0 0 * * *\", 5 * 86400000 + 1)",
            "\"0 0 * * *\", Instant.fromEpochMillis(5 * 86400000 + 1))",
        );
    assert_eq!(after, want);
}

#[test]
fn an_address_that_is_not_an_int_is_left_alone() {
    let dir = copy("5366_schedule_not_int_address");
    let before = read(&dir, "tests/jobs.bynk");
    check(&dir, true);
    assert_eq!(
        read(&dir, "tests/jobs.bynk"),
        before,
        "no mechanical rewrite"
    );
    let (clean, text) = check(&dir, false);
    assert!(
        !clean && text.contains("bynk.types.argument_mismatch"),
        "the diagnostic stays:\n{text}"
    );
}
