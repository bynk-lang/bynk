// #5600: a stored map key's canonical encoding is read back by the key's declared type.
import { test } from "node:test";
import assert from "node:assert/strict";
import { __bynkDecimalParse } from "../src/decimal.ts";
import { __bynkEq } from "../src/equality.ts";
import { __bynkKeyEncode } from "../src/keys.ts";
import { None, Some } from "../src/result.ts";
import { storeKeyWire, type StoreKeyShape, type StoreKeyTypes } from "../src/storekey.ts";

const dec = (s: string) => {
  const d = __bynkDecimalParse(s);
  assert.equal(d.tag, "Some");
  return (d as { value: unknown }).value;
};

function back(key: unknown, shape: StoreKeyShape, types: StoreKeyTypes = {}): void {
  let read: unknown;
  storeKeyWire(__bynkKeyEncode(key), shape, types, (k) => ((read = k), null));
  assert.ok(__bynkEq(read, key), `${String(read)} is the key that was stored`);
}

test("a key of every kind reads back equal to the one stored", () => {
  back(true, "v");
  back(1790000000000, "v");
  back(dec("1.20"), "d");
  back(dec("-3"), "d");
  back(new Uint8Array([0, 255]), "b");
  back([dec("1"), dec("2.5")], { l: "d" });
  back(None, { t: { Some: { value: "b" } } });
  back(Some(new Uint8Array([1])), { t: { Some: { value: "b" } } });
  back({ tag: "Paid", amount: dec("9.99"), by: "d:1" }, { n: "S" }, { S: { t: { Paid: { amount: "d", by: "v" }, Free: {} } } });
  // A recursive type refers to itself, and a string that looks like an encoding stays a string.
  const Tree: StoreKeyShape = { f: { price: "d", name: "v", kids: { l: { n: "Tree" } } } };
  back({ price: dec("1"), name: "d:2", kids: [{ price: dec("2"), name: "ff", kids: [] }] }, { n: "Tree" }, { Tree });
});

test("a key that is not of its declared type faults without naming it", () => {
  for (const [enc, shape] of [["not json secret", "v"], ['"secret"', "d"], ['"d:secret"', "d"], ['"secret"', "b"], ["null", { l: "v" }]] as const) {
    assert.throws(
      () => storeKeyWire(enc, shape, {}, () => null),
      (e: Error) => e.message === "a stored `Map` key could not be read as its declared type",
    );
  }
});
