// The one Durable Object alarm of an agent's instance, and the only code that sets or deletes it
// (#5733, `design/tracks/agent-alarms.md` section 5.2). A Durable Object has a single alarm, so two
// users that each set it would cancel one another. A user says what it wants here, in the transaction
// that changed its own rows, and the alarm commits or rolls back with them.
//
// The outbox (`outbox.ts`) is the only user today, so the platform's alarm is itself the record of when
// the outbox wants a flush: nothing more is stored. Timers join it here.

import type { DurableObjectTransaction } from "./storage.ts";

/**
 * A commit wrote outbox rows: they want a flush at `at`. A flush already waiting is left where it is,
 * whether an earlier commit asked for it or a failed flush put it off, so a busy instance neither
 * postpones its flush for ever nor cuts a backoff short.
 */
export async function wantFlush(txn: DurableObjectTransaction, at: number): Promise<void> {
  if ((await txn.getAlarm()) === null) await txn.setAlarm(at);
}

/** A flush left rows behind: the next one waits until `at`, whenever it was wanted before. */
export async function postponeFlush(txn: DurableObjectTransaction, at: number): Promise<void> {
  await txn.setAlarm(at);
}

/**
 * The outbox is empty, as the caller has just seen in this same transaction, so it wants no flush. With
 * no other user of the alarm, the alarm goes.
 */
export async function deleteAlarmWhenIdle(txn: DurableObjectTransaction): Promise<void> {
  await txn.deleteAlarm();
}

