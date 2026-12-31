import type { JsonValue, BoundaryError } from "./boundary.ts";
import type { DecodeError, DecodeErrorKind } from "./errors.ts";
import type { Result, Option } from "./result.ts";
import type { ContentRange, HttpResult, SseEvent } from "./httpresult.ts";
import { logCommit, outgoingTraceparent, withTrace } from "./traceparent.ts";

// #3908: the path's segments, percent-decoded once (empty segments dropped, so
// `/items`, `/items/` and `//items` agree). `null` when a segment is not valid
// percent-encoding: no route can match such a path, and it is the client's
// error, not a fault.
export function decodePath(path: string): string[] | null {
  const out: string[] = [];
  for (const raw of path.split("/")) {
    if (raw === "") continue;
    try {
      out.push(decodeURIComponent(raw));
    } catch {
      return null;
    }
  }
  return out;
}

// Match a path pattern (e.g., "/orders/:id") against a request path.
// Returns the captured parameter map, or null on no match. Empty segments are
// insignificant (#3909: `/items`, `/items/` and `//items` are one path), and
// every segment is compared percent-decoded, a literal as much as a parameter,
// so `/caf%C3%A9` reaches `GET /café`. #3908: a path with malformed
// percent-encoding whose shape the pattern would match answers `malformed` (a
// description naming the segment's position) instead of throwing, so the route
// answers a `400 MalformedPath` before its handler, actor or body is touched.
//
// #3752 (D3, D4): a pattern whose last segment is a `*name` rest matches when the
// segments before it match (decoded, as above) and binds `name` to the rest of
// the path as received: sliced from the raw path, never rebuilt from segments, so
// it stays percent-encoded and keeps its empty segments and trailing slash
// (`/blog/*path` binds `""` for `/blog`, `"/"` for `/blog/`, `"//x"` for
// `/blog//x`). A malformed escape inside the rest is the handler's to judge. A dot
// segment inside it (`.`, `..`, or either percent-encoded), which a WHATWG URL
// never holds, answers `malformed`: defence in depth for a host that does not
// normalise. A rest never matches a path under the reserved `/_bynk/`.
export function matchPath(
  pattern: string,
  path: string,
): { params: Record<string, string>; malformed?: string } | null {
  const patternSegments = pattern.split("/").filter(Boolean);
  const last = patternSegments[patternSegments.length - 1];
  if (last !== undefined && isRestSegment(last)) {
    return matchRest(patternSegments.slice(0, -1), last.slice(1), path);
  }
  const pathSegments = path.split("/").filter(Boolean);
  if (patternSegments.length !== pathSegments.length) return null;
  const params: Record<string, string> = {};
  let malformedAt = 0;
  for (let i = 0; i < patternSegments.length; i++) {
    const p = patternSegments[i];
    let decoded: string;
    try {
      decoded = decodeURIComponent(pathSegments[i]);
    } catch {
      // No literal equals undecodable text; a parameter takes the 400 below.
      if (!p.startsWith(":")) return null;
      if (malformedAt === 0) malformedAt = i + 1;
      continue;
    }
    if (p.startsWith(":")) params[p.slice(1)] = decoded;
    else if (p !== decoded) return null;
  }
  if (malformedAt !== 0) {
    return { params: {}, malformed: `path segment ${malformedAt} is not valid percent-encoding` };
  }
  return { params };
}

// #3752 (D2): a `*name` rest segment: `*` then an identifier, the whole segment.
function isRestSegment(seg: string): boolean {
  return /^\*[A-Za-z_][A-Za-z0-9_]*$/.test(seg);
}

// #3752: whether a raw path segment is a dot segment, `.` or `..`, spelt with any
// mix of `.` and `%2e` (either case).
function isDotSegment(raw: string): boolean {
  const s = raw.replace(/%2e/gi, ".");
  return s === "." || s === "..";
}

// #3752: `matchPath` for a pattern ending in a rest: `prefix` is its segments
// before the rest, `name` the rest's name.
function matchRest(
  prefix: readonly string[],
  name: string,
  path: string,
): { params: Record<string, string>; malformed?: string } | null {
  // Walk the raw path past `prefix.length` non-empty segments; the rest is what
  // follows, from the `/` after the last of them (or the whole path at the root).
  const raw: string[] = [];
  let at = 0;
  while (raw.length < prefix.length) {
    while (path[at] === "/") at++;
    if (at >= path.length) return null;
    const end = path.indexOf("/", at);
    const stop = end === -1 ? path.length : end;
    raw.push(path.slice(at, stop));
    at = stop;
  }
  const rest = path.slice(at);
  // `/_bynk/` is Bynk's: the prefixes it serves are dispatched before any route, and a
  // rest (a root catch-all, or one after a `:name`) never takes the others.
  if (path.split("/").find((s) => s !== "") === "_bynk") return null;
  const head = prefix.length === 0 ? null : matchPath("/" + prefix.join("/"), "/" + raw.join("/"));
  if (prefix.length !== 0 && head === null) return null;
  if (head?.malformed !== undefined) return head;
  if (rest.split("/").some(isDotSegment)) {
    return { params: {}, malformed: "the path holds a `.` or `..` segment" };
  }
  return { params: { ...(head?.params ?? {}), [name]: rest } };
}

// #3909: the `Allow` of a path whose routes overlap. `base` is the `Allow` of the
// routes that match every request to the matched pattern; `extras` are routes that
// match only some of them, each with its own `Allow`, added when `path` is one of
// theirs. The union is alphabetical, as the compiler derives a single route's.
export function allowUnion(base: string, path: string, extras: readonly (readonly [string, string])[]): string {
  const methods = new Set(base.split(", "));
  for (const [pattern, allow] of extras) {
    if (matchPath(pattern, path) !== null) for (const m of allow.split(", ")) methods.add(m);
  }
  return [...methods].sort().join(", ");
}

// #3927: a page's content type, fixed: not an argument of `Page` or `PageError`.
const PAGE_CONTENT_TYPE = "text/html; charset=utf-8";

// The HTTP status code each HttpResult variant maps to. Kept in sync with
// HTTP_VARIANTS in bynk-syntax/src/ast.rs (the compiler-side source of truth).
// `RawError` and `PageError` carry their own status, so they have no row.
const HTTP_STATUS: Record<Exclude<HttpResult<unknown>["tag"], "RawError" | "PageError">, number> = {
  Ok: 200,
  Streaming: 200,
  Raw: 200,
  RawTagged: 200,
  RawStreamed: 200,
  Page: 200,
  RawCreated: 201,
  Created: 201,
  Accepted: 202,
  NoContent: 204,
  PartialContent: 206,
  MovedPermanently: 301,
  Found: 302,
  SeeOther: 303,
  NotModified: 304,
  TemporaryRedirect: 307,
  PermanentRedirect: 308,
  BadRequest: 400,
  Unauthorized: 401,
  Forbidden: 403,
  NotFound: 404,
  MethodNotAllowed: 405,
  NotAcceptable: 406,
  RequestTimeout: 408,
  Conflict: 409,
  Gone: 410,
  LengthRequired: 411,
  PreconditionFailed: 412,
  PayloadTooLarge: 413,
  UnsupportedMediaType: 415,
  UnprocessableEntity: 422,
  PreconditionRequired: 428,
  TooManyRequests: 429,
  UnavailableForLegalReasons: 451,
  ServerError: 500,
  NotImplemented: 501,
  BadGateway: 502,
  ServiceUnavailable: 503,
  GatewayTimeout: 504,
};

// Serialise an HttpResult<T> to a Response. The variant determines the HTTP
// status code; success variants carry the value as JSON, redirects emit a
// Location header, error variants carry an `{ error }` body, and the remaining
// statuses are bodyless.
// Frame a stream of event payloads as an SSE (`text/event-stream`) Response.
// Each stream element is one SSE event; a multi-line element becomes multiple
// `data:` lines, terminated by a blank line. The body is a ReadableStream, so
// this is a Web standard that runs unchanged on Workers and Node.
function sseResponse(stream: AsyncIterable<string | SseEvent>, heartbeatMs?: number): Response {
  const encoder = new TextEncoder();
  const body = pullBody(
    stream,
    (value) => {
      if (typeof value === "string") {
        return [...value.split("\n").map((line) => encoder.encode(`data: ${line}\n`)), encoder.encode("\n")];
      }
      return sseEventChunks(value).map((line) => encoder.encode(line));
    },
    // A comment line (`:`) is ignored by every `EventSource`, so it only keeps the connection warm.
    heartbeatMs === undefined ? undefined : { everyMs: heartbeatMs, chunk: encoder.encode(":\n\n") },
  );
  return new Response(body, {
    status: 200,
    headers: { "content-type": "text/event-stream", "cache-control": "no-cache" },
  });
}

// #3918: one structured event as the lines of the HTML event-stream format, `event:`, `id:` and
// `retry:` before the `data:` lines, and a blank line to end it. `data` splits on any line break
// (CRLF, LF or CR) into one `data:` line each, so an embedded break can never end the event early.
// An `event` or `id` with a line break, an `id` with NUL, or a `retry` that is not a whole
// number of milliseconds throws, which errors the body at this element, in-band, as a throw from
// the source does: a value the wire cannot carry is never written as a different one.
function sseEventChunks(e: SseEvent): string[] {
  const out: string[] = [];
  if (e.event.tag === "Some") {
    if (/[\r\n]/.test(e.event.value)) throw new Error("bynk: an SSE `event` name cannot contain a line break");
    out.push(`event: ${e.event.value}\n`);
  }
  if (e.id.tag === "Some") {
    if (/[\r\n]/.test(e.id.value)) throw new Error("bynk: an SSE `id` cannot contain a line break");
    if (e.id.value.includes("\0")) throw new Error("bynk: an SSE `id` cannot contain NUL");
    out.push(`id: ${e.id.value}\n`);
  }
  if (e.retry.tag === "Some") {
    const ms = e.retry.value;
    if (!Number.isSafeInteger(ms) || ms < 0) throw new Error("bynk: an SSE `retry` must be a whole number of milliseconds");
    out.push(`retry: ${ms}\n`);
  }
  for (const line of e.data.split(/\r\n|\r|\n/)) out.push(`data: ${line}\n`);
  out.push("\n");
  return out;
}

// K-streams (#2623): mark `stream` as read, or throw if it already was. A
// stream is single-pass; the compiler's inline stream ops set the same mark
// (`STREAM_CLAIM` in `bynk-emit/src/emitter/lower.rs`), under a registered
// symbol so it holds across modules. Emitted code never imports this: it is
// exported for the platform bindings that will hand out streams (Fetch, K5c;
// R2, P5b) and for the runtime's own tests.
const STREAM_READ = Symbol.for("bynk.stream.read");
export function claimStream(stream: object): void {
  const mark = stream as Record<symbol, boolean>;
  if (mark[STREAM_READ]) {
    throw new Error("bynk: a stream can be read only once");
  }
  mark[STREAM_READ] = true;
}

// A lazy response body over `stream`, each element written as the chunks
// `encode` makes of it. The stream is claimed now: handing it to a response
// consumes it, whether or not the body is ever read.
// v0.139 (ADR 0162): a `pull` source with `highWaterMark: 0` makes the body
// lazy — the source stream is advanced only when a reader pulls, never
// eagerly at construction. So a streamed `GET` answered as `HEAD` never
// advances the source at all, and a real `GET` streams under the consumer's
// backpressure rather than buffering the whole stream up front. `cancel`
// returns the iterator so an abandoned read releases the source promptly. A
// throw from the source errors the body, aborting a response whose status is
// already sent.
// One read of a source stream: `done` once it has ended, else the next `value`.
type Step<T> = { readonly done?: boolean; readonly value: T };

// #3918: with a `heartbeat`, a pull that finds the source idle for `everyMs` writes `chunk`
// and returns, keeping the pending read for the next pull, so the source is never advanced twice.
function pullBody<T>(
  stream: AsyncIterable<T>,
  encode: (value: T) => readonly Uint8Array[],
  heartbeat?: { readonly everyMs: number; readonly chunk: Uint8Array },
): ReadableStream<Uint8Array> {
  claimStream(stream);
  const iterator = stream[Symbol.asyncIterator]();
  let pending: Promise<Step<T>> | undefined;
  const nextOrIdle = async (): Promise<Step<T> | "idle"> => {
    pending ??= iterator.next();
    const read = pending;
    if (heartbeat === undefined) {
      pending = undefined;
      return read;
    }
    read.catch(() => {}); // a rejection is surfaced when the read is awaited, not as unhandled
    let timer: ReturnType<typeof setTimeout> | undefined;
    const idle = new Promise<"idle">((resolve) => {
      timer = setTimeout(() => resolve("idle"), heartbeat.everyMs);
    });
    try {
      const got = await Promise.race([read, idle]);
      if (got !== "idle") pending = undefined;
      return got;
    } finally {
      clearTimeout(timer);
    }
  };
  return new ReadableStream<Uint8Array>(
    {
      // An element that encodes to nothing (an empty chunk) is skipped
      // here: a `pull` that enqueues nothing isn't called again.
      async pull(controller) {
        for (;;) {
          const got = await nextOrIdle();
          if (got === "idle") {
            controller.enqueue(heartbeat!.chunk);
            return;
          }
          const { value, done } = got;
          if (done) {
            controller.close();
            return;
          }
          const chunks = encode(value);
          for (const chunk of chunks) {
            controller.enqueue(chunk);
          }
          if (chunks.length > 0) {
            return;
          }
        }
      },
      async cancel(reason) {
        await iterator.return?.(reason);
      },
    },
    { highWaterMark: 0 },
  );
}

// K5c (#2627): a lazy byte body over a `Stream[Bytes]`, claiming it now.
// `RawStreamed` writes its response with it, and the Fetch bindings their
// `sendStream` request body, so the empty-chunk skip lives in one place.
export function byteStreamBody(stream: AsyncIterable<Uint8Array>): ReadableStream<Uint8Array> {
  return pullBody(stream, (chunk) => (chunk.byteLength === 0 ? [] : [chunk]));
}

// #3380: a `@raw` route's request body is read past its cap. Thrown by the pull
// that crosses the cap, so whatever is reading the stream (`collect`, a sink)
// faults; the Worker entry's fault path answers the route's `413` instead of a
// `500`. A branded property (not only `instanceof`) so the check also holds for
// an error that crossed a module copy.
export class BodyTooLarge extends Error {
  readonly bynkBodyTooLarge = true;
  readonly cap: number;
  constructor(cap: number) {
    super(`request body exceeds ${cap} bytes`);
    this.name = "BodyTooLarge";
    this.cap = cap;
  }
}

export function isBodyTooLarge(error: unknown): error is BodyTooLarge {
  return typeof error === "object" && error !== null && (error as { bynkBodyTooLarge?: unknown }).bynkBodyTooLarge === true;
}

// #3380: awaits a streamed route's handler, telling a body that crossed its cap
// while the handler was reading it (`tooLarge`) from the handler's own result.
// Anything else the handler throws is rethrown, for the Worker's fault path.
export async function untilBodyTooLarge<T>(
  handled: Promise<T>,
): Promise<{ readonly tooLarge: true } | { readonly tooLarge: false; readonly value: T }> {
  try {
    return { tooLarge: false, value: await handled };
  } catch (e) {
    if (isBodyTooLarge(e)) return { tooLarge: true };
    throw e;
  }
}

// #3380: the request body of a streamed `@raw` route, as the `Stream[Bytes]`
// the handler receives (an `AsyncIterable<Uint8Array>`, ADR 0128 D6).
//
// - Lazy. `request.body` is not touched until the first pull, and each pull
//   reads one chunk, so a slow sink slows the read of the socket and nothing is
//   read ahead by this wrapper. (The transport buffers a bounded window of its
//   own; that is the platform's.)
// - Counted. The bytes actually read are counted, so a chunked body, or one
//   whose `Content-Length` understates it, is cut off all the same, as
//   `readCapped` does. The pull that crosses `cap` cancels the reader and
//   throws `BodyTooLarge`.
// - Released. `return()` (an early stop, a faulted sink) cancels the reader once
//   reading has begun. A stream that is never read is never started, and an
//   unread body is released by the platform when the request ends (checked on
//   workerd for #3380).
// - Single-pass is not enforced here: the consumer claims it (`claimStream`),
//   as the R2 and Fetch bindings' streams are (ADR 0665 C).
export async function* requestBodyStream(request: Request, cap: number): AsyncGenerator<Uint8Array, void, undefined> {
  if (request.body === null) return;
  const reader = request.body.getReader();
  let size = 0;
  let finished = false;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) {
        finished = true;
        return;
      }
      size += value.byteLength;
      if (size > cap) {
        throw new BodyTooLarge(cap);
      }
      if (value.byteLength > 0) yield value;
    }
  } finally {
    if (!finished) {
      // Past the cap, stopped early, or the source threw: release the body. A
      // failure to cancel must not mask the error that got us here.
      await reader.cancel().catch(() => {});
    }
  }
}

// #2858: a plain-JSON route's body serialiser. The generated `Option` encoder
// reads `__bynkPlainJson` and writes `Some(v)` as `v` and `None` as `null`
// instead of the tagged object; this sets it for the one synchronous
// serialisation and restores it, so a tagged route in the same Worker (and
// every cross-context, queue and agent-state codec) is unaffected. The flag
// lives on `globalThis`, so serialisation MUST stay synchronous: an `await`
// between set and restore would leak it into a concurrent request. Generic
// `Codable` witnesses (`codec.ts`) always write the tagged form and are out of
// scope: a route body is serialised by its monomorphic generated encoder.
export function withPlainJson<T>(serialise: (v: T) => JsonValue): (v: T) => JsonValue {
  return (v) => {
    const g = globalThis as { __bynkPlainJson?: boolean };
    const prev = g.__bynkPlainJson;
    g.__bynkPlainJson = true;
    try {
      return serialise(v);
    } finally {
      g.__bynkPlainJson = prev;
    }
  };
}

// #3916: `errors { format: problem }`. An error response as RFC 9457 problem details: `type`,
// `title`, `status` and `detail` (when there is one), and a router rejection's `kind` and
// `path` as extension members. A problem with no more to say than its status has `type`
// `about:blank` (RFC 9457 §4.2.1); a router rejection has a stable
// `https://bynk-lang.org/problems/<kind>` URI.
const REASON_PHRASES: Readonly<Record<number, string>> = {
  400: "Bad Request",
  401: "Unauthorized",
  403: "Forbidden",
  404: "Not Found",
  405: "Method Not Allowed",
  406: "Not Acceptable",
  408: "Request Timeout",
  409: "Conflict",
  412: "Precondition Failed",
  413: "Payload Too Large",
  415: "Unsupported Media Type",
  422: "Unprocessable Entity",
  428: "Precondition Required",
  429: "Too Many Requests",
  451: "Unavailable For Legal Reasons",
  500: "Internal Server Error",
  501: "Not Implemented",
  502: "Bad Gateway",
  503: "Service Unavailable",
  504: "Gateway Timeout",
};

function problemResponse(
  status: number,
  fields: { readonly detail?: string; readonly kind?: string; readonly extra?: Record<string, unknown> },
  headers?: Headers,
): Response {
  // A rejection's own structured members (`path`, `expected`, `actual`, a refinement's `violation`)
  // ride as extension members; the members RFC 9457 defines are written after, so they always win.
  const body: Record<string, unknown> = {
    ...fields.extra,
    type:
      fields.kind === undefined
        ? "about:blank"
        : `https://bynk-lang.org/problems/${fields.kind.replace(/([a-z0-9])([A-Z])/g, "$1-$2").toLowerCase()}`,
    title: REASON_PHRASES[status] ?? "Error",
    status,
  };
  if (fields.detail !== undefined && fields.detail !== "") body.detail = fields.detail;
  if (fields.kind !== undefined) body.kind = fields.kind;
  const out = new Headers(headers);
  out.delete("content-length");
  out.set("content-type", "application/problem+json");
  return new Response(JSON.stringify(body), { status, headers: out });
}

