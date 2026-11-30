import assert from "node:assert/strict";
import { test } from "node:test";

import type { EventRoute, SendableEvent } from "../src/event_send.ts";
import {
  OUTBOX_ALARM_DELAY_MS,
  OUTBOX_ALARM_MAX_DELAY_MS,
  OUTBOX_PREFIX,
  OUTBOX_ROW_VERSION,
  ERASING_KEY,
  eraseInstance,
  flushOutbox,
  outboxKey,
  outboxRow,
  readOutboxRow,
  writeOutbox,
  type OutboxStorage,
} from "../src/outbox.ts";
import { verifyQueueMessage } from "../src/queue_signing.ts";
import { commitStored } from "../src/entries.ts";
import { agentAlarm, commitOutbox, flushAfterReply, flushAgentOutbox, outboxStage } from "../src/outbox.ts";
import { InMemoryStorage, makeTestState, settleAfterReply } from "../src/storage.ts";
import { makeHibernatableTestState, webSocketQuiet } from "../src/testing/websocket.ts";

const A: EventRoute = { binding: "__BYNK_EVQ_A", queue: "bynk-ev-shop-ledger-onplaced-aaaaaaaa", context: "shop.ledger" };
const B: EventRoute = { binding: "__BYNK_EVQ_B", queue: "bynk-ev-shop-audit-onplaced-bbbbbbbb", context: "shop.audit" };
const NOW = 1_700_000_100_000;

function event(id: string, at = 1_700_000_000_000, type = "Placed"): SendableEvent {
  return { type, payload: { n: 1 }, envelope: { eventId: id, publisherId: "shop.orders", emittedAt: at, schemaVersion: 1 } };
}

/** A producer that can be made to fail and to wait, recording the event ids it was sent. */
function producer() {
  const sent: string[] = [];
  const bodies: unknown[] = [];
  const state = { fail: false, gate: undefined as Promise<void> | undefined, calls: 0 };
  return {
    sent,
    bodies,
    state,
    async sendBatch(messages: Iterable<{ body: unknown }>) {
      state.calls += 1;
      if (state.gate !== undefined) await state.gate;
      if (state.fail) throw new Error("queue unavailable");
      for (const m of messages) {
        sent.push((m.body as { bynk: { id: string } }).bynk.id);
        bodies.push(m.body);
      }
    },
    send() {
      return Promise.resolve();
    },
  };
}

function world(routes: readonly EventRoute[] = [A, B]) {
  const qa = producer();
  const qb = producer();
  const env = {
    BYNK_CALL_TO_SHOP__LEDGER: "key-ledger",
    BYNK_CALL_TO_SHOP__AUDIT: "key-audit",
    __BYNK_EVQ_A: qa,
    __BYNK_EVQ_B: qb,
    __BYNK_EVENT_ROUTES: JSON.stringify({ "shop.orders": { Placed: routes } }),
  };
  const storage = new InMemoryStorage();
  return { qa, qb, env, storage };
}

const noSleep = async () => undefined;

/** Wait until `condition` holds (polling the event loop), so a test does not depend on how fast a runner is. */
async function until(condition: () => boolean): Promise<void> {
  for (let i = 0; i < 2_000 && !condition(); i++) await new Promise((resolve) => setImmediate(resolve));
  assert.ok(condition(), "the awaited state was reached");
}
const opts = { now: () => NOW, sleep: noSleep, report: () => undefined };

async function commit(storage: InMemoryStorage, env: unknown, events: SendableEvent[], now = () => NOW) {
  return storage.transaction((txn) => writeOutbox(txn, env, events, now));
}

const rows = async (storage: InMemoryStorage) => [...(await storage.list<{ sent: string[] }>({ prefix: OUTBOX_PREFIX })).entries()];

test("a commit writes one row per emission with a subscriber, and sets the alarm with them", async () => {
  const { env, storage } = world();
  const n = await commit(storage, env, [event("e-1"), event("e-2"), event("e-3", 1, "Unsubscribed")]);
  assert.equal(n, 2, "an event nobody subscribes to has no row");
  const all = await rows(storage);
  assert.deepEqual(all.map(([k]) => k), [outboxKey(event("e-1")), outboxKey(event("e-2"))]);
  assert.deepEqual(all[0][1], outboxRow(event("e-1")));
  assert.equal(await storage.getAlarm(), NOW + OUTBOX_ALARM_DELAY_MS);
});

