// The Worker's `tail()` export (#3517): a Tail Worker receives the trace events of the Workers
// that name it as a consumer. The export is a short call into `handleTail`, which decodes
// each platform item into the first-party `TraceEvent` (leniently: nothing the platform adds
// or omits escapes as a throw) and runs the `from tail` handler under `ctx.waitUntil`, so
// the handler can outlive the delivery without delaying it. A fault in the handler is logged
// by its type only: a trace event can carry user data, so no part of one is logged.

import { Some, None, type Option } from "./result.ts";

/** The outcome of the traced invocation; an outcome this compiler does not know reads `OutcomeUnknown`. */
type TraceOutcome =
  | { readonly tag: "OutcomeOk" }
  | { readonly tag: "OutcomeException" }
  | { readonly tag: "OutcomeExceededCpu" }
  | { readonly tag: "OutcomeExceededMemory" }
  | { readonly tag: "OutcomeCanceled" }
  | { readonly tag: "OutcomeStreamDisconnected" }
  | { readonly tag: "OutcomeScriptNotFound" }
  | { readonly tag: "OutcomeUnknown" };

type TraceLevel =
  | { readonly tag: "LevelLog" }
  | { readonly tag: "LevelDebug" }
  | { readonly tag: "LevelInfo" }
  | { readonly tag: "LevelWarn" }
  | { readonly tag: "LevelError" }
  | { readonly tag: "LevelOther" };

interface TraceRequest {
  readonly method: string;
  readonly path: string;
}

interface TraceSchedule {
  readonly cron: string;
  readonly at: number;
}

interface TraceLog {
  readonly level: TraceLevel;
  readonly at: Option<number>;
  readonly message: string;
}

interface TraceException {
  readonly name: string;
  readonly message: string;
  readonly at: Option<number>;
  readonly stack: Option<string>;
}

interface TraceEvent {
  readonly outcome: TraceOutcome;
  readonly scriptName: Option<string>;
  readonly version: Option<string>;
  readonly commit: Option<string>;
  readonly at: Option<number>;
  readonly request: Option<TraceRequest>;
  readonly status: Option<number>;
  readonly schedule: Option<TraceSchedule>;
  readonly logs: readonly TraceLog[];
  readonly exceptions: readonly TraceException[];
}

/** The execution context a `tail()` export is handed; only `waitUntil` is used. */
interface TailContext {
  waitUntil(promise: Promise<unknown>): void;
}

type TailLog = (line: string) => void;

const OUTCOMES: Readonly<Record<string, TraceOutcome["tag"]>> = {
  ok: "OutcomeOk",
  exception: "OutcomeException",
  exceededCpu: "OutcomeExceededCpu",
  exceededMemory: "OutcomeExceededMemory",
  canceled: "OutcomeCanceled",
  streamDisconnected: "OutcomeStreamDisconnected",
  scriptNotFound: "OutcomeScriptNotFound",
};

const LEVELS: Readonly<Record<string, TraceLevel["tag"]>> = {
  log: "LevelLog",
  debug: "LevelDebug",
  info: "LevelInfo",
  warn: "LevelWarn",
  error: "LevelError",
};

const MAX_MESSAGE = 4096;
/** Longer than `MAX_MESSAGE`: a stack opens with the message, and its frames come after. */
const MAX_STACK = 16384;

function record(v: unknown): Record<string, unknown> | undefined {
  return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : undefined;
}

function text(v: unknown): Option<string> {
  return typeof v === "string" ? Some(v) : None;
}

/** An epoch-millisecond timestamp, or `None` when absent or not a finite integer. */
function instant(v: unknown): Option<number> {
  return typeof v === "number" && Number.isSafeInteger(v) ? Some(v) : None;
}

function messageText(v: unknown): string {
  // A log item with no message has none to show, not the text `undefined` or `null`.
  if (v === undefined || v === null) return "";
  const parts = Array.isArray(v) ? v : [v];
  const s = parts.map((p) => (typeof p === "string" ? p : safeJson(p))).join(" ");
  return capped(s, MAX_MESSAGE);
}

function capped(s: string, max: number): string {
  if (s.length <= max) return s;
  // The cap counts UTF-16 units, so a cut can land between the halves of a surrogate pair.
  const cut = s.slice(0, max);
  const last = cut.charCodeAt(cut.length - 1);
  return last >= 0xd800 && last <= 0xdbff ? cut.slice(0, -1) : cut;
}

function safeJson(v: unknown): string {
  try {
    const s = JSON.stringify(v);
    return s === undefined ? String(v) : s;
  } catch {
    return String(v);
  }
}

