// #5157: `seed <instance> raw <json>` writes the stored record of one agent instance, before the case
// first touches it. It writes only the record: the instance's first call loads it through its own
// `loadState`, so the `__v` check, any `migrate` step, the zero-merge and the validation all run as
// they do in production. A test-only module: a deployable bundle never carries it.
export async function __bynkSeedAgent(instance: unknown, json: string): Promise<void> {
  const state = (instance as { state?: { storage?: { put(key: string, value: unknown): Promise<void> } } } | null)?.state;
  if (state === undefined || state.storage === undefined) {
    throw new globalThis.Error("`seed` writes into an agent instance held in process, and this agent is not one");
  }
  let record: unknown;
  try {
    record = globalThis.JSON.parse(json);
  } catch (e) {
    throw new globalThis.Error(`\`seed … raw\` takes a JSON object, but the record is not valid JSON: ${(e as globalThis.Error).message}`);
  }
  if (record === null || typeof record !== "object" || globalThis.Array.isArray(record)) {
    throw new globalThis.Error("`seed … raw` takes a JSON object as the stored record");
  }
  await state.storage.put("state", record);
}
