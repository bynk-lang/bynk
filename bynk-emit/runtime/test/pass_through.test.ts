// #3752 (pass-through HTTP, slice 3): the runtime half of an `on ANY(…)` route —
// the request view, the upstream exchange and the answer passed through. Each test
// names the row of the track's §8 threat model, or the decision, it holds.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  applyChallenge,
  applyCors,
  applyPassThroughSecurity,
  applySecurityHeaders,
  collidesWithOwnCookie,
  forwarded,
  forwardedOf,
  inboundRequest,
  isBodyTooLarge,
  passThroughOwns,
  passThroughRefuses,
  passThroughResponse,
  passThroughYields,
  privateByDefault,
  passThroughPlace,
  requestHeaders,
  upstreamDouble,
  upstreamForward,
  upstreamPathProblem,
  upstreamRequestHeaders,
  upstreamUrl,
} from "../src/http.ts";
import { __bynkOverlay } from "../src/testing/stub_overlay.ts";
import { mintTraceId, runInTrace } from "../src/traceparent.ts";

const ORIGIN = "https://upstream.example";
const config = { origin: ORIGIN, timeoutSecs: 30 };

/** A fetcher that records what it was asked to send and answers `answer`. */
function recorder(answer: Response = new Response("ok")) {
  const sent: { url: string; init: RequestInit }[] = [];
  const fetcher = async (url: string, init: RequestInit) => {
    sent.push({ url, init });
    return answer;
  };
  return { sent, fetcher };
}

function view(url: string, init?: RequestInit) {
  const request = new Request(url, init);
  return inboundRequest(request, requestHeaders(request));
}

test("D11: an inbound request reads its method, raw query and headers", () => {
  const v = view("https://proxy.example/blog/x?a=1&b=%20", { method: "post", headers: { "x-k": "v" } });
  assert.equal(v.method(), "POST");
  assert.equal(v.query(), "a=1&b=%20");
  assert.deepEqual(v.headers().get("x-k"), { tag: "Some", value: "v" });
  assert.equal(view("https://proxy.example/").query(), "");
});

test("§8 SSRF (protocol-relative, backslash or user-information tricks): no path can change the host", async () => {
  for (const path of ["//other.example/x", "/\\other.example/x", "/@other.example/x", "/%2F%2Fother.example/x"]) {
    const { sent, fetcher } = recorder();
    const got = await upstreamForward(config, view("https://proxy.example/"), path, fetcher);
    if (got.tag === "Ok") {
      assert.equal(new URL(sent[0]!.url).origin, ORIGIN, path);
    } else {
      assert.deepEqual(got.error, { tag: "InvalidPath" }, path);
      assert.equal(sent.length, 0, path);
    }
  }
});

test("§8 SSRF: a path that doesn't start with `/` is refused, nothing sent", async () => {
  for (const path of ["@other.example/x", "other.example", "", ".other.example"]) {
    const { sent, fetcher } = recorder();
    const got = await upstreamForward(config, view("https://proxy.example/"), path, fetcher);
    assert.deepEqual(got, { tag: "Err", error: { tag: "InvalidPath" } }, path);
    assert.equal(sent.length, 0, path);
  }
});

test("§8 SSRF into the upstream's own private paths via `..`: dot segments are refused, encoded or not", () => {
  for (const path of [
    "/a/../admin",
    "/./x",
    "/%2e%2e/admin",
    "/%2E./admin",
    "/..%2F..%2Fadmin",
    "/..%5Cadmin",
    "/a%2F..%2Fb",
    "/a\\..\\admin",
    "/x/..",
  ]) {
    assert.notEqual(upstreamPathProblem(path), null, path);
  }
});

test("§8 SSRF into the upstream's own private paths via `..`: a double- or triple-encoded dot segment is refused", () => {
  for (const path of ["/%252e%252e/admin", "/%252e%252e%252fadmin", "/a%252F..%252Fb", "/%25252e%25252e/admin", "/%25252e/x"]) {
    assert.notEqual(upstreamPathProblem(path), null, path);
  }
});

test("§8 SSRF: a segment still encoded after three decodings is refused", () => {
  assert.notEqual(upstreamPathProblem("/%2525252541"), null);
  assert.equal(upstreamPathProblem("/%252541"), null, "two layers that settle on `A` are fine");
});

test("§8 request smuggling (header and log injection through a decoding upstream): a decoded control character is refused", () => {
  for (const path of ["/%0d%0aX-Injected:%201", "/a%00b", "/a%09b", "/a%7Fb", "/%250d%250a"]) {
    assert.notEqual(upstreamPathProblem(path), null, path);
  }
});

test("§8 SSRF: an encoded slash with no dot component is sent as received", () => {
  for (const path of ["/a%2Fb", "/r2/key%2Fwith%2Fslashes.png", "/a..b/.env", "/"]) {
    assert.equal(upstreamPathProblem(path), null, path);
  }
});

test("D13: `?`, `#` and control characters in a path are refused", () => {
  for (const path of ["/a?b", "/a#b", "/a\u0000b", "/a\nb", "/a\u007fb"]) {
    assert.notEqual(upstreamPathProblem(path), null, JSON.stringify(path));
  }
});

test("D13: the URL is built textually: origin, path, then `?` and the raw query", () => {
  assert.equal(upstreamUrl(ORIGIN, "/posts/x", ""), "https://upstream.example/posts/x");
  assert.equal(upstreamUrl(ORIGIN, "/posts/x", "a=%2F&b"), "https://upstream.example/posts/x?a=%2F&b");
});

