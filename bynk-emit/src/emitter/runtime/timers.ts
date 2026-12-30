// Agent timers (#5733, `design/tracks/agent-alarms.md`): `on timer <name>(…)` handlers, scheduled by
// `self.timers.<name>(…).after(d)`, `.at(t)` and `.cancel()`. This module stages a handler's schedule
// changes, writes them in the transaction that commits its state, and runs what is due when the Durable
// Object's alarm wakes the instance. The alarm itself is set only in `alarm.ts`.
//
// Stored, in the instance's own storage (the format is permanent from its first release):
//
//  - `t/d/<due, 16 digits>/<name>/<payload>` -> `{ v, a, f }`: one pending timer. `a` counts the attempts
//    made and `f` is when it was first due. The payload is the JSON text of its parameters' wire form.
//  - `t/i/<name>/<payload>` -> the key above: one entry per pending timer, so that replacing and
//    cancelling one are single lookups.
//  - `t` -> the schedule record (`alarm.ts`).
//
// **A timer whose schedule was committed runs at least once.** Before the body, a lease is committed:
// the attempt is counted and the timer is put off by the next backoff. The body's own commit deletes the
// timer. So a body that faults, or an object killed in the middle of one, leaves the timer pending, and
// one that always fails is abandoned after `TIMER_ATTEMPTS` attempts and reported.

import { decodeAgentKey, agentTimersOf, inInstanceQueue, type AgentTimers } from "./agent.ts";
import { DUE_PREFIX, dueOf, flushBeforeSchedule, guardWake, readSchedule, SCHEDULE_KEY, SCHEDULE_VERSION, settleSchedule, type ScheduleRecord } from "./alarm.ts";
import { boundaryError, type JsonValue } from "./boundary.ts";
import { decodeKeyPart, encodeKeyPart, MAX_STORAGE_KEY_BYTES, padNumber, type CommitPart } from "./entries.ts";
import { __bynkKeyEncode } from "./keys.ts";
import { flushAgentOutbox, OUTBOX_PREFIX } from "./outbox.ts";
import { STORAGE_BATCH_LIMIT, type DurableObjectState, type DurableObjectStorage, type DurableObjectTransaction } from "./storage.ts";

/** The prefix of the identity entries. */
export const TIMER_ID_PREFIX = "t/i/";

/** The most timers one instance may have pending: a commit that passes it faults. */
export const TIMER_LIMIT = 10_000;

/** How many times a timer's handler is tried before the timer is abandoned. */
export const TIMER_ATTEMPTS = 5;

/** The wait after a first failed attempt, doubled after each later one. */
export const TIMER_RETRY_MS = 30_000;

/** The most due timers one wake runs. The rest are due at once in the next. */
export const TIMER_WAKE_LIMIT = 64;

/** A wake starts no timer after this long: the platform ends an alarm's run at 15 minutes. */
export const TIMER_WAKE_MS = 10 * 60 * 1000;

/** The alarm set before a wake runs anything, so a wake that is killed is followed by another. */
export const TIMER_GUARD_MS = 60_000;

/** How long a wake that found the instance busy, or its outbox still unflushed, waits before the next. */
export const TIMER_BUSY_MS = 5_000;

/** How often a timer this build has never heard of (a newer build scheduled it) is looked at again. */
export const TIMER_UNKNOWN_MS = 60 * 60 * 1000;

/**
 * The clock timers are stamped and judged by: the first-party `Clock`'s. A test harness supplies its
 * own, and hears of each instance whose schedule changed (`testing/timers.ts`).
 */
export const timerClock: {
  now: () => number;
  changed?: (self: object, deps: unknown) => void;
} = { now: () => globalThis.Date.now() };

/** One pending timer's stored entry. */
interface TimerEntry {
  readonly v: number;
  readonly a: number;
  readonly f: number;
}

/** The timer whose handler is running: its commit deletes the entry `key`, or, with none, whichever is pending. */
export interface FiredTimer {
  readonly id: string;
  readonly key?: string;
}

interface AgentInstance {
  readonly state: DurableObjectState;
  __key?: unknown;
}

/** The method of the emitted class that runs a timer's handler. No call reaches it: it is in no wire table. */
export function timerMethod(name: string): string {
  return `__bynkTimer_${name}`;
}

const identityOf = (name: string, payload: string): string => `${encodeKeyPart(name)}/${encodeKeyPart(payload)}`;
const dueKey = (due: number, id: string): string => `${DUE_PREFIX}${padNumber(due, 16)}/${id}`;

function specOf(self: object): AgentTimers {
  const spec = agentTimersOf(self.constructor);
  if (spec === undefined) throw new Error(`agent \`${self.constructor.name}\` has no timers`);
  return spec;
}

