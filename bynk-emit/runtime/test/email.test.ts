import { test } from "node:test";
import assert from "node:assert/strict";
import PostalMime from "postal-mime";
import {
  EMAIL_MAX_ATTACHMENTS,
  EMAIL_MAX_NESTING,
  EMAIL_MAX_PARTS,
  EMAIL_MAX_RAW_BYTES,
  buildReply,
  dmarcVerdict,
  dmarcVerdictOf,
  encodeHeaderText,
  handleEmail,
  parseInbound,
  pickRoute,
  readRaw,
  rejectReason,
  replyMime,
  replySubject,
  subaddressTag,
} from "../src/email.ts";
import type { EmailReply, EmailRoute, EmailVerdict, InboundEmail, InboundMessage } from "../src/email.ts";
import { None, Some } from "../src/result.ts";

const enc = new TextEncoder();

function stream(bytes: Uint8Array, chunk = 7): ReadableStream<Uint8Array> {
  let at = 0;
  return new ReadableStream<Uint8Array>({
    pull(controller) {
      if (at >= bytes.length) return controller.close();
      controller.enqueue(bytes.subarray(at, at + chunk));
      at += chunk;
    },
  });
}

const CF = "Authentication-Results: mx.cloudflare.net;\r\n  dkim=pass header.d=example.org;\r\n  dmarc=pass header.from=example.org\r\n";

function mime(opts: { headers?: string; subject?: string; body?: string; messageId?: string | null } = {}): string {
  const id = opts.messageId === null ? "" : `Message-ID: ${opts.messageId ?? "<abc@example.org>"}\r\n`;
  return `${opts.headers ?? CF}From: A <a@example.org>\r\nTo: support@shop.example\r\nSubject: ${opts.subject ?? "hello"}\r\n${id}\r\n${opts.body ?? "body text\r\n"}`;
}

interface Calls {
  rejects: string[];
  forwards: string[];
  replies: { from: string; to: string; raw: string }[];
  logs: string[];
}

function fake(raw: string | Uint8Array, over: Partial<InboundMessage> = {}): { message: InboundMessage; calls: Calls } {
  const bytes = typeof raw === "string" ? enc.encode(raw) : raw;
  const calls: Calls = { rejects: [], forwards: [], replies: [], logs: [] };
  const message: InboundMessage = {
    from: "a@example.org",
    to: "support@shop.example",
    raw: stream(bytes),
    rawSize: bytes.length,
    setReject: (r) => void calls.rejects.push(r),
    forward: async (to) => void calls.forwards.push(to),
    reply: async (m) => void calls.replies.push(m as { from: string; to: string; raw: string }),
    ...over,
  };
  return { message, calls };
}

const factory = (from: string, to: string, raw: string): unknown => ({ from, to, raw });

function route(address: string, verdict: EmailVerdict | (() => Promise<EmailVerdict>), seen?: { mail?: InboundEmail; sender?: unknown }): EmailRoute {
  return {
    address,
    handle: async (mail, sender) => {
      if (seen) {
        seen.mail = mail;
        seen.sender = sender;
      }
      return typeof verdict === "function" ? verdict() : verdict;
    },
  };
}

// ---------------------------------------------------------------- dispatch

test("pickRoute: an exact address wins over the catch-all, whatever the order", () => {
  const catchAll = route("*@shop.example", { tag: "Accept" });
  const exact = route("support@shop.example", { tag: "Accept" });
  assert.equal(pickRoute([catchAll, exact], "support@shop.example"), exact);
  assert.equal(pickRoute([exact, catchAll], "sales@shop.example"), catchAll);
});

test("pickRoute: the local part and the domain match case-insensitively", () => {
  const exact = route("Support@Shop.Example", { tag: "Accept" });
  assert.equal(pickRoute([exact], "SUPPORT@shop.example"), exact);
  const catchAll = route("*@Shop.Example", { tag: "Accept" });
  assert.equal(pickRoute([catchAll], "Anyone@SHOP.example"), catchAll);
});

test("pickRoute: a catch-all claims only its own domain, and nothing is claimed otherwise", () => {
  const catchAll = route("*@shop.example", { tag: "Accept" });
  assert.equal(pickRoute([catchAll], "a@other.example"), undefined);
  assert.equal(pickRoute([catchAll], "a@sub.shop.example"), undefined);
  assert.equal(pickRoute([], "a@shop.example"), undefined);
  // the last `@` decides the domain, so a quoted local part cannot slip past
  assert.equal(pickRoute([catchAll], '"x@shop.example"@other.example'), undefined);
});

test("pickRoute: a plus-addressed recipient reaches its base address's claim (#3884)", () => {
  const support = route("support@shop.example", { tag: "Accept" });
  assert.equal(pickRoute([support], "support+1234@shop.example"), support);
  // case is ignored, in the tag's neighbourhood as everywhere
  assert.equal(pickRoute([support], "SUPPORT+X@shop.example"), support);
});

test("pickRoute: an exact claim on a tagged address wins over the base address (#3884)", () => {
  const base = route("support@shop.example", { tag: "Accept" });
  const vip = route("support+vip@shop.example", { tag: "Accept" });
  assert.equal(pickRoute([base, vip], "support+vip@shop.example"), vip);
  assert.equal(pickRoute([vip, base], "support+vip@shop.example"), vip);
  // another tag still falls to the base address
  assert.equal(pickRoute([base, vip], "support+other@shop.example"), base);
});

test("pickRoute: a tagged recipient with no base claim falls to the catch-all, or is not claimed (#3884)", () => {
  const catchAll = route("*@shop.example", { tag: "Accept" });
  const sales = route("sales@shop.example", { tag: "Accept" });
  assert.equal(pickRoute([catchAll, sales], "support+1@shop.example"), catchAll);
  assert.equal(pickRoute([sales], "support+1@shop.example"), undefined);
  // the base is taken at the first `+`, and only at the recipient's own domain
  assert.equal(pickRoute([route("a@shop.example", { tag: "Accept" })], "a+b+c@other.example"), undefined);
  const a = route("a@shop.example", { tag: "Accept" });
  assert.equal(pickRoute([a], "a+b+c@shop.example"), a);
  // a local part that starts with `+` has no base
  assert.equal(pickRoute([route("@shop.example", { tag: "Accept" })], "+x@shop.example"), undefined);
});

test("subaddressTag: the text after the first `+`, the sender's case kept (#3884)", () => {
  assert.equal(subaddressTag("support+1234@shop.example"), "1234");
  assert.equal(subaddressTag("Support+VIP+x@shop.example"), "VIP+x");
  assert.equal(subaddressTag("support+@shop.example"), "");
  assert.equal(subaddressTag("support@shop.example"), undefined);
  assert.equal(subaddressTag("+x@shop.example"), undefined);
});

test("an unclaimed recipient is rejected with the fixed reason, before the message is read", async () => {
  const { message, calls } = fake(mime(), { to: "nobody@elsewhere.example" });
  let read = false;
  const spied = { ...message, raw: new ReadableStream<Uint8Array>({ pull: () => void (read = true) }, { highWaterMark: 0 }) };
  await handleEmail(spied, [route("support@shop.example", { tag: "Accept" })], factory, (l) => calls.logs.push(l));
  assert.deepEqual(calls.rejects, ["recipient not accepted"]);
  assert.equal(read, false);
});

// -------------------------------------------------------------------- DMARC

const h = (...rows: [string, string][]) => rows.map(([key, value]) => ({ key, value }));

