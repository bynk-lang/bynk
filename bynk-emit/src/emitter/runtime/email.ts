// Inbound email (#3328, slice 2, ADR 0805): the Worker's `email()` export.
//
// Cloudflare delivers a message to `email(message, env, ctx)`. This module is
// what that export runs, so the emitted entry is a short call and the security-
// bearing parts live here, testable under node:
//
//   1. dispatch by the **envelope** recipient (`message.to`), the local part
//      compared case-insensitively, an exact address before a `*@domain`
//      catch-all, an unclaimed recipient rejected with a fixed reason;
//   2. read the raw stream under a byte cap and parse it with `postal-mime`
//      (pinned exactly, a first-party npm dependency, ADR 0799 C);
//   3. read the DMARC verdict from the **topmost** `Authentication-Results` header,
//      and only if its authserv-id is `mx.cloudflare.net`, never a sender's copy;
//   4. run the handler, and apply its verdict.
//
// The message is untrusted input. Nothing in it (body, headers, attachments,
// the envelope) is ever logged: every log line below is a fixed string, a
// parser error *code*, or an error's class name. A parse failure, a handler
// fault and a refused reply each reject the message with a fixed reason that
// reveals nothing (ADR 0805, DECISION G).
//
// `cloudflare:email`'s `EmailMessage` is Workers-only, so it is loaded lazily,
// only when a reply is built, and tests pass a factory in; the module imports no
// platform module statically and runs under node.
// The runtime is also copied into trees that never install the package (a bundle
// that emits every module), so the import's resolution is not type-checked: the
// parsed shape is declared below, and a project that emits this module has
// `postal-mime` in its `package.json` (ADR 0799 C).
// @ts-ignore TS2307 when the package is not installed
import PostalMime from "postal-mime";
import { Some, None } from "./result.ts";
import type { Option } from "./result.ts";

/** The platform's cap on a raw message (25 MiB). A larger one is rejected. */
export const EMAIL_MAX_RAW_BYTES = 26_214_400;
/** The MIME parts a message may have, the top-level part included. */
export const EMAIL_MAX_PARTS = 200;
/** How deeply MIME parts may nest. */
export const EMAIL_MAX_NESTING = 20;
/** The header bytes, over every part (`postal-mime` counts at least 64 a line). */
export const EMAIL_MAX_HEADER_BYTES = 262_144;
/** Inline `message/rfc822` sub-messages parsed before one stays an attachment. */
export const EMAIL_MAX_RFC822_NESTING = 3;
/** The addresses `postal-mime` renders from forwarded sub-messages. */
export const EMAIL_MAX_FORWARDED_ADDRESSES = 1_000;
/** The attachments a handler is given. A message with more is rejected. */
export const EMAIL_MAX_ATTACHMENTS = 100;

/** The fixed reasons a message is rejected with. They carry nothing of it. */
export const EMAIL_REJECT_UNKNOWN_RECIPIENT = "recipient not accepted";
export const EMAIL_REJECT_TOO_LARGE = "message too large";
export const EMAIL_REJECT_UNPARSEABLE = "message could not be read";
export const EMAIL_REJECT_FAULT = "message could not be processed";
export const EMAIL_REJECT_REPLY = "reply refused";
export const EMAIL_REJECT_FORWARD = "forward refused";
export const EMAIL_REJECT_UNAUTHENTICATED = "sender not authenticated";
/** #3885: the header a fallback forward carries; its value is the outcome, never anything from the message. */
export const EMAIL_FALLBACK_HEADER = "X-Bynk-Fallback";

export type DmarcVerdict =
  | { readonly tag: "DmarcPass" }
  | { readonly tag: "DmarcFail" }
  | { readonly tag: "DmarcNone" };

export interface SenderIdentity {
  readonly address: string;
  readonly dmarc: DmarcVerdict;
}

export interface InboundAttachment {
  readonly filename: string;
  readonly contentType: string;
  readonly content: Uint8Array;
  readonly inline: boolean;
}

/** One header occurrence (#3886): its lower-case name and decoded value. */
export interface EmailHeader {
  readonly name: string;
  readonly value: string;
}

export interface InboundEmail {
  readonly from: string;
  readonly to: string;
  readonly subject: string;
  readonly messageId: string;
  /** #3886: the message id the sender says this answers (`<id@host>`, as `messageId` is written). */
  readonly inReplyTo: Option<string>;
  /** The `References` ids (`<id@host>`), in the message's order. */
  readonly references: readonly string[];
  /** Bare `Reply-To` addresses, display names dropped. */
  readonly replyTo: readonly string[];
  /** Bare `Cc` addresses, display names dropped. */
  readonly cc: readonly string[];
  /** The sender's `Date` in epoch milliseconds: `None` when missing or unreadable. A claim, not the arrival time. */
  readonly date: Option<number>;
  readonly headers: ReadonlyMap<string, string>;
  /** Every header occurrence, in order, by lower-case name. */
  readonly headerList: readonly EmailHeader[];
  readonly text: Option<string>;
  readonly html: Option<string>;
  readonly attachments: readonly InboundAttachment[];
  readonly size: number;
  /** #3884: the text after the first `+` of the recipient's local part (RFC 5233), `None` without one. */
  readonly subaddress: Option<string>;
}

