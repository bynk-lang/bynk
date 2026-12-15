//! #5178 (ruling (a) of #4992): `bynk.option.error_discarded` warns where a `Result`'s error is
//! dropped into a literal `None`: a `match` arm `Err(_) => None`, the `if` equivalents, and
//! `let Ok(p) = r else { None }`. `.ok()` is the deliberate form and is silent.
//!
//! The lint is a checker warning, so it is driven through the real `bynk check` on a scratch
//! project (the `--fix` flag applies its one machine-applicable rewrite).

use std::path::PathBuf;
use std::process::Command;

const CODE: &str = "bynk.option.error_discarded";

/// A commons with a `parse` returning a `Result`, then `body` (more declarations).
fn source(body: &str) -> String {
    format!(
        "commons demo {{\n  fn parse(raw: String) -> Result[Int, String] {{\n    Int.parse(raw).okOr(\"not a number\")\n  }}\n\n{body}\n}}\n"
    )
}

fn project(tag: &str, source: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bynk-5178-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/demo.bynk"), source).unwrap();
    dir
}

fn check(dir: &PathBuf, fix: bool) -> (bool, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"));
    cmd.arg("check").arg(dir).args(["--format", "short"]);
    if fix {
        cmd.arg("--fix");
    }
    let out = cmd.output().expect("bynk check runs");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.success(), s)
}

/// `check` of `body`: it must succeed (a warning never fails), and the report is returned.
fn report(tag: &str, body: &str) -> String {
    let dir = project(tag, &source(body));
    let (ok, out) = check(&dir, false);
    assert!(ok, "a warning never fails the check:\n{out}");
    out
}

fn fires(tag: &str, body: &str) {
    let out = report(tag, body);
    assert!(out.contains(&format!("warning[{CODE}]")), "{out}");
}

fn silent(tag: &str, body: &str) {
    let out = report(tag, body);
    assert!(!out.contains(CODE), "{out}");
}

#[test]
fn an_err_underscore_arm_answering_none_is_a_warning() {
    fires(
        "arm",
        "  fn first(raw: String) -> Option[Int] {\n    match parse(raw) {\n      Ok(v) => Some(v + 1),\n      Err(_) => None,\n    }\n  }",
    );
}

#[test]
fn a_braced_none_counts() {
    fires(
        "braced",
        "  fn first(raw: String) -> Option[Int] {\n    match parse(raw) {\n      Ok(v) => Some(v + 1),\n      Err(_) => { None },\n    }\n  }",
    );
}

#[test]
fn effect_pure_none_counts() {
    fires(
        "pure",
        "  fn first(raw: String) -> Effect[Option[Int]] {\n    match parse(raw) {\n      Ok(v) => Effect.pure(Some(v)),\n      Err(_) => Effect.pure(None),\n    }\n  }",
    );
}

#[test]
fn the_if_equivalents_are_warnings() {
    fires(
        "if-err",
        "  fn first(raw: String) -> Option[Int] {\n    let r = parse(raw)\n    if r.isErr() { None } else { Some(1) }\n  }",
    );
    fires(
        "if-ok",
        "  fn first(raw: String) -> Option[Int] {\n    let r = parse(raw)\n    if r.isOk() { Some(1) } else { None }\n  }",
    );
}

#[test]
fn a_let_else_answering_none_is_a_warning() {
    fires(
        "let-else",
        "  fn first(raw: String) -> Option[Int] {\n    let Ok(v) = parse(raw) else { None }\n    Some(v + 1)\n  }",
    );
}