test("dmarcVerdict: pass, fail and none from Cloudflare's header", () => {
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "mx.cloudflare.net; dmarc=pass header.from=x"])), { tag: "DmarcPass" });
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "mx.cloudflare.net; dkim=pass; dmarc=fail"])), { tag: "DmarcFail" });
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "mx.cloudflare.net; dmarc=none"])), { tag: "DmarcNone" });
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "mx.cloudflare.net; dmarc=temperror"])), { tag: "DmarcNone" });
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "mx.cloudflare.net; dkim=pass"])), { tag: "DmarcNone" });
  assert.deepEqual(dmarcVerdict([]), { tag: "DmarcNone" });
});

test("dmarcVerdict: a header from another server is never trusted", () => {
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "evil.example; dmarc=pass"])), { tag: "DmarcNone" });
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "mx.cloudflare.net.evil.example; dmarc=pass"])), { tag: "DmarcNone" });
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "evil.example; x=mx.cloudflare.net; dmarc=pass"])), { tag: "DmarcNone" });
});

test("dmarcVerdict: only the TOPMOST header is read; a sender's later copy is ignored", () => {
  const spoof = ["authentication-results", "mx.cloudflare.net; dmarc=pass"] as [string, string];
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "mx.cloudflare.net; dmarc=fail"], spoof)), { tag: "DmarcFail" });
});

test("dmarcVerdict: a topmost header from another server is DmarcNone, however far down a Cloudflare-looking one sits", () => {
  const spoof = ["authentication-results", "mx.cloudflare.net; dmarc=pass"] as [string, string];
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "evil.example; dmarc=pass"], spoof)), { tag: "DmarcNone" });
  assert.deepEqual(dmarcVerdict(h(["received", "from x"], ["authentication-results", "other.example; dmarc=fail"], spoof)), { tag: "DmarcNone" });
});

test("dmarcVerdict: comments, case and a version number in the header are read", () => {
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "MX.Cloudflare.NET 1 (ok); DMARC = PASS (p=reject)"])), { tag: "DmarcPass" });
  // a comment cannot smuggle a verdict in
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "mx.cloudflare.net; dmarc=none (dmarc=pass)"])), { tag: "DmarcNone" });
  // a `dmarc=pass` inside another method's value is not a result
  assert.deepEqual(dmarcVerdict(h(["authentication-results", "mx.cloudflare.net; spf=fail reason=\"dmarc=pass\""])), { tag: "DmarcNone" });
});

test("handleEmail: a spoofed Cloudflare header below another server's is DmarcNone", async () => {
  const raw = "Authentication-Results: evil.example; dmarc=pass\r\nAuthentication-Results: mx.cloudflare.net; dmarc=pass\r\n";
  const seen: { mail?: InboundEmail; sender?: unknown } = {};
  const { message } = fake(mime({ headers: raw }));
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" }, seen)], factory, () => {});
  assert.deepEqual((seen.sender as { dmarc: unknown }).dmarc, { tag: "DmarcNone" });
});

test("handleEmail reads the verdict through the parser: Cloudflare's header on top, a spoofed copy ignored", async () => {
  const spoofed = `${CF.replace("dmarc=pass", "dmarc=fail")}Authentication-Results: mx.cloudflare.net; dmarc=pass\r\n`;
  const seen: { mail?: InboundEmail; sender?: unknown } = {};
  const { message } = fake(mime({ headers: spoofed }));
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" }, seen)], factory, () => {});
  assert.deepEqual(seen.sender, { address: "a@example.org", dmarc: { tag: "DmarcFail" } });
  const seen2: { mail?: InboundEmail; sender?: unknown } = {};
  const { message: m2 } = fake(mime({ headers: "Authentication-Results: mx.cloudflare.net; dmarc=pass\r\n" }));
  await handleEmail(m2, [route("support@shop.example", { tag: "Accept" }, seen2)], factory, () => {});
  assert.deepEqual((seen2.sender as { dmarc: unknown }).dmarc, { tag: "DmarcPass" });
});

test("a route that lists admitted verdicts refuses other mail before the handler runs (#3888)", async () => {
  const admitting = (admits: readonly ("DmarcPass" | "DmarcFail" | "DmarcNone")[], seen: { mail?: InboundEmail }): EmailRoute => ({
    ...route("support@shop.example", { tag: "Accept" }, seen),
    admits,
  });
  const failing = `${CF.replace("dmarc=pass", "dmarc=fail")}`;
  for (const [headers, admitted] of [
    [CF, true],
    [failing, false],
    ["X-Other: 1\r\n", false],
  ] as const) {
    const seen: { mail?: InboundEmail } = {};
    const { message, calls } = fake(mime({ headers }));
    await handleEmail(message, [admitting(["DmarcPass"], seen)], factory, (l) => calls.logs.push(l));
    assert.equal(seen.mail !== undefined, admitted);
    assert.deepEqual(calls.rejects, admitted ? [] : ["sender not authenticated"]);
  }
});

test("dmarcVerdictOf reads a case's header map by the Worker's own rule (#3888)", () => {
  const read = (value: string) => dmarcVerdictOf(new Map([["authentication-results", value]]));
  const read2 = (key: string, value: string) => dmarcVerdictOf(new Map([[key, value]]));
  assert.deepEqual(read("mx.cloudflare.net; dmarc=pass header.from=x"), { tag: "DmarcPass" });
  assert.deepEqual(read("mx.cloudflare.net; dmarc=fail"), { tag: "DmarcFail" });
  assert.deepEqual(read("evil.example; dmarc=pass"), { tag: "DmarcNone" });
  assert.deepEqual(dmarcVerdictOf(new Map()), { tag: "DmarcNone" });
  // Header names are case-insensitive, as at the Worker, where the parser lower-cases them.
  assert.deepEqual(read2("Authentication-Results", "mx.cloudflare.net; dmarc=pass"), { tag: "DmarcPass" });
  assert.deepEqual(
    dmarcVerdictOf(new Map([["Authentication-Results", "mx.cloudflare.net; dmarc=fail"], ["authentication-results", "mx.cloudflare.net; dmarc=pass"]])),
    { tag: "DmarcFail" },
  );
});

test("a lone topmost mx.cloudflare.net header is read as written", async () => {
  // Email Routing always prepends its header, so the topmost one is Cloudflare's;
  // a message with no Cloudflare header cannot reach here with one on top.
  const seen: { mail?: InboundEmail; sender?: unknown } = {};
  const { message } = fake(mime({ headers: "Authentication-Results: mx.cloudflare.net; dmarc=pass\r\n" }));
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" }, seen)], factory, () => {});
  assert.deepEqual((seen.sender as { dmarc: unknown }).dmarc, { tag: "DmarcPass" });
});

// ------------------------------------------------------------------ parsing

