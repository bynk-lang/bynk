// #3806: the generator helpers behind a refined collection's property draws.
import { test } from "node:test";
import assert from "node:assert/strict";
import { __bynkRng, __bynkWithinCount } from "../src/testing/property.ts";

test("listBetween stays inside its bound and reaches both ends", () => {
  const sizes = new Set<number>();
  for (let seed = 0; seed < 400; seed++) {
    const rng = __bynkRng(seed);
    const xs = rng.listBetween(2, 5, () => 1);
    assert.ok(xs.length >= 2 && xs.length <= 5, `size ${xs.length}`);
    sizes.add(xs.length);
  }
  assert.ok(sizes.has(2) && sizes.has(5), `the extremes are drawn: ${[...sizes]}`);
});

test("listBetween meets a lower bound the default cap would not reach", () => {
  for (let seed = 0; seed < 50; seed++) {
    const xs = __bynkRng(seed).listBetween(12, 12, () => 0);
    assert.equal(xs.length, 12);
  }
});

test("bounded draws again until a set is inside its bound, then refuses", () => {
  const rng = __bynkRng(7);
  // Draws that collapse to one element under `min = 2` are redrawn until two distinct arrive.
  const set = rng.bounded(2, 4, () => new Set(rng.listBetween(2, 4, () => Math.floor(rng.next() * 6))));
  assert.ok(set.size >= 2 && set.size <= 4);
  assert.throws(
    () => rng.bounded(2, 4, () => new Set([1])),
    /could not draw a collection of between 2 and 4 distinct elements/,
  );
});

test("__bynkWithinCount keeps only the candidates inside the bound", () => {
  const cands = [[], [1], [1, 2], [1, 2, 3], new Set([1, 2])];
  assert.deepEqual(__bynkWithinCount(cands, 1, 2), [[1], [1, 2], new Set([1, 2])]);
});
