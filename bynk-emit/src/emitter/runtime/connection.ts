// v0.102 (real-time track slice 2): the runtime contract for a held
// `Connection[F]`. A `Connection<F>` is a typed handle to a long-lived channel;
// `send` writes a server→client frame, `close` ends the connection. The
// concrete implementations — a capture-and-inspect `TestConnection` for the
// bundle/test target and the hibernatable-WebSocket binding for Workers — arrive
// with the `from WebSocket` protocol (slice 3); the language emits against this
// interface, and the linearity discipline (§2.9) governs ownership at the type
// level.
import { Some, None, type Option } from "./result.ts";
import type { DurableObjectState } from "./storage.ts";

export interface Connection<F> {
  send(frame: F): Promise<void>;
  close(code?: number, reason?: string): Promise<void>;
}

// #3902: the close code and reason a `close(code?, reason?)` carries. An application code is `1000` or
// `3000`–`4999` (RFC 6455 reserves the rest, and `1004`, `1005`, `1006` and `1015` are never sent). A
// literal outside that is a compile error, so one reaching here was computed: it faults. A computed
// reason is cut to the protocol's 123 bytes of UTF-8 on a character boundary.
const CLOSE_REASON_MAX_BYTES = 123;

export function closeArguments(code?: number, reason?: string): { code?: number; reason?: string } {
  if (code === undefined) {
    return {};
  }
  if (!Number.isInteger(code) || (code !== 1000 && (code < 3000 || code > 4999))) {
    throw new Error(`Connection.close: ${code} is not a close code an application may send (1000, or 3000 to 4999)`);
  }
  if (reason === undefined) {
    return { code };
  }
  const encoder = new TextEncoder();
  if (encoder.encode(reason).length <= CLOSE_REASON_MAX_BYTES) {
    return { code, reason };
  }
  let cut = "";
  let bytes = 0;
  for (const ch of reason) {
    const n = encoder.encode(ch).length;
    if (bytes + n > CLOSE_REASON_MAX_BYTES) break;
    cut += ch;
    bytes += n;
  }
  return { code, reason: cut };
}

// #3905: the size of a frame the server sends, in bytes: a `Bytes` frame as it is, any other frame as
// the UTF-8 of its JSON. A frame over the service's `maxFrame` faults the send, so a server bug cannot
// push oversized frames at clients.
const frameEncoder = new TextEncoder();

// #4549: how a service's `out` frame becomes its wire value. The serialisation codec of the frame type, the
// one `in` frames are decoded with (and the HTTP side uses), so an `Option`, a `Decimal`, an `Instant` or a sum
// goes out as the codec writes it, never as the runtime's own shape. A socket holds no function, so its
// attachment records the service's name (`svc`) and the module that hosts the sockets registers the encoder
// under that name when it loads. A socket accepted before this has no `svc` and is sent as it always was,
// until it reconnects. One that names a service no encoder is registered for faults.
const frameEncoders = new Map<string, (frame: never) => unknown>();

export function registerFrameEncoder<F>(service: string, encode: (frame: F) => unknown): void {
  frameEncoders.set(service, encode as (frame: never) => unknown);
}

function encodedFrame(frame: unknown, service: string | undefined): unknown {
  if (service === undefined) return frame;
  const encode = frameEncoders.get(service);
  // A socket that names its service was accepted by a module that registers the encoder, so a missing one is an
  // emitter bug; sending the runtime shape would break the wire form without a trace, so the send faults.
  if (encode === undefined) throw new Error(`Connection.send: no frame encoder is registered for the service ${service}`);
  return (encode as (frame: unknown) => unknown)(frame);
}

function outboundFrame(frame: unknown, binary?: boolean): { data: string | Uint8Array; size: number } {
  if (frame instanceof Uint8Array && binary !== false) return { data: frame, size: frame.byteLength };
  const data = JSON.stringify(frame);
  return { data, size: frameEncoder.encode(data).byteLength };
}

function checkOutboundFrame(frame: unknown, maxFrame: number): { data: string | Uint8Array } {
  const out = outboundFrame(frame);
  if (out.size > maxFrame) {
    throw new Error(`Connection.send: a frame of ${out.size} bytes is over the service's maxFrame of ${maxFrame}`);
  }
  return out;
}