test("D13, D14, D15: forward sends the method, path, raw query and body, no credential or client forwarding header, with manual redirects", async () => {
  const { sent, fetcher } = recorder();
  const v = view("https://proxy.example/blog/x?q=1", {
    method: "PUT",
    body: "payload",
    headers: { cookie: "s=1", authorization: "Bearer t", "x-forwarded-for": "6.6.6.6", accept: "text/html" },
  });
  const got = await upstreamForward(config, v, "/x", fetcher);
  assert.equal(got.tag, "Ok");
  assert.equal(sent.length, 1);
  assert.equal(sent[0]!.url, "https://upstream.example/x?q=1");
  assert.equal(sent[0]!.init.method, "PUT");
  assert.equal(sent[0]!.init.redirect, "manual");
  const headers = new Headers(sent[0]!.init.headers);
  assert.equal(headers.get("cookie"), null);
  assert.equal(headers.get("authorization"), null);
  assert.equal(headers.get("x-forwarded-for"), null, "no client address is known here, and the client's is never used");
  assert.equal(headers.get("accept"), "text/html", "an end-to-end header is forwarded");
  assert.equal(await new Response(sent[0]!.init.body as ReadableStream).text(), "payload");
});

test("D15: GET and HEAD carry no body", async () => {
  for (const method of ["GET", "HEAD"]) {
    const { sent, fetcher } = recorder();
    await upstreamForward(config, view("https://proxy.example/", { method }), "/", fetcher);
    assert.equal(sent[0]!.init.body, undefined, method);
  }
});

test("D11: a second forward of one request faults", async () => {
  const { fetcher } = recorder();
  const v = view("https://proxy.example/");
  await upstreamForward(config, v, "/", fetcher);
  await assert.rejects(() => upstreamForward(config, v, "/", fetcher), /at most once/);
});

test("§8 oversized or slow upstream responses: `@timeout` bounds the head (`Err(Timeout)`)", async () => {
  const hang = (_: string, init: RequestInit) =>
    new Promise<Response>((_, reject) => init.signal!.addEventListener("abort", () => reject(new Error("aborted"))));
  const got = await upstreamForward({ origin: ORIGIN, timeoutSecs: 0.05 }, view("https://proxy.example/"), "/", hang);
  assert.deepEqual(got, { tag: "Err", error: { tag: "Timeout" } });
});

test("D19: an unreachable upstream is `Err(Unreachable)`", async () => {
  const refuse = async () => {
    throw new TypeError("fetch failed");
  };
  const got = await upstreamForward(config, view("https://proxy.example/"), "/", refuse);
  assert.deepEqual(got, { tag: "Err", error: { tag: "Unreachable" } });
});

test("D7: methods outside the seven, and an Upgrade (§8 WebSocket upgrade tunnelling), are refused", () => {
  assert.equal(passThroughRefuses(new Request("https://p.example/", { method: "PROPFIND" })), true);
  assert.equal(passThroughRefuses(new Request("https://p.example/", { headers: { upgrade: "websocket" } })), true);
  for (const method of ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"]) {
    assert.equal(passThroughRefuses(new Request("https://p.example/", { method })), false, method);
  }
});

test("D5: an ANY route yields a path an ordinary route matches as specifically", () => {
  assert.equal(passThroughYields("/blog", ["/blog"]), true);
  assert.equal(passThroughYields("/blog/x", ["/blog"]), false);
  const owners: [string, string[]][] = [["/blog/*path", ["/blog"]]];
  assert.equal(passThroughOwns("/blog/x", owners), true);
  assert.equal(passThroughOwns("/blog", owners), false);
  assert.equal(passThroughOwns("/other", owners), false);
});

test("D9: a Forward passes the status, headers and body through, and synthesises nothing", async () => {
  const upstream = new Response("<p>hi</p>", {
    status: 404,
    headers: { "content-type": "text/html", etag: '"u1"', "cache-control": "public, max-age=60", "x-up": "1" },
  });
  const r = passThroughResponse({ tag: "Forward", response: forwarded(upstream) }, new Request("https://p.example/"));
  assert.equal(r.status, 404);
  assert.equal(r.headers.get("etag"), '"u1"');
  assert.equal(r.headers.get("cache-control"), "public, max-age=60");
  assert.equal(r.headers.get("x-up"), "1");
  assert.equal(await r.text(), "<p>hi</p>");
});

test("D9: a Forward of HEAD passes the upstream's HEAD answer, with no body invented", async () => {
  const upstream = new Response(null, { status: 200, headers: { "content-length": "12" } });
  const r = passThroughResponse({ tag: "Forward", response: forwarded(upstream) }, new Request("https://p.example/", { method: "HEAD" }));
  assert.equal(r.status, 200);
  assert.equal(r.body, null);
});

test("§8 credential leakage from the upstream: Set-Cookie and proxy-authenticate are stripped; hop-by-hop too", () => {
  const upstream = new Response("x", {
    headers: [
      ["set-cookie", "a=1; Domain=bynk-lang.org"],
      ["proxy-authenticate", "Basic"],
      ["connection", "close, x-drop"],
      ["keep-alive", "timeout=5"],
      ["x-drop", "1"],
      ["x-keep", "1"],
    ],
  });
  const r = passThroughResponse({ tag: "Forward", response: forwarded(upstream) }, new Request("https://p.example/"));
  for (const name of ["set-cookie", "proxy-authenticate", "connection", "keep-alive", "x-drop"]) {
    assert.equal(r.headers.has(name), false, name);
  }
  assert.equal(r.headers.get("x-keep"), "1");
});

