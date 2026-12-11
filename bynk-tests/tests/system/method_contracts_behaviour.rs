//! #5320: a method's `requires` and `ensures` are enforced exactly as a free function's are, in the
//! dev/test profile `bynk test` builds: the same guard, the same `BynkContractError`, `self` in
//! scope in a clause, `result` in an `ensures`, and a self tail call re-checking its `requires` on
//! every iteration of the loop it runs as (#3193). A method whose clauses hold is unchanged.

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

#[test]
fn a_methods_contracts_are_enforced_as_a_free_functions_are() {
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
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/5320_method_contracts");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("method-contracts")
        .join("out");
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("test")
        .arg(fixture)
        .arg("--output")
        .arg(&out_root)
        .output()
        .expect("run bynk test");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    // Each breach fails its case with the guard's own error, naming the method as `Type.method` and
    // showing the receiver first.
    for (case, message) in [
        (
            "a precondition breach on a method fails",
            "precondition `by_is_positive` of Money.refund (self={\"cents\":100}, by=0)",
        ),
        (
            "a postcondition breach on a method fails",
            "postcondition `never_negative` of Money.shrink (self={\"cents\":100}, by=500, result=-400)",
        ),
        (
            "a precondition naming self fails when breached",
            "precondition `limit_covers_balance` of Money.cap (self={\"cents\":100}, limit=50)",
        ),
        (
            "a tail-call loop re-checks the precondition on each iteration",
            "precondition `n_non_negative` of Money.countdown (self={\"cents\":1}, n=-1)",
        ),
        (
            "a static method precondition breach fails",
            "precondition `units_non_negative` of Money.fromUnits (units=-1)",
        ),
        (
            "a refined-type method precondition breach fails",
            "precondition `n_fits` of Cents.minus (self=10, n=40)",
        ),
        (
            "a generic-type method precondition breach fails",
            "precondition `flag_set` of Box.pick (self={\"value\":7}, flag=false)",
        ),
        (
            "an ordered generic method precondition breach fails",
            "precondition `distinct` of Box.larger (self={\"value\":7}, a=3, b=3)",
        ),
        (
            "a method declared in a context fails on a breach",
            "precondition `k_fits` of Qty.take (self={\"n\":5}, k=9)",
        ),
        (
            "an effectful method postcondition breach fails",
            "postcondition `stays_positive` of Money.later (self={\"cents\":100}, by=500, result=-400)",
        ),
    ] {
        assert!(
            text.contains(&format!("\u{2717} {case}\n")),
            "`{case}` fails:\n{text}"
        );
        assert!(
            text.contains(&format!("BynkContractError: contract violated: {message}")),
            "`{case}` carries the guard's message:\n{text}"
        );
    }
    // A method whose clauses hold behaves as it did.
    for case in [
        "a satisfied precondition leaves the method unchanged",
        "a satisfied postcondition leaves the method unchanged",
        "a precondition can name self",
        "a tail-call loop with a satisfied precondition",
        "a static method with a satisfied precondition",
        "a method on a refined type",
        "a method on a generic type",
        "a generic method with an ordered type parameter",
        "a method declared in a context with a satisfied precondition",
        "an effectful method with a satisfied postcondition",
    ] {
        assert!(
            text.contains(&format!("\u{2713} {case}\n")),
            "`{case}` passes:\n{text}"
        );
    }
    assert!(text.contains("10 passed, 10 failed"), "{text}");
}

/// The deploy build strips every guard (DECISION J): `bynk compile` emits the methods bare.
#[test]
fn a_deploy_build_carries_no_method_guard() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/5320_method_contracts");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("method-contracts-compile")
        .join("out");
    let _ = std::fs::remove_dir_all(&out_root);
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("compile")
        .arg(fixture)
        .arg("--output")
        .arg(&out_root)
        .output()
        .expect("run bynk compile");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let emitted = std::fs::read_to_string(out_root.join("demo/money.ts")).expect("demo/money.ts");
    assert!(
        emitted.contains("refund("),
        "the method is emitted:\n{emitted}"
    );
    assert!(
        !emitted.contains("BynkContractError") && !emitted.contains("__bynkShow"),
        "no guard in a deploy build:\n{emitted}"
    );
}
