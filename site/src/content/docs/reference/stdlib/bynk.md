---
title: bynk
description: The API and the Bynk source of the first-party `bynk` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the adapter `bynk`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `Secret`

```bynk,ignore
type Secret = opaque String
```

A secret read from the platform's secret store. It cannot leak by accident: it
has no string form (it cannot be interpolated), is not `Eq` or a `Key`
(comparing two is variable-time; use `matches`), and is not `Codable`, so it is
never stored, sent, encoded or returned across a boundary
(`bynk.types.secret_at_boundary`). `reveal()` is the one explicit way to the
text, and `matches(candidate)` the constant-time comparison.

### `Authorization`

```bynk,ignore
type Authorization = opaque String
```

The credential of a request's `Authorization` header: `token.bearer()` for
`Bearer <token>` and `password.basic(user)` for `Basic <user:password>`,
made from a `Secret`. It carries the secret without ever being text: it has
no string form, is not `Eq`, a `Key` or `Codable`, and cannot be stored or
sent (`bynk.types.secret_at_boundary`), and it has no reader of its own,
because `Fetch` is the only place it is revealed. It is set on a request as
`authorization: Some(token.bearer())`.

### `ApiKeyValue`

```bynk,ignore
type ApiKeyValue = opaque String
```

An API key, as an `ApiKey` actor's `mint` answers it: the one time the key is
shown. Like a `Secret` it cannot leak by accident: it has no string form, is
not `Eq`, a `Key` or `Codable`, and cannot be stored or sent
(`bynk.types.secret_at_boundary`). Its one way out is a handler returning the
`ApiKeySecret` that `mint` answered, which encodes it on the wire as the key
string. Anywhere else it renders as `<secret>`.

### `ApiKeyId`

```bynk,ignore
type ApiKeyId = String where Matches("[a-z][a-z0-9]{1,15}_[0-9A-Za-z]{33}")
```

An API key's public id, `<prefix>_<33 base62 characters>`: it names the key
without being it, so it is safe to log, to show in a console and to pass to
`revoke`.

### `ApiKeyLabel`

```bynk,ignore
type ApiKeyLabel = String where Matches("[^\\x00-\\x1F\\x7F]{1,64}")
```

A key's label, shown beside its id: 1 to 64 characters, none of them a
control character.

### `ApiKeySecret`

```bynk,ignore
type ApiKeySecret = {
	id: ApiKeyId,
	key: ApiKeyValue,
	label: ApiKeyLabel,
	created: Instant,
	expires: Option[Instant],
}
```

A key an `ApiKey` actor's `mint` has just made. `key` is the key itself,
shown this once: the service stores only a peppered hash of it. `id` names it
from now on. `expires` is when it stops working (the actor's `ttl` after
`created`), or `None` when the actor has no `ttl`.

### `ApiKeyInfo`

```bynk,ignore
type ApiKeyInfo = {
	id: ApiKeyId,
	label: ApiKeyLabel,
	created: Instant,
	expires: Option[Instant],
	lastUsed: Option[Instant],
	pepper: ApiKeyPepper,
	pepperAsOf: Instant,
}
```

One of an identity's keys, as an `ApiKey` actor's `list` answers it: never the
key itself or its hash. `id` names it, for `revoke`. `expires` is `None` when
the actor has no `ttl`. `lastUsed` is when it was last admitted, to the hour,
or `None` if it never was. `pepper` says which pepper it is hashed under, as
of `pepperAsOf`: the time of the call in a service handler, which holds the
pepper, and in an agent's handler, which does not, when the key store last
saw the live peppers (its last mint, sweep or admitted key). During a
rotation an agent's view can lag; a service handler's is current.

### `ApiKeyPepper`

```bynk,ignore
type ApiKeyPepper = enum {
	Current,
	Previous,
	Retired,
}
```

Which pepper a listed key is hashed under. `Current`: the actor's `secret`.
`Previous`: the pepper being rotated out, so the key stops working when
`previous` is dropped, unless it is used before then (a key admitted under
`previous` is re-hashed under `secret`). `Retired`: neither, so the key is
refused, and `mint` or `sweep` removes it.

### `ApiKeySweep`

```bynk,ignore
type ApiKeySweep = {
	expired: Int,
	retired: Int,
	previous: Int,
}
```