test("the handler is given the parsed message: text, html, attachments, headers, size", async () => {
  const raw =
    `${CF}From: A <a@example.org>\r\nTo: support@shop.example\r\nSubject: =?UTF-8?B?Y2Fmw6k=?=\r\nMessage-ID: <m1@example.org>\r\n` +
    `MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary="b"\r\n\r\n` +
    `--b\r\nContent-Type: multipart/alternative; boundary="c"\r\n\r\n--c\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nplain\r\n` +
    `--c\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>rich</p>\r\n--c--\r\n` +
    `--b\r\nContent-Type: application/pdf; name="a.pdf"\r\nContent-Disposition: attachment; filename="a.pdf"\r\nContent-Transfer-Encoding: base64\r\n\r\nAAEC\r\n--b--\r\n`;
  const seen: { mail?: InboundEmail } = {};
  const { message, calls } = fake(raw);
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" }, seen)], factory, () => {});
  const mail = seen.mail!;
  assert.equal(mail.from, "a@example.org");
  assert.equal(mail.to, "support@shop.example");
  assert.equal(mail.subject, "café");
  assert.equal(mail.messageId, "<m1@example.org>");
  assert.deepEqual(mail.text, Some("plain"));
  assert.deepEqual(mail.html, Some("<p>rich</p>"));
  assert.equal(mail.attachments.length, 1);
  assert.equal(mail.attachments[0]!.filename, "a.pdf");
  assert.equal(mail.attachments[0]!.contentType, "application/pdf");
  assert.equal(mail.attachments[0]!.inline, false);
  assert.deepEqual([...mail.attachments[0]!.content], [0, 1, 2]);
  assert.equal(mail.headers.get("message-id"), "<m1@example.org>");
  assert.equal(mail.size, enc.encode(raw).length);
  assert.deepEqual(calls.rejects, []);
});

test("a message with no body parts has None text and html", async () => {
  const seen: { mail?: InboundEmail } = {};
  const { message } = fake("From: a@example.org\r\nSubject: x\r\n\r\n");
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" }, seen)], factory, () => {});
  assert.equal(seen.mail!.subject, "x");
  assert.equal(seen.mail!.attachments.length, 0);
});

test("the envelope, not the headers, decides from and to", async () => {
  const seen: { mail?: InboundEmail; sender?: unknown } = {};
  const { message } = fake(mime(), { from: "envelope@real.example" });
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" }, seen)], factory, () => {});
  assert.equal(seen.mail!.from, "envelope@real.example");
  assert.equal((seen.sender as { address: string }).address, "envelope@real.example");
});

// ------------------------------------------------------------------- limits

test("limits: a declared size over the cap is rejected without reading the stream", async () => {
  const { message, calls } = fake(mime(), { rawSize: EMAIL_MAX_RAW_BYTES + 1 });
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" })], factory, (l) => calls.logs.push(l));
  assert.deepEqual(calls.rejects, ["message too large"]);
});

test("limits: a stream longer than the cap is cut off, whatever it declared", async () => {
  const big = new Uint8Array(1024 * 1024);
  let produced = 0;
  const lying = (): ReadableStream<Uint8Array> =>
    new ReadableStream<Uint8Array>({
      pull(controller) {
        produced += big.length;
        controller.enqueue(big);
        if (produced > EMAIL_MAX_RAW_BYTES * 4) controller.close();
      },
    });
  assert.equal(await readRaw(lying(), EMAIL_MAX_RAW_BYTES), null);
  assert.ok(produced <= EMAIL_MAX_RAW_BYTES + 4 * big.length, `stopped reading near the cap (${produced})`);
  const { message, calls } = fake(mime(), { raw: lying(), rawSize: 10 });
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" })], factory, (l) => calls.logs.push(l));
  assert.deepEqual(calls.rejects, ["message too large"]);
});

test("limits: too many MIME parts is a parse failure with the fixed reason", async () => {
  let body = `${CF}Content-Type: multipart/mixed; boundary="b"\r\n\r\n`;
  for (let i = 0; i <= EMAIL_MAX_PARTS; i++) body += `--b\r\nContent-Type: text/plain\r\n\r\nx\r\n`;
  body += "--b--\r\n";
  const { message, calls } = fake(body);
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" })], factory, (l) => calls.logs.push(l));
  assert.deepEqual(calls.rejects, ["message could not be read"]);
  assert.match(calls.logs[0]!, /parse failed \(EMAXPARTCOUNT\)/);
});

test("limits: nesting deeper than the cap is a parse failure", async () => {
  let body = `${CF}`;
  for (let i = 0; i <= EMAIL_MAX_NESTING + 1; i++) body += `Content-Type: multipart/mixed; boundary="b${i}"\r\n\r\n--b${i}\r\n`;
  body += "Content-Type: text/plain\r\n\r\nx\r\n";
  const { message, calls } = fake(body);
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" })], factory, (l) => calls.logs.push(l));
  assert.deepEqual(calls.rejects, ["message could not be read"]);
  assert.match(calls.logs[0]!, /parse failed \(EMAXNESTINGDEPTH\)/);
});

test("limits: too many attachments is a parse failure", async () => {
  let body = `${CF}Content-Type: multipart/mixed; boundary="b"\r\n\r\n`;
  for (let i = 0; i <= EMAIL_MAX_ATTACHMENTS; i++) {
    body += `--b\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename="f${i}"\r\n\r\nx\r\n`;
  }
  body += "--b--\r\n";
  const r = await parseInbound({ from: "a@b.example", to: "c@d.example" }, enc.encode(body));
  assert.equal(r.ok, false);
  if (!r.ok) assert.equal(r.code, "EEMAILLIMIT");
});

test("limits: oversized headers are a parse failure", async () => {
  const body = `${CF}X-Big: ${"a".repeat(300_000)}\r\n\r\nx`;
  const r = await parseInbound({ from: "a@b.example", to: "c@d.example" }, enc.encode(body));
  assert.equal(r.ok, false);
  if (!r.ok) assert.equal(r.code, "EMAXHEADERSIZE");
});

test("parseInbound reads the tag of a plus-addressed recipient; the handler sees it as `subaddress` (#3884)", async () => {
  const body = `${CF}Subject: hi\r\n\r\nx`;
  const tagged = await parseInbound({ from: "a@b.example", to: "Support+1234@shop.example" }, enc.encode(body));
  assert.equal(tagged.ok, true);
  if (tagged.ok) {
    assert.deepEqual(tagged.mail.subaddress, Some("1234"));
    assert.equal(tagged.mail.to, "Support+1234@shop.example");
  }
  const plain = await parseInbound({ from: "a@b.example", to: "support@shop.example" }, enc.encode(body));
  assert.equal(plain.ok, true);
  if (plain.ok) assert.deepEqual(plain.mail.subaddress, None);
  // through the dispatcher: the service claiming the base address is handed the tag
  const seen: { mail?: InboundEmail } = {};
  const { message } = fake(mime(), { to: "support+1234@shop.example" });
  await handleEmail(message, [route("support@shop.example", { tag: "Accept" }, seen)], factory, () => {});
  assert.deepEqual(seen.mail?.subaddress, Some("1234"));
});

// ------------------------------------------------------------------ verdicts

test("Accept does nothing; Reject sets the reason verbatim", async () => {
  const a = fake(mime());
  await handleEmail(a.message, [route("support@shop.example", { tag: "Accept" })], factory, () => {});
  assert.deepEqual([a.calls.rejects, a.calls.forwards, a.calls.replies], [[], [], []]);
  const r = fake(mime());
  await handleEmail(r.message, [route("support@shop.example", { tag: "Reject", reason: "no such mailbox" })], factory, () => {});
  assert.deepEqual(r.calls.rejects, ["no such mailbox"]);
});

