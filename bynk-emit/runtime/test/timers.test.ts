import assert from "node:assert/strict";
import { afterEach, beforeEach, test } from "node:test";

import { agentTimers, inInstanceQueue, serialiseAgentClass, serialiseBundleAgent } from "../src/agent.ts";
import { holdTimers, readSchedule, restoreAlarm, SCHEDULE_KEY, TIMER_UNKNOWN_MS } from "../src/alarm.ts";
import { type JsonValue } from "../src/boundary.ts";
import { commitStored, commitTimers, eraseStored, markErased, newErasure } from "../src/entries.ts";
import type { EventRoute, SendableEvent } from "../src/event_send.ts";
import { ERASING_KEY, OUTBOX_ALARM_DELAY_MS, agentAlarm, flushAgentOutbox, outboxStage } from "../src/outbox.ts";
import { Ok } from "../src/result.ts";
import { InMemoryStorage, makeTestState, type DurableObjectState } from "../src/storage.ts";
import { advanceTimers, fireTimer, useTimerHarness } from "../src/testing/timers.ts";
import {
  newTimers,
  timerAlarm,
  timerClock,
  TIMER_ATTEMPTS,
  TIMER_GUARD_MS,
  TIMER_LIMIT,
  TIMER_RETRY_MS,
  TIMER_WAKE_LIMIT,
  type FiredTimer,
  type TimerStage,
} from "../src/timers.ts";

const text = { enc: (v: never) => v as JsonValue, dec: (j: JsonValue) => Ok(j) };
const ROUTE: EventRoute = { binding: "__BYNK_EVQ_A", queue: "bynk-ev-shop-ledger-onplaced-aaaaaaaa", context: "shop.ledger" };

/** What the bodies of one test's agent do: `run` is the timer's, `log` what fired. */
interface World {
  readonly log: string[];
  readonly deps: unknown[];
  run: (order: string, timers: TimerStage) => Promise<void> | void;
}

const T0 = 1_700_000_000_000;
let clock = T0;
let logged: string[] = [];
const realNow = Date.now;
const realError = console.error;
const realWarn = console.warn;

beforeEach(() => {
  clock = T0;
  logged = [];
  Date.now = () => clock;
  timerClock.now = () => clock;
  timerClock.changed = undefined;
  console.error = (...a: unknown[]) => void logged.push(a.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join(" "));
  console.warn = console.error;
});
afterEach(() => {
  Date.now = realNow;
  console.error = realError;
  console.warn = realWarn;
});

/** An agent as the emitter writes one: `place` commits what `f` schedules, `expire` is its timer. */
function basket(world: World, removed: readonly string[] = [], timers: Record<string, never[] | (typeof text)[]> = { expire: [text] }) {
  class Basket {
    declare __key: string;
    readonly state: DurableObjectState;
    readonly env: unknown;
    constructor(state: DurableObjectState, env?: unknown) {
      this.state = state;
      this.env = env;
    }
    async commit(stage: TimerStage, events: SendableEvent[] = []) {
      await commitStored(this, this.state.storage, { n: 1 }, [], undefined, this.env === undefined ? undefined : outboxStage(this.env, events), stage);
    }
    async place(f: (t: TimerStage) => Promise<void> | void, deps: unknown = {}, events: SendableEvent[] = []) {
      this.__key = "b1";
      const stage = newTimers(this, deps);
      await f(stage);
      await this.commit(stage, events);
    }
    async erase() {
      const erasure = newErasure();
      await markErased(erasure);
      await eraseStored(this, this.state.storage, this.env === undefined ? undefined : outboxStage(this.env, []));
    }
    async __bynkTimer_expire(order: string, deps: unknown, fired?: FiredTimer) {
      const stage = newTimers(this, deps, fired);
      world.log.push(`${this.__key}:${order}`);
      world.deps.push(deps);
      await world.run(order, stage);
      await this.commit(stage);
    }
    async fetch(_request: Request) {
      return new Response("ok");
    }
    async alarm() {
      await timerAlarm(this, this.env, () => "rebuilt");
    }
  }
  agentTimers(Basket, { agent: "Basket", key: text, timers, removed });
  return Basket;
}

