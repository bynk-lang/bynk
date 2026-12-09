//! v0.59: the `bynk test --format json` surface.
//!
//! Two toolchain-free layers (proposal v0.59 "Goldening strategy"):
//!  1. **The pinned document** — built from a synthetic [`TestRun`] model and
//!     compared against a committed golden (the `bynk doctor` precedent), for
//!     the normal / compile / runtime shapes.
//!  2. **The NDJSON → document parser** — fed fixture event streams (including a
//!     truncated/crashed one), asserting the folded result.
//!
//! The true end-to-end (node actually emitting NDJSON) is exercised by the
//! toolchain-gated suites, not here, so this stays deterministic on CI.
//!
//! Document goldens are blessed with `BYNK_BLESS=1 cargo test -p bynk-tests --test it test_json::`.

use std::path::Path;
use std::process::Command;

use bynk_driver::test_json::{Case, Location, Refusal, Suite, TestRun, parse_ndjson};

fn bless_or_assert(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("BYNK_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {}; regenerate with BYNK_BLESS=1 cargo test -p bynk-tests --test it test_json::",
            path.display()
        )
    });
    assert_eq!(
        actual, expected,
        "golden {name} drifted; re-bless with BYNK_BLESS=1 cargo test -p bynk-tests --test it test_json::"
    );
}

// Fixture event streams (the runner's internal NDJSON protocol).
const NDJSON_COMPLETE: &str = r#"{"type":"run-begin","suites":1}
{"type":"suite-begin","name":"commerce.payment","kind":"unit","tests":2}
{"type":"case","suite":"commerce.payment","name":"charges the card","outcome":"pass"}
{"type":"case","suite":"commerce.payment","name":"rejects expired card","outcome":"fail","message":"assertion failed at tests/commerce/payment.test.bynk:42:5","location":"tests/commerce/payment.test.bynk:42:5"}
{"type":"suite-end","name":"commerce.payment"}
{"type":"run-end","passed":1,"failed":1}
"#;

// A runner that died mid-suite: a complete prefix, but no `run-end`.
const NDJSON_TRUNCATED: &str = r#"{"type":"run-begin","suites":2}
{"type":"suite-begin","name":"orders","kind":"integration","tests":3}
{"type":"case","suite":"orders","name":"places an order","outcome":"pass"}
"#;

// ---------------------------------------------------------------------------
// Document goldens (synthetic model → JSON)
// ---------------------------------------------------------------------------

#[test]
fn golden_document_normal() {
    let run = TestRun {
        passed: 1,
        failed: 1,
        skipped: 0,
        suites: Some(vec![Suite {
            name: "commerce.payment".to_string(),
            kind: "unit".to_string(),
            guard_only: Vec::new(),
            unattributed_logs: Vec::new(),
            cases: vec![
                Case {
                    name: "charges the card".to_string(),
                    outcome: "pass".to_string(),
                    message: None,
                    location: None,
                    retries: None,
                    detached_failures: None,
                    tier: None,
                    kind: None,
                    seed: None,
                    counterexample: None,
                    violation: None,
                    refusals: None,
                    origin: None,
                    warnings: None,
                    actual: None,
                    failed: None,
                    operands: None,
                    cases: None,
                    ran: None,
                    reached: None,
                    logs: None,
                    duration_ms: None,
                },
                Case {
                    name: "rejects expired card".to_string(),
                    outcome: "fail".to_string(),
                    message: Some(
                        "assertion failed at tests/commerce/payment.test.bynk:42:5".to_string(),
                    ),
                    location: Some(Location {
                        path: "tests/commerce/payment.test.bynk".to_string(),
                        line: 42,
                        col: 5,
                    }),
                    retries: None,
                    detached_failures: None,
                    tier: None,
                    kind: None,
                    seed: None,
                    counterexample: None,
                    violation: None,
                    refusals: None,
                    origin: None,
                    warnings: None,
                    actual: None,
                    failed: None,
                    operands: None,
                    cases: None,
                    ran: None,
                    reached: None,
                    logs: None,
                    duration_ms: None,
                },
            ],
        }]),
        error: None,
        coverage: None,
        transport: None,
        snapshots: None,
        eval: None,
        expectations: Vec::new(),
    };
    bless_or_assert("test-json-normal.json", &run.render());
}