export interface EmailReply {
  readonly subject: Option<string>;
  readonly text: Option<string>;
  readonly html: Option<string>;
}

/** #3887: everything a `Route` verdict does with one message. */
export interface EmailActions {
  readonly forward: readonly string[];
  readonly reply: Option<EmailReply>;
  readonly tag: ReadonlyMap<string, string>;
}

export type EmailVerdict =
  | { readonly tag: "Accept" }
  | { readonly tag: "Reject"; readonly reason: string }
  | { readonly tag: "Forward"; readonly to: string }
  | { readonly tag: "Reply"; readonly message: EmailReply }
  | { readonly tag: "Route"; readonly actions: EmailActions };

/** The part of `postal-mime`'s `Header` this module reads. */
interface ParsedHeader {
  readonly key: string;
  readonly value: string;
}

/** The part of `postal-mime`'s `Attachment` this module reads. */
interface ParsedAttachment {
  readonly filename: string | null;
  readonly mimeType: string;
  readonly disposition: string | null;
  readonly related?: boolean;
  readonly content: unknown;
}

/** The part of `postal-mime`'s `Address` this module reads: a mailbox, or a group of them. */
interface ParsedAddress {
  readonly address?: string;
  readonly group?: readonly { readonly address?: string }[];
}

/** The part of `postal-mime`'s `Email` this module reads. */
interface ParsedEmail {
  readonly subject?: string;
  readonly messageId?: string;
  readonly inReplyTo?: string;
  readonly references?: string;
  readonly replyTo?: readonly ParsedAddress[];
  readonly cc?: readonly ParsedAddress[];
  readonly date?: string;
  readonly text?: string;
  readonly html?: string;
  readonly headers: readonly ParsedHeader[];
  readonly attachments: readonly ParsedAttachment[];
}

/** The part of Workers' `ForwardableEmailMessage` this module uses. */
export interface InboundMessage {
  readonly from: string;
  readonly to: string;
  readonly raw: ReadableStream<Uint8Array>;
  readonly rawSize: number;
  setReject(reason: string): void;
  forward(rcptTo: string, headers?: Headers): Promise<unknown>;
  reply(message: unknown): Promise<unknown>;
}

/** One `from email(…)` service: the address it claims and its handler. */
export interface EmailRoute {
  readonly address: string;
  /** #3888: the DMARC verdict tags the handler's `Sender` refinement admits; absent admits any mail. */
  readonly admits?: readonly DmarcVerdict["tag"][];
  /** #3885: the verified address mail the handler faulted on, or that could not be read, is forwarded to. */
  readonly fallback?: string;
  handle(mail: InboundEmail, sender: SenderIdentity): Promise<EmailVerdict>;
}

/** Builds the platform's `EmailMessage` (`cloudflare:email`) for a reply. */
export type ReplyFactory = (from: string, to: string, raw: string) => unknown;

/**
 * The factory on a Worker: `EmailMessage` from `cloudflare:email`, loaded when a
 * reply is first built, so a Worker that never replies never loads it. Node has no
 * such module, so a test double on `globalThis.__bynkEmailMessage` stands in for
 * it there (the system-tier harness installs one).
 */
export const platformReply: ReplyFactory = async (from, to, raw) => {
  const double = (globalThis as { __bynkEmailMessage?: ReplyFactory }).__bynkEmailMessage;
  if (double !== undefined) return double(from, to, raw);
  // `cloudflare:email` exists only on Workers, so its resolution is not type-checked.
  // @ts-ignore TS2307
  const { EmailMessage } = await import("cloudflare:email");
  return new EmailMessage(from, to, raw);
};

/** The log sink. Only ever handed fixed strings, codes and class names. */
export type EmailLog = (line: string) => void;

const defaultLog: EmailLog = (line) => globalThis.console.error(line);

/** Where a handler fault is reported, so the platform records it as an exception. */
export type EmailFaultReport = (fault: Error) => void;

// ---------------------------------------------------------------- dispatch

/** The domain of an address: what follows its last `@`, lower-cased. */
function domainOf(address: string): string {
  return address.slice(address.lastIndexOf("@") + 1).toLowerCase();
}