/**
 * A router rejection as problem details. Only a JSON rejection (`400`, `413`, `415`, with the
 * `kind` the router writes) is rewritten; a body-less `401` or `405`, and anything else, passes
 * through, since RFC 9457 does not require a body. Applied before `on rejected`, which still
 * sees the `kind` and `detail` and may replace the whole response with a `RawError`.
 */
export async function problemRejection(response: Response): Promise<Response> {
  if (response.status < 400 || !(response.headers.get("content-type") ?? "").startsWith("application/json")) {
    return response;
  }
  let body: Record<string, unknown>;
  try {
    body = (await response.clone().json()) as Record<string, unknown>;
  } catch {
    return response;
  }
  if (typeof body.kind !== "string") return response;
  // `details` becomes `detail`, and `kind` is written by the writer; everything else the router put in
  // the body (`path`, `expected`, `actual`, a refinement's `violation`) is carried as it was written.
  const { kind: _kind, details: _details, error: _error, type: _type, title: _title, status: _status, detail: _detail, ...extra } = body;
  return problemResponse(
    response.status,
    { detail: rejectionDetail(body), kind: body.kind, extra },
    response.headers,
  );
}

export function httpResultToResponse<T>(
  result: HttpResult<T>,
  serialiseValue: (v: T) => JsonValue,
  opts?: { readonly weakEtag?: boolean; readonly problem?: boolean; readonly notGet?: string },
): Response {
  const response = baseHttpResultToResponse(result, serialiseValue, opts);
  // #3277: one `Set-Cookie` per cookie the handler attached. A cookie that is
  // not valid (a name or value with a forbidden character, a `__Host-` name with
  // a `Domain`, over 4096 bytes) faults the request, as a bad `RawTagged` etag
  // does, and never reaches the wire as a malformed header.
  const cookies = (result as { readonly cookies?: readonly CookieValue[] }).cookies;
  if (cookies !== undefined && cookies.length > 0) {
    for (const c of cookies) response.headers.append("set-cookie", serialiseCookie(c));
    // One user's response: a shared cache must not store it, whether or not the
    // route is `@cache` (which also forces `private`, below).
    if (!response.headers.has("cache-control")) response.headers.set("cache-control", "private");
  }
  appendResultHeaders(response, result);
  return response;
}

// #3915: response headers a handler adds to an `HttpResult` with `withHeader`,
// `retryAfter`, `at` and `download`. A result carries them as `[name, value, own?]`
// triples in a `headers` list (the way it carries `cookies`), and the router appends
// one header line per triple when it builds the response. `own` marks one of the
// typed helpers, which may write a header `withHeader` may not (`Location`,
// `Content-Disposition`).
type HeaderTriple = readonly [name: string, value: string, own?: boolean];

// The headers the router owns, which `withHeader` may not set, lower case. The
// checker holds the same list for a literal name (`RESERVED` in
// `response_headers.rs`); `access-control-*` is a prefix.
export const RESERVED_RESPONSE_HEADERS: ReadonlySet<string> = new Set([
  "age",
  "allow",
  "cache-control",
  "cdn-cache-control",
  "cloudflare-cdn-cache-control",
  "connection",
  "content-disposition",
  "content-length",
  "content-range",
  "content-security-policy",
  "content-type",
  "etag",
  "expires",
  "keep-alive",
  "last-modified",
  "location",
  "pragma",
  "proxy-authenticate",
  "proxy-authorization",
  "referrer-policy",
  "retry-after",
  "set-cookie",
  "strict-transport-security",
  "surrogate-control",
  "te",
  "trailer",
  "transfer-encoding",
  "upgrade",
  "vary",
  "www-authenticate",
  "x-content-type-options",
]);

const HEADER_NAME = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

function headersOf(result: object): readonly HeaderTriple[] {
  return (result as { readonly headers?: readonly HeaderTriple[] }).headers ?? [];
}

function withHeaderTriple<R extends object>(result: R, triple: HeaderTriple): R {
  // A typed helper sets one header, so a later call replaces an earlier one rather than
  // sending a second value of a header that is not a list.
  const held = triple[2] === true ? headersOf(result).filter(([n]) => n.toLowerCase() !== triple[0]) : headersOf(result);
  return { ...result, headers: [...held, triple] };
}

/** `result.withHeader(name, value)`: one more header line on the response. */
export function withResponseHeader<R extends object>(result: R, name: string, value: string): R {
  return withHeaderTriple(result, [name, value]);
}

/** `result.retryAfter(delay)`: `Retry-After` in whole seconds, rounded up. */
export function withRetryAfter<R extends object>(result: R, delayMillis: number): R {
  return withHeaderTriple(result, ["retry-after", String(Math.max(0, Math.ceil(delayMillis / 1000))), true]);
}

/** #3918: `Streaming(…).heartbeat(every)`: a comment line whenever the event stream is idle this long. */
export function withHeartbeat<R extends object>(result: R, everyMillis: number): R {
  if (!(everyMillis >= 1000)) throw new Error("heartbeat: the interval must be at least one second");
  return { ...result, heartbeatMs: everyMillis };
}

/** `result.at(url)`: the `Location` of a created resource. */
export function withLocation<R extends object>(result: R, url: string): R {
  return withHeaderTriple(result, ["location", encodeNonAscii(url), true]);
}

/**
 * `result.etag(tag)` (#4466): the handler's own validator on a `PartialContent` or `NotModified`, an
 * entity tag it took from the representation (an R2 object's `etag`). The router owns `ETag` on every
 * other answer, so only these two variants take one from the handler.
 */
export function withETag<R extends object>(result: R, tag: string): R {
  if (!isEntityTag(tag)) {
    throw new Error(
      `etag: ${JSON.stringify(tag)} is not an entity tag (RFC 9110 §8.8.3: quoted, optionally W/-prefixed, e.g. "v1" or W/"v1")`,
    );
  }
  return withHeaderTriple(result, ["etag", tag, true]);
}

/** `result.lastModified(at)` (#4466): `Last-Modified` for a `PartialContent` or `NotModified`, in IMF-fixdate. */
export function withLastModified<R extends object>(result: R, epochMillis: number): R {
  const at = new Date(Math.floor(epochMillis / 1000) * 1000);
  // An IMF-fixdate has a four-digit year, so an instant outside `Date`'s range or before year 0 or after
  // 9999 is a fault, not a malformed `Last-Modified`.
  if (Number.isNaN(at.getTime()) || at.getUTCFullYear() < 0 || at.getUTCFullYear() > 9999) {
    throw new Error("lastModified: the instant is outside the years an HTTP-date can write (0 to 9999)");
  }
  // `toUTCString` is the IMF-fixdate form (`Sun, 06 Nov 1994 08:49:37 GMT`), at whole seconds.
  return withHeaderTriple(result, ["last-modified", at.toUTCString(), true]);
}

/**
 * #4466: the router's safety net for `If-Range` (RFC 9110 §13.1.5). A `206` answers a `Range` request,
 * and a client that sent `If-Range` wants the range only if its validator still names the current
 * representation, otherwise the whole body. The router cannot build the whole body from a part, so a
 * handler decides with `ifRangeHolds`; this guard makes a handler that forgot to fail closed instead of
 * sending bytes of a changed representation. A `206` to an `If-Range` request whose validator the
 * handler did not attach, or does not match, is a fault (`500`, logged), never sent. The comparison is
 * the strong one: a weak entity tag never matches, and a date matches `Last-Modified` exactly.
 */
export function ifRangeGuard<R extends Response>(response: R, request: Request): R {
  if (response.status !== 206) return response;
  const ifRange = request.headers.get("if-range");
  if (ifRange === null) return response;
  const held = ifRange.trim();
  const etag = response.headers.get("etag");
  const lastModified = response.headers.get("last-modified");
  const holds = held.startsWith('"')
    ? etag !== null && !etag.startsWith("W/") && held === etag
    : !held.startsWith("W/") && lastModified !== null && held === lastModified;
  if (holds) return response;
  response.body?.cancel().catch(() => {});
  throw new Error(
    "PartialContent for a stale If-Range: check ifRangeHolds before answering 206 " +
      (etag === null && lastModified === null
        ? "(the 206 carries no validator: attach one with .etag(...) or .lastModified(...))"
        : "(the request's If-Range does not match the validator the 206 carries)"),
  );
}

/** `result.download(filename)`: `Content-Disposition: attachment` for `filename`. */
export function withDownload<R extends object>(result: R, filename: string): R {
  return withHeaderTriple(result, ["content-disposition", contentDisposition(filename), true]);
}

// A URL with every character outside printable ASCII percent-encoded as UTF-8, so a slug with an
// accent is a valid `Location` (a header value is bytes, and `Headers.append` refuses a code
// point above U+00FF).
function encodeNonAscii(url: string): string {
  return url.replace(/[^\x20-\x7e]/gu, (c) => encodeURIComponent(c));
}

// An RFC 8187 `value-chars` encoding: every octet outside `attr-char` is `%XX`.
function encodeExtValue(text: string): string {
  return encodeURIComponent(text).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);
}

/**
 * RFC 6266 `Content-Disposition: attachment` for a download: an ASCII `filename` fallback
 * for old clients (each character outside printable ASCII, and `"`, `\`, `%` and path
 * separators, becomes `_`) and the exact name as an RFC 8187 `filename*`. A name with a
 * control character, or an empty one, is refused.
 */
