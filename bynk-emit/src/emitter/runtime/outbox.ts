// Durable event delivery slice 5a (#3898, `design/tracks/durable-event-delivery.md` D1): an agent's
// outbox. An emitting agent commit writes one row per emission, in the same storage transaction as
// its state, and a flush after the reply sends each row to the subscriber queues and deletes it. The
// rows make a committed emission survive a crash between the commit and the send; the Durable Object
// alarm is the backstop that flushes what a crash or a failed send left. This module is the outbox
// itself (rows, flush, alarm); the commit and the alarm entry call it from slice 5b.
//
// Row key `o/<emittedAt, 16 digits>-<eventId>`: outside every prefix `entries.ts` uses (`m/`, `s/`,
// `l/`, `i/`, `x/`, `c/`, `"state"`), sorted by emission time, and unique, so a commit writes one
// `put` per emission with no read. Row value `{ v, type, payload, envelope, sent }`: the emission,
// and the subscriber queues (producer bindings) it has already reached. The row format is versioned
// and is part of the stored-data promise: a later runtime flushes every earlier row version.

import { deliverEvents, routesOf, type SendableEvent, type SendOptions } from "./event_send.ts";
import { STORAGE_BATCH_LIMIT, type DurableObjectState, type DurableObjectStorage, type DurableObjectTransaction } from "./storage.ts";

/** The key prefix of every outbox row. */
export const OUTBOX_PREFIX = "o/";

/** The version of the row this runtime writes. */
export const OUTBOX_ROW_VERSION = 1;

/** The alarm set with a commit's rows: far enough ahead that a flush that works deletes it first. */
export const OUTBOX_ALARM_DELAY_MS = 30_000;

/** The longest wait between two flush attempts of a row that keeps failing. */
export const OUTBOX_ALARM_MAX_DELAY_MS = 60 * 60 * 1000;

/** The most rows one flush pass reads. */
export const OUTBOX_PASS_LIMIT = 100;

/** The marker an erase leaves while outbox rows it could not deliver at once are still stored (#3898 slice 5c). */
export const ERASING_KEY = "e";

/** The Durable Object storage with its alarm: what the outbox needs of a real object's storage. */
export interface OutboxStorage extends DurableObjectStorage {
  getAlarm(): Promise<number | null>;
  setAlarm(scheduledTime: number): Promise<void>;
  deleteAlarm(): Promise<void>;
}

export interface OutboxRow {
  readonly v: number;
  readonly type: string;
  readonly payload: unknown;
  readonly envelope: SendableEvent["envelope"];
  /** The producer bindings of the subscriber queues this emission has already reached. */
  readonly sent: readonly string[];
}

/** The key of `event`'s row. The 16 digits hold an emission time far past the year 2200. */
export function outboxKey(event: SendableEvent): string {
  const at = Math.max(0, Math.floor(event.envelope.emittedAt));
  return `${OUTBOX_PREFIX}${String(at).padStart(16, "0")}-${event.envelope.eventId}`;
}

/** The row an emission is written as. */
export function outboxRow(event: SendableEvent): OutboxRow {
  return { v: OUTBOX_ROW_VERSION, type: event.type, payload: event.payload, envelope: event.envelope, sent: [] };
}

/**
 * Read a stored row, or `undefined` for one this runtime cannot read: a version newer than its own.
 * A row an earlier runtime wrote (no `sent`, which version 1 added no later than its first write) reads
 * as nothing sent yet. An unreadable row stays stored, for the runtime that can.
 */
export function readOutboxRow(raw: unknown): { readonly event: SendableEvent; readonly sent: readonly string[] } | undefined {
  if (raw === null || typeof raw !== "object") return undefined;
  const row = raw as Partial<OutboxRow>;
  if (typeof row.v !== "number" || row.v < 1 || row.v > OUTBOX_ROW_VERSION) return undefined;
  if (typeof row.type !== "string" || row.envelope === undefined || row.envelope === null) return undefined;
  return {
    event: { type: row.type, payload: row.payload, envelope: row.envelope },
    sent: Array.isArray(row.sent) ? row.sent.filter((b): b is string => typeof b === "string") : [],
  };
}

