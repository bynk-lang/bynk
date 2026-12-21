// #5225 and #5226: what a generative property reports about the cases it ran, and how far a
// failing tuple shrinks.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  ExpectationError,
  __bynkExpectCompound,
  __bynkRAllFalse,
  __bynkRCompare,
  __bynkShow,
} from "../src/testing/expectation.ts";
import { __bynkRng, __bynkRunProperty, __bynkShrinkInt, __bynkShrinkWithin } from "../src/testing/property.ts";
import { __bynkIntAdd } from "../src/int.ts";

const int = (name: string, lo: bigint, hi: bigint) => ({
  name,
  boundaries: [lo, hi],
  gen: (rng: any) => rng.intWide(lo, hi),
  shrink: (v: any) => __bynkShrinkInt(v, lo),
  show: (v: any) => String(v),
});
const fail = (detail: string) => new ExpectationError("t.bynk:1:1", 0, 1, detail);
const run = (spec: any) =>
  __bynkRunProperty({ seed: 7, cases: 100, name: "p", location: "t.bynk", file: "t.bynk", ...spec });

test("a property whose `where` rejects every draw fails, naming it (#5225)", async () => {
  const r = await run({
    gens: [int("a", 1n, 1000n)],
    where: (v: any[]) => v[0] > 5000n,
    body: async () => { throw fail("expect a < 0"); },
  });
  assert.equal(r.pass, false);
  assert.equal(r.kind, "property");
  assert.match(r.error!.message, /property "p"/);
  assert.match(r.error!.message, /no draw satisfied the `where` in [\d,]+ attempts/);
  assert.equal(r.ran, 0);
  assert.equal(r.cases, 100);
});

test("a rare `where` that still lets some cases run passes, and says how many (#5225)", async () => {
  // About one draw in forty is kept: some cases run, fewer than asked for.
  const r = await run({
    gens: [int("a", 1n, 1000n)],
    where: (v: any[]) => v[0] % 40n === 0n,
    body: async () => {},
  });
  assert.equal(r.pass, true);
  assert.ok(r.ran! > 0 && r.ran! < 100, `ran ${r.ran}`);
  assert.equal(r.cases, 100);
  assert.match(r.note!, new RegExp(`^passed after ${r.ran} of 100 cases; the \`where\` rejected [\\d,]+ draws$`));
});

test("a full run carries its counts and no note (#5225)", async () => {
  const r = await run({ gens: [int("a", 1n, 1000n)], where: null, body: async () => {} });
  assert.deepEqual([r.pass, r.cases, r.ran, r.note], [true, 100, 100, undefined]);
});

test("a failure reports the cases it ran (#5225)", async () => {
  const r = await run({
    gens: [int("a", 1n, 1000n)],
    where: null,
    body: async (v: any[]) => { if (v[0] >= 17n) throw fail("expect a < 17"); },
  });
  assert.equal(r.pass, false);
  assert.ok(r.ran! >= 1 && r.cases === 100);
});

test("two bindings shrink to a local minimum, or say the budget ran out (#5226)", async () => {
  const gens = [int("q", 1n, 1000n), int("c", 1n, 10000000n)];
  const body = async (v: any[]) => { if (v[0] * v[1] > 10000000n) throw fail("expect q * c <= 10000000"); };
  const r = await run({ gens, where: null, body });
  assert.equal(r.pass, false);
  const m = /q = (\d+), c = (\d+)/.exec(r.counterexample!)!;
  const q = BigInt(m[1]), c = BigInt(m[2]);
  assert.ok(q * c > 10000000n, "the counterexample still fails");
  const atBudget = /shrinking stopped at its budget/.test(r.error!.message);
  // A local minimum: no single step down in either binding still fails.
  const minimal = (q - 1n < 1n || (q - 1n) * c <= 10000000n) && (c - 1n < 1n || q * (c - 1n) <= 10000000n);
  assert.ok(minimal || atBudget, `q = ${q}, c = ${c} is neither a local minimum nor flagged: ${r.error!.message}`);
  // The issue's own run stopped at q = 18, not 17, and said nothing.
  assert.ok(q <= 17n || atBudget, `q = ${q}`);
});