What an `ApiKey` actor's `sweep` did for one identity: how many expired keys
it removed, how many keys under neither pepper (`Retired`) it removed, and how
many keys are still under `previous`, which dropping it now would end.

### `TooManyKeys`

```bynk,ignore
type TooManyKeys = {
	limit: Int,
}
```

The refusal of `mint` when the identity already holds the most live keys it
may (`limit`, 100).

### `Uuid`

```bynk,ignore
type Uuid = String where Matches("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
```

A UUID in canonical 8-4-4-4-12 lowercase-hex form.

### `CronSchedule`

```bynk,ignore
type CronSchedule = String where Cron
```

A valid Cloudflare cron schedule: five fields (minute hour day-of-month month
day-of-week) separated by exactly one space, run in UTC. A literal is checked
at compile time; `CronSchedule.of`, decoding and a boundary check at run time.

### `Method`

```bynk,ignore
type Method = enum {
	Get,
	Post,
	Put,
	Delete,
	Patch,
	Head,
	Options,
}
```

An HTTP request method. A `Head` response's `body` is `""`.

### `FetchError`

```bynk,ignore
type FetchError = enum {
	Network,
	Timeout,
	InvalidHeader,
	InvalidBody,
}
```

Why an outbound `Fetch.send` failed: a network error, a timeout, a
request whose headers `Fetch.send` refused to send (`InvalidHeader`), or
one whose body it refused to send (`InvalidBody`). An
`InvalidHeader` request never reaches the network: its `headers` named
Content-Type or Authorization while the matching typed slot was `Some`,
named a header the platform owns (`host`, `content-length`, and the other
framing/hop-by-hop headers), named one header twice in different case, or
held a name or value that is not a legal HTTP header; or a typed slot
(`contentType`, `authorization`) held a value that is not a legal header
value — a secret with a stray newline, say. An `InvalidBody` request never
reaches the network either: a `Get` or `Head` carried a body, which HTTP
forbids, or `Fetch.sendBytes` was given a `Bytes` body while `req.body`
was also `Some`. Retrying cannot fix either.

### `Request`

```bynk,ignore
type Request = {
	method: Method,
	url: String,
	contentType: Option[String] = None,
	authorization: Option[Authorization] = None,
	headers: Map[String, String] = Map.empty(),
	body: Option[String] = None,
}
```

An outbound HTTP request, as passed to `Fetch.send`. `contentType` and
`authorization` are the typed slots for the two common headers; `headers`
carries any other (`User-Agent`, `Accept`, `If-None-Match`, …), and an empty
map (`Map.empty()`) sends none. Header names are case-insensitive. A
`headers` entry for Content-Type or Authorization is accepted only while the
matching typed slot is `None` — when both are given, `Fetch.send` returns
`Err(InvalidHeader)` rather than let one silently win. Names the platform
owns — `host`, `content-length`, `connection`, `keep-alive`, `te`,
`trailer`, `transfer-encoding`, `upgrade`, `expect` — are refused the same
way, as is a duplicate name differing only in case.

### `Redirect`

```bynk,ignore
type Redirect = enum {
	Follow,
	Manual,
}
```

What `Fetch.sendWith` does with a redirect: `Follow` it, as `send` does, or
return the `3xx` itself (`Manual`), `location` header included, so the
caller decides where to go.

### `FetchOptions`

```bynk,ignore
type FetchOptions = {
	timeout: Option[Duration] = None,
	redirect: Redirect = Redirect.Follow,
}
```

The options of a `Fetch.sendWith`. `timeout` bounds the whole exchange,
response body included, for `sendWith`, `receiveBytes` and `sendBytes`; for
`receiveStream` and `sendStream` it bounds the response head only, so a
streamed body may take as long as the platform allows. When it elapses the
result is `Err(Timeout)`. A
timeout of zero or less, or over 2,147,483,647 ms (about 24 days, the
longest a platform timer takes), faults the call, with nothing sent. `None` waits as
long as the platform does. Each field defaults to what `send` does, so
`FetchOptions {}` is `send`.

### `ParOptions`

```bynk,ignore
type ParOptions = {
	limit: Int,
}
```

