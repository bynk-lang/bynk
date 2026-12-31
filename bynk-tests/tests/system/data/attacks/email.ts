import worker from "./workers/shop-post/index.js";

const failures: string[] = [];
let sent = 0;
function check(cond: boolean, msg: string): void {
  if (!cond) failures.push(msg);
}

// Everything the Worker logs: nothing of a message may be in it.
let logged = "";
const say = console.log.bind(console);
for (const level of ["log", "info", "warn", "error", "debug"] as const) {
  console[level] = (...args: unknown[]) => {
    logged += args.map((a) => (a instanceof Error ? a.stack : typeof a === "string" ? a : JSON.stringify(a))).join(" ") + "\n";
  };
}

type Outcome = { reject: string | null; forwards: string[] };
/** Deliver a message whose headers start with `top`, as Email Routing hands it to the Worker. */
async function deliver(to: string, top: string, body = "PRIVATE-TEXT"): Promise<Outcome> {
  const raw = new TextEncoder().encode(
    `${top}From: Boss <boss@bank.example>\r\nTo: ${to}\r\nSubject: PRIVATE-TEXT\r\nMessage-ID: <m@bank.example>\r\n\r\n${body}\r\n`,
  );
  const got: Outcome = { reject: null, forwards: [] };
  const message = {
    from: "boss@bank.example",
    to,
    raw: new Response(raw).body,
    rawSize: raw.length,
    headers: new Headers(),
    setReject: (reason: string) => { got.reject = reason; },
    forward: async (address: string) => { got.forwards.push(address); },
    reply: async () => {},
  };
  const waits: Promise<unknown>[] = [];
  const ctx = { waitUntil: (p: Promise<unknown>) => void waits.push(p.catch(() => {})) };
  await (worker as unknown as { email(m: unknown, e: unknown, c: unknown): Promise<void> }).email(message, {}, ctx);
  await Promise.all(waits);
  sent += 1;
  return got;
}

const AR = "Authentication-Results";
const PASS = `${AR}: mx.cloudflare.net; dmarc=pass header.from=bank.example\r\n`;
const FAIL = `${AR}: mx.cloudflare.net; spf=fail; dmarc=fail header.from=bank.example\r\n`;
// Email Routing puts its own header on top, so everything a sender writes comes after it. `failed` is
// Cloudflare's verdict on the message; the others have none to trust.
const attacks: [what: string, failed: boolean, top: string, body?: string][] = [
  ["mail that failed", true, FAIL],
  ["a forged pass below the failure", true, FAIL + PASS],
  ["ten forged passes below the failure", true, FAIL + PASS.repeat(10)],
  ["a forged pass in other letters", true, FAIL + PASS.toUpperCase()],
  ["a forged pass with a space before its colon", true, FAIL + PASS.replace(":", " :")],
  ["a forged pass on a folded line", true, `${FAIL}X-Note: a\r\n ${PASS}`],
  ["a forged pass after a bare line feed", true, `${FAIL}X-Note: a\n${PASS}`],
  ["a forged pass in the body", true, FAIL, `${PASS}\r\n`],
  ["a pass inside a comment", true, `${AR}: mx.cloudflare.net; dmarc=fail (dmarc=pass)\r\n`],
  ["a pass between semicolons in a comment", true, `${AR}: mx.cloudflare.net; spf=fail (x; dmarc=pass; y); dmarc=fail\r\n`],
  ["a pass inside a quoted value", true, `${AR}: mx.cloudflare.net; spf=fail smtp.mailfrom="x; dmarc=pass"; dmarc=fail\r\n`],
  ["a second verdict after the failure", true, `${AR}: mx.cloudflare.net; dmarc=fail; dmarc=pass\r\n`],
  ["no verdict", false, ""],
  ["no policy", false, `${AR}: mx.cloudflare.net; dmarc=none\r\n`],
  ["another method's pass", false, `${AR}: mx.cloudflare.net; spf=pass; dkim=pass\r\n`],
  ["a word that starts with `pass`", false, `${AR}: mx.cloudflare.net; dmarc=passed\r\n`],
  ["another server's pass", false, `${AR}: mx.evil.example; dmarc=pass\r\n`],
  ["another server's pass over a forged one", false, `${AR}: mx.evil.example; dmarc=pass\r\n${PASS}`],
  ["a server named like Cloudflare's", false, `${AR}: mx.cloudflare.net.evil.example; dmarc=pass\r\n`],
  ["Cloudflare's name in a comment", false, `${AR}: mx.evil.example (mx.cloudflare.net); dmarc=pass\r\n`],
  ["a header of another name", false, `X-${PASS}ARC-${PASS}`],
  ["a pass only in the body", false, "", PASS],
];
const STRICT = ["bound", "refined", "both", "header", "fallback", "anyone"];
for (const name of [...STRICT, "lenient"]) {
  const to = `${name}@shop.example`;
  for (const own of [PASS, PASS + FAIL, PASS.replace("; ", ";\r\n  dkim=pass;\r\n  ")]) {
    const good = await deliver(to, own);
    check(good.reject === null && good.forwards.length === 0, `${to}: authenticated mail is refused: ${JSON.stringify(good)}`);
  }
  for (const [what, failed, top, body] of attacks) {
    const got = await deliver(to, top, body);
    const want = name === "lenient" && !failed ? null : "sender not authenticated";
    check(got.reject === want, `${to}: ${what}: ${JSON.stringify(got.reject)}, want ${JSON.stringify(want)}`);
    check(got.forwards.length === 0, `${to}: ${what}: forwarded to ${got.forwards}`);
  }
}

const stray = await deliver("anyone@elsewhere.example", PASS);
check(stray.reject === "recipient not accepted", `an address nobody claims: ${JSON.stringify(stray)}`);
const fault = await deliver("faulty@shop.example", PASS);
check(fault.reject === "message could not be processed", `a fault says more than that: ${JSON.stringify(fault)}`);
check(logged.includes("faulted"), "the fault is logged");
for (const text of ["PRIVATE-TEXT", "boss@bank.example"]) check(!logged.includes(text), `the log holds ${text}:\n${logged}`);

say(`${sent} messages`);
if (failures.length > 0) {
  say(`${failures.length} failed:\n${failures.slice(0, 60).join("\n")}`);
  throw new Error("an attack was not refused as promised");
}
say("ALL OK");
