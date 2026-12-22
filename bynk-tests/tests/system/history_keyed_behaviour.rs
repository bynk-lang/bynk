//! #5262 behaviour test for history properties over handlers keyed by an id an earlier call
//! introduced: a generated call names an order an earlier call made, so a release finds its hold, a
//! mutation that forgets to remove a committed hold is caught, and a passing property says which
//! handlers its steps never reached.
//!
//! Drives the real `bynk test` CLI against fixture projects, so it exercises the emitter's type
//! keys, the sequence generator, the linked shrinker and the report end to end. Like the other
//! toolchain-driving tests it skips loudly when no TypeScript runner is available;
//! `BYNK_REQUIRE_TSC=1` turns the skip into a failure (CI).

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

fn have_runner() -> bool {
    tool_exists("tsx") || (tool_exists("tsc") && tool_exists("node")) || tool_exists("npx")
}

/// Whether to run: not on Windows, and only with a runner (a CI run must have one).
fn runnable() -> bool {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return false;
    }
    if !have_runner() {
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("no TypeScript runner (tsx or tsc+node) on PATH, but {REQUIRE_ENV} is set");
        }
        eprintln!("skipping: no TypeScript runner (tsx or tsc+node) on PATH");
        return false;
    }
    true
}

/// `bynk test <fixture> --seed <seed> [extra]`, combined stdout and stderr.
fn run(fixture: &str, seed: &str, extra: &[&str]) -> String {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour")
        .join(fixture);
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("out-{fixture}-{}", extra.len()))
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(dir)
        .arg("--output")
        .arg(&out_root)
        .arg("--seed")
        .arg(seed)
        .args(extra)
        .output()
        .expect("run bynk test");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    s
}

/// The issue's own example: it claims a release never puts stock back, which is false, but only a
/// sequence that releases an order that holds stock shows it. Generated arguments that refer to
/// earlier ones make that sequence common, so the property now fails, and shrinks to a reserve and
/// a release of one order.
#[test]
fn a_release_finds_the_hold_an_earlier_call_made() {
    if !runnable() {
        return;
    }
    let out = run("history_keyed", "0x5f3a", &[]);
    assert!(
        out.contains("✗ a release never finds a hold"),
        "the false property must fail, got:\n{out}"
    );
    let shrunk = out
        .lines()
        .find(|l| l.contains("shrunk sequence:"))
        .unwrap_or_else(|| panic!("no shrunk sequence in:\n{out}"));
    // `[Reserve("n", 1), Release("n")]`: one order, named by both calls, which a shrinker that moved
    // the two names apart could not have kept.
    let reserved = shrunk
        .split("Reserve(\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap_or_else(|| panic!("no Reserve in {shrunk}"));
    assert!(
        shrunk.contains(&format!("Release(\"{reserved}\")")),
        "the release must name the order the reserve made: {shrunk}"
    );
    assert!(
        out.contains("✓ every call is accepted"),
        "the agent as written keeps its invariant, got:\n{out}"
    );
    // Reproducible: the same seed shrinks to the same sequence.
    assert_eq!(out, run("history_keyed", "0x5f3a", &[]));
}

/// The mutation the issue describes: `commit` forgets to remove the hold, so a committed order can be
/// released again and stock is made from nothing. The invariant refuses that release, and a History
/// property over the unaccepted step catches it: it needs a sequence that reserves, commits and
/// releases one order, which independent draws almost never made.
#[test]
fn a_commit_that_forgets_its_hold_is_caught() {
    if !runnable() {
        return;
    }
    for seed in ["0x1", "0x2", "0x3"] {
        let out = run("history_keyed_mutant", seed, &[]);
        assert!(
            out.contains("✗ every call is accepted"),
            "seed {seed}: the mutant must be caught, got:\n{out}"
        );
        assert!(
            out.contains("Commit(") && out.contains("shrunk sequence:"),
            "seed {seed}: the counterexample must commit an order, got:\n{out}"
        );
    }
}

/// A passing property names a handler that can write state but none of whose generated steps did,
/// under its `✓` line (and as `reached` data under `--format json`). A handler that cannot write
/// state (`peek`) and one that did (`bump`) are not named.
#[test]
fn a_passing_property_says_which_handlers_it_never_reached() {
    if !runnable() {
        return;
    }
    let out = run("history_reach", "0x5f3a", &[]);
    assert!(out.contains("✓ the count only grows"), "{out}");
    assert!(
        out.contains(
            "    passed after 60 runs; no generated `Rewind` step changed the agent's state (seed 0x5f3a)"
        ),
        "the note must name `Rewind` alone and the run's seed, got:\n{out}"
    );

    let json = run("history_reach", "0x5f3a", &["--format", "json"]);
    let doc: serde_json::Value = serde_json::from_str(
        json.lines()
            .skip_while(|l| !l.starts_with('{'))
            .collect::<Vec<_>>()
            .join("\n")
            .as_str(),
    )
    .unwrap_or_else(|e| panic!("not JSON ({e}):\n{json}"));
    let case = &doc["suites"][0]["cases"][0];
    let reached = case["reached"].as_array().expect("reached array");
    let by_handler = |name: &str| {
        reached
            .iter()
            .find(|r| r["handler"] == name)
            .unwrap_or_else(|| panic!("no {name} in {reached:?}"))
    };
    let bump = by_handler("Bump");
    assert!(bump["steps"].as_u64().unwrap() > 0);
    assert_eq!(
        bump["steps"], bump["changed"],
        "every bump changes the count"
    );
    let rewind = by_handler("Rewind");
    assert!(rewind["steps"].as_u64().unwrap() > 0);
    assert_eq!(rewind["changed"], 0, "no rewind ever changes it");
    assert_eq!(by_handler("Peek")["changed"], 0);
}
