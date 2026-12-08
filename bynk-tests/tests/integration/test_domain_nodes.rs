//! 1A.17 (#3718): the test-domain constructs (`expect`, `advance`, `Val`,
//! observations, `trace` and fault claims) lower to nodes.
//!
//! Each project is emitted in memory and the exact lines are pinned.

use bynk_check::project_model::BuildTarget;

const PAYMENT: &str =
    include_str!("../fixtures/positive/246_observation_surface/src/commerce/payment.bynk");
const VAULT: &str = include_str!("../fixtures/positive/1706_expect_faults/src/demo/vault.bynk");
const MONEY: &str = include_str!("../fixtures/positive/144_mock_refined/src/commerce/money.bynk");
const SHAPES: &str = include_str!("../fixtures/positive/145_mock_bare_kinds/src/demo/shapes.bynk");
const HOLDS: &str = include_str!("../fixtures/positive/2137_harness_clock/src/ck/holds.bynk");

/// `the test module's TypeScript` for a project of `ctx` and one
/// suite.
fn emit(ctx_path: &str, ctx: &str, suite: &str) -> String {
    let out = bynk_driver::project::compile_files_in_memory(
        &[(ctx_path, ctx), ("tests/t.bynk", suite)],
        BuildTarget::Bundle,
        Default::default(),
        true,
    )
    .unwrap_or_else(|_| panic!("fixture should compile:\n{suite}"));
    let text: String = out
        .artefacts
        .docs
        .iter()
        .filter(|(p, _)| p.to_string_lossy().starts_with("tests/"))
        .map(|(_, d)| d.text())
        .collect::<Vec<_>>()
        .join("\n");
    text
}

/// The suite with each `lines` entry as one `expect` in a case, and the
/// baseline with every one replaced by `expect true`.
fn suite(header: &str, prelude: &str, lines: &[&str], name: &str) -> (String, String) {
    let build = |f: &dyn Fn(&str) -> String| {
        let body: String = lines.iter().map(|l| format!("    {}\n", f(l))).collect();
        format!("suite {name} {{\n{header}\n  case \"c\" {{\n{prelude}{body}  }}\n}}\n")
    };
    (
        build(&|l| l.to_string()),
        build(&|_| "expect true".to_string()),
    )
}

fn emit_suite(
    ctx_path: &str,
    ctx: &str,
    header: &str,
    prelude: &str,
    lines: &[&str],
    name: &str,
) -> String {
    let (with, _) = suite(header, prelude, lines, name);
    emit(ctx_path, ctx, &with)
}

const PAYMENT_HEADER: &str = "  stub Logger.log(_) returns ()\n  stub Logger.warn(_) returns ()";
const PAYMENT_PRELUDE: &str = "    let r <- authorise.call(100)\n";

#[test]
fn observations_and_trace_are_nodes() {
    let text = emit_suite(
        "commerce/payment.bynk",
        PAYMENT,
        PAYMENT_HEADER,
        PAYMENT_PRELUDE,
        &[
            "expect Logger.log never called",
            "expect Logger.log called",
            "expect Logger.log called 2 times",
            "expect Logger.warn called once",
            "expect Logger.log before Logger.warn",
            "expect Logger.log called with msg == \"start\"",
            "expect Logger.log called 1 times with msg == \"checking\"",
        ],
        "commerce.payment",
    );
    assert!(
        text.contains("(__obs.log[\"Logger.log\"] ?? []).length === 0)"),
        "{text}"
    );
    assert!(text.contains(".length >= 1)"), "{text}");
    assert!(text.contains(".length === (2))"), "{text}");
    assert!(text.contains("[0].order < "), "{text}");
    // The `Cap.op` key prints through the printer's escaper exactly as the
    // old `{key:?}` did: no escapes for an identifier pair.
    assert!(text.contains("__obs.log[\"Logger.warn\"]"), "{text}");
    // The `with` predicate's arrow body is the multi-line form.
    assert!(
        text.contains(".filter((__c: { args: unknown[] }) => {\n      const { msg } = { msg: __c.args[0] } as __Logger_log_Call;\n      return (msg === \"start\");\n    }).length"),
        "{text}"
    );

    let with = suite(
        PAYMENT_HEADER,
        PAYMENT_PRELUDE,
        &["let calls = trace(Logger.log)\n    expect true"],
        "commerce.payment",
    )
    .0;
    let trace = emit("commerce/payment.bynk", PAYMENT, &with);
    assert!(
        trace.contains("(((__obs.log[\"Logger.log\"] ?? []).map((__c: { args: unknown[] }) => ({ msg: __c.args[0] }))) as __Logger_log_Call[])"),
        "{trace}"
    );
}