/**
 * The base address and the tag of a plus-addressed recipient (RFC 5233, as Cloudflare Email
 * Routing defines it): the local part is split at its first `+`, and the base is the local
 * part up to it, at the same domain. `undefined` when the local part has no `+`, or starts
 * with one (nothing to be the base of). The recipient is lower-cased by the caller.
 */
function subaddressOf(recipient: string): { readonly base: string; readonly tag: string } | undefined {
  const at = recipient.lastIndexOf("@");
  const plus = recipient.indexOf("+");
  if (at < 0 || plus <= 0 || plus > at) return undefined;
  return { base: recipient.slice(0, plus) + recipient.slice(at), tag: recipient.slice(plus + 1, at) };
}

/**
 * The tag of `recipient`'s plus-address as the handler reads it (`mail.subaddress`), keeping
 * the case the sender wrote. `undefined` without a `+` in the local part.
 */
export function subaddressTag(recipient: string): string | undefined {
  return subaddressOf(recipient)?.tag;
}

/**
 * The route that claims `recipient`, or `undefined`. The comparison is
 * case-insensitive throughout (Email Routing matches without regard to case,
 * ADR 0805 A). The order is Email Routing's own (#3884): a claim on the exact
 * recipient (`support+vip@shop.example`), then on its base address with the
 * `+tag` removed (`support@shop.example`), then the domain's catch-all `*@domain`,
 * which matches only that domain.
 */
export function pickRoute(routes: readonly EmailRoute[], recipient: string): EmailRoute | undefined {
  const to = recipient.toLowerCase();
  const exact = routes.find((r) => r.address.toLowerCase() === to);
  if (exact !== undefined) return exact;
  const sub = subaddressOf(to);
  if (sub !== undefined) {
    const base = routes.find((r) => r.address.toLowerCase() === sub.base);
    if (base !== undefined) return base;
  }
  const domain = domainOf(to);
  return routes.find((r) => {
    const a = r.address.toLowerCase();
    return a.startsWith("*@") && a.slice(2) === domain;
  });
}

// -------------------------------------------------------------------- DMARC

/**
 * Drop RFC 5322 comments (`(…)`, nesting allowed) from a header value. A quoted
 * string is copied whole, so a `(` inside one is not a comment and a `)` cannot
 * close one.
 */
function stripComments(value: string): string {
  let out = "";
  let depth = 0;
  let quoted = false;
  for (let i = 0; i < value.length; i++) {
    const c = value[i]!;
    if (c === "\\" && (depth > 0 || quoted)) {
      if (depth === 0) out += c + (value[i + 1] ?? "");
      i++;
    } else if (quoted) {
      out += c;
      if (c === '"') quoted = false;
    } else if (c === '"' && depth === 0) {
      quoted = true;
      out += c;
    } else if (c === "(") {
      depth++;
    } else if (c === ")" && depth > 0) {
      depth--;
    } else if (depth === 0) {
      out += c;
    }
  }
  return out;
}

/** Split on `;` outside quoted strings (RFC 8601 pvalues may be quoted). */
function splitFields(value: string): string[] {
  const fields: string[] = [];
  let cur = "";
  let quoted = false;
  for (let i = 0; i < value.length; i++) {
    const c = value[i]!;
    if (c === "\\" && quoted) {
      cur += c + (value[i + 1] ?? "");
      i++;
    } else if (c === '"') {
      quoted = !quoted;
      cur += c;
    } else if (c === ";" && !quoted) {
      fields.push(cur);
      cur = "";
    } else {
      cur += c;
    }
  }
  fields.push(cur);
  return fields;
}

/** The authserv-id of an `Authentication-Results` value, lower-cased. */
function authservId(value: string): string {
  const head = splitFields(stripComments(value))[0] ?? "";
  return (head.trim().split(/\s+/, 1)[0] ?? "").toLowerCase();
}

/**
 * The DMARC verdict, from the **topmost** `Authentication-Results` header, and
 * only if its authserv-id is `mx.cloudflare.net` (ADR 0805 E, tightened in
 * slice 2). Email Routing prepends its own header, so Cloudflare's is the first
 * one. Every header below it can be written by the sender, so the search never
 * goes further down: if the topmost header is from another server, or there is
 * none, the verdict is `DmarcNone`, even when a lower header claims to be
 * Cloudflare's. The verdict is the first `dmarc=` result of that header: `pass`
 * and `fail` are those verdicts, anything else (`none`, `temperror`,
 * `permerror`, a missing method) is no verdict. The authserv-id is the first
 * token before the first `;`, comments stripped, compared case-insensitively
 * and exactly.
 */