#[test]
fn shapes_that_name_or_keep_the_error_are_silent() {
    // A named payload reads the error.
    silent(
        "named",
        "  fn first(raw: String) -> Option[Int] {\n    match parse(raw) {\n      Ok(v) => Some(v),\n      Err(e) => None,\n    }\n  }",
    );
    // `Ok(None)` keeps a `Result`.
    silent(
        "ok-none",
        "  fn first(raw: String) -> Result[Option[Int], String] {\n    match parse(raw) {\n      Ok(v) => Ok(Some(v)),\n      Err(_) => Ok(None),\n    }\n  }",
    );
    // Another body.
    silent(
        "other-body",
        "  fn first(raw: String) -> Option[Int] {\n    match parse(raw) {\n      Ok(v) => Some(v),\n      Err(_) => Some(0),\n    }\n  }",
    );
    // A guarded arm.
    silent(
        "guarded",
        "  fn first(raw: String, strict: Bool) -> Option[Int] {\n    match parse(raw) {\n      Ok(v) => Some(v),\n      Err(_) if strict => None,\n      Err(_) => Some(0),\n    }\n  }",
    );
    // `.ok()` is the deliberate discard.
    silent(
        "ok-method",
        "  fn first(raw: String) -> Option[Int] {\n    parse(raw).ok()\n  }",
    );
    // An `Option` match with a `None` arm is not a `Result`.
    silent(
        "option",
        "  fn first(o: Option[Int]) -> Option[Int] {\n    match o {\n      Some(v) => Some(v),\n      None => None,\n    }\n  }",
    );
    // `isNone` on an `Option` is not `isErr` on a `Result`.
    silent(
        "option-if",
        "  fn first(o: Option[Int]) -> Option[Int] {\n    if o.isNone() { None } else { Some(1) }\n  }",
    );
}

#[test]
fn the_fix_rewrites_the_two_arm_match_to_ok() {
    let dir = project(
        "fix",
        &source(
            "  fn first(raw: String) -> Option[Int] {\n    match parse(raw) {\n      Ok(v) => Some(v),\n      Err(_) => None,\n    }\n  }",
        ),
    );
    let (ok, out) = check(&dir, true);
    assert!(ok, "{out}");
    let fixed = std::fs::read_to_string(dir.join("src/demo.bynk")).unwrap();
    assert!(fixed.contains("parse(raw).ok()"), "{fixed}");
    assert!(!fixed.contains("Err(_)"), "{fixed}");
    let (ok, again) = check(&dir, false);
    assert!(
        ok && !again.contains(CODE),
        "the fixed code is clean:\n{again}"
    );
}

#[test]
fn a_match_that_is_not_exactly_the_two_arm_shape_is_flagged_without_a_fix() {
    // `Ok(v) => Some(v + 1)` is not `r.ok()`.
    let dir = project(
        "nofix",
        &source(
            "  fn first(raw: String) -> Option[Int] {\n    match parse(raw) {\n      Ok(v) => Some(v + 1),\n      Err(_) => None,\n    }\n  }",
        ),
    );
    let (_, out) = check(&dir, true);
    assert!(out.contains(CODE), "still reported after --fix:\n{out}");
    let src = std::fs::read_to_string(dir.join("src/demo.bynk")).unwrap();
    assert!(src.contains("Err(_) => None"), "left untouched: {src}");
}

/// `--fix` on `body` must leave the file as it was, and the warning must remain.
fn left_untouched(tag: &str, body: &str) {
    let source = source(body);
    let dir = project(tag, &source);
    let (ok, out) = check(&dir, true);
    assert!(ok, "{out}");
    assert!(out.contains(CODE), "still reported after --fix:\n{out}");
    let after = std::fs::read_to_string(dir.join("src/demo.bynk")).unwrap();
    assert_eq!(after, source, "the file is left untouched");
}

#[test]
fn the_fix_is_withheld_when_the_shape_is_exact_but_the_scrutinee_or_the_keyword_gap_would_break_it()
{
    // A parenthesised scrutinee is not one of the forms that takes `.ok()` unparenthesised.
    left_untouched(
        "paren",
        "  fn first(raw: String) -> Option[Int] {\n    match (parse(raw)) {\n      Ok(v) => Some(v),\n      Err(_) => None,\n    }\n  }",
    );
    // A newline after `match` is not the exact `match ` the edit removes either.
    left_untouched(
        "newline",
        "  fn first(raw: String) -> Option[Int] {\n    match\n    parse(raw) {\n      Ok(v) => Some(v),\n      Err(_) => None,\n    }\n  }",
    );
    // More than one space after `match` is not the exact `match ` the edit removes.
    left_untouched(
        "gap",
        "  fn first(raw: String) -> Option[Int] {\n    match   parse(raw) {\n      Ok(v) => Some(v),\n      Err(_) => None,\n    }\n  }",
    );
}

