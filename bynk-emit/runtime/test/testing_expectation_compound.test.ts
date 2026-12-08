// #5217: what a failed `expect` over `&&`, `||` or `implies` says. The generated test module
// builds the report from thunks that run only on failure, in the predicate's own short-circuit
// order: an operand the program did not evaluate is never evaluated for the report.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  ExpectationError,
  __bynkExpectCompound,
  __bynkFailureDetail,
  __bynkRAllFalse,
  __bynkRCompare,
  __bynkRFirstFalse,
  __bynkRImplies,
  __bynkRPlain,
  __bynkRWas,
  __bynkShow,
  type __BynkReport,
} from "../src/testing/expectation.ts";

const show = (v: unknown) => () => __bynkShow(v);

test("a failed comparison leaf shows expected and actual, with the names inside a computed operand", () => {
  const r = __bynkRCompare("left + holding == 10", "==", false, show(7), show(10), [
    ["left", show(4)],
    ["holding", show(3)],
  ]);
  assert.deepEqual(r.lines, [
    "failed: left + holding == 10",
    "  expected: left + holding == 10",
    "  actual:   7 == 10",
  ]);
  assert.deepEqual(r.failed, ["left + holding == 10"]);
  assert.deepEqual(r.operands, [
    { expr: "left", value: "4" },
    { expr: "holding", value: "3" },
  ]);
});

test("a leaf that held says so, with its values, and is not listed as failed", () => {
  const r = __bynkRCompare("left == 0", "==", true, show(0), show(0));
  assert.deepEqual(r.lines, ["held: left == 0", "  actual:   0 == 0"]);
  assert.deepEqual(r.failed, []);
});

test("an `is` leaf and a plain leaf", () => {
  assert.deepEqual(__bynkRWas("r is Ok(_)", false, "r", show({ tag: "Err" })).lines, [
    "failed: r is Ok(_)",
    `  r was ${__bynkShow({ tag: "Err" })}`,
  ]);
  assert.deepEqual(__bynkRPlain("ready(job)", false).lines, ["failed: ready(job)"]);
  assert.deepEqual(__bynkRPlain("ready(job)", true).lines, ["held: ready(job)"]);
});

test("&&: the first conjunct that failed decides, and the ones after it are never touched", () => {
  const touched: string[] = [];
  const part = (name: string, held: boolean | undefined) => ({
    held: held === undefined ? undefined : () => (touched.push(`held ${name}`), held),
    report: () => (touched.push(`report ${name}`), __bynkRPlain(name, false)),
  });
  const r = __bynkRFirstFalse([part("a", true), part("b", false), part("c", undefined)]);
  assert.deepEqual(r.lines, ["failed: b"]);
  // `c` was never evaluated, nor reported: the program did not evaluate it either.
  assert.deepEqual(touched, ["held a", "held b", "report b"]);
});

test("&&: the last conjunct is the failed one when every earlier one held, without being evaluated", () => {
  let evaluated = false;
  const r = __bynkRFirstFalse([
    { held: () => true, report: () => __bynkRPlain("a", false) },
    { report: () => ((evaluated = true), __bynkRPlain("last", false)) },
  ]);
  assert.deepEqual(r.lines, ["failed: last"]);
  assert.equal(evaluated, true, "only its report was built");
});

test("||: every disjunct is reported, none was true", () => {
  const r = __bynkRAllFalse([
    () => __bynkRCompare("a == 1", "==", false, show(0), show(1)),
    () => __bynkRCompare("b == 2", "==", false, show(5), show(2)),
  ]);
  assert.deepEqual(r.lines, [
    "none held:",
    "  failed: a == 1",
    "    expected: a == 1",
    "    actual:   0 == 1",
    "  failed: b == 2",
    "    expected: b == 2",
    "    actual:   5 == 2",
  ]);
  assert.deepEqual(r.failed, ["a == 1", "b == 2"]);
});

test("implies: the antecedent held and the consequent failed", () => {
  const r = __bynkRImplies(
    () => __bynkRCompare("left == 0", "==", true, show(0), show(0)),
    () => __bynkRCompare("left > 0", ">", false, show(0), show(0)),
  );
  assert.deepEqual(r.lines, [
    "the antecedent held:",
    "  held: left == 0",
    "    actual:   0 == 0",
    "failed: left > 0",
    "  expected: left > 0",
    "  actual:   0 > 0",
  ]);
  assert.deepEqual(r.failed, ["left > 0"]);
});

test("nesting: a failed nested connective reports its own decisive leaf one level in", () => {
  const inner = () => __bynkRFirstFalse([{ held: () => true, report: () => __bynkRPlain("x", false) }, { report: () => __bynkRPlain("y", false) }]);
  const r = __bynkRAllFalse([() => __bynkRPlain("p", false), inner]);
  assert.deepEqual(r.lines, ["none held:", "  failed: p", "  failed: y"]);
});

test("a value of more than 2,000 characters is cut, as an `is` report cuts it", () => {
  const long = "x".repeat(2500);
  const r = __bynkRCompare("s == t", "==", false, () => long, show("t"));
  const actual = r.lines.find((l) => l.startsWith("  actual:"))!;
  assert.ok(actual.length < 2200, `${actual.length}`);
  assert.match(actual, /\(500 more characters/);
});

test("a leaf whose printing throws leaves no report: the failure is the plain one", () => {
  const head = "expect a == 1 && b == 2";
  const e = __bynkExpectCompound("t:1:1", 0, 10, head, () => {
    throw new Error("boom");
  });
  assert.ok(e instanceof ExpectationError);
  assert.equal(e.message, `${head}\n  at t:1:1`);
  assert.equal(e.failed, undefined);
  assert.equal(e.operands, undefined);
});

test("the failure carries the report in its message and the structured parts as fields", () => {
  const head = "expect a == 1 && left + holding == 10";
  const e = __bynkExpectCompound("t:3:9", 4, 40, head, (): __BynkReport =>
    __bynkRCompare("left + holding == 10", "==", false, show(7), show(10), [["left", show(4)]]),
  );
  assert.equal(
    e.message,
    `${head}\n  failed: left + holding == 10\n    expected: left + holding == 10\n    actual:   7 == 10\n  left was 4\n  at t:3:9`,
  );
  assert.deepEqual(e.failed, ["left + holding == 10"]);
  assert.deepEqual(e.operands, [{ expr: "left", value: "4" }]);
});

test("__bynkFailureDetail carries only what the error has", () => {
  const plain = new ExpectationError("l", 0, 1, "expect x");
  assert.deepEqual(__bynkFailureDetail(plain), {});
  const withActual = new ExpectationError("l", 0, 1, "expect x is A", "v");
  assert.deepEqual(__bynkFailureDetail(withActual), { actual: "v" });
  const compound = __bynkExpectCompound("l", 0, 1, "expect a && b", () =>
    __bynkRFirstFalse([{ report: () => __bynkRCompare("a == 1", "==", false, () => "2", () => "1", [["a", () => "2"]]) }]),
  );
  const d = __bynkFailureDetail(compound);
  assert.deepEqual(d.failed, ["a == 1"]);
  assert.deepEqual(d.operands, [{ expr: "a", value: "2" }]);
  assert.equal("actual" in d, false);
});