// Whether an inbound text frame is over `max` bytes of UTF-8. A UTF-16 unit is at least one byte and at
// most three, so the length alone decides all but a narrow band, and only that band is encoded.
function textExceeds(text: string, max: number): boolean {
  if (text.length > max) return true;
  if (text.length * 3 <= max) return false;
  return frameEncoder.encode(text).byteLength > max;
}

// #3905: the first thing an inbound frame meets, before it is decoded or parsed. A frame over `maxFrame`
// closes the socket with `1009` (as Cloudflare does for its own 32 MiB limit), logging its size and
// nothing of its content. A frame of the wrong kind closes with `1003`: a text frame to a `Bytes`
// service, a binary one to a JSON service, which no longer reads it as UTF-8. Returns whether the frame
// may go on.
export function webSocketAdmit(
  ws: { close(code?: number, reason?: string): void },
  message: string | ArrayBuffer,
  maxFrame: number,
  binary: boolean,
): boolean {
  const text = typeof message === "string";
  if (text ? textExceeds(message, maxFrame) : message.byteLength > maxFrame) {
    const size = text ? frameEncoder.encode(message).byteLength : message.byteLength;
    console.error(`bynk: a websocket frame of ${size} bytes is over maxFrame ${maxFrame}`);
    ws.close(1009, "message too large");
    return false;
  }
  if (binary && text) {
    ws.close(1003, "text frame not accepted");
    return false;
  }
  if (!binary && !text) {
    ws.close(1003, "binary frame not accepted");
    return false;
  }
  return true;
}

// v0.103: the bundle/test realisation of a `Connection[F]` — a capture-and-inspect
// channel. The runtime-managed lifecycle in production becomes an inspectable
// record in tests (design notes §20): `sent` holds every frame `send`-given, and
// `closed` records disposal. A test drives an `on open` handler with a
// `TestConnection` and asserts what the agent sent.
export class TestConnection<F> implements Connection<F> {
  readonly sent: F[] = [];
  // #5201: `closed` is the server closing the connection, which `closed()`, `closeCode()` and `closeReason()` read.
  // A connection whose client has gone away (`svc.close(tc)`) is released rather than closed: what follows (an agent
  // removing the held connection, which closes it) completes the close handshake and is no server close, as at
  // `system`, where the platform answers the client's close frame the same way whether or not the connection is
  // dropped. Sends on it fail either way.
  closed = false;
  private disposed = false;
  private clientGone = false;
  // #3902: the code and reason the server closed with, when it gave them.
  closeCode: number | undefined = undefined;
  closeReason: string | undefined = undefined;
  // #3901: at `system`, the status the Worker refused the upgrade with (`401`, `403`, `400`); never set below it.
  refused: number | undefined = undefined;

  // #3905: the service's `maxFrame`, handed over by `svc.open(tc, …)`; a frame over it faults the send.
  maxFrame: number | undefined = undefined;
  // #4549: the frame type's codec, handed over by `svc.open(tc, …)`. `sent` keeps the frame as the handler
  // wrote it; the codec is run so the size check sees what goes on the wire, and so a frame the codec cannot
  // write faults in a test as it would on the platform.
  encode: ((frame: F) => unknown) | undefined = undefined;

  async send(frame: F): Promise<void> {
    if (this.closed || this.disposed) throw new Error("send on a closed TestConnection");
    const wire = this.encode === undefined ? frame : this.encode(frame);
    if (this.maxFrame !== undefined) checkOutboundFrame(wire, this.maxFrame);
    this.sent.push(frame);
  }

  async close(code?: number, reason?: string): Promise<void> {
    // The arguments are checked first, as `WorkersConnection.close` checks them, so a code an application may not send
    // faults whether or not the client already went away.
    const given = closeArguments(code, reason);
    if (this.clientGone) {
      // The client already went away: this closes nothing the client did not close, so it is not the server closing.
      this.disposed = true;
      return;
    }
    this.closed = true;
    this.closeCode = given.code;
    this.closeReason = given.reason;
  }

  /** The code the server closed with, as `Option[Int]`: `None` before a close, or when it gave none. */
  closeCodeOption(): Option<number> {
    return this.closeCode === undefined ? None : Some(this.closeCode);
  }