/** A timer's identity: its name and its payload. */
export function timerId(self: object, name: string, args: readonly unknown[]): string {
  const spec = specOf(self);
  const codecs = spec.timers[name];
  if (codecs === undefined) throw new Error(`agent \`${spec.agent}\` has no timer \`${name}\``);
  return identityOf(name, __bynkKeyEncode(args.map((a, i) => codecs[i].enc(a as never))));
}

/** The timer changes of one handler, in order: a later one to the same timer replaces an earlier one. */
export class TimerStage implements CommitPart {
  private readonly self: AgentInstance;
  private readonly deps: unknown;
  private readonly fired: FiredTimer | undefined;
  /** What each timer is left at: due at a time, or cancelled (`undefined`). */
  private readonly staged = new Map<string, number | undefined>();

  constructor(self: object, deps: unknown, fired?: FiredTimer) {
    this.self = self as AgentInstance;
    this.deps = deps;
    this.fired = fired;
  }

  async after(name: string, args: readonly unknown[], ms: number): Promise<void> {
    if (!(ms >= 0)) {
      throw new Error(`timer \`${specOf(this.self).agent}.${name}\`: \`after\` takes a non-negative Duration, but got ${ms} ms`);
    }
    this.stage(name, args, timerClock.now() + ms);
  }

  async at(name: string, args: readonly unknown[], instant: number): Promise<void> {
    this.stage(name, args, instant);
  }

  async cancel(name: string, args: readonly unknown[]): Promise<void> {
    this.stage(name, args, undefined);
  }

  private stage(name: string, args: readonly unknown[], due: number | undefined): void {
    const id = timerId(this.self, name, args);
    // An instant in the past is due at once, and a fraction of a millisecond rounds up: never early.
    const at = due === undefined ? undefined : Math.max(0, Math.ceil(due));
    if (at !== undefined && new globalThis.TextEncoder().encode(dueKey(at, id)).length > MAX_STORAGE_KEY_BYTES) {
      throw new Error(
        `timer \`${specOf(this.self).agent}.${name}\`: its payload is over the ${MAX_STORAGE_KEY_BYTES}-byte storage-key limit; keep the data in a \`store\` field and pass its key`,
      );
    }
    this.staged.set(id, at);
  }

  async write(txn: DurableObjectTransaction): Promise<void> {
    const before = await readSchedule(txn);
    const { fired, staged } = this;
    if (staged.size === 0 && (fired === undefined || before === undefined)) return;
    const pending = await pendingOf(txn, [...staged.keys(), ...(fired === undefined ? [] : [fired.id])]);
    const deletes = new Set<string>();
    const puts = new Map<string, unknown>();
    let n = before?.n ?? 0;
    const forget = (id: string): void => {
      const key = pending.get(id);
      if (key === undefined) return;
      deletes.add(key).add(TIMER_ID_PREFIX + id);
      pending.delete(id);
      n -= 1;
    };
    // The entry this handler was run for goes first. The deletion names it, so a timer the body
    // scheduled again under the same name and payload stays.
    if (fired !== undefined && (fired.key === undefined || pending.get(fired.id) === fired.key)) forget(fired.id);
    for (const [id, due] of staged) {
      forget(id);
      if (due === undefined) continue;
      const key = dueKey(due, id);
      puts.set(key, { v: SCHEDULE_VERSION, a: 0, f: due } satisfies TimerEntry);
      puts.set(TIMER_ID_PREFIX + id, key);
      n += 1;
    }
    if (deletes.size === 0 && puts.size === 0) return;
    const spec = specOf(this.self);
    if (n > TIMER_LIMIT && n > (before?.n ?? 0)) {
      throw new Error(`agent \`${spec.agent}\`: an instance may have at most ${TIMER_LIMIT} timers pending`);
    }
    const record: ScheduleRecord = before === undefined ? await firstRecord(txn, spec, this.self, n) : { ...before, n };
    puts.set(SCHEDULE_KEY, record);
    await writeAll(txn, deletes, puts);
    await settleSchedule(txn, record);
  }

  committed(): void {
    if (this.staged.size > 0) timerClock.changed?.(this.self, this.deps);
  }
}

export function newTimers(self: object, deps: unknown, fired?: FiredTimer): TimerStage {
  return new TimerStage(self, deps, fired);
}

async function firstRecord(txn: DurableObjectTransaction, spec: AgentTimers, self: AgentInstance, n: number): Promise<ScheduleRecord> {
  const flush = await flushBeforeSchedule(txn, OUTBOX_PREFIX, globalThis.Date.now());
  const k = spec.key.enc(self.__key as never);
  return { v: SCHEDULE_VERSION, n, k, ...(flush === undefined ? {} : { f: flush }) };
}

