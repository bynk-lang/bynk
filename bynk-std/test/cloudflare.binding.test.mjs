// `cloudflare.binding`: the `bynk.cloudflare` adapter's `WorkersKv` binding,
// tested against a KV namespace fake (standard-library S2, #1952), its
// `WorkersService` (interop I5, #1972) against a Service Binding fake, and its
// `WorkersR2` (standard-library P5, #2323; streams and multipart, P5b, #2626)
// against an R2 bucket fake, and its
// `WorkersRateLimit` (standard-library P3, #2342) against a rate limiter fake,
// `WorkersQueue` (standard-library P2, #2578) against a queue producer fake,
// `WorkersAnalytics` (standard-library P3b, #2582) against a dataset fake,
// `WorkersD1` (standard-library P4a, #2602) against a database fake,
// `WorkersEdgeCache` (L7, #2414) against an execution context fake, and
// `WorkersVersion` (#3300) against a Version metadata fake, and
// `WorkersAi` (#3478) against a Workers AI binding fake, and
// `WorkersImages` (#3515) against an Images binding fake, and
// `WorkersVectorize` (#3479) against a Vectorize index fake, and
// `WorkersAiSearch` (#3480) against an AI Search instance fake, and
// `WorkersStoredSecret` (#3301) against a Secrets Store secret fake, and
// `WorkersEmail` (#3302) against a `send_email` binding fake, and
// `WorkersPostgres` (Hyperdrive H1, #3318) against a driver-executor fake (the
// driver seam itself, with the `prepare: true` guard, is tested in the runtime),
// and `WorkersMySql` (Hyperdrive H5, #3322) against the same kind of fake.
//
// The fake follows Cloudflare's documented `KVNamespace` contract, not the
// binding: `get` resolves `null` for an absent key; `list` returns keys in
// lexicographic order, at most `limit` per page (1000 by default), with
// `list_complete: false` and a `cursor` while more remain, and no cursor on
// the last page; `put` takes `{ expirationTtl }` in seconds. Pages are small
// here so that draining several of them is exercised. Whether the fake matches
// the platform is what `bynk-tests/tests/binding_workerd.rs` checks, on `workerd`.

import { test } from "node:test";
import net from "node:net";
import { Readable, Writable } from "node:stream";
import assert from "node:assert/strict";
import { WorkersAi, WorkersAiSearch, WorkersImages, WorkersAnalytics, WorkersAnalyticsSql, WorkersContainer, WorkersD1, WorkersEdgeCache, WorkersEmail, WorkersKv, WorkersMtls, WorkersMySql, WorkersPostgres, WorkersQueue, WorkersR2, WorkersRateLimit, WorkersService, WorkersStoredSecret, WorkersTcp, WorkersVectorize, WorkersVersion } from "./bynk/cloudflare.binding.js";
import { Method, FetchError, Secret } from "./bynk.js";
import { __makeIntegrationAi, __makeIntegrationAiSearch, __makeIntegrationAnalyticsSql, __makeIntegrationContainer, __makeIntegrationHyperdrive, __makeIntegrationImages, __makeIntegrationMtls, __makeIntegrationSecretsStoreSecret } from "./__bynk_runtime/testing/bindings.js";
import { verifyQueueMessage } from "./__bynk_runtime/queue_signing.js";
import { Some, None } from "./__bynk_runtime/result.js";

function fakeKv(pageSize = 2) {
  // Values are text or bytes, as KV stores them; `meta` and `expiry` sit
  // beside them (P1, #2590), and `reads` records each read's options.
  const entries = new Map();
  const meta = new Map();
  const expiry = new Map();
  const puts = [];
  const reads = [];
  const bytesOf = (v) => (typeof v === "string" ? new TextEncoder().encode(v) : new Uint8Array(v));
  return {
    entries,
    meta,
    puts,
    reads,
    async get(key, type) {
      reads.push({ key, type });
      if (!entries.has(key)) return null;
      const v = entries.get(key);
      if (type === "arrayBuffer") return bytesOf(v).slice().buffer;
      return typeof v === "string" ? v : new TextDecoder().decode(v);
    },
    async getWithMetadata(key, options) {
      reads.push({ key, options });
      if (!entries.has(key)) return { value: null, metadata: null };
      const v = entries.get(key);
      return { value: typeof v === "string" ? v : new TextDecoder().decode(v), metadata: meta.get(key) ?? null };
    },
    async put(key, value, options) {
      puts.push({ key, value, options });
      entries.set(key, value);
      if (options?.metadata !== undefined) meta.set(key, options.metadata);
      if (options?.expiration !== undefined) expiry.set(key, options.expiration);
    },
    async delete(key) {
      entries.delete(key);
    },
    async list({ prefix, cursor, limit } = {}) {
      const keys = [...entries.keys()].filter((k) => !prefix || k.startsWith(prefix)).sort();
      const start = cursor === undefined ? 0 : Number(cursor);
      const size = Math.min(limit ?? 1000, pageSize);
      const page = keys.slice(start, start + size).map((name) => ({
        name,
        ...(expiry.has(name) ? { expiration: expiry.get(name) } : {}),
        ...(meta.has(name) ? { metadata: meta.get(name) } : {}),
      }));
      const next = start + size;
      return next < keys.length
        ? { keys: page, list_complete: false, cursor: String(next) }
        : { keys: page, list_complete: true };
    },
  };
}

const t = (claim, fn) => test(`cloudflare.binding ${claim}`, fn);

t("WorkersKv.get: an absent key is None, a present one Some", async () => {
  const kv = fakeKv();
  kv.entries.set("present", "v");
  const store = new WorkersKv({ KV: kv });
  assert.deepEqual(await store.get("absent"), None);
  assert.deepEqual(await store.get("present"), Some("v"));
});

t("WorkersKv.put: stores the value with no expiry option", async () => {
  const kv = fakeKv();
  const store = new WorkersKv({ KV: kv });
  await store.put("k", "v1");
  await store.put("k", "v2");
  assert.deepEqual(await store.get("k"), Some("v2"));
  assert.equal(kv.puts.length, 2);
  assert.equal(kv.puts[1].options, undefined);
});

t("WorkersKv.putTtl: passes the TTL, a Duration, as expirationTtl whole seconds rounding towards zero", async () => {
  const kv = fakeKv();
  const store = new WorkersKv({ KV: kv });
  await store.putTtl("k", "v", 120_000);
  await store.putTtl("k2", "v", 120_900);
  assert.deepEqual(kv.puts, [
    { key: "k", value: "v", options: { expirationTtl: 120 } },
    { key: "k2", value: "v", options: { expirationTtl: 120 } },
  ]);
  assert.deepEqual(await store.get("k"), Some("v"));
});

t("WorkersKv.delete: removes the key, and deleting an absent key is not an error", async () => {
  const kv = fakeKv();
  kv.entries.set("k", "v");
  const store = new WorkersKv({ KV: kv });
  await store.delete("k");
  assert.deepEqual(await store.get("k"), None);
  await store.delete("never-there");
});

t("WorkersKv.list: drains every page, filtered by prefix, in key order", async () => {
  const kv = fakeKv(2);
  for (const k of ["user:3", "user:1", "order:1", "user:2", "user:5", "user:4"]) {
    kv.entries.set(k, "x");
  }
  const store = new WorkersKv({ KV: kv });
  assert.deepEqual(await store.list(Some("user:")), ["user:1", "user:2", "user:3", "user:4", "user:5"]);
  assert.deepEqual(await store.list(None), ["order:1", "user:1", "user:2", "user:3", "user:4", "user:5"]);
  assert.deepEqual(await store.list(Some("nothing:")), []);
});

t("WorkersKv.get: without an env.KV binding, says so rather than answering", async () => {
  await assert.rejects(new WorkersKv({}).get("k"), /requires a KV namespace binding \(env\.KV\)/);
  await assert.rejects(new WorkersKv().get("k"), /env\.KV/);
});

// S4a (#1966): a derived capability's instance (`capability Sessions = Kv`)
// reads its own binding, named at construction; the bare `Kv` keeps `KV`.
t("WorkersKv: a named binding reads env[binding], apart from KV", async () => {
  const bare = fakeKv();
  const sessions = fakeKv();
  const env = { KV: bare, KV_SESSIONS: sessions };
  await new WorkersKv(env, "KV_SESSIONS").put("k", "instance");
  await new WorkersKv(env).put("k", "bare");
  assert.deepEqual(await new WorkersKv(env, "KV_SESSIONS").get("k"), Some("instance"));
  assert.deepEqual(await new WorkersKv(env).get("k"), Some("bare"));
  assert.equal(sessions.entries.get("k"), "instance");
  assert.equal(bare.entries.get("k"), "bare");
});

t("WorkersKv: a missing named binding names it", async () => {
  await assert.rejects(
    new WorkersKv({ KV: fakeKv() }, "KV_SESSIONS").get("k"),
    /requires a KV namespace binding \(env\.KV_SESSIONS\)/,
  );
});

// Interop I5 (#1972): a Service Binding fake following Cloudflare's
// `Fetcher` contract as the generated `Env` types it: `fetch(request)` with
// one `Request`, answering a `Response`. Records what it was sent.
function fakeService(answer = () => new Response("ok", { status: 200 })) {
  const sent = [];
  return {
    sent,
    async fetch(request) {
      sent.push({
        method: request.method,
        url: request.url,
        headers: Object.fromEntries(request.headers),
        body: request.body === null ? null : await request.text(),
      });
      return answer(request);
    },
  };
}

const serviceRequest = (overrides = {}) => ({
  method: Method.Get,
  url: "https://legacy-billing/charge",
  contentType: None,
  authorization: None,
  headers: new Map(),
  body: None,
  ...overrides,
});

t("WorkersService.send: sends over env[binding], not the network, and reads the response", async () => {
  const billing = fakeService(() => new Response("charged", { status: 201, headers: { etag: "v1" } }));
  const globalFetch = globalThis.fetch;
  globalThis.fetch = () => {
    throw new Error("the global fetch must not be used");
  };
  try {
    // The deployment's call secret (#2004) is on `env` beside the binding, and
    // must never travel to a Worker outside the project.
    const env = { SERVICE_BILLING: billing, BYNK_CALL_SECRET: "deployment-secret" };
    const res = await new WorkersService(env, "SERVICE_BILLING").send(
      serviceRequest({ method: Method.Post, contentType: Some("text/plain"), body: Some("a") }),
    );
    assert.equal(res.tag, "Ok");
    assert.equal(res.value.status, 201);
    assert.equal(res.value.body, "charged");
    assert.equal(res.value.headers.get("etag"), "v1");
  } finally {
    globalThis.fetch = globalFetch;
  }
  assert.equal(billing.sent.length, 1);
  assert.equal(billing.sent[0].method, "POST");
  assert.equal(billing.sent[0].url, "https://legacy-billing/charge");
  assert.equal(billing.sent[0].headers["content-type"], "text/plain");
  assert.equal(billing.sent[0].body, "a");
  assert.equal(billing.sent[0].headers["x-bynk-call-secret"], undefined);
  assert.ok(!JSON.stringify(billing.sent[0]).includes("deployment-secret"));
});

t("WorkersService.send: a status the Worker returns, 5xx included, is Ok", async () => {
  const billing = fakeService(() => new Response("down", { status: 503 }));
  const res = await new WorkersService({ SERVICE_BILLING: billing }, "SERVICE_BILLING").send(serviceRequest());
  assert.equal(res.tag, "Ok");
  assert.equal(res.value.status, 503);
});

t("WorkersService.send: a refused header is Err(InvalidHeader), and nothing is sent", async () => {
  const billing = fakeService();
  const res = await new WorkersService({ SERVICE_BILLING: billing }, "SERVICE_BILLING").send(
    serviceRequest({ headers: new Map([["host", "elsewhere"]]) }),
  );
  assert.deepEqual(res, { tag: "Err", error: FetchError.InvalidHeader });
  assert.equal(billing.sent.length, 0);
});

t("WorkersService.send: a call the binding fails is Err(Network)", async () => {
  const billing = {
    async fetch() {
      throw new TypeError("internal error");
    },
  };
  const res = await new WorkersService({ SERVICE_BILLING: billing }, "SERVICE_BILLING").send(serviceRequest());
  assert.deepEqual(res, { tag: "Err", error: FetchError.Network });
});

t("WorkersService.send: each instance reads its own binding", async () => {
  const billing = fakeService();
  const ledger = fakeService();
  const env = { SERVICE_BILLING: billing, SERVICE_LEDGER: ledger };
  await new WorkersService(env, "SERVICE_LEDGER").send(serviceRequest());
  assert.equal(billing.sent.length, 0);
  assert.equal(ledger.sent.length, 1);
});

t("WorkersService.send: a missing binding names it", async () => {
  await assert.rejects(
    new WorkersService({}, "SERVICE_BILLING").send(serviceRequest()),
    /requires a Service Binding \(env\.SERVICE_BILLING\)/,
  );
});

// #3513 A: `WorkersMtls`, against a certificate-binding fake (a `Fetcher`). `send` is `Fetch.send`'s
// over the binding's `fetch`, so the same request and response rules hold, and the call goes
// through the binding, which is what presents the certificate.
const mtlsRequest = (overrides = {}) => serviceRequest({ url: "https://orders.acme.example/v1/orders", ...overrides });

t("WorkersMtls.send: sends over env[binding], not the network, and reads the response", async () => {
  const cert = fakeService(() => new Response("[]", { status: 200, headers: { etag: "v1" } }));
  const globalFetch = globalThis.fetch;
  globalThis.fetch = () => {
    throw new Error("the global fetch must not be used");
  };
  try {
    const res = await new WorkersMtls({ MTLS_BACKEND: cert }, "MTLS_BACKEND").send(mtlsRequest());
    assert.equal(res.tag, "Ok");
    assert.equal(res.value.status, 200);
    assert.equal(res.value.body, "[]");
    assert.equal(res.value.headers.get("etag"), "v1");
  } finally {
    globalThis.fetch = globalFetch;
  }
  assert.equal(cert.sent.length, 1);
  assert.equal(cert.sent[0].url, "https://orders.acme.example/v1/orders");
});

t("WorkersMtls.send: a status the origin returns, 5xx included, is Ok", async () => {
  const cert = fakeService(() => new Response("down", { status: 503 }));
  const res = await new WorkersMtls({ MTLS_BACKEND: cert }, "MTLS_BACKEND").send(mtlsRequest());
  assert.equal(res.tag, "Ok");
  assert.equal(res.value.status, 503);
});

t("WorkersMtls.send: a refused header is Err(InvalidHeader), and nothing is sent", async () => {
  const cert = fakeService();
  const res = await new WorkersMtls({ MTLS_BACKEND: cert }, "MTLS_BACKEND").send(
    mtlsRequest({ headers: new Map([["host", "elsewhere"]]) }),
  );
  assert.deepEqual(res, { tag: "Err", error: FetchError.InvalidHeader });
  assert.equal(cert.sent.length, 0);
});

t("WorkersMtls.send: a call the binding fails, a refused handshake included, is Err(Network)", async () => {
  const cert = {
    async fetch() {
      throw new TypeError("peer did not return a certificate");
    },
  };
  const res = await new WorkersMtls({ MTLS_BACKEND: cert }, "MTLS_BACKEND").send(mtlsRequest());
  assert.deepEqual(res, { tag: "Err", error: FetchError.Network });
});

t("WorkersMtls.send: each instance reads its own binding", async () => {
  const a = fakeService();
  const b = fakeService();
  await new WorkersMtls({ MTLS_A: a, MTLS_B: b }, "MTLS_B").send(mtlsRequest());
  assert.equal(a.sent.length, 0);
  assert.equal(b.sent.length, 1);
});

t("WorkersMtls.receiveBytes: reads the response body as bytes, over the binding", async () => {
  const cert = fakeService(() => new Response(new Uint8Array([0, 255, 7]), { status: 200 }));
  const res = await new WorkersMtls({ MTLS_BACKEND: cert }, "MTLS_BACKEND").receiveBytes(mtlsRequest());
  assert.equal(res.tag, "Ok");
  assert.deepEqual([...res.value.body], [0, 255, 7]);
  assert.equal(cert.sent.length, 1);
});

t("WorkersMtls.sendBytes: sends a Bytes body over the binding", async () => {
  const cert = fakeService(() => new Response("ok", { status: 200 }));
  const res = await new WorkersMtls({ MTLS_BACKEND: cert }, "MTLS_BACKEND").sendBytes(
    mtlsRequest({ method: Method.Post }),
    new Uint8Array([1, 2, 3]),
  );
  assert.equal(res.tag, "Ok");
  assert.equal(cert.sent[0].method, "POST");
  assert.equal(cert.sent[0].body, "\u0001\u0002\u0003");
});

t("WorkersMtls.sendBytes: a refused header is Err(InvalidHeader), and nothing is sent", async () => {
  const cert = fakeService();
  const res = await new WorkersMtls({ MTLS_BACKEND: cert }, "MTLS_BACKEND").sendBytes(
    mtlsRequest({ method: Method.Post, headers: new Map([["host", "elsewhere"]]) }),
    new Uint8Array([1]),
  );
  assert.deepEqual(res, { tag: "Err", error: FetchError.InvalidHeader });
  assert.equal(cert.sent.length, 0);
});

t("WorkersMtls.send: a dev notice names no price, and is silenced by the acknowledgement", async () => {
  const warned = [];
  const warn = console.warn;
  console.warn = (m) => warned.push(m);
  try {
    const cert = fakeService();
    const dev = { MTLS_BACKEND: cert, BYNK_DEV: "1" };
    await new WorkersMtls(dev, "MTLS_BACKEND").send(mtlsRequest());
    await new WorkersMtls(dev, "MTLS_BACKEND").send(mtlsRequest());
    assert.equal(warned.length, 1, "once");
    assert.match(warned[0], /mTLS certificate binding has no local simulation/);
    assert.match(warned[0], /mtls = "allow" under \[dev\]/);
    assert.doesNotMatch(warned[0], /charge|price|pricing|\$/i);
  } finally {
    console.warn = warn;
  }
});

t("WorkersMtls.send: a missing binding names it", async () => {
  await assert.rejects(
    new WorkersMtls({}, "MTLS_BACKEND").send(mtlsRequest()),
    /requires an mTLS certificate binding \(env\.MTLS_BACKEND\)/,
  );
});

// #3513 B: `WorkersAnalyticsSql`, against a fake of the documented binding: `query({query, params})`
// resolves `{data, rows, statistics: {elapsed_ms, rows_read, bytes_read}}`, and a failure throws an
// error carrying a boolean `retryable`.
function fakeAnalyticsSql(answer) {
  const calls = [];
  return {
    calls,
    async query(arg) {
      calls.push(arg);
      return answer ? answer(arg) : { data: [{ n: 3 }], rows: 1, statistics: { elapsed_ms: 4, rows_read: 10, bytes_read: 80 } };
    },
  };
}
const sqlEnv = (b, extra = {}) => ({ CF_ANALYTICS_SQL: b, ...extra });
const sqlOf = (b, extra) => new WorkersAnalyticsSql(sqlEnv(b, extra));
const failing = (message, retryable) => () => {
  throw Object.assign(new Error(message), { retryable });
};

t("WorkersAnalyticsSql.query: sends the query and positional params, and reads the documented reply", async () => {
  const b = fakeAnalyticsSql();
  const res = await sqlOf(b).query("events.analyticsEngine.signups", "SELECT count() AS n FROM events.analyticsEngine.signups WHERE blob1 = $1", [
    { tag: "Text", value: "uk" },
  ]);
  assert.deepEqual(b.calls, [
    { query: "SELECT count() AS n FROM events.analyticsEngine.signups WHERE blob1 = $1", params: ["uk"] },
  ]);
  assert.equal(res.tag, "Ok");
  assert.deepEqual(JSON.parse(res.value.data), [{ n: 3 }]);
  assert.equal(res.value.rows, 1);
  assert.deepEqual(res.value.statistics, { elapsedMs: 4, rowsRead: 10, bytesRead: 80 });
});

t("WorkersAnalyticsSql.query: maps Null, Integer, Real, Text and Boolean parameters", async () => {
  const b = fakeAnalyticsSql();
  await sqlOf(b).query("events.analyticsEngine.signups", "SELECT 1", [
    { tag: "Null" },
    { tag: "Integer", value: 7 },
    { tag: "Real", value: 1.5 },
    { tag: "Text", value: "x" },
    { tag: "Boolean", value: true },
  ]);
  assert.deepEqual(b.calls[0].params, [null, 7, 1.5, "x", true]);
});

t("WorkersAnalyticsSql.query: a Blob parameter is SqlRejected, naming it, and nothing is sent", async () => {
  const b = fakeAnalyticsSql();
  const res = await sqlOf(b).query("events.analyticsEngine.signups", "SELECT $1", [{ tag: "Text", value: "a" }, { tag: "Blob", value: new Uint8Array([1]) }]);
  assert.equal(res.tag, "Err");
  assert.equal(res.error.tag, "SqlRejected");
  assert.match(res.error.message, /parameter \$2 is a Blob/);
  assert.equal(b.calls.length, 0);
});

t("WorkersAnalyticsSql.query: an unsafe Integer or non-finite Real is SqlRejected", async () => {
  const b = fakeAnalyticsSql();
  const big = await sqlOf(b).query("events.analyticsEngine.signups", "SELECT $1", [{ tag: "Integer", value: 2 ** 60 }]);
  assert.equal(big.error.tag, "SqlRejected");
  const nan = await sqlOf(b).query("events.analyticsEngine.signups", "SELECT $1", [{ tag: "Real", value: Number.NaN }]);
  assert.equal(nan.error.tag, "SqlRejected");
  assert.equal(b.calls.length, 0);
});

t("WorkersAnalyticsSql.query: a retryable failure is SqlRetryable, any other is SqlRejected", async () => {
  const retry = await sqlOf(fakeAnalyticsSql(failing("busy", true))).query("events.analyticsEngine.signups", "SELECT 1", []);
  assert.deepEqual(retry, { tag: "Err", error: { tag: "SqlRetryable", message: "busy" } });
  const bad = await sqlOf(fakeAnalyticsSql(failing("syntax error", false))).query("events.analyticsEngine.signups", "SELECT", []);
  assert.deepEqual(bad, { tag: "Err", error: { tag: "SqlRejected", message: "syntax error" } });
  const bare = await sqlOf(fakeAnalyticsSql(failing("no flag", undefined))).query("events.analyticsEngine.signups", "SELECT", []);
  assert.equal(bare.error.tag, "SqlRejected");
});

t("WorkersAnalyticsSql.query: a reply of another shape is SqlRejected", async () => {
  const res = await sqlOf(fakeAnalyticsSql(() => ({ data: "nope" }))).query("events.analyticsEngine.signups", "SELECT 1", []);
  assert.equal(res.tag, "Err");
  assert.equal(res.error.tag, "SqlRejected");
  assert.match(res.error.message, /not the shape Analytics SQL documents/);
});

t("WorkersAnalyticsSql.query: a dev notice names no price, and is silenced by the acknowledgement", async () => {
  const warned = [];
  const warn = console.warn;
  console.warn = (m) => warned.push(m);
  try {
    const dev = sqlEnv(fakeAnalyticsSql(), { BYNK_DEV: "1" });
    await new WorkersAnalyticsSql(dev).query("events.analyticsEngine.signups", "SELECT 1", []);
    await new WorkersAnalyticsSql(dev).query("events.analyticsEngine.signups", "SELECT 1", []);
    assert.equal(warned.length, 1, "once");
    assert.match(warned[0], /Analytics SQL has no local implementation/);
    assert.match(warned[0], /analytics-sql = "allow" under \[dev\]/);
    assert.doesNotMatch(warned[0], /charge|price|pricing|\$/i);
    warned.length = 0;
    await new WorkersAnalyticsSql({ ...dev, BYNK_DEV_ACK_ANALYTICS_SQL: "allow" }).query("events.analyticsEngine.signups", "SELECT 1", []);
    assert.equal(warned.length, 0, "silenced");
  } finally {
    console.warn = warn;
  }
});

t("WorkersAnalyticsSql.query: a missing binding names it", async () => {
  await assert.rejects(new WorkersAnalyticsSql({}).query("events.analyticsEngine.signups", "SELECT 1", []), /requires an Analytics SQL binding \(env\.CF_ANALYTICS_SQL\)/);
});

t("WorkersAnalyticsSql.query: {dataset} is the instance's table, once, several times or never", async () => {
  const b = fakeAnalyticsSql();
  const table = "events.analyticsEngine.shop_signups_signups_staging";
  await sqlOf(b).query(table, "SELECT count() FROM {dataset} WHERE timestamp > NOW() - INTERVAL '1' DAY", []);
  await sqlOf(b).query(table, "SELECT (SELECT count() FROM {dataset}) AS a, count() AS n FROM {dataset}", []);
  await sqlOf(b).query(table, "SELECT 1", []);
  assert.deepEqual(
    b.calls.map((c) => c.query),
    [
      `SELECT count() FROM ${table} WHERE timestamp > NOW() - INTERVAL '1' DAY`,
      `SELECT (SELECT count() FROM ${table}) AS a, count() AS n FROM ${table}`,
      "SELECT 1",
    ],
  );
});

t("WorkersAnalyticsSql.query: a parameter that looks like the placeholder is never substituted", async () => {
  const b = fakeAnalyticsSql();
  await sqlOf(b).query("events.analyticsEngine.signups", "SELECT $1 FROM {dataset}", [{ tag: "Text", value: "{dataset}" }]);
  assert.deepEqual(b.calls[0], { query: "SELECT $1 FROM events.analyticsEngine.signups", params: ["{dataset}"] });
});

