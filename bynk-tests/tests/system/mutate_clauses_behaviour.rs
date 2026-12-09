//! #5269: `bynk test --mutate` does not generate the mutants that WEAKEN a rule clause (`ensures`,
//! `invariant`, `transition`): a weaker rule holds wherever the original did, so no case can kill it and
//! it only ever reported as a survivor. A mutant that strengthens a clause is still generated (and a
//! case kills it), a `requires` keeps both directions, and the body's own mutants are untouched. And
//! `[test.mutate] exclude` can name a clause: `unit.decl.clause_name`, or `unit.decl.ensures` for all of
//! a kind on the declaration; a clause that does not exist is an error.
//!
//! Drives the real `bynk test --mutate` against `behaviour/mutate_clauses`; skips loudly without
//! `tsc` and `node`, as `mutate_behaviour` does.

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

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/behaviour/mutate_clauses")
}

/// A copy of the fixture with `manifest` as its `bynk.toml`, so each test runs in its own tree.
fn project(name: &str, manifest: Option<&str>) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    for rel in ["src/demo/rules.bynk", "src/tests/rules.test.bynk"] {
        let to = dir.join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(fixture().join(rel), to).unwrap();
    }
    if let Some(manifest) = manifest {
        std::fs::write(dir.join("bynk.toml"), manifest).unwrap();
    }
    dir
}

struct Run {
    stdout: String,
    stderr: String,
    success: bool,
}

fn mutate(project: &Path) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(project)
        .args(["--mutate", "--format", "json"])
        .output()
        .expect("run bynk test --mutate");
    Run {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        success: out.status.success(),
    }
}