The options of the bounded fan-out methods `parForEachWith`, `parTraverseWith`,
`parTraverseAllWith` and `parTraverseTryWith`. `limit` is the most steps in
flight at once: a whole number from 1 to 1000, with no default, so a call
always states it. A literal or constant outside that range is the error
`bynk.list.par_limit_range`; a computed one faults the call.

### `TimedOut`

```bynk,ignore
type TimedOut = {
	after: Duration,
}
```

Why an `e.within(d)` produced no value: the deadline `after` passed first.
The abandoned effect is **not** cancelled. It is handed to the platform's
`waitUntil` and may still complete after the handler has returned, so its
side effects (a write, a commit in another agent) can still happen. Use
`FetchOptions.timeout` when the work must actually stop.

### `CallOutcome`

```bynk,ignore
type CallOutcome[R] = enum {
	Handled(result: R),
	Rejected(reason: Refusal),
	Faulted,
	Unreachable(status: Option[Int]),
}
```

What a cross-context service call came to, as `<context>.<service>.outcome(args)`
yields it. The variants are grouped by whether the callee's handler ran:
`Handled` it ran and answered with `result`; `Rejected` it was refused before it
ran, for the `reason`; `Faulted` it ran and faulted (a faulting handler commits
nothing); `Unreachable` it is not known whether it ran, with the HTTP `status`
when there was a response. Only `.outcome(…)` and a test `stub` make one.

### `CallOutcome.handled`

```bynk,ignore
fn CallOutcome.handled(self) -> Result[R, CallFailure]
```

`Handled(r)` becomes `Ok(r)`; any other case becomes `Err` of the matching
`CallFailure`, so `outcome(…).handled()?` propagates a failed call with `?`
and `embeds`.

### `CallFailure`

```bynk,ignore
type CallFailure = enum {
	Rejected(reason: Refusal),
	Faulted,
	Unreachable(status: Option[Int]),
}
```

Why a call did not come to `Handled`: `CallOutcome[R]` without its `Handled`
case, as `outcome(…).handled()` yields it in the `Err` of a `Result`. An
ordinary sum, so `embeds` can wrap it into a caller's own error type.

### `Refusal`

```bynk,ignore
type Refusal = enum {
	TooLarge,
	NotAuthenticated,
	UnsupportedWire,
	NoSuchService,
	NotAdmitted,
	StaleContract,
	Undecodable,
}
```

Why the callee refused a call before its handler ran, one case per check the
wire makes: `TooLarge` (413), `NotAuthenticated` (401), `UnsupportedWire`
(400), `NoSuchService` (404), `NotAdmitted` (403), `StaleContract` (409) and
`Undecodable` (400, a body that is not the service's arguments).

### `LogLevel`

```bynk,ignore
type LogLevel = enum {
	Debug,
	Info,
	Warn,
	Error,
}
```

The level of a `Logger.log` record.

### `Response`

```bynk,ignore
type Response = {
	status: Int,
	headers: Map[String, String],
	body: String,
	setCookies: List[String] = [],
}
```

An HTTP response: a status code, its headers, and a body. `headers` keys
are lowercased (`res.headers.get("etag")`); a header the server repeated
arrives as one value, joined with ", ". `set-cookie` is the one header
that cannot be joined: a cookie's `Expires` attribute holds a comma, so a
joined `set-cookie` cannot be split back into its cookies. `setCookies`
holds every `set-cookie` value separately, as received and in the order
received (`[]` when there was none); `headers` keeps the joined value, for
compatibility. A value is not parsed: it is the header text.

### `BytesResponse`

```bynk,ignore
type BytesResponse = {
	status: Int,
	headers: Map[String, String],
	body: Bytes,
	setCookies: List[String] = [],
}
```

An HTTP response whose body is raw bytes, as `Fetch.receiveBytes` and
`Fetch.sendBytes` return it: every byte as the server sent it, where
`Response.body` would have decoded it as UTF-8. `headers` and `setCookies`
are as `Response`'s. `b.decodeUtf8()` reads a body that is really text.

### `File`

```bynk,ignore
type File = {
	filename: Option[String],
	contentType: String,
	bytes: Bytes,
}
```

A file part of a `@multipart` request body: what the browser sent for one
`<input type=file>`. `filename` is the client's name for the file (`None` for
a part with no `filename`), `contentType` the type the client claimed
(`application/octet-stream` when it claimed none), and `bytes` the whole part.
Both are client-controlled: never use `filename` as a storage key or path, and
do not trust `contentType`. The size is `bytes.length()`. A `File` is only a
field of a `@multipart` body record, and is not a JSON boundary type.