test("D9: an upstream's own HSTS never reaches the proxy's origin; the policy's is stamped", () => {
  const policy = { nosniff: true, hstsMaxAgeSecs: null, htmlCsp: "default-src 'self'", htmlReferrerPolicy: "no-referrer" };
  const upstream = new Response("x", { headers: { "strict-transport-security": "max-age=1; includeSubDomains; preload" } });
  const r = applyPassThroughSecurity(
    passThroughResponse({ tag: "Forward", response: forwarded(upstream) }, new Request("https://p.example/")),
    policy,
  );
  assert.equal(r.headers.has("strict-transport-security"), false);
  assert.equal(r.headers.get("x-content-type-options"), "nosniff");
  const withHsts = applyPassThroughSecurity(new Response("x"), { ...policy, hstsMaxAgeSecs: 600 });
  assert.equal(withHsts.headers.get("strict-transport-security"), "max-age=600");
});

test("D9 (§8 an upstream serving script): HTML security headers are filled, not overwritten", () => {
  const policy = { nosniff: true, hstsMaxAgeSecs: null, htmlCsp: "default-src 'self'", htmlReferrerPolicy: "no-referrer" };
  const own = applyPassThroughSecurity(
    new Response("x", { headers: { "content-type": "text/html", "content-security-policy": "default-src *" } }),
    policy,
  );
  assert.equal(own.headers.get("content-security-policy"), "default-src *");
  assert.equal(own.headers.get("referrer-policy"), "no-referrer");
  const none = applyPassThroughSecurity(new Response("x", { headers: { "content-type": "text/html; charset=utf-8" } }), policy);
  assert.equal(none.headers.get("content-security-policy"), "default-src 'self'");
});

test("§12: a computed policy is not what a forwarded page without one is given", () => {
  const policy = {
    nosniff: true,
    hstsMaxAgeSecs: null,
    htmlCsp: "script-src 'self' 'sha256-abc='; frame-ancestors 'none'",
    htmlCspForward: "frame-ancestors 'none'",
    htmlReferrerPolicy: "no-referrer",
  };
  const none = applyPassThroughSecurity(new Response("x", { headers: { "content-type": "text/html" } }), policy);
  assert.equal(none.headers.get("content-security-policy"), "frame-ancestors 'none'");
  // A page the route answered itself (`Respond`) is the service's own: it is given the computed policy.
  const answered = applyPassThroughSecurity(
    passThroughResponse(
      { tag: "Respond", result: { tag: "Raw", status: 200, body: new Uint8Array(), contentType: "text/html" } as never },
      new Request("https://p.example/"),
    ),
    policy,
  );
  assert.equal(answered.headers.get("content-security-policy"), policy.htmlCsp);
  // The service's own page is still given the computed policy.
  const own = applySecurityHeaders(new Response("x", { headers: { "content-type": "text/html" } }), policy);
  assert.equal(own.headers.get("content-security-policy"), policy.htmlCsp);
});

test("§12: every wrapper between Respond's marking and the security headers returns the Response it was given", () => {
  // `ownAnswers` is keyed by the Response object, so a wrapper that copied it would silently turn a
  // service's own computed policy into the framing-only one. The emitted chain for an ANY route is
  // passThroughResponse, applyChallenge, privateByDefault (credentialed routes), applyCors, then
  // applyPassThroughSecurity.
  const policy = {
    nosniff: true,
    hstsMaxAgeSecs: null,
    htmlCsp: "script-src 'self' 'sha256-abc='; frame-ancestors 'none'",
    htmlCspForward: "frame-ancestors 'none'",
    htmlReferrerPolicy: "no-referrer",
  };
  const raw = { tag: "Respond", result: { tag: "Raw", status: 200, body: new Uint8Array(), contentType: "text/html" } as never };
  for (const method of ["GET", "HEAD"]) {
    const request = new Request("https://p.example/", { method });
    const made = passThroughResponse(raw as never, request);
    const challenged = applyChallenge(made, request, ["Bynk"]);
    assert.equal(challenged, made, `${method}: applyChallenge returns the same Response`);
    const priv = privateByDefault(challenged);
    assert.equal(priv, made, `${method}: privateByDefault returns the same Response`);
    const cors = applyCors(priv, { origins: ["https://a.example"], allowMethods: ["GET"], allowHeaders: [], exposeHeaders: [], credentials: false, maxAgeSecs: null }, "https://a.example");
    assert.equal(cors, made, `${method}: applyCors returns the same Response`);
    const secured = applyPassThroughSecurity(cors, policy);
    assert.equal(secured, made, `${method}: applyPassThroughSecurity returns the same Response`);
    assert.equal(secured.headers.get("content-security-policy"), policy.htmlCsp, `${method}: the service's own page is given the computed policy`);
  }
});

test("§7.4: an upstream 101 is answered 502", () => {
  const upstream = { status: 101, statusText: "", headers: new Headers(), body: null } as unknown as Response;
  const r = passThroughResponse({ tag: "Forward", response: forwarded(upstream) }, new Request("https://p.example/"));
  assert.equal(r.status, 502);
});