/// `(line, column, from, to, status)` of each mutant in the report.
fn sites(r: &Run) -> Vec<(u64, u64, String, String, String)> {
    let doc: serde_json::Value = serde_json::from_str(&r.stdout)
        .unwrap_or_else(|e| panic!("a JSON document: {e}\n{}\n{}", r.stdout, r.stderr));
    doc["mutation"]["mutants"]
        .as_array()
        .expect("mutants")
        .iter()
        .map(|m| {
            (
                m["line"].as_u64().unwrap(),
                m["column"].as_u64().unwrap(),
                m["from"].as_str().unwrap().to_string(),
                m["to"].as_str().unwrap().to_string(),
                m["status"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn has(sites: &[(u64, u64, String, String, String)], line: u64, col: u64, to: &str) -> bool {
    sites.iter().any(|s| s.0 == line && s.1 == col && s.3 == to)
}

// The fixture's lines (see `rules.bynk`): 7 `requires positive: cents > 0`, 8 the weakening `ensures`
// (`cents > 100` as an implication's consequent), 9 the strengthenable one (`cents <= 100`), 11 the body.

#[test]
fn a_weakening_clause_mutant_is_not_generated_and_the_rest_are() {
    if !can_run() {
        return;
    }
    let r = mutate(&project("mutate-clauses-default", None));
    assert!(r.success, "{}", r.stderr);
    let all = sites(&r);
    // The issue's survivor: `>` to `>=` on the `ensures` consequent (8:67) weakens it and is gone.
    assert!(
        !has(&all, 8, 67, ">="),
        "a weakening ensures mutant: {all:?}"
    );
    // The strengthening one (`<=` to `<`, 9:50) is generated, and the boundary case kills it.
    assert!(
        all.iter()
            .any(|s| s.0 == 9 && s.1 == 50 && s.3 == "<" && s.4 == "killed"),
        "a strengthening ensures mutant is generated and killed: {all:?}"
    );
    // A `requires` keeps both directions: `>` to `>=` (7:28) weakens it, and is still generated.
    assert!(has(&all, 7, 28, ">="), "a requires mutant: {all:?}");
    // The body's own mutants (line 11) are unaffected: the condition's `true` / `false` and `>` to `>=`.
    let body: Vec<&(u64, u64, String, String, String)> = all.iter().filter(|s| s.0 == 11).collect();
    assert_eq!(body.len(), 3, "the body's three mutants: {all:?}");
    assert!(body.iter().all(|s| s.4 == "killed"), "{all:?}");
}

#[test]
fn exclude_names_a_clause_or_every_clause_of_a_kind() {
    if !can_run() {
        return;
    }
    // One clause by name: `unit.decl.clause_name`.
    let by_name = mutate(&project(
        "mutate-clauses-name",
        Some("[test.mutate]\nexclude = [\"demo.rules.charge.bounded\"]\n"),
    ));
    assert!(by_name.success, "{}", by_name.stderr);
    let s = sites(&by_name);
    assert!(
        !s.iter().any(|m| m.0 == 9),
        "the named clause's mutants are dropped: {s:?}"
    );
    assert!(has(&s, 7, 28, ">=") && s.iter().any(|m| m.0 == 11), "{s:?}");

    // Every `ensures` of the declaration, and (separately) every `requires`.
    let ensures = mutate(&project(
        "mutate-clauses-ensures",
        Some("[test.mutate]\nexclude = [\"demo.rules.charge.ensures\"]\n"),
    ));
    let s = sites(&ensures);
    assert!(!s.iter().any(|m| m.0 == 8 || m.0 == 9), "{s:?}");
    assert!(has(&s, 7, 28, ">=") && s.iter().any(|m| m.0 == 11), "{s:?}");

    let requires = mutate(&project(
        "mutate-clauses-requires",
        Some("[test.mutate]\nexclude = [\"demo.rules.charge.requires\"]\n"),
    ));
    let s = sites(&requires);
    assert!(!s.iter().any(|m| m.0 == 7), "{s:?}");
    assert!(
        s.iter().any(|m| m.0 == 9) && s.iter().any(|m| m.0 == 11),
        "{s:?}"
    );

    // The body stays mutated: only the clause forms drop clause mutants, never the declaration's body.
    let both = mutate(&project(
        "mutate-clauses-both",
        Some(
            "[test.mutate]\nexclude = [\"demo.rules.charge.requires\", \"demo.rules.charge.ensures\"]\n",
        ),
    ));
    let s = sites(&both);
    assert!(s.iter().all(|m| m.0 == 11) && !s.is_empty(), "{s:?}");
}

#[test]
fn an_unknown_clause_in_exclude_is_an_error() {
    if !can_run() {
        return;
    }
    for entry in [
        "demo.rules.charge.ensuers",
        "demo.rules.charge.invariant",
        "demo.rules.charge.no_such_clause",
    ] {
        let r = mutate(&project(
            "mutate-clauses-unknown",
            Some(&format!("[test.mutate]\nexclude = [\"{entry}\"]\n")),
        ));
        assert!(
            !r.success,
            "`{entry}` must be refused:\n{}{}",
            r.stdout, r.stderr
        );
        // A JSON run reports the refusal as its document; either stream carries the message.
        let said = format!("{}{}", r.stdout, r.stderr);
        assert!(
            said.contains(entry) && said.contains("no clause"),
            "the message names the entry and says it names no clause:\n{said}"
        );
        assert!(
            said.contains("bounded") && said.contains("positive"),
            "and lists the clauses the declaration has:\n{said}"
        );
    }
    // `--only` takes the same clause names and refuses an unknown one the same way.
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(project("mutate-clauses-only", None))
        .args([
            "--mutate",
            "--format",
            "json",
            "--only",
            "demo.rules.charge.ensuers",
        ])
        .output()
        .expect("run bynk test --mutate --only");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.status.success(), "{said}");
    assert!(
        said.contains("names no clause") && said.contains("bounded"),
        "{said}"
    );
    // A name that matches nothing at all is still accepted silently, as before.
    let r = mutate(&project(
        "mutate-clauses-stale",
        Some("[test.mutate]\nexclude = [\"demo.rules.gone\"]\n"),
    ));
    assert!(r.success, "{}", r.stderr);
}