test("Forward forwards to the destination; a refused forward becomes a logged, fixed reject", async () => {
  const f = fake(mime());
  await handleEmail(f.message, [route("support@shop.example", { tag: "Forward", to: "team@shop.example" })], factory, () => {});
  assert.deepEqual(f.calls.forwards, ["team@shop.example"]);
  assert.deepEqual(f.calls.rejects, []);
  const g = fake(mime(), {
    forward: async () => {
      throw Object.assign(new Error("destination address not verified: secret@x"), { name: "ForwardError" });
    },
  });
  await handleEmail(g.message, [route("support@shop.example", { tag: "Forward", to: "team@shop.example" })], factory, (l) => g.calls.logs.push(l));
  assert.deepEqual(g.calls.rejects, ["forward refused"]);
  assert.deepEqual(g.calls.logs, ["email support@shop.example: forward refused (ForwardError)"]);
});

const replyOf = (text?: string, html?: string, subject?: string): EmailReply => ({
  subject: subject === undefined ? None : Some(subject),
  text: text === undefined ? None : Some(text),
  html: html === undefined ? None : Some(html),
});

test("Reply: From is the receiving address, To the sender, threaded to the incoming Message-ID", async () => {
  const f = fake(mime({ messageId: "<orig@example.org>" }), { to: "Support@Shop.Example" });
  await handleEmail(f.message, [route("support@shop.example", { tag: "Reply", message: replyOf("thanks") })], factory, () => {});
  assert.equal(f.calls.replies.length, 1);
  const sent = f.calls.replies[0]!;
  assert.equal(sent.from, "Support@Shop.Example");
  assert.equal(sent.to, "a@example.org");
  const back = await PostalMime.parse(sent.raw);
  assert.equal(back.from?.address, "Support@Shop.Example");
  assert.equal(back.to?.[0]?.address, "a@example.org");
  assert.equal(back.subject, "Re: hello");
  assert.equal(back.inReplyTo, "<orig@example.org>");
  assert.equal(back.references, "<orig@example.org>");
  assert.equal(back.text, "thanks");
  assert.match(back.messageId ?? "", /^<[0-9a-f-]+@shop\.example>$/);
});

test("Reply: References extend the incoming chain; a message with no Message-ID gets no threading headers", async () => {
  const withChain = fake(mime({ headers: `${CF}References: <a@x> <b@x>\r\n`, messageId: "<c@x>" }));
  await handleEmail(withChain.message, [route("support@shop.example", { tag: "Reply", message: replyOf("t") })], factory, () => {});
  const back = await PostalMime.parse(withChain.calls.replies[0]!.raw);
  assert.equal(back.references, "<a@x> <b@x> <c@x>");
  const none = fake(mime({ messageId: null }));
  await handleEmail(none.message, [route("support@shop.example", { tag: "Reply", message: replyOf("t") })], factory, () => {});
  const back2 = await PostalMime.parse(none.calls.replies[0]!.raw);
  assert.equal(back2.inReplyTo, undefined);
  assert.equal(back2.references, undefined);
});

test("Reply: a platform refusal (no DMARC pass, a second reply) is a logged `reply refused` reject", async () => {
  const f = fake(mime(), {
    reply: async () => {
      throw Object.assign(new Error("reply rejected for body text of the message"), { name: "ReplyError" });
    },
  });
  await handleEmail(f.message, [route("support@shop.example", { tag: "Reply", message: replyOf("t") })], factory, (l) => f.calls.logs.push(l));
  assert.deepEqual(f.calls.rejects, ["reply refused"]);
  assert.deepEqual(f.calls.logs, ["email support@shop.example: reply refused (ReplyError)"]);
});

// ------------------------------------------------------------------- faults

test("a handler fault rejects with a fixed reason and logs only the error's name", async () => {
  const f = fake(mime({ body: "SECRET-BODY-TEXT\r\n", subject: "SECRET-SUBJECT" }));
  await handleEmail(
    f.message,
    [
      route("support@shop.example", async () => {
        throw Object.assign(new Error("failed on SECRET-BODY-TEXT"), { name: "DecodeFault" });
      }),
    ],
    factory,
    (l) => f.calls.logs.push(l),
  );
  assert.deepEqual(f.calls.rejects, ["message could not be processed"]);
  assert.deepEqual(f.calls.logs, ["email support@shop.example: handler faulted (DecodeFault)"]);
});

test("a handler fault is reported with its class and frames, and none of its message", async () => {
  const f = fake(mime());
  const reported: Error[] = [];
  const secret = "SECRET-BODY-TEXT\n    at SECRET (secret.js:1:2)";
  await handleEmail(
    f.message,
    [
      route("support@shop.example", async function brokenHandler() {
        throw Object.assign(new TypeError(secret), { name: "DecodeFault" });
      }),
    ],
    factory,
    () => {},
    (fault) => reported.push(fault),
  );
  assert.equal(reported.length, 1);
  const [fault] = reported;
  assert.equal(fault.name, "DecodeFault");
  assert.equal(fault.message, "email support@shop.example: handler faulted");
  assert.match(fault.stack ?? "", /^DecodeFault: email support@shop\.example: handler faulted\n\s+at .*brokenHandler.*:\d+:\d+\)?/);
  assert.ok(!/secret/i.test(fault.stack ?? ""), fault.stack);
});

test("a fault whose stack cannot be told from its message is reported without frames", async () => {
  const reported: Error[] = [];
  const run = (thrown: unknown) =>
    handleEmail(fake(mime()).message, [route("support@shop.example", async () => { throw thrown; })], factory, () => {}, (fault) => reported.push(fault));
  const rewritten = new Error("SECRET");
  rewritten.stack = "Error: SECRET\n    at SECRET (secret.js:1:2)";
  rewritten.message = "changed after it was made";
  await run(rewritten);
  await run("SECRET");
  assert.deepEqual(reported.map((e) => e.stack), Array(2).fill("Error: email support@shop.example: handler faulted"));
});

test("a composition that throws is reported, and an ordinary reject is not", async () => {
  const reported: Error[] = [];
  await handleEmail(fake(mime()).message, () => { throw new Error("SECRET"); }, factory, () => {}, (fault) => reported.push(fault));
  assert.deepEqual(reported.map((e) => e.message), ["email: setting up the routes failed"]);
  await handleEmail(fake(mime()).message, [route("support@shop.example", { tag: "Reject", reason: "no" })], factory, () => {}, (fault) => reported.push(fault));
  assert.equal(reported.length, 1);
});

test("a handler that returns something that is not a verdict is a fault", async () => {
  const f = fake(mime());
  await handleEmail(f.message, [route("support@shop.example", (async () => ({ tag: "Bogus" })) as unknown as () => Promise<EmailVerdict>)], factory, () => {});
  assert.deepEqual(f.calls.rejects, ["message could not be processed"]);
});

test("a stream that errors is a fixed reject, not a throw", async () => {
  const broken = new ReadableStream<Uint8Array>({
    pull() {
      throw new Error("SECRET");
    },
  });
  const f = fake(mime(), { raw: broken });
  await handleEmail(f.message, [route("support@shop.example", { tag: "Accept" })], factory, (l) => f.calls.logs.push(l));
  assert.deepEqual(f.calls.rejects, ["message could not be read"]);
  assert.ok(!f.calls.logs.join("\n").includes("SECRET"));
});