export function dmarcVerdict(headers: readonly { readonly key: string; readonly value: string }[]): DmarcVerdict {
  const header = headers.find((h) => h.key === "authentication-results");
  if (header === undefined || authservId(header.value) !== "mx.cloudflare.net") return { tag: "DmarcNone" };
  // The first `;`-separated field is the authserv-id; the rest are results.
  const results = splitFields(stripComments(header.value)).slice(1);
  for (const result of results) {
    const m = /^\s*dmarc\s*=\s*([A-Za-z]+)/i.exec(result);
    if (m === null) continue;
    const verdict = m[1]!.toLowerCase();
    if (verdict === "pass") return { tag: "DmarcPass" };
    if (verdict === "fail") return { tag: "DmarcFail" };
    return { tag: "DmarcNone" };
  }
  return { tag: "DmarcNone" };
}

/**
 * #3888: the verdict of a message whose headers are already a map (an `InboundEmail` in a case).
 * The same rule as the Worker's, so a case that sets `authentication-results:
 * mx.cloudflare.net; dmarc=pass` reads `DmarcPass` at every tier.
 */
export function dmarcVerdictOf(headers: ReadonlyMap<string, string>, headerList: readonly EmailHeader[] = []): DmarcVerdict {
  // Header names are case-insensitive (RFC 5322), and the Worker's parser lower-cases them, so a case's
  // `Authentication-Results` must read as the Worker reads it. The first spelling of a header wins.
  // #3886: a case writes `headers` and then `headerList` into the raw message, so the first occurrence
  // across the two is the one the Worker reads, and the unit tier reads it the same way.
  return dmarcVerdict([
    ...[...headers].map(([key, value]) => ({ key: key.toLowerCase(), value })),
    ...headerList.map((h) => ({ key: h.name.toLowerCase(), value: h.value })),
  ]);
}

// ------------------------------------------------------------------- parsing

/** The raw message, or `null` when it is over `cap` bytes. Never over-reads. */
export async function readRaw(stream: ReadableStream<Uint8Array>, cap: number): Promise<Uint8Array | null> {
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > cap) {
      await reader.cancel();
      return null;
    }
    chunks.push(value);
  }
  const out = new Uint8Array(total);
  let at = 0;
  for (const c of chunks) {
    out.set(c, at);
    at += c.byteLength;
  }
  return out;
}

/** A parse that failed: a fixed `reason` to reject with, and a log `code`. */
export interface ParseFailure {
  readonly ok: false;
  readonly reason: string;
  readonly code: string;
}

export interface ParseSuccess {
  readonly ok: true;
  readonly mail: InboundEmail;
  readonly dmarc: DmarcVerdict;
}

function errorCode(e: unknown): string {
  const code = (e as { code?: unknown } | null)?.code;
  return typeof code === "string" && /^E[A-Z0-9]{2,32}$/.test(code) ? code : "EUNKNOWN";
}

function present(s: string | undefined): Option<string> {
  return s === undefined ? None : Some(s);
}

/** First occurrence of each header, by lower-case name. */
function headerMap(headers: readonly ParsedHeader[]): Map<string, string> {
  const map = new Map<string, string>();
  for (const h of headers) if (!map.has(h.key)) map.set(h.key, h.value);
  return map;
}

/** Bare addresses of a parsed list, groups unwrapped, in order. */
function bareAddresses(list: readonly ParsedAddress[] | undefined): string[] {
  const out: string[] = [];
  for (const a of list ?? []) {
    for (const m of a.group ?? [a]) if (typeof m.address === "string" && m.address !== "") out.push(m.address);
  }
  return out;
}

/** The sender's `Date` in epoch milliseconds, or `None` when it is missing or not a date. */
function sentAt(date: string | undefined): Option<number> {
  const ms = date === undefined ? Number.NaN : Date.parse(date);
  return Number.isSafeInteger(ms) ? Some(ms) : None;
}

function attachmentBytes(content: unknown): Uint8Array {
  if (content instanceof Uint8Array) return content;
  if (content instanceof ArrayBuffer) return new Uint8Array(content);
  return new Uint8Array(0);
}

/**
 * Parse a raw message into an `InboundEmail` and read its DMARC verdict. The
 * limits above are enforced here and by `postal-mime`'s own caps. A message
 * `postal-mime` cannot read, or one over a limit, is a [`ParseFailure`]; the
 * failure's `code` is a `postal-mime` error code or `EEMAILLIMIT`, never text
 * from the message.
 */
