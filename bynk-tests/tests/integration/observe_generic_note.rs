//! #5060: an observation of a generic operation with no type argument (`Events.emit called with
//! event == …`) keeps its type mismatch and says to name the event. A negative fixture's
//! `expected_error.txt` matches the code only, so the note is pinned here, as in `cors_origin_shapes.rs`.

use bynk_driver::project::{ProjectFailure, compile_project};
use bynk_syntax::error::CompileError;

const FEED: &str = "context demo.feed\n\nconsumes bynk { Events }\nexports transparent { Done }\n\nevent Done = { n: Int }\n\nservice api from http {\n  on POST(\"/finish\") () -> Effect[HttpResult[()]] by Visitor given Events {\n    let _ <- Events.emit[Done](Done { n: 1 })\n    Ok(())\n  }\n}\n";

fn errors(expect: &str) -> Vec<CompileError> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("bynk_observe_note_{}_{n}", std::process::id()));
    let src = root.join("src");
    std::fs::create_dir_all(src.join("demo")).unwrap();
    std::fs::create_dir_all(src.join("tests")).unwrap();
    std::fs::write(src.join("demo/feed.bynk"), FEED).unwrap();
    let suite = format!(
        "suite demo.feed {{\n  case \"payload\" {{\n    let r <- api.POST(\"/finish\") by Visitor\n    expect r is Ok(_)\n    {expect}\n  }}\n}}\n"
    );
    std::fs::write(src.join("tests/feed.test.bynk"), suite).unwrap();
    let out = match compile_project(&bynk_testkit::compile_options_single(src)) {
        Ok(_) => Vec::new(),
        Err(f) => ProjectFailure::flatten(f),
    };
    let _ = std::fs::remove_dir_all(&root);
    out
}

fn mismatches(errors: &[CompileError]) -> Vec<&CompileError> {
    errors
        .iter()
        .filter(|e| e.category == "bynk.types.type_mismatch")
        .collect()
}

fn names_the_type_argument(e: &CompileError) -> bool {
    e.notes.iter().any(|n| {
        n.contains("`Events.emit` is generic over `E`")
            && n.contains("`Events.emit[…] called with …`")
    })
}

#[test]
fn the_bare_form_is_told_to_name_the_event() {
    let errs = errors("expect Events.emit called with event == Done { n: 1 }");
    let m = mismatches(&errs);
    assert_eq!(m.len(), 1, "{errs:?}");
    assert!(names_the_type_argument(m[0]), "{:?}", m[0].notes);
}

#[test]
fn a_mismatch_that_names_no_type_parameter_is_not_told_to() {
    let errs = errors("expect Events.emit called with event == event && 1 == \"x\"");
    let m = mismatches(&errs);
    assert!(!m.is_empty(), "{errs:?}");
    assert!(
        m.iter()
            .filter(|e| !e.message.contains("`E`"))
            .all(|e| !names_the_type_argument(e)),
        "{errs:?}"
    );
}

#[test]
fn the_named_form_has_no_mismatch() {
    let errs = errors("expect Events.emit[Done] called with event == Done { n: 2 } && 1 == \"x\"");
    assert!(
        mismatches(&errs)
            .iter()
            .all(|e| !names_the_type_argument(e)),
        "{errs:?}"
    );
}
