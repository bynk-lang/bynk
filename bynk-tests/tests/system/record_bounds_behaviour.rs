//! #4921 — a record built by a literal holds its inline field refinements.
//!
//! A literal written into a bounded field is refused at compile time (the checker's tests and a
//! negative fixture). Every other value is checked as the record is built, and a violation faults
//! with the decode's `RefinementViolation` shape. This file runs the emitted code under node, on
//! the bundle target; the Workers target lowers the same construction, whose emitted text is
//! asserted at the end.
//!
//! Skips loudly without `tsc` and `node`; `BYNK_REQUIRE_TSC=1` turns the skip into a failure.

use super::events_behaviour::run_bundle;
use bynk_driver::project::BuildTarget;
use std::fs;

// A record with a field of each kind that needs its own check: a plain bound, a `Decimal`, a
// `Matches` pattern with a backslash, a named refined type with an inline bound on top, and a
// field named `p` (clear of the emitted payload local). Every value a service writes is an
// argument or an expression, never a literal, so the check is the run-time one.
const SOURCE: &str = r#"context commerce.order

type Sku = String where MinLength(2)

type Line = {
  p: Int where Positive,
  price: Decimal where Positive,
  code: String where Matches("[A-Z]+\\d"),
  sku: Sku where MaxLength(4),
  note: String,
}

type Order = { id: String, line: Line }

type Page[T] = { items: List[T], n: Int where Positive }

service buildLine {
  on call(p: Int, negPrice: Bool, code: String, sku: Sku) -> Effect[Int] by Caller {
    let price = if negPrice { 0.00d - 1.00d } else { 1.00d }
    let line = Line { p: p, price: price, code: code, sku: sku, note: "n" }
    line.p
  }
}

service respread {
  on call(p: Int) -> Effect[Int] by Caller {
    let line = Line { p: p, price: 1.00d, code: "AB1", sku: "abc", note: "n" }
    let again = Line { ...line, p: p - 1 }
    again.p
  }
}

service buildPage {
  on call(n: Int) -> Effect[Int] by Caller {
    let page: Page[Int] = Page { items: [], n: n }
    page.n
  }
}

service buildOrder {
  on call(p: Int) -> Effect[String] by Caller {
    let o = Order { id: "o1", line: Line { p: p, price: 1.00d, code: "AB1", sku: "abc", note: "n" } }
    o.id
  }
}
"#;

// A second context only so the project composes (`composeApp`): a single context emits no wiring.
const SOURCE_OTHER: &str = r#"context commerce.audit

consumes commerce.order

service ping {
  on call() -> Effect[Int] by Caller {
    1
  }
}
"#;

const DRIVER_TS: &str = r#"import { composeApp } from "./compose.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) throw new Error("FAIL: " + msg);
}

const app: any = composeApp();

async function fault(call: () => Promise<any>): Promise<any> {
  try {
    await call();
  } catch (e) {
    return e;
  }
  return null;
}

// Inside every bound: built.
assert((await app.order.buildLine(1, false, "AB1", "abc")) === 1, "an in-bound record is built");

// Each bound refuses, with the decode's shape: kind, a path relative to the record, the field,
// the rule and the value, and the type in the message.
const p: any = await fault(() => app.order.buildLine(0, false, "AB1", "abc"));
assert(p !== null, "a non-positive p must fault");
assert(p.kind === "RefinementViolation", "the kind is the decode's");
assert(p.path === ".p", "the path is the decode's format: " + p.path);
assert(p.violation.field === "p", "a field named `p` is checked, not shadowed");
assert(p.violation.rule.tag === "Positive", "the rule tag");
assert(p.violation.value === 0, "the offending value");
assert(p.message.includes("record Line"), "the type is named: " + p.message);

const price: any = await fault(() => app.order.buildLine(1, true, "AB1", "abc"));
assert(price !== null && price.violation.field === "price", "a negative Decimal is refused");
assert(typeof price.violation.value === "string", "a Decimal violation reports its canonical text");

const code: any = await fault(() => app.order.buildLine(1, false, "ab1", "abc"));
assert(code !== null && code.violation.field === "code", "a Matches miss is refused");
assert(code.message.includes("must match /[A-Z]+\\d/"), "the message is escaped once: " + code.message);

const sku: any = await fault(() => app.order.buildLine(1, false, "AB1", "abcde"));
assert(sku !== null && sku.violation.field === "sku", "an inline bound on a named refined type is checked");