export async function parseInbound(
  envelope: { readonly from: string; readonly to: string },
  raw: Uint8Array,
): Promise<ParseSuccess | ParseFailure> {
  let parsed: ParsedEmail;
  try {
    parsed = (await PostalMime.parse(raw, {
      maxNestingDepth: EMAIL_MAX_NESTING,
      maxHeadersSize: EMAIL_MAX_HEADER_BYTES,
      maxPartCount: EMAIL_MAX_PARTS,
      maxRfc822NestingDepth: EMAIL_MAX_RFC822_NESTING,
      maxForwardedAddresses: EMAIL_MAX_FORWARDED_ADDRESSES,
    })) as unknown as ParsedEmail;
  } catch (e) {
    return { ok: false, reason: EMAIL_REJECT_UNPARSEABLE, code: errorCode(e) };
  }
  if (parsed.attachments.length > EMAIL_MAX_ATTACHMENTS) {
    return { ok: false, reason: EMAIL_REJECT_UNPARSEABLE, code: "EEMAILLIMIT" };
  }
  const attachments: InboundAttachment[] = parsed.attachments.map((a: ParsedAttachment) => ({
    filename: a.filename ?? "",
    contentType: a.mimeType,
    content: attachmentBytes(a.content),
    inline: a.disposition === "inline" || a.related === true,
  }));
  const mail: InboundEmail = {
    from: envelope.from,
    to: envelope.to,
    subject: parsed.subject ?? "",
    messageId: parsed.messageId ?? "",
    inReplyTo: present(messageIds(parsed.inReplyTo)[0]),
    references: messageIds(parsed.references),
    replyTo: bareAddresses(parsed.replyTo),
    cc: bareAddresses(parsed.cc),
    date: sentAt(parsed.date),
    headers: headerMap(parsed.headers),
    headerList: parsed.headers.map((h) => ({ name: h.key, value: h.value })),
    text: present(parsed.text),
    html: present(parsed.html),
    attachments,
    size: raw.byteLength,
    subaddress: present(subaddressTag(envelope.to)),
  };
  return { ok: true, mail, dmarc: dmarcVerdict(parsed.headers) };
}

// -------------------------------------------------------------- reply (MIME)
//
// A small first-party writer, not `mimetext`: a reply is one fixed shape (a few
// headers and a text and/or HTML body), the writer is ~100 lines and needs no
// `nodejs_compat`, and a dependency's bundle would be larger than the code it
// replaces (ADR 0805 addendum, slice 2).

const CRLF = "\r\n";
/** Folding keeps a line within RFC 5322's 78-character recommendation. */
const FOLD_AT = 76;

/** A header value with no line break, NUL or other control character. */
function oneLine(value: string): string {
  // eslint-disable-next-line no-control-regex
  return value.replace(/[\u0000-\u001f\u007f]+/g, " ").trim();
}

/** `local@domain` with nothing a header could be split by. */
const SAFE_ADDRESS = /^[^\s<>()\[\]\\,;:"@]+@[^\s<>()\[\]\\,;:"@]+$/;

/** An address safe to write into a header, or an error. */
function safeAddress(address: string): string {
  if (!SAFE_ADDRESS.test(address)) throw new Error("unsafe address");
  return address;
}

/** Fold a header's value at spaces so no line passes `FOLD_AT`. */
function fold(name: string, value: string): string {
  const words = value.split(" ");
  let line = `${name}:`;
  const lines: string[] = [];
  for (const word of words) {
    if (line.length + 1 + word.length > FOLD_AT && line.length > name.length + 1) {
      lines.push(line);
      line = ` ${word}`;
    } else {
      line += ` ${word}`;
    }
  }
  lines.push(line);
  return lines.join(CRLF);
}

function toBase64(bytes: Uint8Array): string {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return globalThis.btoa(s);
}

/**
 * RFC 2047: a header value as encoded-words when it is not plain printable
 * ASCII. Each word is `=?UTF-8?B?…?=` at most 75 characters, built from whole
 * code points (a word never splits a UTF-8 sequence), words separated by a
 * folding space.
 */
export function encodeHeaderText(value: string): string {
  const text = oneLine(value);
  // eslint-disable-next-line no-control-regex
  if (/^[ -~]*$/.test(text)) return text;
  const encoder = new globalThis.TextEncoder();
  const words: string[] = [];
  let chunk = "";
  let bytes = 0;
  const flush = (): void => {
    if (chunk !== "") words.push(`=?UTF-8?B?${toBase64(encoder.encode(chunk))}?=`);
    chunk = "";
    bytes = 0;
  };
  for (const ch of text) {
    const n = encoder.encode(ch).length;
    // 36 raw bytes encode to 48 base64 characters + 12 of framing = 60, so a
    // word fits a line beside `Subject: ` and is within the 75-character limit.
    if (bytes + n > 36) flush();
    chunk += ch;
    bytes += n;
  }
  flush();
  return words.join(" ");
}

/** A body part's headers and its base64 body (76-column CRLF lines). */
function bodyPart(contentType: string, text: string): { readonly headers: string[]; readonly body: string } {
  const encoded = toBase64(new globalThis.TextEncoder().encode(text.replace(/\r\n|\r|\n/g, CRLF)));
  return {
    headers: [`Content-Type: ${contentType}; charset=utf-8`, "Content-Transfer-Encoding: base64"],
    body: (encoded.match(/.{1,76}/g) ?? []).join(CRLF),
  };
}

