import assert from "node:assert/strict";
import { test } from "node:test";

import {
  EVENT_SEND_BATCH_MAX_BYTES,
  EVENT_SEND_BATCH_MAX_MESSAGES,
  EVENT_SEND_RETRY_DELAYS_MS,
  EventSendFailed,
  chunkForSendBatch,
  sendEvents,
  sendEventsAfterCommit,
  type EventRoute,
  type SendableEvent,
} from "../src/event_send.ts";
import { QUEUE_CLOCK_SKEW_SECONDS, queueAdmit } from "../src/queue_admit.ts";
import { QUEUE_DEDUP_WINDOW_SECONDS, verifyQueueMessage } from "../src/queue_signing.ts";

const QUEUE = "bynk-ev-shop-ledger-onplaced-a1b2c3d4";
const route: EventRoute = { binding: "__BYNK_EVQ_X", queue: QUEUE, context: "shop.ledger" };
const KEY = "edge-key-shop-to-ledger";

function event(id: string, type = "Placed"): SendableEvent {
  return {
    type,
    payload: { n: 1 },
    envelope: { eventId: id, publisherId: "shop.orders", emittedAt: 1_700_000_000_000, schemaVersion: 1 },
  };
}

function fakeQueue(failures = 0) {
  const calls: Array<Array<{ body: unknown; contentType?: string }>> = [];
  let remaining = failures;
  return {
    calls,
    sendBatch(messages: Iterable<{ body: unknown; contentType?: "json" }>) {
      calls.push([...messages]);
      if (remaining > 0) {
        remaining--;
        return Promise.reject(new Error("queue unavailable"));
      }
      return Promise.resolve();
    },
    send() {
      return Promise.resolve();
    },
  };
}

const routesVar = (routes: Record<string, readonly EventRoute[]>) => JSON.stringify({ "shop.orders": routes });

const env = (producer: unknown, extra: Record<string, unknown> = {}, routes: Record<string, readonly EventRoute[]> = { Placed: [route] }) => ({
  BYNK_CALL_TO_SHOP__LEDGER: KEY,
  __BYNK_EVQ_X: producer,
  __BYNK_EVENT_ROUTES: routesVar(routes),
  ...extra,
});

test("a sent event is a signed message the subscriber verifies, under the subscriber queue's name", async () => {
  const q = fakeQueue();
  await sendEvents(env(q), [event("e-1")], { now: () => 1_700_000_100_000 });
  assert.equal(q.calls.length, 1);
  const [{ body, contentType }] = q.calls[0];
  assert.equal(contentType, "json");
  const keysFor = (from: string) => (from === "shop.orders" ? [KEY] : []);
  const verified = await verifyQueueMessage(body, QUEUE, keysFor);
  assert.ok(verified.ok);
  assert.equal(verified.id, "e-1");
  assert.equal(verified.from, "shop.orders");
  assert.equal(verified.ts, 1_700_000_100);
  assert.deepEqual(verified.body, event("e-1"));
  // Moved to another queue: refused.
  const moved = await verifyQueueMessage(body, "bynk-ev-other-queue-00000000", keysFor);
  assert.deepEqual(moved, { ok: false, reason: "bad_signature" });
});

test("a named environment qualifies the queue the message is signed for", async () => {
  const q = fakeQueue();
  await sendEvents(env(q, { __BYNK_ENVIRONMENT: "staging" }), [event("e-1")]);
  const [{ body }] = q.calls[0];
  const keysFor = () => [KEY];
  assert.ok((await verifyQueueMessage(body, `${QUEUE.replace(/-a1b2c3d4$/, "")}-a1b2c3d4-staging`, keysFor)).ok);
  assert.deepEqual(await verifyQueueMessage(body, QUEUE, keysFor), { ok: false, reason: "bad_signature" });
});