/** The path of a request URL, or `/` when it cannot be read. The query is dropped. */
function pathOf(url: unknown): string {
  if (typeof url !== "string") return "/";
  try {
    return new URL(url).pathname;
  } catch {
    return "/";
  }
}

/** The schedule of a Cron Trigger's event. A Durable Object alarm has a `scheduledTime` and no `cron`. */
function scheduleOf(event: Record<string, unknown> | undefined): Option<TraceSchedule> {
  const at = instant(event?.scheduledTime);
  return typeof event?.cron === "string" && at.tag === "Some" ? Some({ cron: event.cron, at: at.value }) : None;
}

/** The version id the platform names, which is an object (`{ id, tag, message }`) or a bare string. */
function versionOf(v: unknown): Option<string> {
  if (typeof v === "string") return Some(v);
  const id = record(v)?.id;
  return typeof id === "string" ? Some(id) : None;
}

/**
 * The commit a Worker's own line names (`logCommit` in `traceparent.ts`), or `undefined`: the platform
 * gives a Tail Worker the version's id alone, without the message `bynk deploy` wrote the commit in.
 */
function commitIn(log: TraceLog): string | undefined {
  if (log.level.tag !== "LevelInfo") return undefined;
  return /^built from commit ((?:[0-9a-f]{40}|[0-9a-f]{64})(?:-dirty)?)$/.exec(log.message)?.[1];
}

/**
 * One platform trace item as a `TraceEvent`. Lenient by design: an unknown outcome is
 * `OutcomeUnknown`, a null `scriptName` or `eventTimestamp` is `None`, and an event that
 * is not a `fetch` has no request and no status. Only a Cron Trigger's has a schedule.
 */
export function decodeTraceEvent(item: unknown): TraceEvent {
  const it = record(item) ?? {};
  const event = record(it.event);
  const req = record(event?.request);
  const res = record(event?.response);
  const lines: TraceLog[] = (Array.isArray(it.logs) ? it.logs : []).map((l) => {
    const r = record(l) ?? {};
    const level = typeof r.level === "string" ? LEVELS[r.level] : undefined;
    return {
      level: { tag: level ?? "LevelOther" },
      at: instant(r.timestamp),
      message: messageText(r.message),
    };
  });
  // The line is the event's `commit`, so it isn't one of its `logs` too.
  const logs = lines.filter((l) => commitIn(l) === undefined);
  const commit = lines.map(commitIn).find((c) => c !== undefined);
  const exceptions: TraceException[] = (Array.isArray(it.exceptions) ? it.exceptions : []).map((x) => {
    const r = record(x) ?? {};
    return {
      name: typeof r.name === "string" ? r.name : "Error",
      message: typeof r.message === "string" ? r.message : "",
      at: instant(r.timestamp),
      stack: typeof r.stack === "string" ? Some(capped(r.stack, MAX_STACK)) : None,
    };
  });
  const status = res?.status;
  return {
    outcome: { tag: (typeof it.outcome === "string" ? OUTCOMES[it.outcome] : undefined) ?? "OutcomeUnknown" },
    scriptName: text(it.scriptName),
    version: versionOf(it.scriptVersion),
    commit: text(commit),
    at: instant(it.eventTimestamp),
    request:
      req === undefined
        ? None
        : Some({ method: typeof req.method === "string" ? req.method : "GET", path: pathOf(req.url) }),
    status: typeof status === "number" && Number.isSafeInteger(status) ? Some(status) : None,
    schedule: scheduleOf(event),
    logs,
    exceptions,
  };
}

function errorName(e: unknown): string {
  return e instanceof Error ? e.name : typeof e;
}

const defaultLog: TailLog = (line) => globalThis.console.warn(line);

/**
 * What the Worker's `tail()` export runs. The batch is decoded, then `run` (the `from tail`
 * handler, built inside the guard) runs under `ctx.waitUntil` when there is one; nothing
 * escapes as a throw, because a Tail Worker's failure has no one to report to.
 */
export function handleTail(
  items: unknown,
  run: (events: TraceEvent[]) => unknown,
  ctx?: TailContext,
  log: TailLog = defaultLog,
): Promise<void> {
  const work = (async () => {
    try {
      const events = (Array.isArray(items) ? items : []).map(decodeTraceEvent);
      await run(events);
    } catch (e) {
      log(`tail: handler faulted (${errorName(e)})`);
    }
  })();
  if (ctx !== undefined && typeof ctx.waitUntil === "function") {
    ctx.waitUntil(work);
    return Promise.resolve();
  }
  return work;
}

// #1653: the `__` aliases emitted code imports.
export { handleTail as __handleTail };
