// #5157: `seed <instance> raw <json>` writes the stored record of one agent instance, before the case
// first touches it. It writes only the record: the instance's first call loads it through its own
// `loadState`, so the `__v` check, any `migrate` step, the zero-merge and the validation all run as
// they do in production. A test-only module: a deployable bundle never carries it.
import { serialiseAgentKey } from "../agent.ts";

// A typed `seed … at N { … }`: the record a build at version `N` wrote, as JSON text. Each field is the JSON
// value its stored type holds, already in stored shape (the compiler lowers a record to an object, an
// `Option` to `{ kind: … }`, a `Cell`'s map to its `[key, value]` entries and a `store Map` to an object
// keyed by the key text, with no `__layout` marker, so the instance's first load upgrades it).
export function __bynkSeedRecord(version: number, fields: Record<string, unknown>): string {
  const record: Record<string, unknown> = { __v: version };
  for (const [name, value] of globalThis.Object.entries(fields)) {
    assertWritable(value, name);
    record[name] = value;
  }
  return globalThis.JSON.stringify(record);
}

// JSON writes a non-finite number as `null`, which would store a value no build wrote; a number nested
// anywhere in the field is held to the same rule as a top-level one.
function assertWritable(value: unknown, path: string): void {
  if (typeof value === "number") {
    if (!globalThis.Number.isFinite(value)) {
      throw new globalThis.Error(`\`seed … at\` cannot write the non-finite number ${value} in the field \`${path}\``);
    }
  } else if (globalThis.Array.isArray(value)) {
    value.forEach((item, i) => assertWritable(item, `${path}[${i}]`));
  } else if (value !== null && typeof value === "object") {
    for (const [key, item] of globalThis.Object.entries(value)) {
      assertWritable(item, `${path}.${key}`);
    }
  }
}

function parseRecord(json: string): object {
  let record: unknown;
  try {
    record = globalThis.JSON.parse(json);
  } catch (e) {
    throw new globalThis.Error(`\`seed … raw\` takes a JSON object, but the record is not valid JSON: ${(e as globalThis.Error).message}`);
  }
  if (record === null || typeof record !== "object" || globalThis.Array.isArray(record)) {
    throw new globalThis.Error("`seed … raw` takes a JSON object as the stored record");
  }
  return record;
}

// A `system` case's `seed <participant>.<Agent>(key) raw …`: the instance lives in the participant's own
// in-process Durable Object namespace (`namespace`, the participant `env`'s binding for the agent).
export async function __bynkSeedAgentIn(namespace: unknown, key: unknown, json: string, jurisdiction?: string): Promise<void> {
  const seed = (namespace as { __bynkSeed?: (name: string, record: object) => Promise<void> } | null)?.__bynkSeed;
  if (seed === undefined) {
    throw new globalThis.Error("`seed` writes into an agent of a participant the harness stands up in process, and this namespace is not one");
  }
  // #3819: a jurisdiction-pinned agent lives under the id its restricted view mints, as the generated
  // Worker reaches it, so the record is written there and not under the unrestricted id.
  const ns = namespace as { jurisdiction?(j: string): { idFromName(n: string): unknown } };
  const name = serialiseAgentKey(key);
  const id = jurisdiction === undefined || ns.jurisdiction === undefined ? name : String(ns.jurisdiction(jurisdiction).idFromName(name));
  await seed(id, parseRecord(json));
}

export async function __bynkSeedAgent(instance: unknown, json: string): Promise<void> {
  const state = (instance as { state?: { storage?: { put(key: string, value: unknown): Promise<void> } } } | null)?.state;
  if (state === undefined || state.storage === undefined) {
    throw new globalThis.Error("`seed` writes into an agent instance held in process, and this agent is not one");
  }
  const record = parseRecord(json);
  await state.storage.put("state", record);
}