function world(): World {
  return { log: [], deps: [], run: () => {} };
}

function object(w: World, options: { env?: unknown; removed?: string[]; state?: DurableObjectState; timers?: Record<string, never[]>; waitMs?: number } = {}) {
  const state = options.state ?? makeTestState("b1");
  const Class = serialiseAgentClass(basket(w, options.removed, options.timers), { waitMs: options.waitMs });
  const self = new Class(state, options.env);
  const storage = state.storage as InMemoryStorage;
  /** The platform: at the alarm's time, the alarm is cleared and `alarm()` runs. */
  const wake = async (): Promise<void> => {
    const at = await storage.getAlarm();
    assert.ok(at !== null, "an alarm is set");
    clock = Math.max(clock, at);
    await storage.deleteAlarm();
    await self.alarm();
  };
  return { self, state, storage, wake };
}

const stored = async (storage: InMemoryStorage) => [...(await storage.list({ prefix: "t" })).keys()];

test("a scheduled timer sets the alarm in its commit, fires once when due, and leaves nothing pending", async () => {
  const w = world();
  const { self, storage, wake } = object(w);
  await self.place((t) => t.after("expire", ["o1"], 1_000));
  assert.equal(await storage.getAlarm(), T0 + 1_000);
  assert.deepEqual(await stored(storage), ["t", `t/d/000${T0 + 1_000}/expire/["o1"]`, 't/i/expire/["o1"]']);
  await wake();
  assert.deepEqual(w.log, ["b1:o1"]);
  assert.deepEqual(w.deps, ["rebuilt"]);
  assert.equal(await storage.getAlarm(), null);
  assert.deepEqual(await stored(storage), [SCHEDULE_KEY]);
  assert.equal((await readSchedule(storage))?.n, 0);
});

test("an evicted instance's timer fires in a new object, which learns its key from the schedule", async () => {
  const w = world();
  const first = object(w);
  await first.self.place((t) => t.after("expire", ["o1"], 1_000));
  const second = object(w, { state: first.state });
  await second.wake();
  assert.deepEqual(w.log, ["b1:o1"]);
});

test("scheduling a pending timer replaces it, and another payload is another timer", async () => {
  const w = world();
  const { self, storage, wake } = object(w);
  await self.place((t) => t.after("expire", ["o1"], 1_000));
  await self.place((t) => t.after("expire", ["o2"], 3_000));
  await self.place((t) => t.after("expire", ["o1"], 5_000));
  assert.equal((await readSchedule(storage))?.n, 2);
  assert.equal(await storage.getAlarm(), T0 + 3_000);
  await wake();
  await wake();
  assert.deepEqual(w.log, ["b1:o2", "b1:o1"]);
  assert.equal(clock, T0 + 5_000);
});

test("operations in one handler apply in order, and cancelling nothing stores nothing", async () => {
  const w = world();
  const { self, storage } = object(w);
  await self.place(async (t) => {
    await t.cancel("expire", ["none"]);
    await t.after("expire", ["o1"], 10);
    await t.cancel("expire", ["o1"]);
  });
  assert.deepEqual(await stored(storage), []);
  assert.equal(await storage.getAlarm(), null);
  await self.place(async (t) => {
    await t.cancel("expire", ["o1"]);
    await t.after("expire", ["o1"], 10);
  });
  await self.place((t) => t.cancel("expire", ["o1"]));
  assert.equal((await readSchedule(storage))?.n, 0);
  assert.equal(await storage.getAlarm(), null);
});

test("a past instant is due at once, and a negative duration faults", async () => {
  const w = world();
  const { self, storage, wake } = object(w);
  await self.place((t) => t.at("expire", ["o1"], -5));
  assert.equal(await storage.getAlarm(), 0);
  await wake();
  assert.deepEqual(w.log, ["b1:o1"]);
  await assert.rejects(self.place((t) => t.after("expire", ["o1"], -1)), /non-negative Duration/);
});

test("a commit that is refused schedules nothing", async () => {
  const w = world();
  const { self, storage } = object(w);
  await assert.rejects(
    self.place(async (t) => {
      await t.after("expire", ["o1"], 10);
      throw new Error("refused");
    }),
  );
  assert.deepEqual(await stored(storage), []);
  assert.equal(await storage.getAlarm(), null);
});