#[test]
fn golden_document_discovered() {
    // The `--no-run --format json` document: suites/cases listed without running.
    // Every case is `outcome: "discovered"`, carrying its declaration location;
    // `passed`/`failed` are 0 and there is no `error`. A unit and an integration
    // suite pin both kinds.
    let case = |name: &str, line: u32| Case {
        name: name.to_string(),
        outcome: "discovered".to_string(),
        message: None,
        location: Some(Location {
            path: "tests/commerce/payment.test.bynk".to_string(),
            line,
            col: 8,
        }),
        retries: None,
        detached_failures: None,
        tier: None,
        kind: None,
        seed: None,
        counterexample: None,
        violation: None,
        refusals: None,
        origin: None,
        warnings: None,
        actual: None,
        failed: None,
        operands: None,
        cases: None,
        ran: None,
        reached: None,
        logs: None,
        duration_ms: None,
    };
    let run = TestRun::discovered(vec![
        Suite {
            name: "commerce.payment".to_string(),
            kind: "unit".to_string(),
            guard_only: Vec::new(),
            unattributed_logs: Vec::new(),
            cases: vec![case("charges the card", 2), case("rejects expired card", 6)],
        },
        Suite {
            name: "checkout".to_string(),
            kind: "integration".to_string(),
            guard_only: Vec::new(),
            unattributed_logs: Vec::new(),
            cases: vec![Case {
                name: "places an order".to_string(),
                outcome: "discovered".to_string(),
                message: None,
                location: Some(Location {
                    path: "tests/checkout.test.bynk".to_string(),
                    line: 3,
                    col: 20,
                }),
                retries: None,
                detached_failures: None,
                tier: None,
                kind: None,
                seed: None,
                counterexample: None,
                violation: None,
                refusals: None,
                origin: None,
                warnings: None,
                actual: None,
                failed: None,
                operands: None,
                cases: None,
                ran: None,
                reached: None,
                logs: None,
                duration_ms: None,
            }],
        },
    ]);
    bless_or_assert("test-json-discovered.json", &run.render());
}

#[test]
fn golden_document_compile() {
    let run = TestRun::compile_error(vec![
        "src/commerce/payment.bynk:3:5: error[bynk.types.mismatch]: expected `Money`, found `Int`"
            .to_string(),
    ]);
    bless_or_assert("test-json-compile.json", &run.render());
}

#[test]
fn golden_document_runtime() {
    // A crashed run: the observed prefix is kept, plus a `runtime` error.
    let doc = parse_ndjson(NDJSON_TRUNCATED).into_document("RangeError: out of memory\n");
    bless_or_assert("test-json-runtime.json", &doc.render());
}

// ---------------------------------------------------------------------------
// End-to-end discovery (real binary, no toolchain — `--no-run` runs no `tsc`/node)
// ---------------------------------------------------------------------------

/// `bynk test --no-run --format json` against a real fixture: the compile
/// retains the suite/case manifest and renders it without running. Toolchain-free
/// (no `tsc`/`node`) and side-effect-free (`--no-run` writes no `out/`), so it is
/// safe to point at a committed fixture.
#[test]
fn discovery_lists_cases_without_running() {
    // 106: one `test commerce.payment` with three cases. Pointed at `src/`
    // (single-tree), mirroring the other fixture-driven CLI tests.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/positive/106_context_test_multiple_cases/src");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .args(["test"])
        .arg(&fixture)
        .args(["--no-run", "--format", "json"])
        .output()
        .expect("run bynk test --no-run");
    assert!(
        out.status.success(),
        "discovery should exit 0; stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let doc: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("discovery emits a JSON document");
    assert_eq!(doc["passed"], 0);
    assert_eq!(doc["failed"], 0);
    assert!(doc.get("error").is_none(), "discovery is not an error");

    let suites = doc["suites"].as_array().expect("suites array");
    assert_eq!(suites.len(), 1);
    assert_eq!(suites[0]["name"], "commerce.payment");
    assert_eq!(suites[0]["kind"], "unit");

    let cases = suites[0]["cases"].as_array().expect("cases array");
    let names: Vec<&str> = cases.iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["case one", "case two", "case three"]);
    for c in cases {
        assert_eq!(
            c["outcome"], "discovered",
            "every case is discovered, not run"
        );
        assert_eq!(c["tier"], "unit", "a case with no `as` clause is unit");
        let loc = &c["location"];
        assert_eq!(loc["path"], "tests/payment.test.bynk");
        assert!(
            loc["line"].as_u64().unwrap() >= 1,
            "carries a 1-indexed line"
        );
        assert!(loc["col"].as_u64().unwrap() >= 1, "carries a 1-indexed col");
    }

    // `--no-run` writes nothing: no `out/` was created beside the sources.
    assert!(
        !fixture.join("out").exists(),
        "discovery must not emit TypeScript"
    );
}

