//! #5361 (found by the #5339 upgrade runs, gap H1): `bynk check --fix` was refused, and wrote nothing,
//! when applying a fix made a *warning* appear. The case is an upgrade: a function with `1.days` (a
//! `bynk.duration.unit_agreement` error, with a machine-applicable fix) and, further down it, a
//! `let Ok(n) = (…) else { None }` that trips `bynk.option.error_discarded` and has no fix of its own
//! (a parenthesised scrutinee does not take `.ok()`; the plain form has had one since #5446, which would
//! clear the warning in the same run), which a project check only reaches once the function parses. Only a new *error* the fix introduces may stop a run; a warning,
//! even one the fix reveals, must not, and `--fix=<code>` follows the same rule. A fix that would
//! introduce a new *error* is still refused: that guard is pinned by the unit tests in
//! `bynk-driver/src/fix.rs`.

use std::path::PathBuf;

use bynk_driver::fix::{Scope, plan_project, plan_project_in};

const UPGRADE: &str = "commons b\n\n\
    fn parsed(text: String) -> Option[Int] {\n  \
        let day = 1.days\n  \
        let Ok(n) = (Json.decode[Int](text)) else { None }\n  \
        Some(n)\n}\n";

/// A project holding `UPGRADE` as its one source, in a directory of its own.
fn project(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "bynk-fix-warning-gate-{name}-{}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"fx\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/b.bynk"), UPGRADE).unwrap();
    dir
}

fn categories(text: &str) -> Vec<&'static str> {
    bynk_ide::diagnose(text)
        .iter()
        .map(|d| d.error.category)
        .collect()
}

#[test]
fn a_fix_that_reveals_a_warning_is_written_and_the_warning_is_still_reported() {
    let dir = project("all");
    let plan = plan_project(&dir)
        .unwrap()
        .expect("a warning does not refuse the run");
    let [file] = plan.files.as_slice() else {
        panic!("one file changed: {plan:?}");
    };
    assert!(file.fixed.contains("let day = 1.day\n"), "{}", file.fixed);
    let after = categories(&file.fixed);
    assert!(
        after.contains(&"bynk.option.error_discarded"),
        "the warning is reported: {after:?}"
    );
    assert!(
        !after.contains(&"bynk.duration.unit_agreement"),
        "{after:?}"
    );
}

#[test]
fn a_named_code_follows_the_same_rule() {
    let dir = project("named");
    let scope = Scope::codes(&["bynk.duration.unit_agreement".to_string()]).unwrap();
    let plan = plan_project_in(&dir, &scope)
        .unwrap()
        .expect("a warning does not refuse a named fix");
    let [file] = plan.files.as_slice() else {
        panic!("one file changed: {plan:?}");
    };
    assert!(file.fixed.contains("let day = 1.day\n"), "{}", file.fixed);
}
