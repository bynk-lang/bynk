import { test } from "node:test";
import { rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import assert from "node:assert/strict";
import {
  logAnswered,
  allowUnion,
  RESERVED_RESPONSE_HEADERS,
  decodePath,
  matchPath,
  cfObject,
  httpResultToResponse,
  ifRangeGuard,
  withETag,
  withHeartbeat,
  withLastModified,
  headResponse,
  claimStream,
  BodyTooLarge,
  isBodyTooLarge,
  requestBodyStream,
  untilBodyTooLarge,
  applyCors,
  applyChallenge,
  headersObject,
  headerPairs,
  splitHeaderList,
  corsPreflightResponse,
  applySecurityHeaders,
  weakETag,
  applyCache,
  applyEdgeCache,
  edgeCacheGuard,
  noStore,
  privateByDefault,
  notModifiedIfMatch,
  varyAcceptLanguage,
  RAW_WEAK_ETAG_MAX_BYTES,
  responseToHttpOutcome,
  responseToUnauthOutcome,
  jsonMediaTypeMatches,
  mediaTypeMatches,
  requestHeaders,
  requestCookies,
  requestCookiesHeader,
  requestHeaderPairs,
  requestQuery,
  requestQuerySearch,
  formDecode,
  formMediaTypeMatches,
  formObject,
  formString,
  multipartMediaTypeMatches,
  multipartForm,
  multipartObject,
  cookieObject,
  cookieValue,
  cookiePairs,
  cookieString,
  parseSetCookie,
  serialiseCookie,
  type CookieValue,
  queryObject,
  queryString,
  problemRejection,
  rateLimitAllows,
  rateLimitAllowsKey,
  rateLimitedResponse,
  renderRejection,
  responseToHttpResult,
  type CorsPolicy,
  type SecurityPolicy,
} from "../src/http.ts";
import { HttpResult } from "../src/httpresult.ts";
import type { JsonValue } from "../src/boundary.ts";

const listPolicy: CorsPolicy = {
  origins: ["https://app.example.com", "https://admin.example.com"],
  allowMethods: ["GET", "POST", "OPTIONS"],
  allowHeaders: ["content-type", "authorization"],
  exposeHeaders: ["WWW-Authenticate", "Retry-After", "Location", "ETag"],
  credentials: true,
  maxAgeSecs: 3600,
};

const wildcardPolicy: CorsPolicy = {
  origins: ["*"],
  allowMethods: ["GET", "OPTIONS"],
  allowHeaders: ["content-type"],
  exposeHeaders: ["*"],
  credentials: false,
  maxAgeSecs: null,
};

test("matchPath: captures and decodes params", () => {
  assert.deepEqual(matchPath("/orders/:id", "/orders/abc%20123"), { params: { id: "abc 123" } });
  assert.deepEqual(matchPath("/a/:x/b/:y", "/a/1/b/2"), { params: { x: "1", y: "2" } });
});

test("matchPath: returns null on literal or length mismatch", () => {
  assert.equal(matchPath("/orders/:id", "/customers/1"), null);
  assert.equal(matchPath("/orders/:id", "/orders/1/extra"), null);
});

test("matchPath: empty segments are insignificant, and literals compare percent-decoded (#3909)", () => {
  assert.deepEqual(matchPath("/items", "/items/"), { params: {} });
  assert.deepEqual(matchPath("/items", "//items"), { params: {} });
  assert.deepEqual(matchPath("/a/:x", "/a//b/"), { params: { x: "b" } });
  assert.deepEqual(matchPath("/caf\u00e9", "/caf%C3%A9"), { params: {} });
  assert.equal(matchPath("/items", "/item"), null);
  // An undecodable segment equals no literal.
  assert.equal(matchPath("/a/b", "/a/%E0%A4%A"), null);
});

test("allowUnion: the union is alphabetical and adds only the routes the path matches (#3909)", () => {
  const extras: [string, string][] = [["/a/:x/c", "GET, HEAD, OPTIONS, PUT"]];
  assert.equal(allowUnion("GET, HEAD, OPTIONS", "/a/b/c", extras), "GET, HEAD, OPTIONS, PUT");
  assert.equal(allowUnion("DELETE, OPTIONS", "/a/b/d", extras), "DELETE, OPTIONS");
});

test("matchPath: malformed percent-encoding is reported, not thrown (#3908)", () => {
  const m = matchPath("/orders/:id", "/orders/%E0%A4%A");
  assert.ok(m !== null && typeof m.malformed === "string");
  assert.ok(!m.malformed.includes("%E0"), "names the position, never the content");
  // Non-null, so the router's method-aware fall-through still answers `405` to a wrong method.
  assert.equal(matchPath("/orders/:id", "/customers/%E0%A4%A"), null);
  assert.equal(matchPath("/a/:x/c", "/a/%E0%A4%A/d"), null);
  assert.deepEqual(matchPath("/orders/:id", "/orders/a%20b"), { params: { id: "a b" } });
  assert.deepEqual(decodePath("//a%20b/"), ["a b"]);
  assert.equal(decodePath("/a/%E0%A4%A"), null);
});

// #3752 (D3): every row of the track's §5.2, for `/blog/*path`.
test("matchPath: a rest binds the raw rest of the path (#3752)", () => {
  const rest = (path: string) => matchPath("/blog/*path", path)?.params.path;
  assert.equal(rest("/blog"), "");
  assert.equal(rest("/blog/"), "/");
  assert.equal(rest("/blog/posts/money/"), "/posts/money/");
  assert.equal(rest("/blog/posts/money"), "/posts/money");
  assert.equal(rest("/blog//x"), "//x");
  assert.equal(rest("/blog/caf%C3%A9"), "/caf%C3%A9");
  assert.equal(rest("/blog/a%2Fb"), "/a%2Fb");
  // Empty segments before the rest are insignificant, as for every route.
  assert.equal(rest("//blog/posts/x"), "/posts/x");
  // The prefix is matched decoded; another path doesn't match.
  assert.equal(matchPath("/blog/*path", "/blogs/x"), null);
  assert.equal(matchPath("/café/*p", "/caf%C3%A9/x")?.params.p, "/x");
});

test("matchPath: a root rest, and parameters before a rest (#3752)", () => {
  assert.deepEqual(matchPath("/*path", "/"), { params: { path: "/" } });
  assert.deepEqual(matchPath("/*path", "/a/b"), { params: { path: "/a/b" } });
  assert.deepEqual(matchPath("/t/:tenant/*key", "/t/a%20b/x/y.png"), {
    params: { tenant: "a b", key: "/x/y.png" },
  });
  assert.equal(matchPath("/t/:tenant/*key", "/t"), null);
  // `/_bynk/` is never a rest's.
  assert.equal(matchPath("/*path", "/_bynk/inspect"), null);
  assert.equal(matchPath("/*path", "//_bynk"), null);
  assert.equal(matchPath("/:x/*rest", "/_bynk/call/x"), null);
  assert.deepEqual(matchPath("/*path", "/_bynkish"), { params: { path: "/_bynkish" } });
});

test("matchPath: a rest is never decoded, but a dot segment in it is malformed (#3752, D4)", () => {
  // A malformed escape inside the rest is the handler's to judge.
  assert.deepEqual(matchPath("/files/*key", "/files/%E0%A4%A"), { params: { key: "/%E0%A4%A" } });
  // One before it is the usual `400 MalformedPath`.
  const before = matchPath("/f/:d/*key", "/f/%E0%A4%A/x");
  assert.ok(before !== null && typeof before.malformed === "string");
  for (const dots of ["/files/..", "/files/a/./b", "/files/%2e%2E/x", "/files/.%2e", "/files/%2e"]) {
    const m = matchPath("/files/*key", dots);
    assert.ok(m !== null && typeof m.malformed === "string", dots);
  }
  // Dots inside a segment are an ordinary name.
  assert.deepEqual(matchPath("/files/*key", "/files/a..b/.env"), { params: { key: "/a..b/.env" } });
});

const id = (v: number): JsonValue => v;

test("httpResultToResponse: 412 and 428 render as problem details with their reason phrase", async () => {
  for (const [variant, status, title] of [
    [HttpResult.PreconditionFailed("stale"), 412, "Precondition Failed"],
    [HttpResult.PreconditionRequired("send If-Match"), 428, "Precondition Required"],
  ] as const) {
    const r = httpResultToResponse(variant, id, { problem: true });
    assert.equal(r.status, status);
    assert.equal(r.headers.get("content-type"), "application/problem+json");
    const body = (await r.json()) as { title: string; status: number; detail: string };
    assert.equal(body.title, title);
    assert.equal(body.status, status);
    assert.ok(body.detail.length > 0);
  }
});

// #3918: a structured event is framed per the HTML event-stream format, and a value the wire
// cannot carry faults the body at that element instead of going out as a different event.
const noOpt = { tag: "None" } as const;
const someOpt = <T>(value: T) => ({ tag: "Some", value }) as const;
const sse = (e: { data: string; event?: ReturnType<typeof someOpt<string>>; id?: ReturnType<typeof someOpt<string>>; retry?: ReturnType<typeof someOpt<number>> }) =>
  ({ data: e.data, event: e.event ?? noOpt, id: e.id ?? noOpt, retry: e.retry ?? noOpt });
async function* events(...items: ReturnType<typeof sse>[]): AsyncGenerator<ReturnType<typeof sse>> {
  yield* items;
}
const framed = (...items: ReturnType<typeof sse>[]) => httpResultToResponse(HttpResult.Streaming(events(...items)), id).text();

test("SseEvent framing: event, id and retry precede data; a bare string is unchanged", async () => {
  assert.equal(
    await framed(sse({ data: "hi", event: someOpt("greeting"), id: someOpt("7"), retry: someOpt(1500) })),
    "event: greeting\nid: 7\nretry: 1500\ndata: hi\n\n",
  );
  assert.equal(await framed(sse({ data: "hi", retry: someOpt(0) })), "retry: 0\ndata: hi\n\n");
  assert.equal(await framed(sse({ data: "" })), "data: \n\n");
});

test("SseEvent framing: data splits on CRLF, LF and a lone CR", async () => {
  assert.equal(await framed(sse({ data: "a\r\nb\nc\rd" })), "data: a\ndata: b\ndata: c\ndata: d\n\n");
});

test("SseEvent framing: a value the wire cannot carry errors the body at that event", async () => {
  const bad: [string, ReturnType<typeof sse>][] = [
    ["event with LF", sse({ data: "x", event: someOpt("a\nb") })],
    ["event with CR", sse({ data: "x", event: someOpt("a\rb") })],
    ["id with LF", sse({ data: "x", id: someOpt("a\nb") })],
    ["id with CR", sse({ data: "x", id: someOpt("a\rb") })],
    ["id with NUL", sse({ data: "x", id: someOpt("a\0b") })],
    ["fractional retry", sse({ data: "x", retry: someOpt(1.5) })],
    ["negative retry", sse({ data: "x", retry: someOpt(-1) })],
    ["retry beyond a safe integer", sse({ data: "x", retry: someOpt(1e21) })],
  ];
  for (const [what, event] of bad) {
    // An earlier good event is delivered; the bad one errors the body rather than being rewritten.
    const response = httpResultToResponse(HttpResult.Streaming(events(sse({ data: "ok" }), event)), id);
    await assert.rejects(response.text(), /bynk: an SSE/, what);
  }
});

test("Streaming.heartbeat: an idle stream gets a comment line, a busy one none, and no event is lost", async () => {
  async function* slow(): AsyncGenerator<string> {
    await new Promise((r) => setTimeout(r, 1300));
    yield "late";
  }
  const beat = httpResultToResponse(withHeartbeat(HttpResult.Streaming(slow()), 1000), id);
  const text = await beat.text();
  assert.ok(text.startsWith(":\n\n"), "a heartbeat is written while the source is idle");
  assert.ok(text.endsWith("data: late\n\n"), "the awaited event still arrives, once");
  assert.equal(text.split("data: late").length, 2);

  async function* quick(): AsyncGenerator<string> {
    yield "a";
    yield "b";
  }
  const busy = httpResultToResponse(withHeartbeat(HttpResult.Streaming(quick()), 5000), id);
  assert.equal(await busy.text(), "data: a\n\ndata: b\n\n");

  async function* fails(): AsyncGenerator<string> {
    await new Promise((r) => setTimeout(r, 1200));
    throw new Error("boom");
  }
  const broken = httpResultToResponse(withHeartbeat(HttpResult.Streaming(fails()), 1000), id);
  await assert.rejects(broken.text(), /boom/);

  assert.throws(() => withHeartbeat(HttpResult.Streaming(quick()), 0), /at least one second/);
  assert.throws(() => withHeartbeat(HttpResult.Streaming(quick()), 999), /at least one second/);
});

test("httpResultToResponse: status codes map per variant", async () => {
  // 2xx success.
  assert.equal(httpResultToResponse(HttpResult.Ok(1), id).status, 200);
  assert.equal(httpResultToResponse(HttpResult.Created(1), id).status, 201);
  assert.equal(httpResultToResponse(HttpResult.RawCreated(new Uint8Array(0), "text/plain"), id).status, 201);
  assert.equal(httpResultToResponse(HttpResult.Accepted(1), id).status, 202);
  assert.equal(httpResultToResponse(HttpResult.NoContent, id).status, 204);
  // 3xx redirection.
  assert.equal(httpResultToResponse(HttpResult.MovedPermanently("/x"), id).status, 301);
  assert.equal(httpResultToResponse(HttpResult.Found("/x"), id).status, 302);
  assert.equal(httpResultToResponse(HttpResult.SeeOther("/x"), id).status, 303);
  assert.equal(httpResultToResponse(HttpResult.TemporaryRedirect("/x"), id).status, 307);
  assert.equal(httpResultToResponse(HttpResult.PermanentRedirect("/x"), id).status, 308);
  // 4xx client error.
  assert.equal(httpResultToResponse(HttpResult.BadRequest("b"), id).status, 400);
  assert.equal(httpResultToResponse(HttpResult.Unauthorized, id).status, 401);
  assert.equal(httpResultToResponse(HttpResult.Forbidden, id).status, 403);
  assert.equal(httpResultToResponse(HttpResult.NotFound, id).status, 404);
  assert.equal(httpResultToResponse(HttpResult.MethodNotAllowed, id).status, 405);
  assert.equal(httpResultToResponse(HttpResult.NotAcceptable, id).status, 406);
  assert.equal(httpResultToResponse(HttpResult.RequestTimeout, id).status, 408);
  assert.equal(httpResultToResponse(HttpResult.Conflict("c"), id).status, 409);
  assert.equal(httpResultToResponse(HttpResult.Gone, id).status, 410);
  assert.equal(httpResultToResponse(HttpResult.LengthRequired, id).status, 411);
  assert.equal(httpResultToResponse(HttpResult.PreconditionFailed("p"), id).status, 412);
  assert.equal(httpResultToResponse(HttpResult.PreconditionRequired("p"), id).status, 428);
  assert.equal(httpResultToResponse(HttpResult.PayloadTooLarge("p"), id).status, 413);
  assert.equal(httpResultToResponse(HttpResult.UnsupportedMediaType("m"), id).status, 415);
  assert.equal(httpResultToResponse(HttpResult.UnprocessableEntity("u"), id).status, 422);
  assert.equal(httpResultToResponse(HttpResult.TooManyRequests("t"), id).status, 429);
  assert.equal(httpResultToResponse(HttpResult.UnavailableForLegalReasons("l"), id).status, 451);
  // 5xx server error.
  assert.equal(httpResultToResponse(HttpResult.ServerError("s"), id).status, 500);
  assert.equal(httpResultToResponse(HttpResult.NotImplemented("n"), id).status, 501);
  assert.equal(httpResultToResponse(HttpResult.BadGateway("g"), id).status, 502);
  assert.equal(httpResultToResponse(HttpResult.ServiceUnavailable("s"), id).status, 503);
  assert.equal(httpResultToResponse(HttpResult.GatewayTimeout("g"), id).status, 504);
});

test("httpResultToResponse: Streaming frames a Stream as SSE", async () => {
  async function* events() {
    yield "tick-1";
    yield "multi\nline";
  }
  const res = httpResultToResponse(HttpResult.Streaming(events()), id);
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("content-type"), "text/event-stream");
  assert.equal(res.headers.get("cache-control"), "no-cache");
  // Each element is one SSE event; a multi-line element becomes multiple
  // `data:` lines, each event terminated by a blank line.
  assert.equal(await res.text(), "data: tick-1\n\ndata: multi\ndata: line\n\n");
});