test("D8: a Respond answers locally, as an ordinary HttpResult", async () => {
  const r = passThroughResponse(
    { tag: "Respond", result: { tag: "PermanentRedirect", location: "/blog/" } as never },
    new Request("https://p.example/blog"),
  );
  assert.equal(r.status, 308);
  assert.equal(r.headers.get("location"), "/blog/");
});

test("D9: an actor's refusal, a bare HttpResult, is answered as its own status, never as a fault", async () => {
  for (const [tag, status] of [["Unauthorized", 401], ["Forbidden", 403]] as const) {
    const r = passThroughResponse({ tag }, new Request("https://p.example/blog"));
    assert.equal(r.status, status);
    const head = passThroughResponse({ tag }, new Request("https://p.example/blog", { method: "HEAD" }));
    assert.equal(head.status, status);
    assert.equal(await head.text(), "");
  }
});

// D20: the unit tier's `Upstream` double runs the shipped policy, and only the exchange is the
// suite's.

/** An `Upstream` double overlaid by a stub of `exchange` that records what it was handed. */
function stubbedDouble(answer = forwardedOf(200, ["content-type: text/plain"], (async function* () {})())) {
  const sent: { method: string; url: string; headers: Map<string, string>; hasBody: boolean }[] = [];
  const stub = {
    __applies: (op: string) => op === "exchange",
    async exchange(s: (typeof sent)[number]) {
      sent.push(s);
      return { tag: "Ok" as const, value: answer };
    },
  };
  const upstream = __bynkOverlay(upstreamDouble(config, "Origin"), stub, "Origin") as ReturnType<typeof upstreamDouble>;
  return { sent, upstream };
}

test("D20 (§8 SSRF into the upstream's own private paths via ..): an InvalidPath case records exchange called 0 times", async () => {
  for (const path of ["/../admin", "/%2e%2e/admin", "/a/%252e%252e%252fadmin", "//other.example/x"]) {
    const { sent, upstream } = stubbedDouble();
    const got = await upstream.forward(view("https://proxy.example/"), path);
    if (got.tag === "Err") assert.deepEqual(got.error, { tag: "InvalidPath" }, path);
    else assert.equal(new URL(sent[0]!.url).origin, ORIGIN, path);
    if (got.tag === "Err") assert.equal(sent.length, 0, path);
  }
});

test("D20 (§8 credential leakage to the upstream): the sent request carries no inbound cookie or authorization", async () => {
  const { sent, upstream } = stubbedDouble();
  const v = view("https://proxy.example/blog/x?q=1", {
    method: "POST",
    body: "payload",
    headers: { cookie: "s=1", authorization: "Bearer t" },
  });
  const got = await upstream.forward(v, "/x");
  assert.equal(got.tag, "Ok");
  assert.equal(sent.length, 1);
  assert.equal(sent[0]!.method, "POST");
  assert.equal(sent[0]!.url, "https://upstream.example/x?q=1");
  assert.equal(sent[0]!.hasBody, true);
  assert.equal(sent[0]!.headers.has("cookie"), false);
  assert.equal(sent[0]!.headers.has("authorization"), false);
});

test("D20: an unstubbed exchange faults, and never reaches the network", async () => {
  await assert.rejects(() => upstreamDouble(config, "Origin").forward(view("https://proxy.example/"), "/x"), /`Origin.exchange` is not stubbed/);
});

test("D20: Forwarded.of builds the upstream's status, headers and streamed body", async () => {
  const body = (async function* () {
    yield new TextEncoder().encode("he");
    yield new TextEncoder().encode("llo");
  })();
  const f = forwardedOf(404, ["content-type: text/html", "x-a: 1", "no colon"], body);
  const response = passThroughResponse({ tag: "Forward", response: f }, new Request("https://proxy.example/"), {});
  assert.equal(response.status, 404);
  assert.equal(response.headers.get("x-a"), "1");
  assert.equal(await response.text(), "hello");
  const empty = forwardedOf(204, [], (async function* () { yield new Uint8Array([1]); })());
  assert.equal(passThroughResponse({ tag: "Forward", response: empty }, new Request("https://proxy.example/"), {}).status, 204);
});

test("D20 (§8 credential leakage from the upstream): forward's answer has no Set-Cookie, proxy-authenticate, hop-by-hop or upstream HSTS", async () => {
  const lines = ["set-cookie: s=1", "proxy-authenticate: Basic", "connection: x-hop", "x-hop: 1", "strict-transport-security: max-age=1", "x-kept: yes"];
  const { upstream } = stubbedDouble(forwardedOf(200, lines, (async function* () {})()));
  const got = await upstream.forward(view("https://proxy.example/"), "/x");
  assert.equal(got.tag, "Ok");
  if (got.tag !== "Ok") return;
  for (const name of ["set-cookie", "proxy-authenticate", "connection", "x-hop", "strict-transport-security"]) {
    assert.deepEqual(got.value.header(name), { tag: "None" }, name);
  }
  assert.deepEqual(got.value.header("x-kept"), { tag: "Some", value: "yes" });
});

// Slice 4a (D14, D15, D18): the request side of the forwarding policy.

/** What `upstreamRequestHeaders` sends for a request with `headers`, under `extra` config. */
function sentHeaders(headers: Record<string, string> | [string, string][], extra: Partial<typeof config> & Record<string, unknown> = {}, url = "https://proxy.example/blog/x") {
  const request = new Request(url, { headers });
  return upstreamRequestHeaders({ ...config, ...extra }, inboundRequest(request, requestHeaders(request)), request);
}