test("a body that schedules itself again recurs: its commit removes only the entry it was run for", async () => {
  const w = world();
  w.run = (order, t) => t.after("expire", [order], 1_000);
  const { self, storage, wake } = object(w);
  await self.place((t) => t.after("expire", ["o1"], 1_000));
  for (let i = 0; i < 3; i++) await wake();
  assert.equal(w.log.length, 3);
  assert.equal(clock, T0 + 3_000);
  assert.equal(await storage.getAlarm(), T0 + 4_000);
  assert.equal((await readSchedule(storage))?.n, 1);
});

test("a body that faults is tried again, later each time, then abandoned and reported without its payload", async () => {
  const w = world();
  w.run = () => {
    throw new Error("no");
  };
  const { self, storage, wake } = object(w);
  await self.place((t) => t.after("expire", ["o-secret"], 0));
  const at: number[] = [];
  while ((await storage.getAlarm()) !== null) {
    await wake();
    at.push(clock - T0);
  }
  assert.deepEqual(at, [0, 1, 3, 7, 15].map((n) => n * TIMER_RETRY_MS));
  assert.equal(w.log.length, TIMER_ATTEMPTS);
  assert.equal(logged.filter((l) => l.startsWith("TimerFaulted Basket.expire")).length, TIMER_ATTEMPTS);
  assert.deepEqual(logged.filter((l) => l.startsWith("TimerAbandoned")), ['TimerAbandoned Basket.expire {"attempts":5}']);
  assert.ok(!logged.some((l) => l.includes("o-secret") || l.includes("b1")), "a report names neither the key nor the payload");
  assert.equal((await readSchedule(storage))?.n, 0);
});

test("a failing timer does not hold up its neighbours", async () => {
  const w = world();
  w.run = (order) => {
    if (order === "bad") throw new Error("no");
  };
  const { self, storage, wake } = object(w);
  await self.place(async (t) => {
    await t.after("expire", ["bad"], 0);
    await t.after("expire", ["good"], 1);
  });
  clock += 1;
  await wake();
  assert.deepEqual(w.log, ["b1:bad", "b1:good"]);
  assert.equal(await storage.getAlarm(), clock + TIMER_RETRY_MS);
});

test("an object killed in the middle of a body counts the attempt, and one that always is, is abandoned", async () => {
  const w = world();
  const first = object(w);
  await first.self.place((t) => t.after("expire", ["o1"], 0));
  for (let i = 1; i <= TIMER_ATTEMPTS; i++) {
    // The body never returns, and the object is then replaced: nothing after it runs.
    const reached = new Promise<void>((resolve) => {
      w.run = () => {
        resolve();
        return new Promise<void>(() => {});
      };
    });
    const { storage, self } = object(w, { state: first.state });
    clock = Math.max(clock, (await storage.getAlarm())!);
    await storage.deleteAlarm();
    void self.alarm();
    await reached;
    assert.ok((await storage.getAlarm()) !== null, "a killed run leaves an alarm behind it");
  }
  const last = object(w, { state: first.state });
  await last.wake();
  while ((await last.storage.getAlarm()) !== null) await last.wake();
  assert.equal(w.log.length, TIMER_ATTEMPTS);
  assert.equal(logged.filter((l) => l.startsWith("TimerAbandoned")).length, 1);
});

test("a wake runs at most a batch, and the rest are due at once in the next", async () => {
  const w = world();
  const { self, storage, wake } = object(w);
  await self.place(async (t) => {
    for (let i = 0; i < TIMER_WAKE_LIMIT + 10; i++) await t.after("expire", [`o${i}`], 0);
  });
  await wake();
  assert.equal(w.log.length, TIMER_WAKE_LIMIT);
  assert.ok((await storage.getAlarm())! <= clock);
  await wake();
  assert.equal(new Set(w.log).size, TIMER_WAKE_LIMIT + 10);
  assert.equal(await storage.getAlarm(), null);
});

