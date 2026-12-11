//! #5264: a case already refused for its tier (`Wire`, `by Forged` below `system`) is
//! not also told to `consumes bynk { CallOutcome }`. Its `expect`s are written as they would be at
//! `system`, naming `HttpOutcome`'s `Rejected` and `Handled`, which `CallOutcome` merely shares the names
//! of. A real `CallOutcome` pattern still asks for the import. The diagnostics are pinned in order.

use std::collections::HashMap;
use std::path::PathBuf;

const CONTEXT: &str = r#"context shop.payments

consumes bynk { Clock }

type HookId = String where NonEmpty
actor ProcessorHook { auth = Bearer(secret = "HOOK_SECRET"), identity = HookId }

agent Ledger {
  key id: String

  store total: Cell[Int] = 0

  on call settle(n: Int) -> Effect[Int] {
    let _ <- total.update((t) => t + n)
    total
  }
}

service webhooks from http {
  on POST("/webhooks/processor") (body: String) -> Effect[HttpResult[String]] by ProcessorHook {
    Ok(body)
  }
}
"#;

/// The categories reported for `suite`, in the order the pipeline reports them.
fn categories(suite: &str) -> Vec<String> {
    let files: HashMap<PathBuf, String> = [
        ("bynk.toml", "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\", \"tests\"]\n"),
        ("src/shop/payments.bynk", CONTEXT),
        ("tests/payments.bynk", suite),
    ]
    .into_iter()
    .map(|(p, s)| (PathBuf::from(p), s.to_string()))
    .collect();
    bynk_driver::project::analyse_in_memory_project_tables(&files)
        .errors
        .iter()
        .map(|a| a.error.category.to_string())
        // The route's undeclared body cap is a warning of the fixture's context, not of the cases.
        .filter(|c| c != "bynk.http.body_cap_defaulted")
        .collect()
}

const WIRE: &str = "case \"wire\" {\n  let r <- webhooks.POST(\"/webhooks/processor\", Wire(\"not json\")) by ProcessorHook(\"h\")\n  expect r is Rejected(MalformedJson(_))\n}\n";
const FORGED: &str = "case \"forged\" {\n  let r <- webhooks.POST(\"/webhooks/processor\", \"x\") by Forged\n  expect r is Rejected(Unauthorized)\n}\n";
const HANDLED: &str = "case \"handled\" {\n  let r <- webhooks.POST(\"/webhooks/processor\", \"x\") by Forged\n  expect r is Handled(_)\n}\n";
const REAL: &str = "case \"a real outcome\" {\n  let r <- Ledger(\"a\").settle.outcome(1)\n  expect r is Handled(_)\n}\n";

#[test]
fn a_case_refused_for_its_tier_is_refused_once_and_without_a_consume_hint() {
    for (name, case, code) in [
        ("Wire", WIRE, "bynk.test.wire_needs_system"),
        ("by Forged", FORGED, "bynk.test.forged_needs_system"),
        (
            "Handled after by Forged",
            HANDLED,
            "bynk.test.forged_needs_system",
        ),
    ] {
        assert_eq!(
            categories(&format!("suite shop.payments\n\n{case}")),
            vec![code.to_string()],
            "{name}"
        );
    }
}

#[test]
fn a_real_call_outcome_pattern_still_asks_for_the_import() {
    assert_eq!(
        categories(&format!("suite shop.payments\n\n{REAL}")),
        vec!["bynk.consumes.type_not_selected".to_string()]
    );
}

#[test]
fn the_diagnostics_of_a_mixed_suite_come_in_source_order_of_their_kind() {
    // The refused cases add their tier refusal each; the real `CallOutcome` case adds the one
    // `type_not_selected` that is right.
    let suite = format!("suite shop.payments\n\n{WIRE}\n{FORGED}\n{REAL}");
    let got = categories(&suite);
    assert_eq!(
        got.iter()
            .filter(|c| *c == "bynk.consumes.type_not_selected")
            .count(),
        1,
        "{got:?}"
    );
    let at = |code: &str| {
        got.iter()
            .position(|c| c == code)
            .unwrap_or_else(|| panic!("{code} in {got:?}"))
    };
    assert!(
        at("bynk.consumes.type_not_selected") < at("bynk.test.wire_needs_system"),
        "the import hint, which is right, still comes first: {got:?}"
    );
    assert!(
        at("bynk.test.wire_needs_system") < at("bynk.test.forged_needs_system"),
        "{got:?}"
    );
}

const NOBODY: &str = "case \"nobody\" {\n  let r <- webhooks.POST(\"/webhooks/processor\", \"x\") by Nobody\n  expect r is Rejected(Unauthorized)\n}\n";