/** The due key of each of `ids` that is pending. */
async function pendingOf(txn: DurableObjectTransaction, ids: readonly string[]): Promise<Map<string, string>> {
  const out = new Map<string, string>();
  const keys = [...new Set(ids)].map((id) => TIMER_ID_PREFIX + id);
  for (let i = 0; i < keys.length; i += STORAGE_BATCH_LIMIT) {
    for (const [key, due] of await txn.get<string>(keys.slice(i, i + STORAGE_BATCH_LIMIT))) {
      out.set(key.slice(TIMER_ID_PREFIX.length), due);
    }
  }
  return out;
}

async function writeAll(txn: DurableObjectTransaction, deletes: ReadonlySet<string>, puts: ReadonlyMap<string, unknown>): Promise<void> {
  const gone = [...deletes].filter((key) => !puts.has(key));
  for (let i = 0; i < gone.length; i += STORAGE_BATCH_LIMIT) await txn.delete(gone.slice(i, i + STORAGE_BATCH_LIMIT));
  const kept = [...puts];
  for (let i = 0; i < kept.length; i += STORAGE_BATCH_LIMIT) await txn.put(Object.fromEntries(kept.slice(i, i + STORAGE_BATCH_LIMIT)));
}

/** A due timer as a wake lists it. */
interface DueTimer {
  readonly key: string;
  readonly id: string;
  readonly name: string;
  readonly entry: TimerEntry;
}

/**
 * The `alarm()` of an agent with timers. `depsOf` rebuilds what its handlers are `given`: an alarm has no
 * caller to supply it. Timers first, then the outbox: a flush can be slow while a subscriber's queue is
 * down, and that must not delay a timer. A handler's fault never makes this throw, since one alarm
 * carries many timers and the platform's retry would run the whole wake again; a storage fault does.
 */
export async function timerAlarm(self: object, env: unknown, depsOf: () => unknown): Promise<void> {
  const { storage } = (self as AgentInstance).state;
  const spec = specOf(self);
  // An instance that never scheduled a timer: its alarm is the outbox's alone.
  if ((await readSchedule(storage)) === undefined) {
    await flushAgentOutbox(storage, env);
    return;
  }
  const started = globalThis.Date.now();
  await storage.transaction((txn) => guardWake(txn, started + TIMER_GUARD_MS));
  let busy = false;
  for (const timer of await dueTimers(storage)) {
    if (globalThis.Date.now() - started >= TIMER_WAKE_MS) break;
    if (!(await runDue(self as AgentInstance, spec, storage, timer, depsOf))) {
      busy = true;
      break;
    }
  }
  const wants = (await readSchedule(storage))?.f;
  if (wants !== undefined && wants <= globalThis.Date.now()) await flushAgentOutbox(storage, env);
  await storage.transaction(async (txn) => {
    const record = await readSchedule(txn);
    // A handler that erased the instance left the alarm as its outbox needs it.
    if (record === undefined) return;
    const now = globalThis.Date.now();
    // A flush that is still due was turned away by one already running, which settles the alarm itself.
    const held = busy || (record.f !== undefined && record.f <= now);
    await settleSchedule(txn, record, held ? now + TIMER_BUSY_MS : 0);
  });
}

async function dueTimers(storage: DurableObjectStorage): Promise<DueTimer[]> {
  const due: DueTimer[] = [];
  const listed = await storage.list<TimerEntry>({
    prefix: DUE_PREFIX,
    end: `${DUE_PREFIX}${padNumber(Math.floor(timerClock.now()) + 1, 16)}`,
    limit: TIMER_WAKE_LIMIT,
  });
  for (const [key, entry] of listed) {
    const id = key.slice(DUE_PREFIX.length + 17);
    due.push({ key, id, name: decodeKeyPart(id.slice(0, id.indexOf("/"))), entry });
  }
  return due;
}