export function contentDisposition(filename: string): string {
  if (filename === "") throw new Error("download: the filename is empty");
  if (/[\x00-\x1f\x7f]/.test(filename)) {
    throw new Error(`download: ${JSON.stringify(filename)} contains a control character`);
  }
  const fallback = filename.replace(/[^\x20-\x7e]|["\\%/]/g, "_");
  return `attachment; filename="${fallback}"; filename*=UTF-8''${encodeExtValue(filename)}`;
}

/**
 * The headers a result carries, as a test reads them: lower-case names, each with its
 * values in the order they were added. The headers the router owns are not here.
 */
export function resultHeaders(result: object): ReadonlyMap<string, readonly string[]> {
  const out = new Map<string, string[]>();
  for (const [name, value] of headersOf(result)) {
    const key = name.toLowerCase();
    const held = out.get(key);
    if (held === undefined) out.set(key, [value]);
    else held.push(value);
  }
  return out;
}

// Append a result's headers to its response. A name that is not a token, a router-owned
// one set with `withHeader`, or a value with a control character throws, so the
// dispatch answers `500` and logs the route: a malformed header never reaches the wire.
function appendResultHeaders(response: Response, result: object): void {
  for (const [name, value, own] of headersOf(result)) {
    if (!HEADER_NAME.test(name)) {
      throw new Error(`withHeader: ${JSON.stringify(name)} is not a valid header name (an RFC 9110 token)`);
    }
    const lower = name.toLowerCase();
    if (own !== true && (RESERVED_RESPONSE_HEADERS.has(lower) || lower.startsWith("access-control-"))) {
      throw new Error(`withHeader: ${lower} is a header the router owns`);
    }
    if (/[\x00-\x1f\x7f]/.test(value)) {
      throw new Error(`withHeader: the value of ${lower} contains a control character`);
    }
    if (/[^\x00-\xff]/.test(value)) {
      throw new Error(`withHeader: the value of ${lower} has a character outside Latin-1; a header value is bytes`);
    }
    response.headers.append(name, value);
  }
}

// #4389: the body of a `PartialContent` answer, held to its range: a stream that yields more or fewer
// bytes than `end - start + 1` errors, which aborts the response (as a fault mid-body does), so a client
// stitching parts together never gets bytes the `Content-Range` does not describe.
async function* rangeBody(body: AsyncIterable<Uint8Array>, range: ContentRange): AsyncGenerator<Uint8Array> {
  const expected = range.end - range.start + 1;
  let seen = 0;
  for await (const chunk of body) {
    seen += chunk.byteLength;
    if (seen > expected) {
      throw new Error(`PartialContent: the body is longer than its range (${expected} bytes)`);
    }
    yield chunk;
  }
  if (seen !== expected) {
    throw new Error(`PartialContent: the body is ${seen} bytes, but its range covers ${expected}`);
  }
}

// #4389: the `Content-Range` value of a `PartialContent` answer: `bytes first-last/total`, with
// `*` for an unknown total (RFC 9110 §14.4).
function contentRangeHeader(range: ContentRange): string {
  const { start, end } = range;
  const total = range.total.tag === "Some" ? range.total.value : undefined;
  const whole = (n: number): boolean => Number.isSafeInteger(n) && n >= 0;
  if (!whole(start) || !whole(end) || start > end || (total !== undefined && (!whole(total) || end >= total))) {
    throw new Error(
      `PartialContent: ${start}-${end}${total === undefined ? "" : `/${total}`} is not a byte range ` +
        `(RFC 9110 §14.4: 0 <= start <= end, and end below the total when it is known)`,
    );
  }
  return `bytes ${start}-${end}/${total === undefined ? "*" : total}`;
}

function baseHttpResultToResponse<T>(
  result: HttpResult<T>,
  serialiseValue: (v: T) => JsonValue,
  opts?: { readonly weakEtag?: boolean; readonly problem?: boolean; readonly notGet?: string },
): Response {
  // #2341 (L4): an author-chosen error status with an author-owned body.
  if (result.tag === "RawError") {
    return new Response(result.body as BodyInit, {
      status: result.status,
      headers: { "content-type": result.contentType },
    });
  }
  // #3927: an error page: the markup under the author's error status, always `text/html`.
  if (result.tag === "PageError") {
    return new Response(new TextEncoder().encode(result.html) as BodyInit, {
      status: result.status,
      headers: { "content-type": PAGE_CONTENT_TYPE },
    });
  }
  const status = HTTP_STATUS[result.tag];
  // #4389: a range or conditional answer belongs to a `GET`. The compiler refuses one named in a
  // non-`GET` handler's own body; one built in a helper `fn` and returned from such a route is
  // caught here, as a fault (`500`, logged), never sent. `notGet` is the route it was returned
  // from, `POST /orders`, so the log line names the route to fix (#4467).
  if (opts?.notGet !== undefined && (result.tag === "PartialContent" || result.tag === "NotModified")) {
    throw new Error(
      `${result.tag} (${status}) is a GET answer, but ${opts.notGet} returned it: ` +
        `a range or conditional read is only served by a GET route, so build it in a GET handler ` +
        `(a helper fn cannot be checked at compile time)`,
    );
  }
  switch (result.tag) {
    // 2xx with a body — the serialised value as JSON.
    case "Ok":
    case "Created":
    case "Accepted": {
      const body = JSON.stringify(serialiseValue(result.value));
      const headers: Record<string, string> = { "content-type": "application/json" };
      // v0.140 (ADR 0163): an eligible `GET` `Ok` carries a weak validator over its
      // serialised body, so a conditional re-fetch can be answered `304`. Of the
      // JSON variants only `Ok` (the success read) is eligible (DECISION B) — a
      // small `Raw` body is the other automatic case, below — and only when the caller
      // opts in — the `GET` dispatch site passes `weakEtag`, so a POST/PUT `Ok` (or
      // any other method) stays byte-for-byte unchanged.
      if (opts?.weakEtag && result.tag === "Ok") {
        headers["etag"] = weakETag(body);
      }
      return new Response(body, { status, headers });
    }
    // 200 with a streamed body — each stream element is one SSE event.
    case "Streaming":
      return sseResponse(result.stream, result.heartbeatMs);
    // 200 with a raw body — author-owned bytes with an explicit content-type.
    // No codec runs; the Uint8Array is written straight into the Response. The
    // `as BodyInit` cast satisfies TS 5.7, whose `Uint8Array<ArrayBufferLike>`
    // no longer matches DOM's `BufferSource` (it excludes SharedArrayBuffer) —
    // a bare Uint8Array is a valid body at runtime on both Workers and Node.
    // Caching raw responses: on a `GET` (the `weakEtag` opt-in), a body of at most
    // `RAW_WEAK_ETAG_MAX_BYTES` carries a weak validator over its octets, as a JSON
    // `Ok` does; a larger one carries none, so the hash never costs more than a
    // bounded slice of the Worker's CPU. A large body gets its validator from the
    // handler instead, through `RawTagged`.
    case "Raw": {
      const headers: Record<string, string> = { "content-type": result.contentType };
      if (opts?.weakEtag && result.body.byteLength <= RAW_WEAK_ETAG_MAX_BYTES) {
        headers["etag"] = weakETagBytes(result.body);
      }
      return new Response(result.body as BodyInit, { status: 200, headers });
    }
    // #3927: 200 with a page. The content type is fixed, whatever the markup, so a page is never
    // another type's answer. Like a small `Raw` body, it carries a weak validator on a `GET` that
    // opts in; it sets no `Cache-Control`, so a page is no more cacheable by default than `Raw` is.
    case "Page": {
      const body = new TextEncoder().encode(result.html);
      const headers: Record<string, string> = { "content-type": PAGE_CONTENT_TYPE };
      if (opts?.weakEtag && body.byteLength <= RAW_WEAK_ETAG_MAX_BYTES) {
        headers["etag"] = weakETagBytes(body);
      }
      return new Response(body as BodyInit, { status: 200, headers });
    }
    // 200 with a raw body and the handler's own validator, sent as the `ETag`
    // without hashing, whatever the body's size and method. A malformed tag throws,
    // so the dispatch's fault path answers `500` and logs the route — never a
    // malformed header on the wire.
    case "RawTagged":
      if (!isEntityTag(result.etag)) {
        throw new Error(
          `RawTagged: ${JSON.stringify(result.etag)} is not an entity tag ` +
            `(RFC 9110 §8.8.3: quoted, optionally W/-prefixed, e.g. "v1" or W/"v1")`,
        );
      }
      return new Response(result.body as BodyInit, {
        status: 200,
        headers: { "content-type": result.contentType, etag: result.etag },
      });
    // K-streams (#2623): 200 with a raw body streamed chunk by chunk. No
    // validator, whatever `weakEtag` says: the bytes can't be hashed without
    // buffering them. An empty chunk is skipped, since it writes nothing.
    case "RawStreamed":
      return new Response(byteStreamBody(result.body), {
        status: 200,
        headers: { "content-type": result.contentType },
      });
    // #4389: 206 with a streamed body and the `Content-Range` its range states. A range
    // that is not one (`start` past `end`, `end` at or past a known total, a negative or
    // non-integer end) throws, so the dispatch's fault path answers `500` and logs the
    // route: a malformed `Content-Range` is never sent.
    case "PartialContent":
      return new Response(byteStreamBody(rangeBody(result.body, result.range)), {
        status: 206,
        headers: { "content-type": result.contentType, "content-range": contentRangeHeader(result.range) },
      });
    // 201 with a raw body — `Raw`'s writer at the creation status (#2403, L6).
    // It answers a write, so it carries no validator, whatever `weakEtag` says.
    case "RawCreated":
      return new Response(result.body as BodyInit, {
        status: 201,
        headers: { "content-type": result.contentType },
      });
    // 3xx — bodyless, with the target URL in the Location header.
    case "MovedPermanently":
    case "Found":
    case "SeeOther":
    case "TemporaryRedirect":
    case "PermanentRedirect":
      return new Response(null, { status, headers: { location: result.location } });
    // Error variants carrying an explanatory message — `{ error }` JSON body.
    case "BadRequest":
    case "Conflict":
    case "PreconditionFailed":
    case "PayloadTooLarge":
    case "UnsupportedMediaType":
    case "UnprocessableEntity":
    case "PreconditionRequired":
    case "TooManyRequests":
    case "UnavailableForLegalReasons":
    case "ServerError":
    case "NotImplemented":
    case "BadGateway":
    case "ServiceUnavailable":
    case "GatewayTimeout":
      if (opts?.problem === true) return problemResponse(status, { detail: result.message });
      return new Response(JSON.stringify({ error: result.message }), {
        status,
        headers: { "content-type": "application/json" },
      });
    // Self-describing statuses — bodyless.
    case "NotModified":
    case "NoContent":
    case "Unauthorized":
    case "Forbidden":
    case "NotFound":
    case "MethodNotAllowed":
    case "NotAcceptable":
    case "RequestTimeout":
    case "Gone":
    case "LengthRequired":
      return new Response(null, { status });
  }
}

/**
 * `response`, a handler's answer to `route`, once a `500` among them is logged by its declared
 * route (#5720): the platform records only the path that was asked for. Like a fault's line it
 * holds nothing of the request, and nothing of the answer either. A fault has its own line,
 * and never comes here.
 */
export function logAnswered(context: string, route: string, response: Response): Response {
  if (response.status === 500) {
    globalThis.console.error(withTrace(`${context} ${route} answered 500`));
    logCommit();
  }
  return response;
}

// v0.139 (ADR 0162): rebuild a `GET` response as its `HEAD` answer — identical
// status and headers, empty body (RFC 9110 §9.3.2). `Response.body` is not
// re-read: passing `null` discards the original body without consuming it, so a
// `Streaming` (`SSE`) `GET` answered as `HEAD` returns the stream's headers while
// its `ReadableStream` is never started or drained. `content-length` is omitted
// (the body is never materialised — permitted, §9.3.2 "MAY").
//
// K-streams (#2623): the body is cancelled rather than dropped, so a streamed
// body's source is returned (`pullBody`'s `cancel`), releasing a platform
// stream underneath it.
export function headResponse(response: Response): Response {
  response.body?.cancel().catch(() => {});
  return new Response(null, { status: response.status, headers: response.headers });
}

// testing-the-boundary Slice B: the inverse of `httpResultToResponse` for a
// `system`-tier test. A case drives a route with a real `fetch` and asserts on
// the returned `HttpResult[T]` (`expect item is Created(_)`), so the harness
// decodes the `Response` back through this. Status is the discriminator: it
// picks the canonical variant for each code (a 200 body decodes to `Ok`;
// `Streaming`/`Raw` — both 200 — are not distinguished, nor `RawCreated` from
// `Created`, since a test asserting on those would use the unit tier).
// Value-bearing 2xx parse the JSON body through `deserialiseValue` (a 201 that
// is not JSON keeps its text); error variants recover their `{ error }`
// message; redirects recover the `Location` header; the rest are bodyless.
const STATUS_TO_TAG: Record<number, HttpResult<unknown>["tag"]> = {
  200: "Ok",
  201: "Created",
  202: "Accepted",
  204: "NoContent",
  206: "PartialContent",
  301: "MovedPermanently",
  302: "Found",
  303: "SeeOther",
  304: "NotModified",
  307: "TemporaryRedirect",
  308: "PermanentRedirect",
  400: "BadRequest",
  401: "Unauthorized",
  403: "Forbidden",
  404: "NotFound",
  405: "MethodNotAllowed",
  406: "NotAcceptable",
  408: "RequestTimeout",
  409: "Conflict",
  410: "Gone",
  411: "LengthRequired",
  412: "PreconditionFailed",
  413: "PayloadTooLarge",
  415: "UnsupportedMediaType",
  422: "UnprocessableEntity",
  428: "PreconditionRequired",
  429: "TooManyRequests",
  451: "UnavailableForLegalReasons",
  500: "ServerError",
  501: "NotImplemented",
  502: "BadGateway",
  503: "ServiceUnavailable",
  504: "GatewayTimeout",
};

// #2658: `bynk test --smoke` sets `BYNK_TEST_STRICT_WIRE` in the runner's
// environment, so an answer outside the route's contract fails the case where
// an author's own case gets the raw value to judge. Read in the test runner
// only: no Worker's environment sets it.
function strictWire(): boolean {
  const host = globalThis as { process?: { env?: Record<string, string | undefined> } };
  return host.process?.env?.BYNK_TEST_STRICT_WIRE === "1";
}

// #2685: `bynk test --smoke` hands the runner the statuses each route's handler
// can answer (`BYNK_SMOKE_DECLARED_FILE`: the path of a JSON file holding an object from a route's key, which the
// driver names `<context> <service> <METHOD> <path>`, to its statuses). A smoke
// case's typed call passes its key to `responseToHttpResult`, and a non-5xx
// answer outside that set is a warning, never a failure: the set is walked from
// the handler's body, and treating it as exhaustive would fail on exactly the
// false positives the warning exists to avoid. A `5xx` is the case's own
// failure, and a route the table does not hold is not checked. Under `ndjson`
// the warning is a line of the event stream, which the driver attaches to the
// case that follows; otherwise it is a line on stderr.
const SMOKE_UNDECLARED_STATUS = "bynk.test.smoke_undeclared_status";
let smokeParsed: { raw: string; table: Record<string, number[] | undefined> } | undefined;

function smokeNote(route: string, status: number): void {
  const host = globalThis as {
    process?: {
      env?: Record<string, string | undefined>;
      getBuiltinModule?(id: string): { readFileSync(path: string, encoding: string): string } | undefined;
    };
    console?: { log(line: string): void; error(line: string): void };
  };
  const file = host.process?.env?.BYNK_SMOKE_DECLARED_FILE;
  if (file === undefined) return;
  let parsed = smokeParsed;
  if (parsed === undefined || parsed.raw !== file) {
    try {
      const text = host.process?.getBuiltinModule?.("node:fs")?.readFileSync(file, "utf8") ?? "{}";
      parsed = { raw: file, table: JSON.parse(text) };
    } catch {
      parsed = { raw: file, table: {} };
    }
    smokeParsed = parsed;
  }
  const declared = parsed.table[route];
  if (declared === undefined || status >= 500 || declared.includes(status)) return;
  const [context, service, method, ...rest] = route.split(" ");
  const path = rest.join(" ");
  const named = STATUS_TO_TAG[status];
  const message =
    `\`${method} ${path}\` (${context}, service \`${service}\`) answered ${status}` +
    `${named === undefined ? "" : ` ${named}`}, which it does not declare; it declares ${declared.join(", ")}`;
  // #5219: a smoke warning is the runner's own line, not the Worker's, so under `bynk test` it goes
  // out through the real console the case log sink captured, not into the case's logs.
  const real = (globalThis as unknown as { __bynkLogSink?: { out(line: string): void; err(line: string): void } }).__bynkLogSink;
  const out = (line: string): void => (real !== undefined ? real.out(line) : host.console?.log(line));
  const err = (line: string): void => (real !== undefined ? real.err(line) : host.console?.error(line));
  if (host.process?.env?.BYNK_TEST_FORMAT === "ndjson") {
    out(
      JSON.stringify({
        type: "warning",
        code: SMOKE_UNDECLARED_STATUS,
        route: `${method} ${path}`,
        status,
        declared,
        message,
      }),
    );
  } else {
    err(`warning[${SMOKE_UNDECLARED_STATUS}]: ${message}`);
  }
}

export async function responseToHttpResult<T>(
  response: Response,
  deserialiseValue: (json: JsonValue) => Result<T, BoundaryError>,
  route?: string,
): Promise<HttpResult<T>> {
  const result = await decodeHttpResult(response, deserialiseValue, route);
  // #3277: the cookies the router sent, as the `Cookie`s a handler attached, so a
  // `system` case reads them with `r.cookies()`.
  const lines = response.headers.getSetCookie();
  return lines.length === 0 ? result : ({ ...result, cookies: lines.map(parseSetCookie) } as unknown as HttpResult<T>);
}

async function decodeHttpResult<T>(
  response: Response,
  deserialiseValue: (json: JsonValue) => Result<T, BoundaryError>,
  route?: string,
): Promise<HttpResult<T>> {
  if (route !== undefined && strictWire()) smokeNote(route, response.status);
  const known = STATUS_TO_TAG[response.status];
  if (known === undefined && strictWire()) {
    throw new globalThis.Error(`the answer's status ${response.status} is not one an \`HttpResult\` carries`);
  }
  const tag = known ?? "ServerError";
  switch (tag) {
    // A 201 may be a `RawCreated` (#2403, L6): it still reads as `Created`,
    // with the body's text as the value when it does not parse. A 200 with a
    // content type that is neither JSON nor an event stream reads as `Raw`
    // (#3050, below); only a 200 with no content type falls through to `Ok`
    // with the body's text. A 200 or 202 that says it is JSON must parse, so a
    // handler whose JSON breaks still fails its case.
    case "Ok":
    case "Accepted":
    case "Created": {
      // #3050: a 200 whose content type is neither JSON nor an event stream is
      // a `Raw` (or `RawTagged`/`RawStreamed`, which the wire cannot tell
      // apart): surface the unit tier's `Raw(body, contentType)`, the type
      // verbatim as the handler set it. A raw body that *says* JSON still
      // reads as `Ok`, as it cannot be told from a JSON value.
      if (tag === "Ok") {
        const ct = response.headers.get("content-type");
        const essence = (ct ?? "").split(";")[0].trim().toLowerCase();
        if (ct !== null && essence !== "" && essence !== "application/json" && essence !== "text/event-stream") {
          const body = new Uint8Array(await response.arrayBuffer());
          return { tag: "Raw", body, contentType: ct } as unknown as HttpResult<T>;
        }
      }
      const text = await response.text();
      const saysJson =
        (response.headers.get("content-type") ?? "").split(";")[0].trim().toLowerCase() ===
        "application/json";
      let json: JsonValue;
      try {
        json = JSON.parse(text) as JsonValue;
      } catch (e) {
        if (tag !== "Created" && saysJson) {
          throw e;
        }
        return { tag, value: text as unknown as T };
      }
      const decoded = deserialiseValue(json);
      if (decoded.tag !== "Ok" && saysJson && strictWire()) {
        throw new globalThis.Error(
          `the answer's ${response.status} body does not decode as the route's declared type: ${JSON.stringify(decoded.error)}`,
        );
      }
      const value = (decoded.tag === "Ok" ? decoded.value : (json as unknown)) as T;
      return { tag, value };
    }
    // #4389: a 206 reads back as `PartialContent`, its range from `Content-Range`.
    case "PartialContent": {
      const bytes = new Uint8Array(await response.arrayBuffer());
      const m = /^bytes (\d+)-(\d+)\/(\d+|\*)$/.exec(response.headers.get("content-range") ?? "");
      // The router always sends a valid `Content-Range` with a 206, so a missing or malformed one is
      // the answer's fault, not a range to invent.
      if (m === null) {
        throw new globalThis.Error(
          `the 206 answer's Content-Range is missing or malformed: ${JSON.stringify(response.headers.get("content-range"))}`,
        );
      }
      const total = m[3] === "*" ? undefined : Number(m[3]);
      const range = {
        start: Number(m[1]),
        end: Number(m[2]),
        total: total === undefined ? ({ tag: "None" } as const) : ({ tag: "Some", value: total } as const),
      };
      const body = (async function* () {
        yield bytes;
      })();
      return {
        tag: "PartialContent",
        body,
        contentType: response.headers.get("content-type") ?? "application/octet-stream",
        range,
      } as unknown as HttpResult<T>;
    }
    case "MovedPermanently":
    case "Found":
    case "SeeOther":
    case "TemporaryRedirect":
    case "PermanentRedirect":
      return { tag, location: response.headers.get("location") ?? "" };
    case "BadRequest":
    case "Conflict":
    case "PreconditionFailed":
    case "PayloadTooLarge":
    case "UnsupportedMediaType":
    case "UnprocessableEntity":
    case "PreconditionRequired":
    case "TooManyRequests":
    case "UnavailableForLegalReasons":
    case "ServerError":
    case "NotImplemented":
    case "BadGateway":
    case "ServiceUnavailable":
    case "GatewayTimeout": {
      let message = "";
      try {
        const body = (await response.json()) as { error?: string };
        message = body.error ?? "";
      } catch {
        message = "";
      }
      return { tag, message } as HttpResult<T>;
    }
    default:
      // NoContent and the self-describing bodyless statuses.
      return { tag } as HttpResult<T>;
  }
}

// Slice C (testing-the-boundary): the outcome of a `system`-tier address driven
// with a raw `Wire(…)` argument. A boundary rejection never produces an
// `HttpResult` (the handler never ran), so a `Wire`-carrying call yields this
// sum instead: `Rejected(detail)` when the router refused the input before the
// handler, or `Handled(httpResult)` when it ran. The rejection `detail` carries a
// `tag` mirroring the router's `BoundaryError.kind` (`RefinementViolation`,
// `MalformedJson`, `StructuralMismatch`), so `expect r is Rejected(
// RefinementViolation(_))` lowers to a plain `.tag` test. #1934: the checker
// types it as `HttpOutcome[T]`, and every rejection carries `detail`: for a body
// or path rejection the router's description of what it refused, which
// `RefinementViolation(d)` binds (`BOUNDARY_REJECTIONS` in
// `bynk-check/src/checker.rs`), and `""` for the seam's and router's refusals.
export type HttpOutcome<T> =
  | {
      readonly tag: "Rejected";
      readonly value: { readonly tag: string; readonly detail: string; readonly [k: string]: unknown };
    }
  | { readonly tag: "Handled"; readonly value: HttpResult<T> };

// #1934: the one-line description a `Rejected` body or path rejection carries
// as `detail`, from the router's `BoundaryError` body.
function rejectionDetail(body: Record<string, unknown>): string {
  const str = (v: unknown): string => (typeof v === "string" ? v : "");
  switch (body.kind) {
    case "MalformedJson":
    case "MalformedForm":
    case "MalformedPath":
    case "PayloadTooLarge":
    case "UnsupportedMediaType":
    case "RateLimited":
      return str(body.details);
    case "StructuralMismatch":
      return `${str(body.path)}: expected ${str(body.expected)}, got ${str(body.actual)}`;
    case "RefinementViolation": {
      const violation = body.violation as { message?: unknown } | undefined;
      return `${str(body.path)}: ${str(violation?.message)}`;
    }
    default:
      return "";
  }
}

// #2341 (decision C): the rejection a router-synthesised response stands for,
// read from its status and body — what `on rejected` receives. Only the
// router's own refusals reach this (a handler's responses never do), so a `401`
// or `405` here is the seam's or the router's. `null` for anything else (the
// `204` to `OPTIONS`).
async function rejectionOf(
  response: Response,
): Promise<{ readonly tag: string; readonly detail: string } | null> {
  if (response.status === 401) return { tag: "Unauthorized", detail: "" };
  if (response.status === 405) return { tag: "MethodNotAllowed", detail: "" };
  if (
    response.status !== 400 &&
    response.status !== 413 &&
    response.status !== 415 &&
    response.status !== 429
  ) {
    return null;
  }
  let body: Record<string, unknown> | null = null;
  try {
    body = (await response.clone().json()) as Record<string, unknown>;
  } catch {
    body = null;
  }
  if (body === null || typeof body.kind !== "string") return null;
  return { tag: body.kind, detail: rejectionDetail(body) };
}

// #2341 (decision C): render a router rejection through a service's
// `on rejected`. The status is the rejection's own, so the hook's answer is
// used only when it is a `RawError` of that status; anything else — another
// variant, another status, or a fault in the hook — falls back to the router's
// default response, and is reported. The default's other headers (`Allow` on
// a `405`) are kept.
export async function renderRejection(
  response: Response,
  hook: (why: { readonly tag: string; readonly detail: string }) => Promise<HttpResult<unknown>>,
): Promise<Response> {
  const why = await rejectionOf(response);
  if (why === null) return response;
  let result: HttpResult<unknown>;
  try {
    result = await hook(why);
  } catch (e) {
    console.error(`bynk: \`on rejected\` faulted rendering a ${response.status}; the default response was sent`, e);
    return response;
  }
  if (result.tag !== "RawError" || result.status !== response.status) {
    const got = result.tag === "RawError" ? `RawError(${result.status}, …)` : result.tag;
    console.warn(
      `bynk: \`on rejected\` answered ${got} to a ${response.status} ${why.tag}; it must be a RawError of status ${response.status}, so the default response was sent`,
    );
    return response;
  }
  const headers = new Headers(response.headers);
  headers.delete("content-length");
  headers.set("content-type", result.contentType);
  return new Response(result.body as BodyInit, { status: result.status, headers });
}

// The `BoundaryError.kind`s the router emits when it refuses input *before* the
// handler — the only shapes that make an outcome `Rejected`. Kept in sync with
// the router's rejection bodies in `workers_entry.rs`.
const BOUNDARY_REJECTION_KINDS = new Set(["RefinementViolation", "MalformedJson", "MalformedForm", "MalformedPath", "StructuralMismatch"]);

// Whether `request`'s `Content-Type` is a media type a `@raw` route declares (#3912:
// one, or any of a list): parameters (`; charset=…`) are not part of the match,
// the comparison is case-insensitive, `"*/*"` accepts anything, and a missing
// header matches only that wildcard.
export function mediaTypeMatches(request: Request, declared: string | readonly string[]): boolean {
  const types = typeof declared === "string" ? [declared] : declared;
  if (types.includes("*/*")) return true;
  const given = request.headers.get("content-type");
  if (given === null) return false;
  const mediaType = given.split(";")[0].trim().toLowerCase();
  return types.some((t) => mediaType === t.toLowerCase());
}

// #3912: whether `request`'s `Content-Type` is one a JSON `body` route can mean:
// absent (a client that sends no type, such as a bare `curl --data-binary`),
// `application/json`, or a `+json` type (`application/problem+json`). A form,
// multipart or any other type is refused with `415`. Parameters are ignored and
// the comparison is case-insensitive.
export function jsonMediaTypeMatches(request: Request): boolean {
  const given = request.headers.get("content-type");
  if (given === null || given.trim() === "") return true;
  const mediaType = given.split(";")[0].trim().toLowerCase();
  return mediaType === "application/json" || mediaType.endsWith("+json");
}

// #2341 (decision A): an HTTP handler's `headers: RequestHeaders` — a read-only
// view of the request's headers. `get` is case-insensitive and joins repeated
// headers with ", " (both the platform `Headers.get` contract); `bearer` is the
// token of an `Authorization: Bearer <token>` header and nothing else;
// `clientIp` is the address Cloudflare reports (`CF-Connecting-IP`, which
// `wrangler dev` sets too). #3752 (D12): `entries` is every header, by lower-case
// name, a repeated field combined as `get` combines it; the consumed credential
// is absent from it as from `get`.
export interface RequestHeaders {
  get(name: string): Option<string>;
  bearer(): Option<string>;
  clientIp(): Option<string>;
  entries(): ReadonlyMap<string, string>;
}

/** #2341 (L4): the request's headers, or — in a test — `"name: value"` lines
 *  (`RequestHeaders.of`); a line without a colon is ignored. */
export function requestHeaders(
  source: Request | readonly string[],
  hideCookie?: string,
  hideHeaders?: readonly string[],
): RequestHeaders {
  let headers: Headers;
  if (source instanceof Request) {
    headers = source.headers;
    // #3386: a `SignedCookie` actor's credential is consumed at the seam; the handler's view of the
    // `Cookie` header omits it, as its `cookies` views do (and drops the header if nothing is left).
    if (hideCookie !== undefined && headers.has("cookie")) {
      headers = new Headers(headers);
      const rest = cookiePairs(headers.get("cookie")).filter(([n]) => n !== hideCookie);
      if (rest.length === 0) headers.delete("cookie");
      else headers.set("cookie", rest.map(([n, v]) => `${n}=${v}`).join("; "));
    }
    // #3994: a `Bearer`, `Oidc` or `Signature` actor's credential header is consumed at the seam
    // as well (`Authorization`, or the signature header); the handler's view omits it.
    if (hideHeaders !== undefined && hideHeaders.some((n) => headers.has(n))) {
      headers = new Headers(headers);
      for (const n of hideHeaders) headers.delete(n);
    }
  } else {
    headers = new Headers();
    for (const line of source) {
      const i = line.indexOf(":");
      if (i <= 0) continue;
      const name = line.slice(0, i).trim();
      const value = line.slice(i + 1).trim();
      // #3752 (D12): repeated `Cookie` lines are one cookie-string, joined with "; " as
      // RFC 6265 sends it, not with the ", " `Headers.append` would use.
      const cookie = name.toLowerCase() === "cookie" ? headers.get("cookie") : null;
      if (cookie !== null) headers.set("cookie", `${cookie}; ${value}`);
      else headers.append(name, value);
    }
  }
  const opt = (v: string | null): Option<string> =>
    v === null ? { tag: "None" } : { tag: "Some", value: v };
  const view: RequestHeaders = {
    get: (name: string) => opt(headers.get(name)),
    bearer: () => {
      const m = /^Bearer +([^\s]+) *$/i.exec(headers.get("authorization") ?? "");
      return m === null ? { tag: "None" } : { tag: "Some", value: m[1] };
    },
    clientIp: () => opt(headers.get("cf-connecting-ip")),
    entries: () => {
      // `Headers` iterates lower-case names in order, each once, repeats combined.
      const out = new Map<string, string>();
      headers.forEach((value, name) => out.set(name, value));
      return out;
    },
  };
  // The system-tier driver sends a test's headers on its real request.
  Object.defineProperty(view, REQUEST_HEADER_PAIRS, { value: headers, enumerable: false });
  return view;
}

const REQUEST_HEADER_PAIRS = Symbol("bynk.requestHeaderPairs");

/** #2341 (L4): a `RequestHeaders`' own headers as a plain record — what a
 *  system-tier driver spreads into the request it sends. */
export function requestHeaderPairs(view: RequestHeaders, dropAuthorization = false): Record<string, string> {
  const headers = (view as unknown as Record<symbol, Headers | undefined>)[REQUEST_HEADER_PAIRS];
  const out: Record<string, string> = {};
  headers?.forEach((v, k) => {
    out[k] = v;
  });
  // #2910: a case's extra headers never carry the credential; `by <Actor>` owns it.
  if (dropAuthorization) delete out["authorization"];
  return out;
}

/** #3513 (C): an HTTP handler's `cf: RequestCf` — what Cloudflare derived about the
 *  connection (`request.cf`), as the JSON the `RequestCf` codec reads. Only a field
 *  that is present and of the shape Cloudflare documents is kept; anything else is
 *  left out, so the record's default (`None`) fills it. `request.cf` itself may be
 *  absent (a test, the dashboard preview): the result is then empty. `latitude` and
 *  `longitude` are numeric strings on the platform and are read as numbers. */
export function cfObject(request: Request): { [key: string]: JsonValue } {
  const cf = (request as unknown as { cf?: unknown }).cf;
  const out: { [key: string]: JsonValue } = {};
  if (cf === null || typeof cf !== "object") return out;
  const props = cf as Record<string, unknown>;
  for (const k of [
    "country", "continent", "city", "region", "regionCode", "postalCode", "timezone",
    "colo", "asOrganization", "httpProtocol", "tlsVersion",
  ]) {
    const v = props[k];
    if (typeof v === "string") out[k] = v;
  }
  for (const k of ["latitude", "longitude"]) {
    const v = props[k];
    const n = typeof v === "number" ? v : typeof v === "string" && v.trim() !== "" ? Number(v) : NaN;
    if (Number.isFinite(n)) out[k] = n;
  }
  const asn = props["asn"];
  if (typeof asn === "number" && Number.isSafeInteger(asn)) out["asn"] = asn;
  // Cloudflare reports `"1"` for a country in the EU, and omits the field or sends `false` otherwise.
  const eu = props["isEUCountry"];
  if (eu === "1" || eu === true) out["isEuCountry"] = true;
  else if (eu === "0" || eu === false) out["isEuCountry"] = false;
  return out;
}

// #2854 (decision B): an HTTP handler's `query: RequestQuery` — a read-only view
// of the request's query string. `get` is the first value of a key, `all` every
// value in order, `params` every key with its values. Names and values are
// percent-decoded, and `+` is a space, as `bynk.url.decodeQuery` does.
export interface RequestQuery {
  get(name: string): Option<string>;
  all(name: string): readonly string[];
  params(): ReadonlyMap<string, readonly string[]>;
}

const REQUEST_QUERY_SEARCH = Symbol("bynk.requestQuerySearch");

/** #2854: the request's query string, or — in a test — `"name=value"` pairs
 *  (`RequestQuery.of`). */
export function requestQuery(source: Request | readonly string[]): RequestQuery {
  const search =
    source instanceof Request
      ? new URL(source.url).searchParams
      : new URLSearchParams(source.join("&"));
  const view: RequestQuery = {
    get: (name: string) => {
      const v = search.get(name);
      return v === null ? { tag: "None" } : { tag: "Some", value: v };
    },
    all: (name: string) => search.getAll(name),
    params: () => {
      const out = new Map<string, readonly string[]>();
      search.forEach((_value, k) => {
        if (!out.has(k)) out.set(k, search.getAll(k));
      });
      return out;
    },
  };
  // The system-tier driver sends a test's query on its real request.
  Object.defineProperty(view, REQUEST_QUERY_SEARCH, { value: search, enumerable: false });
  return view;
}

/** #2854: a `RequestQuery`'s own query string (`?a=1&b=2`, or `""`) — what a
 *  system-tier driver appends to the path it requests. */
export function requestQuerySearch(view: RequestQuery): string {
  const search = (view as unknown as Record<symbol, URLSearchParams | undefined>)[
    REQUEST_QUERY_SEARCH
  ];
  const text = search?.toString() ?? "";
  return text === "" ? "" : `?${text}`;
}

/** #2854: a typed `query` record's wire form (what the record's `serialise_*`
 *  makes) as the query string a request for it carries: `?a=1&b=x&b=y`, or `""`
 *  when every field is absent. A list repeats its key, an `Option` is its value
 *  or nothing, and an enum is its variant's name. Test drivers use it. */
export function queryString(wire: JsonValue, fields?: readonly QueryField[]): string {
  const params = new URLSearchParams();
  const leaf = (v: JsonValue): string | undefined => {
    if (v === null) return undefined;
    if (typeof v === "object" && !Array.isArray(v)) {
      if (v.kind === "None") return undefined;
      if (v.kind === "Some") return leaf(v.value ?? null);
      return variantWireName(v);
    }
    return String(v);
  };
  if (typeof wire === "object" && wire !== null && !Array.isArray(wire)) {
    for (const [name, value] of Object.entries(wire)) {
      const items = Array.isArray(value) ? value : [value];
      for (const item of items) {
        const text = leaf(item);
        if (text !== undefined) params.append(name, text);
      }
    }
  }
  const text = params.toString();
  return text === "" ? "" : `?${text}`;
}

/** #3276: a typed `@multipart` body's wire form (what the record's `serialise_*`
 *  makes, a `File` being `{ filename, contentType, bytes: base64 }`) as the
 *  `FormData` a request for it carries. Test drivers use it; `fields` says which
 *  record fields are files. */
export function multipartForm(wire: JsonValue, fields: readonly QueryField[]): FormData {
  const form = new FormData();
  if (typeof wire !== "object" || wire === null || Array.isArray(wire)) return form;
  // #3343: a renamed field's part is named by its `@name`.
  const some = (v: JsonValue): JsonValue | undefined => {
    if (typeof v === "object" && v !== null && !Array.isArray(v)) {
      if (v.kind === "None") return undefined;
      if (v.kind === "Some") return v.value ?? undefined;
    }
    return v;
  };
  for (const f of fields) {
    const key = wireName(f);
    const value = wire[key];
    if (value === undefined || value === null) continue;
    for (const item of f.list && Array.isArray(value) ? value : [value]) {
      const v = some(item);
      if (v === undefined) continue;
      if (f.kind === "file") {
        const file = v as { filename: JsonValue; contentType: string; bytes: string };
        const name = some(file.filename);
        const raw = globalThis.atob(file.bytes);
        const bytes = Uint8Array.from(raw, (c) => c.charCodeAt(0));
        form.append(key, new Blob([bytes], { type: file.contentType }), typeof name === "string" ? name : "");
      } else if (v !== null && typeof v === "object" && !Array.isArray(v)) {
        const name = variantWireName(v);
        if (name !== undefined) form.append(key, name);
      } else {
        form.append(key, String(v));
      }
    }
  }
  return form;
}

/** #3975: the variant name in a payload-less sum's wire form, `{ "<discriminator>": "Name" }`: the
 *  object's one value, whatever key the sum's `@discriminator` gave it (`kind` by default). */
function variantWireName(v: { readonly [key: string]: JsonValue | undefined }): string | undefined {
  const first = Object.values(v)[0];
  return typeof first === "string" ? first : undefined;
}

/** #3343: the key a field is read from and written to on the wire. */
function wireName(f: QueryField): string {
  return f.wire ?? f.name;
}

/** #2854: how one field of a handler's typed `query` record reads off the wire. */
export interface QueryField {
  readonly name: string;
  /** #3343: the key the field has on the wire, when a `@name("…")` renames it (a
   *  cookie `__Host-sid`, a query `filter[status]`). Absent, the key is `name`. */
  readonly wire?: string;
  /** The field's leaf wire form: `Int` and `Bool` are parsed, an `enum` is a
   *  unit variant named by the value, a `Decimal` and everything else is the text
   *  itself (`"decimal"` differs from `"string"` only in that a form's empty value
   *  is absent for it). A `"file"` is a `@multipart` file part. */
  readonly kind: "string" | "decimal" | "int" | "bool" | "enum" | "file";
  readonly list: boolean;
  /** An `Option` field: a present value is wrapped in `Some`, so a value that
   *  reads like the envelope (`?kind=None`) is still the leaf's, not `None`. */
  readonly option: boolean;
}

/** #2854 (decision A): decode the request's query string into the JSON object a
 *  record's codec reads, field by field. Keys the record does not declare are
 *  ignored. A key repeated on a field that is not a `List` is refused; a value
 *  that does not read as its field's type is passed on as text, so the record's
 *  codec reports it as a `StructuralMismatch` at `query.<field>`. The codec then
 *  checks refinements and fills defaults, as for a `body`. */
export function queryObject(
  request: Request,
  fields: readonly QueryField[],
): { ok: true; value: JsonValue } | { ok: false; error: BoundaryError } {
  return fieldsObject(new URL(request.url).searchParams, fields, "query", false);
}

/** #3277: a `bynk` `Cookie` as the runtime holds it: `Option`s are `{ tag }`, a
 *  `Duration` is milliseconds, an `Instant` epoch milliseconds, and `sameSite` a
 *  unit variant. */
export interface CookieValue {
  readonly name: string;
  readonly value: string;
  readonly maxAge: Option<number>;
  readonly expires: Option<number>;
  readonly domain: Option<string>;
  readonly path: string;
  readonly secure: boolean;
  readonly httpOnly: boolean;
  readonly sameSite: { readonly tag: "Strict" | "Lax" | "Unrestricted" };
  readonly partitioned: boolean;
}

// RFC 6265 §4.1.1: a name is a `token`, a value is `cookie-octet`s (optionally in
// double quotes), a `Path` any char but control characters and `;`, a `Domain` host characters.
const COOKIE_NAME = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
const COOKIE_VALUE = /^[\x21\x23-\x2B\x2D-\x3A\x3C-\x5B\x5D-\x7E]*$/;
const COOKIE_PATH = /^[\x20-\x3A\x3C-\x7E]*$/;
const COOKIE_DOMAIN = /^[A-Za-z0-9.-]+$/;
/** What a browser stores: a `Set-Cookie` larger than this is dropped silently. */
export const COOKIE_MAX_BYTES = 4096;

/** #3277: the `Set-Cookie` line for `c`. Throws, naming the rule, for a cookie a
 *  browser would reject or that would be a malformed header; the compile-time
 *  checks catch these where the cookie is a literal, and this is the backstop for a
 *  computed one. */
export function serialiseCookie(c: CookieValue): string {
  const bad = (why: string): never => {
    throw new globalThis.Error(`Set-Cookie ${JSON.stringify(c.name)}: ${why}`);
  };
  if (!COOKIE_NAME.test(c.name)) bad("the name is not an RFC 6265 token");
  const quoted = c.value.length >= 2 && c.value.startsWith('"') && c.value.endsWith('"');
  if (!COOKIE_VALUE.test(quoted ? c.value.slice(1, -1) : c.value)) {
    bad("the value has a character a cookie cannot carry (whitespace, a quote, `,`, `;`, `\\` or a control character)");
  }
  const domain = c.domain.tag === "Some" ? c.domain.value : undefined;
  if (domain !== undefined && !COOKIE_DOMAIN.test(domain)) bad("the Domain is not a host name");
  if (!COOKIE_PATH.test(c.path)) bad("the Path has a control character or `;`");
  if (/^__host-/i.test(c.name) && !(c.secure && c.path === "/" && domain === undefined)) {
    bad("a `__Host-` cookie must be Secure, have Path=/ and no Domain");
  }
  if (/^__secure-/i.test(c.name) && !c.secure) bad("a `__Secure-` cookie must be Secure");
  if (c.sameSite.tag === "Unrestricted" && !c.secure) bad("SameSite=None needs Secure");
  if (c.partitioned && !c.secure) bad("a Partitioned cookie needs Secure");
  const parts = [`${c.name}=${c.value}`];
  if (c.expires.tag === "Some") {
    const when = new Date(c.expires.value);
    if (Number.isNaN(when.getTime())) bad("Expires is outside the range of dates");
    parts.push(`Expires=${when.toUTCString()}`);
  }
  if (c.maxAge.tag === "Some") parts.push(`Max-Age=${Math.max(0, Math.ceil(c.maxAge.value / 1000))}`);
  if (domain !== undefined) parts.push(`Domain=${domain}`);
  parts.push(`Path=${c.path}`);
  if (c.secure) parts.push("Secure");
  if (c.httpOnly) parts.push("HttpOnly");
  parts.push(`SameSite=${c.sameSite.tag === "Unrestricted" ? "None" : c.sameSite.tag}`);
  if (c.partitioned) parts.push("Partitioned");
  const line = parts.join("; ");
  if (new TextEncoder().encode(line).length > COOKIE_MAX_BYTES) {
    bad(`the Set-Cookie is over ${COOKIE_MAX_BYTES} bytes, which a browser drops`);
  }
  return line;
}

/** #3277: a `Set-Cookie` line read back as a `Cookie` (the system driver's view of
 *  what a handler sent). An attribute the line lacks takes the record's default
 *  where it has one (`SameSite` reads `Lax`, as a browser treats it). */
export function parseSetCookie(line: string): CookieValue {
  const [first, ...attrs] = line.split(";").map((p) => p.trim());
  const eq = first.indexOf("=");
  const none = { tag: "None" } as const;
  let maxAge: Option<number> = none;
  let expires: Option<number> = none;
  let domain: Option<string> = none;
  let path = "/";
  let secure = false;
  let httpOnly = false;
  let sameSite: CookieValue["sameSite"] = { tag: "Lax" };
  let partitioned = false;
  for (const attr of attrs) {
    const i = attr.indexOf("=");
    const key = (i < 0 ? attr : attr.slice(0, i)).trim().toLowerCase();
    const value = i < 0 ? "" : attr.slice(i + 1).trim();
    switch (key) {
      case "max-age":
        maxAge = { tag: "Some", value: Number(value) * 1000 };
        break;
      case "expires":
        expires = { tag: "Some", value: Date.parse(value) };
        break;
      case "domain":
        domain = { tag: "Some", value };
        break;
      case "path":
        path = value;
        break;
      case "secure":
        secure = true;
        break;
      case "httponly":
        httpOnly = true;
        break;
      case "samesite": {
        const v = value.toLowerCase();
        sameSite = { tag: v === "strict" ? "Strict" : v === "none" ? "Unrestricted" : "Lax" };
        break;
      }
      case "partitioned":
        partitioned = true;
        break;
    }
  }
  return {
    name: eq < 0 ? first : first.slice(0, eq),
    value: eq < 0 ? "" : first.slice(eq + 1),
    maxAge,
    expires,
    domain,
    path,
    secure,
    httpOnly,
    sameSite,
    partitioned,
  };
}

/** #3277 (decision B): the `name=value` pairs of a `Cookie` header, in order
 *  (RFC 6265 §5.4): pairs split on `;`, each on its first `=`, names and values
 *  trimmed, one pair of double quotes dropped from a value. A pair with no `=` or
 *  an empty name is skipped. Values are **not** percent-decoded: a cookie value is
 *  opaque, and the writer emits what it was given. */
export function cookiePairs(header: string | null): [string, string][] {
  const out: [string, string][] = [];
  if (header === null) return out;
  for (const part of header.split(";")) {
    const eq = part.indexOf("=");
    if (eq < 0) continue;
    const name = part.slice(0, eq).trim();
    if (name === "") continue;
    let value = part.slice(eq + 1).trim();
    if (value.length >= 2 && value.startsWith('"') && value.endsWith('"')) value = value.slice(1, -1);
    out.push([name, value]);
  }
  return out;
}

/** #3386: the value of the session cookie `name` on `request`, or `null` when it is absent **or sent more
 *  than once**: a second cookie of the same name is a sign of cookie tossing from another path or
 *  subdomain, and the credential is then refused rather than guessed at. */
export function sessionCookieOf(request: Request, name: string): string | null {
  let found: string | null = null;
  for (const [n, v] of cookiePairs(request.headers.get("cookie"))) {
    if (n !== name) continue;
    if (found !== null) return null;
    found = v;
  }
  return found;
}

/** #3386: whether a state-changing request to a cookie-authenticated route is one the browser's user
 *  meant to make, from fetch metadata. Only `Sec-Fetch-Site: same-origin` passes on its own. Any other
 *  request (`same-site`, `cross-site`, `none` or an unknown value) must carry an `Origin` that is
 *  **exactly** one of `allowedOrigins`, the service's credentialed `cors` origins (scheme, host and port;
 *  a sibling subdomain is accepted only if listed; a wildcard or `null` never qualifies), or, when the
 *  browser sent no `Sec-Fetch-Site` at all, this request's own origin. `none` is a user-initiated
 *  navigation, which a state-changing request is not, so it is refused whatever its `Origin`. A request that
 *  reveals neither header is refused. */
export function csrfAllowed(request: Request, allowedOrigins: readonly string[]): boolean {
  const site = request.headers.get("sec-fetch-site");
  if (site === "same-origin") return true;
  if (site === "none") return false;
  const origin = request.headers.get("origin");
  if (origin === null || origin === "null" || origin === "*") return false;
  if (site === null) {
    let own: string;
    try {
      own = new URL(request.url).origin;
    } catch {
      return false;
    }
    if (origin === own) return true;
  }
  return allowedOrigins.some((o) => o === origin && o !== "*" && o !== "null");
}

/** Whether `request`'s method is one the cross-site check skips. An `ANY` route learns its method
 *  only here; an ordinary route's is known when it is compiled. The safe methods are listed, so any
 *  other, known or not, is checked. */
export function isSafeMethod(request: Request): boolean {
  return request.method === "GET" || request.method === "HEAD" || request.method === "OPTIONS";
}

/** #3277 (decisions A, B): decode the request's `Cookie` header into the JSON
 *  object a record's codec reads, field by field, by the typed `query` rules (a
 *  name sent twice fills a `List`, and is otherwise refused; an unknown cookie is
 *  ignored). A rejection names `cookies.<field>`. */
export function cookieObject(
  request: Request,
  fields: readonly QueryField[],
  hide?: string,
): { ok: true; value: JsonValue } | { ok: false; error: BoundaryError } {
  const search = new URLSearchParams();
  for (const [name, value] of cookiePairs(request.headers.get("cookie"))) {
    if (name !== hide) search.append(name, value);
  }
  return fieldsObject(search, fields, "cookies", false);
}

/** #3911 (decision B): the items of a header's list value (RFC 9110 §5.6.1): comma-separated,
 *  commas inside a quoted string do not split, and each item is trimmed. Empty items are dropped,
 *  as the RFC's list syntax allows them. `a, "b,c", d` is `a`, `"b,c"`, `d` (the quotes stay: values
 *  are not otherwise decoded). */
export function splitHeaderList(value: string): string[] {
  const items: string[] = [];
  let current = "";
  let quoted = false;
  for (let i = 0; i < value.length; i++) {
    const c = value[i];
    if (quoted && c === "\\" && i + 1 < value.length) {
      current += c + value[++i];
      continue;
    }
    if (c === '"') quoted = !quoted;
    if (c === "," && !quoted) {
      items.push(current);
      current = "";
    } else {
      current += c;
    }
  }
  items.push(current);
  return items.map((i) => i.trim()).filter((i) => i !== "");
}

/** #3911 (decisions A-C): decode the request's headers into the JSON object a record's codec reads,
 *  field by field, by the typed `query` rules. Names compare without case (`wire` or the field's
 *  name, lowercased); repeated lines are one value, as `Headers` combines them; a `List` field
 *  splits it ([`splitHeaderList`]) and any other reads it whole, trimmed. Values are not otherwise
 *  decoded. A header the route's auth seam consumed (`hidden`) reads as absent. A rejection names
 *  `headers.<field>`. This is the one "header text to typed value" step; a later use (an actor's
 *  envelope, #918) calls it rather than adding a second decoder. */
export function headersObject(
  request: Request,
  fields: readonly QueryField[],
  hidden?: readonly string[],
  hideCookie?: string,
): { ok: true; value: JsonValue } | { ok: false; error: BoundaryError } {
  const hide = new Set((hidden ?? []).map((h) => h.toLowerCase()));
  const lowered = fields.map((f) => ({ ...f, key: wireName(f), wire: wireName(f).toLowerCase() }));
  const search = new URLSearchParams();
  for (const f of lowered) {
    let raw = hide.has(f.wire) ? null : request.headers.get(f.wire);
    // A `SignedCookie` actor's credential is consumed at the seam: the `Cookie` a field reads omits it,
    // as the raw view and the `cookies` forms do (#3386).
    if (raw !== null && f.wire === "cookie" && hideCookie !== undefined) {
      const rest = cookiePairs(raw).filter(([n]) => n !== hideCookie);
      raw = rest.length === 0 ? null : rest.map(([n, v]) => `${n}=${v}`).join("; ");
    }
    if (raw === null) continue;
    for (const v of f.list ? splitHeaderList(raw) : [raw.trim()]) search.append(f.wire, v);
  }
  return fieldsObject(search, lowered, "headers", false);
}

// #3277 (decision A, second form): an HTTP handler's `cookies: RequestCookies` — a
// read-only view of the request's cookies, for a name a record field cannot spell
// (`__Host-sid`). `get` is the first cookie of a name, `all` every one in header
// order, `names` every distinct name. Values are not decoded (decision B).
export interface RequestCookies {
  get(name: string): Option<string>;
  all(name: string): readonly string[];
  names(): readonly string[];
}

const REQUEST_COOKIES_HEADER = Symbol("bynk.requestCookiesHeader");

/** #3277: the request's cookies, or — in a test — `"name=value"` pairs
 *  (`RequestCookies.of`), read as a `Cookie` header is. */
export function requestCookies(source: Request | readonly string[], hide?: string): RequestCookies {
  const header = source instanceof Request ? source.headers.get("cookie") : source.join("; ");
  // #3386: a `SignedCookie` actor's credential is consumed at the seam; the handler's view omits it.
  const pairs = cookiePairs(header).filter(([n]) => n !== hide);
  const view: RequestCookies = {
    get: (name: string) => {
      const hit = pairs.find(([n]) => n === name);
      return hit === undefined ? { tag: "None" } : { tag: "Some", value: hit[1] };
    },
    all: (name: string) => pairs.filter(([n]) => n === name).map(([, v]) => v),
    names: () => [...new Set(pairs.map(([n]) => n))],
  };
  // The system-tier driver sends a test's cookies on its real request.
  Object.defineProperty(view, REQUEST_COOKIES_HEADER, {
    value: pairs.map(([n, v]) => `${n}=${v}`).join("; "),
    enumerable: false,
  });
  return view;
}

/** #3277: a `RequestCookies`' own `Cookie` header text (`a=1; b=2`, or `""`) —
 *  what a system-tier driver sends. */
export function requestCookiesHeader(view: RequestCookies): string {
  return (view as unknown as Record<symbol, string | undefined>)[REQUEST_COOKIES_HEADER] ?? "";
}

/** #3446: the text a typed cookie write gives `value` — the inverse of `fieldsObject`'s leaf
 *  rules, so a cookie the write produces decodes back to the value written: an `Int` its
 *  digits, a `Bool` `true`/`false`, an enum (in memory `{ tag }`) its variant's wire name, and
 *  anything else (a `String`, a refined or opaque type over one, a `Decimal` already
 *  rendered) its text. `kind` is the field's `QueryField` kind. */
export function cookieValue(
  kind: QueryField["kind"],
  value: unknown,
  names?: Readonly<Record<string, string>>,
): string {
  switch (kind) {
    case "int":
    case "bool":
      return String(value);
    case "enum": {
      // #3975: `names` maps a variant to its `@name` on the wire, when any variant has one.
      const tag = (value as { readonly tag: string }).tag;
      return names?.[tag] ?? tag;
    }
    default:
      return value as string;
  }
}

/** #3277: a `cookies` record's wire form as the `Cookie` header a request for it
 *  carries (`a=1; b=x; b=y`), `""` when every field is absent. A list repeats its
 *  name, an `Option` is its value or nothing. Test drivers use it. */
export function cookieString(wire: JsonValue, fields?: readonly QueryField[]): string {
  const query = queryString(wire, fields);
  if (query === "") return "";
  // `queryString` form-encodes; a cookie value is not decoded, so it is written raw.
  const pairs: string[] = [];
  new URLSearchParams(query.slice(1)).forEach((value, name) => pairs.push(`${name}=${value}`));
  return pairs.join("; ");
}

/** #3911: the headers a system-tier driver sends for a handler's `headers` argument: header text
 *  (`Wire`), a typed
 *  record's wire form (what the record's `serialise_*` makes) as `name -> value` (a list's items
 *  joined with `, `, a name written as its `@name`), or a `RequestHeaders` view's own headers. */
export function headerPairs(source: unknown, fields?: readonly QueryField[]): Record<string, string> {
  // A raw case sends header text: `name: value` lines, one per line (a line without a colon is ignored).
  if (typeof source === "string") {
    const lines: Record<string, string> = {};
    for (const line of source.split("\n")) {
      const i = line.indexOf(":");
      if (i <= 0) continue;
      const name = line.slice(0, i).trim().toLowerCase();
      const value = line.slice(i + 1).trim();
      // A repeated line is one combined value, as on the wire.
      lines[name] = name in lines ? `${lines[name]}, ${value}` : value;
    }
    return lines;
  }
  if (source !== null && typeof source === "object" && REQUEST_HEADER_PAIRS in (source as object)) {
    return requestHeaderPairs(source as RequestHeaders);
  }
  const out: Record<string, string> = {};
  const query = queryString(source as JsonValue, fields);
  if (query === "") return out;
  const lists = new Set((fields ?? []).filter((f) => f.list).map((f) => wireName(f)));
  const listNames = new Set(
    Object.keys((source ?? {}) as Record<string, JsonValue>).filter(
      (k) => Array.isArray((source as Record<string, JsonValue>)[k]),
    ),
  );
  new URLSearchParams(query.slice(1)).forEach((value, name) => {
    // A list's items are joined with `, ` and split again by the router, so an item holding a comma or
    // a quote would not arrive as one: the driver refuses it rather than send a different list.
    if ((lists.has(name) || listNames.has(name)) && /[,"]/.test(value)) {
      throw new Error(`headers.${name}: a list item with a comma or a quote does not survive a header (${JSON.stringify(value)})`);
    }
    out[name] = name in out ? `${out[name]}, ${value}` : value;
  });
  return out;
}

/** #3276 (decisions B-D): decode a form body (`application/x-www-form-urlencoded`)
 *  into the JSON object a record's codec reads. The same reader as
 *  [`queryObject`] — one table of leaf rules — with the two differences a
 *  browser's form needs: a `Bool` also reads `on`/`off` (a checkbox's default
 *  value), and an empty value (`name=`, what an unfilled input sends) is absent
 *  for an `Option` and for every leaf but a plain `String`, which keeps `""` so a
 *  `NonEmpty` refinement still fires. Errors name `body.<field>`. */
export function formObject(
  text: string,
  fields: readonly QueryField[],
): { ok: true; value: JsonValue } | { ok: false; error: BoundaryError } {
  return fieldsObject(new URLSearchParams(text), fields, "body", true);
}

/** #3276 (decision G): `Form.decode[T]` — the text of a form body read into the
 *  JSON object `T`'s codec decodes, by exactly the rules the router applies to a
 *  `@form` body. A failure is a `DecodeError` whose `path` is rooted at `$` (as
 *  `Json.decode`'s is), where the router's would be rooted at `body`. */
export function formDecode(
  text: string,
  fields: readonly QueryField[],
): Result<JsonValue, DecodeError> {
  const r = formObject(text, fields);
  if (r.ok) return { tag: "Ok", value: r.value } as Result<JsonValue, DecodeError>;
  const e = r.error;
  const path = e.kind === "StructuralMismatch" ? "$" + e.path.slice("body".length) : "$";
  const message =
    e.kind === "StructuralMismatch"
      ? "expected " + e.expected + ", got " + String(e.actual)
      : e.kind === "RefinementViolation"
        ? e.violation.message
        : e.details;
  const kind: DecodeErrorKind =
    e.kind === "StructuralMismatch"
      ? { tag: "StructuralMismatch" }
      : e.kind === "RefinementViolation"
        ? { tag: "RefinementViolation" }
        : { tag: "Malformed" };
  return { tag: "Err", error: { kind, path, message } } as Result<JsonValue, DecodeError>;
}

/** The JSON a text value of `kind` reads as: an `Int` that is plain digits within the safe-integer
 *  range is a number, a `Bool` is `true`/`false` (a form also takes `on`/`off`), an enum is its
 *  variant's `{ kind }` envelope, and anything else, or a value that does not read as its kind, is
 *  passed on as text so the type's own codec reports it. */
function leafValue(kind: QueryField["kind"], raw: string, form: boolean): JsonValue {
  switch (kind) {
    case "int":
      return /^-?\d+$/.test(raw) && Number.isSafeInteger(Number(raw)) ? Number(raw) : raw;
    case "bool":
      if (form) {
        if (raw === "true" || raw === "on") return true;
        if (raw === "false" || raw === "off") return false;
        return raw;
      }
      return raw === "true" ? true : raw === "false" ? false : raw;
    case "enum":
      // #3975: the text is the variant's wire name, which is how a payload-less sum's codec reads
      // a bare string (whatever its `@discriminator`); the object form would hard-code the key.
      return raw;
    default:
      return raw;
  }
}

/** #3910: a path parameter's text, read as its type's wire JSON by the same rules as a typed
 *  `query` field (`Int` digits, `Bool` `true`/`false`, an enum by variant name). The type's codec
 *  then answers a value that does not read, or breaks a refinement, with a `400` at `path.<name>`. */
export function pathLeaf(kind: QueryField["kind"], raw: string): JsonValue {
  return leafValue(kind, raw, false);
}

function fieldsObject(
  search: URLSearchParams,
  fields: readonly (QueryField & { readonly key?: string })[],
  prefix: string,
  form: boolean,
): { ok: true; value: JsonValue } | { ok: false; error: BoundaryError } {
  const out: Record<string, JsonValue> = {};
  const leaf = (kind: QueryField["kind"], raw: string): JsonValue => leafValue(kind, raw, form);
  for (const f of fields) {
    // #3975: the record's codec reads each field under its wire key, so that is the key the object
    // is built under; `key` is the declared spelling where the request is matched another way (a
    // header's name is matched without case).
    const key = f.key ?? wireName(f);
    // A browser sends an unfilled input as `name=`: absent, except for a plain
    // `String`, whose `""` the field's own refinements judge.
    const skipEmpty = form && (f.option || f.kind !== "string");
    const values = search.getAll(wireName(f)).filter((v) => !(skipEmpty && v === ""));
    if (values.length === 0) continue;
    if (f.list) {
      out[key] = values.map((v) => leaf(f.kind, v));
    } else if (values.length > 1) {
      return {
        ok: false,
        error: {
          kind: "StructuralMismatch",
          path: `${prefix}.${key}`,
          expected: "a single value",
          actual: `${values.length} values`,
        },
      };
    } else {
      const v = leaf(f.kind, values[0]);
      out[key] = f.option ? { kind: "Some", value: v } : v;
    }
  }
  return { ok: true, value: out };
}

/** #3276: whether `request`'s `Content-Type` is `multipart/form-data` (parameters
 *  stripped, case-insensitive). The boundary parameter's presence is the parser's
 *  to judge: a body with none is a `MalformedForm`, not a `415`. */
export function multipartMediaTypeMatches(request: Request): boolean {
  const given = request.headers.get("content-type");
  return given !== null && given.split(";")[0].trim().toLowerCase() === "multipart/form-data";
}

/** What reading a multipart body gives: the JSON object the record's codec reads
 *  (a file field holds an empty placeholder, so the codec sees its shape without
 *  the file's bytes being copied into base64), and the real `File` values, which
 *  the caller lays over the decoded record. */
export type MultipartRead =
  | { ok: true; value: JsonValue; files: Record<string, unknown> }
  | { ok: false; status: 400 | 413; error: Record<string, JsonValue> };

/** The per-request caps a `@multipart` route enforces. */
export interface MultipartLimits {
  readonly maxFile: number | null;
  readonly maxParts: number;
}

const FILE_PLACEHOLDER: JsonValue = { filename: { kind: "None" }, contentType: "", bytes: "" };

/** #3276 (decisions B-F): read a `multipart/form-data` body, already held whole
 *  under the route's cap, into the record's JSON form plus its file parts. Text
 *  parts follow the form rules ([`formObject`]); a part with a filename is a file,
 *  and belongs to a `File` field. Too many parts, or a file over `maxFile`, is the
 *  `413`; a body that is not multipart at all (no boundary, no closing one) is a
 *  `MalformedForm`. */
export async function multipartObject(
  body: Uint8Array,
  contentType: string,
  fields: readonly QueryField[],
  limits: MultipartLimits,
): Promise<MultipartRead> {
  const tooLarge = (details: string): MultipartRead => ({
    ok: false,
    status: 413,
    error: { kind: "PayloadTooLarge", details },
  });
  let form: FormData;
  try {
    form = await new Request("https://multipart.invalid/", {
      method: "POST",
      headers: { "content-type": contentType },
      body: body as BodyInit,
    }).formData();
  } catch {
    return { ok: false, status: 400, error: { kind: "MalformedForm", details: "Invalid multipart body" } };
  }
  let parts = 0;
  const search = new URLSearchParams();
  const uploaded = new Map<string, File[]>();
  // `forEach`, not `entries()`: the emitted project's `lib` has no `DOM.Iterable`.
  const entries: [string, FormDataEntryValue][] = [];
  form.forEach((value, name) => entries.push([name, value]));
  for (const [name, value] of entries) {
    if (++parts > limits.maxParts) {
      return tooLarge(`more than ${limits.maxParts} parts`);
    }
    if (typeof value === "string") {
      search.append(name, value);
      continue;
    }
    if (limits.maxFile !== null && value.size > limits.maxFile) {
      return tooLarge(`a file part is over ${limits.maxFile} bytes`);
    }
    // A browser sends an unchosen file input as a part with `filename=""` and no
    // bytes. Node reads it as an empty `File`; workerd reads it as an empty string,
    // handled with the text parts below. Either way it is no file.
    if (value.name === "" && value.size === 0) continue;
    const list = uploaded.get(name);
    if (list === undefined) uploaded.set(name, [value]);
    else list.push(value);
  }
  // #3975: a rejection names the field's wire key, as the codec's own error paths do.
  const mismatch = (name: string, expected: string, actual: string): MultipartRead => ({
    ok: false,
    status: 400,
    error: { kind: "StructuralMismatch", path: `body.${name}`, expected, actual },
  });
  const textFields = fields.filter((f) => f.kind !== "file");
  const fileNames = new Set(fields.filter((f) => f.kind === "file").map(wireName));
  // A file where a text field is declared (or a text value where a file is).
  for (const name of uploaded.keys()) {
    if (!fileNames.has(name) && textFields.some((f) => wireName(f) === name)) {
      return mismatch(name, "text", "a file");
    }
  }
  for (const name of fileNames) {
    if (search.getAll(name).some((v) => v !== "")) return mismatch(name, "a file", "text");
  }
  const text = fieldsObject(search, textFields, "body", true);
  if (!text.ok) return { ok: false, status: 400, error: text.error as unknown as Record<string, JsonValue> };
  const value = text.value as Record<string, JsonValue>;
  const files: Record<string, unknown> = {};
  for (const f of fields) {
    if (f.kind !== "file") continue;
    const got = uploaded.get(wireName(f)) ?? [];
    if (!f.list && got.length > 1) return mismatch(wireName(f), "a single file", `${got.length} files`);
    const read = await Promise.all(
      got.map(async (file) => ({
        filename: file.name === "" ? { tag: "None" } : { tag: "Some", value: file.name },
        contentType: file.type === "" ? "application/octet-stream" : file.type,
        bytes: new Uint8Array(await file.arrayBuffer()),
      })),
    );
    if (f.list) {
      value[wireName(f)] = read.map(() => FILE_PLACEHOLDER);
      files[f.name] = read;
    } else if (read.length === 1) {
      value[wireName(f)] = f.option ? { kind: "Some", value: FILE_PLACEHOLDER } : FILE_PLACEHOLDER;
      files[f.name] = f.option ? { tag: "Some", value: read[0] } : read[0];
    } else if (f.option) {
      files[f.name] = { tag: "None" };
    }
  }
  return { ok: true, value, files };
}

/** #3276 (decision H): whether `request`'s `Content-Type` is a form's. The media
 *  type must be `application/x-www-form-urlencoded` (parameters stripped, case
 *  insensitive) and a `charset` parameter, when present, must be UTF-8: the
 *  decoder reads UTF-8 and nothing else, so another charset is a `415` rather
 *  than silently mis-decoded text. */
export function formMediaTypeMatches(request: Request): boolean {
  const given = request.headers.get("content-type");
  if (given === null) return false;
  const [media, ...params] = given.split(";");
  if (media.trim().toLowerCase() !== "application/x-www-form-urlencoded") return false;
  for (const p of params) {
    const eq = p.indexOf("=");
    if (eq < 0 || p.slice(0, eq).trim().toLowerCase() !== "charset") continue;
    const charset = p.slice(eq + 1).trim().replace(/^"(.*)"$/, "$1").toLowerCase();
    if (charset !== "utf-8" && charset !== "utf8") return false;
  }
  return true;
}

/** #3276: a record's wire form (what the record's `serialise_*` makes) as a
 *  form body — `a=1&b=x&b=y`, `""` when every field is absent. A list repeats its
 *  key, an `Option` is its value or nothing, and an enum is its variant's name.
 *  `Form.encode` and the test drivers use it; `queryString` is the same text
 *  behind a `?`. */
export function formString(wire: JsonValue, fields?: readonly QueryField[]): string {
  const text = queryString(wire, fields);
  return text === "" ? "" : text.slice(1);
}

export async function responseToHttpOutcome<T>(
  response: Response,
  deserialiseValue: (json: JsonValue) => Result<T, BoundaryError>,
): Promise<HttpOutcome<T>> {
  // Classify on the body's *shape*, not its status. A pre-handler rejection is a
  // `400` whose body is a `BoundaryError` carrying a recognised `kind`. A
  // handler that *ran* and returned `BadRequest(msg)` also yields a `400`, but
  // its body is `{ error: msg }` with no `kind` — the handler produced it, so it
  // is `Handled`, not `Rejected`. Reading `kind` (rather than the status) is what
  // keeps "the handler never ran" — the whole meaning of `Rejected` — accurate.
  if (response.status === 400) {
    let body: { kind?: unknown } | null = null;
    try {
      body = (await response.clone().json()) as { kind?: unknown };
    } catch {
      body = null;
    }
    if (body && typeof body.kind === "string" && BOUNDARY_REJECTION_KINDS.has(body.kind)) {
      const fields = body as Record<string, unknown>;
      return {
        tag: "Rejected",
        value: { ...fields, tag: body.kind, detail: rejectionDetail(fields) },
      };
    }
    // No boundary `kind` → the handler produced this `400`; fall through.
  }
  // A capped route's `413` and a raw route's `415` are the router's own
  // synthesised refusals, told from a handler's `PayloadTooLarge`/
  // `UnsupportedMediaType` (whose body is `{ error }`) by the `kind` they carry.
  // #3926: and a `@rateLimit` route's `429`, told from a handler's `TooManyRequests`
  // (whose body is `{ error }`) the same way.
  if (response.status === 413 || response.status === 415 || response.status === 429) {
    let body: { kind?: unknown } | null = null;
    try {
      body = (await response.clone().json()) as { kind?: unknown };
    } catch {
      body = null;
    }
    if (
      body &&
      (body.kind === "PayloadTooLarge" ||
        body.kind === "UnsupportedMediaType" ||
        body.kind === "RateLimited")
    ) {
      const fields = body as Record<string, unknown>;
      return {
        tag: "Rejected",
        value: { ...fields, tag: body.kind, detail: rejectionDetail(fields) },
      };
    }
  }
  // #707: a `405` is `Rejected(MethodNotAllowed)` only when it is the router's
  // *method fall-through* — a live path reached under a method it declares no
  // handler for. Classify on shape, not status: the router synthesises that 405
  // with an `Allow` header (`workers_entry.rs`), whereas a handler that ran and
  // returned `HttpResult.MethodNotAllowed` yields a bodyless 405 with no `Allow`
  // — the handler produced it, so it stays `Handled`. Same shape-vs-status care
  // as the `400` (`kind` body) path.
  if (response.status === 405 && response.headers.has("allow")) {
    return { tag: "Rejected", value: { tag: "MethodNotAllowed", detail: "" } };
  }
  const handled = await responseToHttpResult(response, deserialiseValue);
  return { tag: "Handled", value: handled };
}

// #706: the outcome of driving a secured route with *no credential* (`by
// Nobody`). A `401` here is the auth seam refusing the request before the
// handler ran — `Rejected(Unauthorized)` — which is unambiguous *because the
// caller sent no credential* (unlike the shared `responseToHttpOutcome`, where a
// `401` could be a handler-returned `Unauthorized`, so it stays `Handled`). Any
// other status is decoded normally: a route that is not actually secured lets
// the request through, and the case observes `Handled` rather than a false
// `Rejected`.
export async function responseToUnauthOutcome<T>(
  response: Response,
  deserialiseValue: (json: JsonValue) => Result<T, BoundaryError>,
): Promise<HttpOutcome<T>> {
  if (response.status === 401) {
    return { tag: "Rejected", value: { tag: "Unauthorized", detail: "" } };
  }
  return responseToHttpOutcome(response, deserialiseValue);
}

// v0.131 (ADR 0159): the cross-origin (CORS) policy a `from http` service carries
// via its `cors { }` section. The compiler synthesises one of these per
// CORS-enabled service and threads it into the entry router. `allowMethods` is
// derived from the service's routes at emit time (never restated by the author);
// `allowHeaders` carries the resolved list (the `content-type`/`Authorization`
// default, or the author's override). `maxAgeSecs` is the `Access-Control-Max-Age`
// in whole seconds, absent when the author gave no `maxAge`. #3925: `exposeHeaders`
// is the `Access-Control-Expose-Headers` list: the headers Bynk writes for a client to
// read plus the author's `expose` names (or `["*"]`).
export interface CorsPolicy {
  readonly origins: readonly string[];
  readonly allowMethods: readonly string[];
  readonly allowHeaders: readonly string[];
  readonly exposeHeaders: readonly string[];
  readonly credentials: boolean;
  readonly maxAgeSecs: number | null;
}

// Resolve the `Access-Control-Allow-Origin` value for a request, given the
// policy and the request's `Origin` header. A wildcard policy (`["*"]`) answers
// every origin with `*` (and needs no `Vary`, since the response does not depend
// on the request origin). A concrete allowlist **reflects** the request's origin
// when it matches — never echoes an unvalidated value — and returns `null` on no
// match, so the caller omits the header and the browser fails the request closed.
function corsResolveOrigin(policy: CorsPolicy, requestOrigin: string | null): string | null {
  if (policy.origins.length === 1 && policy.origins[0] === "*") return "*";
  if (requestOrigin !== null && policy.origins.includes(requestOrigin)) return requestOrigin;
  return null;
}

// #3926: `@rateLimit(Limiter, key: clientIp)`. The router asks the limiter, before it reads
// the request body, whether this client may have another request in the window.
// Cloudflare's `CF-Connecting-IP` is the client's address and is reliable only behind
// Cloudflare's edge; a request without it (`bynk dev`, a test that sets none) shares the
// one `unknown` key rather than going uncounted.
export async function rateLimitAllows(
  limiter: { limit(options: { key: string }): Promise<{ success: boolean }> },
  request: Request,
): Promise<boolean> {
  return rateLimitAllowsKey(limiter, request.headers.get("cf-connecting-ip") ?? "unknown");
}

// #3926: `@rateLimit(Limiter, key: identity)`. The same question for the verified caller's
// `sub`, asked after the route's actor has been verified and before the body is read, so a
// forged or expired credential never reaches it.
export async function rateLimitAllowsKey(
  limiter: { limit(options: { key: string }): Promise<{ success: boolean }> },
  key: string,
): Promise<boolean> {
  return (await limiter.limit({ key })).success;
}

// #3926: the router's `429` to a client over its limit: `Retry-After` is the limiter's window
// in seconds, and the body is the `RateLimited` rejection, so `on rejected` can render it and
// a system test can assert `Rejected(RateLimited)`.
export function rateLimitedResponse(periodSecs: number): Response {
  return new Response(
    JSON.stringify({
      kind: "RateLimited",
      details: `too many requests: try again in ${periodSecs} seconds`,
    }),
    {
      status: 429,
      headers: { "content-type": "application/json", "retry-after": String(periodSecs) },
    },
  );
}

// Stamp the CORS response headers onto an already-built `Response`, in place.
// `Response.headers` is mutable, so this works uniformly across every
// `httpResultToResponse` shape — JSON, `Raw` bytes, a redirect, an error body,
// or an SSE `ReadableStream` — without reconstructing the response or touching
// its body. When the origin does not match the allowlist, no ACAO is added (the
// browser blocks the read); a reflected origin also gets `Vary: Origin` so a
// shared cache never serves one origin's grant to another.
export function applyCors<R extends Response>(
  response: R,
  policy: CorsPolicy,
  requestOrigin: string | null,
): R {
  const allowOrigin = corsResolveOrigin(policy, requestOrigin);
  if (allowOrigin === null) return response;
  response.headers.set("access-control-allow-origin", allowOrigin);
  if (allowOrigin !== "*") response.headers.append("vary", "Origin");
  if (policy.credentials) response.headers.set("access-control-allow-credentials", "true");
  // #3925: the headers a browser script may read from a cross-origin response: the ones Bynk
  // writes for a client (a `401`'s challenge, #3914; `Retry-After`; `Location`; `ETag`) and the
  // author's `expose` names. Naming a header the response does not carry is harmless.
  if (policy.exposeHeaders.length > 0) {
    response.headers.set("access-control-expose-headers", policy.exposeHeaders.join(", "));
  }
  return response;
}

// #3914 (RFC 9110 §15.5.2): every `401` carries a `WWW-Authenticate` challenge derived from
// the route's actor(s), in the order given (one header line per challenge). A response that
// already carries one is left alone. A `Bearer` challenge gains `error="invalid_token"` (RFC
// 6750 §3) only when the request presented a bearer token, and never an `error_description`.
export function applyChallenge<R extends Response>(
  response: R,
  request: Request,
  challenges: readonly string[],
): R {
  if (response.status !== 401 || response.headers.has("www-authenticate")) return response;
  const presented = /^\s*bearer\s+\S/i.test(request.headers.get("authorization") ?? "");
  for (const c of challenges) {
    const withError = presented && c.startsWith("Bearer ") ? `${c}, error="invalid_token"` : c;
    response.headers.append("www-authenticate", withError);
  }
  return response;
}

// Build the `204 No Content` preflight response for an `OPTIONS` request against
// a CORS-enabled route. Answered by the entry router *before* the auth seam — a
// preflight is credential-less by spec, so it must not be rejected by a `by`
// actor / Bearer check. A non-allowlisted origin still gets a bodyless `204`, but
// without the `Access-Control-*` grant, so the browser's preflight check fails
// closed.
export function corsPreflightResponse(policy: CorsPolicy, requestOrigin: string | null): Response {
  const headers = new Headers();
  const allowOrigin = corsResolveOrigin(policy, requestOrigin);
  if (allowOrigin !== null) {
    headers.set("access-control-allow-origin", allowOrigin);
    if (allowOrigin !== "*") headers.append("vary", "Origin");
    if (policy.credentials) headers.set("access-control-allow-credentials", "true");
    headers.set("access-control-allow-methods", policy.allowMethods.join(", "));
    headers.set("access-control-allow-headers", policy.allowHeaders.join(", "));
    if (policy.maxAgeSecs !== null) {
      headers.set("access-control-max-age", String(policy.maxAgeSecs));
    }
  }
  return new Response(null, { status: 204, headers });
}

// v0.141 (ADR 0164): the security-headers policy a `from http` service carries
// via its `security { }` section. Unlike CORS, the compiler synthesises one of
// these for *every* `from http` service (not only those with a block), because
// the safe header is on by default — a service with no `security { }` still gets
// `{ nosniff: true, hstsMaxAgeSecs: null }`. `nosniff` stamps
// `X-Content-Type-Options: nosniff` (a JSON/text body a browser must not
// MIME-sniff into HTML); `hstsMaxAgeSecs`, when non-null, stamps
// `Strict-Transport-Security: max-age=…` (the opt-in HTTPS pin).
export interface SecurityPolicy {
  readonly nosniff: boolean;
  readonly hstsMaxAgeSecs: number | null;
  // #3923: the `Content-Security-Policy` and `Referrer-Policy` an HTML response gets,
  // both resolved at compile time (the `security { }` fields or their defaults).
  readonly htmlCsp: string;
  // #3927 (§12): what a forwarded pass-through answer is given where its upstream sent no policy. Absent, it is
  // `htmlCsp`. A service with `csp: computed` sets it to the framing policy alone, because the
  // computed `htmlCsp` lists the hashes of this service's own pages, which the proxied page is not.
  readonly htmlCspForward?: string;
  readonly htmlReferrerPolicy: string;
}

// Stamp the security response headers onto an already-built `Response`, in place
// — the `applyCors` shape. `Response.headers` is mutable, so this works
// uniformly across every response family (JSON, `Raw` bytes, a redirect, an
// error body, an SSE stream, and the synthesised preflight / `405` / `304`).
// Composes with `applyCors`: the two set **disjoint** headers, so stamping order
// is irrelevant. `set` (not `append`) is idempotent and last-writer-wins, so a
// header also set at the edge (e.g. Cloudflare) is simply overwritten with the
// policy's value.
export function applySecurityHeaders<R extends Response>(
  response: R,
  policy: SecurityPolicy,
): R {
  if (policy.nosniff) response.headers.set("x-content-type-options", "nosniff");
  if (policy.hstsMaxAgeSecs !== null) {
    response.headers.set("strict-transport-security", `max-age=${policy.hstsMaxAgeSecs}`);
  }
  // #3923: framing and referrer protection for a page. It is decided by the response's
  // own media type (parameters stripped), so a JSON API is unchanged.
  const mediaType = (response.headers.get("content-type") ?? "").split(";")[0]!.trim().toLowerCase();
  if (mediaType === "text/html") {
    response.headers.set("content-security-policy", policy.htmlCsp);
    response.headers.set("referrer-policy", policy.htmlReferrerPolicy);
  }
  return response;
}

// v0.140 (ADR 0163): a **weak** validator over a response's serialised body, from
// a fast non-cryptographic hash (FNV-1a, 32-bit). Weak (`W/"…"`) is correct here —
// the guarantee is *semantic* equivalence of the representation, which weak
// validators exist for, and a byte range (the one place a strong validator is
// required) is answered only by a handler's own `PartialContent`, which carries its own strong tag (#4466). Synchronous, so `httpResultToResponse` stays sync
// (no `await crypto.subtle`); a stronger hash (SHA-256) is a drop-in swap behind
// this name if ever needed.
export function weakETag(body: string): string {
  // FNV-1a over the string's UTF-16 code units. The exact byte basis is immaterial
  // to correctness — a validator only has to *change when the body changes* — so
  // hashing code units directly avoids a `TextEncoder` allocation on the hot path.
  let hash = 0x811c9dc5;
  for (let i = 0; i < body.length; i++) {
    hash ^= body.charCodeAt(i);
    // `* 16777619` (the FNV prime) in 32-bit via `Math.imul`.
    hash = Math.imul(hash, 0x01000193);
  }
  // `>>> 0` to an unsigned 32-bit; base-36 for a compact opaque token.
  return `W/"${(hash >>> 0).toString(36)}"`;
}

// Caching raw responses: the largest `Raw` body that gets the automatic weak
// `ETag` — 1 MiB. Hashing is synchronous and proportional to the body, so above
// this a `GET` carries no automatic validator; the handler supplies one through
// `RawTagged` instead.
export const RAW_WEAK_ETAG_MAX_BYTES = 1024 * 1024;

// Caching raw responses: `weakETag`'s FNV-1a, over a `Raw` body's octets, in the
// same `W/"<base36>"` form.
function weakETagBytes(body: Uint8Array): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < body.length; i++) {
    hash ^= body[i];
    hash = Math.imul(hash, 0x01000193);
  }
  return `W/"${(hash >>> 0).toString(36)}"`;
}

// Caching raw responses: an entity tag as RFC 9110 §8.8.3 writes it — an optional
// `W/` and a double-quoted run of `etagc` (`%x21 / %x23-7E`). The grammar's
// `obs-text` is left out, so every accepted tag is also a valid header value.
function isEntityTag(tag: string): boolean {
  return /^(W\/)?"[\x21\x23-\x7E]*"$/.test(tag);
}

// v0.140 (ADR 0163): stamp a `Cache-Control` freshness directive onto an
// already-built `Response`, in place — the opt-in half of caching, driven by a
// handler's `@cache(maxAge:, scope:)` annotation. `scope` is the author's
// `public`/`private` (default `private`, so a *shared* cache never stores unless
// the author opts in); `maxAgeSecs` is `maxAge` in whole seconds. Only called for
// a `GET` that carries `@cache`; a route without it emits no `Cache-Control` and
// stays revalidatable through its `ETag` alone. `immutable` (caching raw
// responses, RFC 8246) appends the directive: the author's promise that the
// representation at this URL never changes, so no cache revalidates it within
// `max-age`. The dispatch passes it only when `true`.
export function applyCache<R extends Response>(
  response: R,
  maxAgeSecs: number,
  scope: "public" | "private",
  immutable?: boolean,
): R {
  // #3277: a response that sets a cookie is one user's, so a shared cache must
  // never store it: `public` becomes `private` whenever a `Set-Cookie` is present.
  const effective = response.headers.has("set-cookie") ? "private" : scope;
  const directives = `${effective}, max-age=${maxAgeSecs}`;
  response.headers.set("cache-control", immutable ? `${directives}, immutable` : directives);
  return response;
}

// First-party registry L7 (#2414, Decision C): a Worker that declares an
// `EdgeCache` instance is served through Workers Cache, which stores what it may
// under RFC 9111, a `404` included (heuristically cacheable). So in such a
// Worker only a `@cache` route's `2xx` carries the route's freshness, and every
// other `GET`/`HEAD` response says `no-store`. `applyEdgeCache` is `applyCache`
// for a `2xx` and `no-store` otherwise; `noStore` marks a `GET` route without
// `@cache`; `edgeCacheGuard` runs last, on whatever the entry answered, and
// marks a `GET`/`HEAD` response that carries no `Cache-Control` yet (the
// router's `404`/`405`, a rejection, a fault). A `101` (a WebSocket upgrade,
// which the cache bypasses) passes through untouched.
export function applyEdgeCache<R extends Response>(
  response: R,
  maxAgeSecs: number,
  scope: "public" | "private",
  immutable?: boolean,
): R {
  if (response.status >= 200 && response.status < 300) {
    return applyCache(response, maxAgeSecs, scope, immutable);
  }
  return noStore(response);
}

// Review of #2417: a Worker that negotiates its locale from `Accept-Language`
// answers one URL differently per language, so an edge-cached response names
// the header in `Vary`, and the cache keeps one variant per language.
export function varyAcceptLanguage<R extends Response>(response: R): R {
  const vary = response.headers.get("vary");
  if (vary === null) {
    response.headers.set("vary", "accept-language");
  } else if (!vary.toLowerCase().split(",").some((v) => v.trim() === "accept-language" || v.trim() === "*")) {
    response.headers.set("vary", `${vary}, accept-language`);
  }
  return response;
}

export function noStore<R extends Response>(response: R): R {
  response.headers.set("cache-control", "no-store");
  return response;
}

// #3922: a route guarded by an actor that carries a credential answers one caller's data, so
// every response of it says `private` unless the route already set a `Cache-Control` (an
// `@cache`, `noStore`, or a response that sets a cookie). `private` still lets the caller's own
// browser keep and revalidate it; only a shared cache is told not to store it.
export function privateByDefault<R extends Response>(response: R): R {
  if (!response.headers.has("cache-control")) response.headers.set("cache-control", "private");
  return response;
}

export function edgeCacheGuard(request: Request, response: Response): Response {
  if (request.method !== "GET" && request.method !== "HEAD") return response;
  if (response.status === 101 || response.headers.has("cache-control")) return response;
  try {
    return noStore(response);
  } catch {
    // A response with immutable headers is copied, not mutated.
    const copy = new Response(response.body, response);
    copy.headers.set("cache-control", "no-store");
    return copy;
  }
}

// v0.140 (ADR 0163): the conditional-`GET` router decision. When the built
// response carries a weak `ETag` and the request's `If-None-Match` lists a
// matching validator, answer `304 Not Modified` with an empty body, copying the
// `ETag` and any `Cache-Control` across (RFC 9110 §15.4.5 — a `304` carries the
// caching headers a `200` would have). Otherwise the response passes through
// untouched. Like the CORS preflight and the method-semantics `405`, the `304` is
// a *router* response synthesised from the request validator, never an
// `HttpResult` variant (ADR 0126 D4). Runs *after* the handler (the body must
// exist to hash), so it saves bandwidth, not server work.
export function notModifiedIfMatch<R extends Response>(
  response: R,
  request: Request,
): R | Response {
  // #4466: RFC 9110 §13.2.2 evaluates `If-None-Match` (step 3) before `If-Range` (step 5), so a
  // matching `If-None-Match` is answered `304` first: a bodyless answer cannot leak stale bytes. A
  // `206` that does not short-circuit is checked against `If-Range` before it is sent.
  const etag = response.headers.get("etag");
  const ifNoneMatch = request.headers.get("if-none-match");
  if (etag === null || ifNoneMatch === null || !ifNoneMatchMatches(ifNoneMatch, etag)) {
    return ifRangeGuard(response, request);
  }
  const headers = new Headers();
  headers.set("etag", etag);
  const cacheControl = response.headers.get("cache-control");
  if (cacheControl !== null) headers.set("cache-control", cacheControl);
  // #3277: a handler that rotates a cookie while answering the same body must
  // not lose it to the conditional-`GET` short-circuit.
  for (const cookie of response.headers.getSetCookie()) headers.append("set-cookie", cookie);
  return new Response(null, { status: 304, headers });
}

// RFC 9110 §13.1.2: `If-None-Match` is a comma-separated list of entity tags (or a
// bare `*`, matching any current representation), compared with the **weak**
// comparison function — the `W/` prefix is ignored on both sides. Our validators
// are always weak and a conditional client echoes back exactly what we sent, but
// handling the list, `*`, and weak comparison keeps this correct against any
// conformant client.
//
// The list is tokenised by entity tag, not split on `,`: a handler-supplied
// `RawTagged` tag may itself contain a comma (`etagc` admits `%x2C`), so
// `"a,b"` must stay one tag.
function ifNoneMatchMatches(headerValue: string, etag: string): boolean {
  const target = stripWeakPrefix(etag);
  for (const [candidate] of headerValue.matchAll(/\*|(?:W\/)?"[^"]*"/g)) {
    if (candidate === "*") return true;
    if (stripWeakPrefix(candidate) === target) return true;
  }
  return false;
}

function stripWeakPrefix(tag: string): string {
  return tag.startsWith("W/") ? tag.slice(2) : tag;
}

// ---------------------------------------------------------------------------
// #3752 (pass-through HTTP, slice 3): an `on ANY(…)` route, its request and the
// upstream answer it passes through (`design/tracks/pass-through-http.md` §6, §7).

const INBOUND_REQUEST = Symbol("bynk.inboundRequest");
const FORWARDED_RESPONSE = Symbol("bynk.forwardedResponse");

/** D11: the request an `ANY` route forwards. Its body is read only by
 *  `Upstream.forward`, once. */
export interface InboundRequestView {
  method(): string;
  headers(): RequestHeaders;
  query(): string;
}

/** D8: an upstream's answer, produced only by `Upstream.forward` (or, in a suite,
 *  `Forwarded.of`). */
export interface ForwardedView {
  status(): number;
  header(name: string): Option<string>;
}

interface InboundState {
  readonly request: Request;
  consumed: boolean;
  /** D15: the route's effective `maxBody`, which bounds the body `forward` streams. */
  readonly cap: number | undefined;
  /** D16: where the route matched the request, for reversing its mapping. */
  readonly place: PassThroughPlace | undefined;
}

/** D16: where an `ANY` route matched a request. `mount` is rebuilt from the segments the route
 *  matched before its rest, each as it appeared in the request, joined by single `/`: never sliced
 *  from the raw path, so `//blog/x` mounts at `/blog`, and a root mount is `""`. `rest` is the raw
 *  rest the router bound. */
export interface PassThroughPlace {
  readonly mount: string;
  readonly rest: string;
}

/** D16: the place `pattern` matched `path` at. */
export function passThroughPlace(pattern: string, path: string): PassThroughPlace {
  const segments = pattern.split("/").filter(Boolean);
  const last = segments[segments.length - 1];
  const before = last !== undefined && isRestSegment(last) ? segments.length - 1 : segments.length;
  const raw: string[] = [];
  let at = 0;
  while (raw.length < before) {
    while (path[at] === "/") at++;
    if (at >= path.length) break;
    const end = path.indexOf("/", at);
    const stop = end === -1 ? path.length : end;
    raw.push(path.slice(at, stop));
    at = stop;
  }
  return { mount: raw.length === 0 ? "" : `/${raw.join("/")}`, rest: path.slice(at) };
}

/** The `InboundRequest` view of `request`; `headers` is the route's own
 *  `RequestHeaders` view, its consumed credential hidden. */
export function inboundRequest<T extends InboundRequestView = InboundRequestView>(
  request: Request,
  headers: RequestHeaders,
  cap?: number,
  place?: PassThroughPlace,
): T {
  const url = new URL(request.url);
  const view: InboundRequestView = {
    method: () => request.method.toUpperCase(),
    headers: () => headers,
    query: () => url.search.startsWith("?") ? url.search.slice(1) : url.search,
  };
  const state: InboundState = { request, consumed: false, cap, place };
  Object.defineProperty(view, INBOUND_REQUEST, { value: state, enumerable: false });
  // The program's `InboundRequest` is this view under its brand.
  return view as T;
}

function inboundState(view: InboundRequestView): InboundState {
  const state = (view as unknown as { [INBOUND_REQUEST]?: InboundState })[INBOUND_REQUEST];
  if (state === undefined) throw new Error("bynk: not an inbound request");
  return state;
}

/** The platform request behind `view`, for `Upstream.forward`. A second forward of
 *  one request faults, as a second read of a `Stream` does (D11). */
export function inboundRequestTake(view: InboundRequestView): Request {
  const state = (view as unknown as { [INBOUND_REQUEST]?: InboundState })[INBOUND_REQUEST];
  if (state === undefined) throw new Error("bynk: not an inbound request");
  if (state.consumed) throw new Error("bynk: an inbound request is forwarded at most once");
  state.consumed = true;
  return state.request;
}

/** A `Forwarded` over an upstream's `response`. */
export function forwarded(response: Response): ForwardedView {
  const view: ForwardedView = {
    status: () => response.status,
    header: (name: string) => {
      const v = response.headers.get(name);
      return v === null ? { tag: "None" } : { tag: "Some", value: v };
    },
  };
  Object.defineProperty(view, FORWARDED_RESPONSE, { value: response, enumerable: false });
  return view;
}

/** D20: `Forwarded.of(status, headerLines, body)`, a suite's upstream answer: the
 *  status, `"name: value"` header lines (a line without a colon is ignored) and a
 *  streamed body, which a null-body status (`101`, `204`, `205`, `304`) drops. */
export function forwardedOf<T extends ForwardedView = ForwardedView>(
  status: number,
  headerLines: readonly string[],
  body: AsyncIterable<Uint8Array>,
): T {
  const headers = new Headers();
  for (const line of headerLines) {
    const i = line.indexOf(":");
    if (i > 0) headers.append(line.slice(0, i).trim(), line.slice(i + 1).trim());
  }
  const nullBody = status === 101 || status === 204 || status === 205 || status === 304;
  const init = { status: status === 101 ? 200 : status, headers };
  const response = new Response(nullBody ? null : byteStreamBody(body), init);
  // A `101` can't be constructed; it stands for an upstream that answered one.
  if (status === 101) Object.defineProperty(response, "status", { value: 101 });
  // The program's `Forwarded` is this view under its brand.
  return forwarded(response) as T;
}

function forwardedResponse(view: ForwardedView): Response {
  const response = (view as unknown as { [FORWARDED_RESPONSE]?: Response })[FORWARDED_RESPONSE];
  if (response === undefined) throw new Error("bynk: not a forwarded response");
  return response;
}

/** The methods an `ANY` route forwards (D7); any other is answered `501`. */
const PASS_THROUGH_METHODS = new Set(["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"]);

/** D7, D15: whether an `ANY` route refuses `request` with `501` before its handler
 *  runs: a method outside the seven (`TRACE`, `CONNECT`, `PROPFIND`), or an
 *  `Upgrade` (a WebSocket would tunnel through the proxy). */
export function passThroughRefuses(request: Request): boolean {
  return !PASS_THROUGH_METHODS.has(request.method.toUpperCase()) || request.headers.has("upgrade");
}

/** D5: whether an `ANY` route matching `path` yields it to an ordinary route,
 *  one of `ordinary`, that is as specific: that route owns the path, for every
 *  method, so a wrong method there is its `405`, never the upstream's. */
export function passThroughYields(path: string, ordinary: readonly string[]): boolean {
  return ordinary.some((p) => matchPath(p, path) !== null);
}

/** D5, D10: whether an `ANY` route owns `path`; each entry is an `ANY` route's
 *  pattern and the ordinary patterns it yields to. A CORS preflight never answers
 *  for a path a pass-through route owns. */
export function passThroughOwns(
  path: string,
  routes: readonly (readonly [string, readonly string[]])[],
): boolean {
  return routes.some(([p, ordinary]) => matchPath(p, path) !== null && !passThroughYields(path, ordinary));
}

/** RFC 9110 §7.6.1: hop-by-hop response headers, never passed on. */
const HOP_BY_HOP = ["connection", "keep-alive", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade"];

/** #3927 (§12): the answers a pass-through route made itself (`Respond`), as opposed to forwarded. A
 *  page of the service's own is given its `htmlCsp`, which a computed policy makes from its own pages;
 *  a forwarded page is not one of them and is given `htmlCspForward`. */
const ownAnswers = new WeakSet<Response>();

/** D9: the response an `ANY` route's `PassThrough` becomes. A `Forward` passes the
 *  upstream's status, headers and body through, streamed, never buffered: no
 *  `ETag`, `304`, `HEAD` body, `Allow` or CORS is synthesised. Hop-by-hop headers,
 *  `proxy-authenticate`, `set-cookie` (slice 4 adds the opt-in) and the upstream's
 *  own `strict-transport-security` (the proxy's policy is stamped after) never
 *  pass. A `Respond` is an ordinary `HttpResult[()]` answer, and so is a bare
 *  `HttpResult`: the route's actor refusing the caller (`401`, `403`) before the
 *  handler runs. */
export function passThroughResponse(
  result:
    | { readonly tag: "Forward"; readonly response: ForwardedView }
    | { readonly tag: "Respond"; readonly result: HttpResult<unknown> }
    | HttpResult<unknown>,
  request: Request,
  opts?: {
    readonly weakEtag?: boolean;
    readonly problem?: boolean;
    /** D9: the route's actor carries a credential. */
    readonly credentialed?: boolean;
    /** D9: the Worker answers through the edge cache. */
    readonly edgeCache?: boolean;
  },
): Response {
  if (result.tag !== "Forward") {
    const local = result.tag === "Respond" ? result.result : result;
    const answer = httpResultToResponse(local, () => null, { problem: opts?.problem });
    const own = request.method.toUpperCase() === "HEAD" ? headResponse(answer) : answer;
    ownAnswers.add(own);
    return own;
  }
  const upstream = forwardedResponse(result.response);
  if (upstream.status === 101) {
    // §7.4: no `Upgrade` is forwarded, so a `101` is an upstream fault.
    upstream.body?.cancel().catch(() => {});
    return new Response(null, { status: 502 });
  }
  const policy = forwardedPolicy(result.response);
  const answer = withoutUpstreamOnlyHeaders(upstream, policy.cookies);
  if (opts?.credentialed === true || policy.credentialed) privateOnly(answer.headers);
  if (opts?.edgeCache === true) varyGuard(request, answer.headers);
  return answer;
}

/** D9: a `Cache-Control` that keeps one caller's answer out of a shared cache: `private`, with
 *  `public`, `s-maxage` and `proxy-revalidate` removed and the rest kept; `no-store` is left alone. */
function privateOnly(headers: Headers): void {
  const given = headers.get("cache-control") ?? "";
  const directives = given.split(",").map((d) => d.trim()).filter((d) => d !== "");
  if (directives.some((d) => d.toLowerCase() === "no-store")) return;
  const kept = directives.filter((d) => !/^(public|private|proxy-revalidate|s-maxage\s*=.*)$/i.test(d));
  headers.set("cache-control", ["private", ...kept].join(", "));
}

/** D9 (§8 cache poisoning): the edge cache keys on the URL and ignores `Vary` beyond
 *  `Accept-Encoding`, so an answer that varies on anything else is never stored there. */
function varyGuard(request: Request, headers: Headers): void {
  const method = request.method.toUpperCase();
  if (method !== "GET" && method !== "HEAD") return;
  const vary = (headers.get("vary") ?? "").split(",").map((v) => v.trim().toLowerCase()).filter((v) => v !== "");
  if (vary.some((v) => v !== "accept-encoding")) headers.set("cache-control", "no-store");
}

/** What `forward` did to a `Forwarded` (D9, D14): whether it kept re-scoped `Set-Cookie`s, and
 *  whether a credential went to the upstream or came back. A `Forwarded` built otherwise (a stub of
 *  `forward`) has neither, so its cookies are stripped. */
interface ForwardedPolicy {
  readonly cookies: boolean;
  readonly credentialed: boolean;
}

const FORWARDED_POLICY = Symbol("bynk.forwardedPolicy");

function forwardedPolicy(view: ForwardedView): ForwardedPolicy {
  return (view as unknown as { [FORWARDED_POLICY]?: ForwardedPolicy })[FORWARDED_POLICY] ?? { cookies: false, credentialed: false };
}

/** D9: `response` without the headers an upstream's answer never passes on: hop-by-hop ones and
 *  the names listed in `Connection`, `proxy-authenticate`, `set-cookie` and the upstream's own
 *  `strict-transport-security`. `forward` applies it to what the exchange answered, so a suite's
 *  `Forwarded` is already the answer the router passes through, and the router applies it again. */
function withoutUpstreamOnlyHeaders(upstream: Response, keepCookies = false): Response {
  const headers = new Headers(upstream.headers);
  const listed = (headers.get("connection") ?? "").split(",").map((n) => n.trim().toLowerCase()).filter((n) => n !== "");
  const cookies = keepCookies ? headers.getSetCookie() : [];
  for (const name of [...HOP_BY_HOP, ...listed, "proxy-authenticate", "set-cookie", "strict-transport-security"]) {
    headers.delete(name);
  }
  for (const cookie of cookies) headers.append("set-cookie", cookie);
  return new Response(upstream.body, { status: upstream.status, statusText: upstream.statusText, headers });
}

/** D9: the service's security headers on a pass-through answer. `nosniff` and the
 *  policy's HSTS are stamped (the upstream's own HSTS never reached here); an HTML
 *  answer's `Content-Security-Policy` and `Referrer-Policy` are filled only where
 *  the upstream sent none, since the proxied site knows its own. */
export function applyPassThroughSecurity(response: Response, policy: SecurityPolicy): Response {
  if (policy.nosniff) response.headers.set("x-content-type-options", "nosniff");
  if (policy.hstsMaxAgeSecs !== null) {
    response.headers.set("strict-transport-security", `max-age=${policy.hstsMaxAgeSecs}`);
  }
  const mediaType = (response.headers.get("content-type") ?? "").split(";")[0]!.trim().toLowerCase();
  if (mediaType === "text/html") {
    const csp = ownAnswers.has(response) ? policy.htmlCsp : (policy.htmlCspForward ?? policy.htmlCsp);
    if (!response.headers.has("content-security-policy")) response.headers.set("content-security-policy", csp);
    if (!response.headers.has("referrer-policy")) response.headers.set("referrer-policy", policy.htmlReferrerPolicy);
  }
  return response;
}

/** D13: an `Upstream` instance's declared origin and head timeout. */
export interface UpstreamConfig {
  readonly origin: string;
  readonly timeoutSecs: number;
  /** D14: the credential headers forwarded (`@forwardHeaders`); `authorization` and `cookie` are stripped otherwise. */
  readonly forwardHeaders?: readonly string[];
  /** D14: whether `X-Forwarded-For` is sent (`@forwardedFor`, on by default). */
  readonly forwardedFor?: boolean;
  /** D18: whether the current trace is sent (`@propagateTrace`, off by default). */
  readonly propagateTrace?: boolean;
  /** D14: whether the upstream's `Set-Cookie`s are kept, re-scoped (`@responseCookies`, off by default). */
  readonly responseCookies?: boolean;
  /** #4669, #4670: the cookies the proxy owns (its `SignedCookie` actors', and every field of a
   *  handler's `cookies` record), which an upstream's `Set-Cookie` never replaces: one of these
   *  names is dropped. */
  readonly ownCookies?: readonly string[];
  /** D14: the request header the platform reports the client's address in, which a client can't
   *  set (`cf-connecting-ip` on Workers). Without one no `X-Forwarded-For` is sent. */
  readonly clientIpHeader?: string;
}

/** D14: request headers never forwarded: hop-by-hop ones (RFC 9110 §7.6.1), the ones the platform
 *  owns, `proxy-authorization`, the forwarding headers (replaced below), the other client-address
 *  headers an upstream may trust (`true-client-ip` and the like: a visitor can set any of them) and
 *  the client's trace (ADR 1024: a client's trace is never believed). `cf-*` and `x-forwarded-*`
 *  go by prefix. */
const NEVER_FORWARDED = new Set([
  "connection", "keep-alive", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade",
  "host", "content-length", "expect", "proxy-authorization", "forwarded", "x-real-ip",
  "true-client-ip", "x-client-ip", "x-cluster-client-ip", "client-ip", "fastly-client-ip",
  "x-originating-ip", "x-remote-ip", "x-remote-addr",
  "traceparent", "tracestate",
  // #5700: it names this Worker's build, which a Bynk Worker upstream would refuse to be.
  "x-bynk-build",
]);

/** D14: the headers `forward` sends. Every end-to-end header the handler sees (the route actor's
 *  consumed credential is already hidden from it), less the ones never forwarded and the names
 *  `Connection` lists, all compared in lower case; `authorization` and `cookie` only when the
 *  instance names them. Then the forwarding headers, set here and never taken from the client:
 *  `X-Forwarded-For` from the platform's own report of the client's address, `X-Forwarded-Proto`
 *  and `X-Forwarded-Host` from the URL the client used, and `traceparent` when asked (D18). */
export function upstreamRequestHeaders(config: UpstreamConfig, view: InboundRequestView, request: Request): Headers {
  const inbound = view.headers().entries();
  const connection = request.headers.get("connection") ?? inbound.get("connection") ?? "";
  const listed = new Set(connection.split(",").map((n) => n.trim().toLowerCase()).filter((n) => n !== ""));
  const credentials = new Set((config.forwardHeaders ?? []).map((n) => n.toLowerCase()));
  const out = new Headers();
  for (const [raw, value] of inbound) {
    const name = raw.trim().toLowerCase();
    if (NEVER_FORWARDED.has(name) || listed.has(name) || name.startsWith("cf-") || name.startsWith("x-forwarded-")) continue;
    if ((name === "authorization" || name === "cookie") && !credentials.has(name)) continue;
    out.set(name, value);
  }
  const url = new URL(request.url);
  if (config.forwardedFor !== false && config.clientIpHeader !== undefined) {
    const address = request.headers.get(config.clientIpHeader)?.trim();
    if (address !== undefined && address !== "") out.set("x-forwarded-for", address);
  }
  out.set("x-forwarded-proto", url.protocol.replace(/:$/, ""));
  out.set("x-forwarded-host", url.host);
  if (config.propagateTrace === true) {
    const traceparent = outgoingTraceparent();
    if (traceparent !== undefined) out.set("traceparent", traceparent);
  }
  return out;
}

/** D15: `body` read under `cap`, counted as it streams; the pull that crosses it errors the stream
 *  (and `crossed` records it), so the exchange is aborted. */
function cappedBody(body: ReadableStream<Uint8Array>, cap: number, crossed: { hit: boolean }): ReadableStream<Uint8Array> {
  const reader = body.getReader();
  let size = 0;
  return new ReadableStream<Uint8Array>({
    async pull(controller) {
      const { done, value } = await reader.read();
      if (done) {
        controller.close();
        return;
      }
      size += value.byteLength;
      if (size > cap) {
        crossed.hit = true;
        reader.cancel().catch(() => {});
        controller.error(new BodyTooLarge(cap));
        return;
      }
      controller.enqueue(value);
    },
    cancel(reason) {
      return reader.cancel(reason);
    },
  });
}

/** D15: the body `forward` streams, under the route's cap. A declared `Content-Length` over it is
 *  `BodyTooLarge` before anything is sent, which the router answers `413`. One within it reaches
 *  the upstream with the same length where the platform can frame it so (`FixedLengthStream` on
 *  Workers); otherwise the body is sent chunked. */
function upstreamBody(request: Request, cap: number | undefined, crossed: { hit: boolean }): ReadableStream<Uint8Array> | null {
  if (request.body === null) return null;
  const declared = request.headers.get("content-length");
  const length = declared === null ? undefined : Number(declared);
  const known = length !== undefined && Number.isSafeInteger(length) && length >= 0;
  if (cap !== undefined && known && length > cap) throw new BodyTooLarge(cap);
  const body = cap === undefined ? request.body : cappedBody(request.body, cap, crossed);
  const Fixed = (globalThis as { FixedLengthStream?: new (n: number) => TransformStream<Uint8Array, Uint8Array> }).FixedLengthStream;
  return known && Fixed !== undefined ? body.pipeThrough(new Fixed(length)) : body;
}

type UpstreamFailure = { readonly tag: "Timeout" } | { readonly tag: "Unreachable" } | { readonly tag: "InvalidPath" };

/** Each `%XX` escape of `segment` decoded alone, so a malformed one stays as
 *  written rather than failing the whole segment. */
function decodeEscapes(segment: string): string {
  return segment.replace(/%([0-9a-fA-F]{2})/g, (_, hex: string) => String.fromCharCode(parseInt(hex, 16)));
}

const isDot = (part: string): boolean => part === "." || part === "..";

/** How many times a segment is decoded: an upstream, or a cache or framework in
 *  front of it, may decode a path more than once. */
const DECODE_ROUNDS = 3;

/** Why one raw `segment` of a path can't be sent, or `null`. It is decoded up to
 *  [`DECODE_ROUNDS`] times; at every stage it may hold no control character, and
 *  split on `/` and `\` it may have no `.` or `..` component. A segment still
 *  changing after the last round is refused: it could decode to anything. */
function segmentProblem(segment: string): string | null {
  let current = segment;
  for (let round = 0; ; round++) {
    if (/[\u0000-\u001f\u007f]/.test(current)) return "holds a control character once decoded";
    if (current.split(/[/\\]/).some(isDot)) return "has a `.` or `..` segment";
    const next = decodeEscapes(current);
    if (next === current) return null;
    if (round === DECODE_ROUNDS) return "is still encoded after decoding it three times";
    current = next;
  }
}

/** D13, §8 (SSRF into the upstream's private paths): why `path` can't be sent, or
 *  `null`. It must start with `/` and hold no `?`, `#` or control character. No
 *  segment, with `\` read as `/` as a URL parser does, may be or decode to a `.`
 *  or `..` component (`%2e%2e`, `..%2F..%2Fadmin`, `..%5Cadmin`, the double-encoded
 *  `%252e%252e`) or a control character (`%0d%0a`), however many times an upstream
 *  or a middlebox decodes it. An encoded slash with no dot component (`a%2Fb`) is
 *  sent as received. */
export function upstreamPathProblem(path: string): string | null {
  if (!path.startsWith("/")) return "does not start with `/`";
  if (/[?#\u0000-\u001f\u007f]/.test(path)) return "holds `?`, `#` or a control character";
  for (const segment of path.split(/[/\\]/)) {
    const problem = segmentProblem(segment);
    if (problem !== null) return problem;
  }
  return null;
}

/** D13: the URL `forward` sends, built textually (origin, then path, then `?` and
 *  the raw query), never by resolving a reference against a base. */
export function upstreamUrl(origin: string, path: string, query: string): string {
  return query === "" ? `${origin}${path}` : `${origin}${path}?${query}`;
}

/** D13: `Upstream.forward`. The path is checked, the URL built textually and its
 *  origin compared with the declared one before anything is sent; the method and
 *  raw query pass, the body streams, no inbound header is forwarded (slice 4 adds
 *  the header policy) and a redirect is returned, never followed. `@timeout` bounds
 *  the head; the body streams after it. */
export async function upstreamForward(
  config: UpstreamConfig,
  view: InboundRequestView,
  path: string,
  fetcher: (input: string, init: RequestInit) => Promise<Response> = (input, init) => globalThis.fetch(input, init),
): Promise<Result<ForwardedView, UpstreamFailure>> {
  return upstreamExchange(config, view, path, async (url, init) => {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), config.timeoutSecs * 1000);
    try {
      return { tag: "Ok", value: forwarded(await fetcher(url, { ...init, signal: controller.signal })) };
    } catch {
      return { tag: "Err", error: controller.signal.aborted ? { tag: "Timeout" } : { tag: "Unreachable" } };
    } finally {
      clearTimeout(timer);
    }
  });
}

/** The policy `upstreamForward` applies before anything is sent (D13, D15): the path checks, the
 *  textual URL and its origin, the method, raw query and streamed body, manual redirects and no
 *  inbound header. Only `send`, the exchange itself, differs between the platform and D20's double. */
async function upstreamExchange(
  config: UpstreamConfig,
  view: InboundRequestView,
  path: string,
  send: (url: string, init: RequestInit & { duplex?: "half" }) => Promise<Result<ForwardedView, UpstreamFailure>>,
): Promise<Result<ForwardedView, UpstreamFailure>> {
  if (upstreamPathProblem(path) !== null) return { tag: "Err", error: { tag: "InvalidPath" } };
  const url = upstreamUrl(config.origin, path, view.query());
  let target: URL;
  try {
    target = new URL(url);
  } catch {
    return { tag: "Err", error: { tag: "InvalidPath" } };
  }
  if (target.origin !== new URL(config.origin).origin) return { tag: "Err", error: { tag: "InvalidPath" } };
  const headers = upstreamRequestHeaders(config, view, inboundState(view).request);
  const { cap, place } = inboundState(view);
  const request = inboundRequestTake(view);
  const method = request.method.toUpperCase();
  const init: RequestInit & { duplex?: "half" } = { method, redirect: "manual", headers };
  const crossed = { hit: false };
  if (method !== "GET" && method !== "HEAD") {
    const body = upstreamBody(request, cap, crossed);
    if (body !== null) {
      init.body = body;
      init.duplex = "half";
    }
  }
  const answer = await send(url, init);
  // D15: a body that ran past the cap aborted the exchange; the router answers `413`, and the
  // handler never sees an `Err` for it.
  if (crossed.hit) throw new BodyTooLarge(cap ?? 0);
  if (answer.tag === "Err") return answer;
  // An upstream `101` is kept as it is: the router answers it `502`.
  const response = forwardedResponse(answer.value);
  if (response.status === 101) return answer;
  const reverse = reverseMapping(place, path);
  const answered = upstreamAnswer(response, config, url, reverse, path);
  const sentCredential = headers.has("authorization") || headers.has("cookie");
  const passed = forwarded(answered.response);
  Object.defineProperty(passed, FORWARDED_POLICY, {
    value: { cookies: answered.cookies, credentialed: sentCredential || answered.cookies } satisfies ForwardedPolicy,
    enumerable: false,
  });
  return { tag: "Ok", value: passed };
}

/** D16: the reversal of a route's mapping: for a path on the upstream, the path on the proxy, or
 *  `null` when the path is outside the upstream base. `B` is the path `forward` sent (`P`) less the
 *  raw rest the route bound (`R`), its trailing `/` removed; a path is inside it on a segment
 *  boundary (`B` itself, or `B` + `/`…), and an empty `B` holds every path. The proxy path is the
 *  mount `M` + the path less `B`. `null` overall when `P` doesn't end with `R`. */
function reverseMapping(place: PassThroughPlace | undefined, sent: string): ((path: string) => string | null) | null {
  if (place === undefined || !sent.endsWith(place.rest)) return null;
  const base = sent.slice(0, sent.length - place.rest.length).replace(/\/+$/, "");
  return (path) => {
    if (base !== "" && path !== base && !path.startsWith(`${base}/`)) return null;
    return place.mount + path.slice(base.length);
  };
}

/** Whether `path` starts with exactly one `/`: never `//` or `/\`, which a browser reads as another host. */
function onTheProxy(path: string): boolean {
  return path.startsWith("/") && !path.startsWith("//") && !path.startsWith("/\\");
}

/** D16: a `Location` into the upstream's origin, rewritten onto the proxy by `reverse`; the
 *  resolved absolute URL when the mapping can't be reversed or the rewrite wouldn't stay on the
 *  proxy; any other `Location` unchanged. `sent` is the URL the redirect answered. */
export function rewrittenLocation(location: string, sent: string, origin: string, reverse: ((path: string) => string | null) | null): string {
  let resolved: URL;
  try {
    resolved = new URL(location, sent);
  } catch {
    return location;
  }
  if (resolved.origin !== new URL(origin).origin) return location;
  const mapped = reverse?.(resolved.pathname) ?? null;
  if (mapped === null) return resolved.href;
  const out = `${mapped}${resolved.search}${resolved.hash}`;
  return onTheProxy(out) ? out : resolved.href;
}

/** D14, D16: an upstream `Set-Cookie`, re-scoped onto the proxy, or `null` when it is dropped.
 *  `Domain` is removed, so it is host-only on the proxy; its `Path` (RFC 6265's default path of
 *  `sent` when it has none) is mapped by `reverse`. A path outside the base, or a mapping that
 *  can't be reversed, drops it; so does a `__Host-` cookie whose mapped path is not `/`. */
export function rescopedCookie(cookie: string, sent: string, reverse: ((path: string) => string | null) | null): string | null {
  const [pair = "", ...attributes] = cookie.split(";");
  const name = pair.split("=")[0]!.trim();
  let path: string | undefined;
  const kept: string[] = [];
  for (const attribute of attributes) {
    const key = attribute.split("=")[0]!.trim().toLowerCase();
    if (key === "domain") continue;
    if (key === "path") {
      path = attribute.slice(attribute.indexOf("=") + 1).trim();
      continue;
    }
    if (attribute.trim() !== "") kept.push(attribute.trim());
  }
  const upstreamPath = path !== undefined && path.startsWith("/") ? path : defaultCookiePath(sent);
  const mapped = reverse?.(upstreamPath) ?? null;
  if (mapped === null) return null;
  const scoped = mapped === "" ? "/" : mapped;
  if (!onTheProxy(scoped)) return null;
  if (cookiePrefix(name) === "__host-" && scoped !== "/") return null;
  return [pair.trim(), ...kept, `Path=${scoped}`].join("; ");
}

/** The `__Host-` or `__Secure-` prefix of a cookie name, lower-cased, or `""`. Browsers match
 *  these prefixes case-insensitively (RFC 6265bis §4.1.3), so `__HOST-s` is a `__Host-` cookie. */
function cookiePrefix(name: string): string {
  const lower = name.toLowerCase();
  if (lower.startsWith("__host-")) return "__host-";
  if (lower.startsWith("__secure-")) return "__secure-";
  return "";
}

/** #4669: whether an upstream `Set-Cookie` could replace one of the proxy's own cookies, `own`.
 *  Names are compared exactly once a `__Host-` or `__Secure-` prefix (in any case) is set aside, so
 *  `__Host-session` and `session` collide with `session`. A browser keeps those apart, so this
 *  over-approximates on purpose: it errs towards dropping, and covers a server that reads either
 *  name. A nameless cookie (`=sid=evil`, or no `=` at all) always collides: RFC 6265bis §5.6
 *  stores it with an empty name and sends it back as its bare value, so the server reads it as
 *  whatever name that value starts with, one of `own` included. */
export function collidesWithOwnCookie(cookie: string, own: readonly string[]): boolean {
  const bare = (name: string) => name.slice(cookiePrefix(name).length);
  const pair = cookie.split(";")[0]!;
  const at = pair.indexOf("=");
  const raw = at < 0 ? "" : pair.slice(0, at).trim();
  if (raw === "") return true;
  const name = bare(raw);
  return own.some((o) => bare(o) === name);
}

/** RFC 6265 §5.1.4: the default path of a cookie set in answer to `path`. */
function defaultCookiePath(path: string): string {
  const at = path.lastIndexOf("/");
  return at <= 0 ? "/" : path.slice(0, at);
}

/** D9, D14, D16: what `forward` returns of the upstream's answer: the headers it never passes on
 *  removed, a `Location` into the upstream rewritten onto the proxy, and, under
 *  `@responseCookies(true)`, each `Set-Cookie` re-scoped or dropped (a dropped one is logged, with
 *  no value). `cookies` says whether any `Set-Cookie` survives. */
function upstreamAnswer(
  response: Response,
  config: UpstreamConfig,
  sentUrl: string,
  reverse: ((path: string) => string | null) | null,
  sent: string,
): { readonly response: Response; readonly cookies: boolean } {
  const given = config.responseCookies === true ? response.headers.getSetCookie() : [];
  const answer = withoutUpstreamOnlyHeaders(response);
  const location = answer.headers.get("location");
  if (location !== null) answer.headers.set("location", rewrittenLocation(location, sentUrl, config.origin, reverse));
  let kept = 0;
  for (const cookie of given) {
    if (collidesWithOwnCookie(cookie, config.ownCookies ?? [])) {
      console.warn("bynk: an upstream Set-Cookie was dropped: its name is one of the proxy's own cookies");
      continue;
    }
    const scoped = rescopedCookie(cookie, sent, reverse);
    if (scoped === null) {
      console.warn("bynk: an upstream Set-Cookie was dropped: its path is outside what the proxy exposes");
      continue;
    }
    answer.headers.append("set-cookie", scoped);
    kept++;
  }
  return { response: answer, cookies: kept > 0 };
}

/** D20: what a suite sees of an exchange, `bynk.UpstreamRequest`: the method, the URL, the headers
 *  sent (lower-case names) and whether a body went with it. */
export interface UpstreamSent {
  readonly method: string;
  readonly url: string;
  readonly headers: Map<string, string>;
  readonly hasBody: boolean;
}

function upstreamSent(url: string, init: RequestInit): UpstreamSent {
  const headers = new Map<string, string>();
  new Headers(init.headers).forEach((value, name) => headers.set(name, value));
  return { method: init.method ?? "GET", url, headers, hasBody: init.body !== undefined && init.body !== null };
}

/** D20: the `request` a suite case's address of an `ANY` route hands its handler: the method
 *  sent, and the headers (`RequestHeaders.of([…])`, an `Authorization` among them), query
 *  (`RequestQuery.of([…])`) and streamed body the case gives. The route's default cap bounds the
 *  body, as the router's does. */
export function testInboundRequest<T extends InboundRequestView = InboundRequestView>(
  method: string,
  headers?: RequestHeaders,
  query?: RequestQuery,
  body?: AsyncIterable<Uint8Array>,
  pattern?: string,
  params?: Readonly<Record<string, string>>,
): T {
  const init: RequestInit & { duplex?: "half" } = {
    method,
    headers: headers === undefined ? undefined : requestHeaderPairs(headers),
  };
  if (body !== undefined) {
    init.body = byteStreamBody(body);
    init.duplex = "half";
  }
  // D16: the path a request for `pattern` with `params` carries: a path parameter as its
  // percent-encoded value, a rest as the raw rest it is.
  const path = pattern === undefined ? "/" : testRequestPath(pattern, params ?? {});
  const search = query === undefined ? "" : requestQuerySearch(query);
  const request = new Request(`https://test.invalid${path}${search}`, init);
  const place = pattern === undefined ? undefined : passThroughPlace(pattern, path);
  return inboundRequest<T>(request, requestHeaders(request), 1048576, place);
}

function testRequestPath(pattern: string, params: Readonly<Record<string, string>>): string {
  let out = "";
  for (const segment of pattern.split("/").filter(Boolean)) {
    if (isRestSegment(segment)) out += params[segment.slice(1)] ?? "";
    else if (segment.startsWith(":")) out += `/${encodeURIComponent(params[segment.slice(1)] ?? "")}`;
    else out += `/${segment}`;
  }
  return out === "" ? "/" : out;
}

/** D20: the unit tier's `Upstream` instance. `forward` is the shipped policy (`upstreamExchange`),
 *  and only the exchange is the suite's: `exchange` faults until a case stubs it. A stub overlay
 *  calls `forward` with itself as `this` (`__bynkThroughOverlay`), so the stubbed or recorded
 *  `exchange` is the one reached. */
export function upstreamDouble(config: UpstreamConfig, name: string): {
  forward(view: InboundRequestView, path: string): Promise<Result<ForwardedView, UpstreamFailure>>;
  exchange(sent: UpstreamSent): Promise<Result<ForwardedView, UpstreamFailure>>;
} {
  const forward = function (
    this: { exchange(sent: UpstreamSent): Promise<Result<ForwardedView, UpstreamFailure>> },
    view: InboundRequestView,
    path: string,
  ): Promise<Result<ForwardedView, UpstreamFailure>> {
    return upstreamExchange(config, view, path, (url, init) => this.exchange(upstreamSent(url, init)));
  };
  Object.defineProperty(forward, "__bynkThroughOverlay", { value: true });
  return {
    forward,
    async exchange(): Promise<Result<ForwardedView, UpstreamFailure>> {
      throw new Error(`bynk: \`${name}.exchange\` is not stubbed, and a test never reaches an upstream — add \`stub ${name}.exchange(_) returns …\``);
    },
  };
}

// #1653: the `__` aliases emitted code imports.
export { allowUnion as __allowUnion, applyCache as __applyCache, applyChallenge as __applyChallenge, applyCors as __applyCors, applyEdgeCache as __applyEdgeCache, applySecurityHeaders as __applySecurityHeaders, logAnswered as __logAnswered, corsPreflightResponse as __corsPreflightResponse, edgeCacheGuard as __edgeCacheGuard, headResponse as __headResponse, inboundRequest as __inboundRequest, forwarded as __forwarded, forwardedOf as __forwardedOf, applyPassThroughSecurity as __applyPassThroughSecurity, passThroughOwns as __passThroughOwns, passThroughPlace as __passThroughPlace, passThroughRefuses as __passThroughRefuses, passThroughResponse as __passThroughResponse, passThroughYields as __passThroughYields, upstreamForward as __upstreamForward, upstreamDouble as __upstreamDouble, testInboundRequest as __testInboundRequest, headerPairs as __headerPairs, headersObject as __headersObject, withPlainJson as __withPlainJson, withResponseHeader as __withResponseHeader, withRetryAfter as __withRetryAfter, withHeartbeat as __withHeartbeat, withLocation as __withLocation, withDownload as __withDownload, withETag as __withETag, withLastModified as __withLastModified, resultHeaders as __resultHeaders, httpResultToResponse as __httpResultToResponse, untilBodyTooLarge as __untilBodyTooLarge, matchPath as __matchPath, isSafeMethod as __isSafeMethod, jsonMediaTypeMatches as __jsonMediaTypeMatches, mediaTypeMatches as __mediaTypeMatches, multipartForm as __multipartForm, multipartMediaTypeMatches as __multipartMediaTypeMatches, multipartObject as __multipartObject, requestHeaders as __requestHeaders, formMediaTypeMatches as __formMediaTypeMatches, formDecode as __formDecode, formObject as __formObject, formString as __formString, cfObject as __cfObject, cookieObject as __cookieObject, cookieValue as __cookieValue, csrfAllowed as __csrfAllowed, sessionCookieOf as __sessionCookieOf, cookieString as __cookieString, queryObject as __queryObject, queryString as __queryString, requestCookies as __requestCookies, requestCookiesHeader as __requestCookiesHeader, requestQuery as __requestQuery, requestQuerySearch as __requestQuerySearch, renderRejection as __renderRejection, requestBodyStream as __requestBodyStream, requestHeaderPairs as __requestHeaderPairs, noStore as __noStore, privateByDefault as __privateByDefault, problemRejection as __problemRejection, rateLimitAllows as __rateLimitAllows, rateLimitAllowsKey as __rateLimitAllowsKey, rateLimitedResponse as __rateLimitedResponse, pathLeaf as __pathLeaf, notModifiedIfMatch as __notModifiedIfMatch, responseToHttpOutcome as __responseToHttpOutcome, responseToHttpResult as __responseToHttpResult, responseToUnauthOutcome as __responseToUnauthOutcome, varyAcceptLanguage as __varyAcceptLanguage };
export type { CorsPolicy as __CorsPolicy, SecurityPolicy as __SecurityPolicy, ForwardedView as __ForwardedView, InboundRequestView as __InboundRequestView };
