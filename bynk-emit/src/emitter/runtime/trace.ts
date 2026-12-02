// `bynk dev --trace-events` (#3580, ADR 0640): per-request step recording.
//
// This module is reached only by a build that asked for traces: `bynk dev
// --trace-events`, or a `bynk deploy` for an environment whose `trace_sample` is
// above zero (#3790). A deploy build that asks for none never emits it (ADR 0615:
// a runtime module is emitted only when emitted code imports it). The existing
// runtime modules are not edited: the emitter
// wraps the three sites it traces (a cross-context call, an agent call, a
// capability op) in `traceStep`, and wraps the generated `fetch` in
// `traceFetch`.
//
// Recording only observes. It never changes what a wrapped call returns or
// throws, and it carries no argument values (kinds, targets, spans, timings and
// outcomes only).
//
// The request scope is `AsyncLocalStorage`, found through
// `process.getBuiltinModule("node:async_hooks")` as `storage.ts` finds
// `node:sqlite`, because a generated project has no `@types/node`. The dev build
// adds the `nodejs_als` compatibility flag. Where the module is unavailable the
// request still answers and is recorded with no steps.

/** The `.bynk` call site that made a step. */
export interface TraceSpan {
  file: string;
  line: number;
  col: number;
}

export type TraceStepKind = "capability" | "call" | "agent";

export interface TraceStep {
  kind: TraceStepKind;
  target: string;
  span: TraceSpan | null;
  /**
   * When the step began, in milliseconds after its request began: the same clock as the request's
   * `duration_ms`, so `[start_ms, start_ms + ms)` places the step on the request's timeline. Steps
   * that overlap are concurrent; the gap between one step's end and the next's start is the handler's
   * own time (#3787).
   */
  start_ms: number;
  ms: number;
  outcome: "ok" | "fault" | "pending";
  /** A cross-context call: the id its callee's own request record will carry. */
  request?: string;
}

interface TraceRecord {
  id: string;
  /** `now()` when the request began, which each step's `start_ms` is measured from. */
  started: number;
  /** The caller's request id, when an internal call carried one. */
  parent: string | null;
  /** The step begun most recently, which `traceBinding` reads its child id from. */
  last: TraceStep | undefined;
  steps: TraceStep[];
  truncated: boolean;
  fault: string | null;
  /** The call gate accepted this internal call's signature (`traceVerified`). */
  verified: boolean;
}

/** The request id a caller gives its callee, so the callee's record carries it. */
export const TRACE_REQUEST_HEADER = "x-bynk-trace-request";
/** The caller's own request id, which the callee's record reports as its `parent`. */
export const TRACE_PARENT_HEADER = "x-bynk-trace-parent";

/** The prefix `bynk dev` recognises on a Worker's stdout (`pump_output`). */
export const TRACE_PREFIX = "__bynk_trace:";

/** Steps kept per request; a request that makes more sets `truncated`. */
export const TRACE_STEP_LIMIT = 200;

interface ScopeStore {
  getStore(): TraceRecord | undefined;
  run<R>(store: TraceRecord, fn: () => R): R;
}

let scope: ScopeStore | undefined | null = null;

function requestScope(): ScopeStore | undefined {
  if (scope === null) {
    const host = (globalThis as {
      process?: { getBuiltinModule?(id: string): unknown };
    }).process;
    const hooks = host?.getBuiltinModule?.("node:async_hooks") as
      | { AsyncLocalStorage?: new () => ScopeStore }
      | undefined;
    scope = hooks?.AsyncLocalStorage === undefined ? undefined : new hooks.AsyncLocalStorage();
  }
  return scope;
}

function now(): number {
  return globalThis.performance.now();
}

/**
 * Begin one step on the current request and return the function that settles
 * it: `traceStep(kind, target, span)(call)`. The emitter wraps a call
 * expression as the argument, so its arguments evaluate (and may contain
 * `await`) exactly where they did. The step begins, and its clock starts, when
 * the wrapped expression starts evaluating, so steps are in the order their
 * calls begin. An effectful call is bound with `<-` and so is hoisted out of
 * argument position; an argument that were itself a traced call would list after
 * the call it is an argument to, and be inside its timing.
 *
 * A result that is a promise is timed to its settlement and returned as a
 * derived promise, so a wrapped site must be awaited as it is (an RPC stub's
 * pipelining and disposal are not carried over). The value or error passes
 * through untouched. A step still unsettled when the response is ready, or whose
 * call or arguments threw synchronously, is reported as `pending`. Outside a
 * traced request this returns the identity.
 */
export function traceStep(
  kind: TraceStepKind,
  target: string,
  span: TraceSpan | null,
): <T>(result: T) => T {
  const record = scope === null || scope === undefined ? undefined : scope.getStore();
  if (record === undefined) return (result) => result;
  const started = now();
  const step: TraceStep = { kind, target, span, start_ms: started - record.started, ms: 0, outcome: "pending" };
  if (record.steps.length >= TRACE_STEP_LIMIT) {
    record.truncated = true;
    record.last = undefined;
    return (result) => result;
  }
  if (kind === "call") step.request = globalThis.crypto.randomUUID();
  record.steps.push(step);
  record.last = step;
  const settle = (outcome: "ok" | "fault"): void => {
    step.ms = now() - started;
    step.outcome = outcome;
  };
  return <T>(result: T): T => {
    const then = (result as { then?: unknown } | null | undefined)?.then;
    if (typeof then !== "function") {
      settle("ok");
      return result;
    }
    return (result as unknown as PromiseLike<unknown>).then(
      (value) => {
        settle("ok");
        return value;
      },
      (e: unknown) => {
        settle("fault");
        throw e;
      },
    ) as unknown as T;
  };
}