test("a caller is let in between two timers, and may cancel one that is due", async () => {
  const w = world();
  const { self, storage, wake } = object(w);
  await self.place(async (t) => {
    await t.after("expire", ["o1"], 0);
    await t.after("expire", ["o2"], 0);
  });
  w.run = (order) => {
    // The object takes another call while the first body runs: it queues behind that one alone.
    if (order === "o1") {
      void inInstanceQueue(self, () => self.place((t) => t.cancel("expire", ["o2"])));
    }
  };
  await wake();
  assert.deepEqual(w.log, ["b1:o1"]);
  assert.equal(await storage.getAlarm(), null);
});

test("a timer that can't get its place in the queue stays pending and uses no attempt", async () => {
  const w = world();
  const { self, storage } = object(w, { waitMs: 5 });
  await self.place((t) => t.after("expire", ["o1"], 0));
  let release!: () => void;
  const held = inInstanceQueue(self, () => new Promise<void>((r) => (release = r)));
  await storage.deleteAlarm();
  await self.alarm();
  assert.deepEqual(w.log, []);
  const [, entry] = [...(await storage.list<{ a: number }>({ prefix: "t/d/" }))][0];
  assert.equal(entry.a, 0);
  assert.ok((await storage.getAlarm())! > clock, "it does not wake again at once");
  release();
  await held;
  clock = (await storage.getAlarm())!;
  await self.alarm();
  assert.deepEqual(w.log, ["b1:o1"]);
});

test("the alarm is guarded before a wake runs anything", async () => {
  const w = world();
  const { self, storage } = object(w);
  await self.place((t) => t.after("expire", ["o1"], 0));
  await storage.deleteAlarm();
  const seen: (number | null)[] = [];
  const list = storage.list.bind(storage);
  storage.list = (async (o?: object) => {
    seen.push(await storage.getAlarm());
    return list(o);
  }) as typeof storage.list;
  await self.alarm();
  assert.equal(seen[0], clock + TIMER_GUARD_MS);
});

test("a timer this build never heard of is kept and looked at each hour; one the lock knows was removed is dropped", async () => {
  const w = world();
  const { self, state, storage } = object(w);
  await self.place((t) => t.after("expire", ["o1"], 0));
  const older = object(w, { state, timers: {} });
  await older.wake();
  assert.equal(await storage.getAlarm(), clock + TIMER_UNKNOWN_MS);
  assert.deepEqual(w.log, []);
  const newer = object(w, { state });
  await newer.wake();
  assert.deepEqual(w.log, ["b1:o1"]);

  await self.place((t) => t.after("expire", ["o2"], 0));
  await object(w, { state, timers: {}, removed: ["expire"] }).wake();
  assert.ok(logged.some((l) => l.startsWith("TimerDropped Basket.expire")));
  assert.equal(await storage.getAlarm(), null);
});

test("an instance whose alarm was given up sets it again at its first call", async () => {
  const w = world();
  const { state, storage, self } = object(w);
  await self.place((t) => t.after("expire", ["o1"], 1000));
  await storage.deleteAlarm();
  const next = object(w, { state });
  assert.equal(await storage.getAlarm(), null);
  await next.self.fetch(new Request("http://agent/ping"));
  assert.equal(await storage.getAlarm(), T0 + 1000);
});

test("a handler that writes no state commits its timers alone", async () => {
  const w = world();
  const { state, storage, self } = object(w);
  const stage = newTimers(self, {});
  await stage.after("expire", ["o1"], 1000);
  await commitTimers(storage, stage);
  assert.equal(await storage.get("state"), undefined);
  assert.equal(await storage.getAlarm(), T0 + 1000);
  assert.equal((await readSchedule(state.storage))?.n, 1);
});

test("an instance refuses to pass the limit of pending timers", async () => {
  const w = world();
  const { self, storage } = object(w);
  const many = async (from: number, to: number) => self.place(async (t) => {
    for (let i = from; i < to; i++) await t.after("expire", [`o${i}`], 1_000);
  });
  await many(0, TIMER_LIMIT);
  await assert.rejects(many(TIMER_LIMIT, TIMER_LIMIT + 1), /at most 10000 timers/);
  await many(0, 1); // Replacing one is not adding one.
  assert.equal((await readSchedule(storage))?.n, TIMER_LIMIT);
});