// A spread checks the override, not the base.
assert((await app.order.respread(5)) === 4, "a valid override is built");
const spread: any = await fault(() => app.order.respread(1));
assert(spread !== null && spread.violation.field === "p", "an overriding value outside the bound faults");

// A generic record's scalar bound is checked like any other.
assert((await app.order.buildPage(3)) === 3, "a valid generic record is built");
const page: any = await fault(() => app.order.buildPage(0));
assert(page !== null && page.violation.field === "n", "a generic record's bound is checked");
assert(page.message.includes("record Page"), "the generic record is named: " + page.message);

// A record nested in another is checked where it is built.
assert((await app.order.buildOrder(2)) === "o1", "a valid nested record is built");
const nested: any = await fault(() => app.order.buildOrder(0));
assert(nested !== null && nested.violation.field === "p", "the nested record's bound is checked");

console.log("ALL OK");
"#;

#[test]
fn bundle_a_record_literal_holds_its_inline_field_bounds() {
    let Some((_, tmp)) = run_bundle(
        "record-bounds",
        &[("order.bynk", SOURCE), ("audit.bynk", SOURCE_OTHER)],
        DRIVER_TS,
    ) else {
        return;
    };
    let _ = fs::remove_dir_all(&tmp);
}

/// The Workers target lowers the same construction: the emitted handlers carry the check, with the
/// same rule tags and the decode's path format.
#[test]
fn workers_the_construction_carries_the_check() {
    let tmp =
        std::env::temp_dir().join(format!("bynk-record-bounds-workers-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj/commerce");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("order.bynk"), SOURCE).unwrap();
    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(tmp.join("proj")).target(BuildTarget::Workers),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the record project to workers:\n{}",
            bynk_driver::render::render_project_errors(&failure.flatten())
        ),
    };
    let handlers = out
        .artefacts
        .docs
        .iter()
        .find(|(path, _)| path.ends_with("commerce-order/handlers.ts"))
        .map(|(_, doc)| doc.text().to_string())
        .unwrap_or_else(|| panic!("no commerce-order handlers.ts in the workers output"));
    for want in [
        "bynk: record Line: field `p` must be positive",
        "path: \".p\"",
        "tag: \"Matches\"",
    ] {
        assert!(handlers.contains(want), "missing `{want}`:\n{handlers}");
    }
    let _ = fs::remove_dir_all(&tmp);
}

const LITERALS_ONLY: &str = r#"context commerce.order

type Line = { p: Int where Positive, code: String where MaxLength(3), note: String }

service build {
  on call() -> Effect[Int] by Caller {
    let line = Line { p: 1, code: "AB1", note: "n" }
    let again = Line { ...line, p: 2 }
    again.p
  }
}
"#;

const FROM_AN_ARGUMENT: &str = r#"context commerce.order

type Line = { p: Int where Positive, code: String where MaxLength(3), note: String }

service build {
  on call(n: Int) -> Effect[Int] by Caller {
    let line = Line { p: n, code: "AB1", note: "n" }
    line.p
  }
}
"#;

fn workers_handlers(label: &str, source: &str) -> String {
    let tmp =
        std::env::temp_dir().join(format!("bynk-record-bounds-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj/commerce");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("order.bynk"), source).unwrap();
    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(tmp.join("proj")).target(BuildTarget::Workers),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the {label} project to workers:\n{}",
            bynk_driver::render::render_project_errors(&failure.flatten())
        ),
    };
    let text = out
        .artefacts
        .docs
        .iter()
        .find(|(path, _)| path.ends_with("commerce-order/handlers.ts"))
        .map(|(_, doc)| doc.text().to_string())
        .unwrap_or_else(|| panic!("no commerce-order handlers.ts in the workers output"));
    let _ = fs::remove_dir_all(&tmp);
    text
}

/// A literal the checker has accepted is discharged at compile time and costs nothing at run time;
/// a value that is not a literal is checked, and only the field it is written into: a missing
/// discharge can only add a check, never drop one.
#[test]
fn workers_a_literal_that_satisfies_costs_nothing_and_a_value_is_checked() {
    let literals = workers_handlers("literals", LITERALS_ONLY);
    assert!(
        !literals.contains("RefinementViolation"),
        "a satisfied literal needs no run-time check:\n{literals}"
    );
    let argument = workers_handlers("argument", FROM_AN_ARGUMENT);
    assert!(
        argument.contains("bynk: record Line: field `p` must be positive"),
        "a value from an argument is checked:\n{argument}"
    );
    assert!(
        !argument.contains("field `code`"),
        "the literal `code` beside it is discharged, so only `p` is checked:\n{argument}"
    );
}