test("a commit that emits nothing writes no row and no alarm; a later commit does not move an alarm already set", async () => {
  const { env, storage } = world();
  assert.equal(await commit(storage, env, []), 0);
  assert.equal(await storage.getAlarm(), null);
  await commit(storage, env, [event("e-1")], () => NOW);
  await commit(storage, env, [event("e-2")], () => NOW + 5_000);
  assert.equal(await storage.getAlarm(), NOW + OUTBOX_ALARM_DELAY_MS, "the first alarm stays");
});

test("a rolled-back commit leaves no row", async () => {
  const { env, storage } = world();
  await assert.rejects(
    storage.transaction(async (txn) => {
      await writeOutbox(txn, env, [event("e-1")], () => NOW);
      throw new Error("invariant violated");
    }),
  );
  assert.equal((await rows(storage)).length, 0);
  assert.equal(await storage.getAlarm(), null, "and no alarm: the alarm is part of the transaction");
});

test("a crash after the commit and before the send: the alarm's flush delivers every row to every queue and clears the alarm", async () => {
  const { env, storage, qa, qb } = world();
  await commit(storage, env, [event("e-1"), event("e-2")]);
  // The isolate died here: nothing was sent. Only the stored rows and the alarm remain.
  assert.equal(qa.sent.length + qb.sent.length, 0);
  const result = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(result, { skipped: false, delivered: 2, remaining: 0 });
  assert.deepEqual(qa.sent, ["e-1", "e-2"]);
  assert.deepEqual(qb.sent, ["e-1", "e-2"]);
  assert.equal((await rows(storage)).length, 0);
  assert.equal(await storage.getAlarm(), null, "an emptying flush deletes the alarm");
});

test("a partial flush resends only the queues a row has not reached", async () => {
  const { env, storage, qa, qb } = world();
  await commit(storage, env, [event("e-1")]);
  qb.state.fail = true;
  const first = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(first, { skipped: false, delivered: 0, remaining: 1 });
  assert.deepEqual(qa.sent, ["e-1"]);
  assert.deepEqual((await rows(storage))[0][1].sent, ["__BYNK_EVQ_A"], "the row remembers the queue it reached");
  assert.ok((await storage.getAlarm()) !== null, "a failed flush leaves the alarm to try again");
  qb.state.fail = false;
  const second = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(second, { skipped: false, delivered: 1, remaining: 0 });
  assert.deepEqual(qa.sent, ["e-1"], "the first queue is not sent to again");
  assert.deepEqual(qb.sent, ["e-1"]);
  assert.equal((await rows(storage)).length, 0);
  assert.equal(await storage.getAlarm(), null);
});

test("a failing flush backs the alarm off with the age of its oldest row, up to an hour", async () => {
  const { env, storage, qa, qb } = world();
  await commit(storage, env, [event("e-1", NOW - 10 * 60_000)]);
  qa.state.fail = true;
  qb.state.fail = true;
  await flushOutbox(storage as OutboxStorage, env, opts);
  assert.equal(await storage.getAlarm(), NOW + 5 * 60_000, "half the row's age");
  const later = { ...opts, now: () => NOW + 24 * 60 * 60_000 };
  await flushOutbox(storage as OutboxStorage, env, later);
  assert.equal(await storage.getAlarm(), NOW + 24 * 60 * 60_000 + OUTBOX_ALARM_MAX_DELAY_MS);
  const fresh = world();
  await commit(fresh.storage, fresh.env, [event("e-9", NOW)]);
  fresh.qa.state.fail = true;
  await flushOutbox(fresh.storage as OutboxStorage, fresh.env, opts);
  assert.equal(await fresh.storage.getAlarm(), NOW + OUTBOX_ALARM_DELAY_MS, "never sooner than the first delay");
});

