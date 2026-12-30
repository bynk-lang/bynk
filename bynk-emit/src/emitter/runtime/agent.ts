import { restoreAlarm } from "./alarm.ts";
import type { DurableObjectState } from "./storage.ts";
import { makeTestState } from "./storage.ts";
import type { BoundaryError, CallOutcome, JsonValue } from "./boundary.ts";
import { boundaryError } from "./boundary.ts";
import { LAYOUT_PER_ENTRY, uniqueDuplicates } from "./entries.ts";
import type { Result } from "./result.ts";
import { None, Ok } from "./result.ts";

// v0.9.2: agent instantiation + per-key state lifecycle.
//
// An agent keyed by some value lowers to a *lookup-or-create* of the durable
// state for that key. In bundle mode the per-agent `StateRegistry` holds an
// in-memory `DurableObjectState` per serialised key (same key → same state
// within a session; reset per test). In workers mode the agent is a Durable
// Object: `makeWorkersAgent` returns a typed proxy over the DO stub whose
// method calls route through `callDurableObjectMethod`. `makeAgent` picks the
// path: a present binding means workers, an absent one means bundle.

// A minimal structural view of the Cloudflare Durable Object namespace/stub
// surface. The real runtime is richer but structurally compatible.
export interface DurableObjectStub {
  fetch(input: string, init?: unknown): Promise<Response>;
}

export interface DurableObjectNamespace {
  idFromName(name: string): unknown;
  get(id: unknown): DurableObjectStub;
  /** Cloudflare's jurisdiction-restricted view of the namespace (#3819); workerd throws "not implemented". */
  jurisdiction?(jurisdiction: string): DurableObjectNamespace;
}

// #3819 (DECISION B): `@jurisdiction("eu")` mints an agent's ids through `namespace.jurisdiction("eu")`, a
// *different* id from the unrestricted namespace's for the same name. Local `wrangler dev` (workerd)
// does not implement jurisdictions and throws `Jurisdiction restrictions are not implemented in workerd`,
// so locally, and only on that message,
// the unscoped namespace is used, with one warning per isolate. Any other failure throws, so a deployed
// Worker can never silently lose the restriction.
let warnedJurisdictionFallback = false;
const WORKERD_JURISDICTION_UNSUPPORTED = "Jurisdiction restrictions are not implemented in workerd";

export function agentNamespace(binding: DurableObjectNamespace, jurisdiction?: string): DurableObjectNamespace {
  if (jurisdiction === undefined) return binding;
  try {
    if (typeof binding.jurisdiction !== "function") {
      throw new Error(`the Durable Object namespace has no jurisdiction(): cannot pin it to "${jurisdiction}"`);
    }
    return binding.jurisdiction(jurisdiction);
  } catch (e) {
    const notImplemented = e instanceof Error && e.message.includes(WORKERD_JURISDICTION_UNSUPPORTED);
    if (!notImplemented) throw e;
    if (!warnedJurisdictionFallback) {
      warnedJurisdictionFallback = true;
      globalThis.console.warn(
        `bynk: warning: this runtime does not implement Durable Object jurisdictions, so an agent pinned to "${jurisdiction}" uses the unrestricted namespace here; a deployed Worker is restricted`,
      );
    }
    return binding;
  }
}

// Serialise an agent key to a stable string. Two semantically-equal keys must
// serialise identically: a string is itself, a primitive is its JSON form, a
// record is canonical JSON with sorted fields.
export function serialiseAgentKey(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean" || value === null) {
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return JSON.stringify(value.map((v) => serialiseAgentKey(v)));
  }
  if (typeof value === "object") {
    const obj = value as { [k: string]: unknown };
    const keys = Object.keys(obj).sort();
    return JSON.stringify(keys.map((k) => [k, serialiseAgentKey(obj[k])]));
  }
  return JSON.stringify(value);
}

// Per-agent registry: serialised key → in-memory durable state. Used in bundle
// mode (and in `bynkc test`). `reset()` clears every state so a fresh test
// sees a clean slate.
export class StateRegistry<K> {
  private states = new Map<string, DurableObjectState>();

  getOrCreate(key: K): DurableObjectState {
    const sk = serialiseAgentKey(key);
    let state = this.states.get(sk);
    if (state === undefined) {
      state = makeTestState(sk);
      this.states.set(sk, state);
    }
    return state;
  }

  // `keepStubs`: a history property's driver resets a registry before each driven sequence, which
  // is no case boundary, so its stubs (registered once, by the property's `deps`) stay (#4215).
  reset(keepStubs = false): void {
    this.states.clear();
    // #4215: a case's agent stubs end with it, as its agents' state does.
    if (!keepStubs) agentStubs.clear();
  }
}

// #4215: the unit tier's agent stubs (`stub Basket.add(_) faulted | unreachable`), by agent class.
// The class itself is the key, so an agent of the same name in another context, or a bundler's
// renamed copy of the class, never picks up a stub meant for this one. A stub is the class the test module emits for the clauses: a method per stubbed operation,
// which throws the outcome its matched clause stands for, or, when no clause matches the call,
// an error marked `bynkNoStub`, and the real operation runs. The unit tier's deps factory
// registers them each case, after the registries are reset, and the integration tier's clears them.
const agentStubs = new Map<unknown, object>();

export function stubAgents(stubs: ReadonlyArray<readonly [unknown, object]>): void {
  agentStubs.clear();
  for (const [agent, stub] of stubs) agentStubs.set(agent, stub);
}