/**
 * Write the rows of `events`, inside the commit's transaction: only an emission with at least one
 * subscriber queue in `env`'s routing table has one (an event nobody subscribes to has nothing to
 * deliver). When there are rows and no alarm is set, sets the alarm through the same transaction, so a
 * crash between the commit and the flush leaves a row and an alarm, never a row alone, and a rolled-back
 * commit leaves neither.
 */
export async function writeOutbox(
  txn: DurableObjectTransaction,
  env: unknown,
  events: readonly SendableEvent[],
  now: () => number = Date.now,
): Promise<number> {
  const rows: Record<string, OutboxRow> = {};
  for (const event of events) if (routesOf(env, event).length > 0) rows[outboxKey(event)] = outboxRow(event);
  const keys = Object.keys(rows);
  if (keys.length === 0) return 0;
  for (let i = 0; i < keys.length; i += STORAGE_BATCH_LIMIT) {
    const batch: Record<string, OutboxRow> = {};
    for (const key of keys.slice(i, i + STORAGE_BATCH_LIMIT)) batch[key] = rows[key];
    await txn.put(batch);
  }
  if ((await txn.getAlarm()) === null) await txn.setAlarm(now() + OUTBOX_ALARM_DELAY_MS);
  return keys.length;
}

/** What a flush did. */
export interface FlushResult {
  /** `true` when another flush of this instance was running, so this one did nothing. */
  readonly skipped: boolean;
  readonly delivered: number;
  /** Rows still stored after this flush (failed sends, or rows of a newer version). */
  readonly remaining: number;
}

export interface FlushOptions extends SendOptions {
  /** What identifies this flush's instance for the single-flight rule: the storage, unless a test says another isolate. */
  readonly guard?: object;
  /** Where a failed flush's error is reported: the console, unless a test supplies one. */
  readonly report?: (message: string, detail: unknown) => void;
}

/** Per instance: a flush is running, and whether a caller was turned away while it ran. */
const flushing = new WeakMap<object, { rerun: boolean }>();

/**
 * Flush the outbox: send each row to the subscriber queues it has not reached, delete a row once every
 * queue has it. A flush is a sweep of the outbox page by page, from a cursor, so a row that fails (one
 * queue down, a key missing) or that this runtime cannot read does not hold up the rows behind it; it
 * ends when a page comes back short. A sweep that failed nothing runs again, so a row committed while
 * it ran is taken; one that failed something stops, and the alarm tries again, later and later.
 *
 * At most one flush runs per instance. A caller that finds one running leaves a mark, and the running
 * flush goes round again before it settles the alarm, so a row committed between its last listing and
 * its alarm delete is not left without either. Never throws.
 */
export async function flushOutbox(storage: OutboxStorage, env: unknown, options: FlushOptions = {}): Promise<FlushResult> {
  const guard = options.guard ?? storage;
  const running = flushing.get(guard);
  if (running !== undefined) {
    running.rerun = true;
    return { skipped: true, delivered: 0, remaining: 0 };
  }
  const state = { rerun: false };
  flushing.set(guard, state);
  const report = (message: string, detail: unknown): void => {
    try {
      (options.report ?? ((m: string, d: unknown) => globalThis.console.error(m, d)))(message, detail);
    } catch {
      // A reporter that throws must not break the promise that a flush never does.
    }
  };
  const now = options.now ?? Date.now;
  let delivered = 0;
  let remaining = 0;
  try {
    do {
      state.rerun = false;
      for (;;) {
        const sweep = await sweepOutbox(storage, env, options, report);
        delivered += sweep.delivered;
        remaining = sweep.remaining;
        if (remaining > 0 || sweep.delivered === 0) break;
      }
      await settleAlarm(storage, remaining, now());
    } while (state.rerun);
  } catch (e) {
    // A flush that threw (a storage fault) leaves its rows and its alarm: the next alarm tries again.
    report("EventSend outbox flush failed", String(e));
    try {
      await storage.setAlarm(now() + OUTBOX_ALARM_DELAY_MS);
    } catch {
      // Nothing more to do: the alarm set with the rows is still there unless it already fired.
    }
    remaining = Math.max(remaining, 1);
  } finally {
    flushing.delete(guard);
  }
  return { skipped: false, delivered, remaining };
}

