//! #5062: the message of `bynk.stub.rhs_type`. A negative fixture's `expected_error.txt` matches
//! a substring, so the exact text is pinned here: a missing record field is named, and a plain
//! wrong-type value keeps the unadorned mismatch (the checker's handler-worded return mismatch
//! is not appended).

use std::path::Path;
use std::process::Command;

fn stub_message(fixture: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/negative")
        .join(fixture);
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .args(["check", "--format", "json"])
        .arg(&dir)
        .output()
        .expect("run bynk check");
    let json: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("bynk check --format json prints JSON");
    json["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .find(|d| d["code"] == "bynk.stub.rhs_type")
        .expect("a bynk.stub.rhs_type diagnostic")["message"]
        .as_str()
        .expect("a message")
        .to_string()
}

#[test]
fn a_stub_value_missing_a_record_field_names_it() {
    assert_eq!(
        stub_message("5062_stub_rhs_missing_field"),
        "the value provided for `Mailer.send` does not match the operation's declared return type `Effect[Reply]`: missing required field `headers` for record `Reply`"
    );
}

#[test]
fn a_stub_value_of_the_wrong_type_keeps_the_plain_mismatch() {
    assert_eq!(
        stub_message("1662_stub_rhs_type"),
        "the value provided for `Clock.now` does not match the operation's declared return type `Effect[Int]`"
    );
}