type AgentStub = Record<string, unknown> & { __applies?: (op: string) => boolean };

// The stub of an agent's operation, if one is registered. Synchronous, so a call nothing stubs
// enqueues at call time, in the order it was made, as it does with no stub registered.
function agentStubOf(agent: unknown, op: string): AgentStub | undefined {
  if (agentStubs.size === 0) return undefined;
  const stub = agentStubs.get(agent) as AgentStub | undefined;
  return typeof stub?.[op] === "function" ? stub : undefined;
}

// Asks the agent's stub about a call before the real operation runs.
async function applyAgentStub(stub: AgentStub, op: string, args: unknown[]): Promise<void> {
  const stubbed = stub[op];
  if (typeof stubbed !== "function") return;
  if (stub.__applies !== undefined && !stub.__applies(op)) return;
  try {
    await Reflect.apply(stubbed, stub, args);
  } catch (e) {
    if ((e as { bynkNoStub?: unknown } | null)?.bynkNoStub !== true) throw e;
  }
}

// #1678 (runtime-semantics track S11): on the workers target an agent call
// crosses a Durable Object `fetch`, so its arguments and result are on a wire.
// They go through the boundary codec, the same `serialise_*`/`deserialise_*`
// helpers a cross-context call uses, so a value whose in-memory shape is not
// JSON-faithful (`Bytes`, a value `Map`, a non-finite `Float`) survives the
// trip. The emitter generates one `AgentWire` table per agent: for each handler,
// a codec per parameter and one for the result. Both ends read the same table:
// the caller's proxy encodes arguments and decodes the result, and the DO's
// `fetch` decodes arguments and encodes the result.

// One wire position's codec. `enc` takes the position's in-memory value; it is
// typed `never` so any concrete serialiser (`(value: Blob) => JsonValue`) fits.
export interface WireCodec {
  readonly enc: (value: never) => JsonValue;
  readonly dec: (json: JsonValue, path?: string) => Result<unknown, BoundaryError>;
}

export interface AgentWireMethod {
  readonly args: readonly WireCodec[];
  readonly result: WireCodec;
}

export type AgentWire = Readonly<Record<string, AgentWireMethod>>;

// A position whose type has no wire form (a held `Connection`, a function, a
// `Stream`, a `Query`) passes through as it did before #1678.
export const AGENT_WIRE_PASS: WireCodec = {
  enc: (value: never) => value as JsonValue,
  dec: (json: JsonValue) => Ok(json),
};

function agentWireMethod(wire: AgentWire, method: string): AgentWireMethod {
  // `hasOwn`: a method name comes off the request path.
  if (!Object.hasOwn(wire, method)) {
    throw new Error(`agent method \`${method}\` has no wire codec`);
  }
  return wire[method];
}

// The DO side: decode a call's arguments. A decode failure is an internal
// fault (the caller is the program itself, not an untrusted client), so it
// throws, and the DO's `fetch` fails with a 500 the caller rethrows.
export function decodeAgentArgs(wire: AgentWire, method: string, args: unknown[]): unknown[] {
  const m = agentWireMethod(wire, method);
  return args.map((a, i) => {
    const r = (m.args[i] ?? AGENT_WIRE_PASS).dec(a as JsonValue, `$.args[${i}]`);
    if (r.tag === "Err") throw boundaryError(r.error);
    return r.value;
  });
}

// #1818: the DO side of an agent that reads its own key (`self.<key>`). A
// Durable Object knows only its id, not the key it was addressed by, so the
// caller's proxy sends the key with each call, encoded by the key type's codec,
// and the DO decodes it here.
export function decodeAgentKey(codec: WireCodec, json: unknown): unknown {
  const r = codec.dec(json as JsonValue, "$.key");
  if (r.tag === "Err") throw boundaryError(r.error);
  return r.value;
}

// The DO side: encode a call's result.
export function encodeAgentResult(wire: AgentWire, method: string, result: unknown): JsonValue {
  return agentWireMethod(wire, method).result.enc(result as never);
}

// Workers-mode agent method call: route through the DO stub's `fetch` under
// the `/_bynk/agent/<method>` wire protocol. `args` are already encoded, and
// the result comes back as raw JSON for the caller to decode.
// #3132: the caller's `deps` crosses the wire to a Durable Object that rebuilds
// `env`, its `given` providers and its events fan-out from its own
// `this.__env`. The forwarded `env` gives the callee nothing it lacks, and its
// secrets and vars (plain strings) would ride the internal request body, where a
// tail worker or request log can read them. A `given` provider built with the
// Worker `env` also holds it as an own field (`this.deps = { env, ... }`), so the
// strip covers `env` at any depth, not only the top. The runtime cannot tell a
// provider from plain data, so one replacer drops every `env` key. Every agent
// call (handler, service, ws lifecycle body) funnels through here.
//
// #4554: the strip is an allowlist for compose-private entries. Compose puts its
// own bookkeeping in `deps` under `__`-prefixed keys: `__session` (the signing keys
// of a context's `SignedCookie` actors), `__exec`, `__eventsDispatch`, and whatever
// a later feature adds (the API-key pepper's `__apiKey`). A Durable Object rebuilds
// every one it needs from its own `env`, and never reads the caller's copy, so
// none of them may ride the request body, where a tail worker or request log can
// read key material. Every `__`-prefixed key is dropped at any depth unless it is
// named in `WIRE_SAFE_DEPS_KEYS`, so a new compose-private entry is private by
// default, and nothing has to be added here to keep a secret off the wire. A key
// that must cross is added to the list, on purpose, in review.
export const WIRE_SAFE_DEPS_KEYS: ReadonlySet<string> = new Set<string>();