// P5 (#2323): `WorkersR2`, against a fake that follows Cloudflare's documented
// `R2Bucket` contract: `get` and `head` resolve `null` for an absent key;
// `put` resolves the stored object's metadata, or `null` when `onlyIf` failed
// (`etagMatches` needs the current etag, `etagDoesNotMatch: "*"` an absent
// key); `list` returns objects in key order, at most `limit` per page, with
// `truncated: true` and a `cursor` while more remain, and `httpMetadata` and
// `customMetadata` only when `include` asks for them. Pages are small here so
// that paging is exercised. Whether the fake matches the platform is what
// `bynk-tests/tests/binding_workerd.rs` checks, on `workerd`.
function fakeR2(pageSize = 2) {
  const objects = new Map();
  const uploads = new Map();
  const completions = [];
  const puts = [];
  const lists = [];
  const reads = [];
  let version = 0;
  const meta = (o, include = []) => ({
    key: o.key,
    size: o.body.length,
    etag: o.etag,
    uploaded: o.uploaded,
    httpMetadata: include.includes("httpMetadata") ? o.httpMetadata : undefined,
    customMetadata: include.includes("customMetadata") ? o.customMetadata : undefined,
  });
  return {
    objects,
    puts,
    lists,
    reads,
    async get(key, options) {
      const o = objects.get(key);
      if (!o) return null;
      // #4049: the options a read was given, and R2's answers to them: a condition that does not hold
      // resolves the object with no body, a range is clamped to the object, and one that starts at
      // or past its end is refused (10039).
      reads.push({ key, options });
      const { etagMatches, etagDoesNotMatch } = options?.onlyIf ?? {};
      if ((etagMatches !== undefined && o.etag !== etagMatches) || (etagDoesNotMatch !== undefined && o.etag === etagDoesNotMatch)) {
        return meta(o, ["httpMetadata", "customMetadata"]);
      }
      let served;
      const r = options?.range;
      if (r !== undefined) {
        if ("suffix" in r) {
          const length = Math.min(r.suffix, o.body.length);
          served = { offset: o.body.length - length, length };
        } else {
          if (r.offset >= o.body.length) throw new Error("get: The requested range is not satisfiable (10039)");
          served = { offset: r.offset, length: Math.min(r.length ?? o.body.length - r.offset, o.body.length - r.offset) };
        }
      }
      const bytes = served === undefined ? o.body : o.body.slice(served.offset, served.offset + served.length);
      // P5b: the body streams two bytes a chunk, so chunking is exercised;
      // `cancelled` records a reader that stopped early.
      let at = 0;
      const body = new ReadableStream({
        pull(controller) {
          if (at >= bytes.length) return controller.close();
          controller.enqueue(bytes.slice(at, at + 2));
          at += 2;
        },
        cancel() {
          o.cancelled = true;
        },
      });
      return {
        ...meta(o, ["httpMetadata", "customMetadata"]),
        body,
        ...(served === undefined ? {} : { range: served }),
        arrayBuffer: async () => bytes.slice().buffer,
      };
    },
    async head(key) {
      const o = objects.get(key);
      return o ? meta(o, ["httpMetadata", "customMetadata"]) : null;
    },
    async put(key, value, options = {}) {
      puts.push({ key, options, streamed: value instanceof ReadableStream });
      // P5b: a stream is read whole, as R2 reads it; one that errors fails
      // the put, and nothing is stored.
      if (value instanceof ReadableStream) value = new Uint8Array(await new Response(value).arrayBuffer());
      const current = objects.get(key);
      const { etagMatches, etagDoesNotMatch } = options.onlyIf ?? {};
      if (etagMatches !== undefined && current?.etag !== etagMatches) return null;
      if (etagDoesNotMatch !== undefined && (etagDoesNotMatch === "*" ? current : current?.etag === etagDoesNotMatch)) {
        return null;
      }
      version += 1;
      const o = {
        key,
        body: new Uint8Array(value),
        etag: `etag-${version}`,
        uploaded: new Date(1_000 * version),
        httpMetadata: options.httpMetadata ?? {},
        customMetadata: options.customMetadata ?? {},
      };
      objects.set(key, o);
      return meta(o, ["httpMetadata", "customMetadata"]);
    },
    async delete(key) {
      objects.delete(key);
    },
    async list({ prefix, cursor, limit, include, delimiter } = {}) {
      lists.push({ prefix, cursor, include, delimiter });
      // #4049: with a delimiter a key that holds it after the prefix folds into the key up to and including
      // the delimiter, listed once, in `delimitedPrefixes`; a page counts both.
      const entries = [];
      for (const k of [...objects.keys()].filter((k) => !prefix || k.startsWith(prefix)).sort()) {
        const at = delimiter ? k.indexOf(delimiter, (prefix ?? "").length) : -1;
        const entry = at < 0 ? { key: k, folded: false } : { key: k.slice(0, at + delimiter.length), folded: true };
        if (entry.folded && entries.some((e) => e.folded && e.key === entry.key)) continue;
        entries.push(entry);
      }
      const start = cursor === undefined ? 0 : Number(cursor);
      const size = Math.min(limit ?? 1000, pageSize);
      const slice = entries.slice(start, start + size);
      const page = slice.filter((e) => !e.folded).map((e) => meta(objects.get(e.key), include));
      const delimitedPrefixes = slice.filter((e) => e.folded).map((e) => e.key);
      const next = start + size;
      return next < entries.length
        ? { objects: page, delimitedPrefixes, truncated: true, cursor: String(next) }
        : { objects: page, delimitedPrefixes, truncated: false };
    },
    // P5b: multipart, as R2 documents it. `resumeMultipartUpload` checks
    // nothing; an unknown upload fails at its first operation. `complete`
    // takes the parts' numbers and etags and joins them in the order listed,
    // as Miniflare does (`completions` records that order).
    uploads,
    completions,
    async createMultipartUpload(key, options = {}) {
      version += 1;
      const uploadId = `upload-${version}`;
      uploads.set(uploadId, { key, options, parts: new Map() });
      return this.resumeMultipartUpload(key, uploadId);
    },
    resumeMultipartUpload(key, uploadId) {
      const open = () => {
        const u = uploads.get(uploadId);
        if (!u || u.key !== key) throw new Error("The specified multipart upload does not exist.");
        return u;
      };
      return {
        key,
        uploadId,
        async uploadPart(partNumber, value) {
          const u = open();
          version += 1;
          u.parts.set(partNumber, { etag: `part-${version}`, body: new Uint8Array(value) });
          return { partNumber, etag: `part-${version}` };
        },
        async complete(parts) {
          const u = open();
          completions.push(parts.map((p) => p.partNumber));
          const bodies = parts
            .map((p) => {
              const part = u.parts.get(p.partNumber);
              if (!part || part.etag !== p.etag) throw new Error("One or more of the specified parts could not be found.");
              return part.body;
            });
          const body = new Uint8Array(bodies.flatMap((b) => [...b]));
          uploads.delete(uploadId);
          version += 1;
          const o = {
            key,
            body,
            etag: `etag-${version}`,
            uploaded: new Date(1_000 * version),
            httpMetadata: u.options.httpMetadata ?? {},
            customMetadata: u.options.customMetadata ?? {},
          };
          objects.set(key, o);
          return meta(o, ["httpMetadata", "customMetadata"]);
        },
        async abort() {
          open();
          uploads.delete(uploadId);
        },
      };
    },
  };
}

const bytes = (...octets) => new Uint8Array(octets);
const noMetadata = () => new Map();
const putOptions = (over = {}) => ({
  contentType: None,
  metadata: noMetadata(),
  onlyIf: { tag: "Always" },
  ...over,
});

t("WorkersR2.get: an absent key is None, a present one Some of its bytes", async () => {
  const r2 = fakeR2();
  await r2.put("k", bytes(1, 2, 3));
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  assert.deepEqual(await store.get("absent"), None);
  const got = await store.get("k");
  assert.equal(got.tag, "Some");
  assert.ok(got.value instanceof Uint8Array);
  assert.deepEqual([...got.value], [1, 2, 3]);
});

t("WorkersR2.head: reports the object without its body, None when absent", async () => {
  const r2 = fakeR2();
  await r2.put("k", bytes(1, 2, 3), { httpMetadata: { contentType: "text/plain" }, customMetadata: { a: "1" } });
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  assert.deepEqual(await store.head("absent"), None);
  const head = await store.head("k");
  assert.equal(head.tag, "Some");
  assert.deepEqual(
    { ...head.value, metadata: [...head.value.metadata] },
    {
      key: "k",
      size: 3,
      etag: "etag-1",
      uploaded: 1_000,
      contentType: Some("text/plain"),
      metadata: [["a", "1"]],
    },
  );
});

t("WorkersR2.put: stores unconditionally, replacing, and returns the new object", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const first = await store.put("k", bytes(1));
  const second = await store.put("k", bytes(2, 2));
  assert.equal(first.etag, "etag-1");
  assert.equal(second.etag, "etag-2");
  assert.equal(second.size, 2);
  assert.deepEqual(second.contentType, None);
  assert.equal(second.metadata.size, 0);
  assert.deepEqual([...(await store.get("k")).value], [2, 2]);
});

t("WorkersR2.putWith: content type and metadata are stored with the object", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const stored = await store.putWith(
    "k",
    bytes(7),
    putOptions({ contentType: Some("image/png"), metadata: new Map([["origin", "test"]]) }),
  );
  assert.equal(stored.tag, "Some");
  assert.deepEqual(stored.value.contentType, Some("image/png"));
  assert.deepEqual([...stored.value.metadata], [["origin", "test"]]);
  assert.deepEqual(r2.puts[0].options.httpMetadata, { contentType: "image/png" });
  assert.deepEqual(r2.puts[0].options.customMetadata, { origin: "test" });
  assert.equal(r2.puts[0].options.onlyIf, undefined);
});

t("WorkersR2.putWith: Absent creates only, and an existing key is None, unchanged", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const absent = putOptions({ onlyIf: { tag: "Absent" } });
  assert.equal((await store.putWith("k", bytes(1), absent)).tag, "Some");
  assert.deepEqual(await store.putWith("k", bytes(2), absent), None);
  assert.deepEqual([...(await store.get("k")).value], [1]);
  assert.deepEqual(r2.puts[0].options.onlyIf, { etagDoesNotMatch: "*" });
});

t("WorkersR2.putWith: EtagMatches swaps only the current version; otherwise None, unchanged", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const v1 = await store.put("k", bytes(1));
  const stale = await store.putWith("k", bytes(2), putOptions({ onlyIf: { tag: "EtagMatches", etag: "nope" } }));
  assert.deepEqual(stale, None);
  const fresh = await store.putWith("k", bytes(3), putOptions({ onlyIf: { tag: "EtagMatches", etag: v1.etag } }));
  assert.equal(fresh.tag, "Some");
  assert.deepEqual([...(await store.get("k")).value], [3]);
  const missing = await store.putWith("gone", bytes(1), putOptions({ onlyIf: { tag: "EtagMatches", etag: v1.etag } }));
  assert.deepEqual(missing, None);
});

t("WorkersR2.delete: removes the key, and deleting an absent key is not an error", async () => {
  const r2 = fakeR2();
  await r2.put("k", bytes(1));
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  await store.delete("k");
  await store.delete("k");
  assert.deepEqual(await store.get("k"), None);
});

t("WorkersR2.list: one page at a time, filtered by prefix, with the cursor of the next", async () => {
  const r2 = fakeR2();
  for (const key of ["p/3", "p/1", "q/1", "p/2"]) await r2.put(key, bytes(1));
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const first = await store.list(Some("p/"), None);
  assert.deepEqual(first.keys.map((o) => o.key), ["p/1", "p/2"]);
  assert.equal(first.cursor.tag, "Some");
  const second = await store.list(Some("p/"), first.cursor);
  assert.deepEqual(second.keys.map((o) => o.key), ["p/3"]);
  assert.deepEqual(second.cursor, None);
  assert.deepEqual(r2.lists[1].cursor, first.cursor.value);
  const all = await store.list(None, None);
  assert.deepEqual(all.keys.map((o) => o.key), ["p/1", "p/2"]);
});

t("WorkersR2.list: each object carries its metadata", async () => {
  const r2 = fakeR2();
  await r2.put("k", bytes(1), { httpMetadata: { contentType: "text/plain" }, customMetadata: { a: "1" } });
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const page = await store.list(None, None);
  assert.deepEqual(page.keys[0].contentType, Some("text/plain"));
  assert.deepEqual([...page.keys[0].metadata], [["a", "1"]]);
  assert.deepEqual(page.keys[0].uploaded, 1_000);
});

t("WorkersR2: each instance reads its own binding", async () => {
  const archives = fakeR2();
  const indexes = fakeR2();
  const env = { R2_ARCHIVES: archives, R2_INDEXES: indexes };
  await new WorkersR2(env, "R2_INDEXES").put("k", bytes(1));
  assert.equal(archives.objects.size, 0);
  assert.equal(indexes.objects.size, 1);
});

// P5b (#2626): a Bynk `Stream[Bytes]`, an async iterable of chunks.
async function* chunks(...parts) {
  for (const p of parts) yield new Uint8Array(p);
}

t("WorkersR2.getStream: None when absent; the object's metadata and its body chunk by chunk", async () => {
  const r2 = fakeR2();
  await r2.put("k", bytes(1, 2, 3, 4, 5), { httpMetadata: { contentType: "video/mp4" }, customMetadata: { by: "me" } });
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  assert.deepEqual(await store.getStream("absent"), None);
  const got = await store.getStream("k");
  assert.equal(got.tag, "Some");
  assert.equal(got.value.object.size, 5);
  assert.deepEqual(got.value.object.contentType, Some("video/mp4"));
  assert.equal(got.value.object.metadata.get("by"), "me");
  const seen = [];
  for await (const c of got.value.body) seen.push([...c]);
  assert.deepEqual(seen, [[1, 2], [3, 4], [5]]);
});

t("WorkersR2.getStream: the body is unclaimed until read, and stopping early cancels R2's stream", async () => {
  const r2 = fakeR2();
  await r2.put("k", bytes(1, 2, 3, 4, 5));
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const { value } = await store.getStream("k");
  assert.equal(value.body[Symbol.for("bynk.stream.read")], undefined);
  for await (const c of value.body) {
    assert.deepEqual([...c], [1, 2]);
    break;
  }
  assert.equal(r2.objects.get("k").cancelled, true);
});

// #4049: a read's body, drained.
async function drain(body) {
  const out = [];
  for await (const c of body) out.push(...c);
  return out;
}

t("WorkersR2.getRange: a range as R2 serves it, with the offset and length of the body, and None when absent", async () => {
  const r2 = fakeR2();
  await r2.put("k", bytes(0, 1, 2, 3, 4, 5, 6, 7, 8, 9), { httpMetadata: { contentType: "video/mp4" } });
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  assert.deepEqual(await store.getRange("absent", { tag: "Span", offset: 0, length: None }), None);
  const mid = await store.getRange("k", { tag: "Span", offset: 2, length: Some(4) });
  assert.equal(mid.tag, "Some");
  assert.deepEqual([mid.value.offset, mid.value.length, mid.value.object.size], [2, 4, 10]);
  assert.deepEqual(await drain(mid.value.body), [2, 3, 4, 5]);
  assert.deepEqual(mid.value.object.contentType, Some("video/mp4"));
  assert.deepEqual(r2.reads.at(-1).options, { range: { offset: 2, length: 4 } });
  const rest = await store.getRange("k", { tag: "Span", offset: 7, length: None });
  assert.deepEqual([rest.value.offset, rest.value.length], [7, 3]);
  assert.deepEqual(r2.reads.at(-1).options, { range: { offset: 7 } });
  // A length past the end is clamped by R2, and the body says how much it holds.
  const clamped = await store.getRange("k", { tag: "Span", offset: 8, length: Some(50) });
  assert.deepEqual([clamped.value.offset, clamped.value.length], [8, 2]);
  const last = await store.getRange("k", { tag: "Suffix", length: 3 });
  assert.deepEqual([last.value.offset, last.value.length], [7, 3]);
  assert.deepEqual(await drain(last.value.body), [7, 8, 9]);
  assert.deepEqual(r2.reads.at(-1).options, { range: { suffix: 3 } });
  const whole = await store.getRange("k", { tag: "Suffix", length: 50 });
  assert.deepEqual([whole.value.offset, whole.value.length], [0, 10]);
});

t("WorkersR2.getRange: a range that starts at or past the end is R2's own refusal, not clamped", async () => {
  const r2 = fakeR2();
  await r2.put("k", bytes(0, 1, 2));
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  await assert.rejects(store.getRange("k", { tag: "Span", offset: 3, length: None }), /not satisfiable/);
  await assert.rejects(store.getRange("k", { tag: "Span", offset: 99, length: Some(1) }), /not satisfiable/);
});

t("WorkersR2.getStreamIf: reads when the condition holds, NotModified with the metadata when it does not, Missing when absent", async () => {
  const r2 = fakeR2();
  const o = await r2.put("k", bytes(1, 2, 3), { httpMetadata: { contentType: "text/plain" } });
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  assert.deepEqual(await store.getStreamIf("absent", { tag: "Unconditional" }), { tag: "Missing" });
  assert.deepEqual(await store.getStreamIf("absent", { tag: "IfEtagMatches", etag: "x" }), { tag: "Missing" });
  const always = await store.getStreamIf("k", { tag: "Unconditional" });
  assert.equal(always.tag, "Present");
  assert.deepEqual(await drain(always.body.body), [1, 2, 3]);
  assert.deepEqual(r2.reads.at(-1).options, {});
  const hit = await store.getStreamIf("k", { tag: "IfEtagMatches", etag: o.etag });
  assert.equal(hit.tag, "Present");
  assert.deepEqual(r2.reads.at(-1).options, { onlyIf: { etagMatches: o.etag } });
  const miss = await store.getStreamIf("k", { tag: "IfEtagMatches", etag: "other" });
  assert.equal(miss.tag, "NotModified");
  assert.equal(miss.object.size, 3);
  assert.deepEqual(miss.object.contentType, Some("text/plain"));
  const same = await store.getStreamIf("k", { tag: "IfEtagDiffers", etag: o.etag });
  assert.equal(same.tag, "NotModified");
  assert.deepEqual(r2.reads.at(-1).options, { onlyIf: { etagDoesNotMatch: o.etag } });
  const changed = await store.getStreamIf("k", { tag: "IfEtagDiffers", etag: "other" });
  assert.equal(changed.tag, "Present");
});

t("WorkersR2.listWith: a delimiter folds keys into prefixes, and no delimiter gives none; list is the short form", async () => {
  const r2 = fakeR2(10);
  for (const key of ["photos/2024/a.jpg", "photos/2024/b.jpg", "photos/2025/c.jpg", "photos/cover.jpg", "notes.txt"]) await r2.put(key, bytes(1));
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const inside = await store.listWith({ prefix: Some("photos/"), cursor: None, delimiter: Some("/") });
  assert.deepEqual(inside.keys.map((o) => o.key), ["photos/cover.jpg"]);
  assert.deepEqual(inside.prefixes, ["photos/2024/", "photos/2025/"]);
  assert.equal(r2.lists.at(-1).delimiter, "/");
  const top = await store.listWith({ prefix: None, cursor: None, delimiter: Some("/") });
  assert.deepEqual(top.keys.map((o) => o.key), ["notes.txt"]);
  assert.deepEqual(top.prefixes, ["photos/"]);
  const flat = await store.listWith({ prefix: Some("photos/"), cursor: None, delimiter: None });
  assert.equal(flat.keys.length, 4);
  assert.deepEqual(flat.prefixes, []);
  assert.equal(r2.lists.at(-1).delimiter, undefined);
  const short = await store.list(Some("photos/"), None);
  assert.deepEqual(short.prefixes, []);
});

t("WorkersR2.listWith: a page counts objects and prefixes together, and a cursor on a prefix does not list it twice", async () => {
  const r2 = fakeR2(2);
  for (const key of ["a/1", "a/2", "b/1", "c.txt"]) await r2.put(key, bytes(1));
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const first = await store.listWith({ prefix: None, cursor: None, delimiter: Some("/") });
  assert.deepEqual(first.prefixes, ["a/", "b/"]);
  assert.deepEqual(first.keys, []);
  assert.equal(first.cursor.tag, "Some");
  const second = await store.listWith({ prefix: None, cursor: first.cursor, delimiter: Some("/") });
  assert.deepEqual(second.keys.map((o) => o.key), ["c.txt"]);
  assert.deepEqual(second.prefixes, []);
  assert.deepEqual(second.cursor, None);
});

t("WorkersR2.putStream: writes a stream of the declared size, as a stream, and returns the object", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const o = await store.putStream("k", chunks([1, 2], [], [3]), 3);
  assert.equal(o.size, 3);
  assert.equal(r2.puts[0].streamed, true);
  assert.deepEqual([...r2.objects.get("k").body], [1, 2, 3]);
});

t("WorkersR2.putStream: a stream longer or shorter than its size faults, and nothing is stored", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  await assert.rejects(store.putStream("long", chunks([1, 2], [3]), 2), /the stream held at least 3 bytes, not the declared size 2/);
  await assert.rejects(store.putStream("short", chunks([1]), 2), /the stream held 1 bytes, not the declared size 2/);
  await assert.rejects(store.putStream("neg", chunks(), -1), /size must be a whole number of bytes, not -1/);
  assert.equal(r2.objects.size, 0);
});

t("WorkersR2.putStream: claims its stream, so a stream already read faults", async () => {
  const store = new WorkersR2({ R2_ARCHIVES: fakeR2() }, "R2_ARCHIVES");
  const s = chunks([1]);
  await store.putStream("a", s, 1);
  await assert.rejects(store.putStream("b", s, 1), /a stream can be read only once/);
});

t("WorkersR2.putStream: a source that fails fails the write, with its own error", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  async function* broken() {
    yield new Uint8Array([1]);
    throw new Error("upstream reset");
  }
  await assert.rejects(store.putStream("k", broken(), 2), /upstream reset/);
  assert.equal(r2.objects.size, 0);
});

t("WorkersR2.putStream: goes through a FixedLengthStream of the size where the platform has one", async () => {
  const lengths = [];
  globalThis.FixedLengthStream = class extends TransformStream {
    constructor(n) {
      super();
      lengths.push(n);
    }
  };
  try {
    const r2 = fakeR2();
    await new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES").putStream("k", chunks([7, 8]), 2);
    assert.deepEqual(lengths, [2]);
    assert.deepEqual([...r2.objects.get("k").body], [7, 8]);
  } finally {
    delete globalThis.FixedLengthStream;
  }
});

t("WorkersR2.putStreamWith: content type, metadata and conditions, as putWith", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const made = await store.putStreamWith("k", chunks([1]), 1, putOptions({ contentType: Some("text/plain"), metadata: new Map([["a", "b"]]), onlyIf: { tag: "Absent" } }));
  assert.equal(made.tag, "Some");
  assert.deepEqual(made.value.contentType, Some("text/plain"));
  assert.equal(made.value.metadata.get("a"), "b");
  assert.deepEqual(await store.putStreamWith("k", chunks([2]), 1, putOptions({ onlyIf: { tag: "Absent" } })), None);
  assert.deepEqual([...r2.objects.get("k").body], [1]);
  const swapped = await store.putStreamWith("k", chunks([3]), 1, putOptions({ onlyIf: { tag: "EtagMatches", etag: made.value.etag } }));
  assert.equal(swapped.tag, "Some");
  await assert.rejects(store.putStreamWith("k", chunks([1, 2]), 1, putOptions()), /putStreamWith: the stream held at least 2 bytes/);
});

t("WorkersR2.putStreamWith: a put that answers without reading the stream releases its source", async () => {
  // Real R2 may refuse a failed condition, or a put, before reading the body.
  for (const answer of [async () => null, async () => { throw new Error("binding down"); }]) {
    let released = false;
    // Two chunks: the stream reads ahead one, leaving the source open.
    async function* source() {
      try {
        yield new Uint8Array([1]);
        yield new Uint8Array([2]);
      } finally {
        released = true;
      }
    }
    const store = new WorkersR2({ R2_ARCHIVES: { put: answer } }, "R2_ARCHIVES");
    await store.putStreamWith("k", source(), 2, putOptions({ onlyIf: { tag: "Absent" } })).catch(() => {});
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(released, true);
  }
});

t("WorkersR2.createUpload: begins an upload of the key, with the object's content type and metadata", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const u = await store.createUpload("big", { contentType: Some("video/mp4"), metadata: new Map([["by", "me"]]) });
  assert.equal(u.key, "big");
  assert.equal(typeof u.uploadId, "string");
  assert.deepEqual(r2.uploads.get(u.uploadId).options, { httpMetadata: { contentType: "video/mp4" }, customMetadata: { by: "me" } });
});

t("WorkersR2.uploadPart: uploads a part of a resumed upload, reporting its number and etag", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const u = await store.createUpload("big", { contentType: None, metadata: noMetadata() });
  // A fresh binding, as a later request would have: only the handle carries over.
  const part = await new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES").uploadPart({ key: u.key, uploadId: u.uploadId }, 2, bytes(9));
  assert.equal(part.partNumber, 2);
  assert.equal(typeof part.etag, "string");
  await assert.rejects(store.uploadPart({ key: "big", uploadId: "nope" }, 1, bytes(1)), /does not exist/);
});

t("WorkersR2.completeUpload: joins the parts in number order into the stored object", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const u = await store.createUpload("big", { contentType: Some("text/plain"), metadata: noMetadata() });
  const p2 = await store.uploadPart(u, 2, bytes(3));
  const p1 = await store.uploadPart(u, 1, bytes(1, 2));
  const o = await store.completeUpload(u, [p2, p1]);
  assert.deepEqual(r2.completions, [[1, 2]]);
  assert.equal(o.key, "big");
  assert.equal(o.size, 3);
  assert.deepEqual(o.contentType, Some("text/plain"));
  assert.deepEqual([...r2.objects.get("big").body], [1, 2, 3]);
  await assert.rejects(store.completeUpload(u, [p1, p2]), /does not exist/);
});

t("WorkersR2.abortUpload: discards the upload and its parts", async () => {
  const r2 = fakeR2();
  const store = new WorkersR2({ R2_ARCHIVES: r2 }, "R2_ARCHIVES");
  const u = await store.createUpload("big", { contentType: None, metadata: noMetadata() });
  const p = await store.uploadPart(u, 1, bytes(1));
  await store.abortUpload(u);
  assert.equal(r2.uploads.size, 0);
  await assert.rejects(store.completeUpload(u, [p]), /does not exist/);
  assert.equal(r2.objects.has("big"), false);
});

t("WorkersR2.get: a missing binding names it", async () => {
  await assert.rejects(new WorkersR2({}, "R2_ARCHIVES").get("k"), /requires an R2 bucket binding \(env\.R2_ARCHIVES\)/);
});

// P3 (#2342): `WorkersRateLimit`, against a fake that follows Cloudflare's
// documented rate limiting binding: `limit({ key })` resolves `{ success }`,
// `false` once `key` is over the binding's configured limit in the window.
function fakeRateLimit(limit) {
  const counts = new Map();
  const keys = [];
  return {
    keys,
    async limit({ key }) {
      keys.push(key);
      const n = (counts.get(key) ?? 0) + 1;
      counts.set(key, n);
      return { success: n <= limit };
    },
  };
}

t("WorkersRateLimit.allow: true within the limit, false over it, per key", async () => {
  const rl = fakeRateLimit(2);
  const limiter = new WorkersRateLimit({ RATELIMIT_LOGIN: rl }, "RATELIMIT_LOGIN");
  assert.deepEqual(
    [await limiter.allow("a"), await limiter.allow("a"), await limiter.allow("a"), await limiter.allow("b")],
    [true, true, false, true],
  );
  assert.deepEqual(rl.keys, ["a", "a", "a", "b"]);
});

t("WorkersRateLimit: each instance reads its own binding", async () => {
  const login = fakeRateLimit(1);
  const publish = fakeRateLimit(1);
  const env = { RATELIMIT_LOGIN: login, RATELIMIT_PUBLISH: publish };
  await new WorkersRateLimit(env, "RATELIMIT_PUBLISH").allow("k");
  assert.equal(login.keys.length, 0);
  assert.equal(publish.keys.length, 1);
});

t("WorkersRateLimit.allow: a missing binding names it", async () => {
  await assert.rejects(
    new WorkersRateLimit({}, "RATELIMIT_LOGIN").allow("k"),
    /requires a rate limiting binding \(env\.RATELIMIT_LOGIN\)/,
  );
});

// P2 (#2578): `WorkersQueue`, against a fake of Cloudflare's queue producer:
// `send(body, { contentType, delaySeconds })` and `sendBatch(messages)`, each
// message `{ body, contentType, delaySeconds }`.
function fakeQueue() {
  const sends = [];
  const batches = [];
  return {
    sends,
    batches,
    async send(body, options) {
      sends.push({ body, options });
    },
    async sendBatch(messages) {
      batches.push([...messages]);
    },
  };
}