### `SameSite`

```bynk,ignore
type SameSite = enum {
	Strict,
	Lax,
	Unrestricted,
}
```

The `SameSite` attribute of a `Cookie`: whether a browser sends it on a
cross-site request. `Lax` (the default) sends it on top-level navigations,
`Strict` only on same-site requests, and `Unrestricted` (`SameSite=None` on the
wire) on every request, which a browser accepts only for a `Secure` cookie.

### `Cookie`

```bynk,ignore
type Cookie = {
	name: String,
	value: String,
	maxAge: Option[Duration] = None,
	expires: Option[Instant] = None,
	domain: Option[String] = None,
	path: String = "/",
	secure: Bool = true,
	httpOnly: Bool = true,
	sameSite: SameSite = Lax,
	partitioned: Bool = false,
}
```

A cookie to set on an HTTP response, attached with `result.withCookie(c)`. The
defaults are the safe ones: `HttpOnly`, `Secure`, `SameSite=Lax`, `Path=/`, no
`Domain` (the cookie goes to the exact host), and no `maxAge` or `expires` (a
session cookie, gone when the browser closes). `maxAge` and `expires` are both
sent when both are given; browsers prefer `Max-Age`. A cookie name is an RFC
6265 token and a value is `cookie-octet`s (no whitespace, `"`, `,`, `;` or `\`);
a name starting `__Host-` needs `secure`, `path: "/"` and no `domain`, and
`__Secure-` needs `secure`.

### `SseEvent`

```bynk,ignore
type SseEvent = {
	data: String,
	event: Option[String] = None,
	id: Option[String] = None,
	retry: Option[Duration] = None,
}
```

One server-sent event, for a `Streaming(...)` response that needs more than a
`data:` line. `data` is the payload (a line break in it becomes several `data:`
lines); `event` names the event type a browser's `EventSource` listens for;
`id` sets its last event ID, which a reconnecting browser sends back as
`Last-Event-ID`; `retry` is the reconnection delay the browser should wait, sent
in whole milliseconds. `event` and `id` cannot hold a line break and `id`
cannot hold NUL: an element that does faults the stream, in-band. A
`Stream[String]` is still framed as plain `data:` events, unchanged.

### `CloseInfo`

```bynk,ignore
type CloseInfo = {
	code: Int,
	reason: String,
	clean: Bool,
}
```

Why a WebSocket connection ended, as an `on close` handler receives it as a
trailing `close: CloseInfo` parameter. `code` and `reason` are the close
frame's: `1000` is a normal closure, `1001` a client navigating away, and
`1006` an abnormal disconnection with no close frame (its `reason` is `""` and
`clean` is `false`). `clean` is whether the close handshake completed. A
connection ended by a non-disconnection error is `CloseInfo { code: 1011,
reason: "error", clean: false }`.

### `ContentRange`

```bynk,ignore
type ContentRange = {
	start: Int,
	end: Int,
	total: Option[Int] = None,
}
```

The part of a representation a `PartialContent(...)` response carries, as the
`Content-Range` header states it: bytes `start` to `end` inclusive, of `total`
bytes in all (`None` when the total is not known, written `*`). `start` is at
least 0 and at most `end`, and `end` is below `total` when there is one: a
response whose range breaks this faults, so a malformed `Content-Range` is
never sent.

### `StreamResponse`

```bynk,ignore
type StreamResponse = {
	status: Int,
	headers: Map[String, String],
	body: Stream[Bytes],
	setCookies: List[String] = [],
}
```

An HTTP response whose body streams as it is read, as `Fetch.receiveStream`
and `Fetch.sendStream` return it. `headers` and `setCookies` are as
`Response`'s. `body` is single-pass: a second read faults. A network
failure partway through the body faults the read, since the result is
already `Ok`. An unread body holds its connection until the request ends.

### `InboundRequest`

```bynk,ignore
type InboundRequest = opaque String
```

The request an `on ANY(…)` pass-through route received (#3752), as only
`Upstream.forward` sends it on: `method()` (upper case), `headers()` (the
same view a `headers: RequestHeaders` parameter gets, the route's consumed
credential hidden) and `query()` (the raw query string, without `?`). Its
body isn't readable here: `forward` consumes it, once. Like
`RequestHeaders` it is read while the request is handled and never kept: it
can't be a field, cross a boundary or be stored
(`bynk.types.inbound_request_at_boundary`), and only a pass-through route
takes one (`bynk.http.inbound_request_not_pass_through`).

### `Forwarded`

```bynk,ignore
type Forwarded = opaque String
```

An upstream's answer, as `Upstream.forward` returns it (#3752): its status,
headers and streamed body, passed through by `Forward(…)`. There is no
constructor, so a handler can't fabricate one, and it can't carry a status or
header that didn't come from the declared origin. `status()` and
`header(name)` read it for a handler that decides on them.

### `PassThrough`

```bynk,ignore
type PassThrough = enum {
	Forward(response: Forwarded),
	Respond(result: HttpResult[()]),
}
```

What an `on ANY(…)` pass-through route answers (#3752): `Forward(response)`
sends an upstream's answer through, with the router's own `ETag`, `HEAD`,
`OPTIONS`, `405` and CORS behaviour suspended; `Respond(result)` answers
locally with any `HttpResult[()]`, shaped by the router as on an ordinary
route.

### `UpstreamError`

```bynk,ignore
type UpstreamError = enum {
	Timeout,
	Unreachable,
	InvalidPath,
}
```

Why `Upstream.forward` sent nothing, or got no answer (#3752). `Timeout` is
no response head within the instance's `@timeout`; `Unreachable` is a
connection that failed; `InvalidPath` is a `path` refused before anything was
sent (not starting with `/`, holding `?`, `#` or a control character, or a
`.` or `..` segment, encoded or not). It may gain variants, so a `match` on it
needs a wildcard.

