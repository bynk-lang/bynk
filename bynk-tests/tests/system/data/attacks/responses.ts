import worker from "./workers/shop-web/index.js";
import { signSessionCookie } from "./__bynk_runtime/session.js";

const failures: string[] = [];
let sent = 0;
function check(cond: boolean, msg: string): void {
  if (!cond) failures.push(msg);
}
type Headers_ = Record<string, string>;
const KEY = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const ORIGIN = "https://shop.example";

// Everything the Worker logs, so an attack can be shown to leave nothing of itself there.
let logged = "";
for (const level of ["log", "info", "warn", "error", "debug"] as const) {
  const write = console[level].bind(console);
  console[level] = (...args: unknown[]) => {
    if (args[0] === "DRIVER") return write(...args.slice(1));
    logged += args.map((a) => (a instanceof Error ? `${a.name}: ${a.message}` : typeof a === "string" ? a : JSON.stringify(a))).join(" ") + "\n";
  };
}
async function send(method: string, path: string, headers: Headers_ = {}, body?: string): Promise<{ res: Response; text: string }> {
  const init: RequestInit = { method, headers };
  if (body !== undefined) init.body = body;
  const res = await (worker as { fetch(r: Request, e: never): Promise<Response> }).fetch(new Request(`${ORIGIN}${path}`, init), { SESSION_KEY: KEY } as never);
  sent += 1;
  return { res, text: await res.text() };
}
const get = (path: string, query: Headers_ = {}, headers: Headers_ = {}) => send("GET", `${path}?${new URLSearchParams(query)}`, headers);

// --- Pages: text is text, and only the page's own scripts are allowed, wherever the template is written.
const escaped = (s: string): string => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
for (const [where, script] of [
  ["handler", "handler();"], ["let", "let_();"], ["function", "function_();"], ["chain", "function_();"], ["file", "file();"], ["library", "library();"],
]) {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(script)));
  const hash = `'sha256-${btoa(String.fromCharCode(...digest))}'`;
  for (const attack of [
    `"><script>alert(1)</script>`,
    `" onmouseover="alert(1)`,
    `' onmouseover='alert(1)`,
    `</p><img src=x onerror=alert(1)>`,
    `<!--`,
    `]]><svg/onload=alert(1)>`,
    `&lt;script&gt;`,
    `\u0000<b>`,
  ]) {
    const { res, text } = await get(`/page/${where}`, { text: attack });
    const at = `/page/${where} ${JSON.stringify(attack)}`;
    check(res.status === 200, `${at}: ${res.status}`);
    const parts = /^<p title="([^"]*)">([^<]*)<\/p><script>([^<]*)<\/script>$/.exec(text);
    check(parts !== null, `${at}: the text left its element: ${text}`);
    check(parts?.[3] === script, `${at}: the page's script is not its own: ${text}`);
    check(parts !== null && !/[<>]/.test(parts[1] + parts[2]), `${at}: markup in the text: ${text}`);
    if (!attack.includes("\u0000")) check(parts?.[2].replace(/&quot;/g, '"').replace(/&#39;/g, "'") === escaped(attack), `${at}: the text changed: ${text}`);
    const policy = res.headers.get("content-security-policy") ?? "";
    check(policy.includes(hash), `${at}: the policy does not list the page's script: ${policy}`);
    check(!/unsafe-|\*|https?:|data:/.test(policy), `${at}: the policy admits more than the page's scripts: ${policy}`);
    check(/frame-ancestors 'none'/.test(policy) && /object-src 'none'/.test(policy) && /base-uri 'none'/.test(policy), `${at}: ${policy}`);
    check(res.headers.get("x-content-type-options") === "nosniff" && res.headers.get("referrer-policy") !== null, `${at}: security headers`);
  }
}
for (const to of ["javascript:alert(1)", "JaVaScRiPt:alert(1)", " javascript:alert(1)", "java\nscript:alert(1)", "data:text/html,<script>", "vbscript:x", "//evil.example", "/\\evil.example", "\\\\evil.example", "\u0001javascript:alert(1)"]) {
  const { text } = await get("/link", { text: to });
  check(text === "<p>no link</p>", `/link ${JSON.stringify(to)}: ${text}`);
}
check((await get("/link", { text: "/orders" })).text === `<a href="/orders">go</a>`, "/link: a path is a link");

// --- Headers: a caller's text can neither add a header nor take one the router owns.
const OWNED = ["Set-Cookie", "cache-control", "Content-Type", "Content-Length", "access-control-allow-origin", "X-Content-Type-Options", "content-security-policy", "strict-transport-security", "WWW-Authenticate", "location"];
for (const where of ["handler", "function", "file"]) {
  const at = `/header/${where}`;
  check((await get(at, { name: "x-note", value: "ok" })).res.headers.get("x-note") === "ok", `${at}: an ordinary header is sent`);
  for (const name of [...OWNED, "x-a\r\nset-cookie", "x a", "", "x-a:"]) {
    const { res } = await get(at, { name, value: "planted" });
    check(res.status === 500, `${at} named ${JSON.stringify(name)}: ${res.status}`);
    check(![...res.headers].some(([, v]) => v.includes("planted")), `${at} named ${JSON.stringify(name)}: the header was sent`);
  }
  for (const value of ["a\r\nset-cookie: planted=1", "a\nx-b: planted", "a\rplanted", "planted\u0000"]) {
    const { res } = await get(at, { name: "x-note", value });
    check(res.status === 500, `${at} ${JSON.stringify(value)}: ${res.status}`);
    check(res.headers.get("set-cookie") === null && res.headers.get("x-b") === null, `${at} ${JSON.stringify(value)}: a second header`);
  }
}
for (const to of ["/a\r\nset-cookie: planted=1", "/a\nplanted"]) {
  const { res } = await get("/redirect", { text: to });
  check(res.status === 500 && res.headers.get("set-cookie") === null && res.headers.get("location") === null, `/redirect ${JSON.stringify(to)}: ${res.status}`);
}