t("WorkersQueue.send: sends the JSON text parsed, as contentType json", async () => {
  const q = fakeQueue();
  await new WorkersQueue({ QUEUE_ORDERS: q }, "QUEUE_ORDERS").send('{"id":7,"tags":["a"]}');
  assert.deepEqual(q.sends, [{ body: { id: 7, tags: ["a"] }, options: { contentType: "json" } }]);
});

// #3899: a producer whose queue has a signed consumer sends each message in a signed envelope, under
// the key of the edge to the consumer's context, so the consumer verifies which context sent it.
const signedQueue = (env, q) => new WorkersQueue({ QUEUE_ORDERS: q, ...env }, "QUEUE_ORDERS", "shop.orders", "shop.fulfil", "order-events");
const verifies = (sent) => verifyQueueMessage(sent, "order-events", (from) => (from === "shop.orders" ? ["edge-key"] : []));

t("WorkersQueue (signed): every send path wraps the body in an envelope the consumer verifies", async () => {
  const q = fakeQueue();
  const queue = signedQueue({ BYNK_CALL_TO_SHOP__FULFIL: "edge-key" }, q);
  await queue.send('{"id":1}');
  await queue.sendWith('{"id":2}', { delay: None });
  await queue.sendValue({ id: 3 });
  await queue.sendValueWith({ id: 4 }, { delay: Some(2000) });
  await queue.sendBatch(['{"id":5}']);
  await queue.sendValueBatch([{ id: 6 }]);
  const sent = [...q.sends.map((s) => s.body), ...q.batches.flat().map((m) => m.body)];
  const verified = await Promise.all(sent.map(verifies));
  assert.deepEqual(verified.map((v) => v.ok && v.body.id), [1, 2, 3, 4, 5, 6]);
  assert.ok(verified.every((v) => v.ok && v.from === "shop.orders"));
  assert.equal(new Set(verified.map((v) => v.id)).size, 6, "every message has its own id");
  assert.deepEqual(q.sends[3].options, { contentType: "json", delaySeconds: 2 });
});

t("WorkersQueue (signed): a Worker without the edge key faults, and nothing is sent", async () => {
  const q = fakeQueue();
  await assert.rejects(signedQueue({}, q).send('{"id":1}'), /BYNK_CALL_TO_/);
  assert.deepEqual([q.sends, q.batches], [[], []]);
});

t("WorkersQueue.send: text that is not JSON faults, and nothing is sent", async () => {
  const q = fakeQueue();
  await assert.rejects(
    new WorkersQueue({ QUEUE_ORDERS: q }, "QUEUE_ORDERS").send("not json"),
    /sends JSON text .* this body is not JSON/,
  );
  assert.equal(q.sends.length, 0);
});

t("WorkersQueue.send: a missing binding names it", async () => {
  await assert.rejects(
    new WorkersQueue({}, "QUEUE_ORDERS").send("1"),
    /requires a queue producer binding \(env\.QUEUE_ORDERS\)/,
  );
});

t("WorkersQueue.sendValue: puts on the wire exactly the message send(Json.encode(v)) does", async () => {
  // A value as the call site's `__serialise_X` leaves it: a `None`, a `()` as
  // null, a `-0.0`, a field that is absent (undefined), nested arrays.
  const encoded = { id: 7, note: { kind: "None" }, unit: null, f: -0, gone: undefined, tags: [["a"], []] };
  const viaSend = fakeQueue();
  await new WorkersQueue({ QUEUE_ORDERS: viaSend }, "QUEUE_ORDERS").send(JSON.stringify(encoded));
  const viaValue = fakeQueue();
  await new WorkersQueue({ QUEUE_ORDERS: viaValue }, "QUEUE_ORDERS").sendValue(encoded);
  assert.deepStrictEqual(viaValue.sends, viaSend.sends);
  assert.deepStrictEqual(viaValue.sends[0].options, { contentType: "json" });
  for (const scalar of [0, "s", true, null, [1, 2]]) {
    const a = fakeQueue();
    const b = fakeQueue();
    await new WorkersQueue({ QUEUE_ORDERS: a }, "QUEUE_ORDERS").send(JSON.stringify(scalar));
    await new WorkersQueue({ QUEUE_ORDERS: b }, "QUEUE_ORDERS").sendValue(scalar);
    assert.deepStrictEqual(b.sends, a.sends);
  }
});

t("WorkersQueue.sendValue: a missing binding names it", async () => {
  await assert.rejects(
    new WorkersQueue({}, "QUEUE_ORDERS").sendValue(1),
    /requires a queue producer binding \(env\.QUEUE_ORDERS\)/,
  );
});

t("WorkersQueue.sendWith: a delay goes as whole seconds, a part second rounded up", async () => {
  const q = fakeQueue();
  const queue = new WorkersQueue({ QUEUE_ORDERS: q }, "QUEUE_ORDERS");
  await queue.sendWith('"a"', { delay: Some(90_000) });
  await queue.sendWith('"b"', { delay: Some(1_500) });
  await queue.sendWith('"c"', { delay: None });
  assert.deepEqual(q.sends, [
    { body: "a", options: { contentType: "json", delaySeconds: 90 } },
    { body: "b", options: { contentType: "json", delaySeconds: 2 } },
    { body: "c", options: { contentType: "json" } },
  ]);
});

t("WorkersQueue.sendWith: a delay over 24 hours or below zero faults", async () => {
  const q = fakeQueue();
  const queue = new WorkersQueue({ QUEUE_ORDERS: q }, "QUEUE_ORDERS");
  await assert.rejects(queue.sendWith("1", { delay: Some(86_401_000) }), /between 0 seconds and 24 hours/);
  await assert.rejects(queue.sendWith("1", { delay: Some(-1_000) }), /between 0 seconds and 24 hours/);
  await assert.rejects(queue.sendWith("1", { delay: Some(-500) }), /between 0 seconds and 24 hours/);
  assert.equal(q.sends.length, 0);
});

t("WorkersQueue.sendValueWith: puts on the wire exactly what sendWith(Json.encode(v), options) does", async () => {
  const encoded = { id: 7, note: { kind: "None" }, f: -0, gone: undefined, tags: [["a"], []] };
  for (const options of [{ delay: Some(90_000) }, { delay: Some(1_500) }, { delay: None }]) {
    const viaWith = fakeQueue();
    await new WorkersQueue({ QUEUE_ORDERS: viaWith }, "QUEUE_ORDERS").sendWith(JSON.stringify(encoded), options);
    const viaValue = fakeQueue();
    await new WorkersQueue({ QUEUE_ORDERS: viaValue }, "QUEUE_ORDERS").sendValueWith(encoded, options);
    assert.deepStrictEqual(viaValue.sends, viaWith.sends);
  }
});

t("WorkersQueue.sendValueWith: a delay over 24 hours or below zero faults, and a missing binding names it", async () => {
  const q = fakeQueue();
  const queue = new WorkersQueue({ QUEUE_ORDERS: q }, "QUEUE_ORDERS");
  await assert.rejects(queue.sendValueWith(1, { delay: Some(86_401_000) }), /between 0 seconds and 24 hours/);
  await assert.rejects(queue.sendValueWith(1, { delay: Some(-500) }), /between 0 seconds and 24 hours/);
  assert.equal(q.sends.length, 0);
  await assert.rejects(
    new WorkersQueue({}, "QUEUE_ORDERS").sendValueWith(1, { delay: None }),
    /requires a queue producer binding \(env\.QUEUE_ORDERS\)/,
  );
});

t("WorkersQueue.sendValueBatch: puts on the wire exactly what sendBatch(xs.map(Json.encode)) does", async () => {
  const items = [{ id: 1, note: { kind: "None" }, f: -0, gone: undefined }, { id: 2, tags: [[], ["x"]] }];
  const viaBatch = fakeQueue();
  await new WorkersQueue({ QUEUE_ORDERS: viaBatch }, "QUEUE_ORDERS").sendBatch(items.map((m) => JSON.stringify(m)));
  const viaValue = fakeQueue();
  await new WorkersQueue({ QUEUE_ORDERS: viaValue }, "QUEUE_ORDERS").sendValueBatch(items);
  assert.deepStrictEqual(viaValue.batches, viaBatch.batches);
  assert.equal(viaValue.batches.length, 1);
});

t("WorkersQueue.sendValueBatch: an empty list sends nothing, and a missing binding names it", async () => {
  const q = fakeQueue();
  await new WorkersQueue({ QUEUE_ORDERS: q }, "QUEUE_ORDERS").sendValueBatch([]);
  assert.equal(q.batches.length, 0);
  await assert.rejects(
    new WorkersQueue({}, "QUEUE_ORDERS").sendValueBatch([1]),
    /requires a queue producer binding \(env\.QUEUE_ORDERS\)/,
  );
});

t("WorkersQueue.sendBatch: one call, every body parsed; all or none", async () => {
  const q = fakeQueue();
  const queue = new WorkersQueue({ QUEUE_ORDERS: q }, "QUEUE_ORDERS");
  await queue.sendBatch(["1", '{"k":"v"}']);
  assert.deepEqual(q.batches, [
    [
      { body: 1, contentType: "json" },
      { body: { k: "v" }, contentType: "json" },
    ],
  ]);
  await assert.rejects(queue.sendBatch(["2", "nope"]), /this body is not JSON/);
  await queue.sendBatch([]);
  assert.equal(q.batches.length, 1);
});

// L7 (#2414): `WorkersEdgeCache`, against a fake of the Workers
// `ExecutionContext.cache`: `purge({ pathPrefixes })` resolves `{ success,
// errors }`, `success: false` when Cloudflare refuses (its rate limit).
function fakeCtx(success = true) {
  const calls = [];
  return {
    calls,
    cache: {
      async purge(options) {
        calls.push(options);
        return { success, errors: success ? [] : [{ code: 429, message: "rate limited" }] };
      },
    },
  };
}

t("WorkersEdgeCache.purge: purges the prefixes through ctx.cache", async () => {
  const ctx = fakeCtx();
  assert.equal(await new WorkersEdgeCache(ctx).purge(["/dl/sha256/abc", "/index/"]), true);
  assert.deepEqual(ctx.calls, [{ pathPrefixes: ["/dl/sha256/abc", "/index/"] }]);
});

t("WorkersEdgeCache.purge: a refused purge is false", async () => {
  assert.equal(await new WorkersEdgeCache(fakeCtx(false)).purge(["/a"]), false);
});

t("WorkersEdgeCache.purge: an empty list purges nothing and is true", async () => {
  const ctx = fakeCtx(false);
  assert.equal(await new WorkersEdgeCache(ctx).purge([]), true);
  assert.equal(ctx.calls.length, 0);
});

t("WorkersEdgeCache.purge: a prefix that is not a plain path faults", async () => {
  const ctx = fakeCtx();
  for (const bad of ["dl/x", "https://x/y", "/a?b", "/a#b", "/a\nb", ""]) {
    await assert.rejects(new WorkersEdgeCache(ctx).purge(["/ok", bad]), /takes paths starting with `\/`/, bad);
  }
  assert.equal(ctx.calls.length, 0);
});

t("WorkersEdgeCache.purge: with no ctx.cache it logs and is true", async () => {
  const logged = [];
  const real = console.log;
  console.log = (...args) => logged.push(args.join(" "));
  try {
    assert.equal(await new WorkersEdgeCache(undefined).purge(["/a"]), true);
    assert.equal(await new WorkersEdgeCache({ waitUntil() {} }).purge(["/a"]), true);
  } finally {
    console.log = real;
  }
  assert.deepEqual(logged, [
    "bynk: EdgeCache.purge is a no-op under bynk dev",
    "bynk: EdgeCache.purge is a no-op under bynk dev",
  ]);
});

// P3b (#2582): `WorkersAnalytics`, against a fake of Cloudflare's Analytics
// Engine dataset: a synchronous `writeDataPoint({ indexes, blobs, doubles })`.
function fakeDataset() {
  const points = [];
  return {
    points,
    writeDataPoint(point) {
      points.push(point);
    },
  };
}

const analytics = (d) => new WorkersAnalytics({ ANALYTICS_SIGNUPS: d }, "ANALYTICS_SIGNUPS");

t("WorkersAnalytics.write: writes the index, blobs and doubles in order", async () => {
  const d = fakeDataset();
  await analytics(d).write({ index: Some("eu"), blobs: ["pro", "web"], doubles: [1, 2.5] });
  await analytics(d).write({ index: None, blobs: [], doubles: [] });
  assert.deepEqual(d.points, [
    { indexes: ["eu"], blobs: ["pro", "web"], doubles: [1, 2.5] },
    { indexes: [], blobs: [], doubles: [] },
  ]);
});

t("WorkersAnalytics.write: a point over the platform's limits faults, and nothing is written", async () => {
  const d = fakeDataset();
  const point = (p) => ({ index: None, blobs: [], doubles: [], ...p });
  await assert.rejects(analytics(d).write(point({ blobs: Array(21).fill("x") })), /at most 20 blobs, not 21/);
  await assert.rejects(analytics(d).write(point({ doubles: Array(21).fill(0) })), /at most 20 doubles, not 21/);
  // Bytes, not characters: 49 two-byte characters are 98 bytes.
  await assert.rejects(analytics(d).write(point({ index: Some("é".repeat(49)) })), /at most 96 bytes, not 98/);
  await assert.rejects(
    analytics(d).write(point({ blobs: ["a".repeat(10_000), "b".repeat(6_385)] })),
    /total at most 16 KB, not 16385 bytes/,
  );
  await assert.rejects(analytics(d).write(point({ doubles: [Number.NaN] })), /finite/);
  await assert.rejects(analytics(d).write(point({ doubles: [Infinity] })), /finite/);
  assert.equal(d.points.length, 0);
  // At the limits exactly, the write goes through.
  await analytics(d).write(
    point({ index: Some("a".repeat(96)), blobs: ["a".repeat(16_384)], doubles: Array(20).fill(0) }),
  );
  assert.equal(d.points.length, 1);
});

t("WorkersAnalytics.write: a missing binding names it", async () => {
  await assert.rejects(
    new WorkersAnalytics({}, "ANALYTICS_SIGNUPS").write({ index: None, blobs: [], doubles: [] }),
    /requires an Analytics Engine binding \(env\.ANALYTICS_SIGNUPS\)/,
  );
});

// #3513 B: `dataset()` reads the name the deploy qualified from the `[vars]` entry, never rebuilding it.
t("WorkersAnalytics.dataset: names the table from the binding's var, so staging reads its own", async () => {
  const d = fakeDataset();
  const named = (name) => new WorkersAnalytics({ ANALYTICS_SIGNUPS: d, BYNK_DATASET_ANALYTICS_SIGNUPS: name }, "ANALYTICS_SIGNUPS");
  assert.equal(await named("shop_cart_signups").dataset(), "events.analyticsEngine.shop_cart_signups");
  assert.equal(await named("shop_cart_signups_staging").dataset(), "events.analyticsEngine.shop_cart_signups_staging");
});

t("WorkersAnalytics.dataset: a missing or empty var names it", async () => {
  await assert.rejects(new WorkersAnalytics({}, "ANALYTICS_SIGNUPS").dataset(), /env\.BYNK_DATASET_ANALYTICS_SIGNUPS/);
  await assert.rejects(
    new WorkersAnalytics({ BYNK_DATASET_ANALYTICS_SIGNUPS: "" }, "ANALYTICS_SIGNUPS").dataset(),
    /env\.BYNK_DATASET_ANALYTICS_SIGNUPS/,
  );
});

// P1 (#2590): the new `Kv` operations.
const never = { tag: "Never" };
const putOpts = (o = {}) => ({ expiration: never, metadata: new Map(), ...o });

t("WorkersKv.putWith: passes a relative expiry in whole seconds rounding towards zero, an absolute one, and the metadata", async () => {
  const kv = fakeKv();
  const store = new WorkersKv({ KV: kv });
  await store.putWith("a", "1", putOpts({ expiration: { tag: "After", ttl: 90_500 }, metadata: new Map([["k", "v"]]) }));
  const at = Date.now() + 3_600_000;
  await store.putWith("b", "2", putOpts({ expiration: { tag: "At", instant: at } }));
  await store.putWith("c", "3", putOpts());
  assert.deepEqual(kv.puts.map((p) => p.options), [
    { expirationTtl: 90, metadata: { k: "v" } },
    { expiration: Math.ceil(at / 1000), metadata: {} },
    { metadata: {} },
  ]);
});

// The 60-second floor of `After` is `KvTtl`'s, checked by the compiler (#3948); `At` is checked here.
t("WorkersKv.putWith: a near absolute expiry, oversized metadata or a long key faults, and nothing is written", async () => {
  const kv = fakeKv();
  const store = new WorkersKv({ KV: kv });
  await assert.rejects(store.putWith("a", "1", putOpts({ expiration: { tag: "At", instant: Date.now() + 10_000 } })), /at least 60 seconds/);
  await assert.rejects(store.putWith("a", "1", putOpts({ metadata: new Map([["k", "x".repeat(1100)]]) })), /at most 1024 bytes as JSON/);
  await assert.rejects(store.putWith("é".repeat(257), "1", putOpts()), /at most 512 bytes, not 514/);
  assert.equal(kv.puts.length, 0);
  // Exactly at the limits, the write goes through.
  await store.putWith("k".repeat(512), "1", putOpts({ expiration: { tag: "After", ttl: 60_000 } }));
  assert.equal(kv.puts.length, 1);
});

t("WorkersKv.getWith: a value with its metadata, edge-cached for cacheTtl", async () => {
  const kv = fakeKv();
  const store = new WorkersKv({ KV: kv });
  assert.deepEqual(await store.getWith("absent", { cacheTtl: None }), None);
  await store.putWith("a", "1", putOpts({ metadata: new Map([["k", "v"]]) }));
  kv.entries.set("b", "2");
  kv.meta.set("b", { n: 3, ok: true });
  const a = await store.getWith("a", { cacheTtl: Some(45_000) });
  assert.equal(a.tag, "Some");
  assert.equal(a.value.value, "1");
  assert.deepEqual([...a.value.metadata], [["k", "v"]]);
  // Metadata written outside Bynk may hold any JSON: a non-string is its text.
  const b = await store.getWith("b", { cacheTtl: None });
  assert.deepEqual([...b.value.metadata], [["n", "3"], ["ok", "true"]]);
  assert.deepEqual(kv.reads.filter((r) => r.options).map((r) => r.options), [
    { type: "text" },
    { type: "text", cacheTtl: 45 },
    { type: "text" },
  ]);
  // Whole seconds round towards zero; the 30-second floor is `KvCacheTtl`'s (#3948).
  await store.getWith("a", { cacheTtl: Some(45_900) });
  assert.deepEqual(kv.reads.filter((r) => r.options).map((r) => r.options).at(-1), { type: "text", cacheTtl: 45 });
});

t("WorkersKv.getBytes: a binary value as bytes, and a text value as its UTF-8", async () => {
  const kv = fakeKv();
  const store = new WorkersKv({ KV: kv });
  assert.deepEqual(await store.getBytes("absent"), None);
  kv.entries.set("text", "é");
  const r = await store.getBytes("text");
  assert.deepEqual([...r.value], [0xc3, 0xa9]);
});

t("WorkersKv.putBytes: writes the bytes with the options, readable as text when UTF-8", async () => {
  const kv = fakeKv();
  const store = new WorkersKv({ KV: kv });
  await store.putBytes("b", new Uint8Array([0, 255, 7]), putOpts({ metadata: new Map([["kind", "blob"]]) }));
  assert.deepEqual([...(await store.getBytes("b")).value], [0, 255, 7]);
  assert.deepEqual(kv.puts[0].options, { metadata: { kind: "blob" } });
  await store.putBytes("t", new TextEncoder().encode("hi"), putOpts());
  assert.deepEqual(await store.get("t"), Some("hi"));
});

t("WorkersKv.putValue: writes the JSON text with the options, and refuses a key over 512 bytes", async () => {
  const kv = fakeKv();
  const store = new WorkersKv({ KV: kv });
  await store.putValue("k", { user: "ada", roles: ["Admin"] }, putOpts({ metadata: new Map([["kind", "session"]]) }));
  // The stored text is `Json.encode`'s, so a plain `get` reads it back.
  assert.deepEqual(await store.get("k"), Some('{"user":"ada","roles":["Admin"]}'));
  assert.deepEqual(kv.puts[0].options, { metadata: { kind: "session" } });
  await assert.rejects(store.putValue("k".repeat(513), 1, putOpts()), /a key is at most 512 bytes/);
});

t("WorkersKv.getValue: the parsed JSON as an Option, None for a missing key, and a fault for text that is not JSON that does not name it", async () => {
  const kv = fakeKv();
  const store = new WorkersKv({ KV: kv });
  assert.deepEqual(await store.getValue("absent"), { kind: "None" });
  await store.put("k", '{"user":"ada"}');
  assert.deepEqual(await store.getValue("k"), { kind: "Some", value: { user: "ada" } });
  await store.put("bad", "secret, not json");
  await assert.rejects(store.getValue("bad"), (e) => /getValue returned a value that is not JSON/.test(e.message) && !/secret/.test(e.message));
});

t("WorkersKv.listPage: one page at a time, with each key's expiry and metadata, to a None cursor", async () => {
  const kv = fakeKv(2);
  const store = new WorkersKv({ KV: kv });
  for (const k of ["a", "b", "c"]) await store.put(k, k);
  kv.meta.set("a", { k: "v" });
  await store.putWith("b", "b", putOpts({ expiration: { tag: "At", instant: 4_000_000_000_000 } }));
  const first = await store.listPage({ prefix: None, cursor: None, limit: Some(2) });
  assert.deepEqual(first.keys.map((k) => k.name), ["a", "b"]);
  assert.deepEqual([...first.keys[0].metadata], [["k", "v"]]);
  assert.deepEqual(first.keys[0].expiration, None);
  assert.deepEqual(first.keys[1].expiration, Some(4_000_000_000_000));
  assert.equal(first.cursor.tag, "Some");
  const second = await store.listPage({ prefix: None, cursor: first.cursor, limit: Some(2) });
  assert.deepEqual(second.keys.map((k) => k.name), ["c"]);
  assert.deepEqual(second.cursor, None);
  for (const bad of [0, 1001, 1.5]) {
    await assert.rejects(store.listPage({ prefix: None, cursor: None, limit: Some(bad) }), /1 to 1000 keys/);
  }
});

// P4a (#2602): `WorkersD1`, against a fake of Cloudflare's D1 binding:
// `prepare(sql).bind(...values)` and a statement's `all`/`first`/`run`, each
// answering what the fake was given, and `batch(statements)`. It records each
// statement's SQL and bound values; `fail` makes every call reject with it.
function fakeD1({ rows = [], meta = { changes: 0, last_row_id: 0 }, fail } = {}) {
  const seen = [];
  const batches = [];
  const statement = (sql, values) => ({
    sql,
    values,
    bind: (...v) => statement(sql, v),
    async all() {
      seen.push({ sql, values });
      if (fail) throw fail;
      return { results: rows, meta };
    },
    async first() {
      seen.push({ sql, values });
      if (fail) throw fail;
      return rows[0] ?? null;
    },
    async run() {
      seen.push({ sql, values });
      if (fail) throw fail;
      return { results: [], meta };
    },
  });
  return {
    seen,
    batches,
    prepare: (sql) => statement(sql, []),
    async batch(statements) {
      batches.push(statements.map((s) => ({ sql: s.sql, values: s.values })));
      if (fail) throw fail;
      return statements.map(() => ({ results: [], meta }));
    },
  };
}

const d1 = (db) => new WorkersD1({ D1_ORDERS: db }, "D1_ORDERS");
const text = (value) => ({ tag: "Text", value });

t("WorkersD1: binds each SqlValue positionally, a Boolean as 1 or 0", async () => {
  const db = fakeD1();
  const bytes = new Uint8Array([1, 2]);
  await d1(db).run("INSERT INTO t VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)", [
    { tag: "Null" },
    { tag: "Integer", value: 7 },
    { tag: "Real", value: 1.5 },
    text("a"),
    { tag: "Blob", value: bytes },
    { tag: "Boolean", value: true },
    { tag: "Boolean", value: false },
  ]);
  assert.deepEqual(db.seen, [
    { sql: "INSERT INTO t VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)", values: [null, 7, 1.5, "a", bytes, 1, 0] },
  ]);
});

t("WorkersD1: a Numeric binds as its canonical text and a Timestamp as epoch milliseconds (#4046)", async () => {
  const db = fakeD1();
  const dec = { coefficient: 1250n, scale: 2 };
  await d1(db).run("INSERT INTO t VALUES (?1, ?2)", [{ tag: "Numeric", value: dec }, { tag: "Timestamp", value: 1_700_000_000_000 }]);
  assert.deepEqual(db.seen, [{ sql: "INSERT INTO t VALUES (?1, ?2)", values: ["12.50", 1_700_000_000_000] }]);
});

t("WorkersD1.all: the rows as JSON, each blob as standard base64 whatever its shape", async () => {
  const ab = new Uint8Array([0xfb, 0xff]).buffer;
  const db = fakeD1({
    rows: [
      { id: "a", n: 1, f: 0.5, none: null, ab, view: new Uint8Array([104, 105]), arr: [0, 255] },
    ],
  });
  const r = await d1(db).all("SELECT * FROM t", []);
  assert.equal(r.tag, "Ok");
  assert.deepEqual(JSON.parse(r.value), [
    { id: "a", n: 1, f: 0.5, none: null, ab: "+/8=", view: "aGk=", arr: "AP8=" },
  ]);
  assert.deepEqual(await d1(fakeD1()).all("SELECT 1 WHERE 0", []), { tag: "Ok", value: "[]" });
});

t("WorkersD1.first: one row as JSON, or None", async () => {
  const one = await d1(fakeD1({ rows: [{ id: "a" }, { id: "b" }] })).first("SELECT id FROM t", []);
  assert.deepEqual(one, { tag: "Ok", value: Some(JSON.stringify({ id: "a" })) });
  assert.deepEqual(await d1(fakeD1()).first("SELECT id FROM t", []), { tag: "Ok", value: None });
});

t("WorkersD1.run: what the write changed", async () => {
  const r = await d1(fakeD1({ meta: { changes: 3, last_row_id: 9 } })).run("DELETE FROM t", []);
  assert.deepEqual(r, { tag: "Ok", value: { changes: 3, lastRowId: 9 } });
});

t("WorkersD1: a constraint failure is Constraint, any other failure Failed, never a fault", async () => {
  const unique = new Error("D1_ERROR: UNIQUE constraint failed: t.id: SQLITE_CONSTRAINT");
  const syntax = new Error('D1_ERROR: near "SELEC": syntax error at offset 0: SQLITE_ERROR');
  assert.deepEqual(await d1(fakeD1({ fail: unique })).run("INSERT …", []), {
    tag: "Err",
    error: { tag: "Constraint", message: unique.message },
  });
  for (const op of [(d) => d.all("SELEC", []), (d) => d.first("SELEC", []), (d) => d.run("SELEC", [])]) {
    assert.deepEqual(await op(d1(fakeD1({ fail: syntax }))), {
      tag: "Err",
      error: { tag: "Failed", message: syntax.message },
    });
  }
});