/** One sweep of every page of the outbox, in key order, from a cursor: what it delivered and what it left. */
async function sweepOutbox(
  storage: OutboxStorage,
  env: unknown,
  options: FlushOptions,
  report: (message: string, detail: unknown) => void,
): Promise<{ delivered: number; remaining: number }> {
  let delivered = 0;
  let remaining = 0;
  let after: string | undefined;
  for (;;) {
    const listed = await storage.list<unknown>({ prefix: OUTBOX_PREFIX, limit: OUTBOX_PASS_LIMIT, ...(after === undefined ? {} : { startAfter: after }) });
    const pass: Array<{ key: string; event: SendableEvent; sent: readonly string[] }> = [];
    for (const [key, raw] of listed) {
      after = key;
      const row = readOutboxRow(raw);
      if (row === undefined) remaining += 1;
      else pass.push({ key, ...row });
    }
    if (pass.length > 0) {
      const sentOf = new Map(pass.map((r) => [r.event, new Set(r.sent)]));
      const { reached, failures } = await deliverEvents(env, pass.map((r) => r.event), {
        now: options.now,
        sleep: options.sleep,
        alreadySent: (event, binding) => sentOf.get(event)?.has(binding) === true,
      });
      let failed = 0;
      for (const r of pass) {
        const sent = new Set([...r.sent, ...(reached.get(r.event) ?? [])]);
        const complete = routesOf(env, r.event).every((route) => sent.has(route.binding));
        if (await settleRow(storage, r.key, complete, [...sent]) && complete) delivered += 1;
        if (!complete) failed += 1;
      }
      remaining += failed;
      if (failures.length > 0) report("EventSend outbox flush incomplete", { failed, errors: failures.map(String) });
    }
    if (listed.size < OUTBOX_PASS_LIMIT) return { delivered, remaining };
  }
}

/**
 * One row's bookkeeping, conditional on the row still being there: a second flush in another isolate
 * (which the single-flight flag does not reach) may have sent and deleted it, and writing `sent` back
 * would resurrect it. A resurrected row would only resend (the subscriber's claim absorbs it), but it
 * would never end. Returns whether the row was this call's to settle.
 */
async function settleRow(storage: OutboxStorage, key: string, complete: boolean, sent: readonly string[]): Promise<boolean> {
  return storage.transaction(async (txn) => {
    const stored = await txn.get<OutboxRow>(key);
    if (stored === undefined) return false;
    if (complete) await txn.delete(key);
    else await txn.put(key, { ...stored, sent });
    return true;
  });
}

/**
 * The emptiness check and the delete are one transaction: a handler committing a row while this flush
 * ran (the object takes the next request while a flush runs after a reply) sees the alarm still set and
 * sets none, so a delete that did not look in the same transaction could leave that row with no alarm.
 */
async function deleteAlarmIfEmpty(storage: OutboxStorage): Promise<void> {
  await storage.transaction(async (txn) => {
    if ((await txn.list({ prefix: OUTBOX_PREFIX, limit: 1 })).size > 0) return;
    await txn.deleteAlarm();
    // The last row of an erased instance is delivered: the erase is complete, and its marker goes with the alarm.
    if ((await txn.get(ERASING_KEY)) !== undefined) await txn.delete(ERASING_KEY);
  });
}

/** No rows left: the alarm goes. Rows left (a failure): the alarm waits, longer the longer the oldest row has waited. */
async function settleAlarm(storage: OutboxStorage, remaining: number, now: number): Promise<void> {
  if (remaining === 0) {
    await deleteAlarmIfEmpty(storage);
    return;
  }
  const oldest = [...(await storage.list<OutboxRow>({ prefix: OUTBOX_PREFIX, limit: 1 })).values()][0];
  const waited = oldest?.envelope?.emittedAt === undefined ? 0 : Math.max(0, now - oldest.envelope.emittedAt);
  const delay = Math.min(OUTBOX_ALARM_MAX_DELAY_MS, Math.max(OUTBOX_ALARM_DELAY_MS, Math.floor(waited / 2)));
  await storage.setAlarm(now + delay);
}

// ---- The agent's side of the outbox: a handler's emissions for its commit, and the flush after it.

