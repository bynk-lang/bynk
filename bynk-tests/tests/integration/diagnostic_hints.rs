//! #2808: the help notes on `return_mismatch` / `argument_mismatch` (suggest
//! `<Type>.of(…)`) and on `+` with a `String` operand (suggest interpolation).
//! A negative fixture's `expected_error.txt` matches `category message` only, so
//! the notes and the fix are pinned here, in the way `suggestions.rs` pins fixes.

use std::path::Path;

use bynk_syntax::error::{Applicability, CompileError, Suggestion};

fn errors(source: &str) -> Vec<CompileError> {
    match bynk_emit::compile(source, "hints.bynk") {
        Ok(_) => panic!("expected a compile failure for:\n{source}"),
        Err(errors) => errors,
    }
}

fn sole(errors: &[CompileError], category: &str) -> CompileError {
    let matching: Vec<_> = errors.iter().filter(|e| e.category == category).collect();
    assert_eq!(
        matching.len(),
        1,
        "expected exactly one `{category}`; got: {:?}",
        errors.iter().map(|e| e.category).collect::<Vec<_>>()
    );
    matching[0].clone()
}

fn has_of_hint(e: &CompileError, name: &str) -> bool {
    e.notes
        .iter()
        .any(|n| n.contains(&format!("use `{name}.of(value)`")))
}

fn apply(text: &str, s: &Suggestion) -> String {
    let mut edits = s.edits.clone();
    edits.sort_by_key(|(span, _)| span.start);
    let mut out = String::new();
    let mut last = 0;
    for (span, replacement) in &edits {
        out.push_str(&text[last..span.start]);
        out.push_str(replacement);
        last = span.end;
    }
    out.push_str(&text[last..]);
    out
}

// -- `.of` hint --

#[test]
fn return_of_base_where_refined_expected_suggests_of() {
    let e = errors(
        "commons demo {\n  type Age = Int where Positive\n\n  fn age(n: Int) -> Age {\n    n\n  }\n}\n",
    );
    let e = sole(&e, "bynk.types.return_mismatch");
    assert!(has_of_hint(&e, "Age"), "notes: {:?}", e.notes);
}

#[test]
fn argument_of_base_where_refined_expected_suggests_of() {
    let e = errors(
        "commons demo {\n  type Age = Int where Positive\n\n  fn show(a: Age) -> Int {\n    1\n  }\n\n  fn caller(n: Int) -> Int {\n    show(n)\n  }\n}\n",
    );
    let e = sole(&e, "bynk.types.argument_mismatch");
    assert!(has_of_hint(&e, "Age"), "notes: {:?}", e.notes);
}

#[test]
fn opaque_local_type_suggests_of() {
    let e = errors(
        "commons demo {\n  type Code = opaque String\n\n  fn code(s: String) -> Code {\n    s\n  }\n}\n",
    );
    let e = sole(&e, "bynk.types.return_mismatch");
    assert!(has_of_hint(&e, "Code"), "notes: {:?}", e.notes);
}

#[test]
fn base_mismatch_gets_no_of_hint() {
    // `Age` is over `Int`; a `String` is not its base.
    let e = errors(
        "commons demo {\n  type Age = Int where Positive\n\n  fn age(s: String) -> Age {\n    s\n  }\n}\n",
    );
    let e = sole(&e, "bynk.types.return_mismatch");
    assert!(e.notes.is_empty(), "notes: {:?}", e.notes);
}

#[test]
fn consumed_opaque_type_gets_no_of_hint() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hints/src");
    let overlay =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let result = bynk_ide::diagnose_project(&root, &overlay);
    let diags: Vec<_> = result
        .files
        .iter()
        .filter(|f| f.source_path.to_string_lossy().replace('\\', "/") == "shop.bynk")
        .flat_map(|f| f.diagnostics.iter())
        .collect();
    let mismatch = diags
        .iter()
        .find(|d| d.error.category == "bynk.types.return_mismatch")
        .unwrap_or_else(|| {
            panic!(
                "no return_mismatch; got {:?}",
                diags.iter().map(|d| d.error.category).collect::<Vec<_>>()
            )
        });
    assert!(
        !has_of_hint(&mismatch.error, "Amount"),
        "`Amount.of` is refused here; notes: {:?}",
        mismatch.error.notes
    );
}

// -- interpolation hint --

const NOTE: &str = "string interpolation";