  /** The reason the server closed with, as `Option[String]`. */
  closeReasonOption(): Option<string> {
    return this.closeReason === undefined ? None : Some(this.closeReason);
  }

  /** The status the upgrade was refused with, as `Option[Int]`: `None` when it was not refused. */
  refusedWithOption(): Option<number> {
    return this.refused === undefined ? None : Some(this.refused);
  }

  // #3051: what a case's `svc.open(tc, …)` records so a later `svc.message(tc, …)`
  // / `svc.close(tc)` recover the route values and the principal from the
  // connection, as the platform recovers them from the socket attachment.
  private routeValues: unknown[] | undefined = undefined;
  private depsValue: unknown = undefined;
  private minted = false;

  /** Record `open`'s route values and `deps`; one socket is opened once, and not once it was handed out. */
  remember(route: unknown[], deps: unknown, maxFrame?: number, encode?: (frame: F) => unknown): void {
    if (this.routeValues !== undefined || this.minted) {
      throw new Error("TestConnection: this connection was already opened or handed to an agent — build a new TestConnection");
    }
    this.routeValues = route;
    this.depsValue = deps;
    this.maxFrame = maxFrame;
    this.encode = encode;
  }

  /** `svc.close(tc)`: the client went away, so a close that follows releases the connection and is no server close. */
  clientClosing(): void {
    this.clientGone = true;
  }

  /** The route values and `deps` from `open`; a case that skipped `open` fails. */
  opened(): { route: unknown[]; deps: unknown } {
    if (this.routeValues === undefined) {
      throw new Error("TestConnection: `message`/`close` before `open` — call the service's `open` first");
    }
    return { route: this.routeValues, deps: this.depsValue };
  }

  /** The owned `Connection` an agent receives; one socket has one owner. */
  mint(): Connection<F> {
    if (this.minted || this.routeValues !== undefined) {
      throw new Error("TestConnection: this connection was already handed out or opened — one socket has one owner");
    }
    this.minted = true;
    return this;
  }
}

// v0.104/v0.105 (real-time track slice 3b): the Cloudflare Workers realisation of
// a `Connection[F]`, wrapping a server-side `WebSocket` accepted in a Durable
// Object. A frame is sent as JSON; `close` ends the socket. The `connId` is the
// hibernation tag the socket was accepted under (slice 3b-ii): a stored connection
// persists this id, and `resolveConnection` re-presents the live socket by it
// after the DO wakes — so the held value survives eviction (§2.9.6).
interface SendSocket {
  send(data: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
  deserializeAttachment?(): unknown;
}

export class WorkersConnection<F> implements Connection<F> {
  // Explicit fields + assignment, not constructor parameter properties — Node's
  // `--experimental-strip-types` (the `--inspect` debug path runs the emitted `.ts`
  // directly) rejects parameter properties, which are not erasable.
  private readonly ws: SendSocket;
  readonly connId: string;

  constructor(ws: SendSocket, connId: string) {
    this.ws = ws;
    this.connId = connId;
  }

  // A `Bytes` frame goes out as a binary message, any other frame as JSON text. A frame over the
  // service's `maxFrame`, which the upgrade wrote into the socket's attachment so it is known after any
  // wake, faults the send (#3905). A socket accepted before that has no ceiling recorded.
  async send(frame: F): Promise<void> {
    const attachment = this.ws.deserializeAttachment?.() as
      | { max?: number; bin?: boolean; svc?: string }
      | null
      | undefined;
    const max = attachment?.max;
    // `bin` is the `out: Bytes` service the upgrade recorded: its frames go out as binary messages, and any
    // other service's as JSON, whatever the frame's representation, as the inbound side decides by type. A
    // JSON frame is written by its type's codec (#4549), found by the service's name in the attachment.
    const out = outboundFrame(attachment?.bin === true ? frame : encodedFrame(frame, attachment?.svc), attachment?.bin === true);
    if (max !== undefined && out.size > max) {
      throw new Error(`Connection.send: a frame of ${out.size} bytes is over the service's maxFrame of ${max}`);
    }
    this.ws.send(out.data);
  }