test("D14 (§8 poisoning through forwarding headers): x-forwarded-* are replaced, never appended to, and forwarded/x-real-ip dropped", () => {
  const got = sentHeaders(
    { "x-forwarded-for": "6.6.6.6", "X-Forwarded-Host": "evil.example", "x-forwarded-proto": "http", forwarded: "for=6.6.6.6", "x-real-ip": "6.6.6.6", "cf-connecting-ip": "203.0.113.7" },
    { clientIpHeader: "cf-connecting-ip" },
  );
  assert.equal(got.get("x-forwarded-for"), "203.0.113.7", "only the platform's address, never the client's value");
  assert.equal(got.get("x-forwarded-host"), "proxy.example");
  assert.equal(got.get("x-forwarded-proto"), "https");
  assert.equal(got.get("forwarded"), null);
  assert.equal(got.get("x-real-ip"), null);
  assert.equal(got.get("cf-connecting-ip"), null, "cf-* are stripped");
});

test("D14 (§8 poisoning through forwarding headers): every other client-address header an upstream may trust is stripped, whatever its case", () => {
  const names = ["True-Client-IP", "x-client-ip", "X-Cluster-Client-IP", "client-ip", "Fastly-Client-IP", "x-originating-ip", "X-Remote-IP", "x-remote-addr", "cf-connecting-ipv6"];
  const got = sentHeaders(Object.fromEntries(names.map((n) => [n, "6.6.6.6"])), { clientIpHeader: "cf-connecting-ip" });
  for (const name of names) assert.equal(got.get(name), null, name);
  got.forEach((value, name) => assert.ok(!value.includes("6.6.6.6"), `${name}: ${value}`));
});

test("D14 (§8 visitor IP leaked to a third party): @forwardedFor(false) sends no x-forwarded-for, and none is sent where no address is known", () => {
  const headers = { "cf-connecting-ip": "203.0.113.7", "x-forwarded-for": "6.6.6.6" };
  assert.equal(sentHeaders(headers, { clientIpHeader: "cf-connecting-ip", forwardedFor: false }).get("x-forwarded-for"), null);
  assert.equal(sentHeaders(headers).get("x-forwarded-for"), null, "no platform report of the address: left out");
});

test("D14 (§8 credential leakage to the upstream): authorization and cookie only when named; proxy-authorization, cf-access-* never", () => {
  const headers = { authorization: "Bearer t", cookie: "s=1", "proxy-authorization": "Basic x", "cf-access-jwt-assertion": "jwt", "CF-Ray": "r" };
  const plain = sentHeaders(headers);
  for (const name of ["authorization", "cookie", "proxy-authorization", "cf-access-jwt-assertion", "cf-ray"]) assert.equal(plain.get(name), null, name);
  const opted = sentHeaders(headers, { forwardHeaders: ["authorization", "cookie"] });
  assert.equal(opted.get("authorization"), "Bearer t");
  assert.equal(opted.get("cookie"), "s=1");
  assert.equal(opted.get("proxy-authorization"), null);
  assert.equal(opted.get("cf-access-jwt-assertion"), null);
});

test("D14 (§8 credential leakage to the upstream): the route actor's consumed credential is never forwarded, even when named", () => {
  const request = new Request("https://proxy.example/", { headers: { authorization: "Bearer t", "x-sig": "s" } });
  const view_ = inboundRequest(request, requestHeaders(request, undefined, ["authorization", "x-sig"]));
  const got = upstreamRequestHeaders({ ...config, forwardHeaders: ["authorization"] }, view_, request);
  assert.equal(got.get("authorization"), null);
  assert.equal(got.get("x-sig"), null);
});

test("D14 (§8 request smuggling): hop-by-hop, platform-owned and Connection-listed names are stripped, case-insensitively", () => {
  const got = sentHeaders([
    ["Connection", "keep-alive, X-Hop ,  x-OTHER"],
    ["Keep-Alive", "timeout=5"],
    ["TE", "trailers"],
    ["Trailer", "x"],
    ["Upgrade", "h2c"],
    ["Proxy-Connection", "keep-alive"],
    ["Expect", "100-continue"],
    ["x-hop", "1"],
    ["X-Other", "2"],
    ["x-kept", "3"],
  ]);
  for (const name of ["connection", "keep-alive", "te", "trailer", "upgrade", "proxy-connection", "expect", "x-hop", "x-other", "host", "content-length"]) {
    assert.equal(got.get(name), null, name);
  }
  assert.equal(got.get("x-kept"), "3");
});

test("D18: a client's traceparent is never forwarded; @propagateTrace(true) sends ours only inside a trace", () => {
  const client = { traceparent: "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01", tracestate: "k=v" };
  const plain = sentHeaders(client);
  assert.equal(plain.get("traceparent"), null);
  assert.equal(plain.get("tracestate"), null);
  assert.equal(sentHeaders(client, { propagateTrace: true }).get("traceparent"), null, "outside a trace, none");
  const trace = mintTraceId();
  const opted = runInTrace(trace, () => sentHeaders(client, { propagateTrace: true }));
  const sentTrace = opted.get("traceparent") ?? "";
  assert.match(sentTrace, new RegExp(`^00-${trace}-[0-9a-f]{16}-01$`), "our trace, with a fresh span id");
  assert.notEqual(sentTrace, client.traceparent, "never the client's own");
  assert.equal(opted.get("tracestate"), null);
  assert.equal(runInTrace(trace, () => sentHeaders(client)).get("traceparent"), null, "off by default, even inside a trace");
});