// K-streams (#2623): a streamed raw body.
test("httpResultToResponse: RawStreamed writes its chunks in order, with no ETag", async () => {
  const enc = new TextEncoder();
  async function* chunks() {
    yield enc.encode("hello, ");
    yield new Uint8Array(0);
    yield enc.encode("world");
  }
  const res = httpResultToResponse(HttpResult.RawStreamed(chunks(), "text/plain"), id, {
    weakEtag: true,
  });
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("content-type"), "text/plain");
  assert.equal(res.headers.get("etag"), null);
  assert.equal(await res.text(), "hello, world");
});

// #4389: a partial answer.
function partialBody(): AsyncIterable<Uint8Array> {
  return (async function* () {
    yield new TextEncoder().encode("lo, wo");
  })();
}
const someRange = (value: number) => ({ tag: "Some", value }) as const;
const noTotal = { tag: "None" } as const;

test("httpResultToResponse: PartialContent answers 206 with its Content-Range and no ETag", async () => {
  const res = httpResultToResponse(
    HttpResult.PartialContent(partialBody(), "text/plain", { start: 3, end: 8, total: someRange(12) }),
    id,
    { weakEtag: true },
  );
  assert.equal(res.status, 206);
  assert.equal(res.headers.get("content-type"), "text/plain");
  assert.equal(res.headers.get("content-range"), "bytes 3-8/12");
  assert.equal(res.headers.get("etag"), null);
  assert.equal(await res.text(), "lo, wo");
});

test("httpResultToResponse: an unknown total is written *", () => {
  const res = httpResultToResponse(
    HttpResult.PartialContent(partialBody(), "text/plain", { start: 0, end: 5, total: noTotal }),
    id,
  );
  assert.equal(res.headers.get("content-range"), "bytes 0-5/*");
});

test("httpResultToResponse: a range that is not one is a fault, never a malformed Content-Range", () => {
  for (const [start, end, total] of [
    [5, 4, someRange(12)], // start past end
    [0, 12, someRange(12)], // end at the total
    [0, 20, someRange(12)], // end past the total
    [-1, 4, noTotal], // negative
    [0, 4.5, noTotal], // not an integer
    [0, 4, someRange(-3)], // negative total
  ] as const) {
    assert.throws(
      () => httpResultToResponse(HttpResult.PartialContent(partialBody(), "text/plain", { start, end, total }), id),
      /is not a byte range/,
      `${start}-${end}`,
    );
  }
});

test("httpResultToResponse: a PartialContent body that does not match its range aborts the response", async () => {
  const enc = new TextEncoder();
  const body = (...parts: string[]) =>
    (async function* () {
      for (const p of parts) yield enc.encode(p);
    })();
  const range = { start: 0, end: 4, total: someRange(10) };
  const ok = httpResultToResponse(HttpResult.PartialContent(body("he", "llo"), "text/plain", range), id);
  assert.equal(await ok.text(), "hello");
  const short = httpResultToResponse(HttpResult.PartialContent(body("hel"), "text/plain", range), id);
  await assert.rejects(short.arrayBuffer(), /is 3 bytes, but its range covers 5/);
  const long = httpResultToResponse(HttpResult.PartialContent(body("hello", "!"), "text/plain", range), id);
  await assert.rejects(long.arrayBuffer(), /longer than its range/);
});

test("httpResultToResponse: a PartialContent or NotModified returned from a non-GET route is a fault", () => {
  for (const result of [
    HttpResult.NotModified,
    HttpResult.PartialContent(partialBody(), "text/plain", { start: 3, end: 8, total: noTotal }),
  ]) {
    assert.throws(() => httpResultToResponse(result, id, { notGet: "POST /orders" }), /is a GET answer, but POST \/orders returned it/);
  }
});

test("withHeader: Content-Range is a header the router owns", () => {
  assert.ok(RESERVED_RESPONSE_HEADERS.has("content-range"));
});

test("responseToHttpResult: a 206 with a missing or malformed Content-Range is a fault, not an invented range", async () => {
  for (const headers of [{} as Record<string, string>, { "content-range": "bytes 0-4" }, { "content-range": "items 0-4/9" }]) {
    await assert.rejects(
      responseToHttpResult(new Response("hello", { status: 206, headers }), () => ({ tag: "Ok", value: null }) as never),
      /Content-Range is missing or malformed/,
    );
  }
});

test("httpResultToResponse: NotModified answers a bodyless 304", async () => {
  const res = httpResultToResponse(HttpResult.NotModified, id);
  assert.equal(res.status, 304);
  assert.equal(await res.text(), "");
});

test("responseToHttpResult: a 206 reads back as PartialContent with its range, and a 304 as NotModified", async () => {
  const partial = await responseToHttpResult(
    new Response("lo, wo", {
      status: 206,
      headers: { "content-type": "text/plain", "content-range": "bytes 3-8/12" },
    }),
    () => ({ tag: "Ok", value: null }) as never,
  );
  assert.equal(partial.tag, "PartialContent");
  if (partial.tag === "PartialContent") {
    assert.deepEqual(partial.range, { start: 3, end: 8, total: someRange(12) });
    assert.equal(partial.contentType, "text/plain");
    let text = "";
    for await (const chunk of partial.body) text += new TextDecoder().decode(chunk);
    assert.equal(text, "lo, wo");
  }
  const star = await responseToHttpResult(
    new Response("x", { status: 206, headers: { "content-range": "bytes 0-0/*" } }),
    () => ({ tag: "Ok", value: null }) as never,
  );
  assert.equal(star.tag === "PartialContent" && star.range.total.tag, "None");
  const notModified = await responseToHttpResult(new Response(null, { status: 304 }), () => ({ tag: "Ok", value: null }) as never);
  assert.equal(notModified.tag, "NotModified");
});

test("httpResultToResponse: a RawStreamed source that throws errors the body", async () => {
  async function* chunks() {
    yield new Uint8Array([1]);
    throw new Error("upstream went away");
  }
  const res = httpResultToResponse(HttpResult.RawStreamed(chunks(), "application/octet-stream"), id);
  assert.equal(res.status, 200);
  await assert.rejects(res.arrayBuffer(), /upstream went away/);
});

test("httpResultToResponse: a stream handed to a response can't be read again", async () => {
  async function* chunks() {
    yield new Uint8Array([1]);
  }
  const stream = chunks();
  httpResultToResponse(HttpResult.RawStreamed(stream, "application/octet-stream"), id);
  assert.throws(
    () => httpResultToResponse(HttpResult.RawStreamed(stream, "application/octet-stream"), id),
    /a stream can be read only once/,
  );
  assert.throws(() => claimStream(stream), /a stream can be read only once/);
});

test("headResponse: cancels a RawStreamed body, returning its source unread", async () => {
  let pulled = false;
  let returned = false;
  const stream: AsyncIterable<Uint8Array> = {
    [Symbol.asyncIterator]() {
      return {
        async next() {
          pulled = true;
          return { value: new Uint8Array([1]), done: false };
        },
        async return() {
          returned = true;
          return { value: undefined, done: true };
        },
      };
    },
  };
  const res = headResponse(httpResultToResponse(HttpResult.RawStreamed(stream, "text/plain"), id));
  assert.equal(res.status, 200);
  assert.equal(res.body, null);
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(pulled, false);
  assert.equal(returned, true);
});

test("httpResultToResponse: redirects carry a Location header and no body", async () => {
  const res = httpResultToResponse(HttpResult.Found("https://bynk.dev/target"), id);
  assert.equal(res.status, 302);
  assert.equal(res.headers.get("location"), "https://bynk.dev/target");
  assert.equal(await res.text(), "");
});

test("httpResultToResponse: TooManyRequests carries an { error } body", async () => {
  const res = httpResultToResponse(HttpResult.TooManyRequests("slow down"), id);
  assert.equal(res.status, 429);
  assert.deepEqual(await res.json(), { error: "slow down" });
});

test("httpResultToResponse: Ok carries the serialised value; NoContent is empty", async () => {
  const ok = httpResultToResponse(HttpResult.Ok(42), id);
  assert.equal(await ok.json(), 42);
  const empty = httpResultToResponse(HttpResult.NoContent, id);
  assert.equal(await empty.text(), "");
});

test("httpResultToResponse: error variants carry an { error } body", async () => {
  const res = httpResultToResponse(HttpResult.BadRequest("bad input"), id);
  assert.deepEqual(await res.json(), { error: "bad input" });
});

test("headResponse: preserves status and headers, empties the body", async () => {
  const res = headResponse(httpResultToResponse(HttpResult.Ok(1), id));
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("content-type"), "application/json");
  assert.equal(await res.text(), "");
  assert.equal(res.body, null);
});

test("headResponse: does not drain a Streaming body", async () => {
  let completed = false;
  const stream = (async function* () {
    yield "first";
    yield "second";
    completed = true;
  })();
  const res = headResponse(httpResultToResponse(HttpResult.Streaming(stream), id));
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("content-type"), "text/event-stream");
  assert.equal(res.body, null);
  // Give any eagerly-scheduled stream work a turn: the discarded SSE
  // ReadableStream is never consumed by a reader, so the generator never runs
  // to completion (it is not drained).
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(completed, false);
});

test("applyCors: reflects a matched origin and sets Vary + credentials", () => {
  const res = applyCors(new Response("ok"), listPolicy, "https://app.example.com");
  assert.equal(res.headers.get("access-control-allow-origin"), "https://app.example.com");
  assert.equal(res.headers.get("vary"), "Origin");
  assert.equal(res.headers.get("access-control-allow-credentials"), "true");
});

test("applyCors: omits ACAO for a non-allowlisted origin (fail closed)", () => {
  const res = applyCors(new Response("ok"), listPolicy, "https://evil.example.com");
  assert.equal(res.headers.get("access-control-allow-origin"), null);
  assert.equal(res.headers.get("vary"), null);
});

test("applyCors: wildcard answers any origin with * and no Vary", () => {
  const res = applyCors(new Response("ok"), wildcardPolicy, "https://anything.example.com");
  assert.equal(res.headers.get("access-control-allow-origin"), "*");
  assert.equal(res.headers.get("vary"), null);
  assert.equal(res.headers.get("access-control-allow-credentials"), null);
});

test("corsPreflightResponse: 204 with methods/headers/max-age for a matched origin", () => {
  const res = corsPreflightResponse(listPolicy, "https://admin.example.com");
  assert.equal(res.status, 204);
  assert.equal(res.headers.get("access-control-allow-origin"), "https://admin.example.com");
  assert.equal(res.headers.get("access-control-allow-methods"), "GET, POST, OPTIONS");
  assert.equal(res.headers.get("access-control-allow-headers"), "content-type, authorization");
  assert.equal(res.headers.get("access-control-max-age"), "3600");
  assert.equal(res.headers.get("access-control-allow-credentials"), "true");
});

test("corsPreflightResponse: 204 without a grant for a non-allowlisted origin", () => {
  const res = corsPreflightResponse(listPolicy, "https://evil.example.com");
  assert.equal(res.status, 204);
  assert.equal(res.headers.get("access-control-allow-origin"), null);
  assert.equal(res.headers.get("access-control-allow-methods"), null);
});

// v0.141 (ADR 0164): security response headers — nosniff on by default, HSTS opt-in.

const htmlDefaults = { htmlCsp: "frame-ancestors 'none'", htmlReferrerPolicy: "strict-origin-when-cross-origin" };
const defaultSecurity: SecurityPolicy = { nosniff: true, hstsMaxAgeSecs: null, ...htmlDefaults };
const hstsSecurity: SecurityPolicy = { nosniff: true, hstsMaxAgeSecs: 15552000, ...htmlDefaults };
const optedOutSecurity: SecurityPolicy = { nosniff: false, hstsMaxAgeSecs: null, ...htmlDefaults };

test("applySecurityHeaders: default stamps nosniff, no HSTS", () => {
  const res = applySecurityHeaders(new Response("ok"), defaultSecurity);
  assert.equal(res.headers.get("x-content-type-options"), "nosniff");
  assert.equal(res.headers.get("strict-transport-security"), null);
});

test("applySecurityHeaders: HSTS opt-in stamps max-age alongside nosniff", () => {
  const res = applySecurityHeaders(new Response("ok"), hstsSecurity);
  assert.equal(res.headers.get("x-content-type-options"), "nosniff");
  assert.equal(res.headers.get("strict-transport-security"), "max-age=15552000");
});

test("applySecurityHeaders: nosniff:false opts out of every security header", () => {
  const res = applySecurityHeaders(new Response("ok"), optedOutSecurity);
  assert.equal(res.headers.get("x-content-type-options"), null);
  assert.equal(res.headers.get("strict-transport-security"), null);
});

// #3923: a text/html response gets framing and referrer protection; nothing else does.

test("applySecurityHeaders: a text/html response gets frame-ancestors and a referrer policy", () => {
  for (const type of ["text/html", "text/html; charset=utf-8", "TEXT/HTML ; charset=utf-8"]) {
    const res = applySecurityHeaders(new Response("<p>x</p>", { headers: { "content-type": type } }), defaultSecurity);
    assert.equal(res.headers.get("content-security-policy"), "frame-ancestors 'none'", type);
    assert.equal(res.headers.get("referrer-policy"), "strict-origin-when-cross-origin", type);
  }
});

test("applySecurityHeaders: JSON, text, and a missing content type are unchanged", () => {
  for (const type of ["application/json", "text/plain", "application/xhtml+xml", null]) {
    const init = type === null ? undefined : { headers: { "content-type": type } };
    const body = type === null ? null : "x";
    const res = applySecurityHeaders(new Response(body, init), defaultSecurity);
    assert.equal(res.headers.get("content-security-policy"), null, String(type));
    assert.equal(res.headers.get("referrer-policy"), null, String(type));
  }
});