t("WorkersD1.batch: one platform batch, a run per statement, or the failure", async () => {
  const db = fakeD1({ meta: { changes: 1, last_row_id: 2 } });
  const r = await d1(db).batch([
    { sql: "UPDATE t SET n = n - 1 WHERE id = ?1", params: [text("a")] },
    { sql: "UPDATE t SET n = n + 1 WHERE id = ?1", params: [text("b")] },
  ]);
  assert.deepEqual(r, { tag: "Ok", value: [{ changes: 1, lastRowId: 2 }, { changes: 1, lastRowId: 2 }] });
  assert.deepEqual(db.batches, [
    [
      { sql: "UPDATE t SET n = n - 1 WHERE id = ?1", values: ["a"] },
      { sql: "UPDATE t SET n = n + 1 WHERE id = ?1", values: ["b"] },
    ],
  ]);
  // D1 refuses an empty batch; an empty one is nothing to do.
  assert.deepEqual(await d1(db).batch([]), { tag: "Ok", value: [] });
  assert.equal(db.batches.length, 1);
  const failing = fakeD1({ fail: new Error("D1_ERROR: CHECK constraint failed: n >= 0: SQLITE_CONSTRAINT") });
  assert.equal((await d1(failing).batch([{ sql: "UPDATE t", params: [] }])).error.tag, "Constraint");
});

t("WorkersD1: a missing binding names it", async () => {
  await assert.rejects(
    new WorkersD1({}, "D1_ORDERS").all("SELECT 1", []),
    /requires a D1 database binding \(env\.D1_ORDERS\)/,
  );
});

// #3300: `WorkersVersion`, against a fake of Cloudflare's Version metadata
// binding: `{ id, tag, timestamp }`, the timestamp an ISO-8601 string and the
// tag empty when the version has none.
t("WorkersVersion.current: reads the bare binding, the tag as an option and the timestamp as epoch milliseconds", async () => {
  const env = { CF_VERSION_METADATA: { id: "a1b2", tag: "v1.4.0", timestamp: "2026-11-11T09:30:00.000Z" } };
  assert.deepEqual(await new WorkersVersion(env).current(), {
    id: "a1b2",
    tag: Some("v1.4.0"),
    deployed: Date.UTC(2026, 10, 11, 9, 30),
  });
  const untagged = { CF_VERSION_METADATA: { id: "c3d4", tag: "", timestamp: "1970-01-01T00:00:00.000Z" } };
  assert.deepEqual(await new WorkersVersion(untagged).current(), { id: "c3d4", tag: None, deployed: 0 });
});

t("WorkersVersion.current: a missing binding or an unreadable timestamp faults", async () => {
  await assert.rejects(new WorkersVersion({}).current(), /\[version_metadata\]/);
  const bad = { CF_VERSION_METADATA: { id: "x", tag: "", timestamp: "yesterday" } };
  await assert.rejects(new WorkersVersion(bad).current(), /not a date/);
});

// #3515: `WorkersImages`, against a fake of Cloudflare's Images binding:
// `input(stream)` starts a pipeline that records `transform` and `draw` steps,
// and `output({ format })` resolves a result with `image()` (a stream) and
// `contentType()`. A refusal is a thrown `ImagesError` carrying a numeric
// `code` (Cloudflare's workers-types), and the code is also read from a message
// that opens with it.
function fakeImages(opts = {}) {
  const calls = [];
  const read = async (stream) => new Uint8Array(await new Response(stream).arrayBuffer());
  const chain = (source, steps) => ({
    source,
    steps,
    transform(o) {
      return chain(source, [...steps, { transform: o }]);
    },
    draw(overlay, o) {
      return chain(source, [...steps, { draw: overlay, options: o }]);
    },
    async output(o) {
      const bytes = await read(source);
      const overlays = [];
      for (const st of steps) if (st.draw) overlays.push(await read(st.draw.source));
      calls.push({ bytes, steps: steps.map((st) => (st.draw ? { draw: true, options: st.options } : st)), overlays, output: o });
      if (opts.throws !== undefined) throw opts.throws;
      return {
        image: () => new Blob([new Uint8Array([9, 9])]).stream(),
        contentType: () => o.format,
      };
    },
  });
  return {
    calls,
    input: (stream) => chain(stream, []),
    async info(stream) {
      calls.push({ info: await read(stream) });
      if (opts.throws !== undefined) throw opts.throws;
      return opts.info;
    },
  };
}
const imgOpts = (o = {}) => ({ width: None, height: None, fit: None, rotate: None, blur: None, overlays: [], ...o });
const outOpts = (o = {}) => ({ format: { tag: "Webp" }, quality: None, ...o });
const IMG = new Uint8Array([1, 2, 3]);

t("WorkersImages.transform: builds the pipeline and returns the bytes and content type", async () => {
  const images = fakeImages();
  const logo = { image: new Uint8Array([7]), opacity: Some(0.5), top: None, left: None, bottom: Some(8), right: Some(8), repeat: false };
  const r = await new WorkersImages({ IMAGES: images }).transform(
    IMG,
    imgOpts({ width: Some(256), height: Some(128), fit: Some({ tag: "ScaleDown" }), rotate: Some(90), blur: Some(5), overlays: [logo] }),
    outOpts({ quality: Some(80) }),
  );
  assert.deepEqual(r, { tag: "Ok", value: { body: new Uint8Array([9, 9]), contentType: "image/webp" } });
  const [c] = images.calls;
  assert.deepEqual(c.bytes, IMG);
  assert.deepEqual(c.steps, [
    { transform: { width: 256, height: 128, fit: "scale-down", rotate: 90, blur: 5 } },
    { draw: true, options: { opacity: 0.5, bottom: 8, right: 8 } },
  ]);
  assert.deepEqual(c.overlays, [new Uint8Array([7])]);
  assert.deepEqual(c.output, { format: "image/webp", quality: 80 });
});

t("WorkersImages.transform: every format and fit has its wire name, and no options means no transform step", async () => {
  const images = fakeImages();
  const wb = new WorkersImages({ IMAGES: images });
  for (const [tag, mime] of [["Jpeg", "image/jpeg"], ["Png", "image/png"], ["Webp", "image/webp"], ["Avif", "image/avif"], ["Gif", "image/gif"]]) {
    await wb.transform(IMG, imgOpts(), outOpts({ format: { tag } }));
    assert.deepEqual(images.calls.at(-1).output, { format: mime });
    assert.deepEqual(images.calls.at(-1).steps, []);
  }
  for (const [tag, wire] of [["ScaleDown", "scale-down"], ["Contain", "contain"], ["Cover", "cover"], ["Crop", "crop"], ["Pad", "pad"], ["Squeeze", "squeeze"]]) {
    await wb.transform(IMG, imgOpts({ fit: Some({ tag }) }), outOpts());
    assert.deepEqual(images.calls.at(-1).steps, [{ transform: { fit: wire } }]);
  }
});

t("WorkersImages.transform: obvious invalid input is InvalidImage and never reaches the platform", async () => {
  const images = fakeImages();
  const wb = new WorkersImages({ IMAGES: images });
  const overlay = (o = {}) => ({ image: new Uint8Array([7]), opacity: None, top: None, left: None, bottom: None, right: None, repeat: false, ...o });
  const bad = async (image, options, output) => (await wb.transform(image, options, output)).error;
  const invalid = (m) => ({ tag: "InvalidImage", message: m });
  assert.deepEqual(await bad(new Uint8Array(0), imgOpts(), outOpts()), invalid("the image is empty"));
  assert.deepEqual(await bad(IMG, imgOpts({ width: Some(0) }), outOpts()), invalid("width must be a whole number of pixels, at least 1, not 0"));
  assert.deepEqual(await bad(IMG, imgOpts({ height: Some(-3) }), outOpts()), invalid("height must be a whole number of pixels, at least 1, not -3"));
  assert.deepEqual(await bad(IMG, imgOpts({ rotate: Some(45) }), outOpts()), invalid("rotate must be 90, 180 or 270, not 45"));
  assert.deepEqual(await bad(IMG, imgOpts(), outOpts({ quality: Some(0) })), invalid("quality must be a whole number from 1 to 100, not 0"));
  assert.deepEqual(await bad(IMG, imgOpts(), outOpts({ quality: Some(101) })), invalid("quality must be a whole number from 1 to 100, not 101"));
  assert.deepEqual(await bad(IMG, imgOpts({ overlays: [overlay({ opacity: Some(1.5) })] }), outOpts()), invalid("overlay 0: opacity must be from 0 to 1, not 1.5"));
  assert.deepEqual(await bad(IMG, imgOpts({ overlays: [overlay(), overlay({ left: Some(1), right: Some(1) })] }), outOpts()), invalid("overlay 1: left and right cannot both be set"));
  assert.deepEqual(await bad(IMG, imgOpts({ overlays: [overlay({ top: Some(1), bottom: Some(1) })] }), outOpts()), invalid("overlay 0: top and bottom cannot both be set"));
  assert.deepEqual(await bad(IMG, imgOpts({ overlays: [overlay({ image: new Uint8Array(0) })] }), outOpts()), invalid("overlay 0: the image is empty"));
  assert.deepEqual(images.calls, []);
});

t("WorkersImages.transform: a platform error is mapped by its code, any other is ImagesFailed with its message", async () => {
  const failure = async (e) => (await new WorkersImages({ IMAGES: fakeImages({ throws: e }) }).transform(IMG, imgOpts(), outOpts())).error;
  const coded = (code, message = "boom") => Object.assign(new Error(message), { name: "ImagesError", code });
  assert.deepEqual(await failure(coded(9412, "not an image")), { tag: "InvalidImage", message: "not an image" });
  assert.deepEqual(await failure(coded(9401)), { tag: "InvalidImage", message: "boom" });
  assert.deepEqual(await failure(coded(9432)), { tag: "InvalidImage", message: "boom" });
  // 9402 is "too large or the connection was interrupted": only a message about size is the caller's.
  assert.deepEqual(await failure(coded(9402, "The image is too large")), { tag: "ImageTooLarge" });
  assert.deepEqual(await failure(coded(9402, "connection interrupted")), { tag: "ImagesFailed", message: "connection interrupted" });
  assert.deepEqual(await failure(coded(9413)), { tag: "ImageTooLarge" });
  assert.deepEqual(await failure(coded(9520)), { tag: "UnsupportedImage" });
  assert.deepEqual(await failure(coded(9422, "usage limit")), { tag: "ImagesFailed", message: "usage limit" });
  assert.deepEqual(await failure(coded(9529, "timed out")), { tag: "ImagesFailed", message: "timed out" });
  // A `code` that is a string, or only the message's opening code, still maps.
  assert.deepEqual(await failure(Object.assign(new Error("x"), { code: "9412" })), { tag: "InvalidImage", message: "x" });
  assert.deepEqual(await failure(new Error("ImagesError: 9413: too big")), { tag: "ImageTooLarge" });
  assert.deepEqual(await failure(new Error("9520: format")), { tag: "UnsupportedImage" });
  // Only a code that opens the message is one.
  assert.deepEqual(await failure(new Error("id 9412 failed")), { tag: "ImagesFailed", message: "id 9412 failed" });
  assert.deepEqual(await failure(new Error("something new")), { tag: "ImagesFailed", message: "something new" });
  assert.deepEqual(await failure("odd"), { tag: "ImagesFailed", message: "odd" });
});

t("WorkersImages.info: a raster image is its format and size, an SVG has none", async () => {
  const info = async (reply) => new WorkersImages({ IMAGES: fakeImages({ info: reply }) }).info(IMG);
  const raster = (mime, format) => info({ format: mime, fileSize: 1234, width: 640, height: 480 }).then((r) => [r, format]);
  for (const [mime, tag] of [["image/jpeg", "Jpeg"], ["image/png", "Png"], ["image/webp", "Webp"], ["image/avif", "Avif"], ["image/gif", "Gif"], ["image/heic", "Heic"]]) {
    const [r] = await raster(mime, tag);
    assert.deepEqual(r, { tag: "Ok", value: { tag: "Raster", format: { tag: tag }, width: 640, height: 480, size: 1234 } });
  }
  assert.deepEqual(await info({ format: "image/svg+xml" }), { tag: "Ok", value: { tag: "Svg" } });
  // A format `ImageFormat` does not name, or a raster with no size, is a failure, not a guess.
  assert.deepEqual((await info({ format: "image/jxl", fileSize: 1, width: 1, height: 1 })).error.tag, "ImagesFailed");
  assert.deepEqual((await info({ format: "image/png" })).error.tag, "ImagesFailed");
});

t("WorkersImages.info: an empty image is InvalidImage without calling the platform, and a platform error maps by code", async () => {
  const images = fakeImages({ info: { format: "image/png", fileSize: 1, width: 1, height: 1 } });
  assert.deepEqual(await new WorkersImages({ IMAGES: images }).info(new Uint8Array(0)), { tag: "Err", error: { tag: "InvalidImage", message: "the image is empty" } });
  assert.deepEqual(images.calls, []);
  const coded = (code) => Object.assign(new Error("boom"), { name: "ImagesError", code });
  const failure = async (e) => (await new WorkersImages({ IMAGES: fakeImages({ throws: e }) }).info(IMG)).error;
  assert.deepEqual(await failure(coded(9412)), { tag: "InvalidImage", message: "boom" });
  assert.deepEqual(await failure(coded(9413)), { tag: "ImageTooLarge" });
  assert.deepEqual(await failure(coded(9520)), { tag: "UnsupportedImage" });
  assert.deepEqual(await failure(new Error("odd")), { tag: "ImagesFailed", message: "odd" });
});

t("WorkersImages.transform: Heic is read-only, so asking for it as an output is InvalidImage", async () => {
  const images = fakeImages();
  const r = await new WorkersImages({ IMAGES: images }).transform(IMG, imgOpts(), outOpts({ format: { tag: "Heic" } }));
  assert.deepEqual(r, { tag: "Err", error: { tag: "InvalidImage", message: "Heic cannot be written as an output format" } });
  assert.deepEqual(images.calls, []);
});

t("WorkersImages.transform: the integration double's not-stubbed fault is rethrown, not returned as an error", async () => {
  const notStubbed = Object.assign(new Error("bynk: the `Images` binding is not stubbed"), { bynkNotStubbed: true });
  const wb = new WorkersImages({ IMAGES: fakeImages({ throws: notStubbed, info: undefined }) });
  await assert.rejects(wb.transform(IMG, imgOpts(), outOpts()), /not stubbed/);
  await assert.rejects(wb.info(IMG), /not stubbed/);
  // An unknown fit is refused before the platform, like an unknown format.
  const r = await new WorkersImages({ IMAGES: fakeImages() }).transform(IMG, imgOpts({ fit: Some({ tag: "Zoom" }) }), outOpts());
  assert.deepEqual(r, { tag: "Err", error: { tag: "InvalidImage", message: "the fit Zoom has no wire name in this binding" } });
});

async function* imageChunks(parts, log = []) {
  try {
    for (const p of parts) yield p;
  } finally {
    log.push("released");
  }
}
const drainBytes = async (it) => {
  const out = [];
  for await (const c of it) out.push(...c);
  return out;
};

t("WorkersImages.transformStream: reads the input stream, gives the output as a stream, and builds the same pipeline", async () => {
  const images = fakeImages();
  const r = await new WorkersImages({ IMAGES: images }).transformStream(imageChunks([new Uint8Array([1, 2]), new Uint8Array([3])]), imgOpts({ width: Some(64) }), outOpts());
  assert.equal(r.tag, "Ok");
  assert.equal(r.value.contentType, "image/webp");
  assert.deepEqual(await drainBytes(r.value.body), [9, 9]);
  assert.deepEqual(images.calls[0].bytes, new Uint8Array([1, 2, 3]));
  assert.deepEqual(images.calls[0].steps, [{ transform: { width: 64 } }]);
  assert.deepEqual(images.calls[0].output, { format: "image/webp" });
});

t("WorkersImages.transformStream: a bad option is InvalidImage before anything is read, the iterator is closed and the stream is claimed", async () => {
  const images = fakeImages();
  let pulled = 0;
  let closed = 0;
  const source = {
    [Symbol.asyncIterator]() {
      return {
        async next() {
          pulled += 1;
          return { done: true, value: undefined };
        },
        async return() {
          closed += 1;
          return { done: true, value: undefined };
        },
      };
    },
  };
  const wb = new WorkersImages({ IMAGES: images });
  const r = await wb.transformStream(source, imgOpts({ width: Some(0) }), outOpts());
  assert.equal(r.tag, "Err");
  assert.equal(r.error.tag, "InvalidImage");
  assert.deepEqual(images.calls, []);
  assert.equal(pulled, 0, "nothing is read from a refused source");
  assert.equal(closed, 1, "the iterator is closed");
  // Claimed even though refused: a second use of the same stream is the fault.
  await assert.rejects(wb.transformStream(source, imgOpts(), outOpts()), /read only once/);
});

t("WorkersImages.transformStream: a producer that throws stays a fault, it is not the platform's refusal", async () => {
  async function* failing() {
    yield new Uint8Array([1]);
    throw new Error("producer broke");
  }
  // A fake that reads its input like the platform does, so the producer's failure surfaces from `output()`.
  const images = fakeImages();
  const wb = new WorkersImages({ IMAGES: images });
  await assert.rejects(wb.transformStream(failing(), imgOpts(), outOpts()), /producer broke/);
});

t("WorkersImages.transformStream: a platform refusal before the stream starts is an error value, and the not-stubbed fault is rethrown", async () => {
  const refused = Object.assign(new Error("not an image"), { name: "ImagesError", code: 9412 });
  const r = await new WorkersImages({ IMAGES: fakeImages({ throws: refused }) }).transformStream(imageChunks([new Uint8Array([1])]), imgOpts(), outOpts());
  assert.deepEqual(r, { tag: "Err", error: { tag: "InvalidImage", message: "not an image" } });
  const notStubbed = Object.assign(new Error("not stubbed"), { bynkNotStubbed: true });
  await assert.rejects(new WorkersImages({ IMAGES: fakeImages({ throws: notStubbed }) }).transformStream(imageChunks([new Uint8Array([1])]), imgOpts(), outOpts()), /not stubbed/);
});

t("WorkersImages.transformStream: an input stream can be read only once", async () => {
  const input = imageChunks([new Uint8Array([1])]);
  const wb = new WorkersImages({ IMAGES: fakeImages() });
  await wb.transformStream(input, imgOpts(), outOpts());
  await assert.rejects(wb.transformStream(input, imgOpts(), outOpts()), /read only once/);
});

t("WorkersImages: a Worker without the binding faults, naming the stanza", async () => {
  await assert.rejects(new WorkersImages({}).transform(IMG, imgOpts(), outOpts()), /\[images\] wrangler stanza/);
});

// #3478: `WorkersAi`, against a fake of Cloudflare's AI binding: `run(model,
// input)` resolves the model's output, or rejects with an error whose message
// carries the platform's internal code (the Workers AI errors page gives the
// codes, not the thrown object's fields, so both a numeric `code` and a code in
// the message are read).
function fakeAi(reply) {
  const calls = [];
  return {
    calls,
    async run(model, input) {
      calls.push({ model, input });
      if (reply instanceof Error) throw reply;
      if (reply?.throws !== undefined) throw reply.throws;
      return reply;
    },
  };
}

t("WorkersAi.run: passes the model and the parsed input, and returns the reply as JSON text", async () => {
  const ai = fakeAi({ response: "bonjour" });
  const r = await new WorkersAi({ AI: ai }).run("@cf/meta/llama-3.2-1b-instruct", '{"prompt":"hi","max_tokens":8}');
  assert.deepEqual(r, { tag: "Ok", value: '{"response":"bonjour"}' });
  assert.deepEqual(ai.calls, [{ model: "@cf/meta/llama-3.2-1b-instruct", input: { prompt: "hi", max_tokens: 8 } }]);
});

t("WorkersAi.run: a documented platform code is a typed error, any other a failure with its message", async () => {
  const failure = async (e) => (await new WorkersAi({ AI: fakeAi(e) }).run("@cf/x/y", "{}")).error;
  assert.deepEqual(await failure(new Error("5007: No such model `@cf/x/y` or task")), { tag: "ModelNotFound" });
  assert.deepEqual(await failure(new Error("3042: The model name is invalid")), { tag: "ModelNotFound" });
  assert.deepEqual(await failure(new Error("5028: `@cf/x/y` was deprecated")), { tag: "ModelNotFound" });
  assert.deepEqual(await failure(new Error("3036: used up")), { tag: "QuotaExceeded" });
  assert.deepEqual(await failure(new Error("5035: requires a plan")), { tag: "QuotaExceeded" });
  assert.deepEqual(await failure(new Error("3040: Capacity temporarily exceeded")), { tag: "Overloaded" });
  assert.deepEqual(await failure(new Error("AiError: 3040: Capacity temporarily exceeded")), { tag: "Overloaded" });
  assert.deepEqual(await failure(Object.assign(new Error("bad"), { code: 5004 })), { tag: "InvalidInput", message: "bad" });
  assert.deepEqual(await failure(Object.assign(new Error("bad"), { code: "3006" })), { tag: "InvalidInput", message: "bad" });
  assert.deepEqual(await failure(new Error("3007: Request timeout")), { tag: "AiFailed", message: "3007: Request timeout" });
  assert.deepEqual(await failure(new Error("something new")), { tag: "AiFailed", message: "something new" });
  assert.deepEqual(await failure({ throws: "odd" }), { tag: "AiFailed", message: "odd" });
  // Only a code that opens the message is one: a number elsewhere in it is not.
  assert.deepEqual(await failure(new Error("Model @cf/x/foo-3040 failed")), { tag: "AiFailed", message: "Model @cf/x/foo-3040 failed" });
  assert.deepEqual(await failure(new Error("input of 3003 tokens too long")), { tag: "AiFailed", message: "input of 3003 tokens too long" });
  // A number that merely sits in a longer one is not a code.
  assert.deepEqual(await failure(new Error("id 350071 failed")), { tag: "AiFailed", message: "id 350071 failed" });
});

// Observed on a real account (#3478, W39): the binding throws an `Error` named
// `AiError` (constructor `InferenceUpstreamError`) with no `code` property and a
// message that opens with the platform's code.
t("WorkersAi.run: the error a live binding throws is read from its message, 5006 included", async () => {
  class InferenceUpstreamError extends Error {
    constructor(message) {
      super(message);
      this.name = "AiError";
    }
  }
  const live = (message) => new InferenceUpstreamError(message);
  const failure = async (e) => (await new WorkersAi({ AI: fakeAi(e) }).run("@cf/x/y", "{}")).error;
  assert.equal("code" in live("5007: x"), false);
  assert.deepEqual(await failure(live("5007: No such model @cf/nobody/no-such-model or task")), { tag: "ModelNotFound" });
  assert.deepEqual(await failure(live("5028: @cf/x/y was deprecated on 2026-05-30. See the model catalog for alternatives: https://developers.cloudflare.com/workers-ai/models/")), { tag: "ModelNotFound" });
  const rejected = "5006: Error: oneOf at '/' not met, 0 matches: required properties at '/' are 'prompt', required properties at '/' are 'messages'";
  assert.deepEqual(await failure(live(rejected)), { tag: "InvalidInput", message: rejected });
});

t("WorkersAi.run: a live stream (input with stream: true) is cancelled and is a failure", async () => {
  let cancelled = false;
  const stream = new ReadableStream({ cancel() { cancelled = true; } });
  const r = await new WorkersAi({ AI: fakeAi(stream) }).run("@cf/x/y", '{"stream":true}');
  assert.equal(r.tag, "Err");
  assert.equal(cancelled, true);
});

t("WorkersAi.run: a binary reply is a failure, not a fault", async () => {
  for (const bytes of [new Uint8Array([1, 2]), new ArrayBuffer(2), new ReadableStream()]) {
    const r = await new WorkersAi({ AI: fakeAi(bytes) }).run("@cf/x/y", "{}");
    assert.deepEqual(r.error, { tag: "AiFailed", message: "model returned binary data; run supports JSON replies only" });
  }
});

t("WorkersAi.run: a bad model id, an input that is not a JSON object and a missing binding fault", async () => {
  const ai = new WorkersAi({ AI: fakeAi({}) });
  for (const model of ["", "has space", "a".repeat(129), "bad\u00e9"]) {
    await assert.rejects(ai.run(model, "{}"), /not a model id/);
  }
  for (const input of ["not json", "[1]", "3", "null", '"s"']) {
    await assert.rejects(ai.run("@cf/x/y", input), /`input`/);
  }
  await assert.rejects(new WorkersAi({}).run("@cf/x/y", "{}"), /\[ai\]/);
});

const chat = (role, content) => ({ role: { tag: role }, content });
const request = (extra = {}) => ({ messages: [chat("User", "hi")], maxTokens: None, temperature: None, topP: None, seed: None, ...extra });

t("WorkersAi.generate: sends the messages with lower-case roles and only the settings given, and reads text and usage", async () => {
  const ai = fakeAi({ response: "hello", usage: { prompt_tokens: 3, completion_tokens: 2, total_tokens: 5 } });
  const r = await new WorkersAi({ AI: ai }).generate(
    "@cf/meta/llama-3.2-1b-instruct",
    request({ messages: [chat("System", "be brief"), chat("User", "hi"), chat("Assistant", "hey")], maxTokens: Some(64), temperature: Some(0.5), topP: Some(0.9), seed: Some(7) }),
  );
  assert.deepEqual(r, { tag: "Ok", value: { text: "hello", usage: Some({ promptTokens: 3, completionTokens: 2 }) } });
  assert.deepEqual(ai.calls[0].input, {
    messages: [{ role: "system", content: "be brief" }, { role: "user", content: "hi" }, { role: "assistant", content: "hey" }],
    max_tokens: 64,
    temperature: 0.5,
    top_p: 0.9,
    seed: 7,
  });
  const plain = fakeAi({ response: "ok" });
  await new WorkersAi({ AI: plain }).generate("@cf/x/y", request());
  assert.deepEqual(plain.calls[0].input, { messages: [{ role: "user", content: "hi" }] });
});

t("WorkersAi.generate: a missing or odd usage is None, and a reply that is not text is a BadReply", async () => {
  const gen = async (reply) => new WorkersAi({ AI: fakeAi(reply) }).generate("@cf/x/y", request());
  assert.deepEqual((await gen({ response: "t" })).value, { text: "t", usage: None });
  assert.deepEqual((await gen({ response: "t", usage: { prompt_tokens: "3" } })).value.usage, None);
  assert.equal((await gen({ response: "" })).value.text, "");
  for (const bad of [{}, { response: 5 }, { response: null, tool_calls: [] }, { response: { a: 1 } }, "text", null, [1], new Uint8Array(2)]) {
    const r = await gen(bad);
    assert.equal(r.error?.tag, "BadReply", JSON.stringify(bad));
  }
  let cancelled = false;
  const r = await gen(new ReadableStream({ cancel() { cancelled = true; } }));
  assert.equal(r.error.tag, "BadReply");
  assert.equal(cancelled, true);
});