test("two overlapping flushes of one instance: the second does nothing, and the first takes a row committed meanwhile", async () => {
  const { env, storage, qa, qb } = world();
  await commit(storage, env, [event("e-1")]);
  let release!: () => void;
  qa.state.gate = new Promise<void>((resolve) => (release = resolve));
  const running = flushOutbox(storage as OutboxStorage, env, opts);
  await until(() => qa.state.calls > 0);
  const overlapping = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(overlapping, { skipped: true, delivered: 0, remaining: 0 });
  await commit(storage, env, [event("e-2", 1_700_000_000_001)]);
  qa.state.gate = undefined;
  release();
  const result = await running;
  assert.deepEqual(result, { skipped: false, delivered: 2, remaining: 0 }, "the running flush loops to the row committed meanwhile");
  assert.deepEqual([...qa.sent].sort(), ["e-1", "e-2"]);
  assert.deepEqual([...qb.sent].sort(), ["e-1", "e-2"]);
  assert.equal((await rows(storage)).length, 0);
});

test("two isolates flushing the same rows: a row the other deleted is not brought back, and a row it updated keeps its sent", async () => {
  const { env, storage, qa, qb } = world();
  await commit(storage, env, [event("e-1")]);
  // Isolate 1 starts, reads the row, and waits at its send to the first queue.
  let release!: () => void;
  qa.state.gate = new Promise<void>((resolve) => (release = resolve));
  qb.state.fail = true; // isolate 1 will reach only the first queue, and want to write `sent` back
  const one = flushOutbox(storage as OutboxStorage, env, { ...opts, guard: {} });
  await until(() => qa.state.calls > 0);
  // Isolate 2 (another guard, the same storage) completes the whole delivery and deletes the row.
  qa.state.gate = undefined;
  qb.state.fail = false;
  const two = await flushOutbox(storage as OutboxStorage, env, { ...opts, guard: {} });
  assert.equal(two.delivered, 1);
  assert.equal((await rows(storage)).length, 0);
  release();
  await one;
  assert.equal((await rows(storage)).length, 0, "isolate 1's bookkeeping found the row gone and wrote nothing");
});

test("a row an earlier runtime wrote (no `sent`) reads as nothing sent; a row of a newer version stays, unread", async () => {
  const { env, storage, qa, qb } = world();
  const old = outboxRow(event("e-old"));
  const { sent: _sent, ...withoutSent } = old;
  await storage.put(outboxKey(event("e-old")), withoutSent);
  await storage.put(`${OUTBOX_PREFIX}9999999999999999-future`, { ...old, v: OUTBOX_ROW_VERSION + 1 });
  assert.deepEqual(readOutboxRow(withoutSent)?.sent, []);
  assert.equal(readOutboxRow({ ...old, v: OUTBOX_ROW_VERSION + 1 }), undefined);
  assert.equal(readOutboxRow({ v: 0 }), undefined);
  const result = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(result, { skipped: false, delivered: 1, remaining: 1 });
  assert.deepEqual(qa.sent, ["e-old"]);
  assert.deepEqual(qb.sent, ["e-old"]);
  assert.deepEqual((await rows(storage)).map(([k]) => k), [`${OUTBOX_PREFIX}9999999999999999-future`], "the newer row is left for a runtime that reads it");
  assert.ok((await storage.getAlarm()) !== null, "and the alarm stays for it");
});

test("a row whose routes are gone (a redeploy removed every subscriber) is dropped, not kept for ever", async () => {
  const { env, storage } = world();
  await commit(storage, env, [event("e-1")]);
  const none = { ...env, __BYNK_EVENT_ROUTES: JSON.stringify({ "shop.orders": { Placed: [] } }) };
  assert.deepEqual(await flushOutbox(storage as OutboxStorage, none, opts), { skipped: false, delivered: 1, remaining: 0 });
  assert.equal((await rows(storage)).length, 0);
});

test("a flush past one listing's limit loops until the outbox is empty", async () => {
  const { env, storage, qa } = world([A]);
  const many = Array.from({ length: 130 }, (_, i) => event(`e-${i}`, 1_700_000_000_000 + i));
  await commit(storage, env, many);
  const result = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(result, { skipped: false, delivered: 130, remaining: 0 });
  assert.equal(qa.sent.length, 130);
});

