// #5228: the test runtime's `__bynkShow` prints a `Result` and a sum as Bynk writes them, the format
// a contract failure's message uses (`bynk-emit/src/emitter/emit/contract_show.rs`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { __bynkShow, __bynkShowTyped } from "../src/testing/expectation.ts";

test("a Result prints as Ok(x) and Err(x)", () => {
  assert.equal(__bynkShow({ tag: "Ok", value: 3n }), "Ok(3)");
  assert.equal(__bynkShow({ tag: "Err", error: "no" }), 'Err("no")');
  assert.equal(__bynkShow({ tag: "Some", value: { tag: "Ok", value: 1n } }), "Some(Ok(1))");
});

test("a variant without a payload prints as its bare name", () => {
  assert.equal(__bynkShow({ tag: "Declined" }), "Declined");
  assert.equal(__bynkShow({ tag: "None" }), "None");
  assert.equal(__bynkShow({ tag: "Err", error: { tag: "Declined" } }), "Err(Declined)");
});

test("a variant with a payload prints in Bynk syntax with named fields", () => {
  assert.equal(__bynkShow({ tag: "Circle", radius: 5n }), "Circle(radius: 5)");
  assert.equal(__bynkShow({ tag: "Rect", w: 2n, h: "x" }), 'Rect(w: 2, h: "x")');
});

test("Ok, Some and Err need exactly their one payload key, else they are a variant", () => {
  // `Ok` with no `value`, and an `Ok` with an extra key, are not the Result wrapper.
  assert.equal(__bynkShow({ tag: "Ok", other: 1n }), "Ok(other: 1)");
  assert.equal(__bynkShow({ tag: "Some", value: 1n, extra: 2n }), "Some(value: 1, extra: 2)");
  assert.equal(__bynkShow({ tag: "Err", value: 1n }), "Err(value: 1)");
});

test("a payload field named tag prints under its Bynk name, not its in-memory $tag", () => {
  assert.equal(__bynkShow({ tag: "Labelled", $tag: "x" }), 'Labelled(tag: "x")');
  assert.equal(__bynkShowTyped({ tag: "Timed", $tag: 5 }, ["s", { Timed: { $tag: "I" } }]), "Timed(tag: Instant.fromEpochMillis(5))");
});

test("a variant named like an Object property is a plain variant", () => {
  assert.equal(__bynkShow({ tag: "constructor", n: 1n }), "constructor(n: 1)");
  assert.equal(__bynkShow({ tag: "toString" }), "toString");
});

test("a record prints as Bynk writes it (#5438), and a list of variants prints each", () => {
  assert.equal(__bynkShow({ a: 1n, b: "x" }), '{ a: 1, b: "x" }');
  assert.equal(__bynkShow({ outer: { a: 1n } }), "{ outer: { a: 1 } }");
  assert.equal(__bynkShow({}), "{}");
  assert.equal(
    __bynkShow({ field: "Sku", rule: { tag: "Matches", pattern: "[A-Z]" } }),
    '{ field: "Sku", rule: Matches(pattern: "[A-Z]") }',
  );
  assert.equal(__bynkShowTyped({ order: "o1", ttl: 3000 }, ["r", { ttl: "D" }]), '{ order: "o1", ttl: 3.seconds }');
  assert.equal(__bynkShow([{ tag: "Ok", value: 1n }, { tag: "Declined" }]), "[Ok(1),Declined]");
});

test("a typed print keeps the variant format around a Duration or Instant", () => {
  assert.equal(__bynkShowTyped({ tag: "Ok", value: 3000 }, ["res", "D", null]), "Ok(3.seconds)");
  assert.equal(
    __bynkShowTyped({ tag: "Timed", at: 5, label: "x" }, ["s", { Timed: { at: "I" } }]),
    'Timed(at: Instant.fromEpochMillis(5), label: "x")',
  );
  assert.equal(__bynkShowTyped({ tag: "Declined" }, ["s", {}]), "Declined");
});

// #5228: a `Decimal` prints as its literal and a `Bytes` as the constructor call that builds it, the
// format the contract failure's message uses (`contract_show.rs`). Pinned here; the printer has
// always written them this way.
const dec = (coefficient: bigint, scale: number) => ({ coefficient, scale });

test("a Decimal prints as its literal, the scale as written", () => {
  assert.equal(__bynkShow(dec(120n, 2)), "1.20d");
  assert.equal(__bynkShow(dec(-5n, 3)), "-0.005d");
  assert.equal(__bynkShow(dec(5n, 0)), "5d");
  assert.equal(__bynkShow(dec(0n, 2)), "0.00d");
});

test("a Bytes prints as the constructor call that builds it", () => {
  assert.equal(__bynkShow(new Uint8Array([0, 255, 7])), 'Bytes.fromHex("00ff07")');
  assert.equal(__bynkShow(new Uint8Array([])), 'Bytes.fromHex("")');
});

test("a Decimal and a Bytes print the same nested in a variant, a record, a list and a map", () => {
  assert.equal(__bynkShow({ tag: "Ok", value: dec(120n, 2) }), "Ok(1.20d)");
  assert.equal(__bynkShow({ tag: "Some", value: new Uint8Array([1]) }), 'Some(Bytes.fromHex("01"))');
  assert.equal(__bynkShow({ a: dec(1n, 1), b: new Uint8Array([9]) }), '{ a: 0.1d, b: Bytes.fromHex("09") }');
  assert.equal(__bynkShow([dec(1n, 1)]), "[0.1d]");
  assert.equal(
    __bynkShow(new Map([[dec(1n, 1), new Uint8Array([2])]])),
    'Map.of([{ key: 0.1d, value: Bytes.fromHex("02") }])',
  );
  assert.equal(__bynkShowTyped({ tag: "Ok", value: dec(120n, 2) }, ["res", null, null]), "Ok(1.20d)");
});