test("applySecurityHeaders: nosniff:false does not turn the HTML headers off, and they overwrite the edge's", () => {
  const html = new Response("<p>x</p>", { headers: { "content-type": "text/html", "content-security-policy": "default-src *" } });
  const res = applySecurityHeaders(html, optedOutSecurity);
  assert.equal(res.headers.get("x-content-type-options"), null);
  assert.equal(res.headers.get("content-security-policy"), "frame-ancestors 'none'");
});

test("applySecurityHeaders: composes with applyCors (disjoint headers, order-independent)", () => {
  const res = applySecurityHeaders(
    applyCors(new Response("ok"), listPolicy, "https://app.example.com"),
    hstsSecurity,
  );
  // CORS headers survive the security stamp...
  assert.equal(res.headers.get("access-control-allow-origin"), "https://app.example.com");
  // ...and the security headers are present too.
  assert.equal(res.headers.get("x-content-type-options"), "nosniff");
  assert.equal(res.headers.get("strict-transport-security"), "max-age=15552000");
});

// v0.140 (ADR 0163): conditional caching — weak ETag, opt-in freshness, 304.

test("weakETag: stable, weak, and body-sensitive", () => {
  const a = weakETag('{"n":1}');
  assert.equal(a, weakETag('{"n":1}')); // deterministic
  assert.match(a, /^W\/"[0-9a-z]+"$/); // weak, quoted, compact
  assert.notEqual(a, weakETag('{"n":2}')); // changes with the body
});

test("httpResultToResponse: weakEtag opt-in stamps ETag only on Ok", async () => {
  const ok = httpResultToResponse(HttpResult.Ok(1), id, { weakEtag: true });
  assert.equal(ok.status, 200);
  assert.equal(ok.headers.get("etag"), weakETag("1"));
  assert.equal(await ok.text(), "1");

  // Created/Accepted are not eligible even with the flag; the body is unchanged.
  assert.equal(
    httpResultToResponse(HttpResult.Created(1), id, { weakEtag: true }).headers.get("etag"),
    null,
  );

  // Without the opt-in, an Ok is byte-identical to the pre-caching behaviour.
  assert.equal(httpResultToResponse(HttpResult.Ok(1), id).headers.get("etag"), null);
});

test("applyCache: sets Cache-Control from scope + maxAge, in place", () => {
  const res = applyCache(httpResultToResponse(HttpResult.Ok(1), id, { weakEtag: true }), 300, "private");
  assert.equal(res.headers.get("cache-control"), "private, max-age=300");
  assert.equal(
    applyCache(httpResultToResponse(HttpResult.Ok(1), id), 60, "public").headers.get("cache-control"),
    "public, max-age=60",
  );
});

test("notModifiedIfMatch: matching If-None-Match yields an empty 304 with ETag + Cache-Control", async () => {
  const built = applyCache(httpResultToResponse(HttpResult.Ok(1), id, { weakEtag: true }), 300, "private");
  const etag = built.headers.get("etag")!;
  const req = new Request("https://x/y", { headers: { "if-none-match": etag } });
  const res = notModifiedIfMatch(built, req);
  assert.equal(res.status, 304);
  assert.equal(res.headers.get("etag"), etag);
  assert.equal(res.headers.get("cache-control"), "private, max-age=300");
  assert.equal(await res.text(), ""); // empty body
});

test("notModifiedIfMatch: stale or absent If-None-Match passes the 200 through", async () => {
  const built = httpResultToResponse(HttpResult.Ok(1), id, { weakEtag: true });
  // Stale validator.
  const stale = notModifiedIfMatch(
    built,
    new Request("https://x/y", { headers: { "if-none-match": 'W/"deadbeef"' } }),
  );
  assert.equal(stale.status, 200);
  assert.equal(await stale.clone().text(), "1");
  // No If-None-Match at all.
  assert.equal(notModifiedIfMatch(built, new Request("https://x/y")).status, 200);
});

test("notModifiedIfMatch: handles a list and the wildcard, and never 304s a body with no ETag", () => {
  const built = httpResultToResponse(HttpResult.Ok(1), id, { weakEtag: true });
  const etag = built.headers.get("etag")!;
  // A comma-separated list containing the tag matches.
  const list = new Request("https://x/y", { headers: { "if-none-match": `W/"other", ${etag}` } });
  assert.equal(notModifiedIfMatch(built, list).status, 304);
  // `*` matches any current representation.
  const star = new Request("https://x/y", { headers: { "if-none-match": "*" } });
  assert.equal(notModifiedIfMatch(built, star).status, 304);
  // A response with no ETag (e.g. a Streaming GET, or a Raw body over 1 MiB) is never revalidated.
  const noEtag = httpResultToResponse(HttpResult.Ok(1), id);
  assert.equal(notModifiedIfMatch(noEtag, star).status, 200);
});

// Caching raw responses: a small `Raw` body gets the weak ETag on a GET, a large
// one none; `RawTagged` sends its own tag, validated; `immutable` is appended.

test("httpResultToResponse: a Raw GET body up to 1 MiB carries a weak ETag over its bytes", async () => {
  const bytes = new TextEncoder().encode("User-agent: *");
  const res = httpResultToResponse(HttpResult.Raw(bytes, "text/plain"), id, { weakEtag: true });
  const etag = res.headers.get("etag");
  assert.match(etag!, /^W\/"[0-9a-z]+"$/);
  assert.equal(res.headers.get("content-type"), "text/plain");
  assert.equal(await res.text(), "User-agent: *");
  // Stable over the same bytes, and body-sensitive.
  const again = httpResultToResponse(HttpResult.Raw(bytes, "text/plain"), id, { weakEtag: true });
  assert.equal(again.headers.get("etag"), etag);
  const other = new TextEncoder().encode("User-agent: x");
  assert.notEqual(
    httpResultToResponse(HttpResult.Raw(other, "text/plain"), id, { weakEtag: true }).headers.get("etag"),
    etag,
  );
  // Without the GET opt-in, no validator.
  assert.equal(httpResultToResponse(HttpResult.Raw(bytes, "text/plain"), id).headers.get("etag"), null);
  // And a matching If-None-Match revalidates it to 304.
  const req = new Request("https://x/y", { headers: { "if-none-match": etag! } });
  assert.equal(notModifiedIfMatch(res, req).status, 304);
});

test("httpResultToResponse: the Raw weak ETag stops at exactly 1 MiB", () => {
  assert.equal(RAW_WEAK_ETAG_MAX_BYTES, 1048576);
  const atLimit = new Uint8Array(RAW_WEAK_ETAG_MAX_BYTES);
  const over = new Uint8Array(RAW_WEAK_ETAG_MAX_BYTES + 1);
  const opts = { weakEtag: true };
  assert.notEqual(httpResultToResponse(HttpResult.Raw(atLimit, "application/octet-stream"), id, opts).headers.get("etag"), null);
  assert.equal(httpResultToResponse(HttpResult.Raw(over, "application/octet-stream"), id, opts).headers.get("etag"), null);
});

test("httpResultToResponse: RawTagged sends its own tag, unhashed, on any size", async () => {
  const big = new Uint8Array(RAW_WEAK_ETAG_MAX_BYTES + 1);
  const res = httpResultToResponse(HttpResult.RawTagged(big, "application/octet-stream", '"sha256-ab"'), id, {
    weakEtag: true,
  });
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("etag"), '"sha256-ab"');
  assert.equal((await res.arrayBuffer()).byteLength, big.byteLength);
  // Weak tags are accepted, and the tag is sent without the GET opt-in too.
  const weak = httpResultToResponse(HttpResult.RawTagged(big, "text/plain", 'W/"7"'), id);
  assert.equal(weak.headers.get("etag"), 'W/"7"');
  // A strong tag revalidates (weak comparison) to 304.
  const req = new Request("https://x/y", { headers: { "if-none-match": 'W/"sha256-ab"' } });
  assert.equal(notModifiedIfMatch(res, req).status, 304);
});

test("notModifiedIfMatch: a RawTagged tag containing a comma still revalidates", () => {
  const res = httpResultToResponse(HttpResult.RawTagged(new Uint8Array(1), "text/plain", '"sha256:a,b"'), id);
  const echoed = new Request("https://x/y", { headers: { "if-none-match": '"sha256:a,b"' } });
  assert.equal(notModifiedIfMatch(res, echoed).status, 304);
  // In a list, and weakly compared.
  const list = new Request("https://x/y", { headers: { "if-none-match": 'W/"other", W/"sha256:a,b"' } });
  assert.equal(notModifiedIfMatch(res, list).status, 304);
  // Its halves are not tags of their own.
  const halves = new Request("https://x/y", { headers: { "if-none-match": '"sha256:a", "b"' } });
  assert.equal(notModifiedIfMatch(res, halves).status, 200);
});

test("httpResultToResponse: a malformed RawTagged tag throws rather than send a bad header", () => {
  const body = new Uint8Array(1);
  for (const bad of ["v1", '"a"b"', '"sp ace"', 'w/"x"', '"x', "", '"ü"']) {
    assert.throws(
      () => httpResultToResponse(HttpResult.RawTagged(body, "text/plain", bad), id, { weakEtag: true }),
      /RawTagged: .* is not an entity tag/,
      `tag ${JSON.stringify(bad)} must be refused`,
    );
  }
  // The empty quoted tag is legal (RFC 9110 §8.8.3 `*etagc`).
  assert.equal(httpResultToResponse(HttpResult.RawTagged(body, "text/plain", '""'), id).headers.get("etag"), '""');
});

test("applyCache: immutable appends the RFC 8246 directive", () => {
  const res = applyCache(httpResultToResponse(HttpResult.Ok(1), id), 31536000, "public", true);
  assert.equal(res.headers.get("cache-control"), "public, max-age=31536000, immutable");
  assert.equal(
    applyCache(httpResultToResponse(HttpResult.Ok(1), id), 60, "public", false).headers.get("cache-control"),
    "public, max-age=60",
  );
});

// L7 (#2414, Decision C): an opted-in Worker keeps the route's freshness on a
// `2xx` alone; anything else it answers to a `GET`/`HEAD` says `no-store`.
test("applyEdgeCache: a 2xx keeps the route's Cache-Control, anything else is no-store", () => {
  const ok = applyEdgeCache(httpResultToResponse(HttpResult.Ok(1), id), 31536000, "public", true);
  assert.equal(ok.headers.get("cache-control"), "public, max-age=31536000, immutable");
  const created = applyEdgeCache(httpResultToResponse(HttpResult.Created(1), id), 60, "public");
  assert.equal(created.headers.get("cache-control"), "public, max-age=60");
  const missing = applyEdgeCache(new Response("no", { status: 404 }), 31536000, "public", true);
  assert.equal(missing.headers.get("cache-control"), "no-store");
  const failed = applyEdgeCache(new Response("x", { status: 500 }), 60, "public");
  assert.equal(failed.headers.get("cache-control"), "no-store");
});

test("varyAcceptLanguage: names the header once, keeping an existing Vary", () => {
  assert.equal(varyAcceptLanguage(new Response("x")).headers.get("vary"), "accept-language");
  const origin = new Response("x", { headers: { vary: "Origin" } });
  assert.equal(varyAcceptLanguage(origin).headers.get("vary"), "Origin, accept-language");
  const already = new Response("x", { headers: { vary: "Accept-Language" } });
  assert.equal(varyAcceptLanguage(already).headers.get("vary"), "Accept-Language");
});

test("noStore: marks a response no-store, in place", () => {
  const res = new Response("x");
  assert.equal(noStore(res), res);
  assert.equal(res.headers.get("cache-control"), "no-store");
});

test("edgeCacheGuard: fills only a GET/HEAD response with no Cache-Control", () => {
  const get = new Request("https://x/y");
  const head = new Request("https://x/y", { method: "HEAD" });
  const post = new Request("https://x/y", { method: "POST" });
  assert.equal(edgeCacheGuard(get, new Response("Not Found", { status: 404 })).headers.get("cache-control"), "no-store");
  assert.equal(edgeCacheGuard(head, new Response(null, { status: 405 })).headers.get("cache-control"), "no-store");
  const cached = applyCache(new Response("x"), 60, "public");
  assert.equal(edgeCacheGuard(get, cached).headers.get("cache-control"), "public, max-age=60");
  assert.equal(edgeCacheGuard(post, new Response("x")).headers.get("cache-control"), null);
  // A response whose headers can't change is copied.
  const frozen = Response.redirect("https://x/z", 302);
  const guarded = edgeCacheGuard(get, frozen);
  assert.equal(guarded.status, 302);
  assert.equal(guarded.headers.get("cache-control"), "no-store");
});

// #1934: every `Rejected` carries a `detail` string, the router's description
// of a refused body or path, and `""` for the seam's and router's refusals.
test("responseToHttpOutcome gives each rejection a detail", async () => {
  const deser = (json: JsonValue) => ({ tag: "Ok" as const, value: json });
  const rejected = (body: unknown) =>
    responseToHttpOutcome(new Response(JSON.stringify(body), { status: 400 }), deser);
  const detailOf = async (p: Promise<{ tag: string; value: unknown }>) => {
    const o = await p;
    assert.equal(o.tag, "Rejected");
    return (o.value as { detail: string }).detail;
  };
  assert.equal(await detailOf(rejected({ kind: "MalformedJson", details: "Unexpected token" })), "Unexpected token");
  assert.equal(
    await detailOf(rejected({ kind: "StructuralMismatch", path: "$.sku", expected: "string", actual: "number" })),
    "$.sku: expected string, got number",
  );
  assert.equal(
    await detailOf(rejected({ kind: "RefinementViolation", path: "$.sku", violation: { field: "sku", message: "must not be empty", value: "" } })),
    "$.sku: must not be empty",
  );
  const notAllowed = new Response(null, { status: 405, headers: { allow: "POST" } });
  assert.equal(await detailOf(responseToHttpOutcome(notAllowed, deser)), "");
  assert.equal(await detailOf(responseToUnauthOutcome(new Response(null, { status: 401 }), deser)), "");
});

test("responseToHttpOutcome classifies the router's 413 and 415 by their kind", async () => {
  const deser = (json: JsonValue) => ({ tag: "Ok" as const, value: json });
  const router413 = new Response(JSON.stringify({ kind: "PayloadTooLarge", details: "request body exceeds 8 bytes" }), { status: 413 });
  const o413 = await responseToHttpOutcome(router413, deser);
  assert.deepEqual(
    { tag: o413.tag, rejection: (o413.value as { tag: string }).tag, detail: (o413.value as { detail: string }).detail },
    { tag: "Rejected", rejection: "PayloadTooLarge", detail: "request body exceeds 8 bytes" },
  );
  const router415 = new Response(JSON.stringify({ kind: "UnsupportedMediaType", details: "expected Content-Type image/png" }), { status: 415 });
  const o415 = await responseToHttpOutcome(router415, deser);
  assert.equal(o415.tag, "Rejected");
  assert.equal((o415.value as { tag: string }).tag, "UnsupportedMediaType");
  // A handler's own `PayloadTooLarge` has no `kind`: it ran, so it is `Handled`.
  const handled = await responseToHttpOutcome(httpResultToResponse(HttpResult.PayloadTooLarge("too big"), (v) => v), deser);
  assert.equal(handled.tag, "Handled");
});

const reqOf = (ct: string | null) =>
  new Request("https://x.test/", { method: "POST", headers: ct === null ? {} : { "content-type": ct } });