test("a storage fault during a flush is reported, not thrown, and leaves the rows and an alarm", async () => {
  const { env, storage } = world();
  await commit(storage, env, [event("e-1")]);
  const broken = Object.create(storage) as InMemoryStorage;
  broken.list = async () => {
    throw new Error("storage unavailable");
  };
  const reports: unknown[] = [];
  const result = await flushOutbox(broken as OutboxStorage, env, { ...opts, report: (m, d) => void reports.push([m, d]) });
  assert.equal(result.remaining, 1);
  assert.equal(reports.length, 1);
  assert.equal((await rows(storage)).length, 1);
  assert.ok((await storage.getAlarm()) !== null);
});

test("deleteAll deletes the alarm, as on the compatibility date Bynk emits", async () => {
  const storage = new InMemoryStorage();
  await storage.setAlarm(5);
  await storage.deleteAll();
  assert.equal(await storage.getAlarm(), null);
});

test("a row key is fixed-width, so key order is emission-time order across a digit-count boundary", async () => {
  const { env, storage } = world([A]);
  const times = [999, 1_000, 9_999_999_999_999, 10_000_000_000_000, 1_700_000_000_000];
  await commit(storage, env, times.map((t, i) => event(`e-${i}`, t)));
  const keys = (await rows(storage)).map(([k]) => k);
  const expected = times
    .map((t, i) => ({ t, i }))
    .sort((a, b) => a.t - b.t)
    .map(({ i }) => outboxKey(event(`e-${i}`, times[i])));
  assert.deepEqual(keys, expected, "the storage lists keys lexicographically, and that is time order");
  assert.ok(keys.every((k) => k.length === keys[0].length), "every key has the same width");
});

test("a row stores the event, not a signed message: a resend is signed afresh with the same eventId and a new ts, and carries the stored event unchanged", async () => {
  const { env, storage, qa } = world([A]);
  await commit(storage, env, [event("e-1")]);
  const stored = (await rows(storage))[0][1] as unknown as { envelope: unknown; payload: unknown; type: string };
  assert.equal("bynk" in stored, false, "no signature is stored");
  // The first flush's send fails after the queue took nothing; the next runs a minute later.
  qa.state.fail = true;
  await flushOutbox(storage as OutboxStorage, env, { ...opts, now: () => NOW });
  qa.state.fail = false;
  await flushOutbox(storage as OutboxStorage, env, { ...opts, now: () => NOW + 60_000 });
  assert.equal(qa.bodies.length, 1);
  const keysFor = (from: string) => (from === "shop.orders" ? ["key-ledger"] : []);
  const verified = await verifyQueueMessage(qa.bodies[0], A.queue, keysFor);
  assert.ok(verified.ok);
  assert.equal(verified.id, "e-1");
  assert.equal(verified.ts, Math.floor((NOW + 60_000) / 1000), "signed when it is sent, not when it was emitted");
  assert.deepEqual(verified.body, event("e-1"), "the event is exactly what the commit stored");
});

test("a queue that is down does not hold up the rows past the first page: every row reaches the healthy queue", async () => {
  const { env, storage, qa, qb } = world();
  const many = Array.from({ length: 230 }, (_, i) => event(`e-${i}`, 1_700_000_000_000 + i));
  await commit(storage, env, many);
  qb.state.fail = true;
  const result = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(result, { skipped: false, delivered: 0, remaining: 230 });
  assert.equal(qa.sent.length, 230, "rows 101 and on reached the healthy queue too");
  assert.ok((await rows(storage)).every(([, row]) => row.sent.length === 1 && row.sent[0] === "__BYNK_EVQ_A"));
  qb.state.fail = false;
  const again = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(again, { skipped: false, delivered: 230, remaining: 0 });
  assert.equal(qa.sent.length, 230, "the healthy queue is not sent to again");
  assert.equal(qb.sent.length, 230);
});

test("a page of unreadable rows at the head does not strand the readable rows behind it", async () => {
  const { env, storage, qa, qb } = world();
  const future = outboxRow(event("x"));
  for (let i = 0; i < 105; i++) await storage.put(`${OUTBOX_PREFIX}000000000000${String(i).padStart(4, "0")}-future-${i}`, { ...future, v: OUTBOX_ROW_VERSION + 1 });
  await commit(storage, env, [event("e-1", 1_700_000_000_000)]);
  const result = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(result, { skipped: false, delivered: 1, remaining: 105 });
  assert.deepEqual(qa.sent, ["e-1"]);
  assert.deepEqual(qb.sent, ["e-1"]);
});