export function stripRebuiltDeps(deps: unknown): unknown {
  if (typeof deps !== "object" || deps === null) return deps;
  return JSON.parse(
    JSON.stringify(deps, (k, v: unknown) =>
      k === "env" || (k.startsWith("__") && !WIRE_SAFE_DEPS_KEYS.has(k)) ? undefined : v,
    ),
  );
}

export async function callDurableObjectMethod(
  stub: DurableObjectStub,
  method: string,
  args: unknown[],
  deps: unknown,
  key?: JsonValue,
): Promise<JsonValue> {
  const wireDeps = stripRebuiltDeps(deps);
  const response = await stub.fetch(`https://_bynk/_bynk/agent/${method}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    // #1818: the key rides along only for an agent that reads it.
    body: JSON.stringify(key === undefined ? { args, deps: wireDeps } : { args, deps: wireDeps, key }),
  });
  if (!response.ok) {
    const message = await response.text();
    // #3932: an instance whose queue gave up on this call.
    const busy = response.status === 503 ? response.headers.get(AGENT_BUSY_HEADER) : null;
    throw busy === null ? new Error(message) : agentBusyError(busy, message);
  }
  return (await response.json()) as JsonValue;
}

// Workers-mode agent: a typed proxy over the DO stub. Each method access
// returns a function that splits its final argument off as `deps` and routes
// the rest as method args through `callDurableObjectMethod`. The `as C` cast
// gives call sites the agent's real method signatures, so user code reads
// identically to bundle mode.
export function makeWorkersAgent<C>(
  binding: DurableObjectNamespace,
  key: unknown,
  wire?: AgentWire,
  keyCodec?: WireCodec,
  jurisdiction?: string,
): C {
  const scoped = agentNamespace(binding, jurisdiction);
  const stub = scoped.get(scoped.idFromName(serialiseAgentKey(key)));
  // Encoded per call, not here, so a key that cannot encode fails at the call,
  // as an argument that cannot encode does.
  const sentKey = (): JsonValue | undefined =>
    keyCodec === undefined ? undefined : keyCodec.enc(key as never);
  const proxy = new Proxy(
    {},
    {
      get(_target, prop: string | symbol) {
        if (typeof prop !== "string") return undefined;
        return async (...callArgs: unknown[]) => {
          const deps = callArgs.length > 0 ? callArgs[callArgs.length - 1] : {};
          const args = callArgs.length > 0 ? callArgs.slice(0, -1) : [];
          if (wire === undefined) return callDurableObjectMethod(stub, prop, args, deps, sentKey());
          const m = agentWireMethod(wire, prop);
          const encoded = args.map((a, i) => (m.args[i] ?? AGENT_WIRE_PASS).enc(a as never));
          const json = await callDurableObjectMethod(stub, prop, encoded, deps, sentKey());
          const r = m.result.dec(json);
          if (r.tag === "Err") throw boundaryError(r.error);
          return r.value;
        };
      },
    },
  );
  return proxy as C;
}

// Single agent-construction helper. A present DO binding selects the workers
// path; otherwise the bundle registry path. Call sites are identical across
// targets.
export function makeAgent<C>(
  registry: StateRegistry<unknown>,
  binding: DurableObjectNamespace | undefined,
  key: unknown,
  constructBundle: (state: DurableObjectState) => C,
  wire?: AgentWire,
  keyCodec?: WireCodec,
  jurisdiction?: string,
): C {
  if (binding !== undefined) {
    return makeWorkersAgent<C>(binding, key, wire, keyCodec, jurisdiction);
  }
  const state = registry.getOrCreate(key);
  return serialiseBundleAgent(state, constructBundle(state));
}

// State-migrations S4 (#2259 Decision D): `bynk migrate sweep`'s wake.
//
// The Worker side. `body` is the verified request body, `{ "ids": [...] }`,
// each a Durable Object id from Cloudflare's objects listing. Every id is
// woken through the reserved `/_bynk/migrate` entry, which loads the
// instance's state (running any migration step) and commits it when it was
// older than `current`. The answer is `{ current, results }`: `current` is
// the version this deployed Worker writes, which the sweep needs even for a
// namespace with no instances, and `results` holds each id's
// `{ id, before, after }` or `{ id, fault }`. One id's fault never stops the
// others.
export interface MigrationNamespace {
  idFromString(id: string): unknown;
  get(id: unknown): DurableObjectStub;
}

export const MIGRATION_MAX_IDS = 1000;

export async function sweepAgentInstances(
  binding: MigrationNamespace,
  body: string,
  current: number,
  // The storage layout this build writes (#3189): 1 is the wholesale layout every
  // build wrote before per-entry storage. Reported to the sweep, which uses it only
  // to say how far the layout upgrade has got.
  layout: number = LAYOUT_PER_ENTRY,
): Promise<Response> {
  let ids: unknown;
  try {
    ids = (JSON.parse(body) as { ids?: unknown } | null)?.ids;
  } catch {
    ids = undefined;
  }
  if (
    !Array.isArray(ids) ||
    ids.length > MIGRATION_MAX_IDS ||
    !ids.every((id) => typeof id === "string")
  ) {
    return new Response("Bad Request", { status: 400 });
  }
  const results = await Promise.all(
    (ids as string[]).map(async (id) => {
      let stub: DurableObjectStub;
      try {
        stub = binding.get(binding.idFromString(id));
      } catch {
        return { id, fault: "BadId" };
      }
      try {
        const response = await stub.fetch("https://_bynk/_bynk/migrate", { method: "POST" });
        if (!response.ok) return { id, fault: `Status${response.status}` };
        return { id, ...((await response.json()) as object) };
      } catch {
        return { id, fault: "Unreachable" };
      }
    }),
  );
  return new Response(JSON.stringify({ current, layout, results }), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

// The Durable Object side, the whole of its `/_bynk/migrate` entry. `stored`
// is the raw record under the state key (`undefined` when there is none). An
// absent `__v` is version 1, as `checkStoredSchemaVersion` reads it. `load`
// is the class's `loadState`, which checks the marker and runs any step;
// `commit` is its `commitState`, which runs the invariant gate and stamps
// `current`. A record already at `current` is read and not written. A fault
// is reported by kind only: never its detail, which can carry stored data. One
// with no kind of its own (`Fault`) also names its error's class, and is logged
// here as the Worker entry logs a handler's (#5597): the wake catches it, so
// nothing else would. The kinds were logged where they were raised.
export async function wakeForMigration<S>(
  stored: unknown,
  current: number,
  load: () => Promise<S>,
  commit: (state: S) => Promise<void>,
  // The storage layout this build writes. `load` upgrades an older record to it
  // (the lazy upgrade), so a record that woke without a fault is in it afterwards.
  layout: number = LAYOUT_PER_ENTRY,
  // The class's `@unique(by:)` indexes, as `[map, index]` (#4390): a woken instance reports the values more than one
  // key holds, which a constraint added to a populated `Map` leaves behind.
  unique: ReadonlyArray<readonly [string, string]> = [],
  // An agent with an outbox (#3898 slice 5c): the wake flushes it, and reports the rows left as `pending`. The flush
  // never throws, and a queue that is down never makes the wake a fault: it only leaves rows, counted.
  flush?: () => Promise<{ readonly remaining: number }>,
): Promise<Response> {
  const json = (value: object) =>
    new Response(JSON.stringify(value), {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  const pendingOf = async (): Promise<{ pending?: number }> => {
    if (flush === undefined) return {};
    try {
      const { remaining } = await flush();
      return remaining > 0 ? { pending: remaining } : {};
    } catch {
      return {};
    }
  };
  // An instance with no record (an erased one, or one never written) may still hold outbox rows.
  if (stored === undefined || stored === null) return json({ before: null, after: null, ...(await pendingOf()) });
  const raw = typeof stored === "object" ? (stored as { readonly __v?: unknown }).__v : undefined;
  const marker = raw === undefined ? 1 : raw;
  const before = typeof marker === "number" ? marker : null;
  // The layout marker, read as `layoutOf` reads it (an absent one is layout 1); null
  // when it is not a positive integer.
  const rawLayout =
    typeof stored === "object" ? (stored as { readonly __layout?: unknown }).__layout : undefined;
  const layoutBefore =
    rawLayout === undefined
      ? 1
      : typeof rawLayout === "number" && Number.isInteger(rawLayout) && rawLayout >= 1
        ? rawLayout
        : null;
  try {
    const state = await load();
    // A collection in an older layout is written by `load` itself. A commit is owed when
    // the schema version is older, or when the record has no layout marker yet (an agent
    // with no collections has nothing for `load` to write, and the marker is stamped by
    // its commit).
    if (before === null || before < current || layoutBefore !== layout) await commit(state);
    let duplicates: Awaited<ReturnType<typeof uniqueDuplicates>> = [];
    if (unique.length > 0) {
      // Information only (#4390): a report that cannot be read never turns a woken instance into a fault.
      try {
        duplicates = await uniqueDuplicates(state as object, unique);
      } catch {
        duplicates = [];
      }
    }
    return json({
      before,
      after: current,
      layoutBefore,
      layoutAfter: layout,
      ...(duplicates.length > 0 ? { unique: duplicates } : {}),
      ...(await pendingOf()),
    });
  } catch (e) {
    const fault = migrationFaultKind(e);
    if (fault !== "Fault") return json({ before, layoutBefore, fault });
    globalThis.console.error("MigrationWakeFaulted", e instanceof globalThis.Error ? (e.stack || globalThis.String(e)) : e);
    return json({ before, layoutBefore, fault, ...(e instanceof globalThis.Error ? { error: e.name } : {}) });
  }
}

function migrationFaultKind(e: unknown): string {
  if (typeof e === "object" && e !== null) {
    const rehydration = (e as { rehydrationViolation?: { detail?: { kind?: unknown } } })
      .rehydrationViolation;
    if (rehydration !== undefined) {
      const kind = rehydration.detail?.kind;
      return typeof kind === "string" ? kind : "RehydrationViolation";
    }
    if ((e as { invariantViolation?: unknown }).invariantViolation !== undefined) {
      return "InvariantViolation";
    }
  }
  return "Fault";
}

// #3202: an agent instance runs the handlers that reach it one at a time.
//
// A handler loads the instance's state, runs, and commits it. The Durable
// Object runtime closes its input gate only while a storage operation is in
// flight, so a handler that awaits anything else (a call to another agent, a
// capability) lets a second request run against the same instance, and the
// second commit overwrites the first. The Book's "atomically when the handler
// returns" needs the instance to run one handler at a time, so every entry
// point that reaches an instance goes through one first-in, first-out queue.
//
// The queue is the whole fix; the rest is what keeps it from hanging.
//
//  - Re-entrancy. A handler that reaches its own instance again (directly, or
//    through other agents) would wait on itself. Each cross-agent call carries
//    the ids of the instances whose handlers are running along the way, and an
//    instance that finds its own id in the chain faults `ReentrantAgentCall`
//    at once instead of queuing. The chain rides in a request header set only
//    by the wrapped `env` below, and is read only on the internal
//    `/_bynk/agent/` route, never on a forwarded client request. It is bounded.
//    A call that crosses a Service Binding to another Worker and back is not in
//    the chain: the queue-wait timeout is the backstop for that.
//  - Contention. A call waits at most `AGENT_QUEUE_WAIT_MS` for the handlers
//    ahead of it, then faults `AgentBusy`. The timer measures queue wait only,
//    never a handler's own run time. It is a different fault from re-entrancy,
//    because a hot instance can reach it with no cycle at all.

/** How long a call may wait behind the handlers ahead of it on one instance. */
export const AGENT_QUEUE_WAIT_MS = 30_000;

/** The request header that carries the call chain between agent instances. */
export const AGENT_CHAIN_HEADER = "x-bynk-call-chain";

/** The longest call chain honoured; a longer one is a fault, not truncated. */
export const AGENT_CHAIN_MAX = 16;

export interface AgentContentionFault {
  readonly kind: "ReentrantAgentCall" | "AgentBusy";
  readonly agent: string;
}

// #3932: `@busyAfter(d)` lowers an agent class's queue wait. The emitted module records it on
// the class right after its declaration, and the queue reads it where the class is wrapped
// (`serialiseAgentClass`, `serialiseBundleAgent`), so every tier and target sees the same wait.
const busyAfterByClass = new globalThis.WeakMap<object, number>();

export function agentBusyAfter(cls: object, ms: number): void {
  busyAfterByClass.set(cls, ms);
}

// #5733: an agent class's timers, recorded on the class by the emitted module as `@busyAfter` is.
// What each timer's payload is read back through, the key's codec (an alarm has no caller to send
// the key), and the timers `bynk.schema.lock` says the agent used to have.
export interface AgentTimers {
  readonly agent: string;
  readonly key: WireCodec;
  readonly timers: Readonly<Record<string, readonly WireCodec[]>>;
  readonly removed: readonly string[];
}

const timersByClass = new globalThis.WeakMap<object, AgentTimers>();

export function agentTimers(cls: object, timers: AgentTimers): void {
  timersByClass.set(cls, timers);
}

/** The timers of an agent's class, which may be the serialised subclass of the emitted one. */
export function agentTimersOf(cls: unknown): AgentTimers | undefined {
  for (let c: unknown = cls; typeof c === "function"; c = globalThis.Object.getPrototypeOf(c)) {
    const timers = timersByClass.get(c);
    if (timers !== undefined) return timers;
  }
  return undefined;
}

function busyAfterOf(cls: unknown): number | undefined {
  return typeof cls === "function" ? busyAfterByClass.get(cls) : undefined;
}

/// #3932: the header a Durable Object's `503` carries when its queue gave up on a call, naming
/// the agent: the calling Worker reads it back as an `AgentBusy` fault, not a bare failure.
export const AGENT_BUSY_HEADER = "x-bynk-agent-busy";

/// #3932: `AgentBusy` as the calling Worker sees it, rebuilt from the Durable Object's `503`.
/// Not logged: the instance logged it where it was raised.
function agentBusyError(agent: string, message: string): Error {
  const e = new Error(message);
  globalThis.Object.defineProperty(e, "agentFault", {
    value: { kind: "AgentBusy", agent } satisfies AgentContentionFault,
    enumerable: false,
  });
  return e;
}

/// #3932: what a Worker entry answers for a caught fault that is `AgentBusy`: `503 Service
/// Unavailable` with `Retry-After: 1`, a transient condition the client may retry, not a fault
/// (so it is not reported as one). `null` for any other fault, and for an event delivery
/// (`event <service>`), where a busy subscriber stays a fault. A `ReentrantAgentCall` is a bug
/// and stays a `500`. The body is plain text until the service error format (#3916) lands.
export function agentBusyResponse(e: unknown, route: string): Response | null {
  const fault = (e as { agentFault?: AgentContentionFault } | null)?.agentFault;
  if (fault?.kind !== "AgentBusy" || route.startsWith("event ")) return null;
  return new globalThis.Response("Service Unavailable", {
    status: 503,
    headers: { "retry-after": "1" },
  });
}

function contentionFault(
  kind: AgentContentionFault["kind"],
  agent: string,
  message: string,
  queued?: number,
): Error {
  // Logged by kind and agent only, never an id or an argument (ADR 0107); #3932: and, for a
  // busy instance, how many calls were queued ahead, so the load is visible in the log.
  globalThis.console.error(`${kind} ${agent}`, queued === undefined ? { agent, kind } : { agent, kind, queued });
  const e = new Error(`${kind}: ${message}`);
  globalThis.Object.defineProperty(e, "agentFault", {
    value: { kind, agent } satisfies AgentContentionFault,
    enumerable: false,
  });
  return e;
}

// #3933: which contention fault an error is, and the agent it names. In the instance's own
// process it carries `agentFault`; across a Durable Object boundary the caller has only the
// fault's message, which begins with its kind (`contentionFault`).
function contentionOf(e: unknown): { kind: AgentContentionFault["kind"]; agent?: string } | undefined {
  const fault = (e as { agentFault?: AgentContentionFault } | null)?.agentFault;
  if (fault !== undefined) return { kind: fault.kind, agent: fault.agent };
  const message = (e as { message?: unknown } | null)?.message;
  if (typeof message !== "string") return undefined;
  if (message.startsWith("AgentBusy: ")) return { kind: "AgentBusy" };
  if (message.startsWith("ReentrantAgentCall: ")) return { kind: "ReentrantAgentCall" };
  return undefined;
}

/// #3933: `Agent(key).op.outcome(args)`: the agent call's failure as a value, a `CallOutcome` (the
/// same type a cross-context call yields). An agent call that waited past its queue limit
/// (`AgentBusy`) never started its handler: `Unreachable(None)`. That holds only for the
/// called agent's own queue: an `AgentBusy` that names another agent came from a call the
/// handler made after it started, so the handler ran and it is `Faulted` like any other fault in
/// it. A fault in the handler, an invariant violation and a rehydration violation are
/// `Faulted`: the handler ran, and committed nothing. `ReentrantAgentCall` stays a fault (a call
/// cycle is a bug, and a value would invite retrying it), as does a failure to encode the call
/// or decode its answer (a toolchain bug). There is no wire to refuse an agent call, so
/// `Rejected` never occurs. A fault turned into a value is logged once here as
/// `AgentFaulted <Agent>.<op>` with the error's stack, as the Worker entry logs a fault;
/// `AgentBusy` was logged where the queue gave up.
export async function callAgentOutcome<R>(call: Promise<R>, target: string): Promise<CallOutcome<R>> {
  try {
    return { tag: "Handled", result: await call };
  } catch (e) {
    const contention = contentionOf(e);
    if (contention?.kind === "AgentBusy" && (contention.agent === undefined || contention.agent === target.split(".")[0])) {
      return { tag: "Unreachable", status: None };
    }
    // #4215: a stubbed operation of the called agent stands for the outcome its clause names; one
    // of another agent, met inside a handler that ran, is a fault of that handler. The agent is
    // compared by name, as `AgentBusy` is above, so another instance of the called agent, met
    // inside a handler of it, reads as the called one.
    const stubbed = (e as { bynkCallStub?: { tag: string; agent?: string } } | null)?.bynkCallStub;
    if (stubbed?.tag === "Unreachable" && stubbed.agent === target.split(".")[0]) {
      return { tag: "Unreachable", status: None };
    }
    if (contention?.kind === "ReentrantAgentCall" || (e as { boundaryError?: unknown } | null)?.boundaryError !== undefined) {
      throw e;
    }
    globalThis.console.error(`AgentFaulted ${target}`, e instanceof globalThis.Error ? (e.stack || globalThis.String(e)) : e);
    return { tag: "Faulted" };
  }
}

export function reentrantAgentCall(agent: string): Error {
  return contentionFault(
    "ReentrantAgentCall",
    agent,
    `${agent} was called from inside one of its own handlers, directly or through other agents. An agent instance runs one handler at a time, so the call would wait on itself.`,
  );
}

export function agentBusy(agent: string, waitMs: number, queued: number): Error {
  return contentionFault(
    "AgentBusy",
    agent,
    `agent ${agent} busy: waited ${waitMs / 1000} s behind ${queued} queued call${queued === 1 ? "" : "s"}`,
    queued,
  );
}

// One first-in, first-out queue per instance.
export class AgentQueue {
  private tail: Promise<void> = Promise.resolve();
  private pending = 0;

  // Run `fn` once every call queued before it has finished. The wait, and only
  // the wait, is bounded by `waitMs`; a call that gives up passes its place on.
  //
  // `fn` is handed `yieldSlot`, which gives the place up early, once: a handler
  // that has committed and has only a reply left to send (the events fan-out,
  // which calls subscribers that may call this instance back) lets the next
  // call in without waiting for the reply to finish.
  run<T>(agent: string, waitMs: number, fn: (yieldSlot: () => void) => Promise<T>): Promise<T> {
    const ahead = this.pending;
    const prev = this.tail;
    let release!: () => void;
    const mine = new globalThis.Promise<void>((r) => {
      release = r;
    });
    this.tail = prev.then(() => mine);
    this.pending += 1;
    return (async () => {
      let timer: ReturnType<typeof globalThis.setTimeout> | undefined;
      try {
        await globalThis.Promise.race([
          prev,
          new globalThis.Promise<never>((_, reject) => {
            timer = globalThis.setTimeout(() => reject(agentBusy(agent, waitMs, ahead)), waitMs);
          }),
        ]);
      } catch (e) {
        this.pending -= 1;
        void prev.then(release);
        throw e;
      } finally {
        globalThis.clearTimeout(timer);
      }
      let held = true;
      const yieldSlot = (): void => {
        if (!held) return;
        held = false;
        this.pending -= 1;
        release();
      };
      try {
        return await fn(yieldSlot);
      } finally {
        yieldSlot();
      }
    })();
  }
}

/**
 * Run `fn` in its own place in the instance's queue, as a call from outside runs (#5733: a due timer).
 * `self` is the agent instance: on Workers it carries its gate, on `bundle` its state names the queue.
 */
export function inInstanceQueue<T>(self: object, fn: () => Promise<T>): Promise<T> {
  const gate = (self as Record<symbol, InstanceGate | undefined>)[GATE];
  if (gate !== undefined) return runGated(gate, [], fn);
  const ctor = (self as { constructor: { name: string } }).constructor;
  const queue = bundleQueueOf((self as { state: DurableObjectState }).state);
  return queue.run(ctor.name, busyAfterOf(ctor) ?? AGENT_QUEUE_WAIT_MS, fn);
}

// Bundle mode: an agent value is rebuilt around the instance's one state on
// every call, so the queue is keyed by that state. A call from outside goes
// through the queue; a handler calling a sibling on `this` calls the raw
// instance and does not. There is no call chain here, so a cycle is only
// caught by the queue-wait timeout.
const bundleQueues = new globalThis.WeakMap<object, AgentQueue>();

function bundleQueueOf(state: DurableObjectState): AgentQueue {
  let queue = bundleQueues.get(state);
  if (queue === undefined) {
    queue = new AgentQueue();
    bundleQueues.set(state, queue);
  }
  return queue;
}

export function serialiseBundleAgent<C>(
  state: DurableObjectState,
  instance: C,
  waitMsOverride?: number,
): C {
  const q = bundleQueueOf(state);
  const ctor = (instance as { constructor: { name: string } }).constructor;
  const agent = ctor.name;
  const waitMs =
    waitMsOverride ?? busyAfterOf((instance as { constructor: unknown }).constructor) ?? AGENT_QUEUE_WAIT_MS;
  const proxy = new Proxy(instance as object, {
    get(target, prop, receiver) {
      const v = Reflect.get(target, prop, receiver) as unknown;
      if (typeof v !== "function" || typeof prop !== "string") return v;
      return async (...args: unknown[]): Promise<unknown> => {
        const stub = agentStubOf(ctor, prop);
        if (stub !== undefined) await applyAgentStub(stub, prop, args);
        return q.run(agent, waitMs, async () => Reflect.apply(v, target, args));
      };
    },
  });
  bundleInstances.set(proxy, instance as object);
  return proxy as C;
}

// The instance behind each value `serialiseBundleAgent` hands out, for a caller that takes its own
// place in the queue (#5733: a test's `fire`).
const bundleInstances = new globalThis.WeakMap<object, object>();

export function bundleInstanceOf(agent: object): object {
  return bundleInstances.get(agent) ?? agent;
}

interface InstanceGate {
  readonly id: string;
  readonly agent: string;
  readonly queue: AgentQueue;
  readonly waitMs: number;
  // The chain of the handler running now. Only one runs at a time, so one
  // field is unambiguous.
  chain: readonly string[];
  // Gives the running handler's place up early; unset between handlers.
  yieldSlot?: () => void;
  // #5733: whether this object has seen to its timers' alarm since it started.
  alarmSeen?: boolean;
}

function isNamespace(v: unknown): v is DurableObjectNamespace {
  return (
    typeof v === "object" &&
    v !== null &&
    typeof (v as { idFromName?: unknown }).idFromName === "function" &&
    typeof (v as { get?: unknown }).get === "function"
  );
}

// The `env` an instance's class is built with: each Durable Object namespace
// in it hands out stubs that add this instance's call chain to what they send.
function chainEnv(env: unknown, gate: InstanceGate): unknown {
  if (typeof env !== "object" || env === null) return env;
  return new Proxy(env, {
    get(target, prop) {
      const v = Reflect.get(target, prop, target) as unknown;
      if (!isNamespace(v)) return v;
      return new Proxy(v, {
        get(ns, nsProp) {
          const f = Reflect.get(ns, nsProp, ns) as unknown;
          if (nsProp !== "get" || typeof f !== "function") {
            return typeof f === "function" ? f.bind(ns) : f;
          }
          return (id: unknown): DurableObjectStub => {
            const stub = f.call(ns, id) as DurableObjectStub;
            // A proxy over the real stub that changes only `fetch`: everything
            // else on it (`id`, `name`, RPC methods) is the stub's own.
            return new Proxy(stub, {
              get(target, key) {
                const member = Reflect.get(target, key, target) as unknown;
                if (key !== "fetch") return typeof member === "function" ? member.bind(target) : member;
                return (input: unknown, init?: unknown): Promise<Response> => {
                  // The events fan-out runs after the handler has committed and
                  // calls subscribers that may call this instance back. Holding
                  // the place while it runs would make that call wait out the
                  // queue limit, so the place is given up here.
                  if (typeof input === "string" && input.endsWith("/_bynk/fanout")) gate.yieldSlot?.();
                  const i = (init ?? {}) as { headers?: unknown };
                  const headers = new globalThis.Headers(i.headers as HeadersInit | undefined);
                  headers.set(AGENT_CHAIN_HEADER, gate.chain.join(","));
                  // A `Request` input already carries its own headers: merge
                  // them, so none is lost, with the chain set last.
                  if (typeof input === "object" && input !== null && "headers" in input) {
                    (input as Request).headers.forEach((v, k) => {
                      if (!headers.has(k)) headers.set(k, v);
                    });
                  }
                  return (target.fetch as (a: unknown, b?: unknown) => Promise<Response>).call(
                    target,
                    input,
                    { ...(i as object), headers },
                  );
                };
              },
            });
          };
        },
      });
    },
  });
}

function parseChain(header: string | null): string[] | undefined {
  if (header === null || header === "") return [];
  const parts = header.split(",");
  return parts.length > AGENT_CHAIN_MAX ? undefined : parts;
}

function stateIdOf(state: DurableObjectState): string {
  const id = state.id as { readonly name?: string; toString(): string };
  const s = id.toString();
  return s === "[object Object]" ? String(id.name) : s;
}

const ENTRY_POINTS = ["fetch", "webSocketMessage", "webSocketClose", "webSocketError", "alarm"] as const;
const GATE = Symbol("bynk.agentGate");

// Run `fn` in its place in the instance's queue, with the chain it was reached through.
function runGated<T>(gate: InstanceGate, incoming: readonly string[], fn: () => Promise<T>): Promise<T> {
  return gate.queue.run(gate.agent, gate.waitMs, async (yieldSlot) => {
    const chain = [...incoming, gate.id];
    gate.chain = chain;
    gate.yieldSlot = yieldSlot;
    try {
      return await fn();
    } finally {
      // A handler that yielded its place must not clear what the next
      // handler set.
      if (gate.chain === chain) {
        gate.chain = [];
        gate.yieldSlot = undefined;
      }
    }
  });
}

// A Durable Object class whose entry points run one at a time per instance.
// Exported from the Worker entry in place of the emitted class, and used by
// the integration namespace, so the same rule holds under `bynk test`.
export function serialiseAgentClass<C extends new (...args: never[]) => object>(
  Base: C,
  options: { readonly waitMs?: number } = {},
): C {
  const Mixin = Base as unknown as new (...args: unknown[]) => object;
  class Serialised extends Mixin {
    constructor(...args: unknown[]) {
      const state = args[0] as DurableObjectState;
      const gate: InstanceGate = {
        id: `${Base.name}:${stateIdOf(state)}`,
        agent: Base.name,
        queue: new AgentQueue(),
        waitMs: options.waitMs ?? busyAfterOf(Base) ?? AGENT_QUEUE_WAIT_MS,
        chain: [],
      };
      super(state, chainEnv(args[1], gate), ...args.slice(2));
      (this as Record<symbol, unknown>)[GATE] = gate;
    }
  }
  const proto = Serialised.prototype as Record<string, unknown>;
  const timed = agentTimersOf(Base) !== undefined;
  for (const name of ENTRY_POINTS) {
    const original = (Base.prototype as Record<string, unknown>)[name];
    if (typeof original !== "function") continue;
    // #5733: a wake is many timers, and each takes its own place in the queue (`inInstanceQueue`), so a
    // backlog does not lock callers out; the wake itself holds none.
    if (name === "alarm" && timed) continue;
    proto[name] = function (this: object, ...args: unknown[]): Promise<unknown> {
      const gate = (this as Record<symbol, InstanceGate>)[GATE] as InstanceGate;
      let incoming: readonly string[] = [];
      if (name === "fetch") {
        const request = args[0] as Request;
        if (new globalThis.URL(request.url).pathname.startsWith("/_bynk/agent/")) {
          const chain = parseChain(request.headers.get(AGENT_CHAIN_HEADER));
          if (chain === undefined) {
            return globalThis.Promise.resolve(
              new globalThis.Response(
                `AgentCallChainTooLong: more than ${AGENT_CHAIN_MAX} agent instances deep`,
                { status: 500 },
              ),
            );
          }
          incoming = chain;
        }
      }
      if (incoming.includes(gate.id)) {
        return globalThis.Promise.resolve(
          new globalThis.Response(reentrantAgentCall(gate.agent).message, { status: 500 }),
        );
      }
      const run = runGated(gate, incoming, async () => {
        if (timed && !gate.alarmSeen) {
          await restoreAlarm((this as { readonly state: DurableObjectState }).state.storage);
          gate.alarmSeen = true;
        }
        return Reflect.apply(original, this, args) as unknown;
      });
      // A contention fault answers a `fetch` as the emitted dispatch answers a
      // fault, so the caller's `callDurableObjectMethod` throws its message.
      if (name !== "fetch") return run;
      return run.catch((e: unknown) => {
        const fault = (e as { agentFault?: AgentContentionFault }).agentFault;
        if (fault === undefined) throw e;
        // #3932: a busy instance answers `503`, naming itself, so the caller reads `AgentBusy`;
        // a re-entrant call stays a `500`.
        if (fault.kind === "AgentBusy") {
          return new globalThis.Response((e as Error).message, {
            status: 503,
            headers: { [AGENT_BUSY_HEADER]: fault.agent },
          });
        }
        return new globalThis.Response((e as Error).message, { status: 500 });
      });
    };
  }
  return Serialised as unknown as C;
}

// #1653: the `__` aliases emitted code imports.
export { AGENT_WIRE_PASS as __AGENT_WIRE_PASS, StateRegistry as __StateRegistry, decodeAgentArgs as __decodeAgentArgs, decodeAgentKey as __decodeAgentKey, encodeAgentResult as __encodeAgentResult, makeAgent as __makeAgent, serialiseAgentKey as __serialiseAgentKey, agentBusyAfter as __agentBusyAfter, agentTimers as __agentTimers, agentNamespace as __agentNamespace, agentBusyResponse as __agentBusyResponse, callAgentOutcome as __callAgentOutcome, stubAgents as __stubAgents, serialiseAgentClass as __serialiseAgentClass, sweepAgentInstances as __sweepAgentInstances, wakeForMigration as __wakeForMigration };
export type { AgentWire as __AgentWire, DurableObjectNamespace as __DurableObjectNamespace };