/** What a handler hands to its commit: the Worker's `env` (the routing table) and the buffered emissions. */
export interface OutboxStage {
  readonly env: unknown;
  readonly events: readonly SendableEvent[];
}

/**
 * The handler's emissions, passed to `commitState` and from it to `commitStored`, whose transaction
 * writes their rows. It is an argument, never state kept on the instance, so a commit that throws
 * before it reaches the write leaves nothing behind for the next commit to write.
 */
export function outboxStage(env: unknown, events: readonly SendableEvent[]): OutboxStage {
  return { env, events };
}

/** What `commitStored` runs inside its transaction, or nothing for a commit that carries no emissions. */
export function outboxWriter(stage: OutboxStage | undefined): ((txn: DurableObjectTransaction) => Promise<void>) | undefined {
  if (stage === undefined) return undefined;
  return async (txn) => {
    await writeOutbox(txn, stage.env, stage.events);
  };
}

/**
 * The commit of a handler that erased an agent with an outbox (#3898 slice 5c). With no outbox row
 * stored and none in this commit's emissions it is a plain `deleteAll()`. Otherwise it is the first of
 * two phases, in one transaction: every key that is not an outbox row goes (the instance's state is
 * gone as of this commit, in batches of at most 128 keys per call), the erasing handler's own emissions
 * are written as rows with the alarm, and the marker `e` is put. The second phase is the flush that
 * finds the outbox empty (`deleteAlarmIfEmpty`): it removes the alarm and the marker, leaving the
 * storage empty. A plain `deleteAll()` would take undelivered rows with it, and the events they hold
 * would be lost; the rows still hold their payloads until delivered, which at-least-once delivery
 * needs. A transaction too large for the platform rejects, and the erase fails with it: it is never
 * made logical-only.
 */
export async function eraseInstance(storage: DurableObjectStorage, stage: OutboxStage): Promise<void> {
  const emits = stage.events.some((event) => routesOf(stage.env, event).length > 0);
  if (!emits && (await storage.list({ prefix: OUTBOX_PREFIX, limit: 1 })).size === 0) {
    await storage.deleteAll();
    return;
  }
  await storage.transaction(async (txn) => {
    let after: string | undefined;
    for (;;) {
      const page = await txn.list({ limit: STORAGE_BATCH_LIMIT, ...(after === undefined ? {} : { startAfter: after }) });
      const doomed: string[] = [];
      for (const key of page.keys()) {
        after = key;
        if (!key.startsWith(OUTBOX_PREFIX) && key !== ERASING_KEY) doomed.push(key);
      }
      if (doomed.length > 0) await txn.delete(doomed);
      if (page.size < STORAGE_BATCH_LIMIT) break;
    }
    await writeOutbox(txn, stage.env, stage.events);
    await txn.put(ERASING_KEY, { v: 1 });
    if ((await txn.getAlarm()) === null) await txn.setAlarm(Date.now() + OUTBOX_ALARM_DELAY_MS);
  });
}

/**
 * A handler that emits but writes no state: its rows go in a transaction of their own, before the
 * flush. There is no earlier commit of its own to be atomic with; a handler that commits state
 * through `commitStored` has its rows in that transaction instead.
 */
export async function commitOutbox(storage: DurableObjectStorage, env: unknown, events: readonly SendableEvent[]): Promise<void> {
  if (events.length === 0) return;
  await storage.transaction((txn) => writeOutbox(txn, env, events));
}

/**
 * The flush an agent's handler runs after its commit. With `events` it sends only the rows that handler
 * just committed (the keys are known), so a backlog behind a down queue is not re-sent, and waited
 * for, by every emitting request: older rows are left to the alarm, which backs off. Without `events`
 * it is the full sweep the alarm runs.
 */
export async function flushAgentOutbox(storage: DurableObjectStorage, env: unknown, events?: readonly SendableEvent[]): Promise<FlushResult> {
  if (events === undefined) {
    const result = await flushOutbox(storage as OutboxStorage, env);
    if (!result.skipped) return result;
    // Turned away because another flush of this instance is running (the alarm's, or one after a reply): it
    // knows nothing of what is left, so the wake's report counts the stored rows instead of saying none.
    const left = (await storage.list({ prefix: OUTBOX_PREFIX })).size;
    return { ...result, remaining: left };
  }
  return flushRows(storage as OutboxStorage, env, events);
}