fn concat(body: &str) -> String {
    format!(
        "commons demo {{\n  type Tag = {{ label: String }}\n\n  fn f(name: String, n: Int, p: Tag, d: Duration) -> String {{\n    {body}\n  }}\n}}\n"
    )
}

fn plus_error(body: &str) -> (String, CompileError) {
    let src = concat(body);
    let e = sole(&errors(&src), "bynk.types.type_mismatch");
    (src, e)
}

#[test]
fn string_plus_suggests_interpolation_with_a_fix() {
    let (src, e) = plus_error("\"hi \" + name");
    assert!(e.notes.iter().any(|n| n.contains(NOTE)), "{:?}", e.notes);
    assert_eq!(e.suggestions.len(), 1);
    let s = &e.suggestions[0];
    assert_eq!(s.applicability, Applicability::MachineApplicable);
    let fixed = apply(&src, s);
    assert!(fixed.contains("\"hi \\(name)\""), "{fixed}");
    bynk_emit::compile(&fixed, "hints.bynk").expect("the applied fix compiles");
}

#[test]
fn field_path_and_int_operands_are_fixed() {
    let (src, e) = plus_error("p.label + \": \" + name");
    // The innermost `+` fires alone; its fix is exact on its own operands.
    let s = &e.suggestions[0];
    assert!(apply(&src, s).contains("\"\\(p.label): \" + name"));
    let (src, e) = plus_error("\"n=\" + n");
    let fixed = apply(&src, &e.suggestions[0]);
    assert!(fixed.contains("\"n=\\(n)\""), "{fixed}");
    bynk_emit::compile(&fixed, "hints.bynk").expect("the applied fix compiles");
}

#[test]
fn unsafe_operands_get_the_note_without_a_fix() {
    for body in [
        "\"say \\\"hi\\\" \" + name",
        "\"tab\\t\" + name",
        "\"a\" + \"\\(name)\"",
        "\"hi \" + name.toUpper()",
        "\"n=\" + 5",
    ] {
        let (_, e) = plus_error(body);
        assert!(
            e.notes.iter().any(|n| n.contains(NOTE)),
            "{body}: {:?}",
            e.notes
        );
        assert!(
            e.suggestions.is_empty(),
            "{body} offered a fix: {:?}",
            e.suggestions
        );
    }
}

#[test]
fn int_plus_without_string_gets_no_interpolation_note() {
    let src = concat("n + true").replace("-> String", "-> Int");
    let e = sole(&errors(&src), "bynk.types.type_mismatch");
    assert!(e.notes.is_empty(), "{:?}", e.notes);
}

// -- `average` over a `Decimal` (#3421) --

#[test]
fn average_over_a_decimal_key_says_why_and_points_at_sum_then_div() {
    let e = errors(
        "commons demo {\n  type Line = { price: Decimal }\n\n  fn mean(lines: List[Line]) -> Option[Float] {\n    lines.average((l) => l.price)\n  }\n}\n",
    );
    let e = sole(&e, "bynk.query.sum_needs_numeric");
    let notes = e.notes.join(" ");
    assert!(notes.contains("scale"), "notes: {:?}", e.notes);
    assert!(
        notes.contains("`sum`") && notes.contains("`div("),
        "notes: {:?}",
        e.notes
    );
    // `Decimal.div` takes a `Decimal` divisor, so a count has to become one.
    assert!(notes.contains("Decimal.fromInt"), "notes: {:?}", e.notes);
}

#[test]
fn average_over_a_non_numeric_key_keeps_the_numeric_key_note() {
    let e = errors(
        "commons demo {\n  type Line = { name: String }\n\n  fn mean(lines: List[Line]) -> Option[Float] {\n    lines.average((l) => l.name)\n  }\n}\n",
    );
    let e = sole(&e, "bynk.query.sum_needs_numeric");
    let notes = e.notes.join(" ");
    assert!(notes.contains("numeric keys are"), "notes: {:?}", e.notes);
    assert!(
        !notes.contains("scale"),
        "no Decimal advice for a String: {:?}",
        e.notes
    );
}

#[test]
fn sum_over_a_non_numeric_key_lists_decimal_among_the_numeric_keys() {
    let e = errors(
        "commons demo {\n  type Line = { name: String }\n\n  fn total(lines: List[Line]) -> Int {\n    lines.sum((l) => l.name)\n  }\n}\n",
    );
    let e = sole(&e, "bynk.query.sum_needs_numeric");
    assert!(
        e.notes.join(" ").contains("`Decimal`"),
        "`sum` takes a `Decimal`, so the note names it: {:?}",
        e.notes
    );
}

