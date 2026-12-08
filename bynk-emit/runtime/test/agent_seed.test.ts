import { test } from "node:test";
import assert from "node:assert/strict";
import { __bynkSeedAgent, __bynkSeedAgentIn, __bynkSeedRecord } from "../src/testing/agent_seed.ts";

// A `DurableObjectState` double: only `storage.put` matters to a seed.
function instance() {
  const puts: Array<[string, unknown]> = [];
  return {
    puts,
    value: { state: { storage: { put: async (k: string, v: unknown) => void puts.push([k, v]) } } },
  };
}

test("a seed writes the JSON object under the `state` key", async () => {
  const { puts, value } = instance();
  await __bynkSeedAgent(value, '{"__v":2,"owner":"ann"}');
  assert.deepEqual(puts, [["state", { __v: 2, owner: "ann" }]]);
});

test("a record that is not valid JSON fails, naming the problem", async () => {
  const { puts, value } = instance();
  await assert.rejects(__bynkSeedAgent(value, "{nope"), /not valid JSON/);
  assert.deepEqual(puts, []);
});

test("a record that is not an object fails", async () => {
  const { value } = instance();
  for (const bad of ["[]", "7", '"x"', "null"]) {
    await assert.rejects(__bynkSeedAgent(value, bad), /JSON object/);
  }
});

test("an instance with no in-process state is refused", async () => {
  await assert.rejects(__bynkSeedAgent({}, "{}"), /held in process/);
  await assert.rejects(__bynkSeedAgent(null, "{}"), /held in process/);
});

test("a namespace seed writes the record under the serialised key", async () => {
  const seeded: Array<[string, unknown]> = [];
  const namespace = { __bynkSeed: async (name: string, record: object) => void seeded.push([name, record]) };
  await __bynkSeedAgentIn(namespace, "c1", '{"owner":"ann"}');
  assert.deepEqual(seeded, [["c1", { owner: "ann" }]]);
});

test("a namespace that is not in process cannot be seeded", async () => {
  await assert.rejects(() => __bynkSeedAgentIn({}, "c1", "{}"), /in process/);
});

test("a jurisdiction-pinned agent is seeded under the id its restricted view mints", async () => {
  const seeded: Array<[string, unknown]> = [];
  const namespace = {
    __bynkSeed: async (name: string, record: object) => void seeded.push([name, record]),
    jurisdiction: (j: string) => ({ idFromName: (n: string) => `${j}/${n}` }),
  };
  await __bynkSeedAgentIn(namespace, "c1", '{"owner":"ann"}', "eu");
  assert.deepEqual(seeded, [["eu/c1", { owner: "ann" }]]);
});

test("a typed record stamps the version and writes a Map as the object of its entries", () => {
  const json = __bynkSeedRecord(2, { owner: "ann", n: 3, qty: new Map([["a", 1], ["b", 2]]) });
  assert.deepEqual(JSON.parse(json), { __v: 2, owner: "ann", n: 3, qty: { a: 1, b: 2 } });
});

test("a typed record refuses a non-finite number, which JSON would write as null", () => {
  assert.throws(() => __bynkSeedRecord(1, { ratio: Number.NaN }), /non-finite/);
  assert.throws(() => __bynkSeedRecord(1, { ratio: Number.POSITIVE_INFINITY }), /non-finite/);
});
