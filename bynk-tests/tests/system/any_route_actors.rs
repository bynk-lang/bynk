//! The actors of an `on ANY(…)` pass-through route, whose method is known only when a request arrives.
//! This compiles the `3752_any_route_actors` Workers fixture and drives the emitted Worker's `fetch`
//! under Node, its upstream a stub of the global `fetch`:
//!
//! * an actor that refuses is answered `401` or `403`, as on any other route, whether it is alone, in a
//!   sum or verified ahead of a rate limit, and nothing reaches the upstream;
//! * a `SignedCookie` actor's cross-site check skips `GET`, `HEAD` and `OPTIONS` and still runs on every
//!   other method: a cross-site `POST`, `PUT`, `PATCH` or `DELETE` carrying a good cookie is `403`;
//! * a route that issues another actor's session is checked for login CSRF on every method.
//!
//! Like the other tsc-driven tests it skips loudly without a toolchain; `BYNK_REQUIRE_TSC=1` turns the
//! skip into a failure.

use super::bearer_claims_seam::drive;

const DRIVER_TS: &str = r#"
import worker from "./workers/demo/index.js";
import { signSessionCookie } from "./__bynk_runtime/session.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) throw new Error(`assertion failed: ${msg}`);
}

// 32 bytes, base64url: the signing keys the two cookie actors read.
const KEY = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const env = {
  AUTH_SECRET: "any-route-secret",
  SESSION_KEY: KEY,
  ADMIN_KEY: KEY,
  RATELIMIT_PROXY_LIMIT: { limit: async () => ({ success: true }) },
} as unknown as Parameters<typeof worker.fetch>[1];

const forwarded: string[] = [];
globalThis.fetch = (async (_url: unknown, init?: RequestInit) => {
  forwarded.push(init?.method ?? "GET");
  return new Response("from the upstream");
}) as typeof fetch;

const cookie = "__Host-session=" + (await signSessionCookie({ secret: KEY }, "Member", "ada", 3600));

const CROSS = { "sec-fetch-site": "cross-site", origin: "https://evil.example" };
const SAME = { "sec-fetch-site": "same-origin" };
const SAFE = ["GET", "HEAD", "OPTIONS"];
const UNSAFE = ["POST", "PUT", "PATCH", "DELETE"];

async function expectStatus(route: string, method: string, headers: Record<string, string>, want: number, why: string): Promise<Response> {
  const before = forwarded.length;
  const res = await worker.fetch(new Request(`https://proxy.example/${route}/x`, { method, headers }), env);
  assert(res.status === want, `${method} /${route}: ${why} (got ${res.status}, want ${want})`);
  const reached = forwarded.length - before;
  assert(reached === (want === 200 ? 1 : 0), `${method} /${route}: ${why}: ${reached} requests reached the upstream`);
  return res;
}

for (const method of [...SAFE, ...UNSAFE]) {
  // A refused credential is the actor's own answer, on every method.
  const refused = await expectStatus("token", method, SAME, 401, "no token");
  assert(refused.headers.get("www-authenticate") !== null, `${method} /token: a 401 carries its challenge`);
  await expectStatus("token", method, { ...SAME, authorization: "Bearer not.a.token" }, 401, "a bad token");
  for (const route of ["member", "limited", "either"]) {
    await expectStatus(route, method, SAME, 401, "no credential");
    await expectStatus(route, method, { ...SAME, cookie: "__Host-session=forged" }, 401, "a forged cookie");
    await expectStatus(route, method, { ...SAME, cookie }, 200, "a good cookie from the same origin");
  }
}

for (const route of ["member", "limited", "either"]) {
  for (const headers of [CROSS, { "sec-fetch-site": "none" }, {}] as Record<string, string>[]) {
    const from = JSON.stringify(headers);
    for (const method of SAFE) {
      await expectStatus(route, method, { ...headers, cookie }, 200, `a safe method is not checked, ${from}`);
      await expectStatus(route, method, { ...headers, cookie: "__Host-session=forged" }, 401, `a safe method still needs the cookie, ${from}`);
    }
    for (const method of UNSAFE) {
      await expectStatus(route, method, { ...headers, cookie }, 403, `any other method is checked, ${from}`);
    }
  }
}

// A route that re-issues its caller's own session follows the actor's rule.
for (const method of SAFE) await expectStatus("slide", method, { ...CROSS, cookie }, 204, "a sliding session");
for (const method of UNSAFE) await expectStatus("slide", method, { ...CROSS, cookie }, 403, "a cross-site sliding session");
// One that issues another actor's session is checked on every method, and sets no cookie when refused.
for (const method of [...SAFE, ...UNSAFE]) {
  const res = await expectStatus("elevate", method, { ...CROSS, cookie }, 403, "a cross-site sign-in");
  assert(res.headers.get("set-cookie") === null, `${method} /elevate: a refused sign-in sets no cookie`);
  await expectStatus("elevate", method, { ...SAME, cookie }, 204, "a same-origin sign-in");
}

console.log("ALL OK");
"#;

#[test]
fn an_any_routes_actor_refuses_as_on_any_other_route_and_checks_only_unsafe_methods() {
    drive("3752_any_route_actors", DRIVER_TS);
}