#[test]
fn a_fault_claim_is_a_try_catch_arrow_that_rethrows_expectation_errors() {
    // A pure call, so the claim's child is a node.
    const BOOM: &str = "commons demo.boom\n\nfn boom(x: Int) -> Effect[Int] { Effect.pure(x) }\n";
    let text = emit_suite(
        "demo/boom.bynk",
        BOOM,
        "",
        "",
        &["expect boom(1) faults"],
        "demo.boom",
    );
    for want in [
        "(await (async () => {\n      try {\n        await (boom(1));\n        return false;\n      } catch (__e) {\n        if (__e instanceof ExpectationError) {\n          throw __e;\n        }\n        return true;\n      }\n    })())",
        "expect boom(1) faults\\n  the call returned without faulting",
    ] {
        assert!(text.contains(want), "missing {want:?} in:\n{text}");
    }
}

#[test]
fn expect_is_a_one_line_if_over_a_not_of_the_parenthesised_condition() {
    let text = emit_suite(
        "demo/vault.bynk",
        VAULT,
        "  stub Vault.open() returns 1",
        "    let r <- box.call()\n",
        &["expect r == 2", "expect r > 0"],
        "demo.vault",
    );
    // The two layout probes: `!(cond)` takes no extra brackets, and the
    // `throw` stays on the `if`'s own line.
    assert!(
        text.contains("if (!(r === 2)) { throw __bynkExpectFailure(\"tests/t.bynk:"),
        "{text}"
    );
    assert!(
        text.contains("\"expect r == 2\\n  expected: r == 2\\n  actual:   \" + __bynkShow((r)) + \" == \" + __bynkShow((2)));"),
        "{text}"
    );
}

/// #5204: `Val` of an opaque refined type honours the refinement, as it does a refined type's,
/// so the value passes the boundary it is sent through. This reads the emitted value, so it
/// needs no runtime.
#[test]
fn val_of_an_opaque_refined_type_honours_its_refinement() {
    const CODES: &str = "commons demo.codes\n\n\
        type Sku = opaque String where Matches(\"[A-Z]{3}-[0-9]{4}\") @example(\"WDG-0001\")\n\
        type Code = opaque String where MinLength(8)\n\
        type Plain = opaque String\n";
    let text = emit(
        "demo/codes.bynk",
        CODES,
        "suite demo.codes {\n  case \"c\" {\n    let a = Val[Sku]\n    let b = Val[Code]\n    let c = Val[Plain]\n    expect true\n  }\n}\n",
    );
    assert!(
        text.contains("const a = Sku.unsafe(\"WDG-0001\");"),
        "{text}"
    );
    assert!(
        text.contains("const b = Code.unsafe(\"xxxxxxxx\");"),
        "{text}"
    );
    assert!(text.contains("const c = Plain.unsafe(\"mock\");"), "{text}");
}

/// #5227: a property's `where` and body count too, and the mined values stay deterministic and few.
#[test]
fn a_propertys_where_and_body_contribute_and_the_count_is_capped() {
    let literals: Vec<String> = (1..=40).map(|i| format!("n != {}", i * 1000)).collect();
    let body = literals.join(" && ");
    let text = emit(
        "demo/n.bynk",
        "commons demo.n\n\ntype T = Int where Positive\n",
        &format!(
            "suite demo.n {{\n  property \"p\" {{\n    for all n: Int where n != 77 {{\n      expect {body}\n    }}\n  }}\n}}\n"
        ),
    );
    // `77` from the `where` is mined, and so is a body literal.
    assert!(text.contains("76n") && text.contains("78n"), "{text}");
    // At most 16 mined values: well under the 40 body literals.
    let line = text
        .lines()
        .find(|l| l.contains("name: \"n\", boundaries: ["))
        .expect("the binding's descriptor");
    let list = &line[line.find("boundaries: [").unwrap() + "boundaries: [".len()..];
    let count = list[..list.find(']').unwrap()].split(',').count();
    // The five every `Int` has, and the mined ones: the lowest eight and the highest eight.
    assert_eq!(count, 5 + 16, "{list}");
    assert!(list.contains("2000n") && !list.contains("20000n"), "{list}");
    assert!(list.contains("40001n"), "{list}");
}