test("a row committed between a flush's last listing and its alarm delete is not left without a flush or an alarm", async () => {
  const { env, storage, qa } = world();
  await commit(storage, env, [event("e-1")]);
  const guard = {};
  let inner: unknown;
  let done = false;
  const wrapped = Object.create(storage) as InMemoryStorage;
  // The transaction that deletes the alarm only if the outbox is empty: a handler commits (the alarm still
  // exists, so it sets none) and its own flush finds this one running, just before it runs.
  wrapped.transaction = (async (closure: (txn: never) => Promise<unknown>) => {
    if (!done && closure.toString().includes("deleteAlarm")) {
      done = true;
      await commit(storage, env, [event("e-2", 1_700_000_000_001)]);
      inner = await flushOutbox(storage as OutboxStorage, env, { ...opts, guard });
    }
    return storage.transaction(closure as never);
  }) as typeof storage.transaction;
  const result = await flushOutbox(wrapped as OutboxStorage, env, { ...opts, guard });
  assert.deepEqual(inner, { skipped: true, delivered: 0, remaining: 0 });
  assert.deepEqual(result, { skipped: false, delivered: 2, remaining: 0 });
  assert.deepEqual([...qa.sent].sort(), ["e-1", "e-2"]);
  assert.equal((await rows(storage)).length, 0);
  assert.equal(await storage.getAlarm(), null);
});

test("the alarm is deleted only in the transaction that sees an empty outbox: a row there at that moment keeps it", async () => {
  const { env, storage } = world([A]);
  await commit(storage, env, [event("e-1")]);
  const wrapped = Object.create(storage) as InMemoryStorage;
  let injected = false;
  wrapped.transaction = (async (closure: (txn: never) => Promise<unknown>) => {
    if (!injected && closure.toString().includes("deleteAlarm")) {
      injected = true;
      // Another request's commit lands just before the emptiness check, with the alarm still set.
      await storage.put(outboxKey(event("late", 1_700_000_000_002)), outboxRow(event("late", 1_700_000_000_002)));
    }
    return storage.transaction(closure as never);
  }) as typeof storage.transaction;
  await flushAgentOutbox(wrapped as OutboxStorage, env, [event("e-1")]);
  assert.equal((await rows(storage)).length, 1, "the late row is there");
  assert.ok((await storage.getAlarm()) !== null, "so the alarm stays for it");
});

test("a reporter that throws does not make a flush throw", async () => {
  const { env, storage, qa } = world();
  await commit(storage, env, [event("e-1")]);
  qa.state.fail = true;
  const result = await flushOutbox(storage as OutboxStorage, env, { ...opts, report: () => { throw new Error("reporter down"); } });
  assert.equal(result.remaining, 1);
  assert.ok((await storage.getAlarm()) !== null);
});

test("a handler's commit writes its state and its outbox rows in one transaction, and the alarm with them", async () => {
  const { env, storage, qa, qb } = world();
  const self = {};
  const stage = outboxStage(env, [event("e-1"), event("e-2")]);
  storage.resetStats();
  await commitStored(self, storage, { total: 1 }, [], undefined, stage);
  assert.equal(storage.stats.transactions, 1, "state and rows share the commit's one transaction");
  assert.equal(((await storage.get("state")) as { total: number }).total, 1);
  assert.equal((await rows(storage)).length, 2);
  assert.ok((await storage.getAlarm()) !== null, "an alarm is set with the rows");
  assert.equal(qa.sent.length + qb.sent.length, 0, "nothing is sent by the commit itself");
  // The flush after the reply delivers every row and clears the alarm.
  const result = await flushAgentOutbox(storage, env, [event("e-1"), event("e-2")]);
  assert.equal(result.delivered, 2);
  assert.deepEqual(qa.sent, ["e-1", "e-2"]);
  assert.deepEqual(qb.sent, ["e-1", "e-2"]);
  assert.equal((await rows(storage)).length, 0);
  assert.equal(await storage.getAlarm(), null);
});