/// #3087: a project with no tests passes with a `warning:` by default, and
/// fails under `--require-tests`, in rich, `--format json` and `--no-run` modes.
mod no_tests {
    use super::*;

    fn run(extra: &[&str]) -> std::process::Output {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/positive/1191_cron_sort_dedup_across_services/src");
        // One directory per call: the tests run as parallel threads of one process.
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let scratch =
            std::env::temp_dir().join(format!("bynk-no-tests-{}-{n}", std::process::id()));
        let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
            .args(["test"])
            .arg(&fixture)
            .arg("--output")
            .arg(&scratch)
            .args(extra)
            .output()
            .expect("run bynk test");
        let _ = std::fs::remove_dir_all(&scratch);
        out
    }

    fn stderr(o: &std::process::Output) -> String {
        String::from_utf8_lossy(&o.stderr).into_owned()
    }

    #[test]
    fn default_warns_and_exits_zero() {
        let o = run(&[]);
        assert!(o.status.success(), "stderr:\n{}", stderr(&o));
        assert!(
            stderr(&o).contains("warning: no tests found in"),
            "{}",
            stderr(&o)
        );
    }

    #[test]
    fn require_tests_errors_and_exits_non_zero() {
        let o = run(&["--require-tests"]);
        assert!(!o.status.success());
        assert!(
            stderr(&o).contains("error: no tests found in"),
            "{}",
            stderr(&o)
        );
    }

    #[test]
    fn json_is_empty_by_default_and_no_tests_under_the_flag() {
        let o = run(&["--format", "json"]);
        assert!(o.status.success(), "stderr:\n{}", stderr(&o));
        let doc: serde_json::Value = serde_json::from_slice(&o.stdout).expect("JSON document");
        assert!(doc.get("error").is_none());

        let o = run(&["--format", "json", "--require-tests"]);
        assert!(!o.status.success());
        let doc: serde_json::Value = serde_json::from_slice(&o.stdout).expect("JSON document");
        assert_eq!(doc["error"]["kind"], "no_tests");
    }

    #[test]
    fn no_run_discovery_enforces_it_too() {
        let o = run(&["--no-run", "--format", "json"]);
        assert!(o.status.success(), "stderr:\n{}", stderr(&o));
        let o = run(&["--no-run", "--format", "json", "--require-tests"]);
        assert!(!o.status.success());
        let doc: serde_json::Value = serde_json::from_slice(&o.stdout).expect("JSON document");
        assert_eq!(doc["error"]["kind"], "no_tests");
        let o = run(&["--no-run", "--require-tests"]);
        assert!(!o.status.success());
        assert!(
            stderr(&o).contains("error: no tests found in"),
            "{}",
            stderr(&o)
        );
    }
}

/// Discovery covers `as system` (wired) suites too: kind `"integration"` and the
/// suite's target name (the `system · ` prefix the runner uses is internal).
#[test]
fn discovery_lists_integration_suites() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/positive/171_integration_two_context_service/src");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .args(["test"])
        .arg(&fixture)
        .args(["--no-run", "--format", "json"])
        .output()
        .expect("run bynk test --no-run");
    assert!(
        out.status.success(),
        "discovery should exit 0; stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let doc: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("discovery emits a JSON document");
    let suites = doc["suites"].as_array().expect("suites array");
    let integration = suites
        .iter()
        .find(|s| s["kind"] == "integration")
        .expect("the integration suite is discovered");
    assert_eq!(
        integration["name"], "shop.orders",
        "the suite's target name, unprefixed"
    );
    let cases = integration["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 2);
    assert!(cases.iter().all(|c| c["outcome"] == "discovered"));
    assert!(
        cases.iter().all(|c| c["tier"] == "system"),
        "the suite is `as system`, so each case is"
    );
}

/// A case's tier is its own, not its suite's `kind`: a case that opts up with
/// `as integration` inside a unit suite reports `integration` while its
/// neighbours report `unit`.
#[test]
fn discovery_reports_each_cases_own_tier() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/positive/291_platform_test_doubles");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .args(["test"])
        .arg(&fixture)
        .args(["--no-run", "--format", "json"])
        .output()
        .expect("run bynk test --no-run");
    assert!(
        out.status.success(),
        "discovery should exit 0; stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("a JSON document");
    let tier_of = |name: &str| -> String {
        doc["suites"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["cases"].as_array().unwrap())
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("case {name:?} was discovered"))["tier"]
            .as_str()
            .expect("a tier")
            .to_string()
    };
    assert_eq!(tier_of("the clock reads the epoch"), "unit");
    assert_eq!(
        tier_of("the doubles hold at the integration tier"),
        "integration"
    );
}