/// #5227 (review): a literal at the safe-integer limit has a mined neighbour beyond it, which is
/// no boundary of any `Int`.
#[test]
fn a_literal_at_the_safe_integer_limit_has_no_boundary_beyond_it() {
    let text = emit(
        "demo/n.bynk",
        "commons demo.n\n\ntype T = Int where Positive\n",
        "suite demo.n {\n  property \"p\" {\n    for all n: Int where n < 9007199254740991 {\n      expect n != 5\n    }\n  }\n}\n",
    );
    assert!(text.contains("name: \"n\", boundaries: ["), "{text}");
    // Its neighbour above is outside the safe-integer range every plain `Int` draws from, so it is no boundary.
    assert!(!text.contains("9007199254740992n"), "{text}");
}

/// #5227 (review): one draw tier per literal written, not one per mined neighbour, so a named
/// magnitude does not crowd out the built-in decades.
#[test]
fn a_literal_adds_one_draw_tier_not_three() {
    let text = emit(
        "demo/n.bynk",
        "commons demo.n\n\ntype T = Int where Positive\n",
        "suite demo.n {\n  property \"p\" {\n    for all n: Int where n != 100000 {\n      expect n != 5\n    }\n  }\n}\n",
    );
    assert!(
        text.contains("rng.intWide(-9007199254740991n, 9007199254740991n, [100000n])"),
        "{text}"
    );
    // The neighbours are still boundaries.
    assert!(
        text.contains("99999n") && text.contains("100001n"),
        "{text}"
    );
}

/// #5227: a named `Int` constant is mined like the literal it denotes (also through a chain of
/// constants and a negative one), and anything that is not exactly an `Int` constant is skipped:
/// the clause below names each of them, so a skip that did not work would show.
#[test]
fn named_int_consts_are_mined_and_other_consts_are_skipped() {
    const UNIT: &str = "commons demo.n\n\n\
        type Id = opaque Int\n\
        type Small = Int where InRange(0, 9999)\n\
        const A: Int = 5000\n\
        const B: Int = A\n\
        const NEG: Int = -3000\n\
        const OPAQUE: Id = Id.unsafe(7777)\n\
        const REFINED: Small = 8888\n\
        const VIA_REFINED: Int = REFINED\n\
        const NAME: String = \"x\"\n";
    let text = emit(
        "demo/n.bynk",
        UNIT,
        "suite demo.n {\n  property \"p\" {\n    for all n: Int where n != B && n != NEG && n != 1234 && n != REFINED && n != VIA_REFINED {\n      expect NAME == \"x\" && OPAQUE == OPAQUE\n    }\n  }\n}\n",
    );
    let line = text
        .lines()
        .find(|l| l.contains("name: \"n\", boundaries: ["))
        .expect("the binding's descriptor");
    // `B` is `A` is 5000; `NEG` is -3000; 1234 is written.
    for want in [
        "4999n", "5000n", "5001n", "-3001n", "-3000n", "-2999n", "1233n", "1234n",
    ] {
        assert!(line.contains(want), "{want} in {line}");
    }
    assert!(line.contains("[1234n, 3000n, 5000n])"), "{line}");
    // The clause names a refined constant, an `Int` constant that chains through it, an opaque
    // one and a `String`: none is an `Int` constant, so none is mined.
    for skipped in ["7777n", "8888n", "8887n", "8889n"] {
        assert!(!line.contains(skipped), "{skipped} in {line}");
    }
}

#[test]
fn val_builds_nodes_for_every_shape() {
    let text = emit(
        "commerce/money.bynk",
        MONEY,
        "suite commerce.money {\n  case \"c\" {\n    let d = Val[Quantity]\n    let q = Val[Quantity](50)\n    expect d == q\n  }\n}\n",
    );
    assert!(text.contains("const d = (1 as any);"), "{text}");
    assert!(text.contains("const q = (50 as any);"), "{text}");

    let shapes = emit(
        "demo/shapes.bynk",
        SHAPES,
        "suite demo.shapes {\n  case \"c\" {\n    let s = Val[Status]\n    let c = Val[Cart]\n    expect s is Active(_)\n  }\n}\n",
    );
    assert!(shapes.contains("const s = Status.Active(0);"), "{shapes}");
    assert!(
        shapes.contains("const c = { id: OrderId.unsafe(\"mock\"), count: 0 };"),
        "{shapes}"
    );
}