test("D15 (§8 oversized request bodies): a declared Content-Length over the cap is refused before anything is sent", async () => {
  const { sent, fetcher } = recorder();
  const request = new Request("https://proxy.example/", { method: "POST", body: "x".repeat(20), headers: { "content-length": "20" } });
  const v = inboundRequest(request, requestHeaders(request), 10);
  await assert.rejects(() => upstreamForward(config, v, "/", fetcher), (e: unknown) => isBodyTooLarge(e));
  assert.equal(sent.length, 0);
});

test("D15 (§8 oversized request bodies): a body that runs past the cap aborts the exchange as BodyTooLarge, never an Err", async () => {
  const stream = new ReadableStream<Uint8Array>({
    start(c) {
      c.enqueue(new Uint8Array(8));
      c.enqueue(new Uint8Array(8));
      c.close();
    },
  });
  const request = new Request("https://proxy.example/", { method: "POST", body: stream, duplex: "half" } as RequestInit);
  const v = inboundRequest(request, requestHeaders(request), 10);
  const reading = async (_url: string, init: RequestInit) => {
    await new Response(init.body as ReadableStream).arrayBuffer();
    return new Response("ok");
  };
  await assert.rejects(() => upstreamForward(config, v, "/", reading), (e: unknown) => isBodyTooLarge(e) && !String((e as Error).message).includes("Bearer"));
});

test("D15: a body within the cap is sent whole", async () => {
  const { sent, fetcher } = recorder();
  const request = new Request("https://proxy.example/", { method: "POST", body: "hello" });
  await upstreamForward(config, inboundRequest(request, requestHeaders(request), 10), "/", fetcher);
  assert.equal(await new Response(sent[0]!.init.body as ReadableStream).text(), "hello");
});

// Slice 4b (D9, D14, D16): the response side of the forwarding policy.

/** `upstreamForward` for a request to `requestPath` matched by `pattern`, forwarding `sentPath`,
 *  to an upstream that answers `answer`, under `extra` config. */
async function answered(pattern: string, requestPath: string, sentPath: string, answer: Response, extra: Record<string, unknown> = {}, init?: RequestInit) {
  const request = new Request(`https://proxy.example${requestPath}`, init);
  const v = inboundRequest(request, requestHeaders(request), 1048576, passThroughPlace(pattern, new URL(request.url).pathname));
  const got = await upstreamForward({ ...config, ...extra }, v, sentPath, async () => answer);
  assert.equal(got.tag, "Ok");
  return got.tag === "Ok" ? got.value : (undefined as never);
}

const redirect = (location: string, more: Record<string, string> = {}) => new Response(null, { status: 302, headers: { location, ...more } });
const location = (f: { header(n: string): { tag: string; value?: string } }) => f.header("location").value;

test("D16: a place is rebuilt from the matched segments, never sliced from the raw path; a root mount is empty", () => {
  assert.deepEqual(passThroughPlace("/blog/*path", "/blog/posts/x"), { mount: "/blog", rest: "/posts/x" });
  assert.deepEqual(passThroughPlace("/blog/*path", "//blog/posts/x"), { mount: "/blog", rest: "/posts/x" });
  assert.deepEqual(passThroughPlace("/:tenant/*path", "//evil.example/x"), { mount: "/evil.example", rest: "/x" });
  assert.deepEqual(passThroughPlace("/*path", "/posts/x"), { mount: "", rest: "/posts/x" });
});

test("D16: a Location into the upstream is rewritten onto the proxy by reversing the mapping", async () => {
  const f = await answered("/blog/*path", "/blog/posts/x", "/posts/x", redirect("/posts/x/"));
  assert.equal(location(f), "/blog/posts/x/");
  const abs = await answered("/blog/*path", "/blog/posts/x", "/posts/x", redirect(`${ORIGIN}/posts/x/?a=1#t`));
  assert.equal(location(abs), "/blog/posts/x/?a=1#t", "an absolute URL on the upstream, with its query and fragment");
  const relative = await answered("/blog/*path", "/blog/posts/x", "/posts/x", redirect("y"));
  assert.equal(location(relative), "/blog/posts/y", "resolved against the URL that was sent");
});

test("§8 open redirect through the rewrite itself: extra leading slashes in the request never make a protocol-relative Location", async () => {
  const f = await answered("/blog/*path", "//blog/posts/x", "/posts/x", redirect("/posts/x/"));
  assert.equal(location(f), "/blog/posts/x/");
});

test("§8 open redirect through the rewrite itself: a parameter in the mount stays a path on the proxy", async () => {
  const f = await answered("/:tenant/*path", "//evil.example/x", "/x", redirect("/x/"));
  assert.equal(location(f), "/evil.example/x/");
});

test("D16: a root mount (ANY(\"/*path\")) rewrites with an empty mount, never `//`", async () => {
  const f = await answered("/*path", "/posts/x", "/posts/x", redirect("/posts/x/"));
  assert.equal(location(f), "/posts/x/");
  const top = await answered("/*path", "/x", "/x", redirect("/"));
  assert.equal(location(top), "/");
});

test("D16: a base matches on a segment boundary: /v1 holds /v1/x but not /v1beta/x", async () => {
  const inside = await answered("/blog/*path", "/blog/x", "/v1/x", redirect("/v1/y"));
  assert.equal(location(inside), "/blog/y");
  const prefix = await answered("/blog/*path", "/blog/x", "/v1/x", redirect("/v1beta/x"));
  assert.equal(location(prefix), `${ORIGIN}/v1beta/x`, "outside the base: the resolved absolute URL, still the upstream");
});

