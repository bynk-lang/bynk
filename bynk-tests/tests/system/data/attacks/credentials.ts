import api from "./workers/shop-api/index.js";
import tokens from "./workers/shop-tokens/index.js";
import staff from "./workers/shop-staff/index.js";
import workloads from "./workers/shop-workloads/index.js";
import * as handlers from "./workers/shop-api/handlers.js";
import { makeTestState } from "./__bynk_runtime/storage.js";
import { serialiseAgentClass } from "./__bynk_runtime/agent.js";
import { signSessionCookie } from "./__bynk_runtime/session.js";
import { formatApiKey, parseApiKey } from "./__bynk_runtime/apikey.js";

const failures: string[] = [];
let sent = 0;
function check(cond: boolean, msg: string): void {
  if (!cond) failures.push(msg);
}
function must<T>(value: T | null | undefined, msg: string): T {
  if (value === null || value === undefined) throw new Error(msg);
  return value;
}

// --- Signing -------------------------------------------------------------------------------------
const enc = new TextEncoder();
const now = Math.floor(Date.now() / 1000);
type Json = Record<string, unknown>;
function b64(bytes: Uint8Array): string {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
const part = (value: unknown): string => b64(enc.encode(JSON.stringify(value)));
async function hmac(secret: string, text: string, hash = "SHA-256"): Promise<Uint8Array> {
  const key = await crypto.subtle.importKey("raw", enc.encode(secret), { name: "HMAC", hash }, false, ["sign"]);
  return new Uint8Array(await crypto.subtle.sign("HMAC", key, enc.encode(text)));
}
async function hs(secret: string, claims: Json, header: Json = { alg: "HS256", typ: "JWT" }, hash = "SHA-256"): Promise<string> {
  const text = `${part(header)}.${part(claims)}`;
  return `${text}.${b64(await hmac(secret, text, hash))}`;
}
const hex = (bytes: Uint8Array): string => [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
/** The same token with another payload under the old signature. */
function repaid(token: string, claims: Json): string {
  const [h, , s] = token.split(".");
  return `${h}.${part(claims)}.${s}`;
}
/** The same token with the first character of its signature changed (the last may hold only padding bits). */
function flipped(token: string): string {
  const at = token.lastIndexOf(".") + 1;
  return token.slice(0, at) + (token[at] === "A" ? "B" : "A") + token.slice(at + 1);
}

// --- The provider of the `Oidc` tokens, and the upstream of the `ANY` routes -----------------------
const EC = { name: "ECDSA", namedCurve: "P-256" };
const provider = await crypto.subtle.generateKey(EC, true, ["sign", "verify"]);
const stranger = await crypto.subtle.generateKey(EC, true, ["sign", "verify"]);
const jwk = { ...(await crypto.subtle.exportKey("jwk", provider.publicKey)), kid: "k1", alg: "ES256", use: "sig" };
async function es(claims: Json, key = provider.privateKey, header: Json = { alg: "ES256", typ: "JWT", kid: "k1" }): Promise<string> {
  const text = `${part(header)}.${part(claims)}`;
  const sig = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, enc.encode(text));
  return `${text}.${b64(new Uint8Array(sig))}`;
}
let upstream = 0;
globalThis.fetch = (async (input: unknown) => {
  if (String(input) === "https://id.example/jwks") return Response.json({ keys: [jwk] });
  upstream += 1;
  return new Response("reached");
}) as typeof fetch;

// --- The Workers' environment ----------------------------------------------------------------------
type Stub = { fetch(input: string, init?: RequestInit): Promise<Response> };
/** An in-process Durable Object namespace over the emitted agent class. */
function namespace(cls: unknown): unknown {
  const live = new Map<string, { fetch(r: Request): Promise<Response> }>();
  return {
    idFromName: (name: string) => name,
    get(id: string): Stub {
      let agent = live.get(id);
      if (agent === undefined) {
        const Agent = serialiseAgentClass(cls as never, {}) as unknown as new (s: unknown, e: unknown) => { fetch(r: Request): Promise<Response> };
        agent = new Agent(makeTestState(id), env);
        live.set(id, agent);
      }
      const target = agent;
      return { fetch: (input, init) => target.fetch(new Request(input, init)) };
    },
  };
}
let hosted = 0;
const KEY = b64(new Uint8Array(32).fill(1));
const LIVE_KEY = b64(new Uint8Array(32).fill(2));
const OTHER_KEY = b64(new Uint8Array(32).fill(3));
const env: Json = {
  TOKEN_SECRET: "token-secret",
  SPARE_SECRET: "spare-secret",
  HOOK_SECRET: "hook-secret",
  MEMBER_KEY: KEY,
  LIVE_KEY,
  PEPPER: b64(new Uint8Array(32).fill(4)),
  PARTNER_PEPPER: b64(new Uint8Array(32).fill(5)),
  RATELIMIT_PER_CALLER: { limit: async () => ({ success: true }) },
  ROOMS: {
    idFromName: (name: string) => name,
    get: () => ({ fetch: async () => { hosted += 1; return new Response("reached"); } }),
  },
};
const agents = handlers as unknown as Record<string, unknown>;
for (const [binding, name] of [
  ["CLIENT_KEYS", "ClientKeys"], ["CLIENT_KEY_OWNER", "ClientKeyOwner"],
  ["PARTNER_KEYS", "PartnerKeys"], ["PARTNER_KEY_OWNER", "PartnerKeyOwner"],
  ["LIVE_SESSIONS", "LiveSessions"],
]) env[binding] = namespace(must(agents[name], `no agent ${name}`));

// --- Sending ---------------------------------------------------------------------------------------
type Headers_ = Record<string, string>;
type Sent = { headers: Headers_; body?: string };
type Attack = [what: string, sent: Sent];
type Handler = { fetch(r: Request, e: never, c?: never): Promise<Response> };

const SAME: Headers_ = { "sec-fetch-site": "same-origin" };
async function send(method: string, path: string, { headers, body }: Sent, e = env): Promise<{ status: number; reached: boolean; res: Response }> {
  const before = upstream;
  const init: RequestInit = { method, headers: { ...SAME, ...headers } };
  if (method === "POST" && body !== undefined) init.body = body;
  const res = await (api as unknown as Handler).fetch(new Request(`https://shop.example${path}`, init), e as never);
  const text = await res.clone().text();
  sent += 1;
  return { status: res.status, reached: text.includes("reached") || upstream !== before, res };
}
/** Expect `status`, and the handler (or the upstream) reached exactly when it is `200`. */
async function expect(want: number, method: string, path: string, [what, req]: Attack, e = env): Promise<void> {
  const got = await send(method, path, req, e);
  const at = `${method} ${path}: ${what}`;
  check(got.status === want, `${at}: ${got.status}, want ${want}`);
  check(got.reached === (want === 200), `${at}: the handler ${got.reached ? "ran" : "did not run"}`);
  if (want !== 401) return;
  check(got.res.headers.get("www-authenticate") !== null, `${at}: a 401 names no challenge`);
}

// --- Every route shape, for each scheme --------------------------------------------------------------
const SHAPES = ["lone", "bound", "first", "second", "limited", "header", "headersum", "any/x", "anysum/x"];
const authz = (token: string): Sent => ({ headers: { authorization: `Bearer ${token}` } });

type Case = { scheme: string; good: Sent; attacks: Attack[]; shapes?: string[]; methods?: string[] };
async function attackEveryShape({ scheme, good, attacks, shapes = SHAPES, methods = ["GET", "POST"] }: Case): Promise<void> {
  for (const shape of shapes) {
    for (const method of methods) {
      const path = `/${scheme}/${shape}`;
      await expect(200, method, path, ["the genuine credential", good]);
      for (const attack of attacks) await expect(401, method, path, attack);
    }
  }
}

// `Bearer`, and `Oidc` below: what a JWT verifier must refuse, whoever signed it.
const claims = { sub: "ada", iss: "web", aud: "api", exp: now + 600 };
const badClaims: [string, Json][] = [
  ["an expired token", { ...claims, exp: now - 3600 }],
  ["a token with no expiry", { ...claims, exp: undefined }],
  ["an expiry that is text", { ...claims, exp: String(now + 600) }],
  ["a token that is not valid yet", { ...claims, nbf: now + 600 }],
  ["another issuer", { ...claims, iss: "https://evil.example" }],
  ["no issuer", { ...claims, iss: undefined }],
  ["another audience", { ...claims, aud: "other" }],
  ["no audience", { ...claims, aud: undefined }],
  ["audiences without this one", { ...claims, aud: ["other", "api2"] }],
  ["an empty subject", { ...claims, sub: "" }],
  ["no subject", { ...claims, sub: undefined }],
  ["a subject that is a number", { ...claims, sub: 7 }],
];
const good = await hs("token-secret", claims);
const tokenAttacks: [string, string][] = [
  ["a token under another secret", await hs("another-secret", claims)],
  ["a token of another actor", await hs("spare-secret", claims)],
  ["`alg: none` with no signature", `${part({ alg: "none", typ: "JWT" })}.${part(claims)}.`],
  ["`alg: none` with a good signature", await hs("token-secret", claims, { alg: "none", typ: "JWT" })],
  ["no `alg`", await hs("token-secret", claims, { typ: "JWT" })],
  ["`HS512` under the right secret", await hs("token-secret", claims, { alg: "HS512", typ: "JWT" }, "SHA-512")],
  ["`RS256` over an HMAC", await hs("token-secret", claims, { alg: "RS256", typ: "JWT" })],
  ["an altered payload", repaid(good, { ...claims, sub: "root" })],
  ["an altered signature", flipped(good)],
  ["no signature", good.slice(0, good.lastIndexOf(".") + 1)],
  ["text that is no token", "not.a.token"],
];
for (const [what, bad] of badClaims) tokenAttacks.push([what, await hs("token-secret", bad)]);
const unread: Attack[] = [
  ["no credential", { headers: {} }],
  ["an empty `Authorization`", { headers: { authorization: "" } }],
  ["`Bearer` with no token", { headers: { authorization: "Bearer " } }],
  ["the token under `Basic`", { headers: { authorization: `Basic ${good}` } }],
  ["the token twice", { headers: { authorization: `Bearer ${good}, Bearer ${good}` } }],
];
const token = { scheme: "token", good: authz(good), attacks: [...unread, ...tokenAttacks.map(([what, t]): Attack => [what, authz(t)])] };
await attackEveryShape(token);

const oidc = { ...claims, iss: "https://id.example" };
const goodOidc = await es(oidc);
const workloadAttacks: [string, string][] = [
  ["a token under a key the provider does not publish", await es(oidc, stranger.privateKey)],
  ["a key id the provider does not publish", await es(oidc, stranger.privateKey, { alg: "ES256", typ: "JWT", kid: "k2" })],
  ["`alg: none` with no signature", `${part({ alg: "none", typ: "JWT", kid: "k1" })}.${part(oidc)}.`],
  ["`HS256` keyed with the published key", await hs(JSON.stringify(jwk), oidc, { alg: "HS256", typ: "JWT", kid: "k1" })],
  ["`RS256` over an ECDSA signature", await es(oidc, provider.privateKey, { alg: "RS256", typ: "JWT", kid: "k1" })],
  ["a `Bearer` actor's token", good],
  ["an altered payload", repaid(goodOidc, { ...oidc, sub: "root" })],
  ["an altered signature", flipped(goodOidc)],
  ["text that is no token", "not.a.token"],
];
for (const [what, bad] of badClaims) {
  workloadAttacks.push([what, await es(bad.iss === "web" ? { ...bad, iss: oidc.iss } : bad)]);
}
const workload = {
  scheme: "workload",
  good: authz(goodOidc),
  attacks: [...unread.map(([what, s]): Attack => [what, { headers: Object.fromEntries(Object.entries(s.headers).map(([k, v]) => [k, v.replaceAll(good, goodOidc)])) }]), ...workloadAttacks.map(([what, t]): Attack => [what, authz(t)])],
};
await attackEveryShape(workload);

// A refinement keeps every refusal of its base, and answers a genuine caller it does not admit `403`.
for (const [c, sign, base] of [[token, (x: Json) => hs("token-secret", x), claims], [workload, (x: Json) => es(x), oidc]] as [Case, (x: Json) => Promise<string>, Json][]) {
  const staffed = authz(await sign({ ...base, role: "staff" }));
  await attackEveryShape({ ...c, shapes: ["refined"], good: staffed });
  for (const method of ["GET", "POST"]) {
    const path = `/${c.scheme}/refined`;
    await expect(403, method, path, ["a genuine caller without the claim", c.good]);
    for (const role of ["Staff", "staff ", ["staff"], true, null]) {
      await expect(403, method, path, [`role ${JSON.stringify(role)}`, authz(await sign({ ...base, role }))]);
    }
    await expect(401, method, path, ["the claim in an expired token", authz(await sign({ ...base, role: "staff", exp: now - 3600 }))]);
  }
}

// `SignedCookie`, stateless and with `sessions = true`.
const cookie = (name: string, ...values: string[]): Sent => ({ headers: { cookie: values.map((v) => `${name}=${v}`).join("; ") } });
const seeded = async (): Promise<string> => {
  const { res } = await send("POST", "/seed/session", { headers: {} });
  return must(/^__Host-live=([^;]+)/.exec(res.headers.get("set-cookie") ?? "")?.[1], "the seed route issues a session");
};
const session = await seeded();
const ended = await seeded();
check((await send("POST", "/seed/leave", cookie("__Host-live", ended))).status === 200, "a session can be ended");
const hour = 3600;
/** The id of the genuine session, so that a cookie signed with it is refused for its own fault alone. */
const sid = (JSON.parse(atob(must(session.split(".")[1], "a payload").replace(/-/g, "+").replace(/_/g, "/"))) as { sid: string }).sid;
for (const path of ["/seed/session", "/seed/leave"]) {
  const got = await send("POST", path, { headers: { ...cookie("__Host-live", session).headers, "sec-fetch-site": "cross-site", origin: "https://evil.example" } });
  check(got.status === 403 && got.res.headers.get("set-cookie") === null, `POST ${path} from another site: ${got.status}`);
}
for (const [scheme, name, actor, key, genuine, id, extra] of [
  ["member", "__Host-session", "Member", KEY, await signSessionCookie({ secret: KEY }, "Member", "ada", hour), undefined, []],
  ["live", "__Host-live", "Live", LIVE_KEY, session, sid, [
    ["a session that was ended", ended],
    ["a well-signed cookie with no session", await signSessionCookie({ secret: LIVE_KEY }, "Live", "ada", hour)],
    ["a session the agent never made", await signSessionCookie({ secret: LIVE_KEY }, "Live", "ada", hour, Date.now(), "0".repeat(32))],
  ]],
] as [string, string, string, string, string, string | undefined, [string, string][]][]) {
  const [h, p] = genuine.split(".");
  const bad: [string, string][] = [
    ["a cookie under another key", await signSessionCookie({ secret: OTHER_KEY }, actor, "ada", hour, Date.now(), id)],
    ["a cookie of another actor", await signSessionCookie({ secret: key }, "Admin", "ada", hour, Date.now(), id)],
    ["an expired cookie", await signSessionCookie({ secret: key }, actor, "ada", hour, Date.now() - 2 * hour * 1000, id)],
    ["a cookie issued for longer than the actor allows", await signSessionCookie({ secret: key }, actor, "ada", 10 * hour, Date.now(), id)],
    ["a cookie issued in the future", await signSessionCookie({ secret: key }, actor, "ada", hour, Date.now() + hour * 1000, id)],
    ["an altered payload", repaid(genuine, { sub: "root", aud: actor, iat: now, exp: now + hour, sid: id })],
    ["an altered signature", flipped(genuine)],
    ["no signature", `${h}.${p}.`],
    ["`alg: none`", `${part({ alg: "none", typ: "bynk+session" })}.${p}.`],
    ["a `Bearer` token as a cookie", good],
    ["an empty cookie", ""],
    ["text that is no cookie", "forged"],
    ...extra,
  ];
  const attacks: Attack[] = bad.map(([what, v]) => [what, cookie(name, v)]);
  attacks.push(
    ["no credential", { headers: {} }],
    ["the cookie twice", cookie(name, genuine, genuine)],
    ["the cookie after a planted one", cookie(name, "planted", genuine)],
    ["the cookie under another name", cookie(name.replace("__Host-", ""), genuine)],
    ["the cookie as a `Bearer` token", authz(genuine)],
  );
  await attackEveryShape({ scheme, good: cookie(name, genuine), attacks });
  // The cookie is genuine and the browser sent it by itself: only where the request came from can tell.
  const from: [string, Headers_][] = [
    ["another site", { "sec-fetch-site": "cross-site", origin: "https://evil.example" }],
    ["another site, with no `Origin`", { "sec-fetch-site": "cross-site" }],
    ["a sibling subdomain", { "sec-fetch-site": "same-site", origin: "https://blog.shop.example" }],
    ["a navigation", { "sec-fetch-site": "none" }],
    ["an opaque origin", { "sec-fetch-site": "cross-site", origin: "null" }],
    ["an unknown site", { "sec-fetch-site": "elsewhere", origin: "https://evil.example" }],
  ];
  for (const shape of SHAPES) {
    const path = `/${scheme}/${shape}`;
    for (const [what, headers] of from) {
      const own = cookie(name, genuine).headers;
      await expect(403, "POST", path, [`the genuine cookie, sent by ${what}`, { headers: { ...own, ...headers } }]);
      await expect(200, "GET", path, [`a safe request from ${what}`, { headers: { ...own, ...headers } }]);
    }
  }
}

// A subject the identity type refuses is a `401` wherever the route takes the identity. A route that names
// no binder (`by Token`) verifies the credential and reads nothing, so it has no identity to refuse.
const long = "a".repeat(21);
for (const [scheme, bad] of [
  ["token", authz(await hs("token-secret", { ...claims, sub: long }))],
  ["workload", authz(await es({ ...oidc, sub: long }))],
  ["member", cookie("__Host-session", await signSessionCookie({ secret: KEY }, "Member", long, hour))],
] as [string, Sent][]) {
  for (const shape of ["bound", "first", "second", "headersum", "anysum/x"]) {
    await expect(401, "GET", `/${scheme}/${shape}`, ["a subject its identity type refuses", bad]);
  }
}

// `ApiKey`.
const minted = (await (await send("POST", "/seed/key", { headers: {} })).res.json()) as { key: string };
const real = must(parseApiKey(minted.key, "acme"), "the minted key parses");
const secret = new Uint8Array(32).fill(9);
await attackEveryShape({
  scheme: "client",
  good: authz(minted.key),
  attacks: [
    ["no credential", { headers: {} }],
    ["a forged secret", authz(formatApiKey("acme", real.handle, real.keyNo, secret))],
    ["an unknown key number", authz(formatApiKey("acme", real.handle, "00000000000000aa", secret))],
    ["an unknown owner", authz(formatApiKey("acme", "000000000000000000000000000000bb", real.keyNo, secret))],
    ["a key of another actor", authz(formatApiKey("other", real.handle, real.keyNo, secret))],
    ["the genuine key under another prefix", authz(minted.key.replace(/^acme_/, "other_"))],
    ["a changed character", authz(minted.key.slice(0, -1) + (minted.key.endsWith("0") ? "1" : "0"))],
    ["a shortened key", authz(minted.key.slice(0, -1))],
    ["an oversized key", authz(minted.key + "x".repeat(60))],
    ["the key twice", { headers: { authorization: `Bearer ${minted.key}, Bearer ${minted.key}` } }],
    ["the key under `Basic`", { headers: { authorization: `Basic ${minted.key}` } }],
    ["a `Bearer` token", authz(good)],
  ],
});

// In a sum with another `ApiKey` actor, a key of the one is no key of the other.
for (const scheme of ["token", "workload"]) {
  for (const shape of ["first", "second", "headersum", "anysum/x"]) {
    for (const method of ["GET", "POST"]) {
      await expect(401, method, `/${scheme}/${shape}`, ["a key of another actor in `Partner`'s header", { headers: { "x-partner": minted.key } }]);
      await expect(401, method, `/${scheme}/${shape}`, ["the same under `Partner`'s prefix", { headers: { "x-partner": minted.key.replace(/^acme_/, "other_") } }]);
    }
  }
}

// `Signature`. The signed text is `<timestamp>.<body>`, so a captured delivery can move its old
// timestamp into the body: only the missing header tells.
const old = now - 86400;
const sig = async (at: number | string, body: string, key = "hook-secret"): Promise<string> => hex(await hmac(key, `${at}.${body}`));
const hook = (body: string, signature: string | null, at: number | string | null, type = "application/json"): Sent => ({
  body,
  headers: { "content-type": type, ...(signature === null ? {} : { "x-sig": signature }), ...(at === null ? {} : { "x-ts": String(at) }) },
});
for (const [shapes, type] of [[["lone", "bound", "first", "second", "header", "headersum"], "application/json"], [["raw", "rawsum"], "application/octet-stream"]] as [string[], string][]) {
  const d = (body: string, s: string | null, at: number | string | null): Sent => hook(body, s, at, type);
  const fresh = await sig(now, "42");
  await attackEveryShape({
    scheme: "hook",
    shapes,
    methods: ["POST"],
    good: d("42", fresh, now),
    attacks: [
      ["no credential", d("42", null, null)],
      ["no signature", d("42", null, now)],
      ["an empty signature", d("42", "", now)],
      ["another secret", d("42", await sig(now, "42", "another-secret"), now)],
      ["another body", d("43", fresh, now)],
      ["a shortened signature", d("42", fresh.slice(0, -2), now)],
      ["a signature over the body alone", d("42", hex(await hmac("hook-secret", "42")), now)],
      ["a signature over the body alone, with no timestamp", d("42", hex(await hmac("hook-secret", "42")), null)],
      ["an old delivery", d("42", await sig(old, "42"), old)],
      ["an old delivery with a new timestamp", d("42", await sig(old, "42"), now)],
      ["an old delivery with no timestamp", d("42", await sig(old, "42"), null)],
      ["an old delivery with its timestamp moved into the body", d(`${old}.42`, await sig(old, "42"), null)],
      ["an old delivery with its timestamp in the body and an empty header", d(`${old}.42`, await sig(old, "42"), "")],
      ["a delivery from the future", d("42", await sig(now + 86400, "42"), now + 86400)],
      ["a timestamp that is no number", d("42", await sig("soon", "42"), "soon")],
      ["an infinite timestamp", d("42", await sig("Infinity", "42"), "Infinity")],
      ["`NaN`", d("42", await sig("NaN", "42"), "NaN")],
    ],
  });
}

// A secret the operator never set refuses everybody: it never verifies against `undefined`.
for (const [scheme, name, signed] of [
  ["token", "TOKEN_SECRET", async (s: string) => authz(await hs(s, claims))],
  ["hook", "HOOK_SECRET", async (s: string) => hook("42", await sig(now, "42", s), now)],
] as [string, string, (s: string) => Promise<Sent>][]) {
  const { [name]: _, ...unset } = env;
  for (const s of ["undefined", "null", " "]) {
    const attack: Attack = [`${name} unset, signed with ${JSON.stringify(s)}`, await signed(s)];
    for (const shape of scheme === "hook" ? ["lone", "bound", "first", "second", "header", "headersum"] : [...SHAPES, "refined"]) {
      for (const method of scheme === "hook" ? ["POST"] : ["GET", "POST"]) await expect(401, method, `/${scheme}/${shape}`, attack, unset);
    }
    if (scheme !== "hook") continue;
    const { headers, body } = attack[1];
    const raw: Attack = [attack[0], { headers: { ...headers, "content-type": "application/octet-stream" }, body }];
    for (const shape of ["raw", "rawsum"]) await expect(401, "POST", `/hook/${shape}`, raw, unset);
  }
}

// --- WebSocket upgrades, with the same tokens ----------------------------------------------------------
async function upgrade(worker: unknown, offer: string | null, e = env): Promise<{ status: number; reached: boolean }> {
  const before = hosted;
  const headers: Headers_ = { upgrade: "websocket", connection: "Upgrade" };
  if (offer !== null) headers["sec-websocket-protocol"] = offer;
  const res = await (worker as Handler).fetch(new Request("https://shop.example/?room=lobby", { headers }), e as never);
  sent += 1;
  return { status: res.status, reached: hosted !== before };
}
const staffToken = await hs("token-secret", { ...claims, role: "staff" });
for (const [name, worker, marker, genuine, bad] of [
  ["tokens", tokens, "bynk.bearer", good, tokenAttacks],
  ["staff", staff, "bynk.bearer", staffToken, tokenAttacks],
  ["workloads", workloads, "bynk.oidc", goodOidc, workloadAttacks],
] as [string, unknown, string, string, [string, string][]][]) {
  const ok = await upgrade(worker, `${marker}, ${genuine}`);
  check(ok.status === 200 && ok.reached, `upgrade ${name}: the genuine token is refused (${ok.status})`);
  for (const [what, t] of [["no token", ""], ...bad]) {
    const got = await upgrade(worker, t === "" ? marker : `${marker}, ${t}`);
    check(got.status === 401 && !got.reached, `upgrade ${name}: ${what}: ${got.status}${got.reached ? ", and it reached the agent" : ""}`);
  }
  const none = await upgrade(worker, null);
  check(none.status === 401 && !none.reached, `upgrade ${name}: no offer: ${none.status}`);
}
const { TOKEN_SECRET: _, ...unset } = env;
for (const [name, worker] of [["tokens", tokens], ["staff", staff]] as const) {
  const got = await upgrade(worker, `bynk.bearer, ${await hs("undefined", { ...claims, role: "staff" })}`, unset);
  check(got.status === 401 && !got.reached, `upgrade ${name}: TOKEN_SECRET unset: ${got.status}`);
}
const unstaffed = await upgrade(staff, `bynk.bearer, ${good}`);
check(unstaffed.status === 403 && !unstaffed.reached, `upgrade staff: a genuine caller without the claim: ${unstaffed.status}`);

console.log(`${sent} requests`);
if (failures.length > 0) {
  console.log(`${failures.length} failed:\n${failures.slice(0, 200).join("\n")}`);
  throw new Error("an attack was not refused as promised");
}
console.log("ALL OK");