// Shapes observed on a real account (#3478, W39) for a `messages` request.
t("WorkersAi.generate: reads `choices[0].message.content` when there is no `response`, and prefers `response` when both are there", async () => {
  const gen = async (reply) => new WorkersAi({ AI: fakeAi(reply) }).generate("@cf/x/y", request());
  const usage = { prompt_tokens: 36, completion_tokens: 3, total_tokens: 39, prompt_tokens_details: { cached_tokens: 0 }, neurons: 0.09 };
  // granite 4.0 micro: OpenAI-style only.
  const granite = { id: "chatcmpl-1", object: "chat.completion", model: "@cf/ibm-granite/granite-4.0-h-micro", choices: [{ index: 0, message: { role: "assistant", content: "Hello!", refusal: null }, finish_reason: "stop" }], usage };
  assert.deepEqual((await gen(granite)).value, { text: "Hello!", usage: Some({ promptTokens: 36, completionTokens: 3 }) });
  // llama 3.1 8b fast: both; `response` is read.
  const both = { ...granite, choices: [{ index: 0, message: { role: "assistant", content: "from choices" } }], response: "from response" };
  assert.equal((await gen(both)).value.text, "from response");
  // llama 3.2 1b: `response` only.
  assert.equal((await gen({ response: "Hi", usage })).value.text, "Hi");
  assert.deepEqual((await gen({ choices: [{ message: { content: "" } }] })).value, { text: "", usage: None });
  // A `response` that is there but not text does not block the fallback.
  assert.equal((await gen({ response: null, choices: [{ message: { content: "x" } }] })).value.text, "x");
  // Neither shape is a BadReply: no content, or content that is not text.
  for (const bad of [{ choices: [] }, { choices: [{}] }, { choices: [{ message: {} }] }, { choices: [{ message: { content: null } }] }, { choices: [{ message: { content: 5 } }] }, { choices: "x" }, { choices: [{ text: "completion shape" }] }]) {
    assert.equal((await gen(bad)).error?.tag, "BadReply", JSON.stringify(bad));
  }
});

t("WorkersAi.generate: a platform refusal is a typed error, and empty messages or a bad model fault", async () => {
  const ai = (e) => new WorkersAi({ AI: fakeAi(e) });
  assert.deepEqual((await ai(new Error("5007: No such model")).generate("@cf/x/y", request())).error, { tag: "ModelNotFound" });
  assert.deepEqual((await ai(new Error("3040: busy")).generate("@cf/x/y", request())).error, { tag: "Overloaded" });
  await assert.rejects(ai({}).generate("@cf/x/y", request({ messages: [] })), /at least one message/);
  await assert.rejects(ai({}).generate("", request()), /not a model id/);
  // A role this binding has no wire name for is refused, not sent as a guess.
  await assert.rejects(ai({}).generate("@cf/x/y", request({ messages: [chat("ToolCall", "x")] })), /no wire name/);
});

// #4099: the call behind `Ai.generateValue[T]`.
const SCHEMA = '{"type":"object","properties":{"n":{"type":"integer"}},"required":["n"]}';

t("WorkersAi.generateJson: sends the messages and the schema as `response_format`, and returns the reply's JSON text", async () => {
  const ai = fakeAi({ response: '{"n":1}' });
  const r = await new WorkersAi({ AI: ai }).generateJson("@cf/x/y", request({ maxTokens: Some(32) }), SCHEMA);
  assert.deepEqual(r, { tag: "Ok", value: '{"n":1}' });
  assert.deepEqual(ai.calls[0].input, {
    messages: [{ role: "user", content: "hi" }],
    max_tokens: 32,
    response_format: { type: "json_schema", json_schema: JSON.parse(SCHEMA) },
  });
});

t("WorkersAi.generateJson: a `response` that is already an object is written back as JSON text, and `choices` is the fallback", async () => {
  const gen = async (reply) => new WorkersAi({ AI: fakeAi(reply) }).generateJson("@cf/x/y", request(), SCHEMA);
  assert.deepEqual((await gen({ response: { n: 2 } })).value, '{"n":2}');
  assert.deepEqual((await gen({ choices: [{ message: { content: '{"n":3}' } }] })).value, '{"n":3}');
  // Neither is a BadReply, and it never carries the reply.
  for (const bad of [{}, { response: 5 }, { response: null }, { choices: [] }, "text", null]) {
    const r = await gen(bad);
    assert.equal(r.error?.tag, "BadReply", JSON.stringify(bad));
  }
});

t("WorkersAi.generateJson: a platform refusal (a model without response_format) is a typed error as it comes, and empty messages or a bad model fault", async () => {
  const ai = (e) => new WorkersAi({ AI: fakeAi(e) });
  const refused = "5006: this model does not take response_format";
  assert.deepEqual((await ai(new Error(refused)).generateJson("@cf/x/y", request(), SCHEMA)).error, { tag: "InvalidInput", message: refused });
  assert.deepEqual((await ai(new Error("3040: busy")).generateJson("@cf/x/y", request(), SCHEMA)).error, { tag: "Overloaded" });
  await assert.rejects(ai({}).generateJson("@cf/x/y", request({ messages: [] }), SCHEMA), /at least one message/);
  await assert.rejects(ai({}).generateJson("", request(), SCHEMA), /not a model id/);
});

t("WorkersAi.embed: sends the texts as a list and returns one vector per text in order", async () => {
  const ai = fakeAi({ shape: [2, 3], data: [[0.1, 0.2, 0.3], [1, 2, 3]], pooling: "mean" });
  const r = await new WorkersAi({ AI: ai }).embed("@cf/baai/bge-base-en-v1.5", ["a", "b"]);
  assert.deepEqual(r, { tag: "Ok", value: [[0.1, 0.2, 0.3], [1, 2, 3]] });
  assert.deepEqual(ai.calls, [{ model: "@cf/baai/bge-base-en-v1.5", input: { text: ["a", "b"] } }]);
  // No `shape` in the reply is fine: it is optional.
  assert.equal((await new WorkersAi({ AI: fakeAi({ data: [[1, 2], [3, 4]] }) }).embed("@cf/x/y", ["a", "b"])).tag, "Ok");
  // One text is still a list, so the reply is always a list of vectors.
  const one = fakeAi({ data: [[1]] });
  await new WorkersAi({ AI: one }).embed("@cf/x/y", ["only"]);
  assert.deepEqual(one.calls[0].input, { text: ["only"] });
});

t("WorkersAi.embed: a reply that is not one list of numbers per text is a BadReply, a refusal a typed error, and an empty batch a fault", async () => {
  const emb = async (reply, texts = ["a", "b"]) => new WorkersAi({ AI: fakeAi(reply) }).embed("@cf/x/y", texts);
  for (const bad of [{}, { data: "x" }, { data: [1, 2] }, { data: [[1], ["a"]] }, { data: [[1], [NaN]] }, { data: [[1]] }, { data: [[1], [2], [3]] }, { data: [[], []] }, { data: [[1, 2], [3]] }, { shape: [2, 3], data: [[1, 2], [3, 4]] }, { shape: [3, 2], data: [[1, 2], [3, 4]] }, [], "s", null]) {
    assert.equal((await emb(bad)).error?.tag, "BadReply", JSON.stringify(bad));
  }
  assert.deepEqual((await emb(new Error("5004: Invalid data"))).error, { tag: "InvalidInput", message: "5004: Invalid data" });
  assert.deepEqual((await emb(new Error("3036: used up"))).error, { tag: "QuotaExceeded" });
  await assert.rejects(emb({}, []), /at least one text/);
});

// #3478: `runStream`, against a fake whose reply is a `ReadableStream` of the
// bytes of a Server-Sent Events body, cut into the chunks the test chooses.
const sseBody = (chunks, { failAfter, onCancel, hold } = {}) => {
  const enc = new TextEncoder();
  let i = 0;
  return new ReadableStream({
    pull(controller) {
      if (failAfter !== undefined && i === failAfter) return controller.error(new Error("connection reset"));
      if (i < chunks.length) controller.enqueue(typeof chunks[i] === "string" ? enc.encode(chunks[i]) : chunks[i]);
      else if (hold) return new Promise(() => {});
      else controller.close();
      i += 1;
    },
    cancel() { onCancel?.(); },
  });
};
const collect = async (iterable) => {
  const out = [];
  for await (const e of iterable) out.push(e);
  return out;
};
const events = async (chunks, opts) => {
  const r = await new WorkersAi({ AI: fakeAi(sseBody(chunks, opts)) }).runStream("@cf/x/y", "{}");
  assert.equal(r.tag, "Ok");
  return collect(r.value);
};

t("WorkersAi.runStream: asks the model to stream and yields each event's data text, consuming [DONE]", async () => {
  const ai = fakeAi(sseBody(['data: {"response":"he"}\n\n', 'data: {"response":"llo"}\n\n', "data: [DONE]\n\n"]));
  const r = await new WorkersAi({ AI: ai }).runStream("@cf/meta/llama-3.2-1b-instruct", '{"prompt":"hi","stream":false}');
  assert.deepEqual(await collect(r.value), ['{"response":"he"}', '{"response":"llo"}']);
  // `stream: true` wins over whatever the input said.
  assert.deepEqual(ai.calls[0].input, { prompt: "hi", stream: true });
});

t("WorkersAi.runStream: decodes events however the bytes are cut, and accepts LF, CRLF and CR", async () => {
  const whole = 'data: {"a":"é"}\r\n\r\ndata: two\n\ndata: three\r\r';
  const bytes = new TextEncoder().encode(whole);
  // One byte at a time: boundaries fall inside a multi-byte character and inside a CRLF.
  const single = Array.from(bytes, (b) => new Uint8Array([b]));
  assert.deepEqual(await events(single), ['{"a":"é"}', "two", "three"]);
  assert.deepEqual(await events([whole]), ['{"a":"é"}', "two", "three"]);
});

t("WorkersAi.runStream: joins data lines, ignores other fields and comments, and gives a last event with no blank line after it", async () => {
  assert.deepEqual(await events([": keep-alive\n", "event: message\nid: 7\nretry: 5\ndata: a\ndata: b\n\n", "data:c\n\n", "data: last"]), ["a\nb", "c", "last"]);
  assert.deepEqual(await events(["\n\n\n: only a comment\n\n"]), []);
  assert.deepEqual(await events([]), []);
  // `[DONE]` ends the stream: nothing after it is read.
  assert.deepEqual(await events(["data: one\n\ndata: [DONE]\n\ndata: late\n\n"]), ["one"]);
});

t("WorkersAi.runStream: a failure before the stream is an Err, a model that does not stream is AiFailed, and the binding faults on a bad input", async () => {
  const run = (reply, input = "{}") => new WorkersAi({ AI: fakeAi(reply) }).runStream("@cf/x/y", input);
  assert.deepEqual((await run(new Error("5007: No such model"))).error, { tag: "ModelNotFound" });
  assert.deepEqual((await run(new Error("3036: used up"))).error, { tag: "QuotaExceeded" });
  assert.equal((await run({ response: "not a stream" })).error.tag, "AiFailed");
  await assert.rejects(run({}, "[1]"), /`input`/);
  await assert.rejects(run({}, "{}").then(() => new WorkersAi({}).runStream("@cf/x/y", "{}")), /\[ai\]/);
});

t("WorkersAi.runStream: a failure after the first event faults the stream, after the events already given", async () => {
  const r = await new WorkersAi({ AI: fakeAi(sseBody(["data: one\n\n", "data: two\n\n", "data: three\n\n"], { failAfter: 2 })) }).runStream("@cf/x/y", "{}");
  const seen = [];
  await assert.rejects(async () => { for await (const e of r.value) seen.push(e); }, /connection reset/);
  assert.deepEqual(seen, ["one", "two"]);
});

t("WorkersAi.runStream: return() cancels at once even while a read is in flight, and the pending next() ends", async () => {
  // A model that is only sending keep-alive comments: `next()` is parked in a
  // read that yields no event. A generator would queue `return()` behind it.
  let cancels = 0;
  const body = sseBody([": keep-alive\n"], { hold: true, onCancel: () => { cancels += 1; } });
  const r = await new WorkersAi({ AI: fakeAi(body) }).runStream("@cf/x/y", "{}");
  const iterator = r.value[Symbol.asyncIterator]();
  const pending = iterator.next();
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(await iterator.return(), { done: true, value: undefined });
  assert.equal(cancels, 1);
  assert.deepEqual(await pending, { done: true, value: undefined });
  // Done stays done.
  assert.deepEqual(await iterator.next(), { done: true, value: undefined });
});

t("WorkersAi.runStream: abandoning the stream, or reaching [DONE], cancels the model's", async () => {
  let cancels = 0;
  const onCancel = () => { cancels += 1; };
  const abandoned = await new WorkersAi({ AI: fakeAi(sseBody(["data: one\n\n", "data: two\n\n"], { onCancel, hold: true })) }).runStream("@cf/x/y", "{}");
  for await (const e of abandoned.value) { assert.equal(e, "one"); break; }
  assert.equal(cancels, 1);
  await events(["data: one\n\ndata: [DONE]\n\n"], { onCancel, hold: true });
  assert.equal(cancels, 2);
});

// #4100: `generate`, streamed: the text each event added.
const generateStream = (chunks, req = request()) => new WorkersAi({ AI: fakeAi(sseBody(chunks)) }).generateStream("@cf/meta/llama-3.2-1b-instruct", req);

t("WorkersAi.generateStream: sends the messages and settings as `generate` does, asks to stream, and yields each event's text", async () => {
  const ai = fakeAi(sseBody(['data: {"response":"he"}\n\n', 'data: {"response":"llo"}\n\n', "data: [DONE]\n\n"]));
  const r = await new WorkersAi({ AI: ai }).generateStream("@cf/x/y", request({ maxTokens: Some(16) }));
  assert.deepEqual(await collect(r.value), ["he", "llo"]);
  assert.deepEqual(ai.calls[0].input, { messages: [{ role: "user", content: "hi" }], max_tokens: 16, stream: true });
});

t("WorkersAi.generateStream: reads `choices[0].delta.content` too, and skips events that add no text", async () => {
  const r = await generateStream([
    'data: {"choices":[{"delta":{"role":"assistant"}}]}\n\n',
    'data: {"choices":[{"delta":{"content":"a"}}]}\n\n',
    'data: {"response":""}\n\n',
    'data: {"response":null}\n\n',
    'data: {"choices":[{"delta":{"content":""}}]}\n\n',
    'data: {"response":"b"}\n\n',
    'data: {"response":"","choices":[{"delta":{"content":"c"}}]}\n\n',
    'data: {"response":null,"choices":[{"delta":{"content":"d"}}]}\n\n',
    'data: {"id":"x","object":"chat.completion.chunk","created":1,"model":"m","choices":[],"usage":{"prompt_tokens":3}}\n\n',
    'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
    'data: {"usage":{"prompt_tokens":3,"completion_tokens":2}}\n\n',
    'data: {"usage":{"prompt_tokens":3,"completion_tokens":2},"p":"abcdef"}\n\n',
    "data: [DONE]\n\n",
  ]);
  assert.deepEqual(await collect(r.value), ["a", "b", "c", "d"]);
});

t("WorkersAi.generateStream: an event with no text that is not a known one faults the stream naming its keys and never its values", async () => {
  const r = await generateStream(['data: {"response":"ok"}\n\n', 'data: {"zeta":"secret user text","alpha":1}\n\n', 'data: {"response":"late"}\n\n']);
  const seen = [];
  let failure;
  try { for await (const d of r.value) seen.push(d); } catch (e) { failure = e; }
  assert.deepEqual(seen, ["ok"]);
  assert.match(failure.message, /keys: alpha, zeta/);
  assert.doesNotMatch(failure.message, /secret user text/);
  for (const bad of ["data: not json\n\n", "data: [1]\n\n", "data: 5\n\n"]) {
    const r2 = await generateStream([bad]);
    await assert.rejects(async () => { for await (const _ of r2.value) { /* drain */ } }, /an event is not (JSON|a JSON object)/);
  }
});

t("WorkersAi.generateStream: a refusal before the first event is an Err, a model that does not stream is AiFailed, and empty messages or a bad model fault", async () => {
  const run = (reply, req = request()) => new WorkersAi({ AI: fakeAi(reply) }).generateStream("@cf/x/y", req);
  assert.deepEqual((await run(new Error("5007: No such model"))).error, { tag: "ModelNotFound" });
  assert.deepEqual((await run(new Error("3040: busy"))).error, { tag: "Overloaded" });
  assert.equal((await run({ response: "not a stream" })).error.tag, "AiFailed");
  await assert.rejects(run({}, request({ messages: [] })), /at least one message/);
  await assert.rejects(new WorkersAi({ AI: fakeAi({}) }).generateStream("", request()), /not a model id/);
});

t("WorkersAi.generateStream: return() cancels the model's stream at once, even while the next event is awaited", async () => {
  let cancels = 0;
  const body = sseBody([": keep-alive\n"], { hold: true, onCancel: () => { cancels += 1; } });
  const r = await new WorkersAi({ AI: fakeAi(body) }).generateStream("@cf/x/y", request());
  const iterator = r.value[Symbol.asyncIterator]();
  const pending = iterator.next();
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(await iterator.return(), { done: true, value: undefined });
  assert.equal(cancels, 1);
  assert.deepEqual(await pending, { done: true, value: undefined });
});

// #3478: the one-time warning of a remote-only binding under `bynk dev`.
t("WorkersAi.run: warns once under bynk dev unless the project acknowledged it, and never in a deployment", async () => {
  const warnings = [];
  const original = console.warn;
  console.warn = (...args) => warnings.push(args.join(" "));
  try {
    const run = async (env) => new WorkersAi({ AI: fakeAi({ response: "x" }), ...env }).run("@cf/x/y", "{}");
    // Deployed: neither variable, so silence.
    assert.equal((await run({})).tag, "Ok");
    assert.deepEqual(warnings, []);
    // Acknowledged: `[dev] ai = "allow"` sets the variable.
    assert.equal((await run({ BYNK_DEV: "1", BYNK_DEV_ACK_AI: "allow" })).tag, "Ok");
    assert.deepEqual(warnings, []);
    // `bynk dev` without it: the call goes ahead, with a warning that links to Cloudflare and states no price.
    assert.equal((await run({ BYNK_DEV: "1" })).tag, "Ok");
    assert.equal(warnings.length, 1);
    assert.match(warnings[0], /may incur charges/);
    assert.match(warnings[0], /https:\/\/developers\.cloudflare\.com\/workers-ai\/platform\/pricing\//);
    assert.match(warnings[0], /ai = "allow"/);
    assert.doesNotMatch(warnings[0], /\$|free|neuron/i);
    // Once: a second call says nothing more.
    assert.equal((await run({ BYNK_DEV: "1" })).tag, "Ok");
    assert.equal(warnings.length, 1);
  } finally {
    console.warn = original;
  }
});

// #3301: `WorkersStoredSecret`, against a fake of Cloudflare's Secrets Store
// secret binding: `{ get() }`, which resolves the secret's value.
t("WorkersStoredSecret.get: reads the instance's own binding and returns the value unchanged", async () => {
  const calls = [];
  const secret = (value) => ({
    async get() {
      calls.push(value);
      return value;
    },
  });
  const env = { SECRET_STRIPE_KEY: secret("sk_one"), SECRET_WEBHOOK_KEY: secret("whsec_two") };
  const read = async (binding) => (await new WorkersStoredSecret(env, binding).get()).reveal();
  assert.equal(await read("SECRET_STRIPE_KEY"), "sk_one");
  assert.equal(await read("SECRET_WEBHOOK_KEY"), "whsec_two");
  // #4111: the value is a `Secret`, so it never shows its text.
  assert.equal(String(await new WorkersStoredSecret(env, "SECRET_STRIPE_KEY").get()), "<secret>");
  // Each read goes to the platform; the provider keeps no copy.
  assert.equal(await read("SECRET_STRIPE_KEY"), "sk_one");
  assert.deepEqual(calls, ["sk_one", "whsec_two", "sk_one", "sk_one"]);
});

t("WorkersStoredSecret.get: a missing binding names it and the stanza, and a platform refusal propagates", async () => {
  await assert.rejects(
    new WorkersStoredSecret({}, "SECRET_STRIPE_KEY").get(),
    /requires a Secrets Store binding \(env\.SECRET_STRIPE_KEY\).*\[\[secrets_store_secrets\]\]/,
  );
  const refusing = {
    SECRET_STRIPE_KEY: {
      async get() {
        throw new Error('Secret "stripe-live" not found');
      },
    },
  };
  await assert.rejects(new WorkersStoredSecret(refusing, "SECRET_STRIPE_KEY").get(), /not found/);
});

// #3302: `WorkersEmail`, against a fake of Cloudflare's `send_email` binding:
// `send(builder)` resolves `{ messageId }`, or rejects with an `Error` whose
// `code` names the refusal.
const mail = (over = {}) => ({
  from: "orders@shop.example",
  to: ["a@buyer.example"],
  cc: [],
  bcc: [],
  replyTo: None,
  subject: "Your order",
  text: Some("Thanks"),
  html: None,
  attachments: [],
  headers: new Map(),
  ...over,
});
const emailEnv = (impl) => {
  const sent = [];
  return {
    sent,
    env: {
      EMAIL_MAIL: {
        async send(builder) {
          sent.push(builder);
          return impl ? impl(builder) : { messageId: "msg-1" };
        },
      },
    },
  };
};
const refusing = (code, message = "refused") => () => {
  const e = new Error(message);
  e.code = code;
  throw e;
};

t("WorkersEmail.send: builds the platform's builder and returns the message id", async () => {
  const { env, sent } = emailEnv();
  const r = await new WorkersEmail(env, "EMAIL_MAIL").send(
    mail({
      cc: ["c@buyer.example"],
      bcc: ["d@buyer.example"],
      replyTo: Some("help@shop.example"),
      html: Some("<p>Thanks</p>"),
      headers: new Map([["X-Order", "42"]]),
    }),
  );
  assert.deepEqual(r, { tag: "Ok", value: "msg-1" });
  assert.deepEqual(sent, [
    {
      from: "orders@shop.example",
      to: ["a@buyer.example"],
      subject: "Your order",
      cc: ["c@buyer.example"],
      bcc: ["d@buyer.example"],
      replyTo: "help@shop.example",
      text: "Thanks",
      html: "<p>Thanks</p>",
      headers: { "X-Order": "42" },
    },
  ]);
});

t("WorkersEmail.send: an attachment goes as base64 text, with its disposition and content id", async () => {
  const { env, sent } = emailEnv();
  const bytes = new Uint8Array([0, 1, 2, 250, 255]);
  await new WorkersEmail(env, "EMAIL_MAIL").send(
    mail({
      attachments: [
        { filename: "a.pdf", contentType: "application/pdf", content: bytes, inline: false },
        { filename: "logo.png", contentType: "image/png", content: bytes, inline: true },
      ],
    }),
  );
  const b64 = Buffer.from(bytes).toString("base64");
  assert.deepEqual(sent[0].attachments, [
    { content: b64, filename: "a.pdf", type: "application/pdf", disposition: "attachment" },
    { content: b64, filename: "logo.png", type: "image/png", disposition: "inline", contentId: "logo.png" },
  ]);
  // Never an ArrayBuffer or a view: the local simulator cannot serialise one.
  assert.equal(typeof sent[0].attachments[0].content, "string");
});

t("WorkersEmail.send: each platform error code maps to its variant, any other to SendFailed", async () => {
  const cases = [
    ["E_SENDER_NOT_VERIFIED", { tag: "SenderNotVerified" }],
    ["E_RECIPIENT_NOT_ALLOWED", { tag: "RecipientNotAllowed" }],
    ["E_RATE_LIMIT_EXCEEDED", { tag: "RateLimited" }],
    ["E_DAILY_LIMIT_EXCEEDED", { tag: "DailyLimit" }],
    ["E_SOMETHING_NEW", { tag: "SendFailed", message: "boom" }],
  ];
  for (const [code, variant] of cases) {
    const { env } = emailEnv(refusing(code, "boom"));
    assert.deepEqual(await new WorkersEmail(env, "EMAIL_MAIL").send(mail()), { tag: "Err", error: variant }, code);
  }
  // An error with no code is a `SendFailed` too.
  const { env } = emailEnv(() => {
    throw new Error("network");
  });
  assert.deepEqual(await new WorkersEmail(env, "EMAIL_MAIL").send(mail()), {
    tag: "Err",
    error: { tag: "SendFailed", message: "network" },
  });
});

t("WorkersEmail.send: a missing binding names it and the stanza", async () => {
  await assert.rejects(
    new WorkersEmail({}, "EMAIL_MAIL").send(mail()),
    /requires an Email Service binding \(env\.EMAIL_MAIL\).*\[\[send_email\]\]/,
  );
});

// A limit breach faults before the call: nothing is sent.
const faults = async (message, pattern) => {
  const { env, sent } = emailEnv();
  await assert.rejects(new WorkersEmail(env, "EMAIL_MAIL").send(message), pattern);
  assert.deepEqual(sent, []);
};
const addresses = (n, tag = "x") => Array.from({ length: n }, (_, i) => `${tag}${i}@buyer.example`);

t("WorkersEmail.send: 50 recipients across to, cc and bcc pass and 51 fault", async () => {
  const ok = emailEnv();
  const r = await new WorkersEmail(ok.env, "EMAIL_MAIL").send(
    mail({ to: addresses(20, "t"), cc: addresses(20, "c"), bcc: addresses(10, "b") }),
  );
  assert.equal(r.tag, "Ok");
  await faults(
    mail({ to: addresses(20, "t"), cc: addresses(20, "c"), bcc: addresses(11, "b") }),
    /at most 50 recipients across to, cc and bcc, not 51/,
  );
});

t("WorkersEmail.send: 32 attachments pass and 33 fault", async () => {
  const file = (i) => ({ filename: `f${i}`, contentType: "text/plain", content: new Uint8Array(1), inline: false });
  const ok = emailEnv();
  const r = await new WorkersEmail(ok.env, "EMAIL_MAIL").send(mail({ attachments: Array.from({ length: 32 }, (_, i) => file(i)) }));
  assert.equal(r.tag, "Ok");
  await faults(mail({ attachments: Array.from({ length: 33 }, (_, i) => file(i)) }), /at most 32 attachments, not 33/);
});

t("WorkersEmail.send: 25 MiB in total, measured as sent (attachments as base64), passes and one byte more faults", async () => {
  const limit = 25 * 1024 * 1024;
  const file = (n) => ({ filename: "big", contentType: "application/octet-stream", content: new Uint8Array(n), inline: false });
  const body = (n, over = {}) => mail({ subject: "", text: Some(""), attachments: [file(n)], ...over });
  // 3n raw bytes are 4n as base64: 19 MiB raw is 25.33 MiB sent, so it faults.
  const rawAtLimit = (limit / 4) * 3;
  const ok = emailEnv();
  assert.equal((await new WorkersEmail(ok.env, "EMAIL_MAIL").send(body(rawAtLimit))).tag, "Ok");
  await faults(body(rawAtLimit + 3), /totals at most 25 MiB as sent/);
  await faults(body(19 * 1024 * 1024 + 512 * 1024), /totals at most 25 MiB as sent/);
  // Text, html and custom headers count too.
  await faults(mail({ text: Some("x".repeat(limit)), html: Some("y") }), /totals at most 25 MiB/);
  await faults(body(rawAtLimit, { headers: new Map([["X-A", "v"]]) }), /totals at most 25 MiB/);
});

t("WorkersEmail.send: a message with no recipient faults", async () => {
  await faults(mail({ to: [], cc: [], bcc: [] }), /at least one recipient/);
  const ok = emailEnv();
  assert.equal((await new WorkersEmail(ok.env, "EMAIL_MAIL").send(mail({ to: [], cc: [], bcc: ["a@x.example"] }))).tag, "Ok");
});

t("WorkersEmail.send: neither text nor html faults, and either alone passes", async () => {
  await faults(mail({ text: None, html: None }), /needs text, html or both/);
  const ok = emailEnv();
  assert.equal((await new WorkersEmail(ok.env, "EMAIL_MAIL").send(mail({ text: None, html: Some("<p>x</p>") }))).tag, "Ok");
});

// R-16: header injection. Each reserved name, in any case, and a line break in
// a name or a value, faults before the call; the fault never echoes a value.
t("WorkersEmail.send: each reserved header faults, whatever its case", async () => {
  for (const name of ["From", "To", "Cc", "Bcc", "Subject", "Reply-To", "from", "TO", "rEpLy-tO", "SUBJECT"]) {
    await faults(mail({ headers: new Map([[name, "x"]]) }), /set by the message's own fields and may not be set in headers/);
  }
  // A look-alike that is not reserved passes.
  const ok = emailEnv();
  assert.equal((await new WorkersEmail(ok.env, "EMAIL_MAIL").send(mail({ headers: new Map([["X-To", "x"], ["Reply-To-Id", "y"]]) }))).tag, "Ok");
});

t("WorkersEmail.send: a line break in a header name or value faults, and the value is not echoed", async () => {
  for (const bad of ["a\r\nBcc: evil@x.example", "a\nBcc: evil@x.example", "a\rBcc: evil@x.example"]) {
    await faults(mail({ headers: new Map([[bad, "x"]]) }), /a header name may not contain a line break/);
    const { env, sent } = emailEnv();
    let message = "";
    try {
      await new WorkersEmail(env, "EMAIL_MAIL").send(mail({ headers: new Map([["X-Note", `v${bad}`]]) }));
    } catch (e) {
      message = e.message;
    }
    assert.match(message, /the value of header "X-Note" may not contain a line break/);
    assert.ok(!message.includes("evil@x.example"), message);
    assert.deepEqual(sent, []);
  }
});

t("WorkersEmail.send: a control character or Unicode line separator in a header value faults", async () => {
  for (const bad of ["\u0000", "\u0001", "\u000b", "\u007f", "\u0085", "\u2028", "\u2029"]) {
    await faults(mail({ headers: new Map([["X-Note", `a${bad}b`]]) }), /may not contain a (line break|control character)/);
  }
  // A tab is ordinary header whitespace.
  const ok = emailEnv();
  assert.equal((await new WorkersEmail(ok.env, "EMAIL_MAIL").send(mail({ headers: new Map([["X-Note", "a\tb"]]) }))).tag, "Ok");
});

t("WorkersEmail.send: an empty or malformed header name faults, and 16 KB of headers is the ceiling", async () => {
  for (const bad of ["", "X Bad", "X:Bad", "X\u0000Bad"]) {
    await faults(mail({ headers: new Map([[bad, "x"]]) }), /is not a header name/);
  }
  const ok = emailEnv();
  assert.equal((await new WorkersEmail(ok.env, "EMAIL_MAIL").send(mail({ headers: new Map([["X-A", "v".repeat(16 * 1024 - 3)]]) }))).tag, "Ok");
  await faults(mail({ headers: new Map([["X-A", "v".repeat(16 * 1024 - 2)]]) }), /custom headers total at most 16 KB/);
});

t("WorkersEmail.send: a fault never carries the message body or an attachment's content", async () => {
  const secretBody = "TOP-SECRET-BODY";
  const secretFile = new Uint8Array(Buffer.from("TOP-SECRET-FILE"));
  const { env } = emailEnv();
  let seen = "";
  try {
    await new WorkersEmail(env, "EMAIL_MAIL").send(
      mail({
        text: Some(secretBody),
        to: addresses(51),
        attachments: [{ filename: "f", contentType: "text/plain", content: secretFile, inline: false }],
      }),
    );
  } catch (e) {
    seen = e.message;
  }
  assert.ok(seen.length > 0);
  assert.ok(!seen.includes(secretBody) && !seen.includes("TOP-SECRET-FILE") && !seen.includes(Buffer.from(secretFile).toString("base64")), seen);
});

// Hyperdrive H1 (#3318): `WorkersPostgres`, against a fake of the executor a
// Worker's compose hands it (the runtime's `pgExecute`) and a fake of the
// Hyperdrive binding. The binding itself never touches the driver.
const SECRET_URL = "postgres://app:s3cr3t@db.internal.example:5432/shop";

function pgEnv(answer) {
  const calls = [];
  const execute = async (connectionString, sql, params) => {
    calls.push({ connectionString, sql, params });
    return answer(sql, params);
  };
  // A transaction on the fake: each statement is answered in turn on a copy of
  // the world, which is kept only if none fails (the executor's `sql.begin`).
  execute.transaction = async (connectionString, statements) => {
    const counts = [];
    for (const s of statements) {
      calls.push({ connectionString, sql: s.sql, params: s.params, inTransaction: true });
      const out = answer(s.sql, s.params);
      if (!out.ok) return out;
      counts.push(out.rowCount);
    }
    return { ok: true, rowCounts: counts };
  };
  return { env: { HYPERDRIVE_MAIN: { connectionString: SECRET_URL } }, execute, calls };
}

const pgOk = (rows, rowCount = rows.length) => ({ ok: true, rows, rowCount });
const pgFail = (kind, sqlstate, message) => ({ ok: false, failure: { kind, sqlstate, message } });

t("WorkersPostgres.all: gives every row as JSON text, reading the connection string from the binding", async () => {
  const { env, execute, calls } = pgEnv(() => pgOk([{ id: "9007199254740993", name: "a" }, { id: "2", name: "b" }]));
  const r = await new WorkersPostgres(env, "HYPERDRIVE_MAIN", execute).all("select id, name from t where id > $1", [{ tag: "PgInteger", value: 0 }]);
  assert.equal(r.tag, "Ok");
  assert.deepEqual(JSON.parse(r.value), [{ id: "9007199254740993", name: "a" }, { id: "2", name: "b" }]);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].connectionString, SECRET_URL);
  assert.equal(calls[0].sql, "select id, name from t where id > $1");
  assert.deepEqual(calls[0].params, [{ tag: "PgInteger", value: 0 }]);
});