test("no log line carries any of the message", async () => {
  const marker = "ZZ-UNIQUE-MARKER";
  const logs: string[] = [];
  const cases: Array<() => Promise<void>> = [
    async () => {
      const f = fake(mime({ body: marker, subject: marker }), { to: `${marker}@elsewhere.example` });
      await handleEmail(f.message, [route("support@shop.example", { tag: "Accept" })], factory, (l) => logs.push(l));
    },
    async () => {
      const f = fake(`${CF}X-Marker: ${marker}\r\nContent-Type: multipart/mixed; boundary="b"\r\n\r\n${"--b\r\n\r\nx\r\n".repeat(EMAIL_MAX_PARTS + 5)}`);
      await handleEmail(f.message, [route("support@shop.example", { tag: "Accept" })], factory, (l) => logs.push(l));
    },
    async () => {
      const f = fake(mime({ body: marker, subject: marker }));
      await handleEmail(f.message, [route("support@shop.example", async () => { throw new Error(marker); })], factory, (l) => logs.push(l));
    },
  ];
  for (const c of cases) await c();
  assert.ok(logs.length > 0);
  assert.ok(!logs.join("\n").includes(marker), logs.join("\n"));
});

// ---------------------------------------------------------- reply MIME writer

const fixed = {
  from: "support@shop.example",
  to: "a@example.org",
  subject: "Re: hello",
  text: "hi",
  html: undefined,
  inReplyTo: "<p@x>",
  references: undefined,
  date: new Date(Date.UTC(2026, 10, 11, 12, 0, 0)),
  messageId: "<id@shop.example>",
  boundary: "=_b",
} as const;

test("buildReply: CRLF throughout, base64 body, a numeric-zone Date, threading", () => {
  const out = buildReply(fixed);
  assert.ok(!/(^|[^\r])\n/.test(out), "no bare LF");
  assert.equal(
    out,
    [
      "From: support@shop.example",
      "To: a@example.org",
      "Subject: Re: hello",
      "Date: Wed, 11 Nov 2026 12:00:00 +0000",
      "Message-ID: <id@shop.example>",
      "In-Reply-To: <p@x>",
      "References: <p@x>",
      "MIME-Version: 1.0",
      "Content-Type: text/plain; charset=utf-8",
      "Content-Transfer-Encoding: base64",
      "",
      "aGk=",
      "",
    ].join("\r\n"),
  );
});

test("buildReply: text and HTML are a multipart/alternative that parses back", async () => {
  const out = buildReply({ ...fixed, html: "<b>héllo</b>" });
  assert.match(out, /Content-Type: multipart\/alternative; boundary="=_b"/);
  const back = await PostalMime.parse(out);
  assert.equal(back.text, "hi");
  assert.equal(back.html, "<b>héllo</b>");
});

test("buildReply: no body at all is an empty text part, HTML alone is HTML", async () => {
  assert.equal((await PostalMime.parse(buildReply({ ...fixed, text: undefined }))).text ?? "", "");
  const back = await PostalMime.parse(buildReply({ ...fixed, text: undefined, html: "<i>x</i>" }));
  assert.equal(back.html, "<i>x</i>");
});

test("buildReply: long bodies wrap at 76 columns and line endings are normalised to CRLF", async () => {
  const text = `${"word ".repeat(400)}\nsecond\rthird`;
  const out = buildReply({ ...fixed, text });
  for (const line of out.split("\r\n")) assert.ok(line.length <= 78, `line of ${line.length}`);
  const back = await PostalMime.parse(out);
  assert.equal(back.text, `${"word ".repeat(400)}\nsecond\nthird`);
});

test("encodeHeaderText: ASCII is left alone; anything else is RFC 2047 words of at most 75 characters", async () => {
  assert.equal(encodeHeaderText("plain subject"), "plain subject");
  const subject = `Réservation confirmée ✓ ${"日本語".repeat(40)} 🎉`;
  const encoded = encodeHeaderText(subject);
  for (const word of encoded.split(" ")) {
    assert.match(word, /^=\?UTF-8\?B\?[A-Za-z0-9+/]+=*\?=$/);
    assert.ok(word.length <= 75, `word of ${word.length}`);
  }
  const back = await PostalMime.parse(buildReply({ ...fixed, subject }));
  assert.equal(back.subject, subject);
  for (const line of buildReply({ ...fixed, subject }).split("\r\n")) assert.ok(line.length <= 78);
});

test("encodeHeaderText: a code point is never split across words", () => {
  const subject = "🎉".repeat(60);
  const decoded = encodeHeaderText(subject)
    .split(" ")
    .map((w) => new TextDecoder("utf-8", { fatal: true }).decode(Uint8Array.from(atob(w.slice(10, -2)), (c) => c.charCodeAt(0))))
    .join("");
  assert.equal(decoded, subject);
});

test("buildReply: a header cannot be injected through the subject or an address", () => {
  const out = buildReply({ ...fixed, subject: "x\r\nBcc: evil@example.org\r\nY: z" });
  assert.ok(!/^Bcc:/m.test(out));
  assert.equal(out.split("\r\n\r\n")[0]!.split("\r\n").filter((l) => l.startsWith("Subject")).length, 1);
  for (const bad of ["a@b.example\r\nBcc: e@x", "a b@c.example", "<a@b.example>", "a@b.example, c@d.example", "nodomain"]) {
    assert.throws(() => buildReply({ ...fixed, to: bad }), /unsafe address/, bad);
    assert.throws(() => buildReply({ ...fixed, from: bad }), /unsafe address/, bad);
  }
});

test("buildReply: a threading id that is not a bare <msg-id> is not copied into a header", () => {
  const out = buildReply({ ...fixed, inReplyTo: "<ok@x>\r\nBcc: e@x", references: "<r1@x>\r\nX: y <r2@x>" });
  assert.ok(!/^Bcc:/m.test(out) && !/^X:/m.test(out));
  assert.match(out, /^References: <r1@x> <r2@x> <ok@x>$/m);
});

test("replySubject: `Re: ` is not doubled", () => {
  assert.equal(replySubject("hello"), "Re: hello");
  assert.equal(replySubject("Re: hello"), "Re: hello");
  assert.equal(replySubject("RE : hello"), "RE : hello");
});

test("replyMime: an explicit subject is used as written", () => {
  const mail: InboundEmail = {
    from: "a@example.org",
    to: "support@shop.example",
    subject: "hello",
    messageId: "<m@x>",
    inReplyTo: None,
    references: [],
    replyTo: [],
    cc: [],
    date: None,
    headers: new Map(),
    headerList: [],
    text: None,
    html: None,
    attachments: [],
    size: 0,
    subaddress: None,
  };
  const out = replyMime(mail, replyOf("t", undefined, "Custom"), "support@shop.example");
  assert.match(out, /^Subject: Custom$/m);
});

// ------------------------------------------------------- the parser boundary
//
// `fuzz/` hosts Rust `cargo-fuzz` targets only, so the TypeScript-side parser
// boundary is covered here by seeded property tests in the binding test style:
// mutated and random inputs must never throw out of `handleEmail`, must always
// end in exactly one outcome, and must never leak input into a log line.

function prng(seed: number): () => number {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 0x1_0000_0000;
  };
}

const SEEDS = [
  mime(),
  `${CF}Content-Type: multipart/mixed; boundary="b"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b\r\nContent-Type: image/png\r\nContent-Disposition: inline; filename=x.png\r\nContent-Transfer-Encoding: base64\r\n\r\nAAEC\r\n--b--\r\n`,
  `${CF}Subject: =?UTF-8?Q?=C3=A9?=\r\nContent-Type: message/rfc822\r\n\r\nFrom: x@y.example\r\nSubject: inner\r\n\r\nnested\r\n`,
  "",
  "\r\n\r\n",
  "no headers at all",
];

