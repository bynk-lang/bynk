// The one Durable Object alarm of an agent's instance, and the only code that sets or deletes it
// (#5733, `design/tracks/agent-alarms.md` section 5.2). A Durable Object has a single alarm, and it has
// two users: the event outbox (`outbox.ts`), which wants its rows flushed, and the agent's timers
// (`timers.ts`), which want to fire. Each says what it wants here, in the transaction that changed its
// own rows, so the alarm commits or rolls back with them and neither user can cancel the other's wake.
//
// An instance that has scheduled a timer has a **schedule record** (key `t`). It holds when the outbox
// next wants a flush, and the platform's alarm is then the earlier of that and the earliest pending
// timer. An instance that never scheduled one has no record, and the platform's alarm is itself the
// record of when the outbox wants a flush: nothing more is stored for it.

import type { DurableObjectStorage, DurableObjectTransaction } from "./storage.ts";

/** The schedule record's key. Its format, like every key under `t/`, is stored data and permanent. */
export const SCHEDULE_KEY = "t";

/** The prefix of the pending timers, in the order they are due: `t/d/<due, 16 digits>/<name>/<payload>`. */
export const DUE_PREFIX = "t/d/";

/** The version of the schedule record, and of each pending timer's entry, this runtime writes. */
export const SCHEDULE_VERSION = 1;

/** How often a timer the live build cannot run (a newer build scheduled it) is looked at again. */
export const TIMER_UNKNOWN_MS = 60 * 60 * 1000;

/** What an instance with timers stores about them as a whole. A field a later runtime added is kept. */
export interface ScheduleRecord {
  readonly v: number;
  /** How many timers are pending. */
  readonly n: number;
  /** The instance's key, encoded: an alarm has no caller to send it. */
  readonly k: unknown;
  /** When the outbox next wants a flush, in wall-clock milliseconds; absent when it wants none. */
  readonly f?: number;
}

export async function readSchedule(from: Pick<DurableObjectTransaction, "get">): Promise<ScheduleRecord | undefined> {
  return from.get<ScheduleRecord>(SCHEDULE_KEY);
}

/** When a pending timer's key says it is due. */
export function dueOf(key: string): number {
  return Number(key.slice(DUE_PREFIX.length, DUE_PREFIX.length + 16));
}

/**
 * Set the platform's alarm to the earlier of the earliest pending timer and the outbox's next flush, or
 * delete it when there is neither. `notBefore` holds back a wake that has just looked and could not do
 * what is due (a busy instance, a flush already running), so it does not wake again at once.
 * `timersNotBefore` holds back the timers alone.
 */
export async function settleSchedule(txn: DurableObjectTransaction, record: ScheduleRecord, notBefore = 0, timersNotBefore = 0): Promise<void> {
  const first = [...(await txn.list({ prefix: DUE_PREFIX, limit: 1 })).keys()][0];
  const wants = [first === undefined ? undefined : Math.max(timersNotBefore, dueOf(first)), record.f].filter((t): t is number => t !== undefined);
  const set = await txn.getAlarm();
  if (wants.length === 0) {
    if (set !== null) await txn.deleteAlarm();
    return;
  }
  const at = Math.max(notBefore, Math.min(...wants));
  if (set !== at) await txn.setAlarm(at);
}

/**
 * Set an instance's alarm to what its schedule wants. A build in which the agent had no timers may have
 * been live in between (a rollback): the platform then gave the alarm up, or `holdTimers` put it off.
 */
export async function restoreAlarm(storage: DurableObjectStorage): Promise<void> {
  if ((await readSchedule(storage)) === undefined) return;
  await storage.transaction(async (txn) => {
    const record = await readSchedule(txn);
    if (record !== undefined) await settleSchedule(txn, record);
  });
}

/**
 * The end of a wake in a build whose agent has no timers. Any the instance has pending are a newer
 * build's: nothing here will run them, so one that is due must not wake the object again at once (#5749).
 */
export async function holdTimers(storage: DurableObjectStorage, now: number): Promise<void> {
  if ((await readSchedule(storage)) === undefined) return;
  await storage.transaction(async (txn) => {
    const record = await readSchedule(txn);
    if (record !== undefined) await settleSchedule(txn, record, 0, now + TIMER_UNKNOWN_MS);
  });
}

/** Record when the outbox wants a flush (`undefined`: not at all) in an instance with a schedule record. */
async function recordFlush(txn: DurableObjectTransaction, record: ScheduleRecord, at: number | undefined): Promise<void> {
  const { f: _was, ...rest } = record;
  const next: ScheduleRecord = at === undefined ? rest : { ...rest, f: at };
  if (record.f !== at) await txn.put(SCHEDULE_KEY, next);
  await settleSchedule(txn, next);
}

/**
 * A commit wrote outbox rows: they want a flush at `at`. A flush already waiting is left where it is,
 * whether an earlier commit asked for it or a failed flush put it off, so a busy instance neither
 * postpones its flush for ever nor cuts a backoff short.
 */
export async function wantFlush(txn: DurableObjectTransaction, at: number): Promise<void> {
  const record = await readSchedule(txn);
  if (record === undefined) {
    if ((await txn.getAlarm()) === null) await txn.setAlarm(at);
    return;
  }
  if (record.f === undefined) await recordFlush(txn, record, at);
}

/** A flush left rows behind: the next one waits until `at`, whenever it was wanted before. */
export async function postponeFlush(txn: DurableObjectTransaction, at: number): Promise<void> {
  const record = await readSchedule(txn);
  if (record === undefined) await txn.setAlarm(at);
  else await recordFlush(txn, record, at);
}

/**
 * The outbox is empty, as the caller has just seen in this same transaction, so it wants no flush. The
 * alarm goes, unless a pending timer still wants it.
 */
export async function deleteAlarmWhenIdle(txn: DurableObjectTransaction): Promise<void> {
  const record = await readSchedule(txn);
  if (record === undefined) await txn.deleteAlarm();
  else await recordFlush(txn, record, undefined);
}

/**
 * An erase that must keep outbox rows deletes the schedule with everything else: the alarm is the
 * outbox's alone again, where its flush was waiting, or unset for `wantFlush` to set.
 */
export async function dropSchedule(txn: DurableObjectTransaction): Promise<void> {
  const record = await readSchedule(txn);
  if (record === undefined) return;
  await txn.delete(SCHEDULE_KEY);
  if (record.f === undefined) await txn.deleteAlarm();
  else await txn.setAlarm(record.f);
}

/**
 * The flush an instance's outbox was waiting for when its first timer is scheduled: until then the
 * platform's alarm is the only record of it. Rows with no alarm to go by want a flush now.
 */
export async function flushBeforeSchedule(txn: DurableObjectTransaction, outboxPrefix: string, now: number): Promise<number | undefined> {
  if ((await txn.list({ prefix: outboxPrefix, limit: 1 })).size === 0) return undefined;
  return (await txn.getAlarm()) ?? now;
}

/** A wake is about to run timers: if it is cut short, the platform wakes the object again at `at`. */
export async function guardWake(txn: DurableObjectTransaction, at: number): Promise<void> {
  await txn.setAlarm(at);
}