#[test]
fn advance_is_a_call_statement() {
    let text = emit(
        "ck/holds.bynk",
        HOLDS,
        "suite ck.holds {\n  case \"c\" {\n    advance Clock by 16.minutes\n    let back = 0.minutes - 1.minute\n    advance Clock by back\n  }\n}\n",
    );
    assert!(text.contains("__bynkAdvanceClock(960000);"), "{text}");
    assert!(text.contains("__bynkAdvanceClock(back);"), "{text}");
}

/// Hoisting order (#3718, Risks). `expect len(Day.of("x")?) == 1` hoists the
/// `?` guard out of the comparison's left operand. The hoisted statements must
/// land before the `if (!(…))`. Each operand is lowered once and bound to a
/// temporary that the condition and the failure detail both read, so
/// `Day.of(` runs once, not once for the condition and once for the detail.
#[test]
fn a_hoisting_operand_runs_once_before_the_expect_and_its_detail_reads_the_temporary() {
    const DAY: &str = "commons demo.day\n\ntype Day = String where NonEmpty\n\nfn len(d: Day) -> Int { d.length() }\n";
    let text = emit(
        "demo/day.bynk",
        DAY,
        "suite demo.day\n\ncase \"q\" {\n  expect len(Day.of(\"x\")?) == 1\n}\n",
    );
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = |needle: &str| {
        lines
            .iter()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no line with {needle:?} in:\n{text}"))
    };
    let temp = at("const __r0 = Day.of(");
    let guard = at("tag === \"Err\"");
    let left = at("const __r1 = len(__r0.value);");
    let right = at("const __r2 = 1;");
    let expect = lines
        .iter()
        .position(|l| l.starts_with("if (!("))
        .unwrap_or_else(|| panic!("no expect in:\n{text}"));
    assert!(
        temp < guard && guard < left && left < right && right < expect,
        "hoisted statements precede the expect:\n{text}"
    );
    let line = lines[expect];
    assert!(line.starts_with("if (!(__r1 === __r2))"), "{line}");
    assert!(line.contains("__bynkShow((__r1))"), "{line}");
    assert!(line.contains("__bynkShow((__r2))"), "{line}");
    assert_eq!(
        lines.iter().filter(|l| l.contains("= Day.of(")).count(),
        1,
        "{text}"
    );
}

/// When only the right operand hoists, the left one is still bound after the
/// right one's hoists, so the order matches the single condition it replaces
/// (`1 === len(__r0.value)` read the left operand after the guard too).
#[test]
fn a_hoisting_right_operand_binds_both_temporaries_after_its_hoists() {
    const DAY: &str = "commons demo.day\n\ntype Day = String where NonEmpty\n\nfn len(d: Day) -> Int { d.length() }\n";
    let text = emit(
        "demo/day.bynk",
        DAY,
        "suite demo.day\n\ncase \"q\" {\n  expect 1 == len(Day.of(\"x\")?)\n}\n",
    );
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = |needle: &str| {
        lines
            .iter()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no line with {needle:?} in:\n{text}"))
    };
    let temp = at("const __r0 = Day.of(");
    let guard = at("tag === \"Err\"");
    let left = at("const __r1 = 1;");
    let right = at("const __r2 = len(__r0.value);");
    let expect = at("if (!(__r1 === __r2))");
    assert!(
        temp < guard && guard < left && left < right && right < expect,
        "{text}"
    );
}

/// An operand with no hoist is not bound: the condition and the detail read
/// the operand itself, as before.
#[test]
fn a_comparison_whose_operands_hoist_nothing_binds_no_temporary() {
    const DAY: &str = "commons demo.day\n\nfn len(d: String) -> Int { d.length() }\n";
    let text = emit(
        "demo/day.bynk",
        DAY,
        "suite demo.day\n\ncase \"q\" {\n  expect len(\"x\") == 1\n}\n",
    );
    assert!(!text.contains("const __r"), "{text}");
    assert!(text.contains("if (!(len(\"x\") === 1))"), "{text}");
}