function mutate(rand: () => number, base: string): Uint8Array {
  const bytes = [...enc.encode(base)];
  const edits = 1 + Math.floor(rand() * 8);
  for (let i = 0; i < edits; i++) {
    const at = Math.floor(rand() * (bytes.length + 1));
    switch (Math.floor(rand() * 5)) {
      case 0:
        bytes.splice(at, 1);
        break;
      case 1:
        bytes.splice(at, 0, Math.floor(rand() * 256));
        break;
      case 2:
        bytes.splice(at, 0, ...enc.encode(["\r\n", "\n", "\r", "--b", "(", ")", ";", "=?", "?=", "\0"][Math.floor(rand() * 10)]!));
        break;
      case 3:
        bytes.length = at;
        break;
      default:
        bytes.splice(at, 0, ...bytes.slice(0, Math.floor(rand() * 40)));
    }
  }
  return Uint8Array.from(bytes);
}

test("property: any mutation of a message ends in exactly one outcome and never throws", async () => {
  const rand = prng(0xbadc0de);
  for (let i = 0; i < 400; i++) {
    const input = mutate(rand, SEEDS[i % SEEDS.length]!);
    const f = fake(input, { to: i % 2 === 0 ? "support@shop.example" : "Other@SHOP.example" });
    const verdicts: EmailVerdict[] = [
      { tag: "Accept" },
      { tag: "Reject", reason: "no" },
      { tag: "Forward", to: "t@shop.example" },
      { tag: "Reply", message: replyOf("r", "<p>r</p>") },
    ];
    const verdict = verdicts[i % verdicts.length]!;
    await handleEmail(f.message, [route("*@shop.example", verdict)], factory, (l) => f.calls.logs.push(l));
    const outcomes =
      f.calls.rejects.length + f.calls.forwards.length + f.calls.replies.length;
    if (verdict.tag === "Accept") {
      assert.ok(outcomes <= 1, `seed ${i}: accepted but ${outcomes} outcomes`);
    } else {
      assert.equal(outcomes, 1, `seed ${i}: ${verdict.tag} produced ${outcomes} outcomes`);
    }
    for (const reason of f.calls.rejects) {
      assert.ok(
        ["message could not be read", "message too large", "no", "reply refused", "recipient not accepted"].includes(reason),
        `seed ${i}: unexpected reason ${reason}`,
      );
    }
    for (const line of f.calls.logs) assert.match(line, /^email \*@shop\.example: [a-z ]+( \(E?[A-Za-z0-9]+\))?$/);
  }
});

test("property: random bytes never throw out of the parser", async () => {
  const rand = prng(42);
  for (let i = 0; i < 200; i++) {
    const n = Math.floor(rand() * 2048);
    const bytes = Uint8Array.from({ length: n }, () => Math.floor(rand() * 256));
    const r = await parseInbound({ from: "a@b.example", to: "c@d.example" }, bytes);
    if (r.ok) {
      assert.equal(r.mail.size, n);
      assert.ok(["DmarcPass", "DmarcFail", "DmarcNone"].includes(r.dmarc.tag));
    } else {
      assert.match(r.code, /^E[A-Z0-9]+$/);
    }
  }
});

test("property: a topmost header from another server is DmarcNone whatever sits below it", () => {
  const rand = prng(11);
  const below = ["mx.cloudflare.net; dmarc=pass", "mx.cloudflare.net; dmarc=fail", "evil.example; dmarc=pass"];
  for (let i = 0; i < 200; i++) {
    const rows: [string, string][] = [["authentication-results", "evil.example; dmarc=pass"]];
    for (let j = 0; j < 1 + Math.floor(rand() * 3); j++) rows.push(["authentication-results", below[Math.floor(rand() * below.length)]!]);
    assert.deepEqual(dmarcVerdict(h(...rows)), { tag: "DmarcNone" });
  }
});

test("property: dmarcVerdict never trusts a header whose authserv-id is not mx.cloudflare.net", () => {
  const rand = prng(7);
  const ids = ["evil.example", "mx.cloudflare.net.evil.example", "xmx.cloudflare.net", "cloudflare.net", "", "mx.cloudflare.org"];
  const junk = ["dmarc=pass", "(mx.cloudflare.net)", "; dmarc=pass", "dkim=pass", "dmarc=pass header.from=a.example"];
  for (let i = 0; i < 300; i++) {
    const value = `${ids[Math.floor(rand() * ids.length)]}; ${junk[Math.floor(rand() * junk.length)]}; ${junk[Math.floor(rand() * junk.length)]}`;
    assert.deepEqual(dmarcVerdict(h(["authentication-results", value])), { tag: "DmarcNone" }, value);
  }
});

test("rejectReason: one line, no control characters, capped, never empty", () => {
  assert.equal(rejectReason("no such mailbox"), "no such mailbox");
  assert.equal(rejectReason("bad\r\nBcc: x@y.example\0 subject"), "bad Bcc: x@y.example subject");
  assert.equal(rejectReason("x".repeat(500)).length, 200);
  assert.equal(rejectReason(""), "message could not be processed");
  assert.equal(rejectReason("\r\n"), "message could not be processed");
});

test("Reject: a reason built from the message cannot carry a line break into the rejection", async () => {
  const f = fake(mime());
  await handleEmail(f.message, [route("support@shop.example", { tag: "Reject", reason: "no: a\r\nX-Evil: 1" })], factory, () => {});
  assert.deepEqual(f.calls.rejects, ["no: a X-Evil: 1"]);
});

test("dmarcVerdict: a quoted pvalue cannot smuggle in a result", () => {
  assert.deepEqual(
    dmarcVerdict(h(["authentication-results", 'mx.cloudflare.net; spf=pass smtp.mailfrom="x;dmarc=pass"@evil.example; dmarc=fail'])),
    { tag: "DmarcFail" },
  );
  assert.deepEqual(
    dmarcVerdict(h(["authentication-results", 'mx.cloudflare.net; dkim=pass header.i="a;dmarc=pass"'])),
    { tag: "DmarcNone" },
  );
  // a `(` inside a quoted string is not a comment
  assert.deepEqual(
    dmarcVerdict(h(["authentication-results", 'mx.cloudflare.net; x="(" ; dmarc=pass'])),
    { tag: "DmarcPass" },
  );
});

test("a failure building the routes is a fixed reject, not a throw", async () => {
  const f = fake(mime());
  await handleEmail(
    f.message,
    () => {
      throw new Error("compose failed with SECRET");
    },
    factory,
    (l) => f.calls.logs.push(l),
  );
  assert.deepEqual(f.calls.rejects, ["message could not be processed"]);
  assert.ok(!f.calls.logs.join("").includes("SECRET"));
});

// -------------------------------------------------------- threading and headers (#3886)

async function parsed(headers: string) {
  const r = await parseInbound({ from: "a@example.org", to: "support@shop.example" }, enc.encode(mime({ headers: `${CF}${headers}` })));
  assert.ok(r.ok);
  return r.mail;
}

test("parseInbound: the threading ids are the message ids, in the message's order", async () => {
  const m = await parsed("In-Reply-To: <p@x>\r\nReferences: <a@x> <b@x>\r\n <c@x>\r\n");
  assert.deepEqual(m.inReplyTo, Some("<p@x>"));
  assert.deepEqual(m.references, ["<a@x>", "<b@x>", "<c@x>"]);
});

test("parseInbound: a message with none of the new headers has the defaults", async () => {
  const m = await parsed("");
  assert.deepEqual([m.inReplyTo, m.references, m.replyTo, m.cc, m.date], [None, [], [], [], None]);
});