test("a negative counterexample shrinks to the local minimum too (#5226)", async () => {
  // A plain `Int` has floor 0 and a range of both signs; this one fails for every x <= -1000.
  const gen = {
    name: "x",
    boundaries: [-9007199254740991n, 9007199254740991n],
    gen: (rng: any) => rng.intWide(-9007199254740991n, 9007199254740991n),
    shrink: (v: any) => __bynkShrinkInt(v, 0n),
    show: (v: any) => String(v),
  };
  const r = await run({
    gens: [gen],
    where: null,
    body: async (v: any[]) => { if (v[0] <= -1000n) throw fail("expect x > -1000"); },
  });
  assert.equal(r.pass, false);
  assert.equal(r.counterexample, "x = -1000");
});

test("a run that stops at its budget says so, even when the last pass found nothing (#5226)", async () => {
  const gens = [int("q", 1n, 1000n), int("c", 1n, 10000000n)];
  const body = async (v: any[]) => { if (v[0] * v[1] > 10000000n) throw fail("expect q * c <= 10000000"); };
  // A budget of 3 body runs cannot get there.
  const tight = await __bynkShrinkWithin(gens, null, body, [1000n, 10000000n], 3);
  assert.equal(tight.exhausted, true);
  // A generous one reaches a local minimum and does not claim otherwise.
  const roomy = await __bynkShrinkWithin(gens, null, body, [1000n, 10000000n], 400);
  assert.equal(roomy.exhausted, false);
});

test("a plain Int is drawn across the magnitudes between 1,000 and 10^9 (#5227)", () => {
  let mid = 0, total = 0;
  const decades = new Set<number>();
  for (let seed = 1; seed <= 200; seed++) {
    const rng = __bynkRng(seed);
    for (let i = 0; i < 50; i++) {
      const v = rng.intWide(-9007199254740991n, 9007199254740991n);
      const m = v < 0n ? -v : v;
      total++;
      if (m > 1000n && m <= 100000n) mid++;
      decades.add(String(m).length);
    }
  }
  // Before: about 2 in 100,000 draws fell in (1,000, 100,000].
  assert.ok(mid / total > 0.05, `${mid} of ${total} draws were between 1,000 and 100,000`);
  for (const d of [2, 3, 4, 5, 6, 7, 8, 9, 10]) assert.ok(decades.has(d), `no draw with ${d} digits: ${[...decades].sort()}`);
});

test("a mid-range Int counterexample is found on every default-sized run (#5227)", async () => {
  const gen = {
    name: "n",
    boundaries: [0n, 9007199254740991n, -9007199254740991n, 1n, -1n],
    gen: (rng: any) => rng.intWide(-9007199254740991n, 9007199254740991n),
    shrink: (v: any) => __bynkShrinkInt(v, 0n),
    show: (v: any) => String(v),
  };
  for (let seed = 1; seed <= 6; seed++) {
    const r = await run({
      seed,
      gens: [gen],
      where: null,
      body: async (v: any[]) => { if (v[0] > 1000n && v[0] <= 100000n) throw fail("expect !(n > 1000 && n <= 100000)"); },
    });
    assert.equal(r.pass, false, `seed ${seed} missed the mid-range`);
    assert.equal(r.counterexample, "n = 1001", `seed ${seed}`);
  }
});

// #5217: the report of a failed `||` in the shrunk run reaches the property's failure, and the JSON.
const compoundFail = (n: bigint) =>
  __bynkExpectCompound("t.bynk:1:1", 0, 1, "expect n > 5 || n < 0", () =>
    __bynkRAllFalse([
      () => __bynkRCompare("n > 5", ">", false, () => __bynkShow(n), () => __bynkShow(5n)),
      () => __bynkRCompare("n < 0", "<", false, () => __bynkShow(n), () => __bynkShow(0n)),
    ]),
  );

test("a failed compound expect keeps its report, and `failed` and `operands`, in the property failure (#5217)", async () => {
  const r = await run({
    gens: [int("n", 0n, 1000n)],
    where: null,
    body: async (v: any[]) => { if (!(v[0] > 5n)) throw compoundFail(v[0]); },
  });
  assert.equal(r.pass, false);
  const message = r.error!.message;
  assert.match(message, /shrunk counterexample:\s+n = 0\n/);
  assert.match(message, /\n  expect n > 5 \|\| n < 0\n  none held:\n/);
  assert.match(message, /\n    failed: n > 5\n/);
  assert.match(message, /\n  reproduce: bynk test /);
  assert.deepEqual((r.error as any).failed, ["n > 5", "n < 0"]);
});

