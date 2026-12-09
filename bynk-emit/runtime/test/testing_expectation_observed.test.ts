// #5255: what a failed observation (`expect Pay.authorise called once with amount == 7500`) says
// about the calls the harness recorded: how many, and each one's arguments, as the other failure
// reports print a value. A parameter the record does not keep (a `Secret`, an `Authorization`) is
// not among the `params` the emitter passes, so it cannot be printed.
import { test } from "node:test";
import assert from "node:assert/strict";
import { __bynkExpectCompound, __bynkRObserved, __bynkShow } from "../src/testing/expectation.ts";

const show = (v: unknown) => __bynkShow(v);
const pay = (calls: Array<[unknown[], number]>) => ({
  op: "Pay.authorise",
  calls: calls.map(([args, order]) => ({ args, order })),
  params: [
    { name: "order", index: 0, show },
    { name: "amount", index: 1, show },
  ],
});

test("one call is listed with its arguments, named as the call record names them", () => {
  const r = __bynkRObserved([pay([[["o1", 2500n], 0]])], false);
  assert.deepEqual(r.lines, ["recorded: 1 call", '  { order: "o1", amount: 2500 }']);
  assert.equal(r.actual, '[{ order: "o1", amount: 2500 }]');
});

test("no calls says so, and an empty list is the whole value", () => {
  const r = __bynkRObserved([pay([])], false);
  assert.deepEqual(r.lines, ["recorded: no calls"]);
  assert.equal(r.actual, "[]");
});

test("several calls are counted and listed in the order they were made", () => {
  const r = __bynkRObserved([pay([[["o1", 1n], 0], [["o2", 2n], 3]])], false);
  assert.deepEqual(r.lines, ["recorded: 2 calls", '  { order: "o1", amount: 1 }', '  { order: "o2", amount: 2 }']);
});

test("a long list is cut at twelve calls and says how many were cut; `actual` keeps them all", () => {
  const calls = Array.from({ length: 15 }, (_, i): [unknown[], number] => [[`o${i}`, BigInt(i)], i]);
  const r = __bynkRObserved([pay(calls)], false);
  assert.equal(r.lines[0], "recorded: 15 calls");
  assert.equal(r.lines.length, 1 + 12 + 1);
  assert.equal(r.lines[13], "  … 3 more calls");
  assert.ok(r.actual!.includes('"o14"'), "the whole list is in `actual`");
});

test("only the parameters the emitter passes are printed: a secret at another position is never read", () => {
  const withSecret = {
    op: "Auth.login",
    // position 1 holds a secret the record keeps out: it is not among `params`.
    calls: [{ args: ["ada", { secret: "hunter2" }, "web"], order: 0 }],
    params: [
      { name: "user", index: 0, show },
      { name: "channel", index: 2, show },
    ],
  };
  const r = __bynkRObserved([withSecret], false);
  assert.deepEqual(r.lines, ["recorded: 1 call", '  { user: "ada", channel: "web" }']);
  assert.ok(!JSON.stringify(r).includes("hunter2"));
});

test("a call made at a type argument says which", () => {
  const g = { ...pay([]), calls: [{ args: ["o1", 5n], order: 0, typeKey: "[Int]" }] };
  assert.deepEqual(__bynkRObserved([g], false).lines, ["recorded: 1 call", '  { order: "o1", amount: 5 } at [Int]']);
});

test("`before` lists both operations' calls in the order they were issued", () => {
  const stock = { op: "Stock.release", calls: [{ args: ["a"], order: 1 }], params: [{ name: "sku", index: 0, show }] };
  const r = __bynkRObserved([pay([[["o1", 1n], 0], [["o2", 2n], 2]]), stock], true);
  assert.deepEqual(r.lines, [
    "recorded, in the order issued:",
    '  Pay.authorise { order: "o1", amount: 1 }',
    '  Stock.release { sku: "a" }',
    '  Pay.authorise { order: "o2", amount: 2 }',
  ]);
});

test("`before` names an operation that was never called", () => {
  const stock = { op: "Stock.release", calls: [], params: [{ name: "sku", index: 0, show }] };
  const r = __bynkRObserved([pay([[["o1", 1n], 0]]), stock], true);
  assert.deepEqual(r.lines, [
    "recorded, in the order issued:",
    '  Pay.authorise { order: "o1", amount: 1 }',
    "  (no calls to Stock.release)",
  ]);
  assert.deepEqual(
    __bynkRObserved([pay([]), stock], true).lines,
    ["recorded: no calls to Pay.authorise or Stock.release"],
  );
});

test("the failure carries the report in its message and the whole list as `actual`; it has no failed leaves", () => {
  const e = __bynkExpectCompound("t.bynk:3:5", 0, 1, "expect Pay.authorise called once", () =>
    __bynkRObserved([pay([[["o1", 2500n], 0]])], false),
  );
  assert.match(e.message, /^expect Pay\.authorise called once\n  recorded: 1 call\n    \{ order: "o1", amount: 2500 \}\n  at t\.bynk:3:5$/);
  assert.equal(e.actual, '[{ order: "o1", amount: 2500 }]');
  assert.equal(e.failed, undefined);
});

test("a call whose printing throws leaves the plain failure", () => {
  const bad = { op: "X.y", calls: [{ args: [1], order: 0 }], params: [{ name: "n", index: 0, show: () => { throw new Error("no"); } }] };
  const e = __bynkExpectCompound("t.bynk:1:1", 0, 1, "expect X.y called", () => __bynkRObserved([bad], false));
  assert.equal(e.message, "expect X.y called\n  at t.bynk:1:1");
});

test("a long argument is cut in the message, as another failure report cuts a value, and whole in `actual`", () => {
  const long = "x".repeat(5000);
  const r = __bynkRObserved([pay([[[long, 1n], 0]])], false);
  const line = r.lines[1];
  assert.ok(line.length < 2300, `the message line is cut (${line.length})`);
  assert.match(line, /… \(\d+ more characters; `--format json` has the whole value\)/);
  assert.ok(r.actual!.includes("x".repeat(5000)), "`actual` keeps the whole argument");
});

test("a long argument in `before` is cut the same way", () => {
  const stock = { op: "Stock.release", calls: [{ args: ["y".repeat(5000)], order: 1 }], params: [{ name: "sku", index: 0, show }] };
  const r = __bynkRObserved([pay([]), stock], true);
  assert.ok(r.lines[1].length < 2300);
  assert.match(r.lines[1], /more characters/);
  assert.ok(r.actual!.includes("y".repeat(5000)));
});