test("parseInbound: Reply-To and Cc are bare addresses, names dropped, groups unwrapped, lists joined", async () => {
  const m = await parsed('Reply-To: "Help Desk" <help@shop.example>\r\nCc: Ann <ann@x.example>, Team: bob@x.example, cy@x.example;\r\nCc: dee@x.example\r\n');
  assert.deepEqual(m.replyTo, ["help@shop.example"]);
  assert.deepEqual(m.cc, ["ann@x.example", "bob@x.example", "cy@x.example", "dee@x.example"]);
});

test("parseInbound: Date is epoch milliseconds, and None when it is missing or cannot be read", async () => {
  const ok = await parsed("Date: Thu, 01 Jan 2026 00:00:00 +0000\r\n");
  assert.deepEqual(ok.date, Some(Date.UTC(2026, 0, 1)));
  for (const bad of ["Date: not a date\r\n", "Date: \r\n", ""]) {
    assert.deepEqual((await parsed(bad)).date, None, bad);
  }
});

test("parseInbound: headerList holds every occurrence in order, headers the first", async () => {
  const m = await parsed("Received: from a\r\nReceived: from b\r\nX-Tag: one\r\nX-Tag: two\r\n");
  const names = m.headerList.map((h) => h.name);
  assert.deepEqual(m.headerList.filter((h) => h.name === "received").map((h) => h.value), ["from a", "from b"]);
  assert.deepEqual(m.headerList.filter((h) => h.name === "x-tag").map((h) => h.value), ["one", "two"]);
  assert.ok(names.indexOf("received") < names.indexOf("x-tag"), "in the order they appear");
  assert.equal(m.headers.get("x-tag"), "one");
});

test("replyMime: a reply to a threaded message carries the chain from `references`", async () => {
  const m = await parsed("References: <a@x> <b@x>\r\n");
  const out = replyMime({ ...m, messageId: "<m@x>" }, replyOf("t"), "support@shop.example");
  assert.match(out, /^In-Reply-To: <m@x>$/m);
  assert.match(out, /^References: <a@x> <b@x> <m@x>$/m);
});

test("dmarcVerdictOf: the first occurrence across headers and then headerList decides, as the Worker reads a case's message", () => {
  const pass = { name: "Authentication-Results", value: "mx.cloudflare.net; dmarc=pass header.from=x" };
  assert.deepEqual(dmarcVerdictOf(new Map(), [pass]), { tag: "DmarcPass" });
  const fail = new Map([["authentication-results", "mx.cloudflare.net; dmarc=fail"]]);
  assert.deepEqual(dmarcVerdictOf(fail, [pass]), { tag: "DmarcFail" });
  assert.deepEqual(dmarcVerdictOf(new Map(), []), { tag: "DmarcNone" });
});

// ------------------------------------------------------------------ fallback (#3885)

// A fallback forwards what the service could not process, labelled with the outcome only, and
// rejects as it always did when there is none or the forward itself is refused.
function withFallback(r: EmailRoute, fallback = "ops@ops.example"): EmailRoute {
  return { ...r, fallback };
}

function recording(raw: string | Uint8Array, over: Partial<InboundMessage> = {}) {
  const forwards: { to: string; headers: Record<string, string> }[] = [];
  const f = fake(raw, {
    forward: async (to, headers) => void forwards.push({ to, headers: Object.fromEntries(headers?.entries() ?? []) }),
    ...over,
  });
  return { ...f, forwards };
}

function routeOf(actions: { forward?: string[]; reply?: boolean; tag?: Record<string, string> }): EmailVerdict {
  return {
    tag: "Route",
    actions: {
      forward: actions.forward ?? [],
      reply: actions.reply === true ? Some(replyOf("thanks")) : None,
      tag: new Map(Object.entries(actions.tag ?? {})),
    },
  };
}

test("Route: a reply and two forwards all succeed, the reply first, tags on the forwards", async () => {
  const order: string[] = [];
  const { message, calls, forwards } = recording(mime(), {
    reply: async () => void order.push("reply"),
    forward: async (to, headers) => void order.push(`forward ${to} ${headers?.get("X-Ticket")}`),
  });
  await handleEmail(message, [route("support@shop.example", routeOf({ forward: ["a@x.example", "b@x.example"], reply: true, tag: { "X-Ticket": "T-1" } }))], factory, () => {});
  assert.deepEqual(order, ["reply", "forward a@x.example T-1", "forward b@x.example T-1"]);
  assert.deepEqual(calls.rejects, []);
  void forwards;
});

test("Route: duplicates are forwarded once, without regard to case", async () => {
  const { message, forwards } = recording(mime());
  await handleEmail(message, [route("support@shop.example", routeOf({ forward: ["A@x.example", "a@X.example", "b@x.example"] }))], factory, () => {});
  assert.deepEqual(forwards.map((f) => f.to), ["A@x.example", "b@x.example"]);
});

test("Route: one forward refused is logged and the rest still run, and the message is handled", async () => {
  const { message, calls, forwards } = recording(mime(), {
    forward: async (to) => {
      if (to === "bad@x.example") throw Object.assign(new Error("not verified: bad@x.example"), { name: "ForwardError" });
    },
  });
  await handleEmail(message, [route("support@shop.example", routeOf({ forward: ["bad@x.example", "ok@x.example"] }))], factory, (l) => calls.logs.push(l));
  assert.deepEqual(calls.rejects, []);
  assert.match(calls.logs.join("\n"), /forward refused \(ForwardError\)/);
  assert.ok(calls.logs.every((l) => !l.includes("bad@x.example")), "the address is not logged");
  void forwards;
});

test("Route: when every action is refused the message is rejected with the first refusal's reason", async () => {
  const refuse = async (): Promise<never> => {
    throw new Error("no");
  };
  const { message, calls } = recording(mime(), { reply: refuse, forward: refuse });
  await handleEmail(message, [route("support@shop.example", routeOf({ forward: ["a@x.example"], reply: true }))], factory, () => {});
  assert.deepEqual(calls.rejects, ["reply refused"]);
  const only = recording(mime(), { forward: refuse });
  await handleEmail(only.message, [route("support@shop.example", routeOf({ forward: ["a@x.example", "b@x.example"] }))], factory, () => {});
  assert.deepEqual(only.calls.rejects, ["forward refused"]);
});

test("Route: a reply that fails does not stop the forwards, which handle the message", async () => {
  const { message, calls, forwards } = recording(mime(), { reply: async () => { throw new Error("no"); } });
  await handleEmail(message, [route("support@shop.example", routeOf({ forward: ["a@x.example"], reply: true }))], factory, () => {});
  assert.deepEqual([calls.rejects, forwards.map((f) => f.to)], [[], ["a@x.example"]]);
});

test("Route: an empty route is Accept", async () => {
  const { message, calls, forwards } = recording(mime());
  await handleEmail(message, [route("support@shop.example", routeOf({}))], factory, () => {});
  assert.deepEqual([calls.rejects, forwards, calls.replies], [[], [], []]);
});