/// #3437: a function that calls `e.detach()` needs the execution context, so calling it
/// from an agent handler is refused with `bynk.exec.unavailable`, and the note's chain
/// ends at `detach`. The fixture `3437_exec_unavailable_detach_agent_handler` pins the
/// message; the note is pinned here.
#[test]
fn exec_unavailable_through_detach_names_detach_at_the_end_of_the_chain() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/negative/3437_exec_unavailable_detach_agent_handler");
    let target = bynk_driver::project::BuildTarget::Bundle;
    let Err(failure) = super::e2e::compile_fixture(&dir, target) else {
        panic!("expected a compile failure");
    };
    let e = failure
        .errors
        .iter()
        .map(|a| &a.error)
        .find(|e| e.category == "bynk.exec.unavailable")
        .expect("a `bynk.exec.unavailable` error");
    assert!(
        e.notes
            .iter()
            .any(|n| n.contains("`wrapper` → `background` → `detach`")),
        "note should end the chain at `detach`: {:?}",
        e.notes
    );
}

/// #3959, §14.1 `bynk.given.parameterised_fn_value`: the note's lambda takes the
/// callee's own parameters, none or several, and binds every capability parameter.
/// The fixture `3959_parameterised_fn_value_binary` pins the messages; the notes are
/// pinned here.
#[test]
fn parameterised_fn_value_note_lambda_follows_the_callee_arity() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/negative/3959_parameterised_fn_value_binary");
    let target = bynk_driver::project::BuildTarget::Bundle;
    let Err(failure) = super::e2e::compile_fixture(&dir, target) else {
        panic!("expected a compile failure");
    };
    let notes: Vec<&String> = failure
        .errors
        .iter()
        .map(|a| &a.error)
        .filter(|e| e.category == "bynk.given.parameterised_fn_value")
        .flat_map(|e| &e.notes)
        .collect();
    for want in [
        "`() => flush(given Inner = …)`",
        "`(key, value) => put(key, value, given Inner = …, Outer = …)`",
    ] {
        assert!(
            notes.iter().any(|n| n.contains(want)),
            "a note should suggest {want}: {notes:?}"
        );
    }
}

/// #3959, track §9 and §14.1: a `stub` or `expect … called` that names a capability
/// parameter is told what to name instead: the kind's double in a commons suite, the
/// bound instance in a context's suite. The fixtures pin the messages; the notes are
/// pinned here.
#[test]
fn a_seam_named_after_a_capability_parameter_says_what_to_name() {
    for (fixture, code, want) in [
        (
            "3959_stub_parameter_commons_suite",
            "bynk.stub.not_a_seam",
            "the kind's own `Kv` (`given Store = Kv`) or a suite-local instance",
        ),
        (
            "3959_stub_parameter_context_suite",
            "bynk.stub.not_a_seam",
            "stub and observe the instance of `Kv` the call binds it to",
        ),
        (
            "3959_observe_parameter",
            "bynk.observe.not_a_seam",
            "observe the capability the call binds it to, an instance of `Kv`",
        ),
    ] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/negative")
            .join(fixture);
        let target = bynk_driver::project::BuildTarget::Bundle;
        let Err(failure) = super::e2e::compile_fixture(&dir, target) else {
            panic!("{fixture}: expected a compile failure");
        };
        let e = failure
            .errors
            .iter()
            .map(|a| &a.error)
            .find(|e| e.category == code)
            .unwrap_or_else(|| panic!("{fixture}: a `{code}` error"));
        assert!(
            e.notes.iter().any(|n| n.contains(want)),
            "{fixture}: a note should say {want}: {:?}",
            e.notes
        );
    }
}