test("a commit that fails leaves neither the state nor an outbox row nor an alarm", async () => {
  const { env, storage } = world();
  const self = {};
  const stage = outboxStage(env, [event("e-1")]);
  const broken = Object.create(storage) as InMemoryStorage;
  broken.transaction = async (closure) =>
    storage.transaction(async (txn) => {
      await closure(txn);
      throw new Error("the commit fails after its writes");
    });
  await assert.rejects(commitStored(self, broken, { total: 1 }, [], undefined, stage));
  assert.equal(await storage.get("state"), undefined);
  assert.equal((await rows(storage)).length, 0);
  assert.equal(await storage.getAlarm(), null);
  // A later commit that succeeds (from a handler that emits nothing) writes none of the failed handler's emissions.
  await commitStored(self, storage, { total: 2 }, []);
  assert.equal((await rows(storage)).length, 0, "the faulted handler's emission was not kept for the next commit");
  assert.equal(await storage.getAlarm(), null);
});

test("a commit that carries no emissions writes no row, and nothing is kept on the instance for a later commit to write", async () => {
  const { env, storage } = world();
  const self = {};
  await commitStored(self, storage, { total: 1 }, []);
  assert.equal((await rows(storage)).length, 0);
  // A handler built its stage, but its commit threw before reaching the write (an invariant, say):
  const abandoned = outboxStage(env, [event("e-faulted")]);
  void abandoned;
  // The next commit, from a handler that emits nothing, writes nothing: the stage was an argument, not state.
  await commitStored(self, storage, { total: 2 }, []);
  await commitStored(self, storage, { total: 3 }, [], undefined, outboxStage(env, [event("e-1")]));
  assert.deepEqual((await rows(storage)).map(([k]) => k), [outboxKey(event("e-1"))], "only the commit that carried an emission wrote one");
});

test("a handler that wrote no state commits its rows in a transaction of its own, and the alarm entry flushes what a crash left", async () => {
  const { env, storage, qa, qb } = world();
  await commitOutbox(storage, env, [event("e-1")]);
  assert.equal((await rows(storage)).length, 1);
  // The isolate died before the flush; the alarm fires and the object's `alarm()` runs.
  await agentAlarm(storage, env);
  assert.deepEqual(qa.sent, ["e-1"]);
  assert.deepEqual(qb.sent, ["e-1"]);
  assert.equal((await rows(storage)).length, 0);
  assert.equal(await storage.getAlarm(), null);
  await commitOutbox(storage, env, []);
  assert.equal(await storage.getAlarm(), null, "no emissions, no alarm");
});

test("a handler's flush sends only the rows it just committed; an older backlog is left to the alarm", async () => {
  const { env, storage, qa, qb } = world();
  // A backlog from earlier handlers, behind a queue that was down.
  qb.state.fail = true;
  await commit(storage, env, Array.from({ length: 120 }, (_, i) => event(`old-${i}`, 1_700_000_000_000 + i)));
  const backlog = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.equal(backlog.remaining, 120);
  const callsBefore = qa.state.calls + qb.state.calls;
  qb.state.fail = false;
  // A new handler commits one emission and flushes it alone.
  await commit(storage, env, [event("new-1", 1_700_000_001_000)]);
  const result = await flushAgentOutbox(storage, env, [event("new-1", 1_700_000_001_000)]);
  assert.deepEqual(result, { skipped: false, delivered: 1, remaining: 0 });
  assert.equal(qa.state.calls + qb.state.calls - callsBefore, 2, "one send to each queue, for the one row; the 120 old rows were not re-sent");
  assert.equal((await rows(storage)).length, 120, "the backlog is untouched");
  assert.ok((await storage.getAlarm()) !== null, "and the alarm stays for it");
});

test("a targeted flush of a row the alarm already delivered does nothing, and the last row's flush deletes the alarm", async () => {
  const { env, storage, qa } = world([A]);
  await commit(storage, env, [event("e-1")]);
  await flushOutbox(storage as OutboxStorage, env, opts); // the alarm got there first
  const result = await flushAgentOutbox(storage, env, [event("e-1")]);
  assert.deepEqual(result, { skipped: false, delivered: 0, remaining: 0 });
  assert.deepEqual(qa.sent, ["e-1"], "not sent twice");
  await commit(storage, env, [event("e-2")]);
  await flushAgentOutbox(storage, env, [event("e-2")]);
  assert.equal(await storage.getAlarm(), null, "the outbox is empty, so the alarm goes");
});