// --- Cookies: one that a browser would refuse, or that would write another attribute, is never sent.
for (const where of ["handler", "file"]) {
  const plain = await get(`/cookie/${where}`, { text: "dark" });
  check(plain.res.headers.get("cache-control") === "private", `/cookie/${where}: a response that sets a cookie is private`);
  check(/^theme=dark;.*Secure; HttpOnly; SameSite=Lax/.test(plain.res.headers.get("set-cookie") ?? ""), `/cookie/${where}: ${plain.res.headers.get("set-cookie")}`);
  for (const text of ["dark; Domain=evil.example", "dark\r\nset-cookie: planted=1", "a,b", 'a"b', "a b", "a\\b"]) {
    const { res } = await get(`/cookie/${where}`, { text });
    check(res.status === 500 && res.headers.get("set-cookie") === null, `/cookie/${where} ${JSON.stringify(text)}: ${res.status} ${res.headers.get("set-cookie")}`);
  }
}
for (const path of ["/cookie/insecure", "/cookie/hosted"]) {
  const { res } = await get(path);
  check(res.status === 500 && res.headers.get("set-cookie") === null, `${path}: ${res.status} ${res.headers.get("set-cookie")}`);
}
const cached = (await get("/cookie/cached")).res.headers.get("cache-control") ?? "";
check(cached.includes("private") && !cached.includes("public"), `/cookie/cached: a public cache would hold one visitor's cookie: ${cached}`);

// --- Bad input: refused, and none of it comes back or is logged.
const SECRET = "hunter2hunter2";
for (const [what, req] of [
  ["query", get("/in/query", { code: SECRET })],
  ["a path", get(`/in/path/${SECRET}`)],
  ["a header", get("/in/header", {}, { "x-code": SECRET })],
  ["a cookie", get("/in/cookie", {}, { cookie: `code=${SECRET}` })],
  ["a body", send("POST", "/in/body", { "content-type": "application/json" }, JSON.stringify({ code: SECRET }))],
  ["a body that is not JSON", send("POST", "/in/body", { "content-type": "application/json" }, `{"code": ${SECRET}`)],
  ["a body of the wrong shape", send("POST", "/in/body", { "content-type": "application/json" }, JSON.stringify({ code: { [SECRET]: SECRET } }))],
  ["a form", send("POST", "/in/form", { "content-type": "application/x-www-form-urlencoded" }, `code=${SECRET}`)],
] as [string, ReturnType<typeof get>][]) {
  const { res, text } = await req;
  check(res.status === 400, `${what}: ${res.status}`);
  check(!(text + JSON.stringify([...res.headers])).includes(SECRET), `${what}: the refusal repeats the value: ${text}`);
}
check(!logged.includes(SECRET), `the log repeats a refused value:\n${logged}`);
const fault = await get("/fault", { text: "hunter7" });
check(fault.res.status === 500 && fault.text === "Internal Server Error", `a fault says more than that: ${fault.text}`);

// --- CORS: only the exact origin is granted, on an answer, a refusal and a preflight alike.
const session = `__Host-session=${await signSessionCookie({ secret: KEY }, "User", "ada", 3600)}`;
const APP = "https://app.example";
const preflight = { "access-control-request-method": "PUT", "access-control-request-headers": "x-note" };
for (const [method, headers] of [["GET", { cookie: session }], ["GET", {}], ["PUT", { cookie: session }], ["OPTIONS", preflight]] as [string, Headers_][]) {
  const granted = (await send(method, "/mine", { ...headers, origin: APP })).res;
  check(granted.headers.get("access-control-allow-origin") === APP, `${method} /mine from the listed origin: ${granted.headers.get("access-control-allow-origin")}`);
  check((granted.headers.get("vary") ?? "").toLowerCase().includes("origin"), `${method} /mine: no \`Vary: Origin\``);
  for (const origin of ["https://evil.example", "null", "http://app.example", "https://app.example:8443", "https://app.example.evil.example", "https://evilapp.example", "https://x.app.example", "https://APP.example", "https://app.example/", "*"]) {
    const { res } = await send(method, "/mine", { ...headers, origin });
    check(res.headers.get("access-control-allow-origin") === null && res.headers.get("access-control-allow-credentials") === null, `${method} /mine from ${origin}: granted`);
  }
}

// --- The session cookie is hidden from the handler, and a call from no known context is refused.
const view = await get("/mine/seen", {}, { cookie: `theme=dark; ${session}` });
check(view.res.status === 200 && view.text === JSON.stringify("theme=dark theme"), `/mine/seen: the handler saw ${view.text}`);
for (const headers of [{}, { "x-bynk-caller": "shop.web" }, { "x-bynk-caller": "shop.admin", "x-bynk-timestamp": String(Math.floor(Date.now() / 1000)), "x-bynk-signature": "00".repeat(32) }] as Headers_[]) {
  const { res, text } = await send("POST", "/_bynk/call/inner", { "content-type": "application/json", "x-bynk-wire": "1", ...headers }, `{"name":"reached"}`);
  check(res.status >= 400 && res.status < 500 && !text.includes("reached"), `/_bynk/call/inner ${JSON.stringify(headers)}: ${res.status} ${text}`);
}

console.log("DRIVER", `${sent} requests`);
if (failures.length > 0) {
  console.log("DRIVER", `${failures.length} failed:\n${failures.slice(0, 40).join("\n")}`);
  throw new Error("an attack was not refused as promised");
}
console.log("DRIVER", "ALL OK");