/// #4996: five hints that named a form which did not compile, or left out the one fact needed.
/// Each negative fixture pins the message; the notes are pinned here, and each form a note names
/// is the body of the positive fixture of the same name, which compiles.
#[test]
fn the_five_hints_name_forms_that_compile() {
    for (fixture, code, wants) in [
        (
            "4996_bare_if_effect",
            "bynk.parse.bare_expression_statement",
            &[
                "for a pure value, bind it: `let _ = if verbose { …`",
                "`let _ <- if c { … } else { Effect.pure(()) }`, or end the block with the `if`",
            ][..],
        ),
        (
            "4996_unknown_name_agent_key",
            "bynk.resolve.unknown_name",
            &[
                "declared in this unit are in scope",
                "`id` is this agent's `key`: read it as `self.id`",
            ][..],
        ),
        (
            "4996_service_route_params",
            "bynk.test.service_unknown_route",
            &["`api.GET(\"/polls/:id\", <id>, …)`"][..],
        ),
        (
            "4996_suite_consumes",
            "bynk.consumes.unit_not_consumed",
            &["Add `consumes pay` to this file, inside the braces after the `suite` header."][..],
        ),
        (
            "4996_none_in_lambda",
            "bynk.types.cannot_infer_option_type_param",
            &[
                "`let none: Option[T] = None` on its own line",
                "There is no inline form yet",
            ][..],
        ),
    ] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/negative")
            .join(fixture);
        let target = bynk_driver::project::BuildTarget::Bundle;
        let Err(failure) = super::e2e::compile_fixture(&dir, target) else {
            panic!("{fixture}: expected a compile failure");
        };
        let e = failure
            .errors
            .iter()
            .map(|a| &a.error)
            .find(|e| e.category == code)
            .unwrap_or_else(|| panic!("{fixture}: a `{code}` error"));
        for want in wants {
            assert!(
                e.notes.iter().any(|n| n.contains(want)),
                "{fixture}: a note should say {want}: {:?}",
                e.notes
            );
        }
    }
}

/// #5733: each refusal of a timer says what to write instead. The fixtures pin the messages, several to a
/// file; the notes are pinned here.
#[test]
fn a_refused_timer_says_what_to_write() {
    let cases: &[(&str, &[(&str, &str)])] = &[
        (
            "5733_timer_declarations",
            &[
                ("bynk.timer.duplicate_name", ""),
                ("bynk.timer.key_named_timers", ""),
                ("bynk.timer.param_not_key", ""),
                ("bynk.timer.return_not_unit", ""),
            ],
        ),
        ("5733_timer_in_service", &[("bynk.timer.outside_agent", "")]),
        (
            "5733_timer_schedules",
            &[
                ("bynk.timer.no_operation", "`.after(<Duration>)`"),
                ("bynk.timer.not_callable", ""),
                (
                    "bynk.timer.schedule_outside_handler",
                    "when the handler commits",
                ),
                ("bynk.timer.unknown", "the timers of `Basket`: `expire`"),
            ],
        ),
        (
            "5733_fire_statements",
            &[
                ("bynk.test.fire_outside_case", "only the runtime runs one"),
                (
                    "bynk.test.fire_not_a_timer",
                    "`fire Basket(\"b1\").expire(\"o1\")`",
                ),
                ("bynk.timer.unknown", "`do Basket(key).start(…)`"),
                ("bynk.timer.not_callable", "`fire Basket(key).expire(…)`"),
            ],
        ),
    ];
    for (fixture, notes) in cases {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/negative")
            .join(fixture);
        let target = bynk_driver::project::BuildTarget::Bundle;
        let Err(failure) = super::e2e::compile_fixture(&dir, target) else {
            panic!("{fixture}: expected a compile failure");
        };
        for (code, want) in *notes {
            // An empty `want` asks only that the error is reported: its message says it all.
            let mut found = failure.errors.iter().filter(|a| a.error.category == *code);
            assert!(
                found.any(|a| want.is_empty() || a.error.notes.iter().any(|n| n.contains(want))),
                "{fixture}: a note of `{code}` should say {want}"
            );
        }
    }
}