/**
 * An agent handler's flush, after its reply (#4750): returns at once, and the flush of the rows the
 * handler just committed runs on a later turn of the event loop, so the reply is not held for the
 * send or for each row's settle. The state's `waitUntil` keeps the object running for it. A flush
 * cut short is no loss: the rows and the alarm were committed with the state, and the alarm
 * delivers what is left. Never rejects.
 */
export function flushAfterReply(state: DurableObjectState, env: unknown, events: readonly SendableEvent[]): void {
  const task = new Promise<void>((resolve) => globalThis.setTimeout(resolve, 0))
    .then(() => flushAgentOutbox(state.storage, env, events))
    .then(
      () => undefined,
      () => undefined,
    );
  try {
    state.waitUntil?.(task);
  } catch {
    // A state that refuses `waitUntil` cannot undo the flush; the alarm covers a cut-short one.
  }
}

/** Send the rows of `events` only; the alarm stays while any row is left, and goes when the outbox is empty. */
async function flushRows(storage: OutboxStorage, env: unknown, events: readonly SendableEvent[]): Promise<FlushResult> {
  const report = (message: string, detail: unknown): void => {
    try {
      globalThis.console.error(message, detail);
    } catch {
      // Reporting must not break the promise that a flush never throws.
    }
  };
  let delivered = 0;
  let remaining = 0;
  try {
    const keyed = events.filter((event) => routesOf(env, event).length > 0).map((event) => ({ event, key: outboxKey(event) }));
    for (let i = 0; i < keyed.length; i += STORAGE_BATCH_LIMIT) {
      const slice = keyed.slice(i, i + STORAGE_BATCH_LIMIT);
      const stored = await storage.get<unknown>(slice.map((k) => k.key));
      const pass: Array<{ key: string; event: SendableEvent; sent: readonly string[] }> = [];
      for (const { key } of slice) {
        const row = readOutboxRow(stored.get(key));
        // A row already gone was delivered by the alarm's flush; one this runtime cannot read stays.
        if (row !== undefined) pass.push({ key, ...row });
        else if (stored.has(key)) remaining += 1;
      }
      if (pass.length === 0) continue;
      const sentOf = new Map(pass.map((r) => [r.event, new Set(r.sent)]));
      const { reached, failures } = await deliverEvents(env, pass.map((r) => r.event), {
        alreadySent: (event, binding) => sentOf.get(event)?.has(binding) === true,
      });
      for (const r of pass) {
        const sent = new Set([...r.sent, ...(reached.get(r.event) ?? [])]);
        const complete = routesOf(env, r.event).every((route) => sent.has(route.binding));
        if ((await settleRow(storage, r.key, complete, [...sent])) && complete) delivered += 1;
        if (!complete) remaining += 1;
      }
      if (failures.length > 0) report("EventSend outbox flush incomplete", { errors: failures.map(String) });
    }
    // The alarm the commit set stays for a row left behind (or for older rows); it goes only with the last row.
    if (remaining === 0) await deleteAlarmIfEmpty(storage);
  } catch (e) {
    report("EventSend outbox flush failed", String(e));
    remaining = Math.max(remaining, 1);
  }
  return { skipped: false, delivered, remaining };
}

/**
 * An agent's Durable Object `alarm()`. The outbox owns the object's single alarm: `settleAlarm` deletes
 * it when the outbox is empty and moves it while rows remain. A later feature that schedules an agent's
 * own alarm (the agent alarms track, #3990) must share that one alarm, through a scheduler that
 * dispatches here for the outbox's due time and elsewhere for its own, so one never cancels the other.
 * Every emitted `alarm()` calls this function, the one place such a scheduler hooks in.
 */
export async function agentAlarm(storage: DurableObjectStorage, env: unknown): Promise<void> {
  await flushAgentOutbox(storage, env);
}

// #1653: the `__` aliases emitted code imports.
export { outboxStage as __bynkOutboxStage, commitOutbox as __bynkCommitOutbox, flushAgentOutbox as __bynkFlushOutbox, agentAlarm as __bynkAgentAlarm, flushAfterReply as __bynkFlushAfterReply };
export type { OutboxStage as __OutboxStage };
