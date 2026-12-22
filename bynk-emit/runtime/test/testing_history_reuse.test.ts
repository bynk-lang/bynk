// #5262: a history property's generated calls refer to each other (a value drawn for a parameter is
// reused for a later parameter of the same type), a reused value shrinks with every step that shares
// it, and a passing property says which handlers its steps never reached.
import { test } from "node:test";
import assert from "node:assert/strict";
import { ExpectationError } from "../src/testing/expectation.ts";
import { __bynkRng, __bynkSeed, __bynkShrinkInt } from "../src/testing/property.ts";
import { __bynkIntAdd } from "../src/int.ts";
import { __bynkGenHistory, __bynkRunHistory, __bynkShrinkHistory } from "../src/testing/history.ts";

const word = (key: string | undefined) => ({
  ...(key === undefined ? {} : { key }),
  boundaries: [],
  gen: (rng: any) => "w" + rng.intWide(0n, 1000000n),
  shrink: (v: string) => (v.length > 2 ? [v.slice(0, 2), v.slice(0, v.length - 1)] : []),
  show: (v: string) => JSON.stringify(v),
});
const count = {
  key: "Int",
  boundaries: [],
  gen: (rng: any) => rng.intWide(1n, 100n),
  shrink: (v: any) => __bynkShrinkInt(v, 1n),
  show: (v: any) => String(v),
};
const spec = (over: any = {}) => ({
  seed: 11,
  cases: 60,
  maxLen: 16,
  name: "p",
  location: "t.bynk",
  file: "t.bynk",
  handlers: [
    { tag: "Reserve", gens: [word("OrderId"), count] },
    { tag: "Release", gens: [word("OrderId")] },
  ],
  drive: async (seq: any[]) => seq.map((s) => ({ call: s, accepted: true, old: { n: 0 }, new: { n: 0 } })),
  body: async () => {},
  ...over,
});
const draws = (s: any, cases = 200) => {
  const rng = __bynkRng(5);
  return Array.from({ length: cases }, () => __bynkGenHistory(rng, s));
};
const orders = (seq: any[]) => seq.map((st) => st.args[0]);

test("a later call often names an order an earlier call introduced", () => {
  // Drawn independently, two of a million words coincide almost never; reused, they often do.
  const repeats = draws(spec()).filter((seq) => new Set(orders(seq)).size < seq.length).length;
  assert.ok(repeats > 100, `${repeats} of 200 sequences repeat an order`);
});

test("a parameter with no key is never reused", () => {
  const unkeyed = spec({ handlers: [{ tag: "Reserve", gens: [word(undefined), count] }, { tag: "Release", gens: [word(undefined)] }] });
  const repeats = draws(unkeyed).filter((seq) => new Set(orders(seq)).size < seq.length).length;
  assert.ok(repeats < 25, `${repeats} of 200 sequences repeat an order`);
});

test("a value is only reused for a parameter of the same type", () => {
  const tagged = (key: string, prefix: string) => ({ ...word(key), gen: (rng: any) => prefix + rng.intWide(0n, 1000000n) });
  const other = spec({ handlers: [{ tag: "Reserve", gens: [tagged("OrderId", "o"), tagged("Sku", "s")] }] });
  for (const seq of draws(other)) {
    for (const st of seq) {
      assert.ok(st.args[0].startsWith("o"), `an order id slot held ${st.args[0]}`);
      assert.ok(st.args[1].startsWith("s"), `a sku slot held ${st.args[1]}`);
    }
  }
});

test("the same seed draws the same sequences", () => {
  assert.deepEqual(draws(spec()), draws(spec()));
});

const reservedThenReleased = (extra: any = {}) => spec({
  drive: async (seq: any[]) => seq,
  body: async (run: any[]) => {
    const reserved = new Set<string>();
    for (const st of run) {
      if (st.h === 0) reserved.add(st.args[0]);
      else if (reserved.has(st.args[0])) throw new ExpectationError("t.bynk:1:1", 0, 1, "released a reserved order");
    }
  },
  ...extra,
});

test("a reused value shrinks everywhere it was reused, so the link survives shrinking", async () => {
  // Shrinking one of the two names alone would break the match and be rejected; shrunk together they
  // reach the shortest name, and the reserve's quantity then shrinks without undoing that.
  const shrunk = await __bynkShrinkHistory(reservedThenReleased(), [
    { h: 0, args: ["wabcdef", 50n], reused: [false, false] },
    { h: 1, args: ["wabcdef"], reused: [true] },
  ]);
  assert.equal(shrunk.length, 2);
  assert.equal(shrunk[0].args[0], "wa");
  assert.equal(shrunk[1].args[0], "wa");
  assert.equal(shrunk[0].args[1], 1n);
});