/** A `Date` header value, RFC 5322 with a numeric zone. */
function rfc5322Date(date: Date): string {
  return date.toUTCString().replace(/GMT$/, "+0000");
}

/** `<id>` tokens of a header such as `References`, in order. */
function messageIds(value: string | undefined): string[] {
  return value === undefined ? [] : (value.match(/<[^<>\s]+>/g) ?? []);
}

export interface ReplyParts {
  readonly from: string;
  readonly to: string;
  readonly subject: string;
  readonly text: string | undefined;
  readonly html: string | undefined;
  /** The incoming `Message-ID`, as written (`<id@host>`), or `""`. */
  readonly inReplyTo: string;
  /** The incoming `References` header, if any. */
  readonly references: string | undefined;
  readonly date: Date;
  readonly messageId: string;
  readonly boundary: string;
}

/**
 * The reply as an RFC 5322 message with CRLF line endings. `From` is the
 * receiving address and `To` the sender, so a reply goes only to the sender
 * from the address that received the mail; `In-Reply-To` and `References` come
 * from the incoming `Message-ID` (omitted when it has none). An address with a
 * character a header could be split by throws.
 */
export function buildReply(p: ReplyParts): string {
  const head: string[] = [
    `From: ${safeAddress(p.from)}`,
    `To: ${safeAddress(p.to)}`,
    fold("Subject", encodeHeaderText(p.subject)),
    `Date: ${rfc5322Date(p.date)}`,
    `Message-ID: ${p.messageId}`,
  ];
  const parent = messageIds(p.inReplyTo)[0];
  if (parent !== undefined) {
    head.push(`In-Reply-To: ${parent}`);
    const chain = [...messageIds(p.references).slice(-9), parent];
    head.push(fold("References", chain.join(" ")));
  }
  head.push("MIME-Version: 1.0");
  const text = p.text;
  const html = p.html;
  if (text !== undefined && html !== undefined) {
    head.push(`Content-Type: multipart/alternative; boundary="${p.boundary}"`);
    const part = (type: string, content: string): string => {
      const { headers, body } = bodyPart(type, content);
      return [`--${p.boundary}`, ...headers, "", body].join(CRLF);
    };
    const body = [part("text/plain", text), part("text/html", html), `--${p.boundary}--`, ""].join(CRLF);
    return `${head.join(CRLF)}${CRLF}${CRLF}${body}`;
  }
  const single = html !== undefined ? bodyPart("text/html", html) : bodyPart("text/plain", text ?? "");
  head.push(...single.headers);
  return `${head.join(CRLF)}${CRLF}${CRLF}${single.body}${CRLF}`;
}

/** The subject a reply carries when the handler gave none: `Re: <subject>`. */
export function replySubject(incoming: string): string {
  return /^\s*re\s*:/i.test(incoming) ? incoming : `Re: ${incoming}`;
}

/** The raw MIME of a `Reply` verdict to `mail`, received at `receivedAt`. */
export function replyMime(mail: InboundEmail, reply: EmailReply, receivedAt: string, now: Date = new Date()): string {
  const id = globalThis.crypto.randomUUID();
  return buildReply({
    from: receivedAt,
    to: mail.from,
    subject: reply.subject.tag === "Some" ? reply.subject.value : replySubject(mail.subject),
    text: reply.text.tag === "Some" ? reply.text.value : undefined,
    html: reply.html.tag === "Some" ? reply.html.value : undefined,
    inReplyTo: mail.messageId,
    references: mail.references.join(" "),
    date: now,
    messageId: `<${id}@${domainOf(receivedAt)}>`,
    boundary: `=_bynk_${id}`,
  });
}

// ------------------------------------------------------------------- the entry

/** An error's class name: all a log line says of a handler's or the platform's fault. */
function errorName(e: unknown): string {
  const name = (e as { name?: unknown } | null)?.name;
  return typeof name === "string" && /^[A-Za-z][A-Za-z0-9_]{0,63}$/.test(name) ? name : "Error";
}

/**
 * The error a fault is reported as: the thrown error's class and stack frames under a
 * fixed message. The thrown message is left out, because a handler can build it from the
 * mail (ADR 0805 G). The stack's own copy of it is cut away first, so a message with a line
 * shaped like a frame is not taken for one; a stack that does not hold it yields no frames.
 */
function reportable(e: unknown, message: string): Error {
  const fault = new Error(message);
  fault.name = errorName(e);
  let frames: string[] = [];
  if (e instanceof Error && typeof e.stack === "string") {
    const text = String(e.message);
    const at = e.stack.indexOf(text);
    if (at >= 0) {
      frames = e.stack
        .slice(at + text.length)
        .split("\n")
        .filter((line) => /^\s+at .*:\d+:\d+\)?$/.test(line));
    }
  }
  fault.stack = [`${fault.name}: ${message}`, ...frames].join("\n");
  return fault;
}