t("WorkersPostgres.first: the first row, or None when there is none", async () => {
  const some = pgEnv(() => pgOk([{ n: 1 }, { n: 2 }]));
  const a = await new WorkersPostgres(some.env, "HYPERDRIVE_MAIN", some.execute).first("select n from t", []);
  assert.equal(a.tag, "Ok");
  assert.equal(a.value.tag, "Some");
  assert.deepEqual(JSON.parse(a.value.value), { n: 1 });
  const none = pgEnv(() => pgOk([]));
  const b = await new WorkersPostgres(none.env, "HYPERDRIVE_MAIN", none.execute).first("select n from t", []);
  assert.deepEqual([b.tag, b.value.tag], ["Ok", "None"]);
});

t("WorkersPostgres.run: reports the row count", async () => {
  const { env, execute } = pgEnv(() => pgOk([], 3));
  const r = await new WorkersPostgres(env, "HYPERDRIVE_MAIN", execute).run("delete from t", []);
  assert.deepEqual([r.tag, r.value], ["Ok", { rowCount: 3 }]);
});

t("WorkersPostgres: each failure kind is its PgError variant, carrying the SQLSTATE where there is one", async () => {
  const cases = [
    [pgFail("constraint", "23505", "duplicate key"), { tag: "PgConstraint", sqlstate: "23505", message: "duplicate key" }],
    [pgFail("serialization", "40001", "could not serialize"), { tag: "PgSerialization", message: "could not serialize" }],
    [pgFail("connection", "", "could not reach the database (CONNECTION_CLOSED)"), { tag: "PgConnection", message: "could not reach the database (CONNECTION_CLOSED)" }],
    [pgFail("failed", "42P01", "no such table"), { tag: "PgFailed", sqlstate: "42P01", message: "no such table" }],
  ];
  for (const [answer, error] of cases) {
    const { env, execute } = pgEnv(() => answer);
    const pg = new WorkersPostgres(env, "HYPERDRIVE_MAIN", execute);
    for (const r of [await pg.all("x", []), await pg.first("x", []), await pg.run("x", [])]) {
      assert.equal(r.tag, "Err");
      assert.deepEqual(r.error, error);
    }
  }
});

t("WorkersPostgres: a missing binding or driver faults, naming the binding and never a value", async () => {
  const noBinding = new WorkersPostgres({}, "HYPERDRIVE_MAIN", async () => pgOk([]));
  await assert.rejects(() => noBinding.all("x", []), /requires a Hyperdrive binding \(env\.HYPERDRIVE_MAIN\)/);
  const emptyString = new WorkersPostgres({ HYPERDRIVE_MAIN: { connectionString: "" } }, "HYPERDRIVE_MAIN", async () => pgOk([]));
  await assert.rejects(() => emptyString.run("x", []), /requires a Hyperdrive binding/);
  const noDriver = new WorkersPostgres({ HYPERDRIVE_MAIN: { connectionString: SECRET_URL } }, "HYPERDRIVE_MAIN");
  let seen = "";
  try {
    await noDriver.first("x", []);
  } catch (e) {
    seen = e.message;
  }
  assert.match(seen, /needs the Postgres driver/);
  assert.ok(!seen.includes("s3cr3t") && !seen.includes(SECRET_URL), seen);
});

t("WorkersPostgres: an integration binding's faulting connection string surfaces as a fault", async () => {
  const env = { HYPERDRIVE_MAIN: { get connectionString() { throw new Error("bynk: Hyperdrive binding `HYPERDRIVE_MAIN` has no database in a test"); } } };
  await assert.rejects(() => new WorkersPostgres(env, "HYPERDRIVE_MAIN", async () => pgOk([])).all("x", []), /no database in a test/);
});

t("WorkersPostgres: the connection string reaches the executor and nothing else", async () => {
  const { env, execute } = pgEnv(() => pgFail("failed", "28P01", "password authentication failed for user app"));
  const r = await new WorkersPostgres(env, "HYPERDRIVE_MAIN", execute).run("x", []);
  assert.ok(!JSON.stringify(r).includes("s3cr3t") && !JSON.stringify(r).includes(SECRET_URL));
});

// Hyperdrive H3 (#3320): `WorkersPostgres.transaction`.
t("WorkersPostgres.transaction: runs the statements in order in one transaction and reports each row count", async () => {
  const { env, execute, calls } = pgEnv((sql) => pgOk([], sql.startsWith("insert") ? 1 : 5));
  const r = await new WorkersPostgres(env, "HYPERDRIVE_MAIN", execute).transaction([
    { sql: "insert into a values ($1)", params: [{ tag: "PgInteger", value: 1 }] },
    { sql: "update b set n = n + 1", params: [] },
  ]);
  assert.deepEqual([r.tag, r.value], ["Ok", [{ rowCount: 1 }, { rowCount: 5 }]]);
  assert.deepEqual(calls.map((c) => [c.sql, c.inTransaction, c.connectionString]), [
    ["insert into a values ($1)", true, SECRET_URL],
    ["update b set n = n + 1", true, SECRET_URL],
  ]);
  assert.deepEqual(calls[0].params, [{ tag: "PgInteger", value: 1 }]);
});

t("WorkersPostgres.transaction: a failure in the second statement rolls back the first and is the result", async () => {
  // A table of rows, and an executor whose transaction applies to a copy and
  // keeps it only when every statement succeeded (what `sql.begin` guarantees).
  let committed = [];
  const env = { HYPERDRIVE_MAIN: { connectionString: SECRET_URL } };
  const execute = async () => pgOk([]);
  execute.transaction = async (_cs, statements) => {
    const scratch = [...committed];
    const counts = [];
    for (const s of statements) {
      if (s.sql === "insert into stock values ($1)") {
        if (scratch.includes(s.params[0].value)) return pgFail("constraint", "23505", "duplicate key value violates unique constraint");
        scratch.push(s.params[0].value);
        counts.push(1);
      }
    }
    committed = scratch;
    return { ok: true, rowCounts: counts };
  };
  const insert = (n) => ({ sql: "insert into stock values ($1)", params: [{ tag: "PgInteger", value: n }] });
  const pg = new WorkersPostgres(env, "HYPERDRIVE_MAIN", execute);
  assert.equal((await pg.transaction([insert(1)])).tag, "Ok");
  // 2 is new, 1 is a duplicate: the second statement fails, so 2 must not stay.
  const r = await pg.transaction([insert(2), insert(1)]);
  assert.equal(r.tag, "Err");
  assert.deepEqual(r.error, { tag: "PgConstraint", sqlstate: "23505", message: "duplicate key value violates unique constraint" });
  assert.deepEqual(committed, [1]);
});

t("WorkersPostgres.transaction: each failure kind is its PgError variant; the connection string never leaks", async () => {
  for (const [answer, tag] of [
    [pgFail("serialization", "40001", "could not serialize"), "PgSerialization"],
    [pgFail("connection", "", "could not reach the database (CONNECTION_CLOSED)"), "PgConnection"],
    [pgFail("failed", "28P01", "password authentication failed for user app"), "PgFailed"],
  ]) {
    const { env, execute } = pgEnv(() => answer);
    const r = await new WorkersPostgres(env, "HYPERDRIVE_MAIN", execute).transaction([{ sql: "x", params: [] }]);
    assert.equal(r.tag, "Err");
    assert.equal(r.error.tag, tag);
    assert.ok(!JSON.stringify(r).includes("s3cr3t") && !JSON.stringify(r).includes(SECRET_URL));
  }
});

t("WorkersPostgres.transaction: an empty list is Ok([]) and opens nothing; a missing binding or driver still faults", async () => {
  const { env, execute, calls } = pgEnv(() => pgOk([]));
  const r = await new WorkersPostgres(env, "HYPERDRIVE_MAIN", execute).transaction([]);
  assert.deepEqual([r.tag, r.value], ["Ok", []]);
  assert.equal(calls.length, 0);
  await assert.rejects(() => new WorkersPostgres({}, "HYPERDRIVE_MAIN", execute).transaction([]), /requires a Hyperdrive binding/);
  await assert.rejects(
    () => new WorkersPostgres({ HYPERDRIVE_MAIN: { connectionString: SECRET_URL } }, "HYPERDRIVE_MAIN").transaction([{ sql: "x", params: [] }]),
    /needs the Postgres driver/,
  );
});

// Hyperdrive H5 (#3322): `WorkersMySql`, against a fake of the executor a
// Worker's compose hands it (the runtime's `mysqlExecute`) and a fake of the
// Hyperdrive binding, read from its parts (Cloudflare's mysql2 guide).
const MY_PASSWORD = "my-s3cr3t-pw";
const MY_BINDING = { host: "db.internal.example", port: 3306, user: "app", password: MY_PASSWORD, database: "shop" };

function myEnv(answer) {
  const calls = [];
  const execute = async (endpoint, sql, params) => {
    calls.push({ endpoint, sql, params });
    return answer(sql, params);
  };
  execute.transaction = async (endpoint, statements) => {
    const runs = [];
    for (const s of statements) {
      calls.push({ endpoint, sql: s.sql, params: s.params, inTransaction: true });
      const out = answer(s.sql, s.params);
      if (!out.ok) return out;
      runs.push({ rowCount: out.rowCount, insertId: out.insertId });
    }
    return { ok: true, runs };
  };
  return { env: { HYPERDRIVE_LEGACY: MY_BINDING }, execute, calls };
}

const myOk = (rows, rowCount = rows.length, insertId = 0) => ({ ok: true, rows, rowCount, insertId });
const myFail = (kind, code, message) => ({ ok: false, failure: { kind, code, message } });

t("WorkersMySql.all: gives every row as JSON text, reading the endpoint from the binding's parts", async () => {
  const { env, execute, calls } = myEnv(() => myOk([{ id: 1, name: "a" }, { id: 2, name: "b" }]));
  const r = await new WorkersMySql(env, "HYPERDRIVE_LEGACY", execute).all("select id, name from t where id > ?", [{ tag: "MySqlInteger", value: 0 }]);
  assert.equal(r.tag, "Ok");
  assert.deepEqual(JSON.parse(r.value), [{ id: 1, name: "a" }, { id: 2, name: "b" }]);
  assert.deepEqual(calls[0].endpoint, MY_BINDING);
  assert.equal(calls[0].sql, "select id, name from t where id > ?");
  assert.deepEqual(calls[0].params, [{ tag: "MySqlInteger", value: 0 }]);
});

t("WorkersMySql: a binding with only a connection string is read from that", async () => {
  const { execute, calls } = myEnv(() => myOk([]));
  const env = { HYPERDRIVE_LEGACY: { connectionString: "mysql://app:p%40ss@db.example:3307/shop%20db" } };
  await new WorkersMySql(env, "HYPERDRIVE_LEGACY", execute).all("select 1", []);
  assert.deepEqual(calls[0].endpoint, { host: "db.example", port: 3307, user: "app", password: "p@ss", database: "shop db" });
});

t("WorkersMySql.first: the first row, or None when there is none", async () => {
  const some = myEnv(() => myOk([{ n: 1 }, { n: 2 }]));
  const a = await new WorkersMySql(some.env, "HYPERDRIVE_LEGACY", some.execute).first("select n from t", []);
  assert.deepEqual(JSON.parse(a.value.value), { n: 1 });
  const none = myEnv(() => myOk([]));
  const b = await new WorkersMySql(none.env, "HYPERDRIVE_LEGACY", none.execute).first("select n from t", []);
  assert.equal(b.tag, "Ok");
  assert.equal(b.value, None);
});

t("WorkersMySql.run: reports the row count and the insert id", async () => {
  const { env, execute } = myEnv(() => myOk([], 3, 41));
  const r = await new WorkersMySql(env, "HYPERDRIVE_LEGACY", execute).run("insert into t values (?)", [{ tag: "MySqlText", value: "x" }]);
  assert.deepEqual(r, { tag: "Ok", value: { rowCount: 3, insertId: 41 } });
});

t("WorkersMySql: each failure kind is its MySqlError variant, carrying the error number where there is one", async () => {
  const cases = [
    [myFail("constraint", 1062, "Duplicate entry"), { tag: "MySqlConstraint", code: 1062, message: "Duplicate entry" }],
    [myFail("serialization", 1213, "Deadlock found"), { tag: "MySqlSerialization", code: 1213, message: "Deadlock found" }],
    [myFail("connection", 0, "could not reach the database"), { tag: "MySqlConnection", message: "could not reach the database" }],
    [myFail("failed", 1064, "syntax error"), { tag: "MySqlFailed", code: 1064, message: "syntax error" }],
  ];
  for (const [out, expected] of cases) {
    const { env, execute } = myEnv(() => out);
    const r = await new WorkersMySql(env, "HYPERDRIVE_LEGACY", execute).run("x", []);
    assert.deepEqual(r, { tag: "Err", error: expected });
  }
});

t("WorkersMySql: a missing binding or driver faults, naming the binding and never a value", async () => {
  const noBinding = new WorkersMySql({}, "HYPERDRIVE_LEGACY", async () => myOk([]));
  await assert.rejects(() => noBinding.all("x", []), /requires a Hyperdrive binding \(env\.HYPERDRIVE_LEGACY\)/);
  const noDriver = new WorkersMySql({ HYPERDRIVE_LEGACY: MY_BINDING }, "HYPERDRIVE_LEGACY");
  let seen = "";
  try {
    await noDriver.all("x", []);
  } catch (e) {
    seen = e.message;
  }
  assert.match(seen, /needs the MySQL driver/);
  assert.ok(!seen.includes(MY_PASSWORD), seen);
});

t("WorkersMySql: an integration binding's faulting connection string surfaces as a fault", async () => {
  const env = { HYPERDRIVE_LEGACY: { get connectionString() { throw new Error("bynk: Hyperdrive binding `HYPERDRIVE_LEGACY` has no database in a test"); } } };
  await assert.rejects(() => new WorkersMySql(env, "HYPERDRIVE_LEGACY", async () => myOk([])).all("x", []), /no database in a test/);
});

t("WorkersMySql: the password reaches the executor and nothing else", async () => {
  const { env, execute } = myEnv(() => myFail("failed", 1045, "Access denied for user app"));
  const r = await new WorkersMySql(env, "HYPERDRIVE_LEGACY", execute).run("x", []);
  assert.ok(!JSON.stringify(r).includes(MY_PASSWORD));
});

t("WorkersMySql.transaction: runs the statements in order and reports each run", async () => {
  const { env, execute, calls } = myEnv((sql) => (sql === "A" ? myOk([], 1, 7) : myOk([], 2, 0)));
  const r = await new WorkersMySql(env, "HYPERDRIVE_LEGACY", execute).transaction([
    { sql: "A", params: [] },
    { sql: "B", params: [{ tag: "MySqlNull" }] },
  ]);
  assert.deepEqual(r, { tag: "Ok", value: [{ rowCount: 1, insertId: 7 }, { rowCount: 2, insertId: 0 }] });
  assert.deepEqual(calls.map((c) => c.sql), ["A", "B"]);
  assert.ok(calls.every((c) => c.inTransaction));
});

t("WorkersMySql.transaction: a failure is the result; an empty list is Ok([]) and opens nothing; a missing binding or driver still faults", async () => {
  const bad = myEnv((sql) => (sql === "B" ? myFail("constraint", 1062, "Duplicate entry") : myOk([], 1)));
  const r = await new WorkersMySql(bad.env, "HYPERDRIVE_LEGACY", bad.execute).transaction([{ sql: "A", params: [] }, { sql: "B", params: [] }]);
  assert.deepEqual(r, { tag: "Err", error: { tag: "MySqlConstraint", code: 1062, message: "Duplicate entry" } });
  const empty = myEnv(() => myOk([]));
  const e = await new WorkersMySql(empty.env, "HYPERDRIVE_LEGACY", empty.execute).transaction([]);
  assert.deepEqual(e, { tag: "Ok", value: [] });
  assert.equal(empty.calls.length, 0);
  await assert.rejects(() => new WorkersMySql({}, "HYPERDRIVE_LEGACY", empty.execute).transaction([]), /requires a Hyperdrive binding/);
  await assert.rejects(() => new WorkersMySql({ HYPERDRIVE_LEGACY: MY_BINDING }, "HYPERDRIVE_LEGACY").transaction([{ sql: "x", params: [] }]), /needs the MySQL driver/);
});

// #3479: `WorkersVectorize`, against a fake of Cloudflare's Vectorize binding.
// The error messages the platform throws are not documented, so the mapping is
// pinned here against messages of the shapes the binding recognises.
function fakeIndex(over = {}) {
  const calls = [];
  const rec = (name, reply) => async (...args) => {
    calls.push({ name, args });
    if (over[name] instanceof Error) throw over[name];
    return over[name] ?? reply;
  };
  return {
    calls,
    upsert: rec("upsert", { mutationId: "m-1" }),
    insert: rec("insert", { mutationId: "m-2" }),
    query: rec("query", { count: 0, matches: [] }),
    getByIds: rec("getByIds", []),
    deleteByIds: rec("deleteByIds", { mutationId: "m-3" }),
    describe: rec("describe", { dimensions: 3, metric: "cosine" }),
  };
}
const vec = (id, extra = {}) => ({ id, values: [0.1, 0.2, 0.3], metadata: None, namespace: None, ...extra });
const opts = (over = {}) => ({ topK: 5, returnValues: false, returnMetadata: { tag: "Omit" }, namespace: None, filter: [], ...over });
const eq = (field, v) => ({ field, op: { tag: "FilterEq", value: v } });
const metaText = (value) => ({ tag: "MetaText", value });
const metaNum = (value) => ({ tag: "MetaNumber", value });
const range = (field, tag, value) => ({ field, op: { tag, value: metaNum(value) } });
const vz = (index) => new WorkersVectorize({ VECTORIZE_DOCS: index }, "VECTORIZE_DOCS");

t("WorkersVectorize.upsert: sends the platform's vectors and returns the mutation id", async () => {
  const index = fakeIndex();
  const r = await vz(index).upsert([vec("a", { metadata: Some('{"category":"faq"}'), namespace: Some("ns") }), vec("b")]);
  assert.deepEqual(r, { tag: "Ok", value: { id: "m-1" } });
  assert.deepEqual(index.calls[0].args[0], [
    { id: "a", values: [0.1, 0.2, 0.3], namespace: "ns", metadata: { category: "faq" } },
    { id: "b", values: [0.1, 0.2, 0.3] },
  ]);
});

t("WorkersVectorize.insert: sends new vectors and returns the mutation id", async () => {
  const index = fakeIndex();
  assert.deepEqual(await vz(index).insert([vec("c")]), { tag: "Ok", value: { id: "m-2" } });
  assert.equal(index.calls[0].name, "insert");
});

t("WorkersVectorize.upsert: metadata that is not a JSON object faults; a missing binding faults", async () => {
  await assert.rejects(() => vz(fakeIndex()).upsert([vec("a", { metadata: Some("nope") })]), /not JSON text/);
  await assert.rejects(() => vz(fakeIndex()).upsert([vec("a", { metadata: Some("[1]") })]), /must be a JSON object/);
  await assert.rejects(() => new WorkersVectorize({}, "VECTORIZE_DOCS").describe(), /\[\[vectorize\]\]/);
});

t("WorkersVectorize: a platform refusal is a typed error, an unknown index a fault", async () => {
  const err = async (message) => (await vz(fakeIndex({ upsert: new Error(message) })).upsert([vec("a")])).error;
  assert.deepEqual(await err("expected 768 dimensions, got 3"), { tag: "DimensionMismatch", message: "expected 768 dimensions, got 3" });
  assert.deepEqual(await err("429 Too Many Requests"), { tag: "VectorRateLimited" });
  assert.deepEqual(await err("batch is too large"), { tag: "VectorInvalidInput", message: "batch is too large" });
  assert.deepEqual(await err("something else"), { tag: "VectorFailed", message: "something else" });
  // The platform's own messages, as observed on a real index (#3479).
  const topK = "VECTOR_QUERY_ERROR (code = 40025): with returnValues=true or returnMetadata=all, max top K is 50, but got 500; ";
  assert.deepEqual(await err(topK), { tag: "VectorInvalidInput", message: topK });
  const dims = "VECTOR_UPSERT_ERROR (code = 40012): invalid vector at index 0, expected 32 dimensions, and got 2 dimensions;";
  assert.deepEqual(await err(dims), { tag: "DimensionMismatch", message: dims });
  assert.equal((await err("VECTOR_QUERY_ERROR (code = 40025): max top K is 50")).tag, "VectorInvalidInput");
  await assert.rejects(() => err("index not found"), /index not found/);
});

