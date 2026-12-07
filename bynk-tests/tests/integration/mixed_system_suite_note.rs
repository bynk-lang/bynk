//! #5059: the note on `bynk.tier.mixed_system_suite` says how a `system` case addresses a service
//! and where it runs. A negative fixture's `expected_error.txt` matches the code only, so the note
//! text is pinned here, as in `cors_origin_shapes.rs`.

use bynk_driver::project::{ProjectFailure, compile_project};
use bynk_syntax::error::CompileError;

const EVENTS: &str = "context events\n\nservice api from http {\n  on GET(\"/last\") () -> Effect[HttpResult[Int]] by Visitor {\n    Ok(0)\n  }\n}\n\nfn one() -> Int { 1 }\n";

fn errors(suite: &str) -> Vec<CompileError> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("bynk_mixed_system_{}_{n}", std::process::id()));
    let src = root.join("src");
    std::fs::create_dir_all(src.join("tests")).unwrap();
    std::fs::write(src.join("events.bynk"), EVENTS).unwrap();
    std::fs::write(src.join("tests/events.test.bynk"), suite).unwrap();
    let out = match compile_project(&bynk_testkit::compile_options_single(src)) {
        Ok(_) => Vec::new(),
        Err(f) => ProjectFailure::flatten(f),
    };
    let _ = std::fs::remove_dir_all(&root);
    out
}

fn note_of(suite: &str) -> String {
    let errs = errors(suite);
    let e = errs
        .iter()
        .find(|e| e.category == "bynk.tier.mixed_system_suite")
        .unwrap_or_else(|| panic!("a mixed-suite error: {errs:?}"));
    e.notes.join("\n")
}

#[test]
fn a_system_case_among_unit_cases_is_told_how_to_address_a_service() {
    let note = note_of(
        "suite events\n\ncase \"unit\" {\n  expect one() == 1\n}\n\ncase \"sys\" as system {\n  let r <- api.GET(\"/last\") by Visitor\n  expect r is Ok(0)\n}\n",
    );
    // An `http` service is addressed by name; an `on call` handler by its context path.
    assert!(note.contains("by its name (`api.GET(…)`"), "{note}");
    assert!(
        note.contains("`<context>.<service>.<handler>(…)`"),
        "{note}"
    );
    assert!(!note.contains("`events.<service>(…)`"), "{note}");
    // It runs against the Workers runtime, locally unless `--against` is given.
    assert!(note.contains("bynk test --against"), "{note}");
    assert!(!note.contains("runs against deployed Workers,"), "{note}");
}

#[test]
fn a_unit_case_in_a_system_suite_is_still_told_to_move_out() {
    let note = note_of(
        "suite events as system {\n  case \"sys\" {\n    let r <- api.GET(\"/last\") by Visitor\n    expect r is Ok(0)\n  }\n\n  case \"unit\" as unit {\n    expect one() == 1\n  }\n}\n",
    );
    assert!(
        note.contains("move this case into a separate `suite events` without `as system`"),
        "{note}"
    );
    // The shared opening says where a `system` case runs.
    assert!(note.contains("bynk test --against"), "{note}");
}
