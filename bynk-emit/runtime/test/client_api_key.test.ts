// #3939 (slice 5): the generated client sends an `ApiKey` actor's key where the actor reads it, and holds
// it to the credential rules: never over cleartext to a remote host (#4610), never echoed by a refusal (#4647).
import { test } from "node:test";
import assert from "node:assert/strict";
import { __call, CleartextCredential, type ClientOptions } from "../src/client/http_client.ts";
import { Ok } from "../src/result.ts";

const KEY = "acme_0123456789abcdefghijklmnopqrstuvw_secretsecretsecretsecretsecretsecretsecretCHECK1";
const reply = { 200: [{ kind: "Ok", body: "none" as const }] };
const defaultForm = { method: "GET", path: "/things", replies: reply, apiKeys: [{ actor: "Client" }] };
const namedForm = { method: "GET", path: "/things", replies: reply, apiKeys: [{ actor: "Client", header: "x-api-key" }] };
const build = () => Ok({});

/** A `fetch` that records the headers of what it was asked for. */
function recorder(): { fetch: typeof globalThis.fetch; seen: Headers[] } {
  const seen: Headers[] = [];
  const fetch = (async (_url: unknown, init?: RequestInit) => {
    seen.push(new Headers(init?.headers));
    return new Response(null, { status: 200 });
  }) as typeof globalThis.fetch;
  return { fetch, seen };
}

test("the default form sends Authorization: Bearer <key>", async () => {
  const r = recorder();
  await __call({ baseUrl: "https://api.example.com", fetch: r.fetch, apiKeys: { Client: KEY } }, undefined, defaultForm, build);
  assert.equal(r.seen[0].get("authorization"), `Bearer ${KEY}`);
  assert.equal(r.seen[0].get("x-api-key"), null);
});

test("the named-header form sends the raw key in that header, and no Authorization", async () => {
  const r = recorder();
  await __call({ baseUrl: "https://api.example.com", fetch: r.fetch, apiKeys: { Client: async () => KEY } }, undefined, namedForm, build);
  assert.equal(r.seen[0].get("x-api-key"), KEY);
  assert.equal(r.seen[0].get("authorization"), null);
});

test("a route with no key configured sends none", async () => {
  const r = recorder();
  await __call({ baseUrl: "https://api.example.com", fetch: r.fetch }, undefined, namedForm, build);
  assert.equal(r.seen[0].get("x-api-key"), null);
});

test("the named header over a remote http:// is refused, the key is not echoed, and nothing is sent", async () => {
  for (const route of [defaultForm, namedForm]) {
    const r = recorder();
    const options: ClientOptions = { baseUrl: "http://api.example.com", fetch: r.fetch, apiKeys: { Client: KEY } };
    await assert.rejects(
      () => __call(options, undefined, route, build),
      (e: unknown) => {
        assert.ok(e instanceof CleartextCredential);
        assert.ok(!e.message.includes(KEY) && !e.message.includes("secretsecret"), "the refusal does not echo the key");
        assert.ok(!JSON.stringify(e).includes("secretsecret"));
        return true;
      },
    );
    assert.deepEqual(r.seen, [], "nothing was sent");
  }
});

test("a key passed through plain headers on a named-header route is held to the same rule", async () => {
  const r = recorder();
  await assert.rejects(
    () => __call({ baseUrl: "http://api.example.com", fetch: r.fetch, headers: { "x-api-key": KEY } }, undefined, namedForm, build),
    CleartextCredential,
  );
  assert.deepEqual(r.seen, []);
});

test("the key goes to loopback over http://", async () => {
  for (const route of [defaultForm, namedForm]) {
    const r = recorder();
    await __call({ baseUrl: "http://localhost:8787", fetch: r.fetch, apiKeys: { Client: KEY } }, undefined, route, build);
    assert.equal(r.seen.length, 1);
  }
});

test("a key that cannot be a header value is refused as Invalid without printing it", async () => {
  for (const bad of [`${KEY}\nx-injected: 1`, "has space", "", "naïve"]) {
    const r = recorder();
    const out = await __call({ baseUrl: "https://api.example.com", fetch: r.fetch, apiKeys: { Client: bad } }, undefined, namedForm, build);
    assert.deepEqual(r.seen, []);
    const failure = out as { kind: string; error: { path: string } };
    assert.equal(failure.kind, "Invalid");
    assert.equal(failure.error.path, "apiKeys.Client");
    assert.ok(!JSON.stringify(out).includes("injected") && !JSON.stringify(out).includes("has space"));
  }
});

test("a header the caller set wins over the key", async () => {
  const r = recorder();
  await __call(
    { baseUrl: "https://api.example.com", fetch: r.fetch, apiKeys: { Client: KEY } },
    { headers: { authorization: "Bearer user-token" } },
    defaultForm,
    build,
  );
  assert.equal(r.seen[0].get("authorization"), "Bearer user-token");
  const n = recorder();
  await __call({ baseUrl: "https://api.example.com", fetch: n.fetch, headers: { "x-api-key": "mine" }, apiKeys: { Client: KEY } }, undefined, namedForm, build);
  assert.equal(n.seen[0].get("x-api-key"), "mine");
});

test("a route with two ApiKey actors sends the first one that has a key, in declared order", async () => {
  const route = {
    method: "GET",
    path: "/things",
    replies: reply,
    apiKeys: [{ actor: "Client" }, { actor: "Robot", header: "x-robot-key" }],
  };
  const both = recorder();
  await __call({ baseUrl: "https://api.example.com", fetch: both.fetch, apiKeys: { Robot: "r".repeat(20), Client: KEY } }, undefined, route, build);
  assert.equal(both.seen[0].get("authorization"), `Bearer ${KEY}`);
  assert.equal(both.seen[0].get("x-robot-key"), null);
  const robotOnly = recorder();
  await __call({ baseUrl: "https://api.example.com", fetch: robotOnly.fetch, apiKeys: { Robot: "r".repeat(20) } }, undefined, route, build);
  assert.equal(robotOnly.seen[0].get("x-robot-key"), "r".repeat(20));
  assert.equal(robotOnly.seen[0].get("authorization"), null);
  const remote = recorder();
  await assert.rejects(
    () => __call({ baseUrl: "http://api.example.com", fetch: remote.fetch, apiKeys: { Robot: "r".repeat(20) } }, undefined, route, build),
    CleartextCredential,
  );
  assert.deepEqual(remote.seen, []);
});