test("a plain failure in a property is reported as before: one line (#5217)", async () => {
  const r = await run({
    gens: [int("a", 1n, 1000n)],
    where: null,
    body: async (v: any[]) => { if (v[0] >= 17n) throw fail("expect a < 17\n  expected: a < 17"); },
  });
  assert.doesNotMatch(r.error!.message, /expected: a < 17/);
  assert.equal((r.error as any).failed, undefined);
});

test("a long report in a property failure is cut (#5217)", async () => {
  const many = Array.from({ length: 30 }, (_, i) => () => __bynkRCompare(`x${i} > 0`, ">", false, () => "0", () => "0"));
  const r = await run({
    gens: [int("n", 0n, 10n)],
    where: null,
    body: async () => { throw __bynkExpectCompound("t.bynk:1:1", 0, 1, "expect many", () => __bynkRAllFalse(many)); },
  });
  assert.match(r.error!.message, /more lines/);
  assert.ok(r.error!.message.split("\n").length < 30);
});

test("a contract failure's lines after the first are kept in a property failure (#5217)", async () => {
  const r = await run({
    gens: [int("n", 0n, 10n)],
    where: null,
    body: async () => {
      const e = new Error("contract violated: postcondition `bounded` of after (n=3, result=6)\n  failed: result < 5");
      e.name = "BynkContractError";
      throw e;
    },
  });
  assert.match(r.error!.message, /\n  contract violated: postcondition `bounded` of after \(n=3, result=6\)\n  failed: result < 5\n  reproduce:/);
});

const plusOne = async (v: any[]) => { __bynkIntAdd(Number(v[0]), 1); };
const max = BigInt(Number.MAX_SAFE_INTEGER);

test("a draw that overflows `Int` is set aside, replaced and reported (#5572)", async () => {
  let ran = 0;
  const r = await run({ gens: [int("n", 0n, max)], where: null, body: async (v: any[]) => { await plusOne(v); ran++; } });
  assert.equal(r.pass, true);
  assert.equal(r.ran, 100);
  assert.equal(ran, 100);
  assert.equal(r.note, "passed after 100 cases; 1 draw overflowed `Int` and was set aside, the first with n = 9007199254740991");
});

test("an overflow does not hide a false property (#5572)", async () => {
  const r = await run({
    gens: [int("n", 0n, max)],
    where: null,
    body: async (v: any[]) => { await plusOne(v); if (v[0] > 5n) throw fail("expect n <= 5"); },
  });
  assert.equal(r.pass, false);
  assert.equal(r.counterexample, "n = 6");
});

test("a property whose every draw overflows fails, naming the overflow (#5572)", async () => {
  const r = await run({ gens: [int("n", max, max)], where: null, body: plusOne });
  assert.equal(r.pass, false);
  assert.equal(r.ran, 0);
  assert.match(r.error!.message, /ran no cases: [\d,]+ draws overflowed `Int` and were set aside, the first with n = 9007199254740991/);
  assert.match(r.error!.message, /narrow the inputs with a refinement/);
});

test("a `where` that overflows sets its draw aside too, while drawing and while shrinking (#5572)", async () => {
  const where = (v: any[]) => { __bynkIntAdd(Number(v[0]), 1); return true; };
  const passed = await run({ gens: [int("n", 0n, max)], where, body: async () => {} });
  assert.equal(passed.pass, true);
  assert.equal(passed.ran, 100);
  assert.equal(passed.note, "passed after 100 cases; 1 draw overflowed `Int` and was set aside, the first with n = 9007199254740991");
  const low = (v: any[]) => { if (v[0] < 3n) __bynkIntAdd(Number.MAX_SAFE_INTEGER, 1); return true; };
  const failed = await run({ gens: [int("n", 0n, 9n)], where: low, body: async () => { throw fail("expect false"); } });
  assert.equal(failed.pass, false);
  assert.equal(failed.counterexample, "n = 3");
});

test("a `where` that faults for another reason fails the property (#5572)", async () => {
  const r = await run({ gens: [int("n", 0n, 9n)], where: () => { throw new Error("Int division by zero"); }, body: async () => {} });
  assert.equal(r.pass, false);
  assert.match(r.error!.message, /division by zero/);
});

test("any other fault still fails a property (#5572)", async () => {
  const r = await run({ gens: [int("n", 0n, 9n)], where: null, body: async () => { throw new Error("Int division by zero"); } });
  assert.equal(r.pass, false);
  assert.match(r.error!.message, /division by zero/);
});
