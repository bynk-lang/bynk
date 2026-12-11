//! #5364: an unknown name in an observation predicate that is close to a parameter of the observed
//! operation (`expect Events.emit called with events == …`) is told the parameter. The note and the
//! suggestion are pinned here, since a negative fixture's `expected_error.txt` matches the code only.

use bynk_driver::project::{ProjectFailure, compile_project};
use bynk_syntax::error::CompileError;

const FEED: &str = "context demo.feed\n\nconsumes bynk { Events }\nexports transparent { Done }\n\nevent Done = { n: Int }\n\nservice api from http {\n  on POST(\"/finish\") () -> Effect[HttpResult[()]] by Visitor given Events {\n    let _ <- Events.emit[Done](Done { n: 1 })\n    Ok(())\n  }\n}\n";

fn errors(expect: &str) -> Vec<CompileError> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "bynk_observe_param_hint_{}_{n}",
        std::process::id()
    ));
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

fn unknown_names(errors: &[CompileError]) -> Vec<&CompileError> {
    errors
        .iter()
        .filter(|e| e.category == "bynk.resolve.unknown_name")
        .collect()
}

#[test]
fn a_longer_spelling_of_a_parameter_suggests_it() {
    let errs = errors("expect Events.emit called with eventPayload == Done { n: 1 }");
    let u = unknown_names(&errs);
    assert_eq!(u.len(), 1, "{errs:?}");
    assert!(
        u[0].notes
            .iter()
            .any(|n| n.contains("did you mean `event`?")),
        "{:?}",
        u[0].notes
    );
    assert_eq!(u[0].suggestions.len(), 1, "{:?}", u[0].suggestions);
}

#[test]
fn a_near_miss_of_a_parameter_suggests_it() {
    let errs = errors("expect Events.emit called with events == Done { n: 1 }");
    let u = unknown_names(&errs);
    assert_eq!(u.len(), 1, "{errs:?}");
    assert!(
        u[0].notes
            .iter()
            .any(|n| n.contains("did you mean `event`?")),
        "{:?}",
        u[0].notes
    );
    assert_eq!(u[0].suggestions.len(), 1, "{:?}", u[0].suggestions);
}

#[test]
fn an_unrelated_unknown_name_gets_no_suggestion() {
    let errs = errors("expect Events.emit called with banana == Done { n: 1 }");
    let u = unknown_names(&errs);
    assert_eq!(u.len(), 1, "{errs:?}");
    assert!(
        u[0].notes.iter().all(|n| !n.contains("did you mean")),
        "{:?}",
        u[0].notes
    );
    assert!(u[0].suggestions.is_empty());
}
