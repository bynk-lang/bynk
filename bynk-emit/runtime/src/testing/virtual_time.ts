export let __bynkClockNow = 0;
export interface __BynkTimer {
  at: number;
  effect: boolean;
  seq: number;
  fire: () => void;
}
export let __bynkTimerQueue: __BynkTimer[] = [];
export let __bynkTimerSeq = 0;
export let __bynkInflight = 0;
export let __bynkVirtual = 0;
// #5206: how many real milliseconds a drive waits with nothing moving before it fails the case
// instead of waiting on. "Nothing moving" is no timer fired, no capability call issued or settled,
// and no stub started or finished waiting: a call into a real provider that is merely slow (a
// database starting, a heavy query) still settles within it, and one that does not is a stall.
export const __BYNK_STALL_MS = 30000;
export let __bynkProgress = 0;
export const __bynkCounted = new globalThis.WeakSet<object>();
// #5206: the object behind each counting layer `__bynkTrackDeps` lays over a capability, found by
// the layer. A recorder (`__bynkRecordDeps`) wraps the operations of THAT object, never the
// counting layer, so what it records is seen by every caller (a provider holding the raw capability
// included) while only a call made through `deps` is counted in flight: whether a case observes
// must not change what is counted. Held on `globalThis` so the recorder finds it whether or not
// this module is spliced beside it.
export const __bynkRawOf: WeakMap<object, object> = ((globalThis as unknown as { __bynkRawOf?: WeakMap<object, object> }).__bynkRawOf ??= new globalThis.WeakMap());
export function __bynkResetVirtualTime(): void {
  __bynkClockNow = 0;
  __bynkTimerQueue = [];
  __bynkTimerSeq = 0;
  __bynkInflight = 0;
  __bynkVirtual = 0;
  __bynkProgress = 0;
}
export function __bynkTakeTimer(upTo: number): __BynkTimer | undefined {
  let best = -1;
  for (let i = 0; i < __bynkTimerQueue.length; i++) {
    const t = __bynkTimerQueue[i]!;
    if (t.at > upTo) continue;
    if (best < 0) {
      best = i;
      continue;
    }
    const b = __bynkTimerQueue[best]!;
    if (t.at !== b.at ? t.at < b.at : t.effect !== b.effect ? t.effect : t.seq < b.seq) best = i;
  }
  return best < 0 ? undefined : __bynkTimerQueue.splice(best, 1)[0];
}
// Fires every due timer in one synchronous loop, so an effect's completion and a
// `within` deadline due at the same instant would race through microtasks, and the
// deadline could win. That cannot happen today: `advance` runs between settled
// addressed calls, when every deadline has been cleared and abandoned sleepers have
// drained. Auto-advance (`__bynkDriveUntil`) is the path that runs while a call is
// in flight, and it yields a macrotask between firings, so ties go to the effect.
export function __bynkAdvanceClock(by: number): void {
  if (!(by >= 0)) throw new globalThis.Error(`\`advance Clock by\` takes a non-negative Duration, but got ${by} ms`);
  const target = __bynkClockNow + by;
  for (let t = __bynkTakeTimer(target); t !== undefined; t = __bynkTakeTimer(target)) {
    __bynkClockNow = globalThis.Math.max(__bynkClockNow, t.at);
    __bynkProgress++;
    t.fire();
  }
  __bynkClockNow = target;
}
export const __bynkClock = { async now(): Promise<number> { return __bynkClockNow; } };
export const __bynkTimers = {
  set(fn: () => void, ms: number): unknown {
    const t: __BynkTimer = { at: __bynkClockNow + ms, effect: false, seq: __bynkTimerSeq++, fire: fn };
    __bynkProgress++;
    __bynkTimerQueue.push(t);
    return t;
  },
  clear(handle: unknown): void {
    const i = __bynkTimerQueue.indexOf(handle as __BynkTimer);
    if (i >= 0) __bynkTimerQueue.splice(i, 1);
  },
};
export function __bynkSleep(ms: number): Promise<void> {
  if (!(ms >= 0)) throw new globalThis.Error(`\`stub … after\` takes a non-negative Duration, but got ${ms} ms`);
  __bynkVirtual++;
  __bynkProgress++;
  return new globalThis.Promise<void>((resolve) => {
    __bynkTimerQueue.push({
      at: __bynkClockNow + ms,
      effect: true,
      seq: __bynkTimerSeq++,
      fire: () => {
        __bynkVirtual--;
        __bynkProgress++;
        resolve();
      },
    });
  });
}
export function __bynkNever(): Promise<never> {
  __bynkVirtual++;
  __bynkProgress++;
  return new globalThis.Promise<never>(() => {});
}
export function __bynkTrackDeps(deps: any): void {
  __bynkResetVirtualTime();
  for (const cap of globalThis.Object.keys(deps)) {
    const impl = deps[cap];
    if (cap.startsWith("__") || impl === null || typeof impl !== "object") continue;
    const counting: object = new globalThis.Proxy(impl, {
      get(target, prop) {
        const v = (target as any)[prop];
        if (typeof v !== "function") return v;
        return (...args: any[]) => {
          const r = v.apply(target, args);
          // A wrapper the recording proxy lays over this one returns the very
          // same promise, which must not be counted twice.
          if (r !== null && typeof r === "object" && typeof r.then === "function" && !__bynkCounted.has(r)) {
            __bynkCounted.add(r);
            __bynkInflight++;
            __bynkProgress++;
            const done = () => {
              __bynkInflight--;
              __bynkProgress++;
            };
            r.then(done, done);
          }
          return r;
        };
      },
    });
    __bynkRawOf.set(counting, impl);
    deps[cap] = counting;
  }
}
export function __bynkStallMessage(): string {
  return (
    `bynk: an effect did not settle: ${__bynkInflight} capability call(s) in flight, ${__bynkVirtual} waiting on virtual time, ` +
    `${__bynkTimerQueue.length} timer(s) pending, and nothing has moved for ${__BYNK_STALL_MS / 1000}s of real time. ` +
    "Auto-advance moves the clock only when every capability call in flight is a `stub … after` or `never`; " +
    "check for a non-stub call nested under a `within`."
  );
}
export async function __bynkDriveUntil(done: () => boolean, stuckThrows: boolean): Promise<void> {
  let seen = __bynkProgress;
  let since = globalThis.Date.now();
  for (;;) {
    await new globalThis.Promise<void>((resolve) => globalThis.setTimeout(resolve, 0));
    if (done()) return;
    // #5206: a drive that cannot move fails the case with the state it is in, never waits for ever.
    if (__bynkProgress !== seen) {
      seen = __bynkProgress;
      since = globalThis.Date.now();
    } else if (globalThis.Date.now() - since >= __BYNK_STALL_MS) {
      throw new globalThis.Error(__bynkStallMessage());
    }
    // Every capability call in flight is waiting on virtual time. A call can wait
    // on several stubs at once (a provider operation in a `par` block), so the
    // sleepers may outnumber the calls, never the other way round.
    if (__bynkInflight > 0 && __bynkVirtual >= __bynkInflight) {
      const t = __bynkTakeTimer(globalThis.Infinity);
      if (t === undefined) {
        if (stuckThrows) throw new globalThis.Error("bynk: the call can never complete: every capability call in flight is a `stub … never`, and no timer is pending");
        return;
      }
      __bynkClockNow = globalThis.Math.max(__bynkClockNow, t.at);
      __bynkProgress++;
      t.fire();
    }
  }
}
export async function __bynkSettleVirtual<T>(deps: object & { __exec?: { pending: Promise<unknown>[] } }, call: Promise<T>): Promise<T> {
  const outcome = { finished: false, ok: false, value: undefined as T | undefined, error: undefined as unknown };
  call.then(
    (value) => {
      outcome.finished = true;
      outcome.ok = true;
      outcome.value = value;
    },
    (error) => {
      outcome.finished = true;
      outcome.error = error;
    },
  );
  await __bynkDriveUntil(() => outcome.finished, true);
  const pending = deps.__exec?.pending;
  while (pending !== undefined && pending.length > 0) {
    const batch = pending.splice(0);
    let settled = 0;
    for (const p of batch) {
      p.then(() => settled++, () => settled++);
    }
    await __bynkDriveUntil(() => settled === batch.length, false);
  }
  if (!outcome.ok) throw outcome.error;
  return outcome.value as T;
}