test("D16: the last check: a rewrite that wouldn't start with exactly one `/` sends the resolved absolute Location", async () => {
  const f = await answered("/*path", "/x", "/v1/x", redirect("/v1"));
  assert.equal(location(f), `${ORIGIN}/v1`);
  const doubled = await answered("/*path", "/x", "/v1/x", redirect("/v1//evil.example/x"));
  assert.equal(location(doubled), `${ORIGIN}/v1//evil.example/x`, "never a protocol-relative //evil.example");
});

test("D16: when the mapping can't be reversed, the resolved absolute Location passes; it still names the upstream", async () => {
  const f = await answered("/blog/*path", "/blog/a", "/elsewhere", redirect("/elsewhere/next"));
  assert.equal(location(f), `${ORIGIN}/elsewhere/next`);
});

test("§8 open redirect via the upstream (D16): an off-origin Location passes unchanged", async () => {
  const f = await answered("/blog/*path", "/blog/x", "/x", redirect("https://elsewhere.example/landing"));
  assert.equal(location(f), "https://elsewhere.example/landing");
});

/** The `Set-Cookie`s `forward` passes on for `cookies`, under `@responseCookies(true)`. */
async function cookiesPassed(pattern: string, requestPath: string, sentPath: string, cookies: string[]) {
  const headers = new Headers();
  for (const c of cookies) headers.append("set-cookie", c);
  const f = await answered(pattern, requestPath, sentPath, new Response("ok", { headers }), { responseCookies: true });
  return passThroughResponse({ tag: "Forward", response: f }, new Request("https://proxy.example/"), {}).headers.getSetCookie();
}

test("§8 Set-Cookie scoping (D14, D16): without @responseCookies every Set-Cookie is stripped", async () => {
  const f = await answered("/blog/*path", "/blog/x", "/x", new Response("ok", { headers: { "set-cookie": "s=1; Path=/" } }));
  assert.deepEqual(passThroughResponse({ tag: "Forward", response: f }, new Request("https://proxy.example/"), {}).headers.getSetCookie(), []);
});

test("§8 Set-Cookie scoping: Domain is removed and Path mapped onto the mount; a path outside the base is dropped", async () => {
  const got = await cookiesPassed("/blog/*path", "/blog/x", "/v1/x", [
    "a=1; Path=/v1/x; Domain=bynk-lang.org; Secure; HttpOnly",
    "b=2; Path=/v1",
    "c=3; Path=/other",
  ]);
  assert.deepEqual(got, ["a=1; Secure; HttpOnly; Path=/blog/x", "b=2; Path=/blog"]);
});

test("§8 Set-Cookie scoping: with an empty base, `/` maps to the mount and `/x` under it", async () => {
  assert.deepEqual(await cookiesPassed("/blog/*path", "/blog/x", "/x", ["a=1; Path=/", "b=2; Path=/x"]), ["a=1; Path=/blog/", "b=2; Path=/blog/x"]);
});

test("§8 Set-Cookie scoping: a __Host- cookie is kept under a root mount and dropped under any other", async () => {
  assert.deepEqual(await cookiesPassed("/*path", "/x", "/x", ["__Host-s=1; Path=/; Secure"]), ["__Host-s=1; Secure; Path=/"]);
  assert.deepEqual(await cookiesPassed("/blog/*path", "/blog/x", "/x", ["__Host-s=1; Path=/; Secure"]), []);
});

test("§8 open redirect through the rewrite itself: a cookie Path that would map to `//` is dropped", async () => {
  assert.deepEqual(await cookiesPassed("/*path", "/x", "/v1/x", ["s=1; Path=/v1//evil.example/x"]), []);
});

test("§8 Set-Cookie scoping: a cookie without a usable Path takes RFC 6265's default path, then is mapped", async () => {
  assert.deepEqual(await cookiesPassed("/blog/*path", "/blog/x", "/v1/x", ["a=1", "b=2; Path=", "c=3; Path=rel"]), [
    "a=1; Path=/blog",
    "b=2; Path=/blog",
    "c=3; Path=/blog",
  ]);
  assert.deepEqual(await cookiesPassed("/blog/*path", "/blog/a/b", "/v1/a/b", ["d=4"]), ["d=4; Path=/blog/a"], "the sent path up to its last `/`");
  assert.deepEqual(await cookiesPassed("/blog/*path", "/blog/a", "/elsewhere", ["e=5"]), [], "a default path the mapping can't reverse is dropped");
});

test("§8 Set-Cookie scoping (#4669): an upstream cookie named like one of the proxy's own is dropped, the log naming no value", async () => {
  const warned: string[] = [];
  const original = console.warn;
  console.warn = (m: string) => warned.push(m);
  let got: string[];
  try {
    const headers = new Headers();
    for (const c of ["session=evil; Path=/", "__Host-session=evil; Path=/; Secure", "__SECURE-session=evil; Path=/; Secure", "theirs=1; Path=/"]) headers.append("set-cookie", c);
    const f = await answered("/*path", "/x", "/x", new Response("ok", { headers }), { responseCookies: true, ownCookies: ["session"] });
    got = passThroughResponse({ tag: "Forward", response: f }, new Request("https://proxy.example/"), {}).headers.getSetCookie();
  } finally {
    console.warn = original;
  }
  assert.deepEqual(got, ["theirs=1; Path=/"], "a cookie of another name is kept");
  assert.equal(warned.length, 3);
  assert.ok(warned.every((w) => !w.includes("evil") && !w.includes("session")), warned.join("\n"));
});