#[test]
fn the_fix_is_withheld_when_the_arms_are_reversed() {
    left_untouched(
        "reversed",
        "  fn first(raw: String) -> Option[Int] {\n    match parse(raw) {\n      Err(_) => None,\n      Ok(v) => Some(v),\n    }\n  }",
    );
}

#[test]
fn a_comment_inside_the_match_is_never_deleted_by_fix() {
    left_untouched(
        "comment",
        "  fn first(raw: String) -> Option[Int] {\n    match parse(raw) {\n      Ok(v) => Some(v), // keep stale entries out\n      Err(_) => None,\n    }\n  }",
    );
}

// #5446: the `let … else` form has the fix the match form has.

#[test]
fn the_fix_rewrites_the_let_else_to_ok() {
    let dir = project(
        "fix-let-else",
        &source(
            "  fn first(raw: String) -> Option[Int] {\n    let Ok(v) = parse(raw) else { None }\n    Some(v + 1)\n  }",
        ),
    );
    let (ok, out) = check(&dir, true);
    assert!(ok, "{out}");
    let fixed = std::fs::read_to_string(dir.join("src/demo.bynk")).unwrap();
    assert!(
        fixed.contains("let Some(v) = parse(raw).ok() else { None }"),
        "{fixed}"
    );
    assert!(!fixed.contains("Ok(v)"), "{fixed}");
    let (ok, again) = check(&dir, false);
    assert!(
        ok && !again.contains(CODE),
        "the fixed code is clean:\n{again}"
    );
}

/// The golden: every warned `let … else` in `before.bynk` is rewritten to exactly `after.bynk`,
/// and the rewritten file is clean. (`alreadyDeliberate` is the `.ok()` form and is left alone.)
#[test]
fn the_fix_golden_for_the_let_else_form() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/fix_goldens/5446_let_else_ok");
    let before = std::fs::read_to_string(root.join("before.bynk")).unwrap();
    let after = std::fs::read_to_string(root.join("after.bynk")).unwrap();
    let dir = project("fix-let-else-golden", &before);
    let (ok, out) = check(&dir, true);
    assert!(ok, "{out}");
    let fixed = std::fs::read_to_string(dir.join("src/demo.bynk")).unwrap();
    assert_eq!(fixed, after, "the --fix output differs from after.bynk");
    let (ok, again) = check(&dir, false);
    assert!(ok && !again.contains(CODE), "the golden is clean:\n{again}");
}

#[test]
fn the_note_shows_the_let_else_spelling() {
    // The short format has no notes; the default (rendered) format does.
    let dir = project(
        "note-let-else",
        &source(
            "  fn first(raw: String) -> Option[Int] {\n    let Ok(v) = parse(raw) else { None }\n    Some(v + 1)\n  }",
        ),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(&dir)
        .output()
        .expect("bynk check runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains("`let Some(x) = r.ok() else { None }`"),
        "the note must show the `let Some(…) = r.ok() else` spelling:\n{text}"
    );
}

#[test]
fn the_let_else_fix_is_withheld_when_the_scrutinee_would_not_take_a_method_call() {
    // A parenthesised scrutinee is not one of the forms that takes `.ok()` unparenthesised.
    left_untouched(
        "let-else-paren",
        "  fn first(raw: String) -> Option[Int] {\n    let Ok(v) = (parse(raw)) else { None }\n    Some(v + 1)\n  }",
    );
}

#[test]
fn a_qualified_or_nested_let_else_pattern_is_not_rewritten_wrongly() {
    // The else arm answers something other than `None`: no warning, no change.
    silent(
        "let-else-other",
        "  fn first(raw: String) -> Option[Int] {\n    let Ok(v) = parse(raw) else { Some(0) }\n    Some(v + 1)\n  }",
    );
}