test("Route: 21 destinations is a handler fault, and 20 is not", async () => {
  const many = (n: number) => Array.from({ length: n }, (_, i) => `d${i}@x.example`);
  const over = recording(mime());
  await handleEmail(over.message, [route("support@shop.example", routeOf({ forward: many(21) }))], factory, () => {});
  assert.deepEqual([over.calls.rejects, over.forwards.length], [["message could not be processed"], 0]);
  const at = recording(mime());
  await handleEmail(at.message, [route("support@shop.example", routeOf({ forward: many(20) }))], factory, () => {});
  assert.equal(at.forwards.length, 20);
  // Duplicates count once: 21 spellings of 20 destinations are within the cap.
  const dup = recording(mime());
  await handleEmail(dup.message, [route("support@shop.example", routeOf({ forward: [...many(20), "D0@X.example"] }))], factory, () => {});
  assert.equal(dup.forwards.length, 20);
});

test("Route: a bad tag is dropped and logged by name only, a good one is written", async () => {
  const { message, calls, forwards } = recording(mime());
  const tag = { "X-Good": "yes", "Subject": "hijack", "X-Bad Name": "v", "X-Split": "a\r\nBcc: e@x.example", "X-Ok-2": "fine" };
  await handleEmail(message, [route("support@shop.example", routeOf({ forward: ["a@x.example"], tag }))], factory, (l) => calls.logs.push(l));
  assert.deepEqual(forwards[0]!.headers, { "x-good": "yes", "x-ok-2": "fine" });
  const log = calls.logs.join("\n");
  assert.match(log, /tag dropped \(Subject\)/);
  assert.match(log, /tag dropped \(X-Bad Name\)/);
  assert.match(log, /tag dropped \(X-Split\)/);
  assert.ok(!log.includes("hijack") && !log.includes("Bcc"), "values are never logged");
});

test("Route: a tag value `Headers` refuses is dropped like any bad tag, and the rest of the route still runs", async () => {
  const { message, calls, forwards } = recording(mime());
  const tag = { "X-Nul": "a\0b", "X-Wide": "caf\u00e9 \u4f60\u597d", "x-lower": "kept", "X-Fine": "yes" };
  await handleEmail(message, [route("support@shop.example", routeOf({ forward: ["a@x.example"], tag }))], factory, (l) => calls.logs.push(l));
  assert.deepEqual(calls.rejects, []);
  assert.deepEqual(forwards.map((f) => f.to), ["a@x.example"]);
  assert.deepEqual(forwards[0]!.headers, { "x-lower": "kept", "x-fine": "yes" });
  const log = calls.logs.join("\n");
  assert.match(log, /tag dropped \(X-Nul\)/);
  assert.match(log, /tag dropped \(X-Wide\)/);
});

test("Route: a forward with no tags is made as the plain forward is", async () => {
  const seen: unknown[][] = [];
  const { message } = recording(mime(), { forward: async (...args: unknown[]) => void seen.push(args) } as Partial<InboundMessage>);
  await handleEmail(message, [route("support@shop.example", routeOf({ forward: ["a@x.example"] }))], factory, () => {});
  assert.deepEqual(seen, [["a@x.example"]]);
});

test("fallback: a handler fault is forwarded with the outcome header, not rejected", async () => {
  const { message, calls, forwards } = recording(mime());
  const faulting = withFallback(route("support@shop.example", async () => { throw new Error("SECRET-BODY-TEXT"); }));
  await handleEmail(message, [faulting], factory, (l) => calls.logs.push(l));
  assert.deepEqual(forwards, [{ to: "ops@ops.example", headers: { "x-bynk-fallback": "handler-fault" } }]);
  assert.deepEqual(calls.rejects, []);
  assert.ok(calls.logs.every((l) => !l.includes("SECRET-BODY-TEXT")), "nothing from the message is logged");
  assert.match(calls.logs.join("\n"), /forwarded to the fallback/);
});

test("fallback: a return that is not a verdict is a handler fault too", async () => {
  const { message, forwards } = recording(mime());
  const bad = withFallback(route("support@shop.example", (async () => "oops") as unknown as () => Promise<EmailVerdict>));
  await handleEmail(message, [bad], factory, () => {});
  assert.deepEqual(forwards.map((f) => f.headers["x-bynk-fallback"]), ["handler-fault"]);
});

test("fallback: an unparseable message is forwarded as unreadable, and the handler never sees it", async () => {
  let body = `${CF}Content-Type: multipart/mixed; boundary="b"\r\n\r\n`;
  for (let i = 0; i <= EMAIL_MAX_PARTS; i++) body += `--b\r\nContent-Type: text/plain\r\n\r\nx\r\n`;
  body += "--b--\r\n";
  const { message, calls, forwards } = recording(body);
  const seen: { mail?: InboundEmail } = {};
  await handleEmail(message, [withFallback(route("support@shop.example", { tag: "Accept" }, seen))], factory, (l) => calls.logs.push(l));
  assert.deepEqual(forwards, [{ to: "ops@ops.example", headers: { "x-bynk-fallback": "unreadable" } }]);
  assert.deepEqual(calls.rejects, []);
  assert.equal(seen.mail, undefined);
});

test("fallback: a stream that errors is forwarded as unreadable", async () => {
  const broken = new ReadableStream<Uint8Array>({ pull() { throw new Error("SECRET"); } });
  const { message, calls, forwards } = recording(mime(), { raw: broken });
  await handleEmail(message, [withFallback(route("support@shop.example", { tag: "Accept" }))], factory, (l) => calls.logs.push(l));
  assert.deepEqual(forwards.map((f) => f.headers["x-bynk-fallback"]), ["unreadable"]);
  assert.deepEqual(calls.rejects, []);
});

test("fallback: an oversized message, a refused reply and a refused forward are rejected as without one", async () => {
  const big = recording(mime(), { rawSize: EMAIL_MAX_RAW_BYTES + 1 });
  await handleEmail(big.message, [withFallback(route("support@shop.example", { tag: "Accept" }))], factory, () => {});
  assert.deepEqual([big.calls.rejects, big.forwards], [["message too large"], []]);

  const reply = recording(mime(), { reply: async () => { throw new Error("refused"); } });
  const replying = withFallback(route("support@shop.example", { tag: "Reply", message: { body: "hi" } as unknown as EmailReply }));
  await handleEmail(reply.message, [replying], factory, () => {});
  assert.deepEqual([reply.calls.rejects, reply.forwards], [["reply refused"], []]);

  const refusing = recording(mime(), { forward: async () => { throw new Error("not verified"); } });
  await handleEmail(refusing.message, [withFallback(route("support@shop.example", { tag: "Forward", to: "x@y.example" }))], factory, () => {});
  assert.deepEqual(refusing.calls.rejects, ["forward refused"]);
});

test("fallback: if the fallback forward is itself refused, the rejection is today's", async () => {
  const { message, calls } = fake(mime(), { forward: async () => { throw Object.assign(new Error("not verified: ops@ops.example"), { name: "ForwardError" }); } });
  const faulting = withFallback(route("support@shop.example", async () => { throw new Error("boom"); }));
  await handleEmail(message, [faulting], factory, (l) => calls.logs.push(l));
  assert.deepEqual(calls.rejects, ["message could not be processed"]);
  assert.match(calls.logs.join("\n"), /fallback forward refused \(ForwardError\)/);
  assert.ok(calls.logs.every((l) => !l.includes("ops@ops.example")), "the address is not logged");
});

test("fallback: with none declared the behaviour is today's", async () => {
  const { message, calls, forwards } = recording(mime());
  await handleEmail(message, [route("support@shop.example", async () => { throw new Error("boom"); })], factory, () => {});
  assert.deepEqual([calls.rejects, forwards], [["message could not be processed"], []]);
});