test("a failed send is retried after 100 ms then 400 ms with the same message, then faults EventSendFailed", async () => {
  const waits: number[] = [];
  const sleep = (ms: number) => {
    waits.push(ms);
    return Promise.resolve();
  };
  const flaky = fakeQueue(2);
  await sendEvents(env(flaky), [event("e-1")], { sleep });
  assert.deepEqual(waits, [100, 400]);
  assert.equal(flaky.calls.length, 3);
  assert.deepEqual(flaky.calls[0], flaky.calls[2], "the same message, the same ts, is sent again");
  const dead = fakeQueue(99);
  await assert.rejects(
    sendEvents(env(dead), [event("e-1")], { sleep }),
    (e: unknown) => e instanceof EventSendFailed && e.queue === QUEUE && e.eventTypes[0] === "Placed",
  );
  assert.equal(dead.calls.length, 3);
});

test("the retries and the admit window are compatible: a message that has waited out every retry is admitted", async () => {
  const total = EVENT_SEND_RETRY_DELAYS_MS.reduce((a, b) => a + b, 0);
  // The whole retry budget is a rounding error against both ends of the window.
  assert.ok(total / 1000 < QUEUE_CLOCK_SKEW_SECONDS);
  assert.ok(total / 1000 < QUEUE_DEDUP_WINDOW_SECONDS);
  const q = fakeQueue();
  const signedAt = 1_700_000_000_000;
  await sendEvents(env(q), [event("e-1")], { now: () => signedAt });
  const [{ body }] = q.calls[0];
  const claims = new Set<string>();
  const ports = (now: number) => ({
    keysFor: () => [KEY],
    claim: async (key: string) => (claims.has(key) ? { claimed: false as const, remainingSeconds: 1e9 } : (claims.add(key), { claimed: true as const })),
    confirm: async () => {},
    release: async () => {},
    now: () => now,
  });
  // Delivered after all the retries have been waited out: not stale.
  const admitted = await queueAdmit(body, "shop.ledger.OnPlaced", QUEUE, ports(signedAt + total));
  assert.ok(admitted.ok, JSON.stringify(admitted));
});

test("a missing edge key or producer binding is an EventSendFailed, and the other queues are still sent to", async () => {
  const good = fakeQueue();
  const other: EventRoute = { binding: "__BYNK_EVQ_Y", queue: "bynk-ev-b-00000001", context: "shop.audit" };
  const e = { ...env(good, {}, { Placed: [route, other] }), __BYNK_EVQ_Y: fakeQueue() } as Record<string, unknown>;
  delete e.BYNK_CALL_TO_SHOP__AUDIT;
  await assert.rejects(sendEvents(e, [event("e-1")]), EventSendFailed);
  assert.equal(good.calls.length, 1, "the queue that could be sent to was sent to");
  await assert.rejects(sendEvents({ BYNK_CALL_TO_SHOP__LEDGER: KEY, __BYNK_EVENT_ROUTES: routesVar({ Placed: [route] }) }, [event("e-1")]), /binding __BYNK_EVQ_X is not set/);
});

test("events are batched per queue within 100 messages and 256 KB", () => {
  const msg = (bytes: number) => ({ type: "T", message: {} as never, bytes });
  assert.equal(chunkForSendBatch(Array.from({ length: 250 }, () => msg(10))).length, 3);
  assert.deepEqual(chunkForSendBatch(Array.from({ length: 250 }, () => msg(10))).map((c) => c.length), [100, 100, 50]);
  const big = EVENT_SEND_BATCH_MAX_BYTES / 2 - 1;
  assert.deepEqual(chunkForSendBatch([msg(big), msg(big), msg(big)]).map((c) => c.length), [2, 1]);
  assert.equal(EVENT_SEND_BATCH_MAX_MESSAGES, 100);
  assert.deepEqual(chunkForSendBatch([]), []);
});

