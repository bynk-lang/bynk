import { __bynkShow } from "./expectation.ts";

// #3541: `report` records a detached failure on the case, as the HTTP and service double's does (send.ts), so a detached `Err` in a cron or queue handler is counted in `detached_failures` and not left to `console.error`.
export type __BynkJobDetachReport = { kind: string; site: string; type: string | null; variant: string | null };
export type __BynkJobExec = { pending: Promise<unknown>[]; waitUntil(promise: Promise<unknown>): void; report(record: __BynkJobDetachReport): void; __bynkResult?: unknown };
export function __bynkJobExec(): __BynkJobExec {
  const pending: Promise<unknown>[] = [];
  const reports = ((globalThis as unknown as { __bynkDetachedReports?: __BynkJobDetachReport[] }).__bynkDetachedReports ??= []);
  return { pending, waitUntil(promise: Promise<unknown>): void { pending.push(promise); }, report(record: __BynkJobDetachReport): void { reports.push(record); } };
}
export async function __bynkJobSettle(exec: __BynkJobExec, run: Promise<void>): Promise<void> {
  await run;
  while (exec.pending.length > 0) {
    await Promise.allSettled(exec.pending.splice(0));
  }
}
export function __bynkFault(what: string, e: unknown): Error {
  return new globalThis.Error(`${what} faulted: ${e instanceof globalThis.Error ? e.message : globalThis.String(e)}`);
}
export async function __bynkScheduled<T>(cron: string, run: (exec: __BynkJobExec) => Promise<void>): Promise<T> {
  const exec = __bynkJobExec();
  const log = globalThis.console.error;
  // #3872: the entry reports an `Err` run (a structured record, and a fault to the platform). The double records
  // that report without counting it (the list is this case's: reset per call): the case reads the `Err` as the result, so counting would report it twice.
  const cronReports: unknown[] = ((globalThis as unknown as { __bynkCronReports?: unknown[] }).__bynkCronReports = []);
  globalThis.console.error = (...args: unknown[]): void => {
    const record = args[0] as { message?: unknown } | null;
    if (typeof record === "object" && record !== null && record.message === "a cron run returned Err") cronReports.push(record);
    else log(...args);
  };
  try {
    await __bynkJobSettle(exec, run(exec));
  } catch (e) {
    throw __bynkFault(`the cron handler for "${cron}"`, e);
  } finally {
    globalThis.console.error = log;
  }
  if (!("__bynkResult" in exec)) throw new globalThis.Error(`the Worker ran no cron handler for "${cron}"`);
  return exec.__bynkResult as T;
}
export type __BynkQueueMessage = { readonly id: string; readonly timestamp: Date; readonly attempts: number; readonly body: unknown; ack(): void; retry(options?: { delaySeconds: number }): void };
export type __BynkQueueBatch = { readonly queue: string; readonly messages: ReadonlyArray<__BynkQueueMessage>; ackAll(): void; retryAll(): void };
export async function __bynkDeliver<T>(queue: string, body: unknown, delivery: { attempts: number; sentAt: number } | undefined, run: (batch: __BynkQueueBatch, exec: __BynkJobExec) => Promise<void>): Promise<T | { readonly tag: "Undecodable" }> {
  const wire: unknown = globalThis.JSON.parse(globalThis.JSON.stringify(body ?? null));
  let verdict: { tag: "Ack" } | { tag: "Retry"; reason: string } | { tag: "RetryAfter"; reason: string; delay: number } | undefined;
  let reason = "";
  let undecodable = false;
  const message: __BynkQueueMessage = {
    id: "bynk-test-message-1", timestamp: new globalThis.Date(delivery?.sentAt ?? 0), attempts: delivery?.attempts ?? 1, body: wire,
    ack(): void { verdict ??= { tag: "Ack" }; },
    // #3881: a `RetryAfter` retries with `delaySeconds`; the case reads the delay back as a `Duration`.
    retry(options?: { delaySeconds: number }): void { verdict ??= options === undefined ? { tag: "Retry", reason } : { tag: "RetryAfter", reason, delay: options.delaySeconds * 1000 }; },
  };
  const batch: __BynkQueueBatch = { queue, messages: [message], ackAll(): void { message.ack(); }, retryAll(): void { message.retry(); } };
  const exec = __bynkJobExec();
  const log = globalThis.console.error;
  const prefix = `queue ${queue} `;
  // The entry logs why it retries; that becomes the `Retry`'s reason.
  globalThis.console.error = (...args: unknown[]): void => {
    const label = args[0];
    if (typeof label !== "string" || !label.startsWith(prefix)) { log(...args); return; }
    const what = label.slice(prefix.length);
    // #3878: the entry settled an undecodable body (dead-lettered or dropped, then acked): the case reads `Undecodable`.
    if (what === "undecodable") { undecodable = true; return; }
    // #3881: the entry clamped a `RetryAfter` delay; it is not the verdict's reason.
    if (what === "retry delay clamped") return;
    const detail = typeof args[1] === "string" ? args[1] : __bynkShow(args[1]);
    reason = what === "retry" ? detail : `${what}: ${detail}`;
  };
  try {
    await __bynkJobSettle(exec, run(batch, exec));
  } catch (e) {
    throw __bynkFault(`the consumer of queue "${queue}"`, e);
  } finally {
    globalThis.console.error = log;
  }
  if (undecodable && (verdict as { tag: string } | undefined)?.tag === "Ack") return { tag: "Undecodable" } as T;
  return (verdict ?? { tag: "Retry", reason: "the consumer neither acked nor retried the message" }) as T;
}
/**
 * Queue-batch-handler track, slice 5: a `system` case's `svc.batch(messages)`. Calls the Worker's real `queue` entry with one
 * message double per body, recording each `ack()`/`retry()` and the batch's `ackAll()`/`retryAll()`, and reads each position's
 * settlement as Cloudflare does: a message's own call beats the batch-wide one, and the first call of either wins. A message the
 * entry settled before the handler ran (an undecodable body, or one the consumer's `by` refused) is `skipped`, not `acked`.
 */