/// #4996, #5309: the parser cannot see whether a bare `if` or `match` holds an effect, so it offers the
/// `let _ =` guess (`MaybeIncorrect`) for a pure one. Where the checker finds the value is an effect it
/// reports `unbound_effect` at the same place with the fix that compiles, `do ` (`let _ <- ` for an
/// `Effect[Result[..]]`, whose `Err` `do` refuses to drop), and the parser's guess is dropped, so the one
/// fix on offer is the one that compiles.
#[test]
fn a_bare_effect_is_offered_do_and_a_bare_pure_value_let() {
    let fixes = |fixture: &str| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/negative")
            .join(fixture);
        // The non-bailing analysis, which `bynk check --fix` and the editor read: the build stops at
        // the syntax error and never types the `if`.
        let check =
            super::e2e::check_fixture_with(&dir, bynk_driver::project::BuildTarget::Bundle, None);
        let mut offered: Vec<(&'static str, Applicability, String)> = Vec::new();
        for a in &check.errors {
            for s in &a.error.suggestions {
                offered.push((a.error.category, s.applicability, s.edits[0].1.clone()));
            }
        }
        offered
    };
    // An effect in a branch: the checker's `do `, machine-applicable; the parser offers nothing.
    for fixture in [
        "4996_bare_if_effect",
        "5008_bare_if_effect_pure",
        "5008_bare_if_logger",
        "5008_bare_match_effect_pure",
    ] {
        assert_eq!(
            fixes(fixture),
            [(
                "bynk.effect.unbound_effect",
                Applicability::MachineApplicable,
                "do ".to_string()
            )],
            "{fixture}"
        );
    }
}

/// #5309: an effect that returns a `Result` is run with `let _ <- `, since `do` refuses to drop an `Err`.
#[test]
fn a_bare_effect_that_returns_a_result_is_offered_let_bind() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/negative/5309_bare_if_effect_result");
    let check =
        super::e2e::check_fixture_with(&dir, bynk_driver::project::BuildTarget::Bundle, None);
    let offered: Vec<_> = check
        .errors
        .iter()
        .flat_map(|a| a.error.suggestions.iter().map(|s| (a.error.category, s)))
        .collect();
    assert_eq!(offered.len(), 1, "{offered:?}");
    let (category, s) = offered[0];
    assert_eq!(category, "bynk.effect.unbound_effect");
    // It discards the `Result`, so any `Err` is dropped: the editor offers it, `--fix` leaves it.
    assert_eq!(s.applicability, Applicability::MaybeIncorrect);
    assert_eq!(s.edits[0].1, "let _ <- ");
    assert!(s.message.contains("discard its `Result`"), "{}", s.message);
}

/// #5309: a pure bare `if` still gets the parser's `let _ = ` (`MaybeIncorrect`): the checker finds no
/// effect, so nothing refines it.
#[test]
fn a_bare_pure_if_is_still_offered_let() {
    let e = errors(
        "commons demo {\n  fn pick(n: Int) -> Int {\n    if n > 0 {\n      1\n    } else {\n      2\n    }\n    3\n  }\n}\n",
    );
    let bare = e
        .iter()
        .find(|e| e.category == "bynk.parse.bare_expression_statement")
        .expect("a `bare_expression_statement` error");
    assert_eq!(bare.suggestions.len(), 1, "{bare:?}");
    let s = &bare.suggestions[0];
    assert_eq!(s.applicability, Applicability::MaybeIncorrect, "{s:?}");
    assert_eq!(s.edits[0].1, "let _ = ");
    assert!(
        e.iter().all(|e| e.category != "bynk.effect.unbound_effect"),
        "{e:?}"
    );
}

// -- `Result` type parameters across `match` arms (#5062) --

#[test]
fn a_result_that_only_its_match_arms_would_complete_says_how_to_annotate() {
    let e = errors(
        "commons demo {\n  fn pick(i: Int) -> Int {\n    let r = match i {\n      1 => Ok(i),\n      _ => Err(\"bad\"),\n    }\n    1\n  }\n}\n",
    );
    let cannot: Vec<_> = e
        .iter()
        .filter(|e| e.category == "bynk.types.cannot_infer_result_type_params")
        .collect();
    assert_eq!(cannot.len(), 2, "one per arm: {cannot:?}");
    for err in cannot {
        let note = err.notes.join("\n");
        assert!(
            note.contains("another branch") && note.contains("let r: Result[T, E] = match"),
            "the note explains that arms do not complete one another and how to annotate: {note}"
        );
    }
}

/// #5062 review: a plain `let r = Ok(1)` has no `match`, so its note leads with the plain fix and
/// mentions a branch only as a condition.
#[test]
fn a_bare_ok_note_does_not_blame_a_sibling_arm() {
    let e = errors("commons demo {\n  fn run() -> Int {\n    let r = Ok(1)\n    1\n  }\n}\n");
    let err = sole(&e, "bynk.types.cannot_infer_result_type_params");
    let note = err.notes.join("\n");
    assert!(
        note.starts_with(
            "`Ok(...)` fixes only the success type, so the error type has to come from context"
        ) && !note.contains("sibling"),
        "{note}"
    );
}

