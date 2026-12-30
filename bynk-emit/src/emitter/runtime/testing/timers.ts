// Agent timers under `bynk test` (#5733, `design/tracks/agent-alarms.md` section 7). A test has no
// platform alarm, so `advance Clock by` fires what falls due on the way: it finds the earliest pending
// timer of every instance the case has scheduled one in, moves the harness clock there, and wakes that
// instance as its alarm would. `fire` runs one timer's handler now. A test-only module: a deployable
// build never carries it, nor any other way to fire a timer.
import { bundleInstanceOf, inInstanceQueue, serialiseAgentKey, type DurableObjectNamespace } from "../agent.ts";
import { settleAfterReply, type DurableObjectState } from "../storage.ts";
import { nextDue, runTimerMethod, timerAlarm, timerClock, timerId } from "../timers.ts";

interface TimerInstance {
  readonly state: DurableObjectState;
  /** On the Workers target, the object's own `alarm()`. */
  alarm?(): Promise<void>;
}

/** The instances that have scheduled a timer in this case, by their state, in the order they first did. */
let instances = new Map<object, { readonly self: TimerInstance; deps: unknown }>();

/** Start a case: timers are stamped and judged by the harness clock, and no instance has any pending. */
export function useTimerHarness(now: () => number): void {
  instances = new Map();
  timerClock.now = now;
  timerClock.changed = (self, deps) => {
    const instance = self as TimerInstance;
    const known = instances.get(instance.state);
    if (known === undefined) instances.set(instance.state, { self: instance, deps });
    else known.deps = deps;
  };
}

/** The harness clock a test module carries (`testing/clock.ts`, or `testing/virtual_time.ts`). */
export interface HarnessClock {
  readonly now: () => number;
  readonly advance: (by: number) => void;
  /** Waits for a call as the module's addressed calls are waited for, where that takes more than an `await`. */
  readonly settle?: (call: Promise<void>) => Promise<void>;
}

/** The most wakes one `advance` makes: a timer that schedules itself for now would never end. */
const ADVANCE_LIMIT = 100_000;

/** `advance Clock by`, in a suite that can reach an agent with timers. */
export async function advanceTimers(by: number, clock: HarnessClock): Promise<void> {
  if (!(by >= 0)) throw new Error(`\`advance Clock by\` takes a non-negative Duration, but got ${by} ms`);
  const target = clock.now() + by;
  for (let wakes = 0; ; wakes++) {
    const next = await earliest(target);
    if (next === undefined) break;
    if (wakes >= ADVANCE_LIMIT) {
      throw new Error(`\`advance Clock by\` woke agents ${ADVANCE_LIMIT} times without reaching the end of ${by} ms: a timer keeps scheduling itself for the same instant`);
    }
    if (next.due > clock.now()) clock.advance(next.due - clock.now());
    const wake = wakeInstance(next.self, next.deps);
    await (clock.settle === undefined ? wake : clock.settle(wake));
  }
  if (target > clock.now()) clock.advance(target - clock.now());
}

async function earliest(upTo: number): Promise<{ self: TimerInstance; deps: unknown; due: number } | undefined> {
  let best: { self: TimerInstance; deps: unknown; due: number } | undefined;
  for (const { self, deps } of instances.values()) {
    const due = await nextDue(self.state.storage);
    if (due !== undefined && due <= upTo && (best === undefined || due < best.due)) best = { self, deps, due };
  }
  return best;
}

async function wakeInstance(self: TimerInstance, deps: unknown): Promise<void> {
  if (typeof self.alarm === "function") await self.alarm();
  else await timerAlarm(self, undefined, () => deps);
  await settleAfterReply(self.state);
}

/** `fire Agent(key).timer(args)` below the `system` tier: the instance is held in process. */
export async function fireTimer(instance: unknown, name: string, args: readonly unknown[], deps: unknown): Promise<void> {
  const self = bundleInstanceOf(instance as object) as TimerInstance;
  await inInstanceQueue(self, () => runTimerMethod(self, name, args, deps, { id: timerId(self, name, args) }));
  await settleAfterReply(self.state);
}

/** What `makeIntegrationDoNamespace` hands `fire`: the object of an id, created if it is new. */
export type TimerNamespace = DurableObjectNamespace & { readonly __bynkInstance?: (id: string) => TimerInstance };

/** `fire` in a `system` case: the instance lives in the participant's own in-process namespace. */
export async function fireTimerIn(namespace: unknown, key: unknown, name: string, args: readonly unknown[], jurisdiction?: string): Promise<void> {
  const ns = namespace as TimerNamespace | null;
  if (ns?.__bynkInstance === undefined) {
    throw new Error("`fire` runs a timer of an agent the harness stands up in process, and this namespace is not one");
  }
  const id = serialiseAgentKey(key);
  const scoped = jurisdiction === undefined || ns.jurisdiction === undefined ? id : String(ns.jurisdiction(jurisdiction).idFromName(id));
  const self = ns.__bynkInstance(scoped) as TimerInstance & { __key?: unknown; __bynkTimerDeps(): unknown };
  await inInstanceQueue(self, async () => {
    self.__key = key;
    await runTimerMethod(self, name, args, self.__bynkTimerDeps(), { id: timerId(self, name, args) });
  });
  await settleAfterReply(self.state);
}

// #1653: the `__` aliases emitted code imports.
export { useTimerHarness as __bynkUseTimers, advanceTimers as __bynkAdvanceTimers, fireTimer as __bynkFireTimer, fireTimerIn as __bynkFireTimerIn };