t("WorkersVectorize.query: builds the platform's options and filter, and shapes the matches", async () => {
  const index = fakeIndex({
    query: { matches: [{ id: "a", score: 0.9, values: [1, 2], metadata: { c: "faq" }, namespace: "ns" }, { id: "b", score: 0.5 }] },
  });
  const filter = [
    eq("category", metaText("faq")),
    range("year", "FilterGte", 2020),
    range("year", "FilterLt", 2030),
    { field: "tag", op: { tag: "FilterAnyOf", values: [metaText("x"), metaText("y")] } },
  ];
  const r = await vz(index).query([1, 2, 3], opts({ topK: 3, returnMetadata: { tag: "Indexed" }, namespace: Some("ns"), filter }));
  assert.deepEqual(index.calls[0].args, [
    [1, 2, 3],
    {
      topK: 3,
      returnValues: false,
      returnMetadata: "indexed",
      namespace: "ns",
      filter: { category: { $eq: "faq" }, year: { $gte: 2020, $lt: 2030 }, tag: { $in: ["x", "y"] } },
    },
  ]);
  assert.deepEqual(r.value, [
    { id: "a", score: 0.9, values: Some([1, 2]), metadata: Some('{"c":"faq"}'), namespace: Some("ns") },
    { id: "b", score: 0.5, values: None, metadata: None, namespace: None },
  ]);
  // No conditions, no filter key.
  await vz(index).query([1], opts());
  assert.equal("filter" in index.calls[1].args[1], false);
});

t("WorkersVectorize.query: a filter the platform cannot take is VectorInvalidInput and no call is made", async () => {
  const index = fakeIndex();
  const refused = async (filter) => (await vz(index).query([1], opts({ filter }))).error;
  for (const filter of [
    [eq("", metaText("x"))],
    [eq('a"b', metaText("x"))],
    [eq("$and", metaText("x"))],
    [eq("k".repeat(513), metaText("x"))],
    [eq("f", { tag: "MetaFlag", value: true }), eq("f", metaText("x"))],
    [range("n", "FilterGt", 1), range("n", "FilterGte", 2)],
    [{ field: "f", op: { tag: "FilterGt", value: { tag: "MetaFlag", value: true } } }],
  ]) {
    assert.equal((await refused(filter)).tag, "VectorInvalidInput");
  }
  assert.equal(index.calls.length, 0);
});

t("WorkersVectorize.getByIds: reads vectors back with values and metadata", async () => {
  const index = fakeIndex({ getByIds: [{ id: "a", values: new Float32Array([0.5]), metadata: { k: 1 } }] });
  const got = await vz(index).getByIds(["a"]);
  assert.deepEqual(got.value, [{ id: "a", values: [0.5], metadata: Some('{"k":1}'), namespace: None }]);
});

t("WorkersVectorize.deleteByIds: returns the mutation id", async () => {
  assert.deepEqual(await vz(fakeIndex()).deleteByIds(["a"]), { tag: "Ok", value: { id: "m-3" } });
});

t("WorkersVectorize.describe: reads the configuration from the top level or under config", async () => {
  assert.deepEqual(await vz(fakeIndex()).describe(), { tag: "Ok", value: { dimensions: 3, metric: { tag: "Some", value: "cosine" } } });
  const nested = fakeIndex({ describe: { config: { dimensions: 8, metric: "euclidean" } } });
  assert.deepEqual((await vz(nested).describe()).value, { dimensions: 8, metric: { tag: "Some", value: "euclidean" } });
  // The real reply (observed on a real index, #3479) has no metric: `None`.
  const real = fakeIndex({ describe: { dimensions: 32, vectorCount: 1, processedUpToDatetime: "d", processedUpToMutation: "m" } });
  assert.deepEqual(await vz(real).describe(), { tag: "Ok", value: { dimensions: 32, metric: { tag: "None" } } });
  const bare = fakeIndex({ describe: { vectorCount: 1 } });
  assert.equal((await vz(bare).describe()).error.tag, "VectorFailed");
});

// #3480: `WorkersAiSearch`, against a fake of Cloudflare's AI Search instance
// binding. The thrown messages are not documented, so the mapping is pinned
// against messages of the shapes the binding recognises; the request and reply
// shapes are the Workers binding page's.
const chunkOf = (id, extra = {}) => ({
  id,
  type: "text",
  score: 0.8,
  text: `text ${id}`,
  item: { key: `docs/${id}.md`, timestamp: 1735689600000, metadata: { lang: "en" } },
  scoring_details: { vector_score: 0.8 },
  ...extra,
});
function fakeSearch(over = {}) {
  const calls = [];
  const rec = (name, reply) => async (...args) => {
    calls.push({ name, args });
    if (over[name] instanceof Error) throw over[name];
    return over[name] ?? reply;
  };
  return {
    calls,
    search: rec("search", { query_kind: "text", search_query: "q", chunks: [chunkOf("a"), chunkOf("b")] }),
    chatCompletions: rec("chatCompletions", {
      id: "c1",
      object: "chat.completion",
      model: "m",
      choices: [{ message: { role: "assistant", content: "Within 30 days." }, finish_reason: "stop" }],
      usage: { prompt_tokens: 12, completion_tokens: 5, total_tokens: 17 },
      chunks: [chunkOf("a")],
    }),
  };
}
const sOpts = (over = {}) => ({
  maxResults: None,
  matchThreshold: None,
  retrieval: None,
  rewriteQuery: false,
  rerank: false,
  filter: [],
  ...over,
});
const as = (instance) => new WorkersAiSearch({ AI_SEARCH_KB: instance }, "AI_SEARCH_KB");
const userMsg = (content) => ({ role: { tag: "User" }, content });

t("WorkersAiSearch.search: sends the query with no options, leaving the platform defaults", async () => {
  const instance = fakeSearch();
  const got = await as(instance).search("refunds", sOpts());
  assert.deepEqual(instance.calls, [{ name: "search", args: [{ query: "refunds", ai_search_options: {} }] }]);
  assert.equal(got.tag, "Ok");
  assert.deepEqual(got.value[0], {
    id: "a",
    score: 0.8,
    text: "text a",
    key: "docs/a.md",
    timestamp: Some(1735689600000),
    metadata: Some('{"lang":"en"}'),
  });
});

t("WorkersAiSearch.search: sends each option the author set, with query_rewrite and reranking beside retrieval", async () => {
  const instance = fakeSearch();
  await as(instance).search(
    "q",
    sOpts({
      maxResults: Some(5),
      matchThreshold: Some(0.6),
      retrieval: Some({ tag: "Keyword" }),
      rewriteQuery: true,
      rerank: true,
      filter: [eq("folder", metaText("docs/")), range("timestamp", "FilterGte", 10), range("timestamp", "FilterLt", 20)],
    }),
  );
  assert.deepEqual(instance.calls[0].args[0].ai_search_options, {
    retrieval: {
      max_num_results: 5,
      match_threshold: 0.6,
      retrieval_type: "keyword",
      filters: { folder: { $eq: "docs/" }, timestamp: { $gte: 10, $lt: 20 } },
    },
    query_rewrite: { enabled: true },
    reranking: { enabled: true },
  });
});

t("WorkersAiSearch.search: an out-of-range option or an unsendable filter is SearchInvalidInput, and nothing is sent", async () => {
  const instance = fakeSearch();
  const refused = async (over) => (await as(instance).search("q", sOpts(over))).error;
  for (const over of [
    { maxResults: Some(0) },
    { maxResults: Some(51) },
    { matchThreshold: Some(1.5) },
    { matchThreshold: Some(-0.1) },
    { filter: [eq("", metaText("x"))] },
    { filter: [eq("$and", metaText("x"))] },
    { filter: [eq("k".repeat(513), metaText("x"))] },
    { filter: [eq("f", { tag: "MetaFlag", value: true }), eq("f", metaText("x"))] },
    { filter: [range("n", "FilterGt", 1), range("n", "FilterGte", 2)] },
    { filter: [{ field: "f", op: { tag: "FilterLt", value: { tag: "MetaFlag", value: true } } }] },
  ]) {
    assert.equal((await refused(over)).tag, "SearchInvalidInput");
  }
  assert.equal(instance.calls.length, 0);
});

t("WorkersAiSearch.search: a filter's every operator takes the platform's $ spelling", async () => {
  const instance = fakeSearch();
  const op = (tag, value) => ({ field: "k", op: Array.isArray(value) ? { tag, values: value } : { tag, value } });
  const sent = async (condition) => {
    instance.calls.length = 0;
    await as(instance).search("q", sOpts({ filter: [condition] }));
    return instance.calls[0].args[0].ai_search_options.retrieval.filters.k;
  };
  assert.deepEqual(await sent(op("FilterNe", metaText("x"))), { $ne: "x" });
  assert.deepEqual(await sent(op("FilterAnyOf", [metaText("a"), metaText("b")])), { $in: ["a", "b"] });
  assert.deepEqual(await sent(op("FilterNoneOf", [metaNum(1)])), { $nin: [1] });
  assert.deepEqual(await sent(op("FilterEq", { tag: "MetaFlag", value: true })), { $eq: true });
});

t("WorkersAiSearch.search: a query against an empty index is an empty list", async () => {
  assert.deepEqual(await as(fakeSearch({ search: { chunks: [] } })).search("q", sOpts()), { tag: "Ok", value: [] });
});

t("WorkersAiSearch.search: a reply that is not the documented shape is SearchFailed, never a fault", async () => {
  for (const reply of [42, "text", {}, { chunks: "no" }, { chunks: [{ id: "a" }] }, { chunks: [chunkOf("a", { item: {} })] }]) {
    const got = await as(fakeSearch({ search: reply })).search("q", sOpts());
    assert.equal(got.error.tag, "SearchFailed");
    assert.match(got.error.message, /^unexpected reply from AI Search: /);
  }
});

t("WorkersAiSearch.search: an item without a timestamp or metadata gives None", async () => {
  const bare = chunkOf("a", { item: { key: "docs/a.md" } });
  const got = await as(fakeSearch({ search: { chunks: [bare] } })).search("q", sOpts());
  assert.deepEqual(got.value[0], { id: "a", score: 0.8, text: "text a", key: "docs/a.md", timestamp: None, metadata: None });
});

t("WorkersAiSearch.search: the platform's refusals map by message, and anything else is SearchFailed", async () => {
  const failing = (message) => as(fakeSearch({ search: new Error(message) })).search("q", sOpts());
  assert.equal((await failing("Rate limit exceeded")).error.tag, "SearchRateLimited");
  assert.equal((await failing("429 Too Many Requests")).error.tag, "SearchRateLimited");
  assert.equal((await failing("You have exceeded your usage quota")).error.tag, "SearchQuotaExceeded");
  assert.deepEqual((await failing("invalid filter: unknown operator")).error, {
    tag: "SearchInvalidInput",
    message: "invalid filter: unknown operator",
  });
  assert.deepEqual((await failing("something new")).error, { tag: "SearchFailed", message: "something new" });
});

t("WorkersAiSearch.search: a message about something else of the instance stays a value, not a fault", async () => {
  const failing = (message) => as(fakeSearch({ search: new Error(message) })).search("q", sOpts());
  for (const message of [
    "The generation model configured for instance support-docs was not found",
    "instance support-docs: source bucket not found",
  ]) {
    assert.deepEqual((await failing(message)).error, { tag: "SearchFailed", message });
  }
  // An auth or upstream problem is not a malformed request.
  for (const message of ["Invalid API token", "invalid binding", "invalid response from upstream", "API token must have the AI Search: Run permission"]) {
    assert.equal((await failing(message)).error.tag, "SearchFailed", message);
  }
  assert.equal((await failing("invalid filter: unknown operator")).error.tag, "SearchInvalidInput");
  // The platform's own messages for an empty query and an empty message, as
  // observed on a real instance (#3480).
  for (const message of [
    "AiSearchError: Too small: expected string to have >=1 characters",
    "AiSearchError: All user messages must have non-empty content",
  ]) {
    assert.deepEqual((await failing(message)).error, { tag: "SearchInvalidInput", message });
  }
});

t("WorkersAiSearch.search: an instance that is not there is a fault, as is a missing binding", async () => {
  await assert.rejects(as(fakeSearch({ search: new Error("Instance support-docs not found") })).search("q", sOpts()), /not found/);
  await assert.rejects(as(fakeSearch({ search: new Error("instance `support-docs` does not exist") })).search("q", sOpts()), /does not exist/);
  await assert.rejects(as(fakeSearch({ search: new Error("No such instance") })).search("q", sOpts()), /No such instance/);
  await assert.rejects(new WorkersAiSearch({}, "AI_SEARCH_KB").search("q", sOpts()), /requires an AI Search binding/);
});

t("WorkersAiSearch.answer: sends the conversation and returns the text, the chunks and the usage", async () => {
  const instance = fakeSearch();
  const got = await as(instance).answer([{ role: { tag: "System" }, content: "Be brief." }, userMsg("refunds?")], sOpts({ maxResults: Some(3) }));
  assert.deepEqual(instance.calls[0].args[0], {
    messages: [
      { role: "system", content: "Be brief." },
      { role: "user", content: "refunds?" },
    ],
    ai_search_options: { retrieval: { max_num_results: 3 } },
  });
  assert.equal(got.tag, "Ok");
  assert.equal(got.value.text, "Within 30 days.");
  assert.equal(got.value.hits.length, 1);
  assert.deepEqual(got.value.usage, Some({ promptTokens: 12, completionTokens: 5 }));
});

t("WorkersAiSearch.answer: a reply with no usage or chunks still answers", async () => {
  const reply = { choices: [{ message: { role: "assistant", content: "ok" } }] };
  assert.deepEqual(await as(fakeSearch({ chatCompletions: reply })).answer([userMsg("q")], sOpts()), {
    tag: "Ok",
    value: { text: "ok", hits: [], usage: None },
  });
});

t("WorkersAiSearch.answer: a reply that is not the documented shape is SearchFailed, never a fault", async () => {
  for (const reply of [42, {}, { choices: [] }, { choices: [{ message: { content: 7 } }] }, { choices: [{ message: { content: "x" } }], chunks: "no" }]) {
    const got = await as(fakeSearch({ chatCompletions: reply })).answer([userMsg("q")], sOpts());
    assert.equal(got.error.tag, "SearchFailed");
    assert.match(got.error.message, /^unexpected reply from AI Search: /);
  }
});

t("WorkersAiSearch.answer: an empty conversation is a fault, and a bad option is refused before the call", async () => {
  const instance = fakeSearch();
  await assert.rejects(as(instance).answer([], sOpts()), /needs at least one message/);
  assert.equal((await as(instance).answer([userMsg("q")], sOpts({ maxResults: Some(99) }))).error.tag, "SearchInvalidInput");
  assert.equal(instance.calls.length, 0);
});

t("WorkersAiSearch.answer: the platform's refusals map as for search", async () => {
  const failing = (message) => as(fakeSearch({ chatCompletions: new Error(message) })).answer([userMsg("q")], sOpts());
  assert.equal((await failing("rate limited")).error.tag, "SearchRateLimited");
  assert.equal((await failing("boom")).error.tag, "SearchFailed");
});