/// An `Ok` around the value its context expects is told to go, not to be annotated: a newcomer
/// wrapped an agent handler's record in `Ok` out of habit from the HTTP handlers.
#[test]
fn an_ok_around_the_expected_plain_value_says_to_drop_it() {
    for (source, wanted) in [
        (
            "commons demo {\n  fn half(n: Int) -> Int {\n    Ok(n / 2)\n  }\n}\n",
            "Int",
        ),
        (
            "commons demo {\n  type Summary = { count: Int }\n\n  fn summary(n: Int) -> Effect[Summary] {\n    Ok(Summary { count: n })\n  }\n}\n",
            "Summary",
        ),
    ] {
        let e = errors(source);
        let err = sole(&e, "bynk.types.cannot_infer_result_type_params");
        let note = err.notes.join("\n");
        assert!(
            note.contains(&format!("the type expected here is `{wanted}`"))
                && note.contains("leave out the `Ok`")
                && !note.contains("annotate"),
            "{note}"
        );
    }
    // A value of another type isn't fixed by dropping the `Ok`, so the note stays general.
    let e = errors("commons demo {\n  fn half(n: Int) -> Int {\n    Ok(\"half\")\n  }\n}\n");
    let note = sole(&e, "bynk.types.cannot_infer_result_type_params")
        .notes
        .join("\n");
    assert!(!note.contains("leave out the `Ok`"), "{note}");
}

/// #5253: `stub` and `expect … called` accept the same seams. The fixture names five capabilities
/// in both forms (a declared one, two a `consumes` list names, one only an adapter's provider is
/// given, one the target never names); the two checks refuse the same set, and a refused `stub`
/// points at the adapter's own suite or the `consumes` list that would make it a seam.
#[test]
fn stub_and_observe_refuse_the_same_seams() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/negative/5253_stub_and_observe_seams");
    let Err(failure) = super::e2e::compile_fixture(&dir, bynk_driver::project::BuildTarget::Bundle)
    else {
        panic!("expected a compile failure");
    };
    let refused = |code: &str| -> std::collections::BTreeSet<String> {
        failure
            .errors
            .iter()
            .map(|a| &a.error)
            .filter(|e| e.category == code)
            .map(|e| e.message.split('`').nth(1).unwrap_or_default().to_string())
            .collect()
    };
    let stubs = refused("bynk.stub.not_a_seam");
    let observes = refused("bynk.observe.not_a_seam");
    assert_eq!(stubs, observes, "stub and observe disagree on the seams");
    assert_eq!(
        stubs.iter().map(String::as_str).collect::<Vec<_>>(),
        ["Clock", "Random"]
    );
    let note_of = |cap: &str| -> String {
        failure
            .errors
            .iter()
            .map(|a| &a.error)
            .find(|e| {
                e.category == "bynk.stub.not_a_seam" && e.message.contains(&format!("`{cap}`"))
            })
            .map(|e| e.notes.join(" "))
            .unwrap_or_default()
    };
    assert!(
        note_of("Clock").contains("test the adapter in its own suite (`suite greet`)"),
        "{}",
        note_of("Clock")
    );
    assert!(
        note_of("Random").contains("`consumes bynk { Random }`"),
        "{}",
        note_of("Random")
    );
}

// -- `Option.any` hint (#5408) --

#[test]
fn option_exists_and_is_some_and_point_at_any() {
    for spelling in ["exists", "isSomeAnd"] {
        let e = errors(&format!(
            "commons demo {{\n  fn low(level: Option[Int]) -> Bool {{\n    level.{spelling}((n) => n < 5)\n  }}\n}}\n"
        ));
        let e = sole(&e, "bynk.types.method_not_found");
        assert!(
            e.notes
                .iter()
                .any(|n| n.contains("spelled `any` on `Option`")),
            "`{spelling}`: notes: {:?}",
            e.notes
        );
    }
}

#[test]
fn unrelated_option_method_gets_no_any_hint() {
    let e = errors(
        "commons demo {\n  fn low(level: Option[Int]) -> Bool {\n    level.bogus((n) => n < 5)\n  }\n}\n",
    );
    let e = sole(&e, "bynk.types.method_not_found");
    assert!(
        !e.notes.iter().any(|n| n.contains("spelled `any`")),
        "notes: {:?}",
        e.notes
    );
}