/**
 * A Service Binding whose requests carry this request's id and the id its call
 * step gave the callee, so the callee's record names its parent. The emitter
 * wraps the binding it hands `callService` in a traced build, so `boundary.ts` is
 * untouched; the signature `callService` adds does not cover these headers. Outside
 * a traced request the binding is used as it is.
 */
export function traceBinding<B extends { fetch(request: Request): Promise<Response> }>(binding: B): B {
  const record = scope === null || scope === undefined ? undefined : scope.getStore();
  if (record === undefined) return binding;
  const child = record.last?.kind === "call" ? record.last.request : undefined;
  const parent = record.id;
  return {
    fetch(request: Request): Promise<Response> {
      const headers = new globalThis.Headers(request.headers);
      headers.set(TRACE_PARENT_HEADER, parent);
      if (child !== undefined) headers.set(TRACE_REQUEST_HEADER, child);
      return binding.fetch(new globalThis.Request(request, { headers }));
    },
  } as B;
}

/** Record the fault the generated `fetch` caught, so the request's line carries it. */
export function traceFault(error: unknown): void {
  const record = scope === null || scope === undefined ? undefined : scope.getStore();
  if (record !== undefined) traceFaultOn(record, error);
}

/**
 * The generated call gate passes `__verifyCall`'s answer through here: a string is the verified
 * body, and the request's record is marked verified; a `Response` is a refusal and is returned as
 * it is. Outside a recorded request this is the identity.
 */
export function traceVerified<T>(result: T): T {
  const record = scope === null || scope === undefined ? undefined : scope.getStore();
  if (record !== undefined && typeof result === "string") record.verified = true;
  return result;
}

/** `sample` is in parts per million: `1_000_000` records every request. */
export const TRACE_SAMPLE_ALWAYS = 1_000_000;

/**
 * Serve one request under a record and print it as a `__bynk_trace:` line when
 * the response is ready. A rejection from `inner` is recorded and rethrown.
 *
 * #3790: a deployed Worker passes `sample` (parts per million). Only a request
 * from outside draws against it; an internal call between Workers never draws,
 * and is recorded only when it joins its caller's trace (it carries the parent
 * header), so the rate holds at the entry Worker and a sampled call tree is whole.
 * An unsampled request is `inner` itself: the work added is the draw and a branch.
 * Without `sample` (`bynk dev --trace-events`) every request is recorded.
 *
 * The prefix `/_bynk/call/` is reachable from outside, and this runs before the
 * call's signature is verified, so on a deployed Worker an internal call's record is
 * printed only if the call gate accepted it (`traceVerified`): an unsigned sender, or a
 * request no handler of this Worker takes, cannot write a trace line, choose an id or
 * claim a parent.
 */
export async function traceFetch<E, C>(
  context: string,
  inner: (request: Request, env: E, ctx: C) => Promise<Response>,
  request: Request,
  env: E,
  ctx: C,
  sample?: number,
): Promise<Response> {
  const url = new globalThis.URL(request.url);
  // The ids ride only on an internal call between Workers, so a request from
  // outside cannot choose its own id or claim a parent.
  const internal = url.pathname.startsWith("/_bynk/call/");
  if (
    sample !== undefined &&
    !(internal
      ? request.headers.get(TRACE_PARENT_HEADER) !== null
      : globalThis.Math.random() * TRACE_SAMPLE_ALWAYS < sample)
  ) {
    return inner(request, env, ctx);
  }
  const als = requestScope();
  const started = now();
  const record: TraceRecord = {
    id: (internal ? request.headers.get(TRACE_REQUEST_HEADER) : null) ?? globalThis.crypto.randomUUID(),
    started,
    parent: internal ? request.headers.get(TRACE_PARENT_HEADER) : null,
    last: undefined,
    steps: [],
    truncated: false,
    fault: null,
    verified: false,
  };
  const flush = (status: number): void => {
    // A deployed Worker prints an internal call's record only once its signature was verified.
    if (sample !== undefined && internal && !record.verified) return;
    globalThis.console.log(
      TRACE_PREFIX +
        JSON.stringify({
          context,
          id: record.id,
          parent: record.parent,
          route: `${request.method} ${url.pathname}`,
          status,
          duration_ms: now() - started,
          steps: record.steps,
          truncated: record.truncated,
          fault: record.fault,
        }),
    );
  };
  try {
    const response = await (als === undefined ? inner(request, env, ctx) : als.run(record, () => inner(request, env, ctx)));
    flush(response.status);
    return response;
  } catch (e) {
    traceFaultOn(record, e);
    flush(500);
    throw e;
  }
}

function traceFaultOn(record: TraceRecord, error: unknown): void {
  record.fault =
    error instanceof globalThis.Error ? (error.stack ?? globalThis.String(error)) : globalThis.String(error);
}

// #1653: the `__` aliases emitted code imports.
export { traceBinding as __traceBinding, traceFault as __traceFault, traceFetch as __traceFetch, traceStep as __traceStep, traceVerified as __traceVerified };
export type { TraceSpan as __TraceSpan };
