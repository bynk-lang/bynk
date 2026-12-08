//! #5228: a contract failure's message prints each argument and `result` readably: a string quoted
//! (so an empty one shows), a `Decimal` as its literal and a `Bytes` as `Bytes.fromHex("…")`, a record's fields, and a `Result` as `Ok(…)` / `Err(…)` with a payload-less
//! variant as its bare name, not `[object Object]`. The guard runs in the unit's own module, so the
//! printer is the module's own (a dev build carries no test runtime).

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
fn a_contract_failure_prints_its_arguments_and_result_readably() {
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
        .join("tests/fixtures/behaviour/5228_contract_message");
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("contract-message")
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
    assert!(
        !text.contains("[object Object]"),
        "no object prints as its class:\n{text}"
    );
    assert!(
        text.contains(
            "postcondition `never_declines` of charge (reference=\"\", cents=100000, result=Err(Declined))"
        ),
        "a quoted empty string and `Err(Declined)`:\n{text}"
    );
    assert!(
        text.contains(
            "of chargeRecord (c={\"reference\":\"\",\"cents\":100000}, result=Err(Declined))"
        ),
        "a record's fields:\n{text}"
    );
    assert!(
        text.contains("of grow (s=Circle(radius: 5), result=25)"),
        "a variant with a payload, in Bynk's syntax with named fields:\n{text}"
    );
    assert!(
        text.contains("of firstOf (xs=[1,2], result=Some(1))"),
        "a list argument and `Some(x)`:\n{text}"
    );
    assert!(text.contains("of nothing (n=3, result=None)"), "{text}");
    assert!(text.contains("of accepted (n=7, result=Ok(7))"), "{text}");
    // A set and a map are drawn by the contract attack (no case writes one), and print as `Set.of` /
    // `Map.of`.
    assert!(text.contains("of sizeOfSet (s=Set.of("), "{text}");
    assert!(text.contains("of sizeOfMap (m=Map.of("), "{text}");
    // The contract attack's own report prints the same way beside its counterexample line.
    assert!(
        text.contains("shrunk counterexample:  reference = \"\", cents = 1001"),
        "{text}"
    );
    assert!(
        text.contains("of charge (reference=\"\", cents=1001, result=Err(Declined))"),
        "{text}"
    );
    // #5228: a `Decimal` as its literal and a `Bytes` as the constructor call that builds it, in a
    // contract failure's message, in the attack's counterexample, and in an `expect` failure.
    assert!(
        text.contains("of scaled (d=1.20d, result=1.20d)"),
        "a decimal argument and result:\n{text}"
    );
    // The sign and the padding zeros, no scale, and a zero with a scale, through the emitted helper.
    for shown in [
        "of changed (d=-0.005d, result=-0.005d)",
        "of changed (d=5d, result=5d)",
        "of changed (d=0.00d, result=0.00d)",
        // The attack's own counterexample.
        "of scaled (d=1d, result=1d)",
    ] {
        assert!(text.contains(shown), "missing `{shown}`:\n{text}");
    }
    assert!(
        text.contains("of sizeOfBytes (b=Bytes.fromHex(\"616263\"), result=3)"),
        "a bytes argument:\n{text}"
    );
    assert!(
        text.contains("of sizeOfBytes (b=Bytes.fromHex(\"\"), result=0)"),
        "the attack's empty bytes:\n{text}"
    );
    assert!(text.contains("actual:   1.25d == 1.3d"), "{text}");
    assert!(
        text.contains("actual:   Bytes.fromHex(\"6162\") == Bytes.fromHex(\"6364\")"),
        "{text}"
    );
    // Neither a record of the decimal's parts nor a comma list of the bytes.
    assert!(!text.contains("\"coefficient\""), "{text}");
    assert!(!text.contains("b=97,98,99"), "{text}");
}