/** The longest rejection text sent: SMTP lines are short, and a reason is one line. */
export const EMAIL_MAX_REJECT_REASON = 200;

/**
 * A handler's `Reject` reason as the SMTP rejection text: one line, no control
 * characters (a reason built from the message, such as its subject, could carry a
 * line break), capped, and never empty.
 */
export function rejectReason(reason: string): string {
  const line = oneLine(String(reason)).replace(/ {2,}/g, " ").slice(0, EMAIL_MAX_REJECT_REASON).trim();
  return line === "" ? EMAIL_REJECT_FAULT : line;
}

const VERDICT_TAGS = new Set(["Accept", "Reject", "Forward", "Reply", "Route"]);

/** The most destinations one `Route` forwards to (#3887): more is a handler fault. */
export const EMAIL_MAX_ROUTE_FORWARDS = 20;

/** A `tag` header name: `X-` (or `x-`, names are case-insensitive) and letters, digits and `-`, the only headers `forward()` keeps. */
const TAG_NAME = /^[Xx]-[A-Za-z0-9-]*$/;

/**
 * The destinations of a `Route`, de-duplicated without regard to case (the first spelling stays),
 * or a fault if the handler gave more than [`EMAIL_MAX_ROUTE_FORWARDS`] distinct ones.
 */
export function routeDestinations(actions: EmailActions): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const to of actions.forward) {
    const key = String(to).toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(String(to));
  }
  if (out.length > EMAIL_MAX_ROUTE_FORWARDS) throw new RangeError("too many destinations");
  return out;
}

/** The tags `forward()` may carry, and the names of those it dropped (a bad name, or a value with a line break or one `Headers` refuses). */
export function routeTags(tag: ReadonlyMap<string, string>): { readonly headers: Headers; readonly dropped: string[] } {
  const headers = new Headers();
  const dropped: string[] = [];
  for (const [name, value] of tag) {
    if (TAG_NAME.test(name) && !/[\r\n]/.test(value)) {
      try {
        headers.set(name, value);
        continue;
      } catch {
        // #3887: a value `Headers` refuses (a NUL, a character outside Latin-1) is dropped like any other bad tag.
      }
    }
    dropped.push(oneLine(String(name)).slice(0, 64));
  }
  return { headers, dropped };
}

/**
 * A `Route` (#3887): the reply first, then each destination, de-duplicated. A refusal is logged by
 * its class name and the rest still run. The message is rejected, with the reason of the first
 * refusal, only when every action was refused; if any succeeded it is handled, because a forward
 * cannot be taken back. A route with nothing to do is `Accept`.
 */
async function applyRoute(
  message: InboundMessage,
  actions: EmailActions,
  mail: InboundEmail,
  makeReply: ReplyFactory,
  where: string,
  log: EmailLog,
): Promise<void> {
  const destinations = routeDestinations(actions);
  const { headers, dropped } = routeTags(actions.tag);
  for (const name of dropped) log(`${where}: tag dropped (${name})`);
  let succeeded = 0;
  let firstRefusal: string | undefined;
  if (actions.reply.tag === "Some") {
    try {
      const rawReply = replyMime(mail, actions.reply.value, message.to);
      await message.reply(await makeReply(message.to, message.from, rawReply));
      succeeded++;
    } catch (e) {
      log(`${where}: reply refused (${errorName(e)})`);
      firstRefusal ??= EMAIL_REJECT_REPLY;
    }
  }
  for (const to of destinations) {
    try {
      await (hasTags(headers) ? message.forward(to, headers) : message.forward(to));
      succeeded++;
    } catch (e) {
      log(`${where}: forward refused (${errorName(e)})`);
      firstRefusal ??= EMAIL_REJECT_FORWARD;
    }
  }
  if (succeeded === 0 && firstRefusal !== undefined) message.setReject(firstRefusal);
}

function hasTags(headers: Headers): boolean {
  for (const _ of headers) return true;
  return false;
}

/**
 * A message the service could not process: forwarded to its fallback address, labelled with the
 * outcome, when it declares one (#3885), and otherwise, or if that forward is refused, rejected as
 * it always was. The header holds `handler-fault` or `unreadable` and nothing from the message.
 */
async function fallBack(
  message: InboundMessage,
  route: EmailRoute,
  outcome: "handler-fault" | "unreadable",
  reject: string,
  where: string,
  log: EmailLog,
): Promise<void> {
  if (route.fallback !== undefined) {
    try {
      await message.forward(route.fallback, new Headers({ [EMAIL_FALLBACK_HEADER]: outcome }));
      log(`${where}: ${outcome}, forwarded to the fallback`);
      return;
    } catch (e) {
      log(`${where}: fallback forward refused (${errorName(e)})`);
    }
  }
  message.setReject(reject);
}