/** Run one due timer in its own place in the queue. `false`: the instance was busy, and no attempt was used. */
async function runDue(
  self: AgentInstance,
  spec: AgentTimers,
  storage: DurableObjectStorage,
  timer: DueTimer,
  depsOf: () => unknown,
): Promise<boolean> {
  const label = `${spec.agent}.${timer.name}`;
  let started = false;
  try {
    await inInstanceQueue(self, async () => {
      started = true;
      if (!Object.hasOwn(spec.timers, timer.name) && spec.removed.includes(timer.name)) {
        if (await dropTimer(storage, timer)) globalThis.console.warn(`TimerDropped ${label}`, { reason: "removed" });
        return;
      }
      // A newer build's timer, or a newer form of entry, is kept for the build that can run it.
      if (!Object.hasOwn(spec.timers, timer.name) || timer.entry.v > SCHEDULE_VERSION) {
        await moveTimer(storage, timer, timerClock.now() + TIMER_UNKNOWN_MS, timer.entry.a);
        return;
      }
      const attempts = timer.entry.a + 1;
      // The last attempt was cut short before it could report itself.
      if (attempts > TIMER_ATTEMPTS) {
        await abandon(storage, timer, label);
        return;
      }
      const leased = await moveTimer(storage, timer, timerClock.now() + TIMER_RETRY_MS * 2 ** timer.entry.a, attempts);
      // Cancelled or put off by the handler that ran while this one waited.
      if (leased === undefined) return;
      try {
        await runTimer(self, spec, storage, { id: timer.id, key: leased }, timer.name, depsOf());
      } catch (e) {
        globalThis.console.error(`TimerFaulted ${label}`, e instanceof Error ? (e.stack || String(e)) : e);
        if (attempts >= TIMER_ATTEMPTS) await abandon(storage, { ...timer, key: leased }, label);
      }
    });
  } catch (e) {
    // The queue gave up on the wait (it has logged `AgentBusy`); anything after the start is a storage fault.
    if (started) throw e;
    return false;
  }
  return true;
}

async function runTimer(
  self: AgentInstance,
  spec: AgentTimers,
  storage: DurableObjectStorage,
  fired: FiredTimer,
  name: string,
  deps: unknown,
): Promise<void> {
  self.__key = decodeAgentKey(spec.key, (await readSchedule(storage))?.k);
  const payload = JSON.parse(decodeKeyPart(fired.id.slice(fired.id.indexOf("/") + 1))) as JsonValue[];
  const args = spec.timers[name].map((codec, i) => {
    const decoded = codec.dec(payload[i], `$.args[${i}]`);
    if (decoded.tag === "Err") throw boundaryError(decoded.error);
    return decoded.value;
  });
  await runTimerMethod(self, name, args, deps, fired);
}

/** Run a timer's handler, already in its place in the queue. */
export async function runTimerMethod(self: object, name: string, args: readonly unknown[], deps: unknown, fired: FiredTimer): Promise<void> {
  const method = (self as Record<string, (...a: unknown[]) => Promise<unknown>>)[timerMethod(name)];
  await Reflect.apply(method, self, [...args, deps, fired]);
}

/** Put a pending timer off until `due`, or do nothing when it is no longer the one pending. Returns its new key. */
async function moveTimer(storage: DurableObjectStorage, timer: DueTimer, due: number, attempts: number): Promise<string | undefined> {
  const to = dueKey(Math.ceil(due), timer.id);
  return storage.transaction(async (txn) => {
    const record = await stillPending(txn, timer);
    if (record === undefined) return undefined;
    await writeAll(txn, new Set([timer.key]), new Map<string, unknown>([[to, { ...timer.entry, a: attempts }], [TIMER_ID_PREFIX + timer.id, to]]));
    await settleSchedule(txn, record);
    return to;
  });
}

/** Remove a pending timer. `false`: it is no longer the one pending. */
async function dropTimer(storage: DurableObjectStorage, timer: Pick<DueTimer, "key" | "id">): Promise<boolean> {
  return storage.transaction(async (txn) => {
    const before = await stillPending(txn, timer);
    if (before === undefined) return false;
    const record: ScheduleRecord = { ...before, n: before.n - 1 };
    await txn.delete([timer.key, TIMER_ID_PREFIX + timer.id]);
    await txn.put(SCHEDULE_KEY, record);
    await settleSchedule(txn, record);
    return true;
  });
}

async function abandon(storage: DurableObjectStorage, timer: Pick<DueTimer, "key" | "id">, label: string): Promise<void> {
  // The agent and the timer, never the key or the payload.
  if (await dropTimer(storage, timer)) globalThis.console.error(`TimerAbandoned ${label}`, { attempts: TIMER_ATTEMPTS });
}

async function stillPending(txn: DurableObjectTransaction, timer: Pick<DueTimer, "key" | "id">): Promise<ScheduleRecord | undefined> {
  if ((await txn.get<string>(TIMER_ID_PREFIX + timer.id)) !== timer.key) return undefined;
  return readSchedule(txn);
}

/** The earliest pending timer of an instance: when it is due. For a test harness, which has no alarm. */
export async function nextDue(storage: DurableObjectStorage): Promise<number | undefined> {
  const first = [...(await storage.list({ prefix: DUE_PREFIX, limit: 1 })).keys()][0];
  return first === undefined ? undefined : dueOf(first);
}

// #1653: the `__` aliases emitted code imports.
export { timerAlarm as __bynkTimerAlarm, newTimers as __newTimers };
export type { FiredTimer as __FiredTimer, TimerStage as __TimerStage };
