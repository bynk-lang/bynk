import { test } from "node:test";
import assert from "node:assert/strict";
import { __bynkSeedAgent } from "../src/testing/agent_seed.ts";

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