/// Discovery marks a generative case, so an editor knows which cases a pinned
/// seed's stream depends on without running anything: a `property` is
/// `"property"`, and a plain `case` has no `kind`.
#[test]
fn discovery_marks_generative_cases() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/behaviour/property_seed");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .args(["test"])
        .arg(&fixture)
        .args(["--no-run", "--format", "json"])
        .output()
        .expect("run bynk test --no-run");
    assert!(
        out.status.success(),
        "discovery should exit 0; stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("a JSON document");
    let cases = doc["suites"][0]["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 3);
    for c in cases {
        assert_eq!(c["kind"], "property", "{c}");
        assert!(
            c.get("seed").is_none() && c.get("counterexample").is_none(),
            "{c}"
        );
    }
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

#[test]
fn parser_folds_a_complete_run() {
    let run = parse_ndjson(NDJSON_COMPLETE);
    assert!(run.complete, "a stream with run-end is complete");
    assert_eq!(run.passed, 1);
    assert_eq!(run.failed, 1);
    assert_eq!(run.suites.len(), 1);
    let suite = &run.suites[0];
    assert_eq!(suite.name, "commerce.payment");
    assert_eq!(suite.kind, "unit");
    assert_eq!(suite.cases.len(), 2);
    let fail = &suite.cases[1];
    assert_eq!(fail.outcome, "fail");
    assert_eq!(
        fail.location,
        Some(Location {
            path: "tests/commerce/payment.test.bynk".to_string(),
            line: 42,
            col: 5,
        })
    );
}

#[test]
fn parser_truncated_stream_is_incomplete_and_becomes_runtime_error() {
    let run = parse_ndjson(NDJSON_TRUNCATED);
    assert!(!run.complete, "no run-end ⇒ incomplete");
    assert_eq!(run.passed, 1);
    assert_eq!(run.suites.len(), 1, "the prefix suite is kept");

    let doc = run.into_document("boom\n");
    let err = doc.error.expect("a crashed run carries a runtime error");
    assert_eq!(err.kind, "runtime");
    assert_eq!(err.stderr.as_deref(), Some("boom"));
    assert!(doc.suites.is_some(), "the observed prefix is preserved");
}

#[test]
fn parser_complete_run_has_no_error() {
    let doc = parse_ndjson(NDJSON_COMPLETE).into_document("");
    assert!(doc.error.is_none(), "a complete run is not an error");
    assert_eq!(doc.failed, 1, "failing assertions are not a runtime error");
}

#[test]
fn parser_skips_unparseable_and_unknown_lines() {
    let stream = "not json at all\n{\"type\":\"run-begin\",\"suites\":1}\n{\"type\":\"mystery\"}\n{\"type\":\"run-end\",\"passed\":0,\"failed\":0}\n";
    let run = parse_ndjson(stream);
    assert!(run.complete);
    assert_eq!(run.suites.len(), 0);
}

#[test]
fn parser_unknown_location_yields_no_structured_location() {
    // A non-assertion throw carries `location: "unknown"`, which is not a
    // path:line:col — the case keeps its message but offers no click-through.
    let stream = "{\"type\":\"suite-begin\",\"name\":\"s\",\"kind\":\"unit\",\"tests\":1}\n{\"type\":\"case\",\"suite\":\"s\",\"name\":\"boom\",\"outcome\":\"fail\",\"message\":\"TypeError: x\",\"location\":\"unknown\"}\n{\"type\":\"run-end\",\"passed\":0,\"failed\":1}\n";
    let run = parse_ndjson(stream);
    let case = &run.suites[0].cases[0];
    assert_eq!(case.message.as_deref(), Some("TypeError: x"));
    assert_eq!(case.location, None);
}

#[test]
fn golden_document_with_tiers() {
    // The optional trailing `tier` (ADR 0153's effective tier, attached by the
    // driver): present on a case that has one, absent on one that does not, and
    // always the last key of the case, so a document without it is unchanged.
    let run = TestRun::discovered(vec![Suite {
        name: "orders".to_string(),
        kind: "unit".to_string(),
        guard_only: Vec::new(),
        unattributed_logs: Vec::new(),
        cases: vec![
            Case {
                name: "totals".to_string(),
                outcome: "discovered".to_string(),
                message: None,
                location: None,
                retries: None,
                detached_failures: None,
                tier: Some("unit".to_string()),
                kind: None,
                seed: None,
                counterexample: None,
                violation: None,
                refusals: None,
                origin: None,
                warnings: None,
                actual: None,
                failed: None,
                operands: None,
                cases: None,
                ran: None,
                reached: None,
                logs: None,
                duration_ms: None,
            },
            Case {
                name: "survives the wire".to_string(),
                outcome: "discovered".to_string(),
                message: None,
                location: None,
                retries: None,
                detached_failures: None,
                tier: Some("system".to_string()),
                kind: None,
                seed: None,
                counterexample: None,
                violation: None,
                refusals: None,
                origin: None,
                warnings: None,
                actual: None,
                failed: None,
                operands: None,
                cases: None,
                ran: None,
                reached: None,
                logs: None,
                duration_ms: None,
            },
            Case {
                name: "a property".to_string(),
                outcome: "discovered".to_string(),
                message: None,
                location: None,
                retries: None,
                detached_failures: None,
                tier: None,
                kind: None,
                seed: None,
                counterexample: None,
                violation: None,
                refusals: None,
                origin: None,
                warnings: None,
                actual: None,
                failed: None,
                operands: None,
                cases: None,
                ran: None,
                reached: None,
                logs: None,
                duration_ms: None,
            },
        ],
    }]);
    bless_or_assert("test-json-tiers.json", &run.render());
}

#[test]
fn golden_document_failed_property() {
    // A failed generative case carries `kind`, `seed` and (when shrunk)
    // `counterexample`, after `tier` and in that order; a passing case, and a
    // property that threw something other than an assertion, omit what they lack.
    let property = |name: &str, outcome: &str, shrunk: Option<&str>| Case {
        name: name.to_string(),
        outcome: outcome.to_string(),
        message: (outcome == "fail")
            .then(|| "property failed after 74 cases (seed 0x5f3a)".to_string()),
        location: None,
        retries: None,
        detached_failures: None,
        tier: None,
        kind: (outcome == "fail").then(|| "property".to_string()),
        seed: (outcome == "fail").then(|| "0x5f3a".to_string()),
        counterexample: shrunk.map(str::to_string),
        violation: None,
        refusals: None,
        origin: None,
        warnings: None,
        actual: None,
        failed: None,
        operands: None,
        cases: None,
        ran: None,
        reached: None,
        logs: None,
        duration_ms: None,
    };
    let run = TestRun {
        passed: 1,
        failed: 2,
        skipped: 0,
        suites: Some(vec![Suite {
            name: "m".to_string(),
            kind: "unit".to_string(),
            guard_only: Vec::new(),
            unattributed_logs: Vec::new(),
            cases: vec![
                property("never seventy three", "fail", Some("p = 73")),
                property("throws", "fail", None),
                property("holds", "pass", None),
            ],
        }]),
        error: None,
        coverage: None,
        transport: None,
        snapshots: None,
        eval: None,
        expectations: Vec::new(),
    };
    bless_or_assert("test-json-failed-property.json", &run.render());
}

#[test]
fn golden_document_refusals() {
    // A failed history that an agent refused steps of (#2272) carries `refusals`
    // after `violation`; a case with none omits it.
    let history = |refusals: Option<Vec<Refusal>>| Case {
        name: "every call is accepted".to_string(),
        outcome: "fail".to_string(),
        message: Some("history property failed after 3 runs (seed 0x5f3a)".to_string()),
        location: None,
        retries: None,
        detached_failures: None,
        tier: None,
        kind: Some("history".to_string()),
        seed: Some("0x5f3a".to_string()),
        counterexample: Some("[Spend(1)]".to_string()),
        violation: None,
        refusals,
        origin: None,
        warnings: None,
        actual: None,
        failed: None,
        operands: None,
        cases: None,
        ran: None,
        reached: None,
        logs: None,
        duration_ms: None,
    };
    let run = TestRun {
        passed: 0,
        failed: 2,
        skipped: 0,
        suites: Some(vec![Suite {
            name: "demo.wallet".to_string(),
            kind: "unit".to_string(),
            guard_only: Vec::new(),
            unattributed_logs: Vec::new(),
            cases: vec![
                history(Some(vec![Refusal {
                    index: 0,
                    call: "Spend".to_string(),
                    kind: "invariant".to_string(),
                    agent: "Wallet".to_string(),
                    name: "nonneg".to_string(),
                    location: Some(Location {
                        path: "src/demo/wallet.bynk".to_string(),
                        line: 9,
                        col: 13,
                    }),
                }])),
                history(None),
            ],
        }]),
        error: None,
        coverage: None,
        transport: None,
        snapshots: None,
        eval: None,
        expectations: Vec::new(),
    };
    bless_or_assert("test-json-refusals.json", &run.render());
}

#[test]
fn parser_reads_the_generative_fields_of_a_case_event() {
    let run = parse_ndjson(concat!(
        r#"{"type":"suite-begin","name":"m","kind":"unit"}"#,
        "\n",
        r#"{"type":"case","suite":"m","name":"p","outcome":"fail","message":"x","location":"unknown","kind":"history","seed":"0x1","counterexample":"[a()]"}"#,
        "\n",
        r#"{"type":"case","suite":"m","name":"q","outcome":"pass"}"#,
        "\n",
        r#"{"type":"run-end"}"#,
        "\n",
    ));
    let cases = &run.suites[0].cases;
    assert_eq!(cases[0].kind.as_deref(), Some("history"));
    assert_eq!(cases[0].seed.as_deref(), Some("0x1"));
    assert_eq!(cases[0].counterexample.as_deref(), Some("[a()]"));
    assert_eq!(cases[1].kind, None, "a case without them has none");
}

#[test]
fn parser_reads_the_violation_a_failed_case_names() {
    // #2272: a violation carries the declaration's kind, which the name alone cannot
    // say, and its `path:line:col`; a case without one has no `violation`.
    let run = parse_ndjson(concat!(
        r#"{"type":"suite-begin","name":"m","kind":"unit"}"#,
        "\n",
        r#"{"type":"case","suite":"m","name":"v","outcome":"fail","message":"Error: InvariantViolation: Meter.same","location":"unknown","violation":{"kind":"transition","agent":"Meter","name":"same","location":"src/demo/m.bynk:28:14"}}"#,
        "\n",
        r#"{"type":"case","suite":"m","name":"q","outcome":"pass"}"#,
        "\n",
        r#"{"type":"run-end"}"#,
        "\n",
    ));
    let cases = &run.suites[0].cases;
    let violation = cases[0].violation.as_ref().expect("the violation");
    assert_eq!(violation.kind, "transition");
    assert_eq!(violation.agent, "Meter");
    assert_eq!(violation.name, "same");
    assert_eq!(
        violation.location,
        Some(Location {
            path: "src/demo/m.bynk".to_string(),
            line: 28,
            col: 14,
        })
    );
    assert_eq!(
        cases[1].violation, None,
        "a passing case names no violation"
    );
}

/// #3437: a run of the `3437_detach_shapes` fixture reports each detached failure
/// on the case that caused it, in the human output and as `detached_failures` in
/// the JSON document, and none of them fails a case. Needs a TypeScript runner;
/// skips without one.
#[test]
fn a_detached_failure_is_reported_on_its_case() {
    let have = |t: &str| which::which(t).is_ok();
    if !(have("tsx") || (have("tsc") && have("node")) || have("npx")) {
        eprintln!("skipped: no TypeScript runner on PATH");
        return;
    }
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/positive/3437_detach_shapes");
    let scratch = std::env::temp_dir().join(format!("bynk-detach-json-{}", std::process::id()));
    let run = |format: &str| {
        Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
            .args(["test"])
            .arg(&fixture)
            .arg("--output")
            .arg(&scratch)
            .args(["--format", format])
            .output()
            .expect("run bynk test")
    };
    let json = run("json");
    assert!(
        json.status.success(),
        "a detached failure does not fail the run:\n{}",
        String::from_utf8_lossy(&json.stderr)
    );
    let doc: serde_json::Value = serde_json::from_slice(&json.stdout).expect("a JSON document");
    let counts: Vec<(String, u64)> = doc["suites"][0]["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["name"].as_str().unwrap().to_string(),
                c["detached_failures"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    let by = |name: &str| counts.iter().find(|(n, _)| n.contains(name)).unwrap().1;
    assert_eq!(by("of any type"), 2, "{counts:?}");
    assert_eq!(by("a detached Err does not"), 4, "{counts:?}");
    assert_eq!(by("with a payload"), 4, "{counts:?}");
    assert_eq!(by("a helper detaches"), 1, "{counts:?}");

    let human = run("rich");
    let text = String::from_utf8_lossy(&human.stdout).to_string();
    assert!(
        text.contains("! a detached effect returned Err (MailError.Refused) at src/shapes.bynk:"),
        "{text}"
    );
    assert!(text.contains("(MailError.Bounced)"), "{text}");
    let _ = std::fs::remove_dir_all(&scratch);
}

/// #3541: a detached `Err` in a cron or queue handler is counted in
/// `detached_failures` on its case, as one in an HTTP or service handler is. Needs
/// a TypeScript runner; skips without one.
#[test]
fn a_detached_failure_in_a_cron_or_queue_handler_is_counted() {
    let have = |t: &str| which::which(t).is_ok();
    if !(have("tsx") || (have("tsc") && have("node")) || have("npx")) {
        eprintln!("skipped: no TypeScript runner on PATH");
        return;
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/positive/3541_detach_cron_queue");
    let scratch = std::env::temp_dir().join(format!("bynk-detach-jobs-{}", std::process::id()));
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .args(["test"])
        .arg(&fixture)
        .arg("--output")
        .arg(&scratch)
        .args(["--format", "json"])
        .output()
        .expect("run bynk test");
    assert!(
        out.status.success(),
        "a detached failure does not fail the run ({}):\n{}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("a JSON document");
    let count = |name: &str| {
        doc["suites"][0]["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"].as_str().unwrap().contains(name))
            .and_then(|c| c["detached_failures"].as_u64())
            .unwrap_or(0)
    };
    assert_eq!(count("Err in a cron handler"), 1);
    assert_eq!(count("fault in a cron handler"), 1);
    assert_eq!(count("queue consumer"), 2);
    let _ = std::fs::remove_dir_all(&scratch);
}

/// #4159: the runner writes its compiled JavaScript inside `--output`, so runs
/// whose `--output` directories share a parent do not clobber one another. Four
/// concurrent `bynk test --format json` runs of one fixture, `--output`s side by
/// side under one parent, must each end with a complete report. Needs a
/// TypeScript runner; skips without one.
#[test]
fn concurrent_runs_sharing_an_output_parent_do_not_interfere() {
    let have = |t: &str| which::which(t).is_ok();
    if !(have("tsx") || (have("tsc") && have("node")) || have("npx")) {
        eprintln!("skipped: no TypeScript runner on PATH");
        return;
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/positive/3541_detach_cron_queue");
    let parent = std::env::temp_dir().join(format!("bynk-shared-parent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&parent);
    let runs: Vec<_> = (0..4)
        .map(|i| {
            let (fixture, output) = (fixture.clone(), parent.join(format!("out{i}")));
            std::thread::spawn(move || {
                Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
                    .args(["test"])
                    .arg(&fixture)
                    .arg("--output")
                    .arg(&output)
                    .args(["--format", "json"])
                    .output()
                    .expect("run bynk test")
            })
        })
        .collect();
    for (i, run) in runs.into_iter().enumerate() {
        let out = run.join().unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("a JSON document");
        assert!(
            out.status.success() && doc["error"].is_null(),
            "run {i} failed ({}):\n{}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        );
        let cases = doc["suites"][0]["cases"].as_array().map_or(0, Vec::len);
        assert!(cases > 0, "run {i} reported a suite with no cases:\n{doc}");
        // The layout itself, whatever the timing: each run compiled inside its own output.
        if have("tsc") && have("node") {
            let js = parent.join(format!("out{i}")).join("out-js/tests/main.js");
            assert!(
                js.is_file(),
                "run {i} compiled outside its output: {} is missing",
                js.display()
            );
        }
    }
    assert!(
        !parent.join("out-js").exists(),
        "a run wrote `out-js` beside its output (#4159)"
    );
    let _ = std::fs::remove_dir_all(&parent);
}