// #3479: `bynk dev` binds a Vectorize to an index of the developer's own.
t("WorkersVectorize: under bynk dev, warns once unless acknowledged, and never in a deployment", async () => {
  const warnings = [];
  const original = console.warn;
  console.warn = (...args) => warnings.push(args.join(" "));
  try {
    const run = async (env) => new WorkersVectorize({ VECTORIZE_DOCS: fakeIndex(), ...env }, "VECTORIZE_DOCS").describe();
    assert.equal((await run({})).tag, "Ok");
    assert.equal((await run({ BYNK_DEV: "1", BYNK_DEV_ACK_VECTORIZE: "allow" })).tag, "Ok");
    assert.deepEqual(warnings, []);
    assert.equal((await run({ BYNK_DEV: "1" })).tag, "Ok");
    assert.equal(warnings.length, 1);
    assert.match(warnings[0], /may incur charges/);
    assert.match(warnings[0], /https:\/\/developers\.cloudflare\.com\/vectorize\/platform\/pricing\//);
    assert.match(warnings[0], /vectorize = "allow"/);
    assert.doesNotMatch(warnings[0], /\$|free/i);
    assert.equal((await run({ BYNK_DEV: "1" })).tag, "Ok");
    assert.equal(warnings.length, 1);
  } finally {
    console.warn = original;
  }
});

t("WorkersVectorize: an instance with no development index faults, saying how to bind one", async () => {
  const unbound = new WorkersVectorize({ BYNK_DEV: "1" }, "VECTORIZE_MY_DOCS");
  await assert.rejects(() => unbound.describe(), /`MyDocs` has no development index: set `\[dev\.vectorize-index\] MyDocs = "<index-name>"`/);
});

t("WorkersVectorize: the first call under bynk dev checks the index against the declaration", async () => {
  const env = (index, declared) => ({ VECTORIZE_DOCS: index, BYNK_DEV: "1", BYNK_DEV_ACK_VECTORIZE: "allow", BYNK_DEV_INDEX_VECTORIZE_DOCS: declared });
  // A wrong index faults, on every call until it is right.
  const wrong = fakeIndex({ describe: { dimensions: 8, metric: "cosine" } });
  const bad = new WorkersVectorize(env(wrong, "3:cosine"), "VECTORIZE_DOCS");
  await assert.rejects(() => bad.query([0, 0, 0], opts()), /has 8 dimensions and the cosine metric, but the declaration says 3 and cosine/);
  await assert.rejects(() => bad.upsert([vec("a")]), /declaration says 3 and cosine/);
  assert.equal(wrong.calls.filter((c) => c.name === "query" || c.name === "upsert").length, 0);
  // An index that cannot be reached faults, naming that bynk dev never creates one.
  const gone = fakeIndex({ describe: new Error("index not found") });
  await assert.rejects(() => new WorkersVectorize(env(gone, "3:cosine"), "VECTORIZE_DOCS").getByIds(["a"]), /could not reach the development index.*never creates one/);
  // A matching index is checked once, then the call goes ahead.
  const good = fakeIndex({ describe: { config: { dimensions: 3, metric: "cosine" } } });
  const ok = new WorkersVectorize(env(good, "3:cosine"), "VECTORIZE_DOCS");
  assert.equal((await ok.upsert([vec("a")])).tag, "Ok");
  assert.equal((await ok.deleteByIds(["a"])).tag, "Ok");
  assert.equal(good.calls.filter((c) => c.name === "describe").length, 1);
  // The check's own describe is reused by a first `describe()` call: one platform call, not two.
  const once = fakeIndex({ describe: { dimensions: 3, metric: "cosine" } });
  const first = new WorkersVectorize({ ...env(once, "3:cosine"), BYNK_DEV_INDEX_VECTORIZE_DOCS: "3:cosine" }, "VECTORIZE_DOCS");
  assert.deepEqual((await first.describe()).value, { dimensions: 3, metric: { tag: "Some", value: "cosine" } });
  assert.equal(once.calls.filter((c) => c.name === "describe").length, 1);
  // A real `describe()` reports no metric: only the dimensions are compared, and the call goes ahead.
  // (Each uses its own binding: a passed check is remembered per binding.)
  const named = (binding, index, declared) => ({ [binding]: index, BYNK_DEV: "1", BYNK_DEV_ACK_VECTORIZE: "allow", [`BYNK_DEV_INDEX_${binding}`]: declared });
  const real = fakeIndex({ describe: { dimensions: 3, vectorCount: 0, processedUpToMutation: "m" } });
  const live = new WorkersVectorize(named("VECTORIZE_REAL", real, "3:cosine"), "VECTORIZE_REAL");
  assert.equal((await live.upsert([vec("a")])).tag, "Ok");
  const realWrong = new WorkersVectorize(named("VECTORIZE_REALWRONG", fakeIndex({ describe: { dimensions: 8, vectorCount: 0 } }), "3:cosine"), "VECTORIZE_REALWRONG");
  await assert.rejects(() => realWrong.upsert([vec("a")]), /has 8 dimensions, but the declaration says 3;/);
  // Not under bynk dev (a deployment, or bynk test): no check at all.
  const plain = fakeIndex({ describe: { dimensions: 99, metric: "euclidean" } });
  assert.equal((await new WorkersVectorize({ VECTORIZE_DOCS: plain }, "VECTORIZE_DOCS").upsert([vec("a")])).tag, "Ok");
  assert.equal(plain.calls.filter((c) => c.name === "describe").length, 0);
});

// #3480: AI Search is a remote-only binding of its own kind: its warning is
// keyed `ai-search`, acknowledged by its own variable (not Workers AI's), once
// per session, never in a deployment, and links to Cloudflare, not a price.
t("WorkersAiSearch.search: warns once under bynk dev unless the project acknowledged ai-search, and never in a deployment", async () => {
  const warnings = [];
  const original = console.warn;
  console.warn = (...args) => warnings.push(args.join(" "));
  try {
    const run = async (env) => new WorkersAiSearch({ AI_SEARCH_KB: fakeSearch(), ...env }, "AI_SEARCH_KB").search("q", sOpts());
    assert.equal((await run({})).tag, "Ok");
    assert.deepEqual(warnings, []);
    // Workers AI's acknowledgement does not cover AI Search.
    assert.equal((await run({ BYNK_DEV: "1", BYNK_DEV_ACK_AI: "allow" })).tag, "Ok");
    assert.equal(warnings.length, 1);
    assert.match(warnings[0], /may incur charges/);
    assert.match(warnings[0], /https:\/\/developers\.cloudflare\.com\/ai-search\//);
    assert.match(warnings[0], /ai-search = "allow"/);
    assert.doesNotMatch(warnings[0], /\$|free/i);
    // Once per session: a second call, even with no acknowledgement, is quiet.
    assert.equal((await run({ BYNK_DEV: "1" })).tag, "Ok");
    assert.equal(warnings.length, 1);
  } finally {
    console.warn = original;
  }
});

t("WorkersAiSearch.answer: an acknowledged project is never warned", async () => {
  const warnings = [];
  const original = console.warn;
  console.warn = (...args) => warnings.push(args.join(" "));
  try {
    const instance = new WorkersAiSearch({ AI_SEARCH_KB: fakeSearch(), BYNK_DEV: "1", BYNK_DEV_ACK_AI_SEARCH: "allow" }, "AI_SEARCH_KB");
    assert.equal((await instance.answer([userMsg("q")], sOpts())).tag, "Ok");
    assert.deepEqual(warnings, []);
  } finally {
    console.warn = original;
  }
});

// #3479: `upsertValue[M]` arrives boundary-encoded, with an `Option` as `{ kind }`.
t("WorkersVectorize.upsertValue: sends what upsert sends, from the call site's encoding", async () => {
  const index = fakeIndex();
  const wire = [
    { id: "a", values: [0.1, 0.2], metadata: { kind: "Some", value: { category: "faq", year: 2026 } }, namespace: { kind: "Some", value: "ns" } },
    { id: "b", values: [0.3, 0.4], metadata: { kind: "None" }, namespace: { kind: "None" } },
  ];
  assert.deepEqual(await vz(index).upsertValue(wire), { tag: "Ok", value: { id: "m-1" } });
  const sent = index.calls[0];
  assert.equal(sent.name, "upsert");
  assert.deepEqual(sent.args[0], [
    { id: "a", values: [0.1, 0.2], namespace: "ns", metadata: { category: "faq", year: 2026 } },
    { id: "b", values: [0.3, 0.4] },
  ]);
  // The same platform call `upsert` makes for the same vectors.
  const plain = fakeIndex();
  await vz(plain).upsert([vec("a", { values: [0.1, 0.2], metadata: Some('{"category":"faq","year":2026}'), namespace: Some("ns") }), vec("b", { values: [0.3, 0.4] })]);
  assert.deepEqual(plain.calls[0].args[0], sent.args[0]);
});

t("WorkersVectorize.upsertValue: metadata that is not a JSON object faults, as upsert's does", async () => {
  const index = fakeIndex();
  const wire = [{ id: "a", values: [0.1], metadata: { kind: "Some", value: "just text" }, namespace: { kind: "None" } }];
  await assert.rejects(() => vz(index).upsertValue(wire), /must be a JSON object/);
  assert.equal(index.calls.length, 0);
});

// #3477: `WorkersContainer`, against a fake of the Durable Object namespace the
// generated class sits behind. The class itself (starting the container) is
// tested in the runtime; here only what the provider sends and how it reads the
// class's answer.
function fakeContainerNs(answer) {
  const seen = [];
  return {
    seen,
    idFromName: (name) => `id:${name}`,
    get: (id) => ({
      fetch: async (request) => {
        seen.push({ id, url: request.url, method: request.method, body: await request.text() });
        return answer(request);
      },
    }),
  };
}
const creq = (over = {}) => ({ method: { tag: "Post" }, url: "http://renderer/render", contentType: Some("text/plain"), authorization: None, headers: new Map(), body: Some("hello"), ...over });
const cont = (ns) => new WorkersContainer({ CONTAINER_RENDERER: ns }, "CONTAINER_RENDERER");

t("WorkersContainer.send: reaches the named instance and returns the container's response", async () => {
  const ns = fakeContainerNs(() => new Response("<svg/>", { status: 201 }));
  const r = await cont(ns).send("tenant-a", creq());
  assert.equal(r.tag, "Ok");
  assert.equal(r.value.status, 201);
  assert.equal(r.value.body, "<svg/>");
  assert.deepEqual(ns.seen, [{ id: "id:tenant-a", url: "http://renderer/render", method: "POST", body: "hello" }]);
});

t("WorkersContainer.receiveBytes and sendBytes: bytes both ways", async () => {
  const ns = fakeContainerNs(() => new Response(new Uint8Array([1, 2, 3])));
  const got = await cont(ns).receiveBytes("a", creq({ method: { tag: "Get" }, body: None }));
  assert.deepEqual([...got.value.body], [1, 2, 3]);
  const sent = await cont(ns).sendBytes("a", creq({ body: None }), new Uint8Array([9, 8]));
  assert.equal(sent.tag, "Ok");
  assert.equal(ns.seen[1].body, "\u0009\u0008");
});

t("WorkersContainer: a 5xx from the container is its answer, not an error", async () => {
  const r = await cont(fakeContainerNs(() => new Response("boom", { status: 503 }))).send("a", creq());
  assert.equal(r.tag, "Ok");
  assert.equal(r.value.status, 503);
});

t("WorkersContainer: an error the generated class reports is a ContainerError value", async () => {
  const reply = (kind) => () => new Response("the port never listened", { status: 502, headers: { "bynk-container-error": kind } });
  assert.deepEqual((await cont(fakeContainerNs(reply("start-failed"))).send("a", creq())).error, { tag: "StartFailed", message: "the port never listened" });
  assert.deepEqual((await cont(fakeContainerNs(reply("unavailable"))).send("a", creq())).error, { tag: "Unavailable" });
  assert.deepEqual((await cont(fakeContainerNs(reply("timeout"))).send("a", creq())).error, { tag: "Timeout" });
  assert.deepEqual((await cont(fakeContainerNs(reply("other"))).send("a", creq())).error, { tag: "Network" });
});

t("WorkersContainer: a failed call is Network", async () => {
  const r = await cont(fakeContainerNs(() => { throw new Error("socket closed"); })).send("a", creq());
  assert.deepEqual(r.error, { tag: "Network" });
});

t("WorkersContainer: a bad instance name, a refused request or a missing binding faults", async () => {
  const ns = fakeContainerNs(() => new Response("x"));
  for (const bad of ["", "a".repeat(257), "a\nb", "a\u0000b"]) {
    await assert.rejects(() => cont(ns).send(bad, creq()), /an instance name is 1 to 256 bytes/);
  }
  await assert.rejects(() => cont(ns).send("a", creq({ headers: new Map([["host", "x"]]) })), /not one the platform can send/);
  await assert.rejects(() => cont(ns).send("a", creq({ method: { tag: "Get" } })), /not one the platform can send/);
  await assert.rejects(() => new WorkersContainer({}, "CONTAINER_RENDERER").send("a", creq()), /\[\[containers\]\]/);
  assert.equal(ns.seen.length, 0);
});

t("WorkersContainer: a response cannot forge a ContainerError without the header, and the header is the class's", async () => {
  const r = await cont(fakeContainerNs(() => new Response("StartFailed", { status: 500 }))).send("a", creq());
  assert.equal(r.tag, "Ok");
});

t("WorkersContainer: a fault the class reports (`bynk dev` without Docker) is thrown, not returned", async () => {
  const ns = fakeContainerNs(
    () => new Response("the container `Renderer` is not running because Docker is not available", { status: 500, headers: { "bynk-container-fault": "docker" } }),
  );
  await assert.rejects(() => cont(ns).send("a", creq()), /Container\.send: .*Docker is not available/);
  await assert.rejects(() => cont(ns).receiveBytes("a", creq({ method: { tag: "Get" }, body: None })), /Docker/);
});

// #3589: the integration doubles' "not stubbed" fault (marked `bynkNotStubbed`)
// must fault the case. Each binding below is driven against the real double,
// and a binding that catches platform failures as `Err` must not catch it.
t("WorkersAi: an unstubbed integration double faults every operation, never an Err", async () => {
  const ai = new WorkersAi({ AI: __makeIntegrationAi() });
  const notStubbed = /`Ai` binding is not stubbed/;
  await assert.rejects(ai.run("@cf/x/y", "{}"), notStubbed);
  await assert.rejects(ai.generate("@cf/x/y", { messages: [chat("User", "hi")], maxTokens: None, temperature: None, topP: None, seed: None }), notStubbed);
  await assert.rejects(ai.embed("@cf/x/y", ["a"]), notStubbed);
  await assert.rejects(ai.runStream("@cf/x/y", "{}"), notStubbed);
});

t("WorkersAnalyticsSql: an unstubbed integration double faults the query, never an Err", async () => {
  const sql = new WorkersAnalyticsSql({ CF_ANALYTICS_SQL: __makeIntegrationAnalyticsSql() });
  await assert.rejects(sql.query("events.analyticsEngine.signups", "SELECT 1", []), /`AnalyticsSql` binding is not stubbed/);
});

t("WorkersAiSearch: an unstubbed integration double faults search and answer, never an Err", async () => {
  const instance = new WorkersAiSearch({ AI_SEARCH_KB: __makeIntegrationAiSearch("AI_SEARCH_KB") }, "AI_SEARCH_KB");
  await assert.rejects(instance.search("q", sOpts()), /`AI_SEARCH_KB` AI Search binding is not stubbed/);
  await assert.rejects(instance.answer([userMsg("q")], sOpts()), /`AI_SEARCH_KB` AI Search binding is not stubbed/);
});

t("WorkersContainer: an unstubbed integration double faults send and receiveBytes, never an Err", async () => {
  const c = new WorkersContainer({ CONTAINER_RENDERER: __makeIntegrationContainer("CONTAINER_RENDERER") }, "CONTAINER_RENDERER");
  await assert.rejects(c.send("a", creq()), /container `a` is not stubbed/);
  await assert.rejects(c.receiveBytes("a", creq({ method: { tag: "Get" }, body: None })), /container `a` is not stubbed/);
});

t("WorkersStoredSecret, WorkersPostgres and WorkersMySql: an unstubbed integration double faults", async () => {
  const env = { SECRET_K: __makeIntegrationSecretsStoreSecret("SECRET_K"), HYPERDRIVE_MAIN: __makeIntegrationHyperdrive("HYPERDRIVE_MAIN") };
  await assert.rejects(new WorkersStoredSecret(env, "SECRET_K").get(), /`SECRET_K` has no value in a test/);
  await assert.rejects(new WorkersPostgres(env, "HYPERDRIVE_MAIN", async () => assert.fail("not reached")).all("select 1", []), /Hyperdrive binding `HYPERDRIVE_MAIN` has no database/);
  await assert.rejects(new WorkersMySql(env, "HYPERDRIVE_MAIN", async () => assert.fail("not reached")).all("select 1", []), /Hyperdrive binding `HYPERDRIVE_MAIN` has no database/);
});

t("WorkersImages: an unstubbed integration double faults transform and info, never an Err", async () => {
  const images = new WorkersImages({ IMAGES: __makeIntegrationImages() });
  await assert.rejects(images.transform(IMG, imgOpts(), outOpts()), /`Images` binding is not stubbed/);
  await assert.rejects(images.info(IMG), /`Images` binding is not stubbed/);
});

t("WorkersMtls: an unstubbed integration double faults send, never an Err", async () => {
  const m = new WorkersMtls({ MTLS_BACKEND: __makeIntegrationMtls("Backend") }, "MTLS_BACKEND");
  await assert.rejects(m.send(creq()), /`Backend.send` is not stubbed/);
});

// ---- WorkersTcp (#3518) -------------------------------------------------------------------
// Tested against a scripted socket that follows what `design/probes/tcp-3518/` measured on
// `wrangler dev`: chunks follow the sender's writes, a reset delivers what was sent and then
// rejects a read, EOF is a clean end of the readable, and a failed connect is one `opened`
// rejection. Whether the script matches the platform is the conformance fixture's question.

const enc = new TextEncoder();
const dec = new TextDecoder();
const tcpCfg = (over = {}) => ({ host: "cache.example", port: 6379, tls: "on", timeoutMs: 80, ...over });

// `script` is what the peer does, in order: bytes, "eof", "reset", "hang" (never answers) or
// `{ gate, data }` (answers with `data` once `gate` resolves).
function scriptedSocket(script, { opens = Promise.resolve({ remoteAddress: "203.0.113.9:6379" }), upgrade } = {}) {
  const sock = { written: [], closes: 0, upgraded: null };
  // Walked by index: `shift()` on a long script is a linear move each time, so a script of tens of
  // thousands of chunks took seconds (and more under load) in the fixture, not in the reader (#5451).
  let next = 0;
  sock.readable = new ReadableStream({
    async pull(controller) {
      const step = next < script.length ? script[next++] : undefined;
      if (step === undefined || step === "eof") return controller.close();
      if (step === "reset") return controller.error(new Error("Network connection lost."));
      if (step === "hang") return new Promise(() => undefined);
      if (step !== null && typeof step === "object" && "gate" in step) {
        await step.gate;
        return controller.enqueue(enc.encode(step.data));
      }
      controller.enqueue(typeof step === "string" ? enc.encode(step) : step);
    },
  });
  sock.writable = new WritableStream({ write(chunk) { sock.written.push(dec.decode(chunk)); } });
  sock.opened = opens;
  sock.close = async () => { sock.closes += 1; };
  sock.startTls = () => {
    if (upgrade === undefined) throw new TypeError("The `secureTransport` socket option must be set to 'starttls' for startTls to be used.");
    sock.upgraded = upgrade;
    return upgrade;
  };
  return sock;
}

const tcpWith = (sock, cfg = tcpCfg()) => new WorkersTcp("TCP_CACHE", cfg, () => sock);
const tcpErr = (r) => (r.tag === "Err" ? r.error : assert.fail(`expected an Err, got ${JSON.stringify(r)}`));
const tcpOk = (r) => (r.tag === "Ok" ? r.value : assert.fail(`expected an Ok, got ${JSON.stringify(r)}`));

t("WorkersTcp.withConnection: runs the closure on a connection, answers its value and closes the socket", async () => {
  const sock = scriptedSocket(["+PONG\r\n"]);
  let handed;
  const r = await tcpWith(sock).withConnection(async (c) => {
    handed = c;
    tcpOk(await c.send(enc.encode("PING\r\n")));
    return tcpOk(await c.readLine());
  });
  assert.deepEqual(r, { tag: "Ok", value: "+PONG" });
  assert.deepEqual(sock.written, ["PING\r\n"]);
  assert.equal(sock.closes, 1);
  // A call that outlives the closure finds the connection closed and touches no socket.
  assert.deepEqual(tcpErr(await handed.readLine()), { tag: "Closed" });
  assert.deepEqual(tcpErr(await handed.send(enc.encode("x"))), { tag: "Closed" });
  assert.equal(sock.written.length, 1);
});

t("WorkersTcp.withConnection: reads are framed over chunks, one byte at a time or all at once", async () => {
  const bytewise = [..."+OK\r\nhello world\r\n:42\r\n"].map((ch) => ch);
  for (const script of [bytewise, ["+OK\r\nhello world\r\n:42\r\n"], ["+O", "K\r", "\nhello wor", "ld\r\n:4", "2\r\n"]]) {
    const out = await tcpWith(scriptedSocket(script)).withConnection(async (c) => [
      tcpOk(await c.readLine()),
      dec.decode(tcpOk(await c.readExactly(5))),
      dec.decode(tcpOk(await c.readUntil(enc.encode("\r\n")))),
      tcpOk(await c.readLine()),
    ]);
    // `readExactly(5)` took "hello"; `readUntil` took the rest of that line, " world", and the next read began at ":42".
    assert.deepEqual(out, { tag: "Ok", value: ["+OK", "hello", " world", ":42"] });
  }
});

t("WorkersTcp.withConnection: readAll reads to the end of the stream, and past its maximum is LimitExceeded", async () => {
  const whole = await tcpWith(scriptedSocket(["ab", "cd", "ef"])).withConnection(async (c) => dec.decode(tcpOk(await c.readAll(100))));
  assert.deepEqual(whole, { tag: "Ok", value: "abcdef" });
  const over = await tcpWith(scriptedSocket(["abcd", "efgh"])).withConnection(async (c) => tcpErr(await c.readAll(5)));
  assert.deepEqual(over, { tag: "Ok", value: { tag: "LimitExceeded" } });
  const line = await tcpWith(scriptedSocket([new Uint8Array(70 * 1024).fill(0x61)])).withConnection(async (c) => tcpErr(await c.readLine()));
  assert.deepEqual(line, { tag: "Ok", value: { tag: "LimitExceeded" } });
  // The limit holds when the delimiter arrives in the same chunk as the oversized line.
  const long = new Uint8Array(70 * 1024 + 1).fill(0x61);
  long[long.length - 1] = 0x0a;
  const sameChunk = await tcpWith(scriptedSocket([long])).withConnection(async (c) => tcpErr(await c.readLine()));
  assert.deepEqual(sameChunk, { tag: "Ok", value: { tag: "LimitExceeded" } });
});

t("WorkersTcp.withConnection: a read ending early is Closed, a reset is Reset, a silent peer is Timeout", async () => {
  const closed = await tcpWith(scriptedSocket(["no newline", "eof"])).withConnection(async (c) => tcpErr(await c.readLine()));
  assert.deepEqual(closed, { tag: "Ok", value: { tag: "Closed" } });
  const reset = await tcpWith(scriptedSocket(["partial", "reset"])).withConnection(async (c) => tcpErr(await c.readExactly(20)));
  assert.deepEqual(reset, { tag: "Ok", value: { tag: "Reset" } });
  const silent = await tcpWith(scriptedSocket(["hang"])).withConnection(async (c) => tcpErr(await c.readLine()));
  assert.deepEqual(silent, { tag: "Ok", value: { tag: "Timeout" } });
});

t("WorkersTcp.withConnection: a failed connect is Other with the platform's message, a refused destination Disallowed, a stall Timeout", async () => {
  const refused = scriptedSocket([], { opens: Promise.reject(new Error("proxy request failed, cannot connect to the specified address")) });
  assert.deepEqual(await tcpWith(refused).withConnection(async () => assert.fail("not reached")), {
    tag: "Err",
    error: { tag: "Other", message: "proxy request failed, cannot connect to the specified address" },
  });
  assert.equal(refused.closes, 1);
  const sync = new WorkersTcp("TCP_CACHE", tcpCfg({ port: 25 }), () => { throw new Error("Connections to port 25 are prohibited."); });
  assert.deepEqual(await sync.withConnection(async () => assert.fail("not reached")), { tag: "Err", error: { tag: "Disallowed" } });
  const malformed = new WorkersTcp("TCP_CACHE", tcpCfg(), () => { throw new TypeError("Specified address could not be parsed."); });
  assert.deepEqual(await malformed.withConnection(async () => assert.fail("not reached")), {
    tag: "Err",
    error: { tag: "Other", message: "Specified address could not be parsed." },
  });
  const stalled = scriptedSocket([], { opens: new Promise(() => undefined) });
  assert.deepEqual(await tcpWith(stalled).withConnection(async () => assert.fail("not reached")), { tag: "Err", error: { tag: "Timeout" } });
});

t("WorkersTcp.withConnection: a fault in the closure propagates and the socket is still closed", async () => {
  const sock = scriptedSocket([]);
  await assert.rejects(tcpWith(sock).withConnection(async () => { throw new Error("boom"); }), /boom/);
  assert.equal(sock.closes, 1);
});

t("WorkersTcp.withConnection: sendSecret writes the secret's text, sendStream a body, stream the raw bytes, peer the remote address", async () => {
  const sock = scriptedSocket(["ab", "cd"]);
  const r = await tcpWith(sock).withConnection(async (c) => {
    tcpOk(await c.sendSecret(Secret.unsafe("hunter2")));
    async function* body() { yield enc.encode("one"); yield enc.encode("two"); }
    tcpOk(await c.sendStream(body()));
    const seen = [];
    for await (const chunk of c.stream()) seen.push(dec.decode(chunk));
    return { seen, peer: c.peer() };
  });
  assert.deepEqual(sock.written, ["hunter2", "one", "two"]);
  assert.deepEqual(r, { tag: "Ok", value: { seen: ["ab", "cd"], peer: Some("203.0.113.9:6379") } });
});

t("WorkersTcp.withConnection: startTls upgrades in place and fails closed", async () => {
  // Upgrade succeeds: the plaintext connection is then closed, and the TLS socket is the one closed at the end.
  const tls = scriptedSocket(["secure\r\n", "late\r\n"]);
  const plain = scriptedSocket(["220 ready\r\n"], { upgrade: tls });
  let leaked;
  const ok = await tcpWith(plain, tcpCfg({ tls: "starttls" })).withConnection(async (c) => {
    assert.equal(tcpOk(await c.readLine()), "220 ready");
    const secured = tcpOk(await c.startTls());
    leaked = secured;
    assert.deepEqual(tcpErr(await c.readLine()), { tag: "Closed" });
    return tcpOk(await secured.readLine());
  });
  assert.deepEqual(ok, { tag: "Ok", value: "secure" });
  assert.equal(tls.closes, 1);
  // The TLS connection is closed with the closure too: a call that outlives it touches no socket.
  assert.deepEqual(tcpErr(await leaked.readLine()), { tag: "Closed" });
  assert.deepEqual(tcpErr(await leaked.send(enc.encode("x"))), { tag: "Closed" });
  assert.deepEqual(tls.written, []);
  // Bytes buffered before the handshake are never trusted: the upgrade is refused.
  const injected = scriptedSocket(["220 ready\r\nINJECTED"], { upgrade: scriptedSocket([]) });
  const refused = await tcpWith(injected, tcpCfg({ tls: "starttls" })).withConnection(async (c) => {
    tcpOk(await c.readLine());
    const failed = tcpErr(await c.startTls());
    // The plaintext connection is finished, not left usable: a handler that ignores the error
    // can neither send in the clear nor read what was injected.
    assert.deepEqual(tcpErr(await c.send(enc.encode("AUTH secret\r\n"))), { tag: "Closed" });
    assert.deepEqual(tcpErr(await c.readLine()), { tag: "Closed" });
    return failed;
  });
  assert.deepEqual(refused, { tag: "Ok", value: { tag: "TlsFailed" } });
  assert.deepEqual(injected.written, []);
  assert.equal(injected.closes, 1);
  // A synchronous throw from the platform's `startTls()` fails closed too.
  const throwing = scriptedSocket(["ok\r\n"]);
  const thrown = await tcpWith(throwing, tcpCfg({ tls: "starttls" })).withConnection(async (c) => {
    tcpOk(await c.readLine());
    const failed = tcpErr(await c.startTls());
    assert.deepEqual(tcpErr(await c.send(enc.encode("x"))), { tag: "Closed" });
    return failed;
  });
  assert.deepEqual(thrown, { tag: "Ok", value: { tag: "TlsFailed" } });
  assert.deepEqual(throwing.written, []);
  assert.equal(throwing.closes, 1);
  // A handshake that never completes, or fails, is TlsFailed.
  const stalledTls = scriptedSocket([], { opens: new Promise(() => undefined) });
  const stalled = scriptedSocket(["ok\r\n"], { upgrade: stalledTls });
  const stall = await tcpWith(stalled, tcpCfg({ tls: "starttls" })).withConnection(async (c) => {
    tcpOk(await c.readLine());
    const failed = tcpErr(await c.startTls());
    // The platform has taken the plaintext socket, so the connection fails closed, not half-usable.
    assert.deepEqual(tcpErr(await c.readLine()), { tag: "Closed" });
    assert.deepEqual(tcpErr(await c.send(enc.encode("x"))), { tag: "Closed" });
    return failed;
  });
  assert.deepEqual(stall, { tag: "Ok", value: { tag: "TlsFailed" } });
  assert.equal(stalledTls.closes, 1);
  assert.deepEqual(stalled.written, []);
});

// A loopback server that writes one byte at a time, as the probes did, behind the same socket
// shape `connect()` returns, so the buffering is exercised against a real stream.
function loopbackConnect({ hostname, port }) {
  const s = net.connect(port, hostname);
  const opened = new Promise((resolve, reject) => {
    s.once("connect", () => resolve({ remoteAddress: `${s.remoteAddress}:${s.remotePort}` }));
    s.once("error", reject);
  });
  opened.catch(() => undefined);
  return {
    readable: Readable.toWeb(s),
    writable: Writable.toWeb(s),
    opened,
    close: () => new Promise((resolve) => { s.once("close", resolve); s.destroy(); }),
    startTls: () => { throw new TypeError("no TLS on loopback"); },
  };
}

t("WorkersTcp.withConnection: a loopback server answering one byte at a time reads whole", async () => {
  const server = net.createServer((conn) => {
    conn.once("data", async (got) => {
      for (const byte of enc.encode(`echo:${dec.decode(got)}`)) {
        conn.write(Buffer.from([byte]));
        await new Promise((resolve) => setImmediate(resolve));
      }
      conn.end();
    });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  try {
    const { port } = server.address();
    const tcp = new WorkersTcp("TCP_LOOP", { host: "127.0.0.1", port, tls: "off", timeoutMs: 2000 }, loopbackConnect);
    const r = await tcp.withConnection(async (c) => {
      tcpOk(await c.send(enc.encode("PING\r\n")));
      return dec.decode(tcpOk(await c.readAll(1024)));
    });
    assert.deepEqual(r, { tag: "Ok", value: "echo:PING\r\n" });
    const none = new WorkersTcp("TCP_LOOP", { host: "127.0.0.1", port: 1, tls: "off", timeoutMs: 2000 }, loopbackConnect);
    const refused = await none.withConnection(async () => assert.fail("not reached"));
    assert.equal(refused.tag, "Err");
    assert.equal(refused.error.tag, "Other");
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
});

t("WorkersTcp.withConnection: a test double on globalThis.__bynkTcpConnect stands in for cloudflare:sockets", async () => {
  const sock = scriptedSocket(["+PONG\r\n"]);
  globalThis.__bynkTcpConnect = () => sock;
  try {
    const r = await new WorkersTcp("TCP_CACHE", tcpCfg()).withConnection(async (c) => tcpOk(await c.readLine()));
    assert.deepEqual(r, { tag: "Ok", value: "+PONG" });
  } finally {
    delete globalThis.__bynkTcpConnect;
  }
});

t("WorkersTcp.withConnection: a read retried after a Timeout still gets the bytes that arrive late", async () => {
  let release;
  const gate = new Promise((resolve) => { release = resolve; });
  const sock = scriptedSocket([{ gate, data: "+PONG\r\n" }]);
  const r = await tcpWith(sock).withConnection(async (c) => {
    assert.deepEqual(tcpErr(await c.readLine()), { tag: "Timeout" });
    release();
    return tcpOk(await c.readLine());
  });
  assert.deepEqual(r, { tag: "Ok", value: "+PONG" });
});

t("WorkersTcp.withConnection: startTls is refused while a timed-out read is still outstanding", async () => {
  const sock = scriptedSocket([{ gate: new Promise(() => undefined), data: "x" }], { upgrade: scriptedSocket([]) });
  const r = await tcpWith(sock, tcpCfg({ tls: "starttls" })).withConnection(async (c) => {
    assert.deepEqual(tcpErr(await c.readLine()), { tag: "Timeout" });
    const failed = tcpErr(await c.startTls());
    assert.deepEqual(tcpErr(await c.send(enc.encode("x"))), { tag: "Closed" });
    return failed;
  });
  assert.deepEqual(r, { tag: "Ok", value: { tag: "TlsFailed" } });
  assert.deepEqual(sock.written, []);
  assert.equal(sock.closes, 1);
});

t("WorkersTcp.withConnection: stream reads under the timeout, faults on a reset and after the closure", async () => {
  const silent = scriptedSocket(["ab", "hang"]);
  await assert.rejects(
    tcpWith(silent).withConnection(async (c) => {
      for await (const _ of c.stream()) { /* the first chunk, then the silence */ }
    }),
    /the stream failed \(Timeout\)/,
  );
  const reset = scriptedSocket(["ab", "reset"]);
  await assert.rejects(
    tcpWith(reset).withConnection(async (c) => {
      for await (const _ of c.stream()) { /* the first chunk, then the reset */ }
    }),
    /the stream failed \(Reset\)/,
  );
  let outlived;
  await tcpWith(scriptedSocket(["ab", "cd"])).withConnection(async (c) => { outlived = c.stream(); });
  await assert.rejects(outlived.next(), /the connection is closed/);
});

t("WorkersTcp.withConnection: two reads at once each get their own chunk", async () => {
  const sock = scriptedSocket(["A\n", "B\n", "C\n"]);
  const r = await tcpWith(sock).withConnection(async (c) => {
    const [first, second] = await Promise.all([c.readLine(), c.readLine()]);
    return [tcpOk(first), tcpOk(second), tcpOk(await c.readLine())];
  });
  assert.deepEqual(r, { tag: "Ok", value: ["A", "B", "C"] });
});

t("WorkersTcp.withConnection: readExactly refuses a length past 16 MiB without reading", async () => {
  const sock = scriptedSocket(["x"]);
  const r = await tcpWith(sock).withConnection(async (c) => {
    const refused = tcpErr(await c.readExactly(16 * 1024 * 1024 + 1));
    // Nothing was read for it: the byte is still there.
    return [refused, dec.decode(tcpOk(await c.readExactly(1)))];
  });
  assert.deepEqual(r, { tag: "Ok", value: [{ tag: "LimitExceeded" }, "x"] });
});

// The reader must not copy the buffer again for every chunk. That is asserted on the bytes it
// copies, not on the time it takes: a wall-clock bound cannot tell a quadratic copy from a busy
// machine (#5451).
function countingCopies() {
  const proto = Uint8Array.prototype;
  const originals = { set: proto.set, slice: proto.slice, copyWithin: proto.copyWithin };
  const counted = { bytes: 0 };
  proto.set = function (source, ...rest) {
    counted.bytes += source.length;
    return originals.set.call(this, source, ...rest);
  };
  proto.slice = function (...range) {
    const out = originals.slice.apply(this, range);
    counted.bytes += out.length;
    return out;
  };
  proto.copyWithin = function (target, start, end) {
    counted.bytes += Math.max((end ?? this.length) - start, 0);
    return originals.copyWithin.call(this, target, start, end);
  };
  return {
    counted,
    restore() {
      Object.assign(proto, originals);
    },
  };
}

t("WorkersTcp.withConnection: many small chunks read whole, copying each byte a bounded number of times", async () => {
  const total = 60000;
  const chunks = Array.from({ length: total }, (_, i) => (i % 100 === 99 ? "\n" : "a"));
  const copies = countingCopies();
  let lines;
  let all;
  try {
    lines = await tcpWith(scriptedSocket(chunks), tcpCfg({ timeoutMs: 5000 })).withConnection(async (c) => {
      const out = [];
      for (let i = 0; i < 600; i++) out.push(tcpOk(await c.readLine()).length);
      return out;
    });
    all = await tcpWith(scriptedSocket(chunks), tcpCfg({ timeoutMs: 5000 })).withConnection(async (c) => tcpOk(await c.readAll(1 << 20)).length);
  } finally {
    copies.restore();
  }
  assert.equal(lines.tag, "Ok");
  assert.ok(lines.value.every((n) => n === 99));
  assert.deepEqual(all, { tag: "Ok", value: total });
  // Two passes over `total` bytes. Growing the buffer, taking from it and handing a line out each
  // copy a byte a few times; a re-copy of the held bytes for every chunk would be about
  // `total * total / 2` for the `readAll`, a thousand times this.
  assert.ok(copies.counted.bytes <= 16 * 2 * total, `copied ${copies.counted.bytes} bytes for ${2 * total} read`);
});

t("WorkersTcp.withConnection: the line limit does not depend on how the chunks split the delimiter", async () => {
  const body = (n) => new Uint8Array(n).fill(0x61);
  const lineOf = async (script) => tcpWith(scriptedSocket(script)).withConnection(async (c) => {
    const r = await c.readUntil(enc.encode("\r\n"));
    return r.tag === "Ok" ? r.value.length : r.error.tag;
  });
  for (const split of [false, true]) {
    const at = split ? [body(64 * 1024), "\r", "\n"] : [(() => { const b = new Uint8Array(64 * 1024 + 2).fill(0x61); b[64 * 1024] = 0x0d; b[64 * 1024 + 1] = 0x0a; return b; })()];
    assert.deepEqual(await lineOf(at), { tag: "Ok", value: 64 * 1024 }, `at the limit, split=${split}`);
    const over = split ? [body(64 * 1024 + 1), "\r", "\n"] : [(() => { const b = new Uint8Array(64 * 1024 + 3).fill(0x61); b[64 * 1024 + 1] = 0x0d; b[64 * 1024 + 2] = 0x0a; return b; })()];
    assert.deepEqual(await lineOf(over), { tag: "Ok", value: "LimitExceeded" }, `past the limit, split=${split}`);
  }
});

t("WorkersTcp.withConnection: a read still waiting when the closure returns is Closed, not Reset", async () => {
  let release;
  const gate = new Promise((resolve) => { release = resolve; });
  const sock = scriptedSocket([{ gate, data: "late\r\n" }]);
  // The read is wrapped, so the closure returns without awaiting it: it is still waiting when the
  // connection is closed.
  const returned = await tcpWith(sock).withConnection(async (c) => ({ read: c.readLine() }));
  assert.equal(returned.tag, "Ok");
  release();
  assert.deepEqual(await returned.value.read, { tag: "Err", error: { tag: "Closed" } });
});