test("an argument shrunk after another keeps the other's shrink (the step is re-read)", async () => {
  // Always fails, so every candidate is accepted: the first argument shrinks, and the second's trial
  // must be built on the shrunk step, not on the step as the loop found it.
  const driven: any[][] = [];
  const s = spec({ drive: async (seq: any[]) => { driven.push(seq[0].args); return seq; }, body: async (run: any[]) => { if (run.length > 0) throw new ExpectationError("t.bynk:1:1", 0, 1, "always"); } });
  const shrunk = await __bynkShrinkHistory(s, [{ h: 0, args: ["wabcdef", 50n], reused: [false, false] }]);
  assert.deepEqual(shrunk[0].args, ["wa", 1n]);
  // Once "wa" was accepted, no later trial goes back to the longer name.
  const accepted = driven.findIndex((a) => a[0] === "wa");
  assert.ok(accepted >= 0);
  assert.deepEqual(driven.slice(accepted).filter((a) => a[0] !== "wa"), []);
});

test("two draws that are equal by chance are not linked", async () => {
  // No `reused` flag: the second name is its own draw. The first trial that shrinks the first name
  // leaves the second alone; a linked trial would have changed both at once.
  const seen: any[][] = [];
  const s = reservedThenReleased({ drive: async (seq: any[]) => { seen.push(seq.map((st: any) => st.args[0])); return seq; } });
  await __bynkShrinkHistory(s, [
    { h: 0, args: ["wabcdef", 50n], reused: [false, false] },
    { h: 1, args: ["wabcdef"], reused: [false] },
  ]);
  const first = seen.find((names) => names[0] !== "wabcdef");
  assert.deepEqual(first?.[1], "wabcdef");
});

test("a passing run reports, per handler, the steps it generated and how many changed the state", async () => {
  const r = await __bynkRunHistory(spec({
    drive: async (seq: any[]) => seq.map((st) => ({ call: st, accepted: true, old: { n: 0 }, new: { n: st.h === 0 ? 1 : 0 } })),
  }));
  assert.equal(r.pass, true);
  const [reserve, release] = r.reached!;
  assert.equal(reserve.handler, "Reserve");
  assert.ok(reserve.steps > 0 && reserve.changed === reserve.steps);
  assert.ok(release.steps > 0 && release.changed === 0);
});

test("a handler none of whose steps changed the state is named under the passing property", async () => {
  const r = await __bynkRunHistory(spec({
    drive: async (seq: any[]) => seq.map((st) => ({ call: st, accepted: true, old: { n: 0 }, new: { n: st.h === 0 ? 1 : 0 } })),
  }));
  assert.equal(r.note, `passed after 60 runs; no generated \`Release\` step changed the agent's state (seed 0x${__bynkSeed.toString(16)})`);
});

test("a handler that cannot write state is not named", async () => {
  const handlers = [{ tag: "Reserve", gens: [word("OrderId"), count] }, { tag: "Peek", readOnly: true, gens: [] }];
  const r = await __bynkRunHistory(spec({
    handlers,
    drive: async (seq: any[]) => seq.map((st) => ({ call: st, accepted: true, old: { n: 0 }, new: { n: st.h === 0 ? 1 : 0 } })),
  }));
  assert.equal(r.note, undefined);
});

test("two idle handlers are named together, and a stored layout version is not a change", async () => {
  const r = await __bynkRunHistory(spec({
    drive: async (seq: any[]) => seq.map((st) => ({ call: st, accepted: true, old: { n: 0 }, new: { n: 0, __v: 1 } })),
  }));
  assert.equal(r.note, `passed after 60 runs; no generated \`Reserve\` or \`Release\` step changed the agent's state (seed 0x${__bynkSeed.toString(16)})`);
});

test("a failing history property has no note (the failure is the news)", async () => {
  const r = await __bynkRunHistory(spec({
    body: async () => { throw new ExpectationError("t.bynk:1:1", 0, 1, "always fails"); },
  }));
  assert.equal(r.pass, false);
  assert.equal((r as any).note, undefined);
});

const overflows = () => __bynkIntAdd(Number.MAX_SAFE_INTEGER, 1);

test("a sequence that overflows `Int` is set aside, and the run still counts its cases (#5572)", async () => {
  let runs = 0;
  let bodies = 0;
  const base = spec();
  const r = await __bynkRunHistory({
    ...base,
    drive: async (seq: any[]) => { if (runs++ === 0) overflows(); return base.drive(seq); },
    body: async () => { bodies++; },
  });
  assert.equal(r.pass, true);
  assert.equal(bodies, 60);
  assert.match(r.note!, /1 sequence overflowed `Int` and was set aside, the first with /);
});

test("an agent that always overflows fails rather than running for ever (#5572)", async () => {
  const r = await __bynkRunHistory(spec({ drive: async () => { overflows(); return []; } }));
  assert.equal(r.pass, false);
  assert.match(r.error!.message, /Int overflow/);
});
