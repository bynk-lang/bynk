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
import { STORAGE_BATCH_LIMIT, type DurableObjectStorage, type DurableObjectTransaction } from "./storage.ts";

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
 * deliver). When there are rows and no alarm is set, sets the alarm in the same closure, so a crash
 * between the commit and the flush leaves a row and an alarm, never a row alone.
 */
export async function writeOutbox(
  txn: DurableObjectTransaction,
  storage: OutboxStorage,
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
  if ((await storage.getAlarm()) === null) await storage.setAlarm(now() + OUTBOX_ALARM_DELAY_MS);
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

const flushing = new WeakSet<object>();

/**
 * Flush the outbox: send each row to the subscriber queues it has not reached, delete a row once every
 * queue has it, and loop until a listing finds no sendable row (so a row committed while it ran is taken). At most one flush runs per instance: a
 * caller that finds one running leaves the new rows to its next pass (the alarm a commit set covers
 * the rest). Never throws: a failure keeps the row and sets the alarm to try again, later and later.
 */
export async function flushOutbox(storage: OutboxStorage, env: unknown, options: FlushOptions = {}): Promise<FlushResult> {
  const guard = options.guard ?? storage;
  if (flushing.has(guard)) return { skipped: true, delivered: 0, remaining: 0 };
  flushing.add(guard);
  const report = options.report ?? ((message: string, detail: unknown) => globalThis.console.error(message, detail));
  const now = options.now ?? Date.now;
  let delivered = 0;
  let remaining = 0;
  try {
    for (;;) {
      const listed = await storage.list<unknown>({ prefix: OUTBOX_PREFIX, limit: OUTBOX_PASS_LIMIT });
      const pass: Array<{ key: string; event: SendableEvent; sent: readonly string[] }> = [];
      let unreadable = 0;
      for (const [key, raw] of listed) {
        const row = readOutboxRow(raw);
        if (row === undefined) unreadable += 1;
        else pass.push({ key, ...row });
      }
      if (pass.length === 0) {
        remaining = unreadable;
        break;
      }
      const sentOf = new Map(pass.map((r) => [r.event, new Set(r.sent)]));
      const { reached, failures } = await deliverEvents(env, pass.map((r) => r.event), {
        now: options.now,
        sleep: options.sleep,
        alreadySent: (event, binding) => sentOf.get(event)?.has(binding) === true,
      });
      let failed = 0;
      for (const r of pass) {
        const now_ = reached.get(r.event) ?? [];
        const sent = new Set([...r.sent, ...now_]);
        const complete = routesOf(env, r.event).every((route) => sent.has(route.binding));
        if (await settleRow(storage, r.key, complete, [...sent])) delivered += complete ? 1 : 0;
        if (!complete) failed += 1;
      }
      if (failed > 0 || failures.length > 0) {
        remaining = failed + unreadable;
        report("EventSend outbox flush incomplete", { failed, errors: failures.map(String) });
        break;
      }
    }
    await settleAlarm(storage, remaining, now());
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

/** No rows left: the alarm goes. Rows left (a failure): the alarm waits, longer the longer the oldest row has waited. */
async function settleAlarm(storage: OutboxStorage, remaining: number, now: number): Promise<void> {
  if (remaining === 0) {
    await storage.deleteAlarm();
    return;
  }
  const oldest = [...(await storage.list<OutboxRow>({ prefix: OUTBOX_PREFIX, limit: 1 })).values()][0];
  const waited = oldest?.envelope?.emittedAt === undefined ? 0 : Math.max(0, now - oldest.envelope.emittedAt);
  const delay = Math.min(OUTBOX_ALARM_MAX_DELAY_MS, Math.max(OUTBOX_ALARM_DELAY_MS, Math.floor(waited / 2)));
  await storage.setAlarm(now + delay);
}