  async close(code?: number, reason?: string): Promise<void> {
    const given = closeArguments(code, reason);
    if (given.code === undefined) {
      this.ws.close();
    } else if (given.reason === undefined) {
      this.ws.close(given.code);
    } else {
      this.ws.close(given.code, given.reason);
    }
  }
}

// v0.105 (slice 3b-ii): the connection id a held `Connection` persists. The stored
// value is this string, not the live socket (which cannot be serialised); the
// socket is re-resolved per access via `resolveConnection`.
export function connIdOf(conn: Connection<unknown>): string {
  return (conn as WorkersConnection<unknown>).connId;
}

// v0.104 (real-time track slice 3b): the minimal structural surface of a
// Cloudflare server-side `WebSocket`, so emitted Worker code type-checks under
// `tsc --strict` without depending on `@cloudflare/workers-types`. The real
// runtime object is richer but compatible.
export interface WorkersWebSocket {
  accept(): void;
  send(data: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
  // v0.105 (slice 3b-ii): hibernation attachment — small per-socket data the
  // platform preserves across hibernation (the connId, so a waking dispatch can
  // recover it without loading durable state).
  serializeAttachment(value: unknown): void;
  deserializeAttachment(): unknown;
}

// v0.105 (slice 3b-ii): the Durable Object's hibernatable-WebSocket surface.
// `acceptWebSocket(ws, tags)` accepts a server socket so it survives the DO's
// hibernation (unlike `ws.accept()`); `getWebSockets(tag)` re-presents the
// accepted sockets (by tag) when the DO wakes. Narrowly typed and reached by a
// cast so the shared `DurableObjectState` (and the bundle `makeTestState`) need
// not carry the API.
interface HibernatableState {
  acceptWebSocket(ws: WorkersWebSocket, tags?: string[]): void;
  getWebSockets(tag?: string): WorkersWebSocket[];
}

// Accept a server socket into the DO under a fresh connection id (the hibernation
// tag), attach the id for wake-time recovery, and wrap it. The returned
// `WorkersConnection` carries the connId a held store persists.
export function acceptHibernatableConnection<F>(
  state: DurableObjectState,
  server: WorkersWebSocket,
  // v0.106 (slice 3b-iii): when the service has an inbound/close handler, the
  // sender identity + route args are attached too, so a waking `webSocketMessage`/
  // `webSocketClose` recovers them (the `on open` already authenticated the actor).
  meta?: Record<string, unknown>,
): WorkersConnection<F> {
  const connId = crypto.randomUUID();
  (state as unknown as HibernatableState).acceptWebSocket(server, [connId]);
  server.serializeAttachment(meta === undefined ? { connId } : { connId, ...meta });
  return new WorkersConnection<F>(server, connId);
}

// Re-present the live socket a stored connId names, re-wrapped as a
// `WorkersConnection`. `None` when the platform has no such socket — a connection
// that has since closed (normal lifecycle, not corruption).
export function resolveConnection<F>(
  state: DurableObjectState,
  connId: string,
): Option<WorkersConnection<F>> {
  const sockets = (state as unknown as HibernatableState).getWebSockets(connId);
  const ws = sockets[0];
  return ws === undefined ? None : Some(new WorkersConnection<F>(ws, connId));
}

export interface WorkersWebSocketPair {
  client: WorkersWebSocket;
  server: WorkersWebSocket;
}

// Construct a Cloudflare `WebSocketPair` (a Workers runtime global), returned as
// a named `{ client, server }` pair. The pair is index-shaped at runtime
// (`pair[0]` = client, `pair[1]` = server); this normalises it and keeps the
// global access in one place so emitted code stays free of ambient declarations.
export function newWebSocketPair(): WorkersWebSocketPair {
  const Ctor = (globalThis as { WebSocketPair?: new () => { 0: WorkersWebSocket; 1: WorkersWebSocket } })
    .WebSocketPair;
  if (Ctor === undefined) {
    throw new Error("WebSocketPair is not available in this runtime");
  }
  const pair = new Ctor();
  return { client: pair[0], server: pair[1] };
}

// Build the `101 Switching Protocols` response that hands the client end of an
// accepted `WebSocketPair` back to the caller — the Cloudflare upgrade
// completion. `webSocket` is a Workers-specific `ResponseInit` extension.
//
// `protocol` is the subprotocol the response selects (#3900). A browser that offered subprotocols
// fails the connection when the response selects none, so a Bearer upgrade selects `bynk.bearer`.
// An upgrade that offered none is answered with none (the response is built as before).
export function webSocketUpgradeResponse(client: WorkersWebSocket, protocol?: string): Response {
  const init: ResponseInit & { webSocket: WorkersWebSocket } = { status: 101, webSocket: client };
  if (protocol !== undefined) {
    init.headers = { "Sec-WebSocket-Protocol": protocol };
  }
  return new Response(null, init);
}

// #3900: the subprotocol a Bearer WebSocket handshake selects. A browser cannot set a header on the
// upgrade, so it offers `new WebSocket(url, ["bynk.bearer", token])`: the marker, then the token. The
// response selects the marker only, so the credential is never echoed in a response header, where
// proxies and logs may record it.
export const BEARER_SUBPROTOCOL = "bynk.bearer";
// #3904: an `Oidc` upgrade offers its provider's token the same way, after this marker.
export const OIDC_SUBPROTOCOL = "bynk.oidc";

// What a Bearer upgrade's `Sec-WebSocket-Protocol` offers: no token (`Absent`), a token after the
// marker (`Token`), or subprotocols without the marker (`Legacy`: the old `[token]` form, which only
// clients that do not enforce the standard could use).
export type WebSocketBearerOffer =
  | { readonly tag: "Absent" }
  | { readonly tag: "Legacy" }
  | { readonly tag: "Token"; readonly token: string };

export function webSocketBearerOffer(
  offered: string | null,
  marker: string = BEARER_SUBPROTOCOL,
): WebSocketBearerOffer {
  if (offered === null) {
    return { tag: "Absent" };
  }
  const protocols = offered
    .split(",")
    .map((p) => p.trim())
    .filter((p) => p !== "");
  const at = protocols.indexOf(marker);
  if (at === -1) {
    return protocols.length === 0 ? { tag: "Absent" } : { tag: "Legacy" };
  }
  const token = protocols[at + 1];
  return token === undefined ? { tag: "Absent" } : { tag: "Token", token };
}

// #3904: whether a cookie-authenticated upgrade came from a page the service trusts. A browser sends
// the cookie on a cross-site upgrade and a WebSocket is not bound by the same-origin policy, so
// `Origin` must be exactly one of the service's `cors` origins (scheme, host and port). A missing
// `Origin`, `null` or `*` never qualifies, and `Sec-Fetch-Site` is not consulted: it is not enough.
export function webSocketOriginAllowed(origin: string | null, allowed: readonly string[]): boolean {
  if (origin === null || origin === "null" || origin === "*") return false;
  return allowed.some((o) => o === origin && o !== "*" && o !== "null");
}

// The subprotocol the 101 selects: the marker when the client offered it, else none.
export function webSocketBearerProtocol(
  offered: string | null,
  marker: string = BEARER_SUBPROTOCOL,
): string | undefined {
  const marked = (offered ?? "").split(",").some((p) => p.trim() === marker);
  return marked ? marker : undefined;
}

// The refusal of the old single-element `[token]` form: `400`, and a fixed message naming the form
// that works (a `401` would hide the cause). It never echoes what the client sent.
export function webSocketBearerRefusal(marker: string = BEARER_SUBPROTOCOL): Response {
  return new Response(`Offer the subprotocols ["${marker}", <token>]`, { status: 400 });
}

// #3902/#4491: what the Durable Object's `webSocketClose`, `webSocketError` and expiry check run. A close
// frame whose code can be echoed gets the platform's recommended reply, `close(code, reason)`; one that
// cannot (`1004`, `1005`, `1006`, `1015`, or anything outside `1000`–`4999`; an abnormal disconnection
// has no frame to acknowledge) gets `close()` with no arguments. The close is sent before the service's
// `on close` runs, because the release `on close` performs closes a held connection with no code. It is
// harmless where the platform has already replied (`web_socket_auto_reply_to_close`): a closed socket's
// `close` is ignored, and a throw is swallowed here.
export interface WsCloseInfo {
  code: number;
  reason: string;
  clean: boolean;
}

interface WsClosingSocket {
  serializeAttachment(value: unknown): void;
  close(code?: number, reason?: string): void;
}

const UNSENDABLE_CLOSE_CODES: ReadonlySet<number> = new Set([1004, 1005, 1006, 1015]);

function echoable(code: number): boolean {
  return Number.isInteger(code) && code >= 1000 && code <= 4999 && !UNSENDABLE_CLOSE_CODES.has(code);
}

function completeClose(ws: WsClosingSocket, info: WsCloseInfo, reply: "echo" | "error"): void {
  try {
    if (reply === "error") {
      ws.close(1011, "error");
    } else if (echoable(info.code)) {
      ws.close(info.code, info.reason);
    } else {
      ws.close();
    }
  } catch {
    // Already closed: nothing left to acknowledge.
  }
}

/** End the connection with `info`'s close code, then run `run(info)` once for this socket. The close goes
 * out first: the release `on close` performs (removing a held connection) closes the socket with no
 * code, which would otherwise reach the client in place of this one, and sending first also means the
 * close completes whether or not the handler faults. The attachment is marked closed before the handler
 * runs, so a later `webSocketClose` for the same socket sends nothing new and does not run it again. */
export async function webSocketClosing(
  ws: WsClosingSocket,
  attachment: unknown,
  info: WsCloseInfo,
  run: (info: WsCloseInfo) => Promise<void>,
  reply: "echo" | "error" = "echo",
): Promise<void> {
  const state = (attachment ?? {}) as { closed?: boolean };
  completeClose(ws, info, reply);
  if (state.closed !== true) {
    ws.serializeAttachment({ ...state, closed: true });
    await run(info);
  }
}

/** A non-disconnection error: log its class name (never a frame), then close with `1011` and run `on
 * close` with `{ code: 1011, reason: "error", clean: false }`. */
export async function webSocketErrored(
  ws: WsClosingSocket,
  attachment: unknown,
  error: unknown,
  run: (info: WsCloseInfo) => Promise<void>,
): Promise<void> {
  const name = error instanceof Error ? error.constructor.name : typeof error;
  console.error(`websocket error: ${name}`);
  await webSocketClosing(ws, attachment, { code: 1011, reason: "error", clean: false }, run, "error");
}

// #3903: whether the credential a connection was opened with has expired. The upgrade records the
// token's `exp` (seconds since the epoch) in the socket's attachment; a frame arriving after it closes
// the connection, so a connection cannot outlive its token's expiry (a hibernating connection can live
// for days). Only the expiry is re-checked: a revoked token, or one signed with a secret that has since
// been rotated, keeps acting until its own `exp`, which is why WebSocket tokens should be short-lived.
// Checked per frame, not by a timer: an idle expired connection can do nothing, and a timer would wake
// hibernating objects only to close it. The bound is the HTTP Bearer check's, `exp < now` with `now` in
// whole seconds as `verifyBearerJwtHs256` reads it, so a connection is never closed sooner than an HTTP
// request with the same token would be refused. A connection with no `exp` (a `None` upgrade, or one
// accepted before this was recorded) never expires.
export function webSocketAuthExpired(attachment: unknown, nowSeconds: number = Math.floor(Date.now() / 1000)): boolean {
  const exp = (attachment as { exp?: unknown } | null)?.exp;
  return typeof exp === "number" && exp < nowSeconds;
}

// #1653: the `__` aliases emitted code imports.
export { WorkersConnection as __WorkersConnection, acceptHibernatableConnection as __acceptHibernatableConnection, connIdOf as __connIdOf, newWebSocketPair as __newWebSocketPair, registerFrameEncoder as __registerFrameEncoder, resolveConnection as __resolveConnection, webSocketAdmit as __webSocketAdmit, webSocketAuthExpired as __webSocketAuthExpired, webSocketBearerOffer as __webSocketBearerOffer, webSocketBearerProtocol as __webSocketBearerProtocol, webSocketBearerRefusal as __webSocketBearerRefusal, webSocketOriginAllowed as __webSocketOriginAllowed, webSocketClosing as __webSocketClosing, webSocketErrored as __webSocketErrored, webSocketUpgradeResponse as __webSocketUpgradeResponse };