test("mediaTypeMatches takes a list of types (#3912)", () => {
  const req = reqOf;
  const png = ["image/png", "image/jpeg"];
  assert.equal(mediaTypeMatches(req("image/png"), png), true);
  assert.equal(mediaTypeMatches(req("IMAGE/JPEG; q=1"), png), true);
  assert.equal(mediaTypeMatches(req("image/gif"), png), false);
  assert.equal(mediaTypeMatches(new Request("https://x/", { method: "POST", body: "x" }), png), false);
});

test("jsonMediaTypeMatches accepts json, +json and a missing type, refuses the rest (#3912)", () => {
  const req = reqOf;
  const none = new Request("https://x/", { method: "POST" });
  assert.equal(jsonMediaTypeMatches(none), true);
  assert.equal(jsonMediaTypeMatches(req("application/json")), true);
  assert.equal(jsonMediaTypeMatches(req("Application/JSON; charset=utf-8")), true);
  assert.equal(jsonMediaTypeMatches(req("application/problem+json")), true);
  assert.equal(jsonMediaTypeMatches(req("application/vnd.x+json")), true);
  assert.equal(jsonMediaTypeMatches(req("application/x-www-form-urlencoded")), false);
  assert.equal(jsonMediaTypeMatches(req("multipart/form-data; boundary=x")), false);
  assert.equal(jsonMediaTypeMatches(req("text/plain")), false);
});

test("mediaTypeMatches ignores parameters and case, and `*/*` takes anything", () => {
  const req = (contentType: string | null) =>
    new Request("https://x.test/", { method: "POST", headers: contentType === null ? {} : { "content-type": contentType } });
  assert.equal(mediaTypeMatches(req("image/png"), "image/png"), true);
  assert.equal(mediaTypeMatches(req("Image/PNG; charset=binary"), "image/png"), true);
  assert.equal(mediaTypeMatches(req("image/jpeg"), "image/png"), false);
  assert.equal(mediaTypeMatches(req("image/png+x"), "image/png"), false);
  assert.equal(mediaTypeMatches(req(null), "image/png"), false);
  assert.equal(mediaTypeMatches(req(null), "*/*"), true);
  assert.equal(mediaTypeMatches(req("text/plain"), "*/*"), true);
});

// #2341 (L4): a handler's headers view, from a request or from test lines.
test("requestHeaders: reads a request's headers case-insensitively", () => {
  const h = requestHeaders(
    new Request("https://x/", {
      headers: { "X-Name": "ann", authorization: "bearer  tok-1 ", "cf-connecting-ip": "10.0.0.1" },
    }),
  );
  assert.deepEqual(h.get("x-name"), { tag: "Some", value: "ann" });
  assert.deepEqual(h.get("missing"), { tag: "None" });
  assert.deepEqual(h.bearer(), { tag: "Some", value: "tok-1" });
  assert.deepEqual(h.clientIp(), { tag: "Some", value: "10.0.0.1" });
});

test("requestHeaders: bearer() is None for another scheme or a bare token", () => {
  for (const auth of ["Basic YWJj", "tok", "Bearer", "Bearer a b"]) {
    const h = requestHeaders(new Request("https://x/", { headers: { authorization: auth } }));
    assert.deepEqual(h.bearer(), { tag: "None" }, auth);
  }
});

test("requestHeaders: test lines split at the first colon; others are ignored", () => {
  const h = requestHeaders(["Authorization: Bearer abc", "X-Url: https://a:1/", "junk", ": empty"]);
  assert.deepEqual(h.bearer(), { tag: "Some", value: "abc" });
  assert.deepEqual(h.get("x-url"), { tag: "Some", value: "https://a:1/" });
  assert.deepEqual(requestHeaderPairs(h), { authorization: "Bearer abc", "x-url": "https://a:1/" });
  assert.deepEqual(requestHeaderPairs(requestHeaders([])), {});
});

// #3752 (D12): every header, by lower-case name, repeats combined, the consumed credential absent.
test("requestHeaders: entries() lists lower-case names with repeated fields combined", () => {
  const raw = new Headers();
  raw.append("X-Tag", "a");
  raw.append("x-tag", "b");
  raw.append("Accept", "text/html");
  const h = requestHeaders(new Request("https://x/", { headers: raw }));
  assert.deepEqual([...h.entries()], [["accept", "text/html"], ["x-tag", "a, b"]]);
  assert.deepEqual([...requestHeaders([]).entries()], []);
});

test("requestHeaders: entries() omits a consumed credential header and cookie", () => {
  const req = new Request("https://x/", {
    headers: { authorization: "Bearer t", cookie: "sid=s1; theme=dark", "x-a": "1" },
  });
  const h = requestHeaders(req, "sid", ["authorization"]);
  assert.deepEqual([...h.entries()], [["cookie", "theme=dark"], ["x-a", "1"]]);
});

test("requestHeaders: repeated Cookie test lines are one cookie-string", () => {
  const h = requestHeaders(["Cookie: a=1", "cookie: b=2", "X-Tag: a", "X-Tag: b"]);
  assert.deepEqual(h.get("cookie"), { tag: "Some", value: "a=1; b=2" });
  assert.deepEqual(h.entries().get("cookie"), "a=1; b=2");
  assert.deepEqual(h.entries().get("x-tag"), "a, b");
  assert.deepEqual(requestHeaderPairs(h), { cookie: "a=1; b=2", "x-tag": "a, b" });
});

test("httpResultToResponse: RawError answers its own status, body and content type", async () => {
  const body = new TextEncoder().encode('{"error":"conflict"}');
  const res = httpResultToResponse(HttpResult.RawError(409, body, "application/json"), () => null);
  assert.equal(res.status, 409);
  assert.equal(res.headers.get("content-type"), "application/json");
  assert.equal(await res.text(), '{"error":"conflict"}');
});

// #3927 (L25): `Page` and `PageError` carry typed `Html`; the content type is fixed.
const page = (text: string) => text as unknown as Parameters<typeof HttpResult.Page>[0];

test("httpResultToResponse: Page answers 200 text/html with a weak ETag only on GET, and no Cache-Control", async () => {
  const res = httpResultToResponse(HttpResult.Page(page("<p>hi</p>")), () => null);
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("content-type"), "text/html; charset=utf-8");
  assert.equal(res.headers.get("etag"), null);
  assert.equal(res.headers.get("cache-control"), null);
  assert.equal(await res.text(), "<p>hi</p>");
  const get = httpResultToResponse(HttpResult.Page(page("<p>hi</p>")), () => null, { weakEtag: true });
  assert.match(get.headers.get("etag") ?? "", /^W\//);
  assert.equal(get.headers.get("cache-control"), null);
});

test("httpResultToResponse: PageError answers its own status as text/html, with no ETag or Cache-Control", async () => {
  const res = httpResultToResponse(HttpResult.PageError(404, page("<p>gone</p>")), () => null, { weakEtag: true });
  assert.equal(res.status, 404);
  assert.equal(res.headers.get("content-type"), "text/html; charset=utf-8");
  assert.equal(res.headers.get("etag"), null);
  assert.equal(res.headers.get("cache-control"), null);
  assert.equal(await res.text(), "<p>gone</p>");
});

test("Page and PageError both get the frame and referrer headers from applySecurityHeaders", () => {
  for (const result of [HttpResult.Page(page("<p>x</p>")), HttpResult.PageError(500, page("<p>x</p>"))]) {
    const res = applySecurityHeaders(httpResultToResponse(result, () => null), defaultSecurity);
    assert.equal(res.headers.get("content-security-policy"), "frame-ancestors 'none'", result.tag);
    assert.equal(res.headers.get("referrer-policy"), "strict-origin-when-cross-origin", result.tag);
    assert.equal(res.headers.get("x-content-type-options"), "nosniff", result.tag);
  }
});

// #2403 (L6): `RawCreated` is `Raw`'s writer at 201.
test("httpResultToResponse: RawCreated answers 201 with its bytes and content type, and no ETag", async () => {
  const line = '{"name":"money","vers":"1.0.0"}\n';
  const body = new TextEncoder().encode(line);
  // The `GET` dispatch's `weakEtag` opt-in: a write's answer still carries no validator.
  const res = httpResultToResponse(HttpResult.RawCreated(body, "application/json"), () => null, {
    weakEtag: true,
  });
  assert.equal(res.status, 201);
  assert.equal(res.headers.get("content-type"), "application/json");
  assert.equal(res.headers.get("etag"), null);
  assert.equal(await res.text(), line);
});

test("responseToHttpResult: a 201 reads as Created, whether or not its body is JSON", async () => {
  const asString = (j: JsonValue) =>
    typeof j === "string" ? ({ tag: "Ok", value: j } as const) : ({ tag: "Err", error: {} } as never);
  const json = await responseToHttpResult(
    new Response('"made"', { status: 201, headers: { "content-type": "application/json" } }),
    asString,
  );
  assert.deepEqual(json, { tag: "Created", value: "made" });
  const text = await responseToHttpResult(
    new Response("made, as text", { status: 201, headers: { "content-type": "text/plain" } }),
    asString,
  );
  assert.deepEqual(text, { tag: "Created", value: "made, as text" });
});

// K-streams (#2623): a `Raw` or `RawStreamed` 200 need not be JSON either.
test("responseToHttpResult: a JSON 200 reads as Ok, a non-JSON one as Raw (#3050)", async () => {
  const asString = (j: JsonValue) =>
    typeof j === "string" ? ({ tag: "Ok", value: j } as const) : ({ tag: "Err", error: {} } as never);
  const json = await responseToHttpResult(
    new Response('"hi"', { status: 200, headers: { "content-type": "application/json" } }),
    asString,
  );
  assert.deepEqual(json, { tag: "Ok", value: "hi" });
  const streamed = httpResultToResponse(
    HttpResult.RawStreamed(
      (async function* () {
        yield new TextEncoder().encode("hello, world");
      })(),
      "text/plain",
    ),
    id,
  );
  assert.deepEqual(await responseToHttpResult(streamed, asString), {
    tag: "Raw",
    body: new TextEncoder().encode("hello, world"),
    contentType: "text/plain",
  });
  // The content type comes back verbatim, parameters and all.
  const page = await responseToHttpResult(
    httpResultToResponse(HttpResult.Raw(new TextEncoder().encode("<p>"), "text/html; charset=utf-8"), id),
    asString,
  );
  assert.equal((page as { contentType: string }).contentType, "text/html; charset=utf-8");
  // A 200 that says it is JSON but doesn't parse still fails.
  await assert.rejects(
    responseToHttpResult(
      new Response("{broken", { status: 200, headers: { "content-type": "application/json; charset=utf-8" } }),
      asString,
    ),
    SyntaxError,
  );
});

// #2658: a smoke run's strict decoding. A typed handler cannot answer a body
// its own route's codec rejects, so only skew between a deployed build and the
// test build reaches this; a fabricated `Response` stands in for one.
async function withStrictWire(body: () => Promise<void>): Promise<void> {
  const env = (globalThis as any).process.env;
  const was = env.BYNK_TEST_STRICT_WIRE;
  env.BYNK_TEST_STRICT_WIRE = "1";
  try {
    await body();
  } finally {
    if (was === undefined) delete env.BYNK_TEST_STRICT_WIRE;
    else env.BYNK_TEST_STRICT_WIRE = was;
  }
}