test("§8 Set-Cookie scoping (#4669): names collide as a browser compares them, a __Host- or __Secure- prefix set aside in any case", () => {
  assert.equal(collidesWithOwnCookie("sid=1; Path=/", ["sid"]), true);
  assert.equal(collidesWithOwnCookie("__Host-sid=1", ["sid"]), true);
  assert.equal(collidesWithOwnCookie("__host-sid=1", ["__Host-sid"]), true);
  assert.equal(collidesWithOwnCookie("sid=1", ["__Secure-sid"]), true);
  assert.equal(collidesWithOwnCookie("SID=1", ["sid"]), false, "a cookie name is case-sensitive");
  assert.equal(collidesWithOwnCookie("sidx=1", ["sid"]), false);
  assert.equal(collidesWithOwnCookie("sid=1", []), false);
});

test("§8 Set-Cookie scoping (#4669): a nameless upstream cookie, which a browser sends back as its bare value, is always dropped", async () => {
  assert.equal(collidesWithOwnCookie("=session=evil; Path=/", ["session"]), true, "read back as `session=evil`");
  assert.equal(collidesWithOwnCookie("session; Path=/", ["session"]), true, "no `=`: an empty name, the value `session`");
  assert.equal(collidesWithOwnCookie(" =x=1", []), true, "whatever the proxy owns");
  const got = await cookiesPassed("/*path", "/x", "/x", ["=session=evil; Path=/", "theirs=1; Path=/"]);
  assert.deepEqual(got, ["theirs=1; Path=/"]);
});

test("§8 Set-Cookie scoping (#4669): a __HOST- prefix is a __Host- one, so it is dropped under a non-root mount", async () => {
  assert.deepEqual(await cookiesPassed("/blog/*path", "/blog/x", "/x", ["__HOST-s=1; Path=/; Secure"]), []);
  assert.deepEqual(await cookiesPassed("/*path", "/x", "/x", ["__HOST-s=1; Path=/; Secure"]), ["__HOST-s=1; Secure; Path=/"]);
});

test("§8 Set-Cookie scoping: a cookie is dropped when the mapping can't be reversed, and the log names no value", async () => {
  const warned: string[] = [];
  const original = console.warn;
  console.warn = (m: string) => warned.push(m);
  try {
    assert.deepEqual(await cookiesPassed("/blog/*path", "/blog/a", "/elsewhere", ["secret=s3cr3t; Path=/"]), []);
  } finally {
    console.warn = original;
  }
  assert.equal(warned.length, 1);
  assert.ok(!warned[0]!.includes("s3cr3t") && !warned[0]!.includes("secret"), warned[0]);
});

/** The `Cache-Control` the router sends for an upstream answer with `cacheControl`. */
async function cacheControl(cacheControlValue: string | null, extra: Record<string, unknown> = {}, opts: Record<string, unknown> = {}, headers?: Record<string, string>, answerHeaders: Record<string, string> = {}) {
  const h = new Headers(answerHeaders);
  if (cacheControlValue !== null) h.set("cache-control", cacheControlValue);
  const f = await answered("/blog/*path", "/blog/x", "/x", new Response("ok", { headers: h }), extra, { headers });
  return passThroughResponse({ tag: "Forward", response: f }, new Request("https://proxy.example/blog/x"), opts).headers.get("cache-control");
}

test("§8 one user's answer in a shared cache (D9): a credentialed route's answer is forced private, no-store kept", async () => {
  assert.equal(await cacheControl("public, max-age=60, s-maxage=600", {}, { credentialed: true }), "private, max-age=60");
  assert.equal(await cacheControl(null, {}, { credentialed: true }), "private");
  assert.equal(await cacheControl("no-store", {}, { credentialed: true }), "no-store");
  assert.equal(await cacheControl("public, max-age=60"), "public, max-age=60", "an uncredentialed answer passes");
});

test("§8 one user's answer in a shared cache (D9): forwarding Authorization or Cookie forces private", async () => {
  assert.equal(await cacheControl("public, max-age=60", { forwardHeaders: ["cookie"] }, {}, { cookie: "s=1" }), "private, max-age=60");
  assert.equal(await cacheControl("public, max-age=60", { forwardHeaders: ["cookie"] }, {}, {}), "public, max-age=60", "nothing was forwarded");
});

test("§8 one user's answer in a shared cache (D9): a surviving Set-Cookie forces private", async () => {
  assert.equal(await cacheControl("public, max-age=60", { responseCookies: true }, {}, undefined, { "set-cookie": "a=1; Path=/" }), "private, max-age=60");
});

test("§8 cache poisoning (D9): under EdgeCache an answer that varies on anything but Accept-Encoding is no-store", async () => {
  assert.equal(await cacheControl("public, max-age=60", {}, { edgeCache: true }, undefined, { vary: "Accept-Language" }), "no-store");
  assert.equal(await cacheControl("public, max-age=60", {}, { edgeCache: true }, undefined, { vary: "accept-encoding" }), "public, max-age=60");
  assert.equal(await cacheControl("public, max-age=60", {}, {}, undefined, { vary: "Accept-Language" }), "public, max-age=60", "Vary passes for browsers and other caches");
});