test("#4750: the flush after the reply returns at once; the send happens later, and a case can wait for it", async () => {
  const { env, qa, qb } = world();
  const state = makeTestState("agent-1");
  const storage = state.storage as InMemoryStorage;
  await commitStored({}, storage, { total: 1 }, [], undefined, outboxStage(env, [event("e-1")]));
  flushAfterReply(state, env, [event("e-1")]);
  // The reply would resolve here: nothing has been sent, and the row is committed with its alarm.
  assert.equal(qa.sent.length + qb.sent.length, 0, "the reply does not wait for the send");
  assert.equal((await rows(storage)).length, 1);
  assert.ok((await storage.getAlarm()) !== null);
  await settleAfterReply(state);
  assert.deepEqual(qa.sent, ["e-1"]);
  assert.deepEqual(qb.sent, ["e-1"]);
  assert.equal((await rows(storage)).length, 0);
  assert.equal(await storage.getAlarm(), null);
});

test("#4750: a flush that fails after the reply does not reject, leaves the row, and the alarm completes it", async () => {
  const { env, qa, qb } = world();
  const state = makeTestState("agent-3");
  const storage = state.storage as InMemoryStorage;
  await commitStored({}, storage, { total: 1 }, [], undefined, outboxStage(env, [event("e-1")]));
  qa.state.fail = true;
  qb.state.fail = true;
  const originalError = console.error;
  console.error = () => undefined;
  try {
    flushAfterReply(state, env, [event("e-1")]);
    await settleAfterReply(state); // resolves, never rejects
  } finally {
    console.error = originalError;
  }
  assert.equal((await rows(storage)).length, 1, "the row stays");
  assert.ok((await storage.getAlarm()) !== null, "and so does the alarm");
  // The queues are back; the alarm fires and completes what the cut-short flush left.
  qa.state.fail = false;
  qb.state.fail = false;
  await agentAlarm(storage, env);
  assert.deepEqual(qa.sent, ["e-1"]);
  assert.deepEqual(qb.sent, ["e-1"]);
  assert.equal((await rows(storage)).length, 0);
  assert.equal(await storage.getAlarm(), null);
});

test("#4750: a flush a WebSocket frame's handler left running after its reply is waited for by webSocketQuiet", async () => {
  const { env, qa, qb } = world();
  const state = makeHibernatableTestState("agent-ws", () => undefined);
  const storage = state.storage as InMemoryStorage;
  await commitStored({}, storage, { total: 1 }, [], undefined, outboxStage(env, [event("e-1")]));
  flushAfterReply(state, env, [event("e-1")]);
  await webSocketQuiet();
  assert.deepEqual(qa.sent, ["e-1"], "quiet means the emission has been sent");
  assert.deepEqual(qb.sent, ["e-1"]);
  assert.equal((await rows(storage)).length, 0);
});

// ---- Erase (#3898 slice 5c): two phases when rows are pending.

async function keysOf(storage: InMemoryStorage): Promise<string[]> {
  return [...(await storage.list({})).keys()];
}

test("erase with no pending row and no emission is a plain deleteAll", async () => {
  const { env, storage } = world();
  await storage.put({ state: { n: 1 }, "m/a": 1 });
  await eraseInstance(storage, outboxStage(env, []));
  assert.deepEqual(await keysOf(storage), []);
  assert.equal(await storage.getAlarm(), null);
});

test("erase with pending rows deletes every entry key in phase 1, keeps the rows, writes the erasing handler's own, sets the marker and the alarm", async () => {
  const { env, storage } = world([A]);
  await commit(storage, env, [event("old-1")]);
  await storage.put({ state: { n: 1 }, "m/a": 1, "s/x": 2, "i/y": 3 });
  for (let b = 0; b < 3; b++) {
    await storage.put(Object.fromEntries(Array.from({ length: 100 }, (_, i) => [`x/${String(b * 100 + i).padStart(4, "0")}`, i])));
  }
  await eraseInstance(storage, outboxStage(env, [event("own-1", 1_700_000_001_000)]));
  const keys = await keysOf(storage);
  assert.deepEqual(
    keys,
    [ERASING_KEY, outboxKey(event("old-1")), outboxKey(event("own-1", 1_700_000_001_000))].sort(),
    "only the marker and the outbox rows are left",
  );
  assert.ok((await storage.getAlarm()) !== null, "an alarm is set to deliver them");
});