/// `by Nobody` in a unit suite is not refused for its tier (only the integration path refuses it), so
/// the name gate keeps walking its body: skipping it would leave the case with no diagnostic at all.
#[test]
fn a_unit_suites_by_nobody_case_is_not_left_without_a_diagnostic() {
    assert!(
        !categories(&format!("suite shop.payments\n\n{NOBODY}")).is_empty(),
        "a case that is not refused for its tier must keep its other diagnostics"
    );
}

const HOOK_HANDLED: &str = "case \"hook\" {\n  let r <- webhooks.POST(\"/webhooks/processor\", \"x\") by ProcessorHook(\"h\")\n  expect r is Handled(_)\n}\n";

/// #5292: a case not refused for its tier that matches `Handled` against a route's `HttpResult` is
/// told only that the variant is unknown, not to consume `CallOutcome`, which is another call's type.
#[test]
fn an_httpresult_matched_as_handled_is_not_told_to_consume_calloutcome() {
    assert_eq!(
        categories(&format!("suite shop.payments\n\n{HOOK_HANDLED}")),
        vec!["bynk.types.is_unknown_variant".to_string()]
    );
}

const HOOK_MATCH: &str = "case \"hook\" {\n  let r <- webhooks.POST(\"/webhooks/processor\", \"x\") by ProcessorHook(\"h\")\n  let s = match r {\n    Handled(_) => \"handled\"\n    _ => \"other\"\n  }\n  expect s == \"other\"\n}\n";

/// #5292: the same for a `match` arm, whose unknown variant is reported at the whole pattern as
/// `unknown_variant_in_pattern` rather than at the variant as `is_unknown_variant`.
#[test]
fn a_match_arm_on_an_httpresult_is_not_told_to_consume_calloutcome() {
    assert_eq!(
        categories(&format!("suite shop.payments\n\n{HOOK_MATCH}")),
        vec!["bynk.types.unknown_variant_in_pattern".to_string()]
    );
}

/// The notes of the `category` errors reported for `suite` (#5321).
fn notes(suite: &str, category: &str) -> Vec<Vec<String>> {
    let files: HashMap<PathBuf, String> = [
        ("bynk.toml", "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\", \"tests\"]\n"),
        ("src/shop/payments.bynk", CONTEXT),
        ("tests/payments.bynk", suite),
    ]
    .into_iter()
    .map(|(p, s)| (PathBuf::from(p), s.to_string()))
    .collect();
    bynk_driver::project::analyse_in_memory_project_tables(&files)
        .errors
        .iter()
        .filter(|a| a.error.category == category)
        .map(|a| a.error.notes.clone())
        .collect()
}

const OUTCOME_NOTE: &str = "`Handled` here is `HttpOutcome`'s: a `system` case's address produces it, and below `system` the call returns the route's own `HttpResult`";
const HOOK_NESTED: &str = "case \"hook\" {\n  let r <- webhooks.POST(\"/webhooks/processor\", \"x\") by ProcessorHook(\"h\")\n  let w: Result[HttpResult[String], String] = Ok(r)\n  expect w is Ok(Handled(_))\n}\n";

/// #5299, #5321: `Handled` against a route's `HttpResult` in a test body is explained as
/// `HttpOutcome`'s, in the `is` form, the `match` form and a pattern nested in an `is` alike.
#[test]
fn every_unknown_variant_form_carries_the_httpoutcome_note() {
    for (form, case, code) in [
        ("is", HOOK_HANDLED, "bynk.types.is_unknown_variant"),
        ("match", HOOK_MATCH, "bynk.types.unknown_variant_in_pattern"),
        (
            "nested",
            HOOK_NESTED,
            "bynk.types.unknown_variant_in_pattern",
        ),
    ] {
        assert_eq!(
            notes(&format!("suite shop.payments\n\n{case}"), code),
            vec![vec![OUTCOME_NOTE.to_string()]],
            "{form}"
        );
    }
}

/// The note is for a test body only: the same arm in context code has none.
#[test]
fn context_code_matching_handled_gets_no_httpoutcome_note() {
    let context = format!(
        "{CONTEXT}\nfn describe(r: HttpResult[String]) -> String {{\n  match r {{\n    Handled(_) => \"handled\"\n    _ => \"other\"\n  }}\n}}\n"
    );
    let files: HashMap<PathBuf, String> = [
        (
            "bynk.toml",
            "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
        ),
        ("src/shop/payments.bynk", context.as_str()),
    ]
    .into_iter()
    .map(|(p, s)| (PathBuf::from(p), s.to_string()))
    .collect();
    let got: Vec<_> = bynk_driver::project::analyse_in_memory_project_tables(&files)
        .errors
        .iter()
        .filter(|a| a.error.category == "bynk.types.unknown_variant_in_pattern")
        .map(|a| a.error.notes.clone())
        .collect();
    assert_eq!(got, vec![Vec::<String>::new()]);
}