test("responseToHttpResult: strict, a JSON body that does not decode fails", async () => {
  const asString = (j: JsonValue) =>
    typeof j === "string" ? ({ tag: "Ok", value: j } as const) : ({ tag: "Err", error: { kind: "StructuralMismatch" } } as never);
  const wrong = () =>
    new Response("42", { status: 200, headers: { "content-type": "application/json" } });
  // Not strict: the raw value, for the case's own `expect` to judge.
  assert.deepEqual(await responseToHttpResult(wrong(), asString), { tag: "Ok", value: 42 });
  await withStrictWire(async () => {
    await assert.rejects(responseToHttpResult(wrong(), asString), /does not decode as the route's declared type/);
    // A body that decodes, and a text body (a `Raw` answer), still read.
    assert.deepEqual(
      await responseToHttpResult(
        new Response('"hi"', { status: 200, headers: { "content-type": "application/json" } }),
        asString,
      ),
      { tag: "Ok", value: "hi" },
    );
    assert.deepEqual(
      await responseToHttpResult(new Response("made", { status: 201, headers: { "content-type": "text/plain" } }), asString),
      { tag: "Created", value: "made" },
    );
  });
});

test("responseToHttpResult: strict, a status no HttpResult carries fails", async () => {
  const asString = (j: JsonValue) => ({ tag: "Ok", value: j }) as never;
  const teapot = () => new Response("", { status: 418 });
  assert.equal((await responseToHttpResult(teapot(), asString)).tag, "ServerError");
  await withStrictWire(async () => {
    await assert.rejects(responseToHttpResult(teapot(), asString), /status 418 is not one/);
  });
});

// #2685: a smoke run warns when a route answers a non-5xx status outside the
// set its handler declares (`BYNK_SMOKE_DECLARED_FILE`, a file of JSON), and never fails the call.
let smokeFiles = 0;
async function smokeLines(
  declared: string | undefined,
  format: string | undefined,
  answers: Array<[string, number]>,
): Promise<{ logged: string[]; errored: string[] }> {
  const env = (globalThis as any).process.env;
  const console_ = (globalThis as any).console;
  const was = { declared: env.BYNK_SMOKE_DECLARED_FILE, format: env.BYNK_TEST_FORMAT, log: console_.log, error: console_.error };
  const logged: string[] = [];
  const errored: string[] = [];
  let file: string | undefined;
  if (declared === undefined) delete env.BYNK_SMOKE_DECLARED_FILE;
  else {
    file = join(tmpdir(), `bynk-smoke-test-${process.pid}-${smokeFiles++}.json`);
    writeFileSync(file, declared);
    env.BYNK_SMOKE_DECLARED_FILE = file;
  }
  if (format === undefined) delete env.BYNK_TEST_FORMAT;
  else env.BYNK_TEST_FORMAT = format;
  console_.log = (l: string) => logged.push(l);
  console_.error = (l: string) => errored.push(l);
  try {
    await withStrictWire(async () => {
      for (const [route, status] of answers) {
        await responseToHttpResult(new Response("", { status }), (j) => ({ tag: "Ok", value: j }) as never, route);
      }
    });
  } finally {
    console_.log = was.log;
    console_.error = was.error;
    if (file !== undefined) rmSync(file, { force: true });
    for (const [k, v] of [["BYNK_SMOKE_DECLARED_FILE", was.declared], ["BYNK_TEST_FORMAT", was.format]] as const) {
      if (v === undefined) delete env[k];
      else env[k] = v;
    }
  }
  return { logged, errored };
}

const SMOKE_TABLE = JSON.stringify({ "shop.api api GET /a": [200, 404] });

test("responseToHttpResult: smoke, an undeclared status warns on stderr", async () => {
  const { logged, errored } = await smokeLines(SMOKE_TABLE, undefined, [["shop.api api GET /a", 409]]);
  assert.deepEqual(logged, []);
  assert.deepEqual(errored, [
    "warning[bynk.test.smoke_undeclared_status]: `GET /a` (shop.api, service `api`) answered 409 Conflict, which it does not declare; it declares 200, 404",
  ]);
});

test("responseToHttpResult: smoke, under ndjson the warning is an event line", async () => {
  const { logged, errored } = await smokeLines(SMOKE_TABLE, "ndjson", [["shop.api api GET /a", 409]]);
  assert.deepEqual(errored, []);
  assert.equal(logged.length, 1);
  const event = JSON.parse(logged[0]);
  assert.equal(event.type, "warning");
  assert.equal(event.code, "bynk.test.smoke_undeclared_status");
  assert.equal(event.route, "GET /a");
  assert.equal(event.status, 409);
  assert.deepEqual(event.declared, [200, 404]);
});

test("responseToHttpResult: smoke, a declared status, a 5xx, an unknown route and no table are quiet", async () => {
  const quiet = async (declared: string | undefined, route: string, status: number) => {
    const { logged, errored } = await smokeLines(declared, undefined, [[route, status]]);
    assert.deepEqual([logged, errored], [[], []], `${route} ${status}`);
  };
  await quiet(SMOKE_TABLE, "shop.api api GET /a", 404);
  await quiet(SMOKE_TABLE, "shop.api api GET /a", 500);
  await quiet(SMOKE_TABLE, "shop.api api GET /other", 409);
  await quiet(undefined, "shop.api api GET /a", 409);
  await quiet("{not json", "shop.api api GET /a", 409);
});

// #2341 (decision C): a router rejection rendered through `on rejected`.
const rawError = (status: number, text: string) =>
  HttpResult.RawError(status, new TextEncoder().encode(text), "text/plain");

test("renderRejection: a RawError of the rejection's status replaces the body", async () => {
  const seen: string[] = [];
  const res = await renderRejection(
    new Response(JSON.stringify({ kind: "PayloadTooLarge", details: "too big" }), {
      status: 413,
      headers: { "content-type": "application/json", "x-keep": "1" },
    }),
    async (why) => {
      seen.push(`${why.tag}:${why.detail}`);
      return rawError(413, "too large");
    },
  );
  assert.deepEqual(seen, ["PayloadTooLarge:too big"]);
  assert.equal(res.status, 413);
  assert.equal(res.headers.get("content-type"), "text/plain");
  assert.equal(res.headers.get("x-keep"), "1");
  assert.equal(await res.text(), "too large");
});

test("renderRejection: a 405 keeps its Allow header; a 401 is Unauthorized", async () => {
  const tags: string[] = [];
  const hook = async (why: { tag: string }) => {
    tags.push(why.tag);
    return rawError(why.tag === "Unauthorized" ? 401 : 405, "no");
  };
  const r405 = await renderRejection(new Response(null, { status: 405, headers: { allow: "GET" } }), hook);
  const r401 = await renderRejection(new Response(null, { status: 401 }), hook);
  assert.deepEqual(tags, ["MethodNotAllowed", "Unauthorized"]);
  assert.equal(r405.headers.get("allow"), "GET");
  assert.equal(await r405.text(), "no");
  assert.equal(r401.status, 401);
});

test("renderRejection: another status, another variant or a fault sends the default", async () => {
  const original = () =>
    new Response(JSON.stringify({ kind: "MalformedJson", details: "bad" }), { status: 400 });
  const warn = console.warn;
  const error = console.error;
  console.warn = () => {};
  console.error = () => {};
  try {
    for (const hook of [
      async () => rawError(409, "x"),
      async () => HttpResult.BadRequest("x"),
      async () => {
        throw new Error("boom");
      },
    ]) {
      const res = await renderRejection(original(), hook);
      assert.equal(res.status, 400);
      assert.deepEqual(await res.json(), { kind: "MalformedJson", details: "bad" });
    }
  } finally {
    console.warn = warn;
    console.error = error;
  }
});

test("renderRejection: a response that is not a rejection passes through unasked", async () => {
  let called = false;
  const res = await renderRejection(new Response(null, { status: 204 }), async () => {
    called = true;
    return rawError(204, "");
  });
  assert.equal(called, false);
  assert.equal(res.status, 204);
});

// #2854: a handler's `query` — typed and raw.
const queryRequest = (search: string) => new Request(`https://test/activity${search}`);

test("queryObject: reads each declared field off the query string", () => {
  const fields = [
    { name: "repo", kind: "string", list: false, option: false },
    { name: "limit", kind: "int", list: false, option: false },
    { name: "fresh", kind: "bool", list: false, option: false },
    { name: "kind", kind: "enum", list: false, option: false },
    { name: "tag", kind: "string", list: true, option: false },
  ] as const;
  const r = queryObject(queryRequest("?repo=a%2Fb&limit=100&fresh=true&kind=Push&tag=x&tag=y&utm=1"), fields);
  assert.deepEqual(r, {
    ok: true,
    value: { repo: "a/b", limit: 100, fresh: true, kind: "Push", tag: ["x", "y"] },
  });
});

test("queryObject: absent keys stay absent, and unknown keys are ignored", () => {
  const r = queryObject(queryRequest("?other=1"), [{ name: "limit", kind: "int", list: false, option: false }]);
  assert.deepEqual(r, { ok: true, value: {} });
});

test("queryObject: a value that is not its field's type passes on as text", () => {
  const r = queryObject(queryRequest("?limit=many&fresh=yes"), [
    { name: "limit", kind: "int", list: false, option: false },
    { name: "fresh", kind: "bool", list: false, option: false },
  ]);
  assert.deepEqual(r, { ok: true, value: { limit: "many", fresh: "yes" } });
});

test("queryObject: a repeated key on a single-valued field is refused", () => {
  const r = queryObject(queryRequest("?limit=1&limit=2"), [{ name: "limit", kind: "int", list: false, option: false }]);
  assert.equal(r.ok, false);
  if (!r.ok) {
    assert.deepEqual(r.error, {
      kind: "StructuralMismatch",
      path: "query.limit",
      expected: "a single value",
      actual: "2 values",
    });
  }
});

// #3276: a `@form` body — the query reader's leaf table, plus a browser's two quirks.
const F = (name: string, kind: "string" | "decimal" | "int" | "bool" | "enum", list = false, option = false) =>
  ({ name, kind, list, option }) as const;

test("formObject: reads each declared field, ignoring unknown keys", () => {
  const r = formObject("email=a%40b.c&age=41&plan=Pro&tags=x&tags=y+z&flag=on&utm=1", [
    F("email", "string"),
    F("age", "int", false, true),
    F("plan", "enum"),
    F("tags", "string", true),
    F("flag", "bool"),
  ]);
  assert.deepEqual(r, {
    ok: true,
    value: { email: "a@b.c", age: { kind: "Some", value: 41 }, plan: "Pro", tags: ["x", "y z"], flag: true },
  });
});

test("formObject: a Bool reads true/on and false/off; anything else passes on as text", () => {
  const f = [F("a", "bool"), F("b", "bool"), F("c", "bool"), F("d", "bool")];
  assert.deepEqual(formObject("a=true&b=on&c=false&d=off", f), { ok: true, value: { a: true, b: true, c: false, d: false } });
  assert.deepEqual(formObject("a=yes", [F("a", "bool")]), { ok: true, value: { a: "yes" } });
  // The query reader keeps `true`/`false` only.
  assert.deepEqual(queryObject(queryRequest("?a=on"), [F("a", "bool")]), { ok: true, value: { a: "on" } });
});

test("formObject: an unchecked checkbox sends nothing, so the field is absent", () => {
  assert.deepEqual(formObject("name=x", [F("remember", "bool")]), { ok: true, value: {} });
});

test("formObject: an empty value is absent for an Option and a non-String leaf, but \"\" for a String", () => {
  const r = formObject("age=&note=&title=&n=", [
    F("age", "int", false, true),
    F("note", "string", false, true),
    F("title", "string"),
    F("n", "int"),
  ]);
  assert.deepEqual(r, { ok: true, value: { title: "" } });
});

test("formObject: an empty Decimal is absent, and a filled one passes on as text", () => {
  assert.deepEqual(formObject("price=", [F("price", "decimal")]), { ok: true, value: {} });
  assert.deepEqual(formObject("price=1.50", [F("price", "decimal")]), { ok: true, value: { price: "1.50" } });
  assert.deepEqual(formObject("price=", [F("price", "decimal", false, true)]), { ok: true, value: {} });
});

test("formObject: a value that is not its field's type passes on as text; no trimming, no locale", () => {
  const r = formObject("age=%2041&price=1%2C5&big=9007199254740993&plus=%2B3", [
    F("age", "int"),
    F("price", "int"),
    F("big", "int"),
    F("plus", "int"),
  ]);
  assert.deepEqual(r, { ok: true, value: { age: " 41", price: "1,5", big: "9007199254740993", plus: "+3" } });
});

test("formObject: a repeated key on a single-valued field names body.<field>", () => {
  const r = formObject("age=1&age=2", [F("age", "int")]);
  assert.deepEqual(r, {
    ok: false,
    error: { kind: "StructuralMismatch", path: "body.age", expected: "a single value", actual: "2 values" },
  });
});

test("formObject: a key matches literally, so `tags[]` is not `tags`", () => {
  assert.deepEqual(formObject("tags[]=a", [F("tags", "string", true)]), { ok: true, value: {} });
});

test("formObject: percent-decoding that is not UTF-8 becomes U+FFFD (WHATWG), not an error", () => {
  assert.deepEqual(formObject("a=%FF", [F("a", "string")]), { ok: true, value: { a: "\uFFFD" } });
});

test("formMediaTypeMatches: the media type, case-insensitive, with a UTF-8 charset or none", () => {
  const req = (ct: string | null) =>
    new Request("https://x.test/", { method: "POST", headers: ct === null ? {} : { "content-type": ct } });
  const ok = "application/x-www-form-urlencoded";
  assert.equal(formMediaTypeMatches(req(ok)), true);
  assert.equal(formMediaTypeMatches(req("Application/X-WWW-Form-Urlencoded; Charset=UTF-8")), true);
  assert.equal(formMediaTypeMatches(req(`${ok}; charset="utf-8"`)), true);
  assert.equal(formMediaTypeMatches(req(`${ok}; charset=iso-8859-1`)), false);
  assert.equal(formMediaTypeMatches(req("application/json")), false);
  assert.equal(formMediaTypeMatches(req("multipart/form-data; boundary=x")), false);
  assert.equal(formMediaTypeMatches(req(null)), false);
});

test("formString: the record's wire form as a body; formObject reads it back", () => {
  const wire = {
    email: "a@b.c",
    age: { kind: "Some", value: 41 },
    note: { kind: "None" },
    plan: { kind: "Pro" },
    tags: ["x", "y z"],
    flag: true,
  } as unknown as JsonValue;
  const text = formString(wire);
  assert.equal(text, "email=a%40b.c&age=41&plan=Pro&tags=x&tags=y+z&flag=true");
  assert.equal(formString({} as JsonValue), "");
  const back = formObject(text, [
    F("email", "string"),
    F("age", "int", false, true),
    F("note", "string", false, true),
    F("plan", "enum"),
    F("tags", "string", true),
    F("flag", "bool"),
  ]);
  assert.deepEqual(back, {
    ok: true,
    value: { email: "a@b.c", age: { kind: "Some", value: 41 }, plan: "Pro", tags: ["x", "y z"], flag: true },
  });
});

// #3276: a `@multipart` body.
const enc = new TextEncoder();
const mp = (...parts: string[]) => enc.encode(parts.join("") + "--B--\r\n");
const textPart = (name: string, value: string) =>
  `--B\r\nContent-Disposition: form-data; name="${name}"\r\n\r\n${value}\r\n`;
const filePart = (name: string, filename: string, body: string, type?: string) =>
  `--B\r\nContent-Disposition: form-data; name="${name}"; filename="${filename}"\r\n` +
  (type ? `Content-Type: ${type}\r\n` : "") +
  `\r\n${body}\r\n`;
const CT = "multipart/form-data; boundary=B";
const lim = { maxFile: null, maxParts: 64 };
const FILE = (name: string, list = false, option = false) => ({ name, kind: "file", list, option }) as const;

test("multipartObject: text parts follow the form rules and file parts become Files", async () => {
  const body = mp(
    textPart("title", "hi"),
    textPart("age", ""),
    textPart("tags", "a"),
    textPart("tags", "b"),
    filePart("photo", "a b.png", "PNG", "image/png"),
  );
  const r = await multipartObject(body, CT, [F("title", "string"), F("age", "int", false, true), F("tags", "string", true), FILE("photo")], lim);
  assert.equal(r.ok, true);
  if (!r.ok) return;
  assert.deepEqual((r.value as Record<string, unknown>).title, "hi");
  assert.equal("age" in (r.value as object), false);
  assert.deepEqual((r.value as Record<string, unknown>).tags, ["a", "b"]);
  const photo = r.files.photo as { filename: unknown; contentType: string; bytes: Uint8Array };
  assert.deepEqual(photo.filename, { tag: "Some", value: "a b.png" });
  assert.equal(photo.contentType, "image/png");
  assert.equal(new TextDecoder().decode(photo.bytes), "PNG");
  // The codec sees a placeholder, not the bytes.
  assert.deepEqual((r.value as Record<string, unknown>).photo, { filename: { kind: "None" }, contentType: "", bytes: "" });
});

test("multipartObject: a file part with no content type reads as the runtime's default for one", async () => {
  // workerd reports none (read as application/octet-stream); Node's undici reports
  // text/plain (RFC 7578's default for a part). Browsers always send one.
  const r = await multipartObject(mp(filePart("f", "x.bin", "abc")), CT, [FILE("f")], lim);
  assert.equal(r.ok, true);
  if (r.ok) assert.match((r.files.f as { contentType: string }).contentType, /^(application\/octet-stream|text\/plain)$/);
});

test("multipartObject: a part with no filename for a File field is a structural mismatch", async () => {
  const r = await multipartObject(mp(textPart("f", "hello")), CT, [FILE("f")], lim);
  assert.deepEqual(r, {
    ok: false,
    status: 400,
    error: { kind: "StructuralMismatch", path: "body.f", expected: "a file", actual: "text" },
  });
});

test("multipartObject: a file for a text field is a structural mismatch", async () => {
  const r = await multipartObject(mp(filePart("t", "a.txt", "x")), CT, [F("t", "string")], lim);
  assert.equal(r.ok, false);
  if (!r.ok) assert.deepEqual(r.error, { kind: "StructuralMismatch", path: "body.t", expected: "text", actual: "a file" });
});

test("multipartObject: an unchosen file input (filename=\"\") is no file, in either runtime's reading", async () => {
  const r = await multipartObject(mp(filePart("f", "", "")), CT, [FILE("f", false, true)], lim);
  assert.equal(r.ok, true);
  if (r.ok) {
    assert.deepEqual(r.files.f, { tag: "None" });
    assert.equal("f" in (r.value as object), false);
  }
  const req = await multipartObject(mp(filePart("f", "", "")), CT, [FILE("f")], lim);
  assert.equal(req.ok, true);
  if (req.ok) assert.equal("f" in (req.value as object), false);
});

test("multipartObject: repeated parts fill a List, and are refused for a single File", async () => {
  const two = mp(filePart("f", "a.txt", "1"), filePart("f", "b.txt", "2"));
  const list = await multipartObject(two, CT, [FILE("f", true)], lim);
  assert.equal(list.ok, true);
  if (list.ok) {
    assert.equal((list.files.f as unknown[]).length, 2);
    assert.equal((list.value as Record<string, unknown[]>).f.length, 2);
  }
  const single = await multipartObject(two, CT, [FILE("f")], lim);
  assert.equal(single.ok, false);
  if (!single.ok) assert.deepEqual(single.error, { kind: "StructuralMismatch", path: "body.f", expected: "a single file", actual: "2 files" });
});

test("multipartObject: a file over maxFile and more than maxParts are 413s", async () => {
  const big = await multipartObject(mp(filePart("f", "a.bin", "12345")), CT, [FILE("f")], { maxFile: 4, maxParts: 64 });
  assert.deepEqual(big, { ok: false, status: 413, error: { kind: "PayloadTooLarge", details: "a file part is over 4 bytes" } });
  const many = await multipartObject(mp(textPart("a", "1"), textPart("b", "2"), textPart("c", "3")), CT, [F("a", "string")], { maxFile: null, maxParts: 2 });
  assert.deepEqual(many, { ok: false, status: 413, error: { kind: "PayloadTooLarge", details: "more than 2 parts" } });
});

test("multipartObject: no boundary, or a body that never closes, is MalformedForm", async () => {
  const body = mp(textPart("a", "1"));
  const noBoundary = await multipartObject(body, "multipart/form-data", [F("a", "string")], lim);
  assert.deepEqual(noBoundary, { ok: false, status: 400, error: { kind: "MalformedForm", details: "Invalid multipart body" } });
  const truncated = await multipartObject(enc.encode("--B\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nhello"), CT, [F("a", "string")], lim);
  assert.equal(truncated.ok, false);
  if (!truncated.ok) assert.equal(truncated.error.kind, "MalformedForm");
});

test("multipartMediaTypeMatches: the media type only; a missing boundary is the parser's call", () => {
  const req = (ct: string | null) => new Request("https://x.test/", { method: "POST", headers: ct === null ? {} : { "content-type": ct } });
  assert.equal(multipartMediaTypeMatches(req(CT)), true);
  assert.equal(multipartMediaTypeMatches(req("Multipart/Form-Data")), true);
  assert.equal(multipartMediaTypeMatches(req("application/x-www-form-urlencoded")), false);
  assert.equal(multipartMediaTypeMatches(req(null)), false);
});

// #3277: a handler's `cookies`.
const cookieRequest = (header: string | null) =>
  new Request("https://test/me", { headers: header === null ? {} : { cookie: header } });
const CK = (name: string, kind: "string" | "decimal" | "int" | "bool" | "enum", list = false, option = false) =>
  ({ name, kind, list, option }) as const;

test("cookiePairs: RFC 6265 pairs, trimmed, quotes dropped, no percent-decoding", () => {
  assert.deepEqual(cookiePairs("a=1; b = two ;c=\"q r\"; d=%41; e="), [
    ["a", "1"],
    ["b", "two"],
    ["c", "q r"],
    ["d", "%41"],
    ["e", ""],
  ]);
  assert.deepEqual(cookiePairs("novalue; =x; ok=1"), [["ok", "1"]]);
  assert.deepEqual(cookiePairs(null), []);
  assert.deepEqual(cookiePairs("a=1; a=2"), [
    ["a", "1"],
    ["a", "2"],
  ]);
});

test("cookieObject: reads declared cookies, ignoring unknown ones", () => {
  const r = cookieObject(cookieRequest("sid=abc; theme=dark; n=7; tag=x; tag=y"), [
    CK("sid", "string", false, true),
    CK("n", "int"),
    CK("tag", "string", true),
  ]);
  assert.deepEqual(r, { ok: true, value: { sid: { kind: "Some", value: "abc" }, n: 7, tag: ["x", "y"] } });
});

// #3446: the typed cookie write's value text is the inverse of the decoder's leaf rules: a cookie
// written for a value reads back as that value, for every leaf kind the decoder has.
test("cookieValue: every leaf kind decodes back to the value written", () => {
  const cases: ReadonlyArray<{
    kind: "string" | "decimal" | "int" | "bool" | "enum";
    written: unknown;
    read: unknown;
  }> = [
    { kind: "int", written: 42, read: 42 },
    { kind: "int", written: -7, read: -7 },
    { kind: "int", written: 0, read: 0 },
    { kind: "bool", written: true, read: true },
    { kind: "bool", written: false, read: false },
    { kind: "enum", written: { tag: "Dark" }, read: "Dark" },
    { kind: "string", written: "hello", read: "hello" },
    { kind: "string", written: "", read: "" },
    // a refined or opaque string, an `Int`-based refined type: their base text
    { kind: "string", written: "__Host-abc_123", read: "__Host-abc_123" },
    // a `Decimal` arrives already rendered
    { kind: "decimal", written: "1.50", read: "1.50" },
  ];
  for (const c of cases) {
    const text = cookieValue(c.kind, c.written);
    const plain = cookieObject(cookieRequest(`k=${text}`), [CK("k", c.kind)]);
    assert.deepEqual(plain, { ok: true, value: { k: c.read } }, `${c.kind} ${JSON.stringify(c.written)}`);
    // an `Option` field takes the value as a `Some`
    const opt = cookieObject(cookieRequest(`k=${text}`), [CK("k", c.kind, false, true)]);
    assert.deepEqual(opt, { ok: true, value: { k: { kind: "Some", value: c.read } } });
  }
});

test("cookieObject: an absent header is no cookies", () => {
  assert.deepEqual(cookieObject(cookieRequest(null), [CK("sid", "string", false, true)]), { ok: true, value: {} });
});

test("cookieObject: a name sent twice for a single-valued field names cookies.<field>", () => {
  const r = cookieObject(cookieRequest("sid=a; sid=b"), [CK("sid", "string")]);
  assert.deepEqual(r, {
    ok: false,
    error: { kind: "StructuralMismatch", path: "cookies.sid", expected: "a single value", actual: "2 values" },
  });
});

test("cookieObject: a value is not decoded, and an empty one is a value", () => {
  assert.deepEqual(cookieObject(cookieRequest("a=%41; b="), [CK("a", "string"), CK("b", "string")]), {
    ok: true,
    value: { a: "%41", b: "" },
  });
});

test("cookieString: a record's wire form as a Cookie header", () => {
  const wire = { sid: { kind: "Some", value: "abc" }, n: 7, none: { kind: "None" }, tag: ["x", "y"] } as unknown as JsonValue;
  assert.equal(cookieString(wire), "sid=abc; n=7; tag=x; tag=y");
  assert.equal(cookieString({} as JsonValue), "");
});

// #3277: setting cookies.
const none = { tag: "None" } as const;
const baseCookie: CookieValue = {
  name: "sid",
  value: "abc",
  maxAge: none,
  expires: none,
  domain: none,
  path: "/",
  secure: true,
  httpOnly: true,
  sameSite: { tag: "Lax" },
  partitioned: false,
};

test("serialiseCookie: the safe defaults, in a fixed attribute order", () => {
  assert.equal(serialiseCookie(baseCookie), "sid=abc; Path=/; Secure; HttpOnly; SameSite=Lax");
});

test("serialiseCookie: every attribute", () => {
  const c: CookieValue = {
    ...baseCookie,
    name: "__Secure-id",
    maxAge: { tag: "Some", value: 1_800_000 },
    expires: { tag: "Some", value: 0 },
    domain: { tag: "Some", value: "example.com" },
    path: "/app",
    sameSite: { tag: "Unrestricted" },
    partitioned: true,
  };
  assert.equal(
    serialiseCookie(c),
    "__Secure-id=abc; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Max-Age=1800; Domain=example.com; Path=/app; Secure; HttpOnly; SameSite=None; Partitioned",
  );
});

test("serialiseCookie: refuses what a browser would reject or a header cannot carry", () => {
  const bad = (c: Partial<CookieValue>) => assert.throws(() => serialiseCookie({ ...baseCookie, ...c }), /Set-Cookie/);
  bad({ name: "a b" });
  bad({ name: "" });
  bad({ value: "a b" });
  bad({ value: "a;b" });
  bad({ value: "a,b" });
  bad({ value: "a\r\nSet-Cookie: x=y" });
  bad({ path: "/a;b" });
  bad({ domain: { tag: "Some", value: "ex ample.com" } });
  bad({ name: "__Host-sid", path: "/app" });
  bad({ name: "__Host-sid", domain: { tag: "Some", value: "example.com" } });
  bad({ name: "__Host-sid", secure: false });
  bad({ name: "__Secure-sid", secure: false });
  bad({ sameSite: { tag: "Unrestricted" }, secure: false });
  bad({ partitioned: true, secure: false });
  bad({ value: "x".repeat(4096) });
  assert.doesNotThrow(() => serialiseCookie({ ...baseCookie, name: "__Host-sid" }));
  assert.doesNotThrow(() => serialiseCookie({ ...baseCookie, value: '"quoted"' }));
});

test("httpResultToResponse: one Set-Cookie per attached cookie, on any variant", () => {
  const withCookies = (result: object) => httpResultToResponse(result as never, (v) => v as JsonValue);
  const r = withCookies({
    tag: "SeeOther",
    location: "/home",
    cookies: [baseCookie, { ...baseCookie, name: "theme", value: "dark", httpOnly: false }],
  });
  assert.equal(r.status, 303);
  assert.deepEqual(r.headers.getSetCookie(), [
    "sid=abc; Path=/; Secure; HttpOnly; SameSite=Lax",
    "theme=dark; Path=/; Secure; SameSite=Lax",
  ]);
  assert.deepEqual(withCookies({ tag: "NoContent" }).headers.getSetCookie(), []);
  // A bad cookie faults the request; it never reaches the wire.
  assert.throws(() => withCookies({ tag: "NoContent", cookies: [{ ...baseCookie, value: "a b" }] }));
});

test("parseSetCookie reads back what serialiseCookie writes", () => {
  const c: CookieValue = {
    ...baseCookie,
    maxAge: { tag: "Some", value: 60_000 },
    domain: { tag: "Some", value: "example.com" },
    path: "/app",
    sameSite: { tag: "Strict" },
    httpOnly: false,
  };
  assert.deepEqual(parseSetCookie(serialiseCookie(c)), c);
  assert.deepEqual(parseSetCookie("a=b"), { ...baseCookie, name: "a", value: "b", secure: false, httpOnly: false });
});

test("responseToHttpResult: the cookies a router sent are attached to the decoded result", async () => {
  const res = new Response(null, { status: 204 });
  res.headers.append("set-cookie", "sid=abc; Path=/; Secure; HttpOnly; SameSite=Lax");
  const r = (await responseToHttpResult(res, () => ({ tag: "Ok", value: null }) as never)) as unknown as {
    tag: string;
    cookies: CookieValue[];
  };
  assert.equal(r.tag, "NoContent");
  assert.deepEqual(r.cookies, [baseCookie]);
});

test("requestQuery: get, all and params read the raw string", () => {
  const q = requestQuery(queryRequest("?q=one&q=two&z=a+b%21"));
  assert.deepEqual(q.get("q"), { tag: "Some", value: "one" });
  assert.deepEqual(q.get("nope"), { tag: "None" });
  assert.deepEqual(q.all("q"), ["one", "two"]);
  assert.deepEqual(q.all("nope"), []);
  assert.deepEqual([...q.params()], [["q", ["one", "two"]], ["z", ["a b!"]]]);
});

test("requestQuery: a test's pairs round-trip into the driver's query string", () => {
  assert.equal(requestQuerySearch(requestQuery(["q=one", "q=two"])), "?q=one&q=two");
  assert.equal(requestQuerySearch(requestQuery([])), "");
});

test("queryString: a record's wire form becomes a query string", () => {
  assert.equal(
    queryString({
      repo: { kind: "Some", value: "a/b" },
      since: { kind: "None" },
      kind: { kind: "Push" },
      tag: ["x", "y"],
      fresh: true,
      limit: 100,
    }),
    "?repo=a%2Fb&kind=Push&tag=x&tag=y&fresh=true&limit=100",
  );
  assert.equal(queryString({ since: { kind: "None" }, tag: [] }), "");
});

// #2854, decision E: a `GET` that depends on its query answers each query with
// its own validator. The `ETag` is a hash of the body that query produced, so a
// client revalidating one query is never told `304` for another.
test("a revalidation for one query is not answered 304 for another", async () => {
  const answer = (limit: number) =>
    httpResultToResponse(HttpResult.Ok(`up to ${limit}`), (v: string) => v as JsonValue, { weakEtag: true });
  const ten = answer(10);
  const twenty = answer(20);
  assert.notEqual(ten.headers.get("etag"), twenty.headers.get("etag"));
  const revalidate = (etag: string | null) =>
    new Request("https://test/activity?limit=20", { headers: { "if-none-match": etag ?? "" } });
  // The validator of `?limit=10` does not revalidate `?limit=20`...
  const stale = notModifiedIfMatch(answer(20), revalidate(ten.headers.get("etag")));
  assert.equal(stale.status, 200);
  // ...and its own does.
  const fresh = notModifiedIfMatch(answer(20), revalidate(twenty.headers.get("etag")));
  assert.equal(fresh.status, 304);
});

test("queryObject: an Option field wraps a present value, so `None` is not the envelope", () => {
  const r = queryObject(queryRequest("?kind=None"), [{ name: "kind", kind: "enum", list: false, option: true }]);
  assert.deepEqual(r, { ok: true, value: { kind: { kind: "Some", value: "None" } } });
});

test("formDecode: reads a form as formObject does, with a $-rooted DecodeError", () => {
  const ok = formDecode("email=a%40b.c&tags=x&tags=y", [F("email", "string"), F("tags", "string", true)]);
  assert.deepEqual(ok, { tag: "Ok", value: { email: "a@b.c", tags: ["x", "y"] } });
  const bad = formDecode("age=1&age=2", [F("age", "int")]);
  assert.equal(bad.tag, "Err");
  assert.deepEqual(bad.tag === "Err" ? { kind: bad.error.kind, path: bad.error.path } : null, {
    kind: { tag: "StructuralMismatch" },
    path: "$.age",
  });
});

test("serialiseCookie: an Expires outside the Date range faults rather than emitting Invalid Date", () => {
  assert.throws(
    () => serialiseCookie({ ...baseCookie, expires: { tag: "Some", value: 9e15 } }),
    /Expires/,
  );
});

test("a conditional GET 304 keeps the Set-Cookie of the response it replaces", () => {
  const withCookie = { ...HttpResult.Ok(1), cookies: [baseCookie] };
  const res = httpResultToResponse(withCookie as never, id, { weakEtag: true });
  const etag = res.headers.get("etag") as string;
  const out = notModifiedIfMatch(res, new Request("http://x/", { headers: { "if-none-match": etag } }));
  assert.equal(out.status, 304);
  assert.deepEqual(out.headers.getSetCookie(), ["sid=abc; Path=/; Secure; HttpOnly; SameSite=Lax"]);
});

test("applyCache: a response that sets a cookie is never marked public", () => {
  const withCookie = { ...HttpResult.Ok(1), cookies: [baseCookie] };
  const res = applyCache(httpResultToResponse(withCookie as never, id), 60, "public");
  assert.equal(res.headers.get("cache-control"), "private, max-age=60");
  assert.equal(
    applyCache(httpResultToResponse(HttpResult.Ok(1), id), 60, "public").headers.get("cache-control"),
    "public, max-age=60",
  );
});

test("serialiseCookie: the prefix rules match case-insensitively, as browsers do", () => {
  assert.throws(
    () => serialiseCookie({ ...baseCookie, name: "__host-sid", domain: { tag: "Some", value: "example.com" } }),
    /__Host-/,
  );
  assert.throws(() => serialiseCookie({ ...baseCookie, name: "__SECURE-sid", secure: false }), /__Secure-/);
});

test("serialiseCookie: a maxAge under a second rounds up, never to a deleting Max-Age=0", () => {
  assert.match(serialiseCookie({ ...baseCookie, maxAge: { tag: "Some", value: 500 } }), /Max-Age=1;/);
  assert.match(serialiseCookie({ ...baseCookie, maxAge: { tag: "Some", value: 0 } }), /Max-Age=0;/);
});

test("a response that sets a cookie is private even with no @cache", () => {
  const withCookie = { ...HttpResult.Ok(1), cookies: [baseCookie] };
  const res = httpResultToResponse(withCookie as never, id);
  assert.equal(res.headers.get("cache-control"), "private");
  assert.equal(httpResultToResponse(HttpResult.Ok(1), id).headers.get("cache-control"), null);
});

test("requestCookies: get, all and names read a Cookie header, prefixed names included", () => {
  const view = requestCookies(["__Host-sid=abc", "theme=dark", "theme=light"]);
  assert.deepEqual(view.get("__Host-sid"), { tag: "Some", value: "abc" });
  assert.deepEqual(view.get("missing"), { tag: "None" });
  assert.deepEqual(view.all("theme"), ["dark", "light"]);
  assert.deepEqual(view.names(), ["__Host-sid", "theme"]);
  assert.equal(requestCookiesHeader(view), "__Host-sid=abc; theme=dark; theme=light");
  const real = requestCookies(new Request("http://x/", { headers: { cookie: "__Secure-id=7; a=\"q\"" } }));
  assert.deepEqual(real.get("__Secure-id"), { tag: "Some", value: "7" });
  assert.deepEqual(real.get("a"), { tag: "Some", value: "q" });
  assert.deepEqual(requestCookies([]).names(), []);
});

// #3343: a field renamed by `@name` is read from, and written to, its wire key.
const R = (name: string, wire: string, kind: "string" | "int" = "string", option = false) =>
  ({ name, wire, kind, list: false, option }) as const;

test("a renamed field is read from its wire key, and errors name that key", () => {
  const fields = [R("sid", "__Host-sid", "string", true), R("pageSize", "page-size", "int")];
  const ok = formObject("page-size=20&__Host-sid=abc&sid=ignored", fields);
  // #3975: the object is keyed by the wire key, which is what the record's codec reads.
  assert.deepEqual(ok, { ok: true, value: { "__Host-sid": { kind: "Some", value: "abc" }, "page-size": 20 } });
  // The field's own name is not the key once it is renamed.
  assert.deepEqual(formObject("pageSize=20", fields), { ok: true, value: {} });
  const twice = formObject("page-size=1&page-size=2", fields);
  assert.equal(twice.ok, false);
  assert.equal(twice.ok ? "" : twice.error.kind === "StructuralMismatch" ? twice.error.path : "", "body.page-size");
});

test("cookieObject reads a __Host- cookie into its renamed field", () => {
  const req = new Request("http://x/", { headers: { cookie: "__Host-sid=abc; theme=dark" } });
  assert.deepEqual(cookieObject(req, [R("sid", "__Host-sid")]), { ok: true, value: { "__Host-sid": "abc" } });
});

test("the writers emit a renamed field under its wire key", () => {
  const fields = [R("sid", "__Host-sid", "string", true), R("pageSize", "page-size", "int"), F("q", "string")];
  // The wire form is already keyed by wire key (#3975).
  const wire = { "__Host-sid": { kind: "Some", value: "abc" }, "page-size": 20, q: "x" };
  assert.equal(queryString(wire, fields), "?__Host-sid=abc&page-size=20&q=x");
  assert.equal(cookieString(wire, fields), "__Host-sid=abc; page-size=20; q=x");
  assert.equal(formString(wire, fields), "__Host-sid=abc&page-size=20&q=x");
  // With no fields (every existing caller) the wire form is written as before.
  assert.equal(queryString({ a: 1 }), "?a=1");
});

test("formDecode honours @name and keeps the $-rooted field path", () => {
  const ok = formDecode("page-size=20", [R("pageSize", "page-size", "int")]);
  assert.deepEqual(ok, { tag: "Ok", value: { "page-size": 20 } });
});

test("multipartObject reads a renamed text part and file part, and rejections name the wire key (#3343, #3975)", async () => {
  const fields = [
    { name: "title", wire: "doc-title", kind: "string", list: false, option: false },
    { name: "photo", wire: "photo-file", kind: "file", list: false, option: false },
  ] as const;
  const ok = await multipartObject(
    mp(textPart("doc-title", "hi"), filePart("photo-file", "a.png", "PNG", "image/png")),
    CT,
    fields,
    lim,
  );
  assert.equal(ok.ok, true);
  if (ok.ok) {
    assert.equal((ok.value as Record<string, unknown>)["doc-title"], "hi");
    assert.equal(new TextDecoder().decode((ok.files.photo as { bytes: Uint8Array }).bytes), "PNG");
  }
  // Text where a file is declared: the error names the wire key, as the codec's own paths do.
  const bad = await multipartObject(mp(textPart("photo-file", "oops")), CT, fields, lim);
  assert.equal(bad.ok, false);
  if (!bad.ok) assert.equal((bad.error as { path: string }).path, "body.photo-file");
  // The writer sends each part under its wire name.
  const form = multipartForm({ "doc-title": "hi", "photo-file": { filename: { kind: "None" }, contentType: "image/png", bytes: "UE5H" } }, fields);
  assert.equal(form.get("doc-title"), "hi");
  assert.notEqual(form.get("photo-file"), null);
  assert.equal(form.get("title"), null);
});

// ---- #3380: a streamed `@raw` request body ----

// A request whose body yields `chunks` one pull at a time, recording how many it
// has been asked for (`pulled`) and whether the body was cancelled.
function pullCountedRequest(chunks: Uint8Array[]) {
  const state = { pulled: 0, cancelled: false };
  const body = new ReadableStream<Uint8Array>(
    {
      pull(controller) {
        const next = chunks[state.pulled];
        state.pulled++;
        if (next === undefined) controller.close();
        else controller.enqueue(next);
      },
      cancel() {
        state.cancelled = true;
      },
    },
    { highWaterMark: 0 },
  );
  const request = new Request("https://t.invalid/up", { method: "PUT", body, duplex: "half" } as RequestInit);
  return { request, state };
}

async function drain(stream: AsyncIterable<Uint8Array>): Promise<number[]> {
  const out: number[] = [];
  for await (const chunk of stream) out.push(chunk.byteLength);
  return out;
}

test("requestBodyStream: yields the chunks in order, within the cap", async () => {
  const { request } = pullCountedRequest([new Uint8Array(3), new Uint8Array(5), new Uint8Array(2)]);
  assert.deepEqual(await drain(requestBodyStream(request, 10)), [3, 5, 2]);
});

test("requestBodyStream: a body of exactly the cap is delivered; one byte over faults BodyTooLarge", async () => {
  const exact = pullCountedRequest([new Uint8Array(6), new Uint8Array(4)]);
  assert.deepEqual(await drain(requestBodyStream(exact.request, 10)), [6, 4]);
  const over = pullCountedRequest([new Uint8Array(6), new Uint8Array(5)]);
  await assert.rejects(
    () => drain(requestBodyStream(over.request, 10)),
    (e: unknown) => isBodyTooLarge(e) && e instanceof BodyTooLarge && e.cap === 10,
  );
  assert.equal(over.state.cancelled, true, "the body is cancelled once past the cap");
});

test("requestBodyStream: counts the bytes read, not a declared Content-Length", async () => {
  const { request } = pullCountedRequest([new Uint8Array(8), new Uint8Array(8)]);
  const lying = new Request(request, { headers: { "content-length": "4" } });
  await assert.rejects(() => drain(requestBodyStream(lying, 10)), isBodyTooLarge);
});

test("requestBodyStream: lazy, nothing is read until the first pull, and one chunk per pull", async () => {
  const { request, state } = pullCountedRequest([new Uint8Array(1), new Uint8Array(1), new Uint8Array(1)]);
  const stream = requestBodyStream(request, 100);
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(state.pulled, 0, "constructing the stream reads nothing");
  const iterator = stream[Symbol.asyncIterator]();
  await iterator.next();
  const afterFirst = state.pulled;
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(state.pulled, afterFirst, "no read-ahead while the consumer is not pulling");
  assert.ok(afterFirst <= 1);
});

test("requestBodyStream: stopping early cancels the body; a never-started stream does not touch it", async () => {
  const early = pullCountedRequest([new Uint8Array(1), new Uint8Array(1), new Uint8Array(1)]);
  const iterator = requestBodyStream(early.request, 100)[Symbol.asyncIterator]();
  await iterator.next();
  await iterator.return?.();
  assert.equal(early.state.cancelled, true);
  const never = pullCountedRequest([new Uint8Array(1)]);
  void requestBodyStream(never.request, 100);
  assert.equal(never.state.pulled, 0);
  assert.equal(never.state.cancelled, false);
});

test("requestBodyStream: an empty or absent body is an empty stream; empty chunks are skipped", async () => {
  assert.deepEqual(await drain(requestBodyStream(new Request("https://t.invalid/", { method: "PUT" }), 10)), []);
  const { request } = pullCountedRequest([new Uint8Array(0), new Uint8Array(2), new Uint8Array(0)]);
  assert.deepEqual(await drain(requestBodyStream(request, 10)), [2]);
});

test("requestBodyStream: a source that throws faults the read with its own error and is released", async () => {
  const body = new ReadableStream<Uint8Array>({
    pull(controller) {
      controller.error(new Error("socket reset"));
    },
  });
  const request = new Request("https://t.invalid/up", { method: "PUT", body, duplex: "half" } as RequestInit);
  await assert.rejects(() => drain(requestBodyStream(request, 10)), /socket reset/);
});

test("requestBodyStream: single-pass is the consumer's claim, as for every stream", async () => {
  const { request } = pullCountedRequest([new Uint8Array(1)]);
  const stream = requestBodyStream(request, 10);
  claimStream(stream);
  assert.throws(() => claimStream(stream), /a stream can be read only once/);
});

test("isBodyTooLarge: only the cap error", () => {
  assert.equal(isBodyTooLarge(new BodyTooLarge(5)), true);
  assert.equal(isBodyTooLarge(new Error("x")), false);
  assert.equal(isBodyTooLarge(null), false);
});

test("untilBodyTooLarge: a handler's value, an overrun as tooLarge, any other fault rethrown", async () => {
  assert.deepEqual(await untilBodyTooLarge(Promise.resolve(7)), { tooLarge: false, value: 7 });
  assert.deepEqual(await untilBodyTooLarge(Promise.reject(new BodyTooLarge(3))), { tooLarge: true });
  await assert.rejects(() => untilBodyTooLarge(Promise.reject(new Error("boom"))), /boom/);
});

// #3513 (C): `cf: RequestCf` is read off `request.cf`, keeping what is present and well-shaped.
function requestWithCf(cf: unknown): Request {
  const r = new Request("https://example.com/");
  Object.defineProperty(r, "cf", { value: cf });
  return r;
}

test("cfObject: an absent request.cf is empty", () => {
  assert.deepEqual(cfObject(new Request("https://example.com/")), {});
  assert.deepEqual(cfObject(requestWithCf(null)), {});
});

test("cfObject: strings and the ASN are kept", () => {
  assert.deepEqual(
    cfObject(requestWithCf({ country: "GB", colo: "LHR", asn: 395747, timezone: "Europe/London", unknown: 1 })),
    { country: "GB", colo: "LHR", asn: 395747, timezone: "Europe/London" },
  );
});

test("cfObject: latitude and longitude are numeric strings on the platform", () => {
  assert.deepEqual(cfObject(requestWithCf({ latitude: "30.27130", longitude: "-97.74260" })), {
    latitude: 30.2713,
    longitude: -97.7426,
  });
  assert.deepEqual(cfObject(requestWithCf({ latitude: "north", longitude: "" })), {});
});

test("cfObject: a field of the wrong shape is left out, never a fault", () => {
  assert.deepEqual(cfObject(requestWithCf({ country: 7, colo: null, asn: "1", city: {} })), {});
});

test("cfObject: isEUCountry is \"1\" in the EU and otherwise omitted or false", () => {
  assert.deepEqual(cfObject(requestWithCf({ isEUCountry: "1" })), { isEuCountry: true });
  assert.deepEqual(cfObject(requestWithCf({ isEUCountry: false })), { isEuCountry: false });
  assert.deepEqual(cfObject(requestWithCf({})), {});
});

test("splitHeaderList: splits on commas outside quotes and trims", () => {
  assert.deepEqual(splitHeaderList('a, "b,c", d'), ["a", '"b,c"', "d"]);
  assert.deepEqual(splitHeaderList('W/"x", "y\\",z"'), ['W/"x"', '"y\\",z"']);
  assert.deepEqual(splitHeaderList(" , a ,, b ,"), ["a", "b"]);
  assert.deepEqual(splitHeaderList(""), []);
});

test("headersObject: names match without case, a List splits, others read whole and trimmed", () => {
  const req = new Request("https://x.test/", {
    headers: { "Content-Length": " 42 ", "X-Tag": 'a, "b,c", d', "Date": "Tue, 15 Nov 1994 08:12:31 GMT" },
  });
  const r = headersObject(req, [
    { name: "length", wire: "content-length", kind: "int", list: false, option: false },
    { name: "tag", wire: "X-TAG", kind: "string", list: true, option: false },
    { name: "date", kind: "string", list: false, option: false },
    { name: "key", wire: "idempotency-key", kind: "string", list: false, option: true },
  ]);
  assert.deepEqual(r, {
    ok: true,
    value: { "content-length": 42, "X-TAG": ["a", '"b,c"', "d"], date: "Tue, 15 Nov 1994 08:12:31 GMT" },
  });
});

test("headersObject: an unreadable value passes on as text; a hidden header reads as absent", () => {
  const req = new Request("https://x.test/", { headers: { "content-length": "abc", authorization: "Bearer t" } });
  const spec = [
    { name: "length", wire: "content-length", kind: "int" as const, list: false, option: false },
    { name: "auth", wire: "authorization", kind: "string" as const, list: false, option: true },
  ];
  assert.deepEqual(headersObject(req, spec), { ok: true, value: { "content-length": "abc", authorization: { kind: "Some", value: "Bearer t" } } });
  assert.deepEqual(headersObject(req, spec, ["Authorization"]), { ok: true, value: { "content-length": "abc" } });
});

test("headerPairs: a record's wire form becomes header lines; a list joins; an enum is its name", () => {
  assert.deepEqual(
    headerPairs(
      { "content-length": 42, tag: ["a", "b"], key: { kind: "Some", value: "k" }, none: { kind: "None" }, s: { kind: "Open" } },
      [{ name: "length", wire: "content-length", kind: "int", list: false, option: false }],
    ),
    { "content-length": "42", tag: "a, b", key: "k", s: "Open" },
  );
  assert.deepEqual(headerPairs({}, []), {});
});

test("applyChallenge: a 401 gets one challenge line each; others are untouched", () => {
  const req = new Request("https://x.test/");
  const res = applyChallenge(new Response(null, { status: 401 }), req, [
    'Bearer realm="Shop"',
    'Bynk-Cookie realm="Shop"',
  ]);
  assert.deepEqual(res.headers.get("www-authenticate"), 'Bearer realm="Shop", Bynk-Cookie realm="Shop"');
  const ok = applyChallenge(new Response("ok"), req, ['Bearer realm="Shop"']);
  assert.equal(ok.headers.has("www-authenticate"), false);
});

test("applyChallenge: invalid_token only when a bearer token was presented", () => {
  const bare = applyChallenge(new Response(null, { status: 401 }), new Request("https://x.test/"), [
    'Bearer realm="Shop"',
    'Bynk-Signature realm="Shop", header="x-sig"',
  ]);
  assert.match(bare.headers.get("www-authenticate")!, /^Bearer realm="Shop", Bynk-Signature/);
  assert.doesNotMatch(bare.headers.get("www-authenticate")!, /error=/);
  const bad = applyChallenge(
    new Response(null, { status: 401 }),
    new Request("https://x.test/", { headers: { authorization: "Bearer abc" } }),
    ['Bearer realm="Shop"', 'Bynk-Cookie realm="Shop"'],
  );
  assert.equal(
    bad.headers.get("www-authenticate"),
    'Bearer realm="Shop", error="invalid_token", Bynk-Cookie realm="Shop"',
  );
});

test("applyChallenge: keeps a challenge the response already has", () => {
  const res = applyChallenge(
    new Response(null, { status: 401, headers: { "www-authenticate": "Custom" } }),
    new Request("https://x.test/"),
    ['Bearer realm="Shop"'],
  );
  assert.equal(res.headers.get("www-authenticate"), "Custom");
});

test("applyCors: exposes the headers Bynk writes for a client, on every allowed response (#3925)", () => {
  const res = applyCors(
    applyChallenge(new Response(null, { status: 401 }), new Request("https://x.test/"), ['Bearer realm="S"']),
    listPolicy,
    "https://app.example.com",
  );
  assert.equal(res.headers.get("access-control-expose-headers"), "WWW-Authenticate, Retry-After, Location, ETag");
  // Not only a 401: a 200 exposes the same set.
  const ok = applyCors(new Response("x"), listPolicy, "https://app.example.com");
  assert.equal(ok.headers.get("access-control-expose-headers"), "WWW-Authenticate, Retry-After, Location, ETag");
});

test("applyCors: the author's expose names follow the automatic set; a wildcard is `*` (#3925)", () => {
  const named = applyCors(new Response("x"), { ...listPolicy, exposeHeaders: ["WWW-Authenticate", "X-Request-Id"] }, "https://app.example.com");
  assert.equal(named.headers.get("access-control-expose-headers"), "WWW-Authenticate, X-Request-Id");
  const star = applyCors(new Response("x"), wildcardPolicy, "https://anywhere.example");
  assert.equal(star.headers.get("access-control-expose-headers"), "*");
});

test("applyCors: an origin off the list gets no expose header either (#3925)", () => {
  const res = applyCors(new Response("x"), listPolicy, "https://evil.example");
  assert.equal(res.headers.get("access-control-expose-headers"), null);
});

test("privateByDefault: says private unless a Cache-Control is already set", () => {
  assert.equal(privateByDefault(httpResultToResponse(HttpResult.Ok(1), id)).headers.get("cache-control"), "private");
  const cached = applyCache(httpResultToResponse(HttpResult.Ok(1), id), 60, "public");
  assert.equal(privateByDefault(cached).headers.get("cache-control"), "public, max-age=60");
  assert.equal(privateByDefault(noStore(httpResultToResponse(HttpResult.Ok(1), id))).headers.get("cache-control"), "no-store");
});

test("headersObject: a SignedCookie's session cookie is hidden from a cookie field", () => {
  const req = new Request("https://x.test/", { headers: { cookie: "sid=secret; theme=dark" } });
  const spec = [{ name: "cookie", kind: "string" as const, list: false, option: true }];
  assert.deepEqual(headersObject(req, spec), { ok: true, value: { cookie: { kind: "Some", value: "sid=secret; theme=dark" } } });
  assert.deepEqual(headersObject(req, spec, undefined, "sid"), {
    ok: true,
    value: { cookie: { kind: "Some", value: "theme=dark" } },
  });
  const only = new Request("https://x.test/", { headers: { cookie: "sid=secret" } });
  assert.deepEqual(headersObject(only, spec, undefined, "sid"), { ok: true, value: {} });
});

test("headerPairs: repeated Wire lines combine; a list item with a comma or quote is refused", () => {
  assert.deepEqual(headerPairs("X-Tag: a\nx-tag: b\nno colon\nHost: h"), { "x-tag": "a, b", host: "h" });
  assert.throws(
    () => headerPairs({ tags: ["a,b"] }, [{ name: "tags", kind: "string", list: true, option: false }]),
    /does not survive/,
  );
  assert.throws(() => headerPairs({ tags: ['say "x"'] }), /does not survive/);
  // A non-list value may hold a comma (a `Date`).
  assert.deepEqual(headerPairs({ date: "Tue, 15 Nov 1994" }), { date: "Tue, 15 Nov 1994" });
});

test("rateLimitAllows: counts by CF-Connecting-IP, and shares `unknown` without one (#3926)", async () => {
  const seen: string[] = [];
  const limiter = {
    async limit({ key }: { key: string }) {
      seen.push(key);
      return { success: key !== "9.9.9.9" };
    },
  };
  const from = (ip?: string) => new Request("https://x.test/", ip ? { headers: { "cf-connecting-ip": ip } } : {});
  assert.equal(await rateLimitAllows(limiter, from("1.2.3.4")), true);
  assert.equal(await rateLimitAllows(limiter, from("9.9.9.9")), false);
  assert.equal(await rateLimitAllows(limiter, from()), true);
  assert.deepEqual(seen, ["1.2.3.4", "9.9.9.9", "unknown"]);
});

test("rateLimitedResponse: a 429 with Retry-After and the RateLimited rejection (#3926)", async () => {
  const res = rateLimitedResponse(60);
  assert.equal(res.status, 429);
  assert.equal(res.headers.get("retry-after"), "60");
  const body = (await res.json()) as { kind: string; details: string };
  assert.equal(body.kind, "RateLimited");
  assert.match(body.details, /60 seconds/);
});

test("responseToHttpOutcome: the router's 429 is Rejected(RateLimited); a handler's TooManyRequests stays Handled (#3926)", async () => {
  const deser = (v: JsonValue) => ({ tag: "Ok", value: v }) as never;
  const routed = await responseToHttpOutcome(rateLimitedResponse(10), deser);
  assert.equal(routed.tag, "Rejected");
  assert.equal((routed as { value: { tag: string } }).value.tag, "RateLimited");
  const handled = await responseToHttpOutcome(
    new Response(JSON.stringify({ error: "slow down" }), { status: 429, headers: { "content-type": "application/json" } }),
    deser,
  );
  assert.equal(handled.tag, "Handled");
});

test("problemRejection: the 429 keeps Retry-After and becomes problem details of type rate-limited (#3926)", async () => {
  const res = await problemRejection(rateLimitedResponse(60));
  assert.equal(res.status, 429);
  assert.equal(res.headers.get("retry-after"), "60");
  assert.equal(res.headers.get("content-type"), "application/problem+json");
  const body = (await res.json()) as Record<string, unknown>;
  assert.equal(body.type, "https://bynk-lang.org/problems/rate-limited");
  assert.equal(body.title, "Too Many Requests");
  assert.equal(body.kind, "RateLimited");
  assert.match(String(body.detail), /60 seconds/);
});

test("renderRejection: `on rejected` receives RateLimited(detail) and its RawError keeps Retry-After (#3926)", async () => {
  const seen: { tag: string; detail: string }[] = [];
  const hook = async (why: { tag: string; detail: string }) => {
    seen.push(why);
    return HttpResult.RawError(429, new TextEncoder().encode("slow down"), "text/plain");
  };
  const res = await renderRejection(rateLimitedResponse(60), hook as never);
  assert.equal(seen.length, 1);
  assert.equal(seen[0].tag, "RateLimited");
  assert.match(seen[0].detail, /60 seconds/);
  assert.equal(res.status, 429);
  assert.equal(res.headers.get("retry-after"), "60");
  assert.equal(res.headers.get("content-type"), "text/plain");
  assert.equal(await res.text(), "slow down");
});

test("a rate-limited 429 stamped with the CORS policy carries the grant and Retry-After (#3926)", async () => {
  const res = applyCors(rateLimitedResponse(10), listPolicy, "https://app.example.com");
  assert.equal(res.status, 429);
  assert.equal(res.headers.get("access-control-allow-origin"), "https://app.example.com");
  assert.equal(res.headers.get("retry-after"), "10");
});

test("rateLimitAllowsKey: counts by the key it is given, the verified caller (#3926)", async () => {
  const seen: string[] = [];
  const limiter = {
    async limit({ key }: { key: string }) {
      seen.push(key);
      return { success: key !== "bob" };
    },
  };
  assert.equal(await rateLimitAllowsKey(limiter, "ada"), true);
  assert.equal(await rateLimitAllowsKey(limiter, "bob"), false);
  assert.deepEqual(seen, ["ada", "bob"]);
});

// #4466: the handler's own validator on a 206 or 304, and the router's `If-Range` safety net.
function partial(): ReturnType<typeof HttpResult.PartialContent> {
  return HttpResult.PartialContent(partialBody(), "text/plain", { start: 3, end: 8, total: someRange(12) });
}

test("etag and lastModified reach a PartialContent and a NotModified", () => {
  const r = httpResultToResponse(withLastModified(withETag(partial(), '"v2"'), 784111777000), id);
  assert.equal(r.status, 206);
  assert.equal(r.headers.get("etag"), '"v2"');
  assert.equal(r.headers.get("last-modified"), "Sun, 06 Nov 1994 08:49:37 GMT");
  const n = httpResultToResponse(withETag(HttpResult.NotModified, 'W/"v2"'), id);
  assert.equal(n.status, 304);
  assert.equal(n.headers.get("etag"), 'W/"v2"');
});

test("etag refuses a value that is not an entity tag, and lastModified a non-finite time", () => {
  assert.throws(() => withETag(partial(), "v2"), /is not an entity tag/);
  assert.throws(() => withETag(partial(), '"a"b"'), /is not an entity tag/);
  assert.throws(() => withLastModified(partial(), Number.NaN), /outside the years an HTTP-date can write/);
  assert.throws(() => withLastModified(partial(), 9e15), /outside the years/);
  assert.throws(() => withLastModified(partial(), -62_167_219_200_001), /outside the years/);
});

function rangeRequest(ifRange?: string): Request {
  return new Request("https://x/f", { headers: ifRange === undefined ? { range: "bytes=3-8" } : { range: "bytes=3-8", "if-range": ifRange } });
}

test("ifRangeGuard: a 206 with no If-Range passes, and a matching strong tag or date passes", () => {
  const res = () => httpResultToResponse(withLastModified(withETag(partial(), '"v2"'), 784111777000), id);
  assert.equal(ifRangeGuard(res(), rangeRequest()).status, 206);
  assert.equal(ifRangeGuard(res(), rangeRequest('"v2"')).status, 206);
  assert.equal(ifRangeGuard(res(), rangeRequest("Sun, 06 Nov 1994 08:49:37 GMT")).status, 206);
});

test("ifRangeGuard: a stale, weak or missing validator is a fault, never a 206", () => {
  const withTag = () => httpResultToResponse(withETag(partial(), '"v2"'), id);
  assert.throws(() => ifRangeGuard(withTag(), rangeRequest('"v1"')), /PartialContent for a stale If-Range: check ifRangeHolds/);
  assert.throws(() => ifRangeGuard(withTag(), rangeRequest('W/"v2"')), /stale If-Range/);
  assert.throws(() => ifRangeGuard(withTag(), rangeRequest("Sun, 06 Nov 1994 08:49:37 GMT")), /stale If-Range/);
  const weak = httpResultToResponse(withETag(partial(), 'W/"v2"'), id);
  assert.throws(() => ifRangeGuard(weak, rangeRequest('W/"v2"')), /stale If-Range/);
  assert.throws(() => ifRangeGuard(httpResultToResponse(partial(), id), rangeRequest('"v2"')), /carries no validator/);
});

test("ifRangeGuard: only a 206 is guarded", () => {
  const ok = httpResultToResponse(HttpResult.NotModified, id);
  assert.equal(ifRangeGuard(ok, rangeRequest('"v1"')).status, 304);
});

test("notModifiedIfMatch: a matching If-None-Match is a 304 before a stale If-Range is judged", () => {
  const res = httpResultToResponse(withETag(partial(), '"v2"'), id);
  const req = new Request("https://x/f", { headers: { range: "bytes=3-8", "if-none-match": '"v2"', "if-range": '"v1"' } });
  assert.equal(notModifiedIfMatch(res, req).status, 304);
  const stale = httpResultToResponse(withETag(partial(), '"v2"'), id);
  const noMatch = new Request("https://x/f", { headers: { range: "bytes=3-8", "if-none-match": '"v9"', "if-range": '"v1"' } });
  assert.throws(() => notModifiedIfMatch(stale, noMatch), /stale If-Range/);
});

// #3975: a payload-less sum's wire form names its variant under the sum's `@discriminator`, so the
// test drivers read the name off whatever key that is.
test("queryString: an enum's variant name is read under any discriminator", () => {
  assert.equal(queryString({ plan: { type: "pro" } } as unknown as JsonValue), "?plan=pro");
  assert.equal(queryString({ plan: { kind: "Pro" } } as unknown as JsonValue), "?plan=Pro");
});

test("cookieValue: an enum is written under its wire name when a variant has one", () => {
  assert.equal(cookieValue("enum", { tag: "Dark" }, { Dark: "dark" }), "dark");
  assert.equal(cookieValue("enum", { tag: "Light" }, { Dark: "dark" }), "Light");
  assert.equal(cookieValue("enum", { tag: "Dark" }), "Dark");
});

test("logAnswered: a 500 is logged by its route, and every answer is returned as it was", () => {
  const logged: unknown[][] = [];
  const original = globalThis.console.error;
  globalThis.console.error = (...args: unknown[]) => {
    logged.push(args);
  };
  try {
    for (const status of [200, 404, 500, 502, 503]) {
      const response = new Response("SECRET", { status });
      assert.equal(logAnswered("shop.api", "GET /orders/:id", response), response);
      assert.equal(response.bodyUsed, false);
    }
  } finally {
    globalThis.console.error = original;
  }
  assert.deepEqual(logged, [["shop.api GET /orders/:id answered 500"]]);
});