test("an event with no subscriber sends nothing, and the agent's send logs instead of throwing", async () => {
  const q = fakeQueue();
  await sendEvents(env(q, {}, { Other: [route] }), [event("e-1")]);
  assert.equal(q.calls.length, 0);
  const logged: unknown[][] = [];
  const original = console.error;
  console.error = (...a: unknown[]) => void logged.push(a);
  try {
    await sendEventsAfterCommit({ __BYNK_EVENT_ROUTES: routesVar({ Placed: [route] }) }, [event("e-1")]);
  } finally {
    console.error = original;
  }
  assert.equal(logged.length, 1);
  assert.equal(logged[0][0], "EventSend failed after commit");
});

test("an event from a publisher the table does not name is sent nowhere, and signed for no one (a group's table is per publisher)", async () => {
  const q = fakeQueue();
  const stranger: SendableEvent = { ...event("e-1"), envelope: { ...event("e-1").envelope, publisherId: "shop.audit" } };
  await sendEvents(env(q), [stranger]);
  assert.equal(q.calls.length, 0);
  // Nor does a publisher that is merely a prototype key.
  const proto: SendableEvent = { ...event("e-2"), envelope: { ...event("e-2").envelope, publisherId: "__proto__" } };
  await sendEvents(env(q), [proto]);
  assert.equal(q.calls.length, 0);
});

test("a route can only name an event queue binding, never another binding of the Worker", async () => {
  const kv = fakeQueue();
  const sneaky: EventRoute = { binding: "KV", queue: QUEUE, context: "shop.ledger" };
  await assert.rejects(
    sendEvents({ ...env(fakeQueue(), {}, { Placed: [sneaky] }), KV: kv }, [event("e-1")]),
    /is not an event queue binding/,
  );
  assert.equal(kv.calls.length, 0);
});

test("D6: a route whose guard rejects the event gets no message, and a route without one still does", async () => {
  const guarded: EventRoute = {
    binding: "__BYNK_EVQ_X",
    queue: QUEUE,
    context: "shop.ledger",
    guard: { when: [["n", "int", 2], ["status", "tag", "type", "paid-plan"]] },
  };
  const open: EventRoute = { binding: "__BYNK_EVQ_Y", queue: QUEUE, context: "shop.ledger" };
  const qx = fakeQueue();
  const qy = fakeQueue();
  const e = env(qx, { __BYNK_EVQ_Y: qy }, { Placed: [guarded, open] });
  await sendEvents(e, [event("e-1")]); // payload { n: 1 }: the pattern excludes it
  assert.equal(qx.calls.length, 0, "the excluded subscriber's queue is not touched");
  assert.equal(qy.calls.length, 1, "an unguarded subscriber still receives it");
  const accepted: SendableEvent = { ...event("e-2"), payload: { n: 2, status: { type: "paid-plan" } } };
  await sendEvents(e, [accepted]);
  assert.equal(qx.calls.length, 1);
  const wrongTag: SendableEvent = { ...event("e-3"), payload: { n: 2, status: { type: "open" } } };
  await sendEvents(e, [wrongTag]);
  assert.equal(qx.calls.length, 1, "a variant of another wire name is excluded, and the in-memory `tag` form is not the wire form");
});

test("D6: a `via schema` guard bounds the envelope's schemaVersion, inclusively, with an open end", async () => {
  const at = (version: number): SendableEvent => ({ ...event("e-v"), envelope: { ...event("e-v").envelope, schemaVersion: version } });
  const accepts = async (schema: readonly [number | null, number | null], version: number) => {
    const q = fakeQueue();
    await sendEvents(env(q, {}, { Placed: [{ ...route, guard: { schema } }] }), [at(version)]);
    return q.calls.length === 1;
  };
  assert.equal(await accepts([2, 4], 1), false);
  assert.equal(await accepts([2, 4], 2), true);
  assert.equal(await accepts([2, 4], 4), true);
  assert.equal(await accepts([2, 4], 5), false);
  assert.equal(await accepts([3, null], 9), true);
  assert.equal(await accepts([3, null], 2), false);
  assert.equal(await accepts([null, 3], 3), true);
  assert.equal(await accepts([null, 3], 4), false);
});