test("a payload too long for a storage key faults the handler", async () => {
  const { self } = object(world());
  await assert.rejects(self.place((t) => t.after("expire", ["x".repeat(3_000)], 0)), /storage-key limit/);
});

// ---- With an outbox: one alarm, two users.

function shop() {
  const queue = { fail: false, sent: 0 };
  const env = {
    BYNK_CALL_TO_SHOP__LEDGER: "key-ledger",
    __BYNK_EVQ_A: {
      async sendBatch(messages: Iterable<unknown>) {
        if (queue.fail) throw new Error("queue unavailable");
        queue.sent += [...messages].length;
      },
      async send() {},
    },
    __BYNK_EVENT_ROUTES: JSON.stringify({ "shop.orders": { Placed: [ROUTE] } }),
  };
  return { env, queue };
}
const placed = (id: string): SendableEvent => ({ type: "Placed", payload: { n: 1 }, envelope: { eventId: id, publisherId: "shop.orders", emittedAt: clock, schemaVersion: 1 } });

test("the alarm is the earlier of the next timer and the outbox's flush, and each survives the other", async () => {
  const w = world();
  const { env, queue } = shop();
  const { self, storage, wake } = object(w, { env });
  await self.place((t) => t.after("expire", ["o1"], 60_000), {}, [placed("e1")]);
  assert.equal(await storage.getAlarm(), T0 + OUTBOX_ALARM_DELAY_MS);
  assert.equal((await readSchedule(storage))?.f, T0 + OUTBOX_ALARM_DELAY_MS);
  await wake();
  assert.equal(queue.sent, 1);
  assert.deepEqual(w.log, []);
  assert.equal(await storage.getAlarm(), T0 + 60_000, "the flush emptied the outbox and left the timer's wake");
  await wake();
  assert.deepEqual(w.log, ["b1:o1"]);
  assert.equal(await storage.getAlarm(), null);
});

test("a subscriber's queue that is down delays no timer, and its rows are flushed when it is back", async () => {
  const w = world();
  const { env, queue } = shop();
  queue.fail = true;
  const { self, storage, wake } = object(w, { env });
  await self.place((t) => t.after("expire", ["o1"], OUTBOX_ALARM_DELAY_MS + 1), {}, [placed("e1")]);
  await wake();
  await wake();
  assert.deepEqual(w.log, ["b1:o1"]);
  assert.ok((await storage.getAlarm()) !== null);
  queue.fail = false;
  while ((await storage.getAlarm()) !== null) await wake();
  assert.equal(queue.sent, 1);
});

test("a first timer scheduled while rows are pending keeps their flush", async () => {
  const w = world();
  const { env } = shop();
  const { self, storage } = object(w, { env });
  await self.place(() => {}, {}, [placed("e1")]);
  assert.equal(await readSchedule(storage), undefined);
  clock += 5;
  await self.place((t) => t.after("expire", ["o1"], 0));
  assert.equal((await readSchedule(storage))?.f, T0 + OUTBOX_ALARM_DELAY_MS);
  // Rows with no alarm to go by want a flush at once.
  const bare = object(w, { env });
  await bare.self.place(() => {}, {}, [placed("e1")]);
  await bare.storage.deleteAlarm();
  await bare.self.place((t) => t.after("expire", ["o1"], 9_999));
  assert.equal(await bare.storage.getAlarm(), clock);
});

test("an erase takes the timers with it, and new ones after re-use survive the end of the erase", async () => {
  const w = world();
  const plain = object(w);
  await plain.self.place((t) => t.after("expire", ["o1"], 10));
  await plain.self.erase();
  assert.equal(plain.storage.size, 0);
  assert.equal(await plain.storage.getAlarm(), null);

  const { env } = shop();
  const { self, storage } = object(w, { env });
  await self.place((t) => t.after("expire", ["o1"], 10), {}, [placed("e1")]);
  await self.erase();
  assert.deepEqual(await stored(storage), []);
  assert.equal(await storage.getAlarm(), T0 + OUTBOX_ALARM_DELAY_MS, "the alarm is the outbox's alone");
  await self.place((t) => t.after("expire", ["o2"], 60_000));
  await flushAgentOutbox(storage, env);
  assert.equal(await storage.get(ERASING_KEY), undefined);
  assert.equal(await storage.getAlarm(), T0 + 60_000);
});