export async function __bynkDeliverBatch(queue: string, bodies: ReadonlyArray<unknown>, deliveries: ReadonlyArray<{ attempts: number; sentAt: number }> | undefined, run: (batch: __BynkQueueBatch, exec: __BynkJobExec) => Promise<void>): Promise<{ acked: number[]; retried: number[]; skipped: number[] }> {
  if (deliveries !== undefined && deliveries.length !== bodies.length) {
    throw new globalThis.Error(`svc.batch pairs each message with its delivery, but ${bodies.length} message(s) were given with ${deliveries.length} deliver${deliveries.length === 1 ? "y" : "ies"}`);
  }
  const own: Array<"ack" | "retry" | undefined> = bodies.map(() => undefined);
  const skipped = new globalThis.Set<number>();
  let wide: "ack" | "retry" | undefined;
  // The entry reports a message it settles itself, then acks it: the next settlement is that message's.
  let entrySettled = false;
  const settle = (i: number, verdict: "ack" | "retry"): void => {
    own[i] ??= verdict;
    if (entrySettled && verdict === "ack") skipped.add(i);
    entrySettled = false;
  };
  const messages: ReadonlyArray<__BynkQueueMessage> = bodies.map((body, i) => ({
    id: `bynk-test-message-${i + 1}`, timestamp: new globalThis.Date(deliveries?.[i]?.sentAt ?? 0), attempts: deliveries?.[i]?.attempts ?? 1,
    body: globalThis.JSON.parse(globalThis.JSON.stringify(body ?? null)) as unknown,
    ack(): void { settle(i, "ack"); },
    retry(): void { settle(i, "retry"); },
  }));
  const batch: __BynkQueueBatch = { queue, messages, ackAll(): void { wide ??= "ack"; }, retryAll(): void { wide ??= "retry"; } };
  const exec = __bynkJobExec();
  const log = globalThis.console.error;
  const prefix = `queue ${queue} `;
  globalThis.console.error = (...args: unknown[]): void => {
    const label = args[0];
    if (typeof label !== "string" || !label.startsWith(prefix)) { log(...args); return; }
    const what = label.slice(prefix.length);
    if (what === "undecodable" || what === "refused") entrySettled = true;
  };
  try {
    await __bynkJobSettle(exec, run(batch, exec));
  } catch (e) {
    throw __bynkFault(`the consumer of queue "${queue}"`, e);
  } finally {
    globalThis.console.error = log;
  }
  const outcome: { acked: number[]; retried: number[]; skipped: number[] } = { acked: [], retried: [], skipped: [] };
  own.forEach((verdict, i) => {
    const settled = verdict ?? wide;
    if (settled === undefined) throw new globalThis.Error(`the consumer of queue "${queue}" left message ${i} neither acked nor retried`);
    (skipped.has(i) ? outcome.skipped : settled === "ack" ? outcome.acked : outcome.retried).push(i);
  });
  return outcome;
}
// #3517: a case's `TraceEvent` as the item the platform hands a Tail Worker, so the Worker's real `tail()` entry decodes it. Only what the entry reads is written; a missing `Option` is left out, as the platform leaves it out.
const __bynkTailOutcomes: Readonly<Record<string, string>> = { OutcomeOk: "ok", OutcomeException: "exception", OutcomeExceededCpu: "exceededCpu", OutcomeExceededMemory: "exceededMemory", OutcomeCanceled: "canceled", OutcomeStreamDisconnected: "streamDisconnected", OutcomeScriptNotFound: "scriptNotFound" };
const __bynkTailLevels: Readonly<Record<string, string>> = { LevelLog: "log", LevelDebug: "debug", LevelInfo: "info", LevelWarn: "warn", LevelError: "error" };
export function __bynkTailItem(e: any): unknown {
  const some = (o: any): boolean => o.tag === "Some";
  const item: Record<string, unknown> = { outcome: __bynkTailOutcomes[e.outcome.tag] ?? "unknown", scriptName: some(e.scriptName) ? e.scriptName.value : null, eventTimestamp: some(e.at) ? e.at.value : null };
  if (some(e.version)) item.scriptVersion = { id: e.version.value };
  if (some(e.request) || some(e.status) || some(e.schedule)) {
    const event: Record<string, unknown> = {};
    if (some(e.request)) event.request = { method: e.request.value.method, url: `https://worker.example${e.request.value.path}` };
    if (some(e.status)) event.response = { status: e.status.value };
    if (some(e.schedule)) Object.assign(event, { cron: e.schedule.value.cron, scheduledTime: e.schedule.value.at });
    item.event = event;
  }
  item.logs = (e.logs as ReadonlyArray<any>).map((l) => ({ level: __bynkTailLevels[l.level.tag] ?? "other", timestamp: some(l.at) ? l.at.value : null, message: [l.message] }));
  // As a Worker names its commit: in a line it logs (`logCommit`).
  if (some(e.commit)) (item.logs as unknown[]).push({ level: "info", timestamp: null, message: [`built from commit ${e.commit.value}`] });
  item.exceptions = (e.exceptions as ReadonlyArray<any>).map((x) => ({ name: x.name, message: x.message, timestamp: some(x.at) ? x.at.value : null, ...(some(x.stack) ? { stack: x.stack.value } : {}) }));
  return item;
}
export async function __bynkDeliverTail(events: ReadonlyArray<unknown>, run: (items: unknown[], exec: __BynkJobExec) => Promise<void>): Promise<void> {
  const exec = __bynkJobExec();
  // The entry never throws (a Tail Worker has no one to report to): it logs a fault by its error type and
  // returns. The case would pass whatever the handler did, so the fault it logs is read back and fails the case.
  const warn = globalThis.console.warn;
  const faults: string[] = [];
  globalThis.console.warn = (...args: unknown[]): void => {
    const line = args[0];
    if (typeof line === "string" && line.startsWith("tail: handler faulted")) faults.push(line);
    else warn(...args);
  };
  try {
    await __bynkJobSettle(exec, run(events.map(__bynkTailItem), exec));
  } finally {
    globalThis.console.warn = warn;
  }
  if (faults.length > 0) throw new globalThis.Error(`the tail handler faulted: ${faults[0]}`);
}