### `UpstreamRequest`

```bynk,ignore
type UpstreamRequest = {
	method: String,
	url: String,
	headers: Map[String, String],
	hasBody: Bool,
}
```

What `Upstream.forward` sends, once its policy has built it (#3752, D20): the
method, the full URL, the headers it forwards (lower-case names) and whether a
body follows. A suite observes it on `exchange`, the network step beneath the
policy: `expect Pages.exchange called once with sent.url == "https://…/x"`.

### `EventEnvelope`

```bynk,ignore
type EventEnvelope = {
	eventId: String,
	publisherId: String,
	emittedAt: Instant,
	schemaVersion: Int,
	trace: Option[String] = None,
}
```

Runtime metadata carried alongside an event payload (Events track, slice
2; ADR 0293, spine #936), available as an `on event`
handler's optional second parameter. `eventId` is minted once per
emission — every subscriber of that emission sees the same value, making
it the dedup key for the `Idempotency` capability's `dedup`/`remember`
idiom. `publisherId` is the emitting context's qualified name, not the
emitting agent's instance identity: `Events.emit` is legal from a plain,
keyless service handler with no agent to report, so a context-scoped
identifier is the only one available uniformly at every legal emission
site (an amendment to design/bynk-design-notes.md §7's "the publisher is
the emitting agent" framing). `schemaVersion` is the version the
cross-build schema registry (`bynk.schema.lock`, Events slice 3c) computes
for the emitting event: unchanged shape keeps its stored version, a purely
additive shape change (only new defaulted fields) auto-bumps it, and a
non-additive change fails the build. An explicit `@schema(N)` annotation
(slice 3b) is checked against that computed value rather than trusted
outright — a mismatch is a build error, not a silent override.

`trace` is the id of the trace the emission happened in (32 lowercase hex
digits, the trace id of the W3C `traceparent` the delivery carries), so a
handler can tie what it does to the request that caused the event. It is
`None` when the event was emitted outside a trace, and for an envelope from a
publisher built before traces existed: the field is additive, defaulted, and
never changes whether an event is delivered.

### `Clock`

```bynk,ignore
capability Clock {
	fn now() -> Effect[Instant]
}
```

Reads the current wall-clock time, as Unix milliseconds.

#### `Clock.now`

```bynk,ignore
fn now() -> Effect[Instant]
```

An operation of capability `Clock`.

### `Random`

```bynk,ignore
capability Random {
	fn uuid() -> Effect[Uuid]
	fn int(lo: Int, hi: Int) -> Effect[Int]
	fn bytes(n: Int) -> Effect[Bytes]
}
```

A source of randomness — fresh UUIDs, bounded integers and random bytes.

`int` draws from a general-purpose generator and is **not** for secrets:
use `bytes` for tokens, nonces and keys. `bytes(n)` returns `n` bytes from
the platform's cryptographically secure generator (`crypto.getRandomValues`);
`n` must be between 1 and 65,536, and anything else fails the effect with an
error naming the bound.

#### `Random.uuid`

```bynk,ignore
fn uuid() -> Effect[Uuid]
```

An operation of capability `Random`.

#### `Random.int`

```bynk,ignore
fn int(lo: Int, hi: Int) -> Effect[Int]
```

An operation of capability `Random`.

#### `Random.bytes`

```bynk,ignore
fn bytes(n: Int) -> Effect[Bytes]
```

An operation of capability `Random`.

### `Logger`

```bynk,ignore
capability Logger {
	fn info(msg: String) -> Effect[()]
	fn error(msg: String) -> Effect[()]
	fn warn(msg: String) -> Effect[()]
	fn debug(msg: String) -> Effect[()]
	fn log(level: LogLevel, msg: String, fields: Map[String, String]) -> Effect[()]
}
```

Logging at four levels. `debug`, `info`, `warn` and `error` write the
message as it is. `log` writes a structured record, `{ message, level,
fields }`: on Cloudflare one object (Workers Logs indexes its keys, so
`fields.orderId` is queryable), under Node one JSON line, in the browser
the message and then the fields. Fields are nested under `fields`, so none
can overwrite the record's own keys. Values are text: format a number with
`toString()` and a structure with `Json.encode`.

#### `Logger.info`

```bynk,ignore
fn info(msg: String) -> Effect[()]
```

An operation of capability `Logger`.

#### `Logger.error`

```bynk,ignore
fn error(msg: String) -> Effect[()]
```

An operation of capability `Logger`.

#### `Logger.warn`

```bynk,ignore
fn warn(msg: String) -> Effect[()]
```

An operation of capability `Logger`.

#### `Logger.debug`

```bynk,ignore
fn debug(msg: String) -> Effect[()]
```

An operation of capability `Logger`.

#### `Logger.log`

```bynk,ignore
fn log(level: LogLevel, msg: String, fields: Map[String, String]) -> Effect[()]
```

An operation of capability `Logger`.

### `Fetch`

```bynk,ignore
capability Fetch {
	fn send(req: Request) -> Effect[Result[Response, FetchError]]
	fn sendWith(req: Request, options: FetchOptions) -> Effect[Result[Response, FetchError]]
	fn receiveBytes(req: Request, options: FetchOptions) -> Effect[Result[BytesResponse, FetchError]]
	fn sendBytes(req: Request, body: Bytes, options: FetchOptions) -> Effect[Result[BytesResponse, FetchError]]
	fn receiveStream(req: Request, options: FetchOptions) -> Effect[Result[StreamResponse, FetchError]]
	fn sendStream(req: Request, body: Stream[Bytes], options: FetchOptions) -> Effect[Result[StreamResponse, FetchError]]
}
```

Performs outbound HTTP requests. `send` follows redirects and waits as long
as the platform does; `sendWith` takes a timeout and a redirect policy.
`receiveBytes` sends `req` as `sendWith` does and returns the response body
as `Bytes`; `sendBytes` sends `body` as the request body (`req.body` must
be `None`) and returns the response as `Bytes` too. A binary body gets no
Content-Type of its own: set `req.contentType`. Their bodies are buffered
whole. `receiveStream` and `sendStream` stream them instead: the result
arrives with the response head, and the body as it is read. `sendStream`
sends its stream chunked, with no `content-length`, and returns a redirect
as it is, whatever `options.redirect` says: a streamed body can't be sent
twice.

#### `Fetch.send`

```bynk,ignore
fn send(req: Request) -> Effect[Result[Response, FetchError]]
```

An operation of capability `Fetch`.

#### `Fetch.sendWith`

```bynk,ignore
fn sendWith(req: Request, options: FetchOptions) -> Effect[Result[Response, FetchError]]
```

An operation of capability `Fetch`.

#### `Fetch.receiveBytes`

```bynk,ignore
fn receiveBytes(req: Request, options: FetchOptions) -> Effect[Result[BytesResponse, FetchError]]
```

An operation of capability `Fetch`.

#### `Fetch.sendBytes`

```bynk,ignore
fn sendBytes(req: Request, body: Bytes, options: FetchOptions) -> Effect[Result[BytesResponse, FetchError]]
```

An operation of capability `Fetch`.

#### `Fetch.receiveStream`

```bynk,ignore
fn receiveStream(req: Request, options: FetchOptions) -> Effect[Result[StreamResponse, FetchError]]
```

An operation of capability `Fetch`.

#### `Fetch.sendStream`

```bynk,ignore
fn sendStream(req: Request, body: Stream[Bytes], options: FetchOptions) -> Effect[Result[StreamResponse, FetchError]]
```

An operation of capability `Fetch`.

### `Upstream`

```bynk,ignore
capability Upstream {
	fn forward(request: InboundRequest, path: String) -> Effect[Result[Forwarded, UpstreamError]]
	fn exchange(sent: UpstreamRequest) -> Effect[Result[Forwarded, UpstreamError]]
}
```

A declared upstream origin a pass-through route forwards to (#3752):
`capability Pages = Upstream @origin("https://pages.example") @timeout(30.seconds)`.
The origin is a literal or a `String` constant, never a value computed at run
time, so no request can steer the proxy to another host. `forward` builds the
URL textually, the origin then `path` then the raw query, and checks the
result's origin before sending; `path` must start with `/`.

#### `Upstream.forward`

```bynk,ignore
fn forward(request: InboundRequest, path: String) -> Effect[Result[Forwarded, UpstreamError]]
```

An operation of capability `Upstream`.

#### `Upstream.exchange`

```bynk,ignore
fn exchange(sent: UpstreamRequest) -> Effect[Result[Forwarded, UpstreamError]]
```

An operation of capability `Upstream`.

**Suite-only.** A program forwards with `forward`, whose path and origin checks run before anything is sent; calling `exchange` outside a suite is `bynk.test.upstream_exchange_outside_suite`.

The network step beneath `forward`'s policy (#3752, D20): it sends `sent`
and answers the upstream's response head. Only a suite reaches it, to stub
what the upstream answers (`stub Pages.exchange(_) returns Ok(Forwarded.of(…))`)
while the real `forward` runs around it, and to observe what was sent.
Calling it from a program is `bynk.test.upstream_exchange_outside_suite`.

### `Secrets`

```bynk,ignore
capability Secrets {
	fn get(name: String) -> Effect[Option[Secret]]
}
```

Reads named secrets from the platform's secret store.

#### `Secrets.get`

```bynk,ignore
fn get(name: String) -> Effect[Option[Secret]]
```

An operation of capability `Secrets`.

### `Locale`

```bynk,ignore
capability Locale {
	fn current() -> Effect[LocaleTag]
}
```

Reads the current locale for this request/session. Slice 1: always
returns a fixed reference tag (`"en"`) on every platform.

#### `Locale.current`

```bynk,ignore
fn current() -> Effect[LocaleTag]
```

An operation of capability `Locale`.

### `Claim`

```bynk,ignore
type Claim = enum {
	Claimed,
	AlreadyClaimed,
}
```

The outcome of an `Idempotency.claim`: `Claimed` for the first caller to
claim a key, `AlreadyClaimed` for every later one while the claim lasts.

### `Idempotency`

```bynk,ignore
capability Idempotency {
	fn dedup[T, K](key: K) -> Effect[Option[T]]
	fn remember[T, K](key: K, value: T, expiresAfter: Duration) -> Effect[()]
	fn claim[K](key: K, expiresAfter: Duration) -> Effect[Claim]
}
```

Mechanical dedup for at-least-once delivery (design notes §12). `dedup`
checks for a cached outcome under `key`; on a cache miss the caller
computes its outcome and writes it back with `remember` (`record` is a
reserved keyword), which the caller must call to actually cache anything
— a `dedup` miss with no matching `remember` call simply recomputes every
time. `expiresAfter` sets the retention window a call to `remember`
establishes. The cached type `T` must be `Codable`: the value is stored as
its JSON encoding, and a stored value that no longer decodes as `T` (an
older deploy wrote it as another shape) reads as a miss, not a fault.

**Provider.** The provider follows the build's platform. On Cloudflare it
is D1-backed: durable and shared across isolates, in the Worker's implicit
`<worker>-idempotency` database. On Node and in the browser it is
in-memory, lost on restart.

`claim` is the race-free form: the first call for a key returns `Claimed`
and every later call within `expiresAfter` returns `AlreadyClaimed`, as one
step, so two concurrent deliveries cannot both be told they are first.
`dedup` then `remember` is check-then-act, and two concurrent deliveries
can both miss. In a service handler a claim is released if the handler fails
(a fault, a returned `Err`, or a 5xx `HttpResult`), so a retry can claim
again, and is held for the full `expiresAfter` otherwise. Until the handler
settles it holds for 30 seconds only, so a claim whose instance died
lapses. `claim` records no outcome and is separate from `dedup`/`remember`.

#### `Idempotency.dedup`

```bynk,ignore
fn dedup[T, K](key: K) -> Effect[Option[T]]
```

An operation of capability `Idempotency`.

A typed read: the type argument is explicit, and a reply that does not decode is a miss (the call returns `None` and a warning is logged).

Checks for a cached outcome under `key`, any `Key` type; a miss is `None`.

The provider follows the build's platform: D1-backed on Cloudflare
(durable and shared across isolates, in the Worker's `<worker>-idempotency`
database), in-memory on Node and in the browser (lost on restart).

#### `Idempotency.remember`

```bynk,ignore
fn remember[T, K](key: K, value: T, expiresAfter: Duration) -> Effect[()]
```

An operation of capability `Idempotency`.

Caches `value` under `key`, any `Key` type, for `expiresAfter`.

The provider follows the build's platform: D1-backed on Cloudflare
(durable and shared across isolates, in the Worker's `<worker>-idempotency`
database), in-memory on Node and in the browser (lost on restart).

#### `Idempotency.claim`

```bynk,ignore
fn claim[K](key: K, expiresAfter: Duration) -> Effect[Claim]
```

An operation of capability `Idempotency`.

Claims `key`, any `Key` type, for `expiresAfter`: `Claimed` to the first caller, `AlreadyClaimed` after.

The provider follows the build's platform: D1-backed on Cloudflare
(durable and shared across isolates, in the Worker's `<worker>-idempotency`
database), in-memory on Node and in the browser (lost on restart).

### `Events`

```bynk,ignore
capability Events {
	fn emit[E](event: E) -> Effect[()]
}
```

Emits an event declared by the calling context (Events track, slice 0;
ADRs 0288, 0289, spine #936). Owner-only: the compiler rejects
`emit[E]` when `E` is not an event declared in the emitting context, even
when `E` is otherwise visible via `consumes`. Fire-and-forget: releases at
handler commit, so an aborted handler emits nothing — a `dedup`/`remember`-
style write-then-flush the provider itself is responsible for, not a
distinct control-flow form here. The type argument `[E]` is inferred from
the argument, as for `Idempotency.remember[T]`: `Events.emit(e)` and
`Events.emit[E](e)` mean the same.

#### `Events.emit`

```bynk,ignore
fn emit[E](event: E) -> Effect[()]
```

An operation of capability `Events`.

### `Clock = ClockProvider`

```bynk,ignore
provides Clock = ClockProvider
```

### `Random = RandomProvider`

```bynk,ignore
provides Random = RandomProvider
```

### `Logger = LoggerProvider`

```bynk,ignore
provides Logger = LoggerProvider
```

### `Fetch = FetchProvider`

```bynk,ignore
provides Fetch = FetchProvider
```

### `Secrets = SecretsProvider`

```bynk,ignore
provides Secrets = SecretsProvider
```

### `Locale = LocaleProvider`

```bynk,ignore
provides Locale = LocaleProvider
```

### `Idempotency = IdempotencyProvider`

```bynk,ignore
provides Idempotency = IdempotencyProvider
```

### `Events = EventsProvider`

```bynk,ignore
provides Events = EventsProvider
```

### `Upstream = UpstreamProvider`

```bynk,ignore
provides Upstream = UpstreamProvider
```

## Source

`bynk.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk}}