/**
 * What the Worker's `email()` export runs. Every outcome is decided here: a
 * message is `setReject`ed, forwarded, replied to or accepted, and nothing
 * escapes as a throw, because the platform's behaviour on a throw is
 * undocumented (ADR 0805 G). Logs carry no part of the message, and neither does
 * the exception a fault is reported as.
 */
export async function handleEmail(
  message: InboundMessage,
  routes: readonly EmailRoute[] | (() => readonly EmailRoute[]),
  makeReply: ReplyFactory = platformReply,
  log: EmailLog = defaultLog,
  report: EmailFaultReport = () => {},
): Promise<void> {
  // A thunk, so building the routes (the Worker's composition) is inside the same
  // guard as everything else: nothing escapes as a throw.
  let table: readonly EmailRoute[];
  try {
    table = typeof routes === "function" ? routes() : routes;
  } catch (e) {
    log(`email: setting up the routes failed (${errorName(e)})`);
    report(reportable(e, "email: setting up the routes failed"));
    message.setReject(EMAIL_REJECT_FAULT);
    return;
  }
  const route = pickRoute(table, message.to);
  if (route === undefined) {
    message.setReject(EMAIL_REJECT_UNKNOWN_RECIPIENT);
    return;
  }
  const where = `email ${route.address}`;
  if (message.rawSize > EMAIL_MAX_RAW_BYTES) {
    log(`${where}: message over the size limit`);
    message.setReject(EMAIL_REJECT_TOO_LARGE);
    return;
  }
  let raw: Uint8Array | null;
  try {
    raw = await readRaw(message.raw, EMAIL_MAX_RAW_BYTES);
  } catch (e) {
    log(`${where}: reading the message failed (${errorName(e)})`);
    await fallBack(message, route, "unreadable", EMAIL_REJECT_UNPARSEABLE, where, log);
    return;
  }
  if (raw === null) {
    log(`${where}: message over the size limit`);
    message.setReject(EMAIL_REJECT_TOO_LARGE);
    return;
  }
  const parsed = await parseInbound({ from: message.from, to: message.to }, raw);
  if (!parsed.ok) {
    log(`${where}: parse failed (${parsed.code})`);
    await fallBack(message, route, "unreadable", parsed.reason, where, log);
    return;
  }
  // #3888: a `Sender` refinement (`actor Authenticated = Sender where Dmarc(DmarcPass)`)
  // lists the verdicts it admits; other mail is refused before the handler runs. Logged
  // by outcome only: the message is not a fault, so no `fallback` receives it.
  if (route.admits !== undefined && !route.admits.includes(parsed.dmarc.tag)) {
    log(`${where}: sender not authenticated`);
    message.setReject(EMAIL_REJECT_UNAUTHENTICATED);
    return;
  }
  let verdict: EmailVerdict;
  try {
    verdict = await route.handle(parsed.mail, { address: message.from, dmarc: parsed.dmarc });
    if (verdict === null || typeof verdict !== "object" || !VERDICT_TAGS.has(verdict.tag)) {
      throw new TypeError("not an EmailVerdict");
    }
    // #3887: a `Route` with too many destinations is a handler fault, settled as any other.
    if (verdict.tag === "Route") routeDestinations(verdict.actions);
  } catch (e) {
    log(`${where}: handler faulted (${errorName(e)})`);
    report(reportable(e, `${where}: handler faulted`));
    await fallBack(message, route, "handler-fault", EMAIL_REJECT_FAULT, where, log);
    return;
  }
  switch (verdict.tag) {
    case "Accept":
      return;
    case "Reject":
      message.setReject(rejectReason(verdict.reason));
      return;
    case "Forward":
      try {
        await message.forward(verdict.to);
      } catch (e) {
        log(`${where}: forward refused (${errorName(e)})`);
        message.setReject(EMAIL_REJECT_FORWARD);
      }
      return;
    case "Reply":
      try {
        const rawReply = replyMime(parsed.mail, verdict.message, message.to);
        await message.reply(await makeReply(message.to, message.from, rawReply));
      } catch (e) {
        log(`${where}: reply refused (${errorName(e)})`);
        message.setReject(EMAIL_REJECT_REPLY);
      }
      return;
    case "Route":
      await applyRoute(message, verdict.actions, parsed.mail, makeReply, where, log);
      return;
  }
}

// #1653: the `__` aliases emitted code imports.
export { dmarcVerdictOf as __dmarcVerdictOf, handleEmail as __handleEmail };
export type { InboundMessage as __InboundMessage, SenderIdentity as __SenderIdentity };
