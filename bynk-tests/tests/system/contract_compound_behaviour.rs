//! #5217: a `requires` or `ensures` clause that is an `&&`, `||` or `implies` names the part that
//! failed. A deploy build has no guard, so it carries none of this.

use std::path::PathBuf;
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

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/5217_contract_compound")
}

fn case(doc: &serde_json::Value, name: &str) -> String {
    doc["suites"]
        .as_array()
        .expect("suites")
        .iter()
        .flat_map(|s| s["cases"].as_array().expect("cases"))
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("case {name:?} is in the document: {doc}"))["message"]
        .as_str()
        .expect("a failed case has a message")
        .to_string()
}

#[test]
fn a_failed_compound_clause_names_the_part_that_failed() {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return;
    }
    if !(tool_exists("tsx") || (tool_exists("tsc") && tool_exists("node")) || tool_exists("npx")) {
        assert!(
            std::env::var(REQUIRE_ENV).is_err(),
            "no TypeScript runner on PATH, but {REQUIRE_ENV} is set"
        );
        eprintln!("skipping: no TypeScript runner (tsx or tsc+node) on PATH");
        return;
    }
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("contract-compound-out")
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(fixture())
        .arg("--output")
        .arg(&out_root)
        .args(["--format", "json"])
        .output()
        .expect("run bynk test");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "a JSON document: {e}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });

    // `&&`: the conjunct that failed, not the clause.
    let first = case(&doc, "a conjunct of a precondition fails");
    assert!(
        first.contains("precondition `small` of first (n=12)\n  failed: n < 10"),
        "{first}"
    );

    // `||`: every disjunct failed.
    let either = case(&doc, "no disjunct of a precondition holds");
    assert!(
        either.contains("(n=3)\n  none held:\n    failed: n == 1\n    failed: n == 2"),
        "{either}"
    );

    // `implies`: the antecedent held; and a read it pinned still compiles (TypeScript narrows it,
    // so a later comparison is widened: this project does not type-check without that).
    let pinned = case(&doc, "a consequent fails on a read the antecedent pinned");
    assert!(
        pinned.contains("the antecedent held: n == 1\n  failed: n != 2 && n < 0"),
        "{pinned}"
    );

    // An `ensures` names its part, with `result` among the printed values.
    let after = case(&doc, "a conjunct of a postcondition fails");
    assert!(
        after.contains("postcondition `bounded` of after (n=3, result=6)\n  failed: result < 5"),
        "{after}"
    );

    // A clause that is not compound reports as before.
    let plain = case(&doc, "a plain clause reports as before");
    assert!(
        plain.ends_with("precondition `positive` of plain (n=0)"),
        "{plain}"
    );

    // An `is` that binds a name in an earlier conjunct keeps its one guard and plain message: the
    // name is in scope only inside the clause's own lowering, so it is not split.
    let bound = case(&doc, "an is that binds a name in an earlier conjunct");
    assert!(
        bound.ends_with("precondition `present` of present (o=Some(0))"),
        "{bound}"
    );

    // The attack on a contract shows the part too, under its counterexample. Which part depends on
    // the seed: a negative draw breaks the first, a positive one the second.
    let attack = case(&doc, "contract after");
    assert!(
        (attack.contains("failed: result >= 0") || attack.contains("failed: result < 5"))
            && attack.contains("reproduce: bynk test"),
        "{attack}"
    );
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).expect("create the copy");
    for entry in std::fs::read_dir(from).expect("read the fixture") {
        let entry = entry.expect("a directory entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a file type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copy a file");
        }
    }
}

#[test]
fn a_deploy_build_carries_no_guard_and_so_no_report() {
    // `bynk build` writes inside the project, so build a copy of the fixture.
    let project = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("contract-compound-build");
    let _ = std::fs::remove_dir_all(&project);
    copy_dir(&fixture(), &project);
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("build")
        .arg(&project)
        .arg("--out")
        .arg(project.join("out"))
        .output()
        .expect("run bynk build");
    assert!(
        out.status.success(),
        "bynk build: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let module = std::fs::read_to_string(project.join("out/demo/m.ts"))
        .or_else(|_| std::fs::read_to_string(project.join("out/m.ts")))
        .unwrap_or_else(|e| panic!("the built module: {e}"));
    assert!(
        module.contains("function first"),
        "the function is built:\n{module}"
    );
    for absent in [
        "contract violated",
        "BynkContractError",
        "__bynkShow",
        "failed: ",
    ] {
        assert!(
            !module.contains(absent),
            "a deploy build has no {absent:?}:\n{module}"
        );
    }
}