test("a timer whose handler erases the instance leaves no alarm", async () => {
  const w = world();
  const { self, storage, wake } = object(w);
  const Class = self.constructor.prototype as { __bynkTimer_expire: unknown };
  Class.__bynkTimer_expire = async function (this: typeof self) {
    await this.erase();
  };
  await self.place((t) => t.after("expire", ["o1"], 0));
  await wake();
  assert.equal(storage.size, 0);
  assert.equal(await storage.getAlarm(), null);
});

test("a due timer does not spin the alarm of a build whose agent only emits, and runs when the newer one is back", async () => {
  const w = world();
  const { env } = shop();
  const { self, storage, wake } = object(w, { env });
  await self.place((t) => t.after("expire", ["o1"], 1_000));
  clock += 2_000;
  await agentAlarm(storage, env);
  assert.equal(await storage.getAlarm(), clock + TIMER_UNKNOWN_MS);
  // A flush the outbox wants is not held with the timers.
  await self.place(() => {}, {}, [placed("e1")]);
  await storage.transaction((txn) => txn.put(SCHEDULE_KEY, { v: 1, n: 1, k: "b1", f: clock + 7 }));
  await holdTimers(storage, clock);
  assert.equal(await storage.getAlarm(), clock + 7);
  await agentAlarm(storage, env);
  assert.equal(await storage.getAlarm(), clock + TIMER_UNKNOWN_MS);
  // The newer build's first call finds the timer due.
  await restoreAlarm(storage);
  assert.equal(await storage.getAlarm(), T0 + 1_000);
  await wake();
  assert.deepEqual(w.log, ["b1:o1"]);
  assert.equal(await storage.getAlarm(), null);
});

// ---- Under `bynk test`.

function harness() {
  const time = { now: 0 };
  useTimerHarness(() => time.now);
  return { time, clock: { now: () => time.now, advance: (by: number) => void (time.now += by) } };
}

/** The class as `bundle` has it: no `alarm()` of its own. */
function bundled(w: World) {
  const Basket = basket(w);
  delete (Basket.prototype as { alarm?: unknown }).alarm;
  return Basket;
}

test("advance fires what falls due on the way, at its own time, across instances", async () => {
  const { time, clock: h } = harness();
  const w = world();
  const seen: number[] = [];
  w.run = async (order, t) => {
    seen.push(time.now);
    if (order === "o1") await t.after("expire", ["again"], 5);
  };
  const Basket = bundled(w);
  const a = new Basket(makeTestState("b1"));
  const b = new Basket(makeTestState("b2"));
  await a.place((t) => t.after("expire", ["o1"], 10), "deps-a");
  await b.place((t) => t.after("expire", ["o2"], 10), "deps-b");
  await b.place((t) => t.after("expire", ["o3"], 100), "deps-b");
  await advanceTimers(9, h);
  assert.deepEqual(w.log, []);
  await advanceTimers(41, h);
  assert.deepEqual(w.log, ["b1:o1", "b1:o2", "b1:again"]);
  assert.deepEqual(seen, [10, 10, 15]);
  assert.deepEqual(w.deps, ["deps-a", "deps-b", "deps-a"]);
  assert.equal(time.now, 50);
  await assert.rejects(advanceTimers(-1, h), /non-negative Duration/);
});

test("fire runs a timer now, pending or not, and its fault is the case's", async () => {
  const { clock: h } = harness();
  const w = world();
  const Basket = bundled(w);
  const raw = new Basket(makeTestState("b1"));
  await raw.place((t) => t.after("expire", ["o1"], 10));
  const agent = serialiseBundleAgent(raw.state, raw);
  await fireTimer(agent, "expire", ["o1"], "case-deps");
  await fireTimer(agent, "expire", ["o1"], "case-deps");
  await advanceTimers(50, h);
  assert.deepEqual(w.log, ["b1:o1", "b1:o1"], "the pending one was the one fired");
  w.run = () => {
    throw new Error("broken");
  };
  await assert.rejects(fireTimer(agent, "expire", ["o1"], {}), /broken/);
});
