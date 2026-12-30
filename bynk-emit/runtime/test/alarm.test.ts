import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { deleteAlarmWhenIdle, postponeFlush, wantFlush } from "../src/alarm.ts";
import type { EventRoute, SendableEvent } from "../src/event_send.ts";
import {
  ERASING_KEY,
  OUTBOX_ALARM_DELAY_MS,
  OUTBOX_ALARM_MAX_DELAY_MS,
  eraseInstance,
  flushOutbox,
  outboxStage,
  writeOutbox,
  type OutboxStorage,
} from "../src/outbox.ts";
import { InMemoryStorage } from "../src/storage.ts";

const NOW = 1_700_000_100_000;
const ROUTE: EventRoute = { binding: "__BYNK_EVQ_A", queue: "bynk-ev-shop-ledger-onplaced-aaaaaaaa", context: "shop.ledger" };

function event(id: string, at = NOW): SendableEvent {
  return { type: "Placed", payload: { n: 1 }, envelope: { eventId: id, publisherId: "shop.orders", emittedAt: at, schemaVersion: 1 } };
}

function world() {
  const queue = { fail: false };
  const env = {
    BYNK_CALL_TO_SHOP__LEDGER: "key-ledger",
    __BYNK_EVQ_A: {
      async sendBatch() {
        if (queue.fail) throw new Error("queue unavailable");
      },
      async send() {},
    },
    __BYNK_EVENT_ROUTES: JSON.stringify({ "shop.orders": { Placed: [ROUTE] } }),
  };
  return { env, queue, storage: new InMemoryStorage() };
}

const quiet = { sleep: async () => {}, report: () => {} };

test("only alarm.ts sets or deletes the platform's alarm", async () => {
  const src = join(fileURLToPath(new URL(".", import.meta.url)), "..", "src");
  const callers: string[] = [];
  for (const name of await readdir(src, { recursive: true })) {
    if (!name.endsWith(".ts")) continue;
    if (/\.(get|set|delete)Alarm\(/.test(await readFile(join(src, name), "utf8"))) callers.push(name);
  }
  assert.deepEqual(callers, ["alarm.ts"], "another caller could cancel a wake that something else is waiting for");
});

test("a wanted flush sets the alarm once; a postponed one moves it either way; an idle instance has none", async () => {
  const { storage } = world();
  await storage.transaction((txn) => wantFlush(txn, 100));
  await storage.transaction((txn) => wantFlush(txn, 50));
  assert.equal(await storage.getAlarm(), 100, "a flush already waiting stays where it is");
  await storage.transaction((txn) => postponeFlush(txn, 200));
  assert.equal(await storage.getAlarm(), 200);
  await storage.transaction((txn) => postponeFlush(txn, 150));
  assert.equal(await storage.getAlarm(), 150);
  await storage.transaction((txn) => deleteAlarmWhenIdle(txn));
  assert.equal(await storage.getAlarm(), null);
});

test("a rolled-back transaction leaves the alarm as it was, whichever change it made", async () => {
  for (const change of [
    (txn: never) => postponeFlush(txn, 900),
    (txn: never) => deleteAlarmWhenIdle(txn),
  ]) {
    const { storage } = world();
    await storage.setAlarm(100);
    await assert.rejects(
      storage.transaction(async (txn) => {
        await change(txn as never);
        throw new Error("refused");
      }),
    );
    assert.equal(await storage.getAlarm(), 100);
  }
});

test("a commit while a failed flush is backing off does not bring the flush forward", async () => {
  const { env, queue, storage } = world();
  queue.fail = true;
  await storage.transaction((txn) => writeOutbox(txn, env, [event("e-1", NOW - 24 * 60 * 60_000)], () => NOW));
  await flushOutbox(storage as OutboxStorage, env, { ...quiet, now: () => NOW });
  assert.equal(await storage.getAlarm(), NOW + OUTBOX_ALARM_MAX_DELAY_MS);
  await storage.transaction((txn) => writeOutbox(txn, env, [event("e-2")], () => NOW + 1_000));
  assert.equal(await storage.getAlarm(), NOW + OUTBOX_ALARM_MAX_DELAY_MS);
});

test("a flush that meets a storage fault asks for the next one, although its own alarm has fired", async () => {
  const { env, storage } = world();
  await storage.transaction((txn) => writeOutbox(txn, env, [event("e-1")], () => NOW));
  await storage.deleteAlarm(); // The platform clears an alarm as it fires.
  storage.list = async () => {
    throw new Error("storage unavailable");
  };
  await flushOutbox(storage as OutboxStorage, env, { ...quiet, now: () => NOW + 60_000 });
  assert.equal(await storage.getAlarm(), NOW + 60_000 + OUTBOX_ALARM_DELAY_MS);
});

test("an erase sets an alarm for rows that had none, and keeps the one they had", async () => {
  const bare = world();
  await bare.storage.transaction((txn) => writeOutbox(txn, bare.env, [event("e-1")], () => NOW));
  await bare.storage.deleteAlarm();
  await eraseInstance(bare.storage, outboxStage(bare.env, []));
  assert.ok((await bare.storage.getAlarm()) !== null);
  assert.ok((await bare.storage.get(ERASING_KEY)) !== undefined);

  const waiting = world();
  await waiting.storage.transaction((txn) => writeOutbox(txn, waiting.env, [event("e-1")], () => NOW));
  await eraseInstance(waiting.storage, outboxStage(waiting.env, []));
  assert.equal(await waiting.storage.getAlarm(), NOW + OUTBOX_ALARM_DELAY_MS);
});