test("phase 2: the flush that empties the outbox removes the marker and the alarm, leaving the storage empty", async () => {
  const { env, storage, qa } = world([A]);
  await commit(storage, env, [event("old-1")]);
  await storage.put({ state: { n: 1 } });
  await eraseInstance(storage, outboxStage(env, [event("own-1", 1_700_000_001_000)]));
  await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(qa.sent.sort(), ["old-1", "own-1"]);
  assert.deepEqual(await keysOf(storage), []);
  assert.equal(await storage.getAlarm(), null);
});

test("an erased instance whose queue is down keeps its rows and marker until the retry succeeds", async () => {
  const { env, storage, qa } = world([A]);
  qa.state.fail = true;
  await storage.put({ state: { n: 1 } });
  await eraseInstance(storage, outboxStage(env, [event("own-1")]));
  const first = await flushOutbox(storage as OutboxStorage, env, opts);
  assert.equal(first.remaining, 1);
  assert.deepEqual(await keysOf(storage), [ERASING_KEY, outboxKey(event("own-1"))].sort());
  qa.state.fail = false;
  await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(await keysOf(storage), []);
  assert.deepEqual(qa.sent, ["own-1"]);
});

test("an instance used again before phase 2 keeps its new state; the marker goes when the outbox drains", async () => {
  const { env, storage, qa } = world([A]);
  qa.state.fail = true;
  await eraseInstance(storage, outboxStage(env, [event("own-1")]));
  await storage.put({ state: { n: 2 } });
  qa.state.fail = false;
  await flushOutbox(storage as OutboxStorage, env, opts);
  assert.deepEqual(await keysOf(storage), ["state"], "the new state survives; only the marker went");
});

test("a sweep wake that upgrades an instance's schema or layout leaves its outbox rows and its alarm in place (#3898 5c)", async () => {
  const { env, storage } = world([A]);
  // An instance on an old layout, with a row and the alarm it set.
  await storage.put({ state: { n: 1, __v: 1 } });
  await commit(storage, env, [event("e-1")]);
  const alarm = await storage.getAlarm();
  assert.ok(alarm !== null);
  // What the wake's `commitState` does when the schema or layout is older: a commit with no emissions.
  const self = {};
  await commitStored(self, storage as never, { n: 1, __v: 2, __layout: 2 }, []);
  assert.deepEqual(await rows(storage), [[outboxKey(event("e-1")), outboxRow(event("e-1"))]], "the row is untouched");
  assert.equal(await storage.getAlarm(), alarm, "and so is the alarm");
});

test("rows a moved agent's namespace carries are delivered by the receiving Worker's own producer bindings (#3898 5c)", async () => {
  const source = world([A]);
  await commit(source.storage, source.env, [event("e-1")]);
  // A move transfers the namespace: the rows and the alarm go with it; the source's bindings do not.
  const receiver = world([A]);
  const result = await flushOutbox(source.storage as OutboxStorage, receiver.env, opts);
  assert.deepEqual(result, { skipped: false, delivered: 1, remaining: 0 });
  assert.deepEqual(receiver.qa.sent, ["e-1"], "sent through the receiver's binding");
  assert.deepEqual(source.qa.sent, []);
  assert.equal(await source.storage.getAlarm(), null);
});

test("the wake's flush counts the stored rows when another flush is running, rather than reporting none (#3898 5c)", async () => {
  const { env, storage, qa } = world([A]);
  await commit(storage, env, [event("e-1"), event("e-2")]);
  let release: () => void = () => undefined;
  qa.state.gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  const running = flushOutbox(storage as OutboxStorage, env, opts);
  await until(() => qa.state.calls > 0);
  const wake = await flushAgentOutbox(storage as never, env);
  assert.equal(wake.skipped, true);
  assert.equal(wake.remaining, 2, "two rows still stored");
  release();
  await running;
});
