// Records or replays the stored state of a compiled `bynk test` run, for the compatibility corpus
// (`xtask/src/compat.rs`). Loaded with `node --import` ahead of the generated `tests/main.js`.
//
// An agent instance's storage is written and read whole, every key of it, so the frozen record is
// what a deployed Durable Object would hold: the `state` record, and each collection entry, index
// posting and counter under its own key. This file knows how the current runtime hands out
// instances; the frozen records and the Bynk suites do not, so it may follow the runtime.
//
// - BYNK_COMPAT_OUT: the compiled tree (`out-js`).
// - BYNK_COMPAT_MODE: `record` writes the file at exit, `replay` fills each instance from it.
// - BYNK_COMPAT_FILE: the records,
//   `{ "<context>.<Agent>": { "<instance key>": { "<storage key>": value } } }`.

import fs from "node:fs";
import { pathToFileURL } from "node:url";

const { BYNK_COMPAT_OUT: out, BYNK_COMPAT_MODE: mode, BYNK_COMPAT_FILE: file } = process.env;

// Two agents may have an instance of the same key, and a registry does not know which class it
// serves, so each one is labelled where the compiled context creates it.
const REGISTRY = /const __(\w+)Registry = new __StateRegistry\(\);/g;
for (const name of fs.readdirSync(out, { recursive: true })) {
  if (!name.endsWith(".js") || /^(__bynk_runtime|tests)[\\/]/.test(name)) continue;
  const path = `${out}/${name}`;
  const context = name.slice(0, -".js".length).replaceAll(/[\\/]/g, ".");
  const source = fs.readFileSync(path, "utf8");
  const labelled = source.replaceAll(
    REGISTRY,
    (_, agent) => `const __${agent}Registry = Object.assign(new __StateRegistry(), { compat: "${context}.${agent}" });`,
  );
  if (labelled !== source) fs.writeFileSync(path, labelled);
}

const { __StateRegistry } = await import(pathToFileURL(`${out}/__bynk_runtime/agent.js`));

const records = mode === "replay" ? JSON.parse(fs.readFileSync(file, "utf8")) : {};
const instances = new Map(); // state -> { agent, key }
const problems = [];

const getOrCreate = __StateRegistry.prototype.getOrCreate;
__StateRegistry.prototype.getOrCreate = function (instanceKey) {
  const state = getOrCreate.call(this, instanceKey);
  if (!instances.has(state)) {
    const agent = this.compat;
    const key = state.id.name;
    if (agent === undefined) problems.push(`an agent registry was not labelled (instance ${JSON.stringify(key)})`);
    instances.set(state, { agent, key });
    for (const [k, v] of Object.entries(records[agent]?.[key] ?? {})) state.storage.data.set(k, structuredClone(v));
  }
  return state;
};

// A Durable Object can store more than JSON holds. Refusing what does not survive the trip keeps a
// record from being frozen as something the encoder did not write.
function faithful(value) {
  if (value === null || typeof value === "string" || typeof value === "boolean") return true;
  if (typeof value === "number") return Number.isFinite(value) && !Object.is(value, -0);
  if (Array.isArray(value)) return value.every(faithful);
  if (typeof value !== "object") return false;
  const proto = Object.getPrototypeOf(value);
  return (proto === Object.prototype || proto === null) && Object.values(value).every(faithful);
}

const byName = ([a], [b]) => (a < b ? -1 : a > b ? 1 : 0);
const sorted = (entries) => Object.fromEntries([...entries].sort(byName));

function record() {
  const written = {};
  for (const [state, { agent, key }] of instances) {
    if (state.storage.data.size === 0) continue;
    const where = `${agent}(${JSON.stringify(key)})`;
    const of = (written[agent] ??= {});
    if (Object.hasOwn(of, key)) problems.push(`two cases wrote ${where}`);
    for (const [k, v] of state.storage.data) if (!faithful(v)) problems.push(`${where}: the value at ${k} is not plain JSON`);
    of[key] = sorted(state.storage.data);
  }
  const all = sorted(Object.entries(written).map(([agent, of]) => [agent, sorted(Object.entries(of))]));
  fs.writeFileSync(file, `${JSON.stringify(all, null, 2)}\n`);
}

function unread() {
  const loaded = new Set([...instances.values()].map(({ agent, key }) => JSON.stringify([agent, key])));
  for (const [agent, of] of Object.entries(records)) {
    for (const key of Object.keys(of)) {
      if (!loaded.has(JSON.stringify([agent, key]))) problems.push(`no case read ${agent}(${JSON.stringify(key)})`);
    }
  }
}

process.on("exit", () => {
  if (mode === "record") record();
  else unread();
  for (const p of problems) console.error(`compat: ${p}`);
  if (problems.length > 0) process.exitCode = 1;
});
