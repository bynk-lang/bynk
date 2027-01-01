---
title: bynk.cloudflare
description: The API and the Bynk source of the first-party `bynk.cloudflare` unit.
---

<!-- Generated from `bynk-std` by `bynk-tests` (`stdlib_pages`); do not edit. Regenerate with
     `BYNK_BLESS=1 cargo test -p bynk-tests --test it stdlib_pages::`. -->

This is the adapter `bynk.cloudflare`, shipped with the toolchain. In an editor, go-to-definition on one of its names opens the same source as a read-only file.

## Declarations

### `KvTtl`

```bynk,ignore
type KvTtl = Duration where AtLeast(60.seconds)
```

A KV expiry span: a `Duration` of at least 60 seconds, the shortest the
platform accepts. A literal or constant such as `30.days` is checked when
the program compiles (`30.seconds` is a compile error); a computed span goes
through `KvTtl.of(d)`, which gives a `ValidationError` when it is too short.
Whole seconds are taken, rounding towards zero, as `Duration.toSeconds` does.

### `KvCacheTtl`

```bynk,ignore
type KvCacheTtl = Duration where AtLeast(30.seconds)
```

How long a `Kv.getWith` read may be served from the edge cache: a `Duration`
of at least 30 seconds, the shortest the platform accepts. Checked as
`KvTtl` is.

### `KvExpiration`

```bynk,ignore
type KvExpiration = enum {
	Never,
	After(ttl: KvTtl),
	At(instant: Instant),
}
```

When a `Kv.putWith` or `Kv.putBytes` entry expires: `Never`, `After` a
`KvTtl` (whole seconds, rounding towards zero), or `At` an instant. An
`At` must be at least 60 seconds away, which is checked when the write is
made. KV has further expiry forms, so a `match` over this type needs a
wildcard.

### `KvPut`

```bynk,ignore
type KvPut = {
	expiration: KvExpiration = KvExpiration.Never,
	metadata: Map[String, String] = Map.empty(),
}
```

The options of a `Kv.putWith` or `Kv.putBytes` write: when the entry
expires, and the metadata stored beside it (at most 1024 bytes once
serialised as JSON). Leave a field out for `Kv.put`'s behaviour: no expiry,
no metadata.

### `KvGet`

```bynk,ignore
type KvGet = {
	cacheTtl: Option[KvCacheTtl] = None,
}
```

The options of a `Kv.getWith` read. `cacheTtl` is how long the read may be
served from Cloudflare's edge cache (a `KvCacheTtl`, at least 30 seconds);
`None` keeps the platform's default of 60, and is the default.

### `KvEntry`

```bynk,ignore
type KvEntry = {
	value: String,
	metadata: Map[String, String],
}
```

A value read by `Kv.getWith`, with the metadata written beside it.

### `KvKey`

```bynk,ignore
type KvKey = {
	name: String,
	expiration: Option[Instant],
	metadata: Map[String, String],
}
```

One key of a `Kv.listPage`: its name, when it expires (`None` for never),
and its metadata.

### `KvList`

```bynk,ignore
type KvList = {
	prefix: Option[String],
	cursor: Option[String],
	limit: Option[Int],
}
```

The options of a `Kv.listPage`: the keys under `prefix`, from `cursor` (the
previous page's; `None` for the first), at most `limit` of them (1 to 1000;
`None` for 1000).

### `KvListing`

```bynk,ignore
type KvListing = {
	keys: List[KvKey],
	cursor: Option[String],
}
```

One page of a `Kv.listPage`: its keys in key order, and the cursor of the
next page, `None` on the last. A page may be short and still have a
cursor, so loop until the cursor is `None`, not until a page is short.

### `Kv`

```bynk,ignore
capability Kv {
	fn get(key: String) -> Effect[Option[String]]
	fn put(key: String, value: String) -> Effect[()]
	fn putTtl(key: String, value: String, ttl: KvTtl) -> Effect[()]
	fn delete(key: String) -> Effect[()]
	fn list(prefix: Option[String]) -> Effect[List[String]]
	fn getWith(key: String, options: KvGet) -> Effect[Option[KvEntry]]
	fn putWith(key: String, value: String, options: KvPut) -> Effect[()]
	fn getBytes(key: String) -> Effect[Option[Bytes]]
	fn putBytes(key: String, value: Bytes, options: KvPut) -> Effect[()]
	fn listPage(options: KvList) -> Effect[KvListing]
	fn getValue[T](key: String) -> Effect[Option[T]]
	fn putValue[T](key: String, value: T, options: KvPut) -> Effect[()]
}
```

A Cloudflare Workers KV namespace: a key/value store with optional per-entry
expiry and prefix listing.

`get`, `put`, `putTtl`, `delete` and `list` work on text. The rest
(experimental) add what the platform has beyond that:
- `getWith` reads a value with its metadata, optionally edge-cached for
  `cacheTtl`; `putWith` writes one with an expiry and metadata.
- `getBytes` and `putBytes` read and write binary values.
- `listPage` reads one page of keys, with each key's expiry and metadata.
- `getValue[T]` and `putValue[T]` read and write any `Codable` value, encoding
  and decoding at the call site: `putValue(key, value, options)` stores
  `Json.encode(value)`, so `Json.decode` of a `get` result reads it, and
  `getValue[T](key)` is `None` for a missing key. A stored value that does
  not decode as `T` faults, naming the capability, the operation, `T` and
  the path, never the value. Change `T` additively, or version the key
  prefix, while values are stored under the old shape.

Text and binary values share the namespace, as on the platform: `getBytes`
of a text value gives its UTF-8 bytes, and reading a binary value as text
decodes it as UTF-8, replacing what is not. Keep each key to one kind.

A key over 512 bytes, metadata over 1024 bytes, a `KvExpiration.At` under 60
seconds away, or a `limit` outside 1 to 1000 faults the new operations
before the platform is called; a value over 25 MiB (the encoded text, for
`putValue`) faults with the platform's error. A TTL under 60 seconds, or a `cacheTtl` under 30, is
never reached: `KvTtl` and `KvCacheTtl` refuse it first.

#### `Kv.get`

```bynk,ignore
fn get(key: String) -> Effect[Option[String]]
```

An operation of capability `Kv`.

#### `Kv.put`

```bynk,ignore
fn put(key: String, value: String) -> Effect[()]
```

An operation of capability `Kv`.

#### `Kv.putTtl`

```bynk,ignore
fn putTtl(key: String, value: String, ttl: KvTtl) -> Effect[()]
```

An operation of capability `Kv`.

#### `Kv.delete`

```bynk,ignore
fn delete(key: String) -> Effect[()]
```

An operation of capability `Kv`.

#### `Kv.list`

```bynk,ignore
fn list(prefix: Option[String]) -> Effect[List[String]]
```

An operation of capability `Kv`.

#### `Kv.getWith`

```bynk,ignore
fn getWith(key: String, options: KvGet) -> Effect[Option[KvEntry]]
```

An operation of capability `Kv`.

#### `Kv.putWith`

```bynk,ignore
fn putWith(key: String, value: String, options: KvPut) -> Effect[()]
```

An operation of capability `Kv`.

#### `Kv.getBytes`

```bynk,ignore
fn getBytes(key: String) -> Effect[Option[Bytes]]
```

An operation of capability `Kv`.

#### `Kv.putBytes`

```bynk,ignore
fn putBytes(key: String, value: Bytes, options: KvPut) -> Effect[()]
```

An operation of capability `Kv`.

#### `Kv.listPage`

```bynk,ignore
fn listPage(options: KvList) -> Effect[KvListing]
```

An operation of capability `Kv`.

#### `Kv.getValue`

```bynk,ignore
fn getValue[T](key: String) -> Effect[Option[T]]
```

An operation of capability `Kv`.

A typed read: the type argument is explicit, and a reply that does not decode faults.

#### `Kv.putValue`

```bynk,ignore
fn putValue[T](key: String, value: T, options: KvPut) -> Effect[()]
```

An operation of capability `Kv`.

### `Service`

```bynk,ignore
capability Service {
	fn send(req: Request) -> Effect[Result[Response, FetchError]]
}
```

A Service Binding to a Worker that is not part of this Bynk project: an
untyped HTTP call over Cloudflare's private channel, never the public
internet. Used only through a named instance that names its Worker,
`capability Billing = Service @worker("legacy-billing")`, which binds as
`SERVICE_BILLING`; a bare `given Service` names no Worker and is refused.

`send` has `Fetch.send`'s shape and rules: the same `Request` (its
headers checked the same way, refused as `InvalidHeader` before anything
is sent), the same `Response`, and `Network` when the call itself fails.
The URL's host is not used for routing (the binding decides where the
request goes), but the URL must be absolute and the callee sees it. A
status the Worker returns, 5xx included, is an `Ok` response.

The callee is not Bynk's: `bynk deploy` neither creates nor checks its
contract, and warns when no Worker of that name exists in the account
(Cloudflare itself then rejects the upload). `bynk dev` binds a local
test double unless `--local-worker` names the Worker, and `bynkc test`
faults until the call is stubbed. A Bynk callee should be consumed with
`consumes` instead, which checks its contract.

`Request`, `Response` and `FetchError` are `bynk`'s types, so a context
that calls `send` also writes `consumes bynk` to name them.

#### `Service.send`

```bynk,ignore
fn send(req: Request) -> Effect[Result[Response, FetchError]]
```

An operation of capability `Service`.

### `R2Object`

```bynk,ignore
type R2Object = {
	key: String,
	size: Int,
	etag: String,
	uploaded: Instant,
	contentType: Option[String],
	metadata: Map[String, String],
}
```

An object in an R2 bucket, as `head`, `put`, `putWith` and `list` report
it: no body. `etag` is R2's opaque version tag (what `EtagMatches` compares
against), `uploaded` when the object was last written. `contentType` is
`None` when none was stored; `metadata` is the custom metadata written
with the object.

### `R2Condition`

```bynk,ignore
type R2Condition = enum {
	Always,
	Absent,
	EtagMatches(etag: String),
}
```

The precondition of an `R2.putWith` write. `Always` writes
unconditionally, `Absent` only when the key holds no object (create-only,
which content-addressed storage needs), and `EtagMatches(etag)` only when
the current object's etag is `etag` (compare-and-swap). R2 has further
conditions, so a `match` over this type needs a wildcard.

### `R2Put`

```bynk,ignore
type R2Put = {
	contentType: Option[String] = None,
	metadata: Map[String, String] = Map.empty(),
	onlyIf: R2Condition = R2Condition.Always,
}
```

The options of an `R2.putWith` write: the content type and custom
metadata to store, and the precondition (`onlyIf`) the write needs. Leave a
field out for `R2.put`'s behaviour: no content type, no metadata, always
written.

### `R2Listing`

```bynk,ignore
type R2Listing = {
	keys: List[R2Object],
	cursor: Option[String],
	prefixes: List[String],
}
```

One page of an `R2.list` or `R2.listWith`: the objects it holds, and the
cursor of the next page, `None` on the last. `prefixes` are the "folders"
of a delimited listing (see `R2List`): empty unless a delimiter was given.

### `R2List`

```bynk,ignore
type R2List = {
	prefix: Option[String] = None,
	cursor: Option[String] = None,
	delimiter: Option[String] = None,
}
```

The options of an `R2.listWith` page: the `prefix` to list under, the
`cursor` of the previous page, and a `delimiter`. With a delimiter, a key
that holds it after the prefix is not listed: the key up to and including
the delimiter appears once in the listing's `prefixes` instead, so
listing under `photos/` with delimiter `/` gives the immediate children
of that path. `R2.list(prefix, cursor)` is the short form with no
delimiter. Leave a field out for `None`.

### `R2Range`

```bynk,ignore
type R2Range = enum {
	Span(offset: Int, length: Option[Int]),
	Suffix(length: Int),
}
```

The part of an object an `R2.getRange` reads. `Span(offset, length)` is
`length` bytes from `offset` (to the end of the object when `length` is
`None`); `Suffix(length)` is the last `length` bytes. A range R2 cannot
satisfy (one that starts at or past the end of the object) is not clamped:
R2 refuses it, and the read faults.

### `R2GetIf`

```bynk,ignore
type R2GetIf = enum {
	Unconditional,
	IfEtagMatches(etag: String),
	IfEtagDiffers(etag: String),
}
```

The condition of an `R2.getStreamIf` read, the read-side counterpart of
`R2Condition`. `Unconditional` always reads; `IfEtagMatches(etag)` reads only
when the object's etag is `etag`; `IfEtagDiffers(etag)` reads only when it
is not (revalidating a cached copy). R2 has further conditions, so a
`match` over this type needs a wildcard.

### `R2Partial`

```bynk,ignore
type R2Partial = {
	object: R2Object,
	offset: Int,
	length: Int,
	body: Stream[Bytes],
}
```

A byte range of an object, as `R2.getRange` reads it: the object's
metadata (its whole `size` included), the `offset` and `length` of the bytes
the body holds, and the body as a stream, read once as `R2Body`'s is. An
HTTP `206` response's `Content-Range` is
`bytes <offset>-<offset + length - 1>/<object.size>`.

### `R2Read`

```bynk,ignore
type R2Read = enum {
	Present(body: R2Body),
	Missing,
	NotModified(object: R2Object),
}
```

The answer of an `R2.getStreamIf` read: `Present` with the object, `Missing`
when the key holds none, and `NotModified` with the object's metadata when
the condition did not hold. For `IfEtagDiffers` that is a cache hit
(HTTP `304`); a failed `IfEtagMatches` is HTTP `412 Precondition Failed`,
which the name fits less well.

### `R2Body`

```bynk,ignore
type R2Body = {
	object: R2Object,
	body: Stream[Bytes],
}
```

An object read by `R2.getStream`: its metadata, and its body as a stream
of chunks, read from R2 as they are pulled. The body can be read once
(`collect`, `map`, or handed to `RawStreamed`); a second read faults. A
record carrying a stream is not data: it can't be stored, sent or encoded.

### `R2Upload`

```bynk,ignore
type R2Upload = {
	key: String,
	uploadId: String,
}
```

A multipart upload in progress, as `R2.createUpload` begins it. It is
plain data, so it can be kept (in an agent, say) or handed to a client
between the requests that upload its parts. R2 aborts an upload left
incomplete for 7 days.

### `R2UploadOptions`

```bynk,ignore
type R2UploadOptions = {
	contentType: Option[String],
	metadata: Map[String, String],
}
```

The options of an `R2.createUpload`: the content type and custom metadata
of the object the upload completes.

### `R2Part`

```bynk,ignore
type R2Part = {
	partNumber: Int,
	etag: String,
}
```

One uploaded part of a multipart upload, as `R2.uploadPart` reports it.
`R2.completeUpload` takes every part, in any order.

### `QueueDelivery`

```bynk,ignore
type QueueDelivery = {
	attempts: Int,
	sentAt: Instant,
}
```

What Cloudflare knows about the delivery of a message to a queue consumer,
as an `on message` handler's optional second parameter. `attempts` counts
the times the consumer has been given the message, starting at 1, so a
handler can back off or notice a message that keeps failing. `sentAt` is
when the message was sent, so a message that was sent with a delay waited
at least that long. Neither is a deduplication key: delivery is at least
once, and only a key the producer writes into the message deduplicates.

### `QueueDelay`

```bynk,ignore
type QueueDelay = Duration where InRange(0.seconds, 24.hours)
```

How long a `Queue` send may hold a message back: a `Duration` from 0
seconds to 24 hours, the platform's `delaySeconds` range. A literal or
constant such as `30.seconds` is checked when the program compiles
(`2.days` is a compile error); a computed span goes through
`QueueDelay.of(d)`, which gives a `ValidationError` when it is out of
range. Whole seconds are sent, and a part second rounds up, so a message
is never delivered early.

### `QueueSend`

```bynk,ignore
type QueueSend = {
	delay: Option[QueueDelay] = None,
}
```

The options of a `Queue.sendWith`. `delay` holds the message back before
it can be delivered, by a `QueueDelay` (whole seconds, a part second
rounding up, at most 24 hours); `None`, the default, delivers as soon as the
queue can.

### `Queued`

```bynk,ignore
type Queued[T] = {
	message: T,
	delivery: QueueDelivery,
	handle: Handle,
}
```

One message of a queue consumer's batch, as an `on batch` handler receives
it in its `List[Queued[T]]`. `message` is the decoded body, `delivery` is
the same `QueueDelivery` an `on message` handler can declare, and `handle`
names this message in the `retry` list of the `BatchResult` the handler
returns. The list holds only the messages that were decoded and admitted:
one that could not be decoded, or was refused, is settled before the
handler runs and is not in it.

### `Handle`

```bynk,ignore
type Handle = opaque Int
```

Names one message of one batch, so an `on batch` handler can ask for it to
be retried. The only source of a `Handle` is the `handle` field of a
`Queued` element the consumer gave the handler: it cannot be written,
built from an `Int` or a `String`, stored, sent or put on the wire
(`bynk.queue.handle_escapes`), and it is meaningless outside the batch it
came from. It can be compared and kept in a `List`, so a handler can pick
handles by predicate.

### `BatchResult`

```bynk,ignore
type BatchResult = {
	retry: List[Handle] = [],
}
```

What an `on batch` handler returns: the messages to retry. Every message
of the batch that is not named in `retry` is acknowledged, so
`BatchResult {}` acknowledges the whole batch and is the default. A message
named more than once is retried once. A retry honours the consumer's
`retryDelay`; there is no per-message delay.

### `BatchOutcome`

```bynk,ignore
type BatchOutcome = {
	acked: List[Int],
	retried: List[Int],
	skipped: List[Int],
}
```

What a test's `svc.batch([…])` yields: how each message of the batch it
submitted was settled, by position in that list (a test cannot name a
`Handle`, and a position is what it wrote). `acked` and `retried` are the
messages the handler's verdict acknowledged and retried; `skipped` are the
ones settled before the handler ran (an undecodable body, or a message the
consumer's `by` refused), which the handler never saw. A handler that
faults retries every message it was given.

### `RequestCf`

```bynk,ignore
type RequestCf = {
	country: Option[String] = None,
	continent: Option[String] = None,
	city: Option[String] = None,
	region: Option[String] = None,
	regionCode: Option[String] = None,
	postalCode: Option[String] = None,
	timezone: Option[String] = None,
	latitude: Option[Float] = None,
	longitude: Option[Float] = None,
	colo: Option[String] = None,
	asn: Option[Int] = None,
	asOrganization: Option[String] = None,
	httpProtocol: Option[String] = None,
	tlsVersion: Option[String] = None,
	isEuCountry: Option[Bool] = None,
}
```

What Cloudflare knows about the connection of an `on http` request, as a
handler's `cf: RequestCf` parameter. Every field is optional and defaults
to `None`: Cloudflare derives them, a platform or a test may not supply
them, and a field of an unexpected shape is `None`, never a fault. A
handler that declares `cf` is therefore written once and works where
`request.cf` is absent.

These facts come from the client's IP address, so they can be personal
data, and they are best-effort: a VPN or a proxy makes them wrong. The
fields are Cloudflare's `request.cf` properties
(https://developers.cloudflare.com/workers/runtime-apis/request/); a
field is added later as a defaulted field. `latitude` and `longitude` are
numeric strings on the platform and are read as `Float`; `isEuCountry` is
`Some(true)` where Cloudflare reports the country as in the EU.

### `DataPoint`

```bynk,ignore
type DataPoint = {
	index: Option[String],
	blobs: List[String],
	doubles: List[Float],
}
```

One event written to an `Analytics` dataset. `index` is the sampling key
(at most 96 bytes; `None` samples the dataset as a whole), `blobs` are
text dimensions (at most 20, totalling at most 16 KB), and `doubles` are
numeric values (at most 20, each finite). In the SQL API they are the
columns `index1`, `blob1`…`blob20` and `double1`…`double20`, in order.

### `SqlValue`

```bynk,ignore
type SqlValue = enum {
	Null,
	Integer(value: Int),
	Real(value: Float),
	Text(value: String),
	Blob(value: Bytes),
	Boolean(value: Bool),
	Numeric(value: Decimal),
	Timestamp(value: Instant),
}
```

A value bound to a `?n` parameter of a `D1` statement, by SQLite storage
class. `Boolean` binds as `1` or `0`, as SQLite has no boolean. `Decimal` binds
as its canonical text, and `Timestamp` an `Instant` as integer milliseconds,
the forms a typed read reads them back from (`Duration` binds as `Integer`
milliseconds, an enum as `Text` of its variant's name).

### `Sql`

```bynk,ignore
type Sql = opaque String
```

A SQL statement written as a `sql"…"` literal: its text is fixed at compile time, and each
`\(hole)` is a value bound to a parameter, never spliced into the text. A `Sql` has no
constructor and no conversion from a `String`, so every `Sql` has constant text and bound
values, wherever it came from: a `fn byOwner(owner: String) -> Sql` is as safe as the literal
it returns. Pass one to `D1.all`, `D1.first` or `D1.run`, or a `List[Sql]` to `D1.batch`, and
the call binds `?1`, `?2`, … in the order the holes appear (a value used twice is bound
twice). `q.asD1()` gives the statement as the `SqlStatement` it lowers to, for a test or to
pass on: `expect q.asD1().params == [Integer(1)]`. A hole's type picks the value it binds:
`String` as `Text`, `Int` as `Integer`, `Float` as `Real`, `Bool` as `Boolean`, `Decimal` as
`Numeric`, `Instant` as `Timestamp`, `Bytes` as `Blob`, an `Option` as `Null` or as its
value, and a `SqlValue` as itself; a refined or opaque type binds as its base. Any other type
is refused, and so is a hole in the place of a name: a table or column is written in the
text. A `Sql` is not data: it is not `Codable`, so it is never decoded, stored or taken as a
request parameter (`bynk.types.sql_statement_at_boundary`). A statement has at most 100
bound parameters (`bynk.sql.too_many_parameters`), D1's limit. Experimental, behind
`bynk.sql.typed` in `[unstable] allow`.

### `SqlStatement`

```bynk,ignore
type SqlStatement = {
	sql: String,
	params: List[SqlValue],
}
```

One statement of a `D1.batch`: its SQL, a string literal, and its
positional parameters. It stays where it is built: it is never stored,
sent or decoded, since one from outside would carry SQL that was never a
literal.

### `SqlRun`

```bynk,ignore
type SqlRun = {
	changes: Int,
	lastRowId: Int,
}
```

What a `D1.run` (or one statement of a `D1.batch`) changed: the rows it
wrote, and the rowid of the last row it inserted.

### `SqlError`

```bynk,ignore
type SqlError = enum {
	Constraint(message: String),
	Failed(message: String),
}
```

Why a `D1` statement failed. `Constraint` is a UNIQUE, CHECK, NOT NULL or
foreign-key violation, an outcome a handler answers (with a `409`, say);
`Failed` is anything else, with the database's message. D1 has further
failure kinds, so a `match` over this type needs a wildcard.

### `SqlReadError`

```bynk,ignore
type SqlReadError = enum {
	Sql(error: SqlError),
	Decode(error: DecodeError),
}
```

Why a typed `D1` read (`select[T]`, `firstAs[T]`) failed: `Sql` is the
statement's own failure, `Decode` a row that did not fit `T` (a column
whose stored value disagrees with its field's type).

### `EmailAttachment`

```bynk,ignore
type EmailAttachment = {
	filename: String,
	contentType: String,
	content: Bytes,
	inline: Bool = false,
}
```

One file attached to an outbound `EmailMessage`. `content` is the file's bytes,
`contentType` its MIME type (`"application/pdf"`) and `filename` the name
the recipient sees. `inline` sends it for display inside the body (an
image the `html` refers to as `cid:logo.png`, its content id being its
filename) rather than as a download.

### `EmailMessage`

```bynk,ignore
type EmailMessage = {
	from: String,
	to: List[String],
	cc: List[String] = [],
	bcc: List[String] = [],
	replyTo: Option[String] = None,
	subject: String,
	text: Option[String] = None,
	html: Option[String] = None,
	attachments: List[EmailAttachment] = [],
	headers: Map[String, String] = Map.empty(),
}
```

One outbound email for `Email.send`. Addresses are plain `String`s
(`"orders@shop.example"` or `"Shop <orders@shop.example>"`); the platform,
not Bynk, judges their syntax. At least one of `text` and `html` is
required. `headers` adds custom headers: `From`, `To`, `Cc`, `Bcc`,
`Subject` and `Reply-To` are set by the fields above and may not be set
here, and a name or value with a line break is refused, since either would
let data inject a header.

### `EmailError`

```bynk,ignore
type EmailError = enum {
	SenderNotVerified,
	RecipientNotAllowed,
	RateLimited,
	DailyLimit,
	SendFailed(message: String),
}
```

Why an `Email.send` was refused by the platform. `SenderNotVerified` is a
`from` address outside a domain verified for sending; `RecipientNotAllowed`
a recipient the instance's `@to` or `@allowedRecipients` (or the account)
does not permit; `RateLimited` and `DailyLimit` the per-second and
per-day sending limits. All are outcomes a handler can act on (retry
later, alert); `SendFailed` is any other refusal, with the platform's
message. Cloudflare has further error codes, so a `match` over this type
needs a wildcard.

### `InboundAttachment`

```bynk,ignore
type InboundAttachment = {
	filename: String,
	contentType: String,
	content: Bytes,
	inline: Bool = false,
}
```

One file attached to an inbound `InboundEmail`: its `filename`, MIME
`contentType` and `content` bytes. `inline` is true for a part the HTML body
refers to by content id (an embedded image) rather than a download.

### `EmailHeader`

```bynk,ignore
type EmailHeader = {
	name: String,
	value: String,
}
```

One header occurrence of an `InboundEmail`: its lower-case `name` and its
decoded `value`.

### `InboundEmail`

```bynk,ignore
type InboundEmail = {
	from: String,
	to: String,
	subject: String = "",
	messageId: String = "",
	inReplyTo: Option[String] = None,
	references: List[String] = [],
	replyTo: List[String] = [],
	cc: List[String] = [],
	date: Option[Instant] = None,
	headers: Map[String, String] = Map.empty(),
	headerList: List[EmailHeader] = [],
	text: Option[String] = None,
	html: Option[String] = None,
	attachments: List[InboundAttachment] = [],
	size: Int = 0,
	subaddress: Option[String] = None,
}
```

One email delivered to a `from email(...)` service's `on message` handler.
`from` is the **envelope** sender, a claim: anyone can write any address, so
trust it only when the `Sender` actor's `dmarc` is `DmarcPass`. `to` is the
envelope recipient the service was routed by. `headers` holds the message's
headers by lower-case name, the first occurrence of each; `headerList` holds
every occurrence, in the order they appear. `inReplyTo` and `references` are
the message ids the sender says this message answers, as `messageId` is
written (`<id@host>`), `references` in the message's order; `replyTo` and `cc`
are bare addresses, display names dropped; and `date` is the sender's own
`Date` header, `None` when it is missing or cannot be read (a date has whole
seconds, so a `system` case gets its `date` back to the second). All of these are
the sender's claims, as `from` is: `date` is not when the message arrived.
`text`, `html` and `attachments` come from the parsed MIME body (`None` or
empty when the message has no such part); a test builds them directly. `size`
is the raw message in bytes. `subaddress` is the
text after the first `+` of the envelope recipient's local part (RFC 5233, as
Email Routing defines it), so mail to `support+1234@shop.example` reaches the
service claiming `support@shop.example` with `subaddress = Some("1234")`; it
is `None` without a `+`. `to` keeps the full recipient. A case at the `system`
tier posts `to` through the Worker's entry, which reads the tag from it. Every
field after `to` has a default, so a test writes only what it cares about.

### `EmailReply`

```bynk,ignore
type EmailReply = {
	subject: Option[String] = None,
	text: Option[String] = None,
	html: Option[String] = None,
}
```

The content of a `Reply` verdict. Only the content is the handler's: the
runtime fills in `From` (the receiving address), `To` (the sender),
`In-Reply-To` and `References`, so a reply can only go to the sender, from
the address that received the mail, as the platform requires. `subject`
defaults to the incoming subject prefixed `Re: `.

### `EmailActions`

```bynk,ignore
type EmailActions = {
	forward: List[String] = [],
	reply: Option[EmailReply] = None,
	tag: Map[String, String] = Map.empty(),
}
```

Everything a `Route` verdict does with one message. `reply` answers the
sender, and is applied first. Each `forward` destination, which must be a
verified destination address in the account, then gets the message, de-duplicated
without regard to case; at most 20 are allowed, and more is a handler fault.
`tag` is added to each forward as headers: a name starts with `X-` and holds only
letters, digits and `-`, and a value has no line break (a literal map that breaks
this is `bynk.email.bad_tag`, and a bad entry built at run time is dropped, with
its name logged and never written). Tags apply to forwards only, since a reply's
headers are the runtime's.

### `EmailVerdict`

```bynk,ignore
type EmailVerdict = enum {
	Accept,
	Reject(reason: String),
	Forward(to: String),
	Reply(message: EmailReply),
	Route(actions: EmailActions),
}
```

What a `from email` handler decides about a message, returned as
`Effect[EmailVerdict]` (the agency rule, as `QueueResult` is).
`Accept` handles it and nothing else happens; `Reject(reason)` refuses it
permanently with an SMTP rejection carrying `reason`; `Forward(to)` passes it
to one destination, which must be a verified destination address in the
account; `Reply(message)` answers the sender. `Route(actions)` does any
combination of these, `Forward(to)` and `Reply(m)` being shorthands for a
`Route` with only that action; a `Route` with nothing to do behaves as `Accept`.
A `Route` is applied reply first, then each forward; a refusal is logged and
the rest still run, the message is rejected (with the reason of the first
refusal) only when every action was refused, and handled when any succeeded,
because a forward cannot be taken back.

### `DmarcVerdict`

```bynk,ignore
type DmarcVerdict = enum {
	DmarcPass,
	DmarcFail,
	DmarcNone,
}
```

Whether the platform authenticated the sender's domain with DMARC, read from
the `Authentication-Results` header Cloudflare Email Routing prepends: only
the topmost, and only if it is from `mx.cloudflare.net`, is trusted. `DmarcNone`
is no verdict (the header is absent, is another server's, or reports none). The variants carry the `Dmarc`
prefix because a bare `None` would resolve to `Option`'s.

### `SenderIdentity`

```bynk,ignore
type SenderIdentity = {
	address: String,
	dmarc: DmarcVerdict,
}
```

The identity of the `Sender` actor, the default actor of a `from email`
handler: the envelope `address` and the platform's `dmarc` verdict on it.
The Worker's `email()` entry mints it from the envelope and Email Routing's
`Authentication-Results` header; a handler runs in a suite without a
minted identity today, so `s.identity` reads as `()` until that lands.

### `TraceOutcome`

```bynk,ignore
type TraceOutcome = enum {
	OutcomeOk,
	OutcomeException,
	OutcomeExceededCpu,
	OutcomeExceededMemory,
	OutcomeCanceled,
	OutcomeStreamDisconnected,
	OutcomeScriptNotFound,
	OutcomeUnknown,
}
```

How one invocation of a producer Worker ended, as the platform reports it to a `from tail`
handler. `OutcomeOk` is a run to completion (not an HTTP status: a Bynk handler fault is a `500`
response the platform may still call `ok`; read `TraceEvent.status` for the response);
`OutcomeException` an uncaught exception; `OutcomeExceededCpu` and `OutcomeExceededMemory` a
limit; `OutcomeCanceled` a client that went away; `OutcomeStreamDisconnected` a streamed
response cut off; `OutcomeScriptNotFound` an internal failure to load the script; and
`OutcomeUnknown` an outcome the platform did not set, **or one this build does not know**: the
decoder never rejects a batch for a new outcome string, it reads it as `OutcomeUnknown`. So the
enum is extensible, and a `match` on it needs a wildcard arm. The variants carry the `Outcome`
prefix because a bare `Ok` would resolve to `Result`'s.

### `TraceLevel`

```bynk,ignore
type TraceLevel = enum {
	LevelLog,
	LevelDebug,
	LevelInfo,
	LevelWarn,
	LevelError,
	LevelOther,
}
```

The level a producer's `console` call logged at, as the platform names it. `LevelOther` is any
level this build does not know (read, not rejected), so the enum is extensible. The variants carry
the `Level` prefix because a bare `Warn` or `Error` would resolve to `LogLevel`'s.

### `TraceRequest`

```bynk,ignore
type TraceRequest = {
	method: String,
	path: String,
}
```

The request a fetch-triggered producer invocation handled, **redacted by design**: the method and
the path, and nothing else. There are no headers (a tail event carries `authorization` and cookies
as `REDACTED` but passes every other header), no query string (a token in `?token=…` would be
passed on), and no `cf` object (it holds the client's geolocation). A later release may widen it;
this one does not.

### `TraceSchedule`

```bynk,ignore
type TraceSchedule = {
	cron: String,
	at: Instant,
}
```

The schedule a cron-triggered producer invocation ran for. `cron` is the cron expression as the
producer deployed it, and `at` is when the run was due. Cloudflare can put that some seconds into
the minute the expression names. A run can start later still, and `TraceEvent.at` is when it did.

### `TraceLog`

```bynk,ignore
type TraceLog = {
	level: TraceLevel,
	at: Option[Instant] = None,
	message: String,
}
```

One `console` call of a producer invocation. `message` is the call's arguments joined as text (an
object argument as its JSON text), so a Bynk `Logger.log` line, which writes JSON, arrives as that
JSON. It may be cut short: the platform limits how much of an invocation's logs it keeps.

### `TraceException`

```bynk,ignore
type TraceException = {
	name: String,
	message: String,
	at: Option[Instant] = None,
	stack: Option[String] = None,
}
```

One uncaught exception of a producer invocation: its `name`, its `message` and the `stack` the
platform sent with it, as text. Where the producer's source maps were uploaded, which is what
`bynk deploy` does unless told not to, Cloudflare has already mapped the frames it can, so a
handler's own frame names a `.bynk` line. A frame it could not map names generated code, as every
frame does in a local run. The stack opens with the message, which can carry user data. `None`
where the platform sent no stack.

### `TraceEvent`

```bynk,ignore
type TraceEvent = {
	outcome: TraceOutcome,
	scriptName: Option[String] = None,
	version: Option[String] = None,
	commit: Option[String] = None,
	at: Option[Instant] = None,
	request: Option[TraceRequest] = None,
	status: Option[Int] = None,
	schedule: Option[TraceSchedule] = None,
	logs: List[TraceLog] = [],
	exceptions: List[TraceException] = [],
}
```

What a `from tail` handler receives for each invocation of a producer Worker that names this
Worker as a tail consumer (`[deploy] tail_consumers`). `outcome` is how the run ended. `status` is
the response status of a fetch invocation, `None` for any other trigger; it sits beside `outcome`
because the two differ: a handler that returns a `500` is `OutcomeOk` with `status` 500.
`request` is `Some` only for a fetch invocation, and holds the method and path only. `schedule` is
`Some` only for a run a Cron Trigger started. `scriptName`
and `version` are the producer's name and deployed version where the platform reports them, and
`None` where it does not (a local `wrangler dev` reports no name). `commit` is the Git commit
`bynk deploy` built that version from, ending in `-dirty` when files had changes that were not
committed. A Worker names it only in a run that faulted or answered `500`; it is `None` in any
other, for a version deployed another way, and from outside Git. `at` is the invocation's start;
it is an `Option` because the platform types it as nullable. A test builds a `TraceEvent` directly:
every field after `outcome` has a default.

### `PgValue`

```bynk,ignore
type PgValue = enum {
	PgNull,
	PgInteger(value: Int),
	PgReal(value: Float),
	PgText(value: String),
	PgBytea(value: Bytes),
	PgBoolean(value: Bool),
	PgTimestamp(value: Instant),
	PgJson(value: String),
	PgNumeric(value: Decimal),
}
```

A value bound to a `$n` parameter of a `Postgres` statement. `PgInteger`
binds a whole number and `PgReal` a float; `PgText` binds text, `PgBytea` bytes
and `PgBoolean` a flag. `PgTimestamp` binds an `Instant` as a `timestamptz`.
`PgJson` binds JSON text and `PgNumeric` a `Decimal` as its canonical text, each as text
the server types from the column or cast it meets (`$1::jsonb`,
`$2::numeric`), so neither loses a digit to a float. The variants carry the
`Pg` prefix because a bare `Null`, `Integer`, `Real`, `Text` or `Boolean`
would resolve to `SqlValue`'s, and `Json` and `Timestamp` to a built-in.

### `PgRun`

```bynk,ignore
type PgRun = {
	rowCount: Int,
}
```

What a `Postgres.run` changed: the rows the statement inserted, updated or
deleted (or, for a `SELECT`, returned).

### `PgError`

```bynk,ignore
type PgError = enum {
	PgConstraint(sqlstate: String, message: String),
	PgSerialization(message: String),
	PgConnection(message: String),
	PgFailed(sqlstate: String, message: String),
}
```

Why a `Postgres` statement failed, with the SQLSTATE where Postgres gave
one. `PgConstraint` is an integrity-constraint violation (class `23`: a
unique, not-null, check or foreign-key violation), an outcome a handler
answers (with a `409`, say). `PgSerialization` is a serialization failure
(`40001`), which a retry may clear. `PgConnection` is a connection that could not
be made or was lost; its message names the driver's code and never the
host or the connection string. `PgFailed` is anything else, with its SQLSTATE
(empty when the driver reported none) and the database's message. Postgres has further failure
kinds, so a `match` over this type needs a wildcard. The variants carry the
`Pg` prefix because `Constraint` and `Failed` are `SqlError`'s.

### `PgStatement`

```bynk,ignore
type PgStatement = {
	sql: String,
	params: List[PgValue],
}
```

One statement of a `Postgres.transaction`: its SQL, a string literal, and
its positional parameters (`$1`, `$2`, …). It stays where it is built: it is
never stored, sent or decoded, since one from outside would carry SQL that
was never a literal.

### `PgReadError`

```bynk,ignore
type PgReadError = enum {
	PgSql(error: PgError),
	PgDecode(error: DecodeError),
}
```

Why a typed `Postgres` read (`select[T]`, `firstAs[T]`) failed: `PgSql` is
the statement's own failure, `PgDecode` a row that did not fit `T` (a
column whose value disagrees with its field's type). The variants carry the
`Pg` prefix because `Sql` and `Decode` are `SqlReadError`'s.

### `MySqlValue`

```bynk,ignore
type MySqlValue = enum {
	MySqlNull,
	MySqlInteger(value: Int),
	MySqlUnsigned(value: String),
	MySqlReal(value: Float),
	MySqlText(value: String),
	MySqlBytes(value: Bytes),
	MySqlBoolean(value: Bool),
	MySqlTimestamp(value: Instant),
	MySqlDateTime(value: String),
	MySqlJson(value: String),
	MySqlDecimal(value: Decimal),
}
```

A value bound to a `?` parameter of a `MySql` statement. `MySqlInteger`
binds a signed whole number and `MySqlReal` a float; `MySqlText` binds text
and `MySqlBytes` bytes. `MySqlBoolean` binds a flag as `1` or `0`, which is
what a `TINYINT(1)` column holds.

`MySqlUnsigned` binds an unsigned integer as its decimal digits, since an
`Int` is signed and a `BIGINT UNSIGNED` reaches past it; a value that is not
digits only is refused by the server. `MySqlDecimal` binds a `DECIMAL` as
text and `MySqlJson` binds JSON text for a `JSON` column, so neither loses a
digit to a float.

MySQL has two date and time types that Postgres does not, and Bynk does not
pretend they are one. `MySqlDateTime` binds the wall-clock text of a
`DATETIME` (`2026-11-12 09:30:00`), which has no time zone and is not an
instant. `MySqlTimestamp` binds an `Instant` as UTC text
(`2026-11-12 09:30:00.000`): right for a `DATETIME` column that holds UTC by
convention, and for a `TIMESTAMP` column only when the session's time zone is
UTC, since MySQL converts a `TIMESTAMP` through the session's zone.

The variants carry the `MySql` prefix so nothing collides with `PgValue`'s or
`SqlValue`'s.

### `MySqlRun`

```bynk,ignore
type MySqlRun = {
	rowCount: Int,
	insertId: Int,
}
```

What a `MySql.run` changed: `rowCount` is the rows the statement affected
(for a `SELECT`, returned), and `insertId` the `AUTO_INCREMENT` id of the
row it inserted, `0` when it inserted none. MySQL has no `RETURNING`, so
`insertId` is how a handler learns the key of the row it just wrote. An id
or a count past 2^53 cannot be an `Int`: `run` answers `Err(MySqlFailed(0, …))`
naming it, rather than a `0` that would mean "inserted none". Outside a
transaction the statement has still been applied, so do not retry on it
blindly; inside one, the failure rolls the transaction back.

### `MySqlError`

```bynk,ignore
type MySqlError = enum {
	MySqlConstraint(code: Int, message: String),
	MySqlSerialization(code: Int, message: String),
	MySqlConnection(message: String),
	MySqlFailed(code: Int, message: String),
}
```

Why a `MySql` statement failed, keyed on MySQL's error number. `MySqlConstraint`
is an integrity-constraint violation (`1062` duplicate key, `1048` a column
that cannot be null, `1452` and `1451` a foreign key, `3819` a check), an
outcome a handler answers (with a `409`, say). `MySqlSerialization` is a
deadlock (`1213`) or a lock wait timeout (`1205`), which a retry may clear.
`MySqlConnection` is a connection that could not be made or was lost; its
message names the driver's code and never the host, the user or the
password. `MySqlFailed` is anything else, with its error number (`0` when the
driver reported none) and the database's message. MySQL has further failure
kinds, so a `match` over this type needs a wildcard. The variants carry the
`MySql` prefix because `Constraint` and `Failed` are `SqlError`'s.

### `MySqlStatement`

```bynk,ignore
type MySqlStatement = {
	sql: String,
	params: List[MySqlValue],
}
```

One statement of a `MySql.transaction`: its SQL, a string literal, and its
positional parameters (`?`). It stays where it is built: it is never stored,
sent or decoded, since one from outside would carry SQL that was never a
literal.

### `MySqlReadError`

```bynk,ignore
type MySqlReadError = enum {
	MySqlSql(error: MySqlError),
	MySqlDecode(error: DecodeError),
}
```

Why a typed `MySql` read (`select[T]`, `firstAs[T]`) failed: `MySqlSql` is
the statement's own failure, `MySqlDecode` a row that did not fit `T` (a
column whose value disagrees with its field's type). The variants carry the
`MySql` prefix because `Sql` and `Decode` are `SqlReadError`'s.

### `R2`

```bynk,ignore
capability R2 {
	fn get(key: String) -> Effect[Option[Bytes]]
	fn head(key: String) -> Effect[Option[R2Object]]
	fn put(key: String, body: Bytes) -> Effect[R2Object]
	fn putWith(key: String, body: Bytes, options: R2Put) -> Effect[Option[R2Object]]
	fn delete(key: String) -> Effect[()]
	fn list(prefix: Option[String], cursor: Option[String]) -> Effect[R2Listing]
	fn getStream(key: String) -> Effect[Option[R2Body]]
	fn getRange(key: String, range: R2Range) -> Effect[Option[R2Partial]]
	fn getStreamIf(key: String, onlyIf: R2GetIf) -> Effect[R2Read]
	fn listWith(options: R2List) -> Effect[R2Listing]
	fn putStream(key: String, body: Stream[Bytes], size: Int) -> Effect[R2Object]
	fn putStreamWith(key: String, body: Stream[Bytes], size: Int, options: R2Put) -> Effect[Option[R2Object]]
	fn createUpload(key: String, options: R2UploadOptions) -> Effect[R2Upload]
	fn uploadPart(upload: R2Upload, partNumber: Int, body: Bytes) -> Effect[R2Part]
	fn completeUpload(upload: R2Upload, parts: List[R2Part]) -> Effect[R2Object]
	fn abortUpload(upload: R2Upload) -> Effect[()]
}
```

An R2 bucket: objects stored and read as `Bytes` or streamed, with
metadata, conditional writes and multipart uploads. Used only through a named instance,
`capability Archives = R2`, which binds as `R2_ARCHIVES`; a bare
`given R2` names no bucket and is refused. `@jurisdiction("eu")` (or
`"fedramp"` or `"us"`) pins the bucket's jurisdiction at creation.

`get`, `put` and `putWith` buffer the object in the Worker's memory, so
each should stay well under its 128 MB limit. `get` and `head` give `None`
for a missing key; `delete` is idempotent. `put` writes unconditionally.
`putWith` honours its `onlyIf` and gives `None` when the condition failed
(nothing written). `list` returns one page of up to 1000 objects (fewer
is possible: the cursor decides whether more remain) in key order,
optionally under a prefix; pass the previous page's `cursor` for the next.

Larger objects stream. `getStream` gives the object's metadata and its
body as a `Stream[Bytes]` (serve it with `RawStreamed`). `getRange` reads
a byte range of an object as a stream (video, audio, resumed downloads and
HTTP `Range` requests), `getStreamIf` reads only when an etag condition
holds and answers `NotModified` otherwise, and `listWith` lists with a
`delimiter`, giving the immediate children of a path as `prefixes`. `putStream` and
`putStreamWith` write a stream of exactly `size` bytes, which R2 needs to
know up front: a stream that holds more or fewer faults the write, and
nothing is stored.

A multipart upload builds one object from parts uploaded separately, in
any order and across requests: `createUpload`, an `uploadPart` per part
(numbered from 1, at most 10,000), then `completeUpload` with every part,
or `abortUpload`. Every part but the last must be the same size, and R2
needs at least 5 MiB; a completion R2 refuses faults.

Bucket names are scoped to the Cloudflare account, so `bynk deploy` names
each `<worker>-<capability, kebab>`, environment-qualified.

#### `R2.get`

```bynk,ignore
fn get(key: String) -> Effect[Option[Bytes]]
```

An operation of capability `R2`.

#### `R2.head`

```bynk,ignore
fn head(key: String) -> Effect[Option[R2Object]]
```

An operation of capability `R2`.

#### `R2.put`

```bynk,ignore
fn put(key: String, body: Bytes) -> Effect[R2Object]
```

An operation of capability `R2`.

#### `R2.putWith`

```bynk,ignore
fn putWith(key: String, body: Bytes, options: R2Put) -> Effect[Option[R2Object]]
```

An operation of capability `R2`.

#### `R2.delete`

```bynk,ignore
fn delete(key: String) -> Effect[()]
```

An operation of capability `R2`.

#### `R2.list`

```bynk,ignore
fn list(prefix: Option[String], cursor: Option[String]) -> Effect[R2Listing]
```

An operation of capability `R2`.

#### `R2.getStream`

```bynk,ignore
fn getStream(key: String) -> Effect[Option[R2Body]]
```

An operation of capability `R2`.

#### `R2.getRange`

```bynk,ignore
fn getRange(key: String, range: R2Range) -> Effect[Option[R2Partial]]
```

An operation of capability `R2`.

#### `R2.getStreamIf`

```bynk,ignore
fn getStreamIf(key: String, onlyIf: R2GetIf) -> Effect[R2Read]
```

An operation of capability `R2`.

#### `R2.listWith`

```bynk,ignore
fn listWith(options: R2List) -> Effect[R2Listing]
```

An operation of capability `R2`.

#### `R2.putStream`

```bynk,ignore
fn putStream(key: String, body: Stream[Bytes], size: Int) -> Effect[R2Object]
```

An operation of capability `R2`.

#### `R2.putStreamWith`

```bynk,ignore
fn putStreamWith(key: String, body: Stream[Bytes], size: Int, options: R2Put) -> Effect[Option[R2Object]]
```

An operation of capability `R2`.

#### `R2.createUpload`

```bynk,ignore
fn createUpload(key: String, options: R2UploadOptions) -> Effect[R2Upload]
```

An operation of capability `R2`.

#### `R2.uploadPart`

```bynk,ignore
fn uploadPart(upload: R2Upload, partNumber: Int, body: Bytes) -> Effect[R2Part]
```

An operation of capability `R2`.

#### `R2.completeUpload`

```bynk,ignore
fn completeUpload(upload: R2Upload, parts: List[R2Part]) -> Effect[R2Object]
```

An operation of capability `R2`.

#### `R2.abortUpload`

```bynk,ignore
fn abortUpload(upload: R2Upload) -> Effect[()]
```

An operation of capability `R2`.

### `RateLimit`

```bynk,ignore
capability RateLimit {
	fn allow(key: String) -> Effect[Bool]
}
```

A Workers Rate Limiting binding: a counter of calls per key over a fixed
window. Used only through a named instance that sets both,
`capability LoginLimit = RateLimit @limit(100) @period(60.seconds)`, which
binds as `RATELIMIT_LOGIN_LIMIT`; a bare `given RateLimit` sets neither
and is refused. The period is `10.seconds` or `60.seconds`, the platform's
only windows.

`allow(key)` counts one call for `key` and gives `true` while `key` is
within the limit, `false` once it is over (refuse the request, typically
with `TooManyRequests`). Counting is approximate: it is kept per Cloudflare
location and is eventually consistent, so it suits abuse and cost control,
not billing or exact quotas (use an agent for those). Each instance counts
on its own: `bynk deploy` gives it its own `namespace_id`.

#### `RateLimit.allow`

```bynk,ignore
fn allow(key: String) -> Effect[Bool]
```

An operation of capability `RateLimit`.

### `Queue`

```bynk,ignore
capability Queue {
	fn send(body: String) -> Effect[()]
	fn sendWith(body: String, options: QueueSend) -> Effect[()]
	fn sendBatch(bodies: List[String]) -> Effect[()]
	fn sendValue[T](message: T) -> Effect[()]
	fn sendValueWith[T](message: T, options: QueueSend) -> Effect[()]
	fn sendValueBatch[T](messages: List[T]) -> Effect[()]
}
```

A Cloudflare Queue to send messages to. Used only through a named instance
that names the queue, `capability OrderEvents = Queue @name("order-events")`,
which binds as `QUEUE_ORDER_EVENTS`; a bare `given Queue` names no queue and
is refused. The name is account-wide: every Worker that names the same
queue shares it, and a Bynk consumer reads it with
`service … from queue("order-events")`. `bynk deploy` creates the queue
when it is missing, environment-qualified as a consumer's is.

A body is JSON text, normally `Json.encode(value)`, and the consumer
decodes it with its message type; text that is not JSON faults the send.
`sendValue(message)` is `send(Json.encode(message))` for any `Codable`
value: it puts exactly the same message on the queue, encoding at the call
site (`Queue.sendValue(order)`). `sendBatch` sends its bodies in one call,
all or none. `sendValueWith(message, options)` and `sendValueBatch(messages)`
are `sendWith` and `sendBatch` for any `Codable` value, encoding at the call
site: the same messages, the same delay and the same all-or-none rule (a
message that cannot be encoded faults before anything is sent). The platform caps a
message at 128 KB and a batch at 100 messages and 256 KB; over a cap, the
send faults. Delivery is at least once and messages are stored by the
platform, so make consumers idempotent and keep secrets out of bodies.

#### `Queue.send`

```bynk,ignore
fn send(body: String) -> Effect[()]
```

An operation of capability `Queue`.

#### `Queue.sendWith`

```bynk,ignore
fn sendWith(body: String, options: QueueSend) -> Effect[()]
```

An operation of capability `Queue`.

#### `Queue.sendBatch`

```bynk,ignore
fn sendBatch(bodies: List[String]) -> Effect[()]
```

An operation of capability `Queue`.

#### `Queue.sendValue`

```bynk,ignore
fn sendValue[T](message: T) -> Effect[()]
```

An operation of capability `Queue`.

#### `Queue.sendValueWith`

```bynk,ignore
fn sendValueWith[T](message: T, options: QueueSend) -> Effect[()]
```

An operation of capability `Queue`.

#### `Queue.sendValueBatch`

```bynk,ignore
fn sendValueBatch[T](messages: List[T]) -> Effect[()]
```

An operation of capability `Queue`.

### `AnalyticsSqlStatistics`

```bynk,ignore
type AnalyticsSqlStatistics = {
	elapsedMs: Int,
	rowsRead: Int,
	bytesRead: Int,
}
```

What an Analytics SQL query cost to run, as the platform reports it: `elapsedMs`
the time it took, `rowsRead` and `bytesRead` what it scanned.

### `AnalyticsSqlResult`

```bynk,ignore
type AnalyticsSqlResult = {
	data: String,
	rows: Int,
	statistics: AnalyticsSqlStatistics,
}
```

The reply of `AnalyticsSql.query`: `data` is the result rows as JSON text, an array
of objects keyed by the selected column names, to read with `Json.decode` (the
columns and their types are the query's, not Bynk's, as `Ai.run`'s reply is the
model's); `rows` is how many there are, and `statistics` what the query cost.

### `AnalyticsSqlError`

```bynk,ignore
type AnalyticsSqlError = enum {
	SqlRetryable(message: String),
	SqlRejected(message: String),
}
```

Why an Analytics SQL query did not give a reply. The platform reports a failure
with a message and one fact, whether repeating the query may succeed, and that is
all this type says: `SqlRetryable` is a failure worth retrying with bounded
exponential backoff (a rate or capacity limit, a temporary outage), and
`SqlRejected` one that repeating will not fix (a query the engine refused, a
parameter Analytics SQL cannot take, a reply that is not the shape promised),
each with its message. Cloudflare changes what it reports over time, so a `match`
over this type needs a wildcard.

### `AnalyticsReadError`

```bynk,ignore
type AnalyticsReadError = enum {
	AnalyticsQuery(error: AnalyticsSqlError),
	AnalyticsDecode(error: DecodeError),
}
```

Why a typed Analytics read (`AnalyticsSql.select[T]`) failed: `AnalyticsQuery` is the
query's own failure, `AnalyticsDecode` a row that did not fit `T`. The names carry the
`Analytics` prefix because `Sql` and `Decode` are `SqlReadError`'s.

### `Analytics`

```bynk,ignore
capability Analytics {
	fn write(point: DataPoint) -> Effect[()]
	fn dataset() -> Effect[String]
}
```

A Workers Analytics Engine dataset to write events to. Used only through a
named instance, `capability Signups = Analytics`, which binds as
`ANALYTICS_SIGNUPS`; a bare `given Analytics` is refused. The dataset's
name is derived, never written: context `shop.cart`'s `Signups` writes to
`shop_cart_signups`, and to `shop_cart_signups_staging` under
`--env staging`. The platform creates it on the first write.

`write` checks the point against the platform's limits (see `DataPoint`)
and faults on a breach; a Worker invocation may write at most 250 points.
Writes are sent after the response, so one never delays it. Reading is done
with `AnalyticsSql`, and `dataset` names this dataset for the query:
`events.analyticsEngine.shop_cart_signups`, or `..._staging` under
`--env staging`, so a query never hard-codes the environment. Data is kept for three months and
readable with any account analytics token, so keep secrets and personal
data out of it.

#### `Analytics.write`

```bynk,ignore
fn write(point: DataPoint) -> Effect[()]
```

An operation of capability `Analytics`.

#### `Analytics.dataset`

```bynk,ignore
fn dataset() -> Effect[String]
```

An operation of capability `Analytics`.

### `AnalyticsSql`

```bynk,ignore
capability AnalyticsSql {
	fn query(dataset: String, sql: String, params: List[SqlValue]) -> Effect[Result[AnalyticsSqlResult, AnalyticsSqlError]]
}
```

Read analytics data with SQL, from the Worker's `[analytics]` binding: it needs no
API token. It is account-scoped and bound once per Worker, so it is used bare
(`given AnalyticsSql`) and has no named instances; only a Worker that uses it
declares the binding. It reads the datasets `Analytics.write` fills, and Cloudflare's
other analytics datasets, as `events.analyticsEngine.<DATASET>`.

`query(dataset, sql, params)` runs one `SELECT`. `dataset` is the name of an
`Analytics` instance in the handler's `given` (`AnalyticsSql.query(Signups, …)`),
and `sql` is a string literal, a `"""` block or a `String` constant bound to one, as
for `D1`, so no request data can reach the text and read another dataset or drop the
time bound. A `{dataset}` in the SQL is replaced with that instance's table,
`events.analyticsEngine.shop_cart_signups`, or `..._staging` under `--env staging`,
for the environment the Worker runs in; it may appear any number of times, or not at
all. Put values in `params`, a `List[SqlValue]`
bound to `$1`, `$2`, … by position, and never into the text of `sql`. A `Null`,
`Integer`, `Real`, `Text` or `Boolean` is taken (a `Real` that is not finite is
`SqlRejected`); a `Blob` has no Analytics SQL counterpart and is `SqlRejected` too,
before anything is sent. Named
`$name` parameters are not taken yet. A dataset's name is an identifier, which a
parameter cannot be, so `{dataset}` is the one value written into `sql`.

Cloudflare's rules for the SQL apply as they do to its own API: the query must carry a
lower time bound (`WHERE timestamp >= NOW() - INTERVAL '1' HOUR`), because the binding
exposes no separate time range; it must not name `accountTag` or `zoneTag`, because the
binding supplies the account; and it must not end in a `FORMAT` clause. The dialect is
deliberately limited; see Cloudflare's Analytics SQL reference.

The reply is an `AnalyticsSqlResult`, its `data` the rows as JSON text for `Json.decode`.
A failure is an `AnalyticsSqlError`: `SqlRetryable` when the platform says repeating
may succeed, `SqlRejected` when it does not. The call never retries by itself.

`select[T](instance, tail, params)` is the typed read, over `query`: `T` is a record, and
the compiler writes the `SELECT` list from it, so the columns are never counted by hand. A
field of `T` named after a field of the record `instance` is written with
(`Signups.writeValue(…)`) reads that field's column (`blob1 AS "plan"`); a field that is not
written is one the `tail` computes, named by an `AS` alias in a select list the tail
continues with a comma (`", sum(_sample_interval) AS n FROM {dataset} … GROUP BY country"`). The `tail`
is a literal, as for `query`, and starts at `FROM` or at that comma. A field that is neither
written nor an alias, or whose type does not read its column (text for a blob, a number for
a double), is a compile error naming it. The call gives `Result[List[T], AnalyticsReadError]`.

There is no local implementation of the binding: under `bynk dev` a query runs on
Cloudflare, against the deployed datasets, once you allow it, and `bynkc test` faults
until the call is stubbed (`stub AnalyticsSql.query(_, _, _) returns …`), so a test never
reaches Cloudflare.

#### `AnalyticsSql.query`

```bynk,ignore
fn query(dataset: String, sql: String, params: List[SqlValue]) -> Effect[Result[AnalyticsSqlResult, AnalyticsSqlError]]
```

An operation of capability `AnalyticsSql`.

### `EdgeCache`

```bynk,ignore
capability EdgeCache {
	fn purge(prefixes: List[String]) -> Effect[Bool]
}
```

Cloudflare's edge cache for this context's Worker (Workers Cache), and its
purge. Used only through a named instance, `capability Edge = EdgeCache`,
at most one per context; declaring it is what turns the cache on, so a bare
`given EdgeCache` is refused.

An opted-in Worker is served through the cache: a `2xx` from a `GET` with
`@cache(scope: public)` is stored at Cloudflare's edge and served from
there, without running the Worker, until its `max-age` runs out or it is
purged. Every other `GET` or `HEAD` response (a route without `@cache`, or
one that is not a `2xx`, a `404` included) is sent `Cache-Control:
no-store`, so nothing else is kept. A `public` response is shared with
every caller, even one sent to a request carrying `Authorization`, so a
`@cache(scope: public)` route here must be served by an open actor such as
`Visitor`.

`purge(prefixes)` removes every cached response whose path starts with one
of `prefixes`, everywhere, and gives `true` once Cloudflare has accepted the
purge, `false` when it refused one (purges are rate-limited at Cloudflare's
Free-tier limits on every plan), so the caller can retry. Each prefix is a
path starting with `/`, with no query and no control characters; anything
else faults. An empty list purges nothing and gives `true`.

The purge reaches the cache only from the Worker's own `fetch`, so it is
called from a service handler or what one calls; never from an agent, a
queue consumer or `on schedule` (whose purge Cloudflare accepts but which
clears nothing). Under `bynk dev` there is no edge cache: every request runs
the Worker, and `purge` gives `true` after logging that it did nothing.

#### `EdgeCache.purge`

```bynk,ignore
fn purge(prefixes: List[String]) -> Effect[Bool]
```

An operation of capability `EdgeCache`.

### `D1`

```bynk,ignore
capability D1 {
	fn all(sql: String, params: List[SqlValue]) -> Effect[Result[String, SqlError]]
	fn first(sql: String, params: List[SqlValue]) -> Effect[Result[Option[String], SqlError]]
	fn run(sql: String, params: List[SqlValue]) -> Effect[Result[SqlRun, SqlError]]
	fn batch(statements: List[SqlStatement]) -> Effect[Result[List[SqlRun], SqlError]]
}
```

A D1 database: SQLite, queried with SQL text and positional parameters
(`?1`, `?2`, …) bound from `SqlValue`s, never spliced into the text. The
SQL is a string literal, so data reaches a statement only as a parameter. Used
only through a named instance, `capability Orders = D1`, which binds as
`D1_ORDERS`; a bare `given D1` names no database and is refused.
`bynk deploy` creates the database, named `<worker>-<capability, kebab>`
and environment-qualified, and records its id.

Rows come back as JSON text for `Json.decodeSql`: `all` gives every row as
an array of objects keyed by column name (`Json.decodeSql[List[Row]]`),
`first` the first row as one object, or `None` when there is none. A blob
column arrives as base64, so a `Bytes` field decodes it. SQLite has no
boolean: a flag column arrives as `0` or `1`, which `Json.decodeSql` reads
at a `Bool` field. An integer past ±2^53 cannot be represented and fails
the decode.

`select[T]` and `firstAs[T]` read rows straight into a record `T`: the
argument is the statement from `FROM` on, a string literal that must not
itself begin with `SELECT`, and the compiler writes the column list from
`T`'s field names (each quoted), runs the statement and decodes the rows.
`select` gives `Result[List[T], SqlReadError]`, `firstAs` `Result[Option[T],
SqlReadError]`; `T` must be a row, as for `Json.decodeSql`.

`run` executes a write and reports what it changed. `batch` runs its
statements in order in one transaction: all apply, or none do and the
result is the failing statement's error. Every operation gives a
`SqlError` rather than faulting.

#### `D1.all`

```bynk,ignore
fn all(sql: String, params: List[SqlValue]) -> Effect[Result[String, SqlError]]
```

An operation of capability `D1`.

#### `D1.first`

```bynk,ignore
fn first(sql: String, params: List[SqlValue]) -> Effect[Result[Option[String], SqlError]]
```

An operation of capability `D1`.

#### `D1.run`

```bynk,ignore
fn run(sql: String, params: List[SqlValue]) -> Effect[Result[SqlRun, SqlError]]
```

An operation of capability `D1`.

#### `D1.batch`

```bynk,ignore
fn batch(statements: List[SqlStatement]) -> Effect[Result[List[SqlRun], SqlError]]
```

An operation of capability `D1`.

### `WorkerVersion`

```bynk,ignore
type WorkerVersion = {
	id: String,
	tag: Option[String],
	deployed: Instant,
}
```

The version of this Worker that is running, as `Version.current()`
reports it. `id` is the version's id, `tag` its tag (`None` when the
version was uploaded without one), and `deployed` when the version was
created.

### `Version`

```bynk,ignore
capability Version {
	fn current() -> Effect[WorkerVersion]
}
```

The running Worker's version, from Cloudflare's Version metadata binding.
It is bound once per Worker, so it is used bare (`given Version`) and has
no named instances. Only a Worker that uses it declares the binding.
`current()` gives the same value for every call in a deployment: report it
from a health route, or write it beside an `Analytics` point, to tell
which version served a request. Under `bynk dev` the id is local; in a
test the value is fixed (id `"test"`, no tag, `deployed` at the epoch) and
`stub Version.current() returns …` replaces it.

#### `Version.current`

```bynk,ignore
fn current() -> Effect[WorkerVersion]
```

An operation of capability `Version`.

### `ChatRole`

```bynk,ignore
type ChatRole = enum {
	System,
	User,
	Assistant,
}
```

Who said a `ChatMessage`. A `System` message sets how the model behaves, a
`User` message is what it is asked, and an `Assistant` message is an earlier
reply of the model, to carry a conversation. Cloudflare adds roles over
time, so a `match` over this type needs a wildcard.

### `ChatMessage`

```bynk,ignore
type ChatMessage = {
	role: ChatRole,
	content: String,
}
```

One message of a conversation for `Ai.generate`.

### `GenerateRequest`

```bynk,ignore
type GenerateRequest = {
	messages: List[ChatMessage],
	maxTokens: Option[Int] = None,
	temperature: Option[Float] = None,
	topP: Option[Float] = None,
	seed: Option[Int] = None,
}
```

The input of `Ai.generate`: the conversation so far in `messages`, which must
not be empty, and the sampling settings the platform's chat models share.
A setting left `None` is the model's own default. `maxTokens` caps the
length of the reply; `temperature` and `topP` shape how varied it is; `seed`
makes a run repeatable where the model supports it.

### `TokenUsage`

```bynk,ignore
type TokenUsage = {
	promptTokens: Int,
	completionTokens: Int,
}
```

The tokens a generation used: `promptTokens` read and `completionTokens`
written.

### `Generation`

```bynk,ignore
type Generation = {
	text: String,
	usage: Option[TokenUsage],
}
```

The reply of `Ai.generate`: the model's `text`, which is untrusted input,
and `usage` when the platform reported it (`None` when it did not).

### `AiError`

```bynk,ignore
type AiError = enum {
	ModelNotFound,
	InvalidInput(message: String),
	QuotaExceeded,
	Overloaded,
	BadReply(message: String),
	AiFailed(message: String),
}
```

Why a Workers AI call did not give a reply. `ModelNotFound` is a model id
the platform does not know, or has retired; `InvalidInput` is a request the
platform refused as malformed or too large, with its message; `QuotaExceeded`
is a usage limit of the account, or a model its plan does not include, so
back off or change the plan; `Overloaded` is the platform's temporary
capacity, worth retrying; `BadReply` is a reply that is not the shape the
operation promises (`generate` and `embed` only, never `run`), with what was
wrong; `AiFailed` is any other refusal, with the platform's message (the `Ai`
prefix because `Failed` is `SqlError`'s). Cloudflare adds error codes over
time, so a `match` over this type needs a wildcard.

### `Ai`

```bynk,ignore
capability Ai {
	fn run(model: String, input: String) -> Effect[Result[String, AiError]]
	fn generate(model: String, request: GenerateRequest) -> Effect[Result[Generation, AiError]]
	fn embed(model: String, texts: List[String]) -> Effect[Result[List[List[Float]], AiError]]
	fn runStream(model: String, input: String) -> Effect[Result[Stream[String], AiError]]
	fn generateStream(model: String, request: GenerateRequest) -> Effect[Result[Stream[String], AiError]]
}
```

Workers AI, from the Worker's `[ai]` binding: it needs no API token and no
account id. It is bound once per Worker, so it is used bare (`given Ai`)
and has no named instances. Only a Worker that uses it declares the
binding.

`run(model, input)` runs any model by its id (`"@cf/meta/llama-3.2-1b-instruct"`).
`input` is the model's JSON input as text, and the reply is the model's JSON
output as text, so a model Cloudflare ships tomorrow works today: build the
input with `Json.encode` and read the reply with `Json.decode`. An `input`
that is not a JSON object, or a `model` that is empty or has characters an
id never has, is a fault. A model that answers with binary data (an image,
say) is `AiFailed`: `run` carries JSON replies only.

`generate(model, request)` is chat-style text generation with the same
request and reply for every chat model: the text is read from the model's
`response`, or from `choices[0].message.content` for a model that answers in
that shape. `embed(model, texts)` gives one vector per text, in order, all of
one length, for a text-embedding model such as `"@cf/baai/bge-base-en-v1.5"`.
Both return `BadReply` when the platform answers but not in the promised
shape (a model that is not of that kind, say). An empty `messages` or `texts`
is a fault. `embed` does not check how many texts one call may carry: the
limit is the model's, and a call over it is `InvalidInput`. The embeddings use
the platform's default pooling, so an index built from them stays consistent.

`runStream(model, input)` is `run` with the reply streamed: the model's own
events, one element each, as the JSON text of that event (the shape is the
model's, so a handler that wants text deltas maps the stream and decodes each
event). The binding asks the model to stream; the terminal `[DONE]` marker
is consumed, not yielded. A refusal before the stream starts (an unknown
model, a usage limit) is the `Err`, so a handler can answer with an ordinary
response; a failure after the first event faults the stream, as a failing
producer aborts any stream. A model that does not stream is `AiFailed`. Like
every `Stream`, it is read once and cannot cross a service boundary: the
handler that calls `runStream` is the one that serves it, as in
`Streaming(events)`.

`generateStream(model, request)` is `generate` streamed, and what a chat UI
wants: the same `GenerateRequest`, and a `Stream[String]` of the text each
event added, ready for `Streaming(…)`. An event's text is its `response`, or
`choices[0].delta.content` for a model that answers in that shape; an event
that carries none and is a known non-text one (a `usage` report, a role-only
or finishing `choices` delta, an empty or `null` `response`) is skipped. Any
other event faults the stream, naming the event's top-level keys and never
its values, so a shape Cloudflare adds shows up as a fault and not as silent
empty text. A refusal before the first event is the `Err`, as for
`runStream`; token usage is not in the stream. It is read once, like every
`Stream`.

Workers AI is a remote service on your Cloudflare account, so a call
may be billed, and a model's reply is untrusted input like any other
user text. See Cloudflare's Workers AI pricing page for what applies,
and put a `RateLimit` in front of any handler an anonymous caller can reach.
Under `bynk dev` a call runs the model on Cloudflare. In a test every
operation faults until `stub Ai.run(_, _) returns …` replaces it, so a
test never reaches Workers AI.

#### `Ai.run`

```bynk,ignore
fn run(model: String, input: String) -> Effect[Result[String, AiError]]
```

An operation of capability `Ai`.

#### `Ai.generate`

```bynk,ignore
fn generate(model: String, request: GenerateRequest) -> Effect[Result[Generation, AiError]]
```

An operation of capability `Ai`.

#### `Ai.embed`

```bynk,ignore
fn embed(model: String, texts: List[String]) -> Effect[Result[List[List[Float]], AiError]]
```

An operation of capability `Ai`.

#### `Ai.runStream`

```bynk,ignore
fn runStream(model: String, input: String) -> Effect[Result[Stream[String], AiError]]
```

An operation of capability `Ai`.

#### `Ai.generateStream`

```bynk,ignore
fn generateStream(model: String, request: GenerateRequest) -> Effect[Result[Stream[String], AiError]]
```

An operation of capability `Ai`.

### `ImageFormat`

```bynk,ignore
type ImageFormat = enum {
	Jpeg,
	Png,
	Webp,
	Avif,
	Gif,
	Heic,
}
```

The format of a raster image. `Jpeg`, `Png`, `Webp`, `Avif` and `Gif` are
the formats `Images.transform` can write; `Heic` is read only, so asking
for it as an output is `InvalidImage`. Cloudflare adds formats over time, so
a `match` over this type needs a wildcard.

### `ImageFit`

```bynk,ignore
type ImageFit = enum {
	ScaleDown,
	Contain,
	Cover,
	Crop,
	Pad,
	Squeeze,
}
```

How a resize fits the image to `width` and `height`. `ScaleDown` (the
platform's default) shrinks to fit and never enlarges; `Contain` fits inside
the box; `Cover` fills the box and crops the overflow; `Crop` crops to the
box without scaling up; `Pad` fits inside the box and fills the rest;
`Squeeze` stretches to the box exactly. Cloudflare adds fits over time, so
a `match` over this type needs a wildcard.

### `ImageInfo`

```bynk,ignore
type ImageInfo = enum {
	Raster(format: ImageFormat, width: Int, height: Int, size: Int),
	Svg,
}
```

What `Images.info` reads from an image: `Raster` with its `format`, its
`width` and `height` in pixels and its `size` in bytes, or `Svg`, which the
platform reports without dimensions because it is not a grid of pixels.

### `Overlay`

```bynk,ignore
type Overlay = {
	image: Bytes,
	opacity: Option[Float] = None,
	top: Option[Int] = None,
	left: Option[Int] = None,
	bottom: Option[Int] = None,
	right: Option[Int] = None,
	repeat: Bool = false,
}
```

An image drawn over the one being transformed, from its `image` bytes. The
overlay is placed by an offset in pixels from `top`, `left`, `bottom` or
`right` (centred when none is given; `left` with `right`, or `top` with
`bottom`, is `InvalidImage`), blended at `opacity` from 0 to 1 (`None` is
fully opaque) and tiled across the image when `repeat` is true. Overlays are
drawn in order, the last on top. The overlay is not resized: size it first
with `Images.transform`.

### `TransformOptions`

```bynk,ignore
type TransformOptions = {
	width: Option[Int] = None,
	height: Option[Int] = None,
	fit: Option[ImageFit] = None,
	rotate: Option[Int] = None,
	blur: Option[Int] = None,
	overlays: List[Overlay] = [],
}
```

What `Images.transform` does to the image before it is written. `width` and
`height` are the target size in pixels, and `fit` says how the image fits
them; `rotate` turns it by 90, 180 or 270 degrees (before the resize, so
`width` and `height` refer to the rotated image); `blur` is a radius from 0
to 250; `overlays` are drawn on the result. A field left `None` is the
platform's default. A `width`, `height` or `blur` the platform refuses is
reported by the platform as `InvalidImage`, not checked here.

### `OutputOptions`

```bynk,ignore
type OutputOptions = {
	format: ImageFormat,
	quality: Option[Int] = None,
}
```

How `Images.transform` writes the result: the `format` (required, because
the platform has no default) and the `quality` from 1 to 100 for the formats
that take one (`None` is the platform's default).

### `ImageResult`

```bynk,ignore
type ImageResult = {
	body: Bytes,
	contentType: String,
}
```

A transformed image: its `body` (buffered whole in the Worker) and the
`contentType` the platform wrote it with, such as `image/webp`.

### `ImageStream`

```bynk,ignore
type ImageStream = {
	body: Stream[Bytes],
	contentType: String,
}
```

A transformed image as a stream, from `Images.transformStream`: the `body`
as chunks read as they are pulled, and the `contentType` the platform wrote
it with. The body can be read once (`collect`, `map`, or handed to
`RawStreamed`); a second read faults. A record carrying a stream is not
data: it can't be stored, sent or encoded.

### `ImagesError`

```bynk,ignore
type ImagesError = enum {
	InvalidImage(message: String),
	UnsupportedImage,
	ImageTooLarge,
	ImagesFailed(message: String),
}
```

Why an `Images` call did not give an image. `InvalidImage` is an input that
is not an image, or an option the call cannot honour, with the reason;
`UnsupportedImage` is a format the platform cannot read or write;
`ImageTooLarge` is an image over the platform's size or area limit (a
connection the platform lost mid-call is `ImagesFailed`, worth a retry); and
`ImagesFailed` is any other refusal, with the platform's message (the
`Image` prefix because `InvalidInput` is `AiError`'s and `Failed` is
`SqlError`'s). Cloudflare adds error codes over time, so a `match` over this
type needs a wildcard.

### `Images`

```bynk,ignore
capability Images {
	fn info(image: Bytes) -> Effect[Result[ImageInfo, ImagesError]]
	fn transform(image: Bytes, options: TransformOptions, output: OutputOptions) -> Effect[Result[ImageResult, ImagesError]]
	fn transformStream(image: Stream[Bytes], options: TransformOptions, output: OutputOptions) -> Effect[Result[ImageStream, ImagesError]]
}
```

Cloudflare Images, from the Worker's `[images]` binding: it resizes,
rotates, blurs, converts and draws on images in the Worker, with no URL and
no round trip to your zone. It is bound once per Worker, so it is used bare
(`given Images`) and has no named instances. Only a Worker that uses it
declares the binding.

`info(image)` reads an image's format and size without transforming it, and
Cloudflare does not bill it. An empty or non-image input is `InvalidImage`,
and a format this type does not name is `ImagesFailed`.

`transform(image, options, output)` reads `image` (any format the platform
reads, at most 20 MB), applies `options` and writes the result as `output`
says. The result is buffered whole; for a large image use `transformStream`.

`transformStream(image, options, output)` is `transform` over a stream: it
reads `image` as a `Stream[Bytes]` (read once, as any stream is) and gives
the result as an `ImageStream`, so a handler can serve it with
`RawStreamed` without holding the output. The input is still bounded by
the platform's limit, and the options are the same. A refusal before the
stream starts (a non-image, an option out of range) is the `Err`; a failure
after the first chunk faults the stream, as a failing producer aborts any
stream. The overlay images stay `Bytes`, since an overlay is small and a
stream cannot be read twice for `repeat`. Like every `Stream`, the result
cannot cross a service boundary: the handler that calls it is the one that
serves it. The image is untrusted input: an upload
can be a non-image or very large, so answer `InvalidImage` and
`ImageTooLarge` as the caller's mistake, and cap an upload with the request
body limit. An empty image, a `width` or `height` below 1, a `rotate` other
than 90, 180 or 270, an `opacity` outside 0 to 1, a `quality` outside 1 to 100
and an overlay positioned from both opposite edges are `InvalidImage`
without reaching the platform. Cloudflare's own limits are enforced by the
platform and reported as an `ImagesError`; see Cloudflare's Images limits
page for them.

Calls are billed by Cloudflare as unique transformations. See Cloudflare's
Images pricing page for what applies, and put a `RateLimit` in front of any
handler an anonymous caller can reach. Under `bynk dev` the binding runs
locally in a low-fidelity form that supports only `width`, `height`,
`rotate` and the output format, so `fit`, `blur`, `overlays`, `quality` and
some formats are not reproduced there; deploy to see production's output.
In a test every operation faults until `stub Images.transform(_, _, _)
returns …` replaces it, so a test never reaches the platform.

#### `Images.info`

```bynk,ignore
fn info(image: Bytes) -> Effect[Result[ImageInfo, ImagesError]]
```

An operation of capability `Images`.

#### `Images.transform`

```bynk,ignore
fn transform(image: Bytes, options: TransformOptions, output: OutputOptions) -> Effect[Result[ImageResult, ImagesError]]
```

An operation of capability `Images`.

#### `Images.transformStream`

```bynk,ignore
fn transformStream(image: Stream[Bytes], options: TransformOptions, output: OutputOptions) -> Effect[Result[ImageStream, ImagesError]]
```

An operation of capability `Images`.

### `StoredSecret`

```bynk,ignore
capability StoredSecret {
	fn get() -> Effect[Secret]
}
```

One secret of a Cloudflare Secrets Store, read as `StripeKey.get()`. A
Secrets Store is account-scoped: its secrets are shared across Workers,
rotated centrally and bound one per binding, which is what separates this
from `bynk.Secrets`, whose per-Worker secrets are portable. Used only
through a named instance that says which store and which secret,
`capability StripeKey = StoredSecret @store("payments") @secret("stripe-live")`,
which binds as `SECRET_STRIPE_KEY`; both annotations are required, and a
bare `given StoredSecret` is refused.

`bynk deploy` links the instance and never creates anything: it looks the
store up by name, records its id in `bynk.deploy.lock`, and fails, naming
the store and the secret, when either is missing (create the secret with
`wrangler secrets-store secret create`). The deploy needs
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, the token with
"Secrets Store: Read". `get` returns the value as a `Secret`, not an
`Option`: the binding exists only if the deploy found the secret, so an
absence at run time is a platform fault, not something a handler can act
on. A `Secret` has no text to log: read it with `reveal()` where the value
has to leave, or compare it with `matches`. Under `bynk dev`
the secret is read from the local store, and a test faults until
`stub StripeKey.get() returns …` gives it a value.

#### `StoredSecret.get`

```bynk,ignore
fn get() -> Effect[Secret]
```

An operation of capability `StoredSecret`.

### `Email`

```bynk,ignore
capability Email {
	fn send(message: EmailMessage) -> Effect[Result[String, EmailError]]
}
```

Outbound email through Cloudflare Email Service. Used only through a named
instance, `capability Mail = Email @allowedSenders(["orders@shop.example"])`,
which binds as `EMAIL_MAIL`, a `[[send_email]]` entry. The options are
all optional deploy-time policy: `@to("ops@shop.example")` pins every
message to one recipient, `@allowedRecipients([…])` limits the recipients
and `@allowedSenders([…])` limits the senders. An unknown annotation is
refused.

`send` returns the platform's message id, or an `EmailError` for an
outcome a handler acts on. A call that breaks a documented limit is a
programming error and faults before it reaches the platform: more than
50 recipients across `to`, `cc` and `bcc`, more than 32 attachments,
more than 25 MiB in total (attachments counted as base64, as the mail
carries them), no recipient at all, neither `text` nor
`html`, a reserved header (see `EmailMessage`) or a line break in a header's
name or value. Attachments go to the platform as bytes, not as base64
text, which it would deliver undecoded. Cloudflare is reported to add a
line break to the end of a `text/*` attachment, so its size or checksum
may differ on arrival. Message bodies and attachment content are never
logged by Bynk.

`bynk deploy` checks, for each `@allowedSenders` address, that its domain
has Email Sending enabled on the account, and fails naming the domain
when it does not; it never configures a domain. It needs
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`. Without
`@allowedSenders`, an unverified `from` surfaces at run time as
`SenderNotVerified`.

A handler that sends mail is a spam relay if anyone can call it: put a
`RateLimit` in front of it. A test records every sent `EmailMessage` without a stub, so
`expect Mail.send called with …` works, and a stub can force an
`EmailError`.

#### `Email.send`

```bynk,ignore
fn send(message: EmailMessage) -> Effect[Result[String, EmailError]]
```

An operation of capability `Email`.

### `Postgres`

```bynk,ignore
capability Postgres {
	fn all(sql: String, params: List[PgValue]) -> Effect[Result[String, PgError]]
	fn first(sql: String, params: List[PgValue]) -> Effect[Result[Option[String], PgError]]
	fn run(sql: String, params: List[PgValue]) -> Effect[Result[PgRun, PgError]]
	fn transaction(statements: List[PgStatement]) -> Effect[Result[List[PgRun], PgError]]
}
```

A Postgres database reached through Cloudflare Hyperdrive, over postgres.js:
SQL text and positional parameters (`$1`, `$2`, …) bound from `PgValue`s,
never spliced into the text. The SQL is a string literal, so data reaches
a statement only as a parameter. Used only through a named instance,
`capability Main = Postgres`, which binds as `HYPERDRIVE_MAIN`, a
`[[hyperdrive]]` entry; a bare `given Postgres` names no database and is
refused. Experimental.

`bynk deploy` makes the Hyperdrive configuration, from the connection
string in the environment variable `[deploy.hyperdrive.Main]
connection_env` names in `bynk.toml`, or adopts one named by `config_id`;
the generated `wrangler.toml` carries a placeholder `id` it replaces.
`bynk dev` reads the local connection string from the variable
`[dev.hyperdrive.Main] connection_env` names. A connection string is never
written to `bynk.toml` (see "Connect an existing Postgres database" in the
Book).

Rows come back as JSON text for `Json.decode`: `all` gives every row as an
array of objects keyed by column name, `first` the first row as one object,
or `None` when there is none. `int8` (`bigint`) and `numeric` arrive as
strings, so nothing past 2^53 is lost; `timestamptz` as ISO-8601 text;
`bytea` as base64 (a `Bytes` field decodes it); `json` and `jsonb` nested as
JSON. A `boolean` arrives as `true` or `false`, not `0` or `1`.

`select[T]` and `firstAs[T]` read rows straight into a record `T`: the
argument is the statement from `FROM` on, a string literal that must not
itself begin with `SELECT`, and the compiler writes the column list from
`T`'s field names (each quoted in Postgres style: double quotes, an
embedded quote doubled), runs the statement and decodes the rows. `select`
gives `Result[List[T], PgReadError]`, `firstAs` `Result[Option[T],
PgReadError]`. A row field is an `Int`, `Float`, `String`, `Bool`, `Bytes`,
`Decimal` or `Instant` (or a refined or opaque type over one, or an
`Option` of either). An `Int` reads an `int8` that arrives as text, and an
`Instant` reads the ISO-8601 text of a `timestamptz`, with any offset.

`transaction` runs its statements in order on one connection, in one
transaction: all apply, or none do and the result is the failing
statement's error. It runs a fixed list; a read that decides a later write
needs an interactive transaction, which this does not offer.

`run` executes a write and reports the rows it changed. Every operation
gives a `PgError` rather than faulting. Each statement uses its own
connection, opened and closed around it, and Cloudflare allows six
simultaneous connections per Worker invocation, so a `par` over more than
six queries waits for its turn.

#### `Postgres.all`

```bynk,ignore
fn all(sql: String, params: List[PgValue]) -> Effect[Result[String, PgError]]
```

An operation of capability `Postgres`.

#### `Postgres.first`

```bynk,ignore
fn first(sql: String, params: List[PgValue]) -> Effect[Result[Option[String], PgError]]
```

An operation of capability `Postgres`.

#### `Postgres.run`

```bynk,ignore
fn run(sql: String, params: List[PgValue]) -> Effect[Result[PgRun, PgError]]
```

An operation of capability `Postgres`.

#### `Postgres.transaction`

```bynk,ignore
fn transaction(statements: List[PgStatement]) -> Effect[Result[List[PgRun], PgError]]
```

An operation of capability `Postgres`.

### `MySql`

```bynk,ignore
capability MySql {
	fn all(sql: String, params: List[MySqlValue]) -> Effect[Result[String, MySqlError]]
	fn first(sql: String, params: List[MySqlValue]) -> Effect[Result[Option[String], MySqlError]]
	fn run(sql: String, params: List[MySqlValue]) -> Effect[Result[MySqlRun, MySqlError]]
	fn transaction(statements: List[MySqlStatement]) -> Effect[Result[List[MySqlRun], MySqlError]]
}
```

A MySQL (or MariaDB) database reached through Cloudflare Hyperdrive, over
mysql2: SQL text and positional parameters (`?`) bound from `MySqlValue`s.
The SQL is a string literal, so data reaches a statement only as a
parameter. Used only through a named instance, `capability Legacy = MySql`,
which binds as `HYPERDRIVE_LEGACY`, a `[[hyperdrive]]` entry; a bare
`given MySql` names no database and is refused. Experimental.

`@tls("…")` sets how Hyperdrive secures its connection to the database:
`"required"` (the default), `"verify-ca"` or `"verify-identity"`. Anything
else is refused. The Worker's own connection to Hyperdrive is not part of
it. `bynk deploy` sends the mode with the config it makes; the two `verify`
modes need a CA certificate the account holds, which `bynk deploy` does not
upload, so such an instance takes a config that exists (`config_id` in
`[deploy.hyperdrive.Legacy]`).

Deploy and `bynk dev` work as for `Postgres`: the connection string is
named by `[deploy.hyperdrive.Legacy] connection_env` in `bynk.toml` and is a
secret, a `mysql://user:password@host:3306/database` URL. A statement's
parameters are substituted by the driver as escaped literals (mysql2's
`query`) and not sent as a prepared statement, so `LIMIT ?, ?` works and a
statement survives Hyperdrive's transaction pooling. `??` (mysql2's
identifier placeholder) is not supported.

Rows come back as JSON text for `Json.decode`: `all` gives every row as an
array of objects keyed by column name, `first` the first row as one object,
or `None` when there is none. A `BIGINT` (signed or unsigned) and a `DECIMAL`
arrive as strings, so nothing past 2^53 is lost; a `TINYINT(1)` arrives as
`true` or `false` (any other `TINYINT` as a number); a `BLOB` as base64; a
`JSON` column nested. `DATETIME`, `TIMESTAMP` and `DATE` arrive as the
server's text, `2026-11-12 09:30:00`, with no zone on it: a `String` field
reads it and an `Instant` field refuses it.

`select[T]` and `firstAs[T]` read rows straight into a record `T`: the
argument is the statement from `FROM` on, a string literal that must not
itself begin with `SELECT`, and the compiler writes the column list from
`T`'s field names (each quoted with backticks, an embedded backtick
doubled), runs the statement and decodes the rows. `select` gives
`Result[List[T], MySqlReadError]`, `firstAs` `Result[Option[T],
MySqlReadError]`.

`transaction` runs its statements in order on one connection, in one
transaction: all apply, or none do and the result is the failing
statement's error. It runs a fixed list; a read that decides a later write
needs an interactive transaction, which this does not offer. `run`
executes a write and reports the rows it changed and the id it inserted.
Every operation gives a `MySqlError` rather than faulting. Each statement
uses its own connection, and Cloudflare allows six simultaneous connections
per Worker invocation.

#### `MySql.all`

```bynk,ignore
fn all(sql: String, params: List[MySqlValue]) -> Effect[Result[String, MySqlError]]
```

An operation of capability `MySql`.

#### `MySql.first`

```bynk,ignore
fn first(sql: String, params: List[MySqlValue]) -> Effect[Result[Option[String], MySqlError]]
```

An operation of capability `MySql`.

#### `MySql.run`

```bynk,ignore
fn run(sql: String, params: List[MySqlValue]) -> Effect[Result[MySqlRun, MySqlError]]
```

An operation of capability `MySql`.

#### `MySql.transaction`

```bynk,ignore
fn transaction(statements: List[MySqlStatement]) -> Effect[Result[List[MySqlRun], MySqlError]]
```

An operation of capability `MySql`.

### `Vector`

```bynk,ignore
type Vector = {
	id: String,
	values: List[Float],
	metadata: Option[String] = None,
	namespace: Option[String] = None,
}
```

One vector of a `Vectorize` index: its `id` (at most 64 bytes), its `values`
(as many numbers as the index has dimensions), the `namespace` it lives in
when it has one, and `metadata`, a JSON object as text (`Json.encode` writes
it, `Json.decode` reads it back). A property can be filtered on only when
the index declares it in `@indexed`.

### `VectorOf`

```bynk,ignore
type VectorOf[M] = {
	id: String,
	values: List[Float],
	metadata: Option[M] = None,
	namespace: Option[String] = None,
}
```

One vector to write with typed metadata: a `Vector` whose `metadata` is a
value of `M`, which `upsertValue` encodes with `M`'s codec. `getByIds` and a
query's matches give the metadata as text; `queryValue` and `getByIdsValue`
read it as `M` for each vector on its own, so a vector stored by an older
version of `M` is one `Err`, not a failed query.
Keep the properties a query filters on plain (not `Option`): an `Option` is
written as a tagged object, as `Json.encode` writes it, so a filter on it
would never match.

### `MetaValue`

```bynk,ignore
type MetaValue = enum {
	MetaText(value: String),
	MetaNumber(value: Float),
	MetaFlag(value: Bool),
}
```

A metadata value a `Condition` compares a property with: text, a number or
a flag.

### `FilterOp`

```bynk,ignore
type FilterOp = enum {
	FilterEq(value: MetaValue),
	FilterNe(value: MetaValue),
	FilterLt(value: MetaValue),
	FilterLte(value: MetaValue),
	FilterGt(value: MetaValue),
	FilterGte(value: MetaValue),
	FilterAnyOf(values: List[MetaValue]),
	FilterNoneOf(values: List[MetaValue]),
}
```

How a `Condition` compares a property with a value: equal, not equal, less
than, at most, greater than, at least, one of a list, or none of a list.
The platform allows a range over text or numbers only, and a lower and an
upper bound on one property together, not other mixes; it refuses the
rest as `VectorInvalidInput`.

### `Condition`

```bynk,ignore
type Condition = {
	field: String,
	op: FilterOp,
}
```

One test of a `Vectorize` query: the metadata property `field` (a dot nests, as in
`"author.name"`) against `op`. A query's conditions all have to hold.
The property has to be declared in the index's `@indexed`, and a vector
only matches once it was written after that index existed. A text property
is indexed by its first 64 bytes only.

### `MetadataScope`

```bynk,ignore
type MetadataScope = enum {
	Omit,
	Indexed,
	All,
}
```

How much metadata a `Vectorize` query returns: `Omit` none (the default),
`Indexed` only the `@indexed` properties, `All` every property. `All` costs
the platform more work and lowers how many matches one query may return.

### `QueryOptions`

```bynk,ignore
type QueryOptions = {
	topK: Int = 5,
	returnValues: Bool = false,
	returnMetadata: MetadataScope = MetadataScope.Omit,
	namespace: Option[String] = None,
	filter: List[Condition] = [],
}
```

The options of `Vectorize.query`. `topK` is how many matches to return
(5 unless set; the platform caps it, and caps it lower when `returnValues`
is set or `returnMetadata` is `All`, and says so as `VectorInvalidInput`).
`namespace` restricts the query to one namespace. `filter` is a list of
conditions that must all hold.

### `VectorMatch`

```bynk,ignore
type VectorMatch = {
	id: String,
	score: Float,
	values: Option[List[Float]],
	metadata: Option[String],
	namespace: Option[String],
}
```

One match of `Vectorize.query`: the vector's `id` and its `score`, whose
meaning depends on the index's metric (a larger cosine score is nearer; a
smaller euclidean distance is nearer). `values`, `metadata` (a JSON object
as text) and `namespace` are present when the query asked for them and the
vector has them.

### `VectorMatchOf`

```bynk,ignore
type VectorMatchOf[M] = {
	id: String,
	score: Float,
	values: Option[List[Float]],
	metadata: Option[Result[M, DecodeError]],
	namespace: Option[String],
}
```

One match of `Vectorize.queryValue[M]`: a `VectorMatch` whose `metadata` is
read as `M`, on its own. `metadata` is `None` when the vector has none or the
query omitted it, `Some(Ok(m))` when it reads as `M`, and `Some(Err(e))` when it
does not (a vector written by an older shape of `M`): the match is still here
and the rest are unaffected. The error names the path, what was expected and the
JSON kind found, never the stored value, so it is safe to log.

### `VectorReadOf`

```bynk,ignore
type VectorReadOf[M] = {
	id: String,
	values: List[Float],
	metadata: Option[Result[M, DecodeError]],
	namespace: Option[String],
}
```

One vector read by `Vectorize.getByIdsValue[M]`: a `Vector` whose `metadata` is
read as `M`, on its own, as in `VectorMatchOf[M]`.

### `Mutation`

```bynk,ignore
type Mutation = {
	id: String,
}
```

The receipt of a write: its `id`. A write is asynchronous. It is queryable
after the platform has processed it, which takes some seconds, so a handler
that writes and then queries in the same request will not see its own write.

### `IndexInfo`

```bynk,ignore
type IndexInfo = {
	dimensions: Int,
	metric: Option[String],
}
```

An index's configuration, as `Vectorize.describe` reports it: its
`dimensions`, and its `metric` when the platform reports one (a real index's
`describe` does not, so it is normally `None`; the declaration states it).

### `VectorError`

```bynk,ignore
type VectorError = enum {
	DimensionMismatch(message: String),
	VectorInvalidInput(message: String),
	VectorRateLimited,
	VectorFailed(message: String),
}
```

Why a Vectorize call did not succeed. `DimensionMismatch` is a vector or
query whose length is not the index's dimensions, with the platform's
message; `VectorInvalidInput` is a request the platform refused as malformed
or over a limit (a bad filter, too large a `topK`, too large a batch or too
much metadata); `VectorRateLimited` is a rate limit, worth retrying later;
`VectorFailed` is any other refusal, with the platform's message. The
`Vector` prefix is because `InvalidInput` is `AiError`'s, `RateLimited`
`EmailError`'s and `Failed` `SqlError`'s. Cloudflare adds error cases over
time, so a `match` over this type needs a wildcard.

### `Vectorize`

```bynk,ignore
capability Vectorize {
	fn upsert(vectors: List[Vector]) -> Effect[Result[Mutation, VectorError]]
	fn insert(vectors: List[Vector]) -> Effect[Result[Mutation, VectorError]]
	fn upsertValue[M](vectors: List[VectorOf[M]]) -> Effect[Result[Mutation, VectorError]]
	fn query(vector: List[Float], options: QueryOptions) -> Effect[Result[List[VectorMatch], VectorError]]
	fn getByIds(ids: List[String]) -> Effect[Result[List[Vector], VectorError]]
	fn deleteByIds(ids: List[String]) -> Effect[Result[Mutation, VectorError]]
	fn describe() -> Effect[Result[IndexInfo, VectorError]]
}
```

A Vectorize index: vectors with an id, searched by similarity. Used only
through a named instance that states the index's fixed shape,
`capability Docs = Vectorize @dimensions(768) @metric("cosine")`, which
binds as `VECTORIZE_DOCS`, a `[[vectorize]]` entry; both annotations are
required, and a bare `given Vectorize` is refused. `@metric` is `"cosine"`,
`"euclidean"` or `"dot-product"`. Experimental.

An index's dimensions and metric cannot change once it exists, so they are
written next to the code that depends on them. `@indexed(["category:string",
"year:number"])` lists the metadata properties a query may filter on (at
most 10, each `name:type` with the type `string`, `number` or `boolean`).
Metadata indexes should exist before the vectors that carry the property.

`upsert` writes vectors, replacing any with the same id in full; `insert`
writes only vectors whose id is new. `upsertValue(vectors)` is `upsert` with
the metadata of each `VectorOf[M]` encoded by `M`'s codec, as
`Queue.sendValue` encodes a message. `query(vector, options)` returns the
nearest matches, best first. `getByIds` reads vectors back, `deleteByIds`
removes them, and `describe` reports the index's dimensions and metric.
`queryValue[M](vector, options)` and `getByIdsValue[M](ids)` are `query` and
`getByIds` with each vector's metadata read as `M` on its own: the metadata
of a `VectorMatchOf[M]` (or `VectorReadOf[M]`) is `Option[Result[M,
DecodeError]]`, so one stale vector is an `Err` for that match and the rest
still read. They read what `upsertValue` writes (`M`'s tagged JSON), and the
text operations stay for metadata written outside Bynk. A query that returns
only the `@indexed` properties (`returnMetadata: Indexed`) reads as `M` only if
`M` has just those fields: use `All` with a typed read.
Metadata is JSON text: write it with `Json.encode` and read it with
`Json.decode`, so a vector stored by an older version of the program can be
skipped or repaired instead of failing the query. The embeddings of
`Ai.embed` are the usual `values`; an index must be queried with the same
model and pooling it was built with.

A write returns a `Mutation` and is visible to queries only after the
platform has processed it. Every operation gives a `VectorError` rather
than faulting, except a call on an index that does not exist, which is a
platform fault.

Vectorize is a remote service on your Cloudflare account, so a call may be
billed; see Cloudflare's Vectorize pricing page for what applies, and put a
`RateLimit` in front of any handler an anonymous caller can reach.

In a test each instance is an in-memory index built from its declaration,
so a test never reaches Cloudflare and a retrieval flow (store, filter,
rank) runs. It ranks exactly where production ranks approximately, and a
write is visible at once where production takes some seconds; those are
its two differences. It enforces the dimensions, namespaces, insert versus
upsert, all eight filter operators and the platform limits as of
2026-11-13 (a limit it refuses is a `VectorInvalidInput`). A filter on a
property that is not in `@indexed` faults, naming the difference, because
production silently matches nothing for it. `stub Docs.query(_, _) returns …`
still replaces any operation.

#### `Vectorize.upsert`

```bynk,ignore
fn upsert(vectors: List[Vector]) -> Effect[Result[Mutation, VectorError]]
```

An operation of capability `Vectorize`.

#### `Vectorize.insert`

```bynk,ignore
fn insert(vectors: List[Vector]) -> Effect[Result[Mutation, VectorError]]
```

An operation of capability `Vectorize`.

#### `Vectorize.upsertValue`

```bynk,ignore
fn upsertValue[M](vectors: List[VectorOf[M]]) -> Effect[Result[Mutation, VectorError]]
```

An operation of capability `Vectorize`.

#### `Vectorize.query`

```bynk,ignore
fn query(vector: List[Float], options: QueryOptions) -> Effect[Result[List[VectorMatch], VectorError]]
```

An operation of capability `Vectorize`.

#### `Vectorize.getByIds`

```bynk,ignore
fn getByIds(ids: List[String]) -> Effect[Result[List[Vector], VectorError]]
```

An operation of capability `Vectorize`.

#### `Vectorize.deleteByIds`

```bynk,ignore
fn deleteByIds(ids: List[String]) -> Effect[Result[Mutation, VectorError]]
```

An operation of capability `Vectorize`.

#### `Vectorize.describe`

```bynk,ignore
fn describe() -> Effect[Result[IndexInfo, VectorError]]
```

An operation of capability `Vectorize`.

### `SearchHit`

```bynk,ignore
type SearchHit = {
	id: String,
	score: Float,
	text: String,
	key: String,
	timestamp: Option[Int],
	metadata: Option[String],
}
```

One retrieved chunk of an `AiSearch` instance: the chunk's `id`, its `score`
(0 to 1, larger is a closer match), its `text`, and where it came from: `key`
is the source file's path or the page's URL, `timestamp` the source item's
unix time in milliseconds when the platform reports one (a `timestamp`
condition in `SearchOptions.filter` compares in the same unit), and `metadata` the item's custom
metadata as a JSON object in text (`None` when it has none). The text is
indexed content, so treat it as untrusted input.

### `RetrievalType`

```bynk,ignore
type RetrievalType = enum {
	Vector,
	Keyword,
	Hybrid,
}
```

How an `AiSearch` query finds chunks: by `Vector` (meaning), by `Keyword`
(words), or `Hybrid`, both together. The platform's default is `Hybrid`.

### `SearchOptions`

```bynk,ignore
type SearchOptions = {
	maxResults: Option[Int] = None,
	matchThreshold: Option[Float] = None,
	retrieval: Option[RetrievalType] = None,
	rewriteQuery: Bool = false,
	rerank: Bool = false,
	filter: List[Condition] = [],
}
```

The options of `AiSearch.search` and `AiSearch.answer` (for `answer` they
shape its retrieval step). A setting left `None` or `false` leaves the
platform's own default in place: `maxResults` is how many chunks to return
(1 to 50, 10 unless set), `matchThreshold` the least score a chunk may have
(0 to 1, 0.4 unless set), and `retrieval` how chunks are found. `rewriteQuery`
has the instance rewrite the question for better retrieval, and `rerank`
has it reorder the chunks with a reranking model; both use the models the
platform picks. `filter` is a list of conditions on the items' attributes
(`folder`, `timestamp`, `filename`) and on the instance's custom metadata
(at most five fields), and every condition must hold. A text value is
matched on its first 64 bytes only. Out-of-range values are refused as
`SearchInvalidInput`.

### `SearchAnswer`

```bynk,ignore
type SearchAnswer = {
	text: String,
	hits: List[SearchHit],
	usage: Option[TokenUsage],
}
```

The reply of `AiSearch.answer`: the generated `text`, which is untrusted
input, the `hits` it was grounded on, and the `usage` of the generation when
the platform reported it.

### `SearchError`

```bynk,ignore
type SearchError = enum {
	SearchInvalidInput(message: String),
	SearchRateLimited,
	SearchQuotaExceeded,
	SearchFailed(message: String),
}
```

Why an AI Search call did not give a reply. `SearchInvalidInput` is a
request the platform refused as malformed or out of range (a bad filter or
option), with its message; `SearchRateLimited` is a rate limit, worth
retrying later; `SearchQuotaExceeded` is a usage limit of the account;
`SearchFailed` is any other refusal, or a reply that is not the shape the
operation promises, with a message. The `Search` prefix is because
`InvalidInput` is `AiError`'s, `RateLimited` `EmailError`'s, `QuotaExceeded`
`AiError`'s and `Failed` `SqlError`'s. Cloudflare adds error cases over time,
so a `match` over this type needs a wildcard.

### `AiSearch`

```bynk,ignore
capability AiSearch {
	fn search(query: String, options: SearchOptions) -> Effect[Result[List[SearchHit], SearchError]]
	fn answer(messages: List[ChatMessage], options: SearchOptions) -> Effect[Result[SearchAnswer, SearchError]]
}
```

An AI Search instance: a managed retrieval service that indexes a data source
(an R2 bucket, a website, files uploaded to it) and answers from it. Used
only through a named instance that names it,
`capability Kb = AiSearch @instance("support-docs")`, which binds as
`AI_SEARCH_KB`, an `[[ai_search]]` entry; the annotation is required, and a
bare `given AiSearch` is refused. Experimental.

The instance is not created by Bynk. It is configured by whoever owns it (the
data source, the models, the chunking, how it is kept in sync), so you create
it in the Cloudflare dashboard, with `wrangler` or the REST API, and the
Worker only queries it. The name is used as written in every environment.
To fill an instance backed by an R2 bucket, write the files with `R2.put`;
the instance indexes them on its own schedule, so a freshly written file is
not searchable at once, and a query against an instance that has indexed
nothing yet is an empty list, not an error.

`search(query, options)` returns the best-matching chunks, best first, for a
handler that shows results or builds its own prompt (with `Ai.generate`).
`answer(messages, options)` retrieves the same way and has the instance's own
generation model write the reply from the conversation, which must not be
empty; a `SearchAnswer` carries the text, the chunks it used and the token usage.
The generation model is the instance's setting and a call cannot override
it. Every operation gives a `SearchError` rather than faulting, except a call
on an instance that does not exist, which is a platform fault.

AI Search is a remote service on your Cloudflare account, so a call may be
billed; see Cloudflare's AI Search pricing page for what applies, and put a
`RateLimit` in front of any handler an anonymous caller can reach. Under
`bynk dev` a call goes to the deployed instance on Cloudflare. In a test every
operation faults until `stub Kb.search(_, _) returns …` replaces it, so a test
never reaches AI Search; to test retrieval logic, use `Vectorize`, which
has an in-memory double.

#### `AiSearch.search`

```bynk,ignore
fn search(query: String, options: SearchOptions) -> Effect[Result[List[SearchHit], SearchError]]
```

An operation of capability `AiSearch`.

#### `AiSearch.answer`

```bynk,ignore
fn answer(messages: List[ChatMessage], options: SearchOptions) -> Effect[Result[SearchAnswer, SearchError]]
```

An operation of capability `AiSearch`.

### `ContainerError`

```bynk,ignore
type ContainerError = enum {
	StartFailed(message: String),
	Unavailable,
	Timeout,
	Network,
}
```

Why a `Container` call did not succeed. `StartFailed` is a container that
would not start, or whose port never listened, with a message; `Unavailable`
is the platform declining to start another instance (the account's limits);
`Timeout` is a start or a call that took too long; `Network` is a failure
reaching the instance. Cloudflare adds error cases over time, so a `match`
over this type needs a wildcard.

### `Container`

```bynk,ignore
capability Container {
	fn send(instance: String, req: Request) -> Effect[Result[Response, ContainerError]]
	fn receiveBytes(instance: String, req: Request) -> Effect[Result[BytesResponse, ContainerError]]
	fn sendBytes(instance: String, req: Request, body: Bytes) -> Effect[Result[BytesResponse, ContainerError]]
}
```

A container: a server in a Docker image, run on Cloudflare and reached over
HTTP on one port. Used only through a named instance,
`capability Renderer = Container @build("containers/renderer") @port(8080)`,
which binds as `CONTAINER_RENDERER`, a Durable Object class the compiler
generates; a bare `given Container` is refused. `@build` is the
project-relative directory that holds the `Dockerfile`, and `@port` the
port its server listens on; both are required. Experimental.

`@sleepAfter(5.minutes)` stops an idle container after that long (more than
zero, at most 6 hours); left out, the platform stops it shortly after the
instance goes inactive, with no figure to rely on. `@instanceType` is
`"lite"` (the default), `"standard-1"`, `"standard-2"`, `"standard-3"` or
`"standard-4"`. `@forward(["API_KEY"])` names Worker secrets the container's
process reads from its environment: every process and dependency in the
image can read them, and Bynk cannot scope them further.

`send(instance, req)` sends `req` to the container named `instance` and
returns its response; `receiveBytes` returns the body as `Bytes`, and
`sendBytes` sends `body` as the request body (`req.body` must be `None`).
`Request`, `Response` and `BytesResponse` are `bynk`'s, so a context that
calls them also writes `consumes bynk`. The URL's host is not used for
routing, but the URL must be absolute, and the container sees it.

`instance` is the name of one container instance, one process: the same
name reaches the same instance, and a new name starts a new one. It is a
runtime value, so a handler can use one per tenant, and it is not a secret:
names appear in Cloudflare's dashboards and logs. A name that is empty, over
256 bytes or holds a control character faults the call. The first call to an
instance starts its container, which takes noticeable time, longer for a
larger image. A container is not storage: its disk is ephemeral.

A container has no internet access: Bynk always starts it with outbound
access off. Images must be built for `linux/amd64` and live in Cloudflare's
registry. `bynk.cloudflare` puts no ceiling on instances: names are chosen
by the caller and only the account's limits apply, so choose `@sleepAfter`
and `@instanceType` with that in mind. A running container costs money; see
Cloudflare's Containers pricing and limits pages for what applies. A slow
call from inside an agent handler holds that agent's queue, so call from a
service and hand the result to the agent.

Deploy with `wrangler deploy` (Docker running).
In a test every operation faults until `stub Renderer.send(_, _) returns …`
replaces it, so a test never starts a container.

#### `Container.send`

```bynk,ignore
fn send(instance: String, req: Request) -> Effect[Result[Response, ContainerError]]
```

An operation of capability `Container`.

#### `Container.receiveBytes`

```bynk,ignore
fn receiveBytes(instance: String, req: Request) -> Effect[Result[BytesResponse, ContainerError]]
```

An operation of capability `Container`.

#### `Container.sendBytes`

```bynk,ignore
fn sendBytes(instance: String, req: Request, body: Bytes) -> Effect[Result[BytesResponse, ContainerError]]
```

An operation of capability `Container`.

### `MtlsCertificate`

```bynk,ignore
capability MtlsCertificate {
	fn send(req: Request) -> Effect[Result[Response, FetchError]]
	fn receiveBytes(req: Request) -> Effect[Result[BytesResponse, FetchError]]
	fn sendBytes(req: Request, body: Bytes) -> Effect[Result[BytesResponse, FetchError]]
}
```

An outbound call that presents one of your account's client certificates, for
an origin that requires mutual TLS: the server proves its identity and so
does the Worker, during the handshake. Used only through a named instance
that names the certificate,
`capability Backend = MtlsCertificate @certificate("acme-client")`, which
binds as `MTLS_BACKEND`; a bare `given MtlsCertificate` names no certificate
and is refused.

The certificate is uploaded to the account by its owner (Wrangler's
`mtls-certificate upload`, the dashboard or the API) and is named there;
`@certificate` names it, as written in every environment. The deploy links to
it by that name and never uploads it: its private key never reaches Bynk or
the Worker. A name that no uploaded client certificate carries, or that more
than one carries, fails the deploy with the problem named.

`send` has `Fetch.send`'s shape and rules: the same `Request` (its headers
checked the same way, refused as `InvalidHeader` before anything is sent),
the same `Response`, and `Network` when the call itself fails, which includes
a handshake the origin refuses. Unlike `Service`, the URL's host is the
destination: this is a real outbound call, and the certificate is presented
to whatever origin the URL names. A status the origin returns, 5xx included,
is an `Ok` response.

Cloudflare does not support presenting a certificate to an origin that is a
proxied zone on Cloudflare; the call fails with a `520`. See Cloudflare's
mTLS bindings page for the current rules. There is no local simulation of
the binding: `bynk dev` runs it on Cloudflare, once you allow it, and
`bynkc test` faults until the call is stubbed, so a test never reaches the
origin.

`receiveBytes` and `sendBytes` are `Fetch`'s byte forms over the same
certificate: the response body as `Bytes`, and a `Bytes` request body (which
`req.body` must then leave `None`), each with `Fetch`'s defaults for the
timeout and redirects.

`Request`, `Response`, `BytesResponse` and `FetchError` are `bynk`'s types, so
a context that calls them also writes `consumes bynk` to name them.

#### `MtlsCertificate.send`

```bynk,ignore
fn send(req: Request) -> Effect[Result[Response, FetchError]]
```

An operation of capability `MtlsCertificate`.

#### `MtlsCertificate.receiveBytes`

```bynk,ignore
fn receiveBytes(req: Request) -> Effect[Result[BytesResponse, FetchError]]
```

An operation of capability `MtlsCertificate`.

#### `MtlsCertificate.sendBytes`

```bynk,ignore
fn sendBytes(req: Request, body: Bytes) -> Effect[Result[BytesResponse, FetchError]]
```

An operation of capability `MtlsCertificate`.

### `TcpError`

```bynk,ignore
type TcpError = enum {
	Refused,
	Timeout,
	Closed,
	Reset,
	TlsFailed,
	Disallowed,
	LimitExceeded,
	Other(message: String),
}
```

Why a `Tcp` call did not complete. Cloudflare's runtime reports a connect that
fails with one message whatever the cause (a closed port, a refused address, a
certificate that does not verify, a name that resolves somewhere private), so
`bynk` does not guess one: a failed connect, and a failed TLS handshake under
`@tls(on)`, are `Other(message)`, carrying the platform's text for a person to
read, never to `match` on. Only what the runtime can tell is told:
`Disallowed` is a destination the platform refuses outright (it throws at once,
as for port 25), `Timeout` is the instance's `@timeout` running out on the
connect or on a read, `Closed` is the peer ending the stream before a whole
message arrived, `Reset` is a read failing on a connection that was open,
`TlsFailed` is a handshake that failed or stalled after `startTls()`, and
`LimitExceeded` is a line, an `until` or an `all` longer than the limit it was
given. The platform may name more causes later, so a `match` over this type
needs a wildcard.

### `TlsConn`

```bynk,ignore
type TlsConn = {
	held: Stream[Bytes],
}
```

An open TLS connection, from `Tcp.withConnection` on an instance declared
`@tls(on)`, or from `startTls()` on a `TcpConn`. It exists only inside the
closure `withConnection` runs, and is closed when that closure finishes: it
cannot be returned, stored or sent. It carries a stream, so it is not data;
nothing about it can be written or read by a program but the operations of
its kernel (`send`, `sendSecret`, `readLine`, `readExactly`, `readUntil`,
`readAll`, `stream`, `sendStream`, `peer`). `sendSecret` is the only way to
write a `Secret`, and it exists only on a TLS connection.

### `TcpConn`

```bynk,ignore
type TcpConn = {
	held: Stream[Bytes],
}
```

An open plaintext connection, from `Tcp.withConnection` on an instance declared
`@tls(off)` or `@tls(starttls)`. It has `TlsConn`'s operations except
`sendSecret`, so a `Secret` cannot be written to it, and on a `@tls(starttls)`
instance it has `startTls()`, which gives the `TlsConn` to carry on with. The
`TcpConn` is dead once it has been upgraded.

### `Tcp`

```bynk,ignore
capability Tcp {
	fn withConnection[T](f: TlsConn -> Effect[T]) -> Effect[Result[T, TcpError]]
}
```

Outbound TCP to a destination fixed at its declaration: `capability Cache =
Tcp @host(CACHE_HOST) @port(6379) @tls(on) @timeout(2.seconds)`. The host and
port are written out or are constants (a constant's value may come from
`bynk.toml` per environment, `env(NAME)`), never computed from a request, so
nothing a request carries can steer a connection. A bare `given Tcp` names no
destination and is refused, and `Tcp` is refused in an agent: an open socket
pins a Durable Object in memory and bills its duration.

`withConnection(f)` is the only way to open a connection: it connects, runs
`f` with the connection, and closes it when `f` finishes or faults. `f` is a
closure, which a capability operation otherwise cannot take; this is the one
exception, for an operation that runs the closure inside the call. The
connection is a `TlsConn` under `@tls(on)` (the default) and a `TcpConn`
under `@tls(off)` or `@tls(starttls)`, and `f`'s result cannot contain
either (`bynk.tcp.connection_escapes`).

Every connect and every read is bounded by `@timeout` (10 seconds when you
write none, at most 120), which is also how a `startTls()` against a server
that does not speak TLS fails: Cloudflare gives it no error, it just stalls.
Each `connect()` counts as a subrequest. Postgres and MySQL belong to
Hyperdrive, HTTP to `Fetch` and `Upstream`, and mail to Email Workers: port
25 is refused (`bynk.tcp.port_25`).

#### `Tcp.withConnection`

```bynk,ignore
fn withConnection[T](f: TlsConn -> Effect[T]) -> Effect[Result[T, TcpError]]
```

An operation of capability `Tcp`.

### `Kv = WorkersKv`

```bynk,ignore
provides Kv = WorkersKv
```

### `Service = WorkersService`

```bynk,ignore
provides Service = WorkersService
```

### `R2 = WorkersR2`

```bynk,ignore
provides R2 = WorkersR2
```

### `RateLimit = WorkersRateLimit`

```bynk,ignore
provides RateLimit = WorkersRateLimit
```

### `Queue = WorkersQueue`

```bynk,ignore
provides Queue = WorkersQueue
```

### `Analytics = WorkersAnalytics`

```bynk,ignore
provides Analytics = WorkersAnalytics
```

### `EdgeCache = WorkersEdgeCache`

```bynk,ignore
provides EdgeCache = WorkersEdgeCache
```

### `D1 = WorkersD1`

```bynk,ignore
provides D1 = WorkersD1
```

### `Version = WorkersVersion`

```bynk,ignore
provides Version = WorkersVersion
```

### `Ai = WorkersAi`

```bynk,ignore
provides Ai = WorkersAi
```

### `Images = WorkersImages`

```bynk,ignore
provides Images = WorkersImages
```

### `StoredSecret = WorkersStoredSecret`

```bynk,ignore
provides StoredSecret = WorkersStoredSecret
```

### `Email = WorkersEmail`

```bynk,ignore
provides Email = WorkersEmail
```

### `Postgres = WorkersPostgres`

```bynk,ignore
provides Postgres = WorkersPostgres
```

### `MySql = WorkersMySql`

```bynk,ignore
provides MySql = WorkersMySql
```

### `Vectorize = WorkersVectorize`

```bynk,ignore
provides Vectorize = WorkersVectorize
```

### `Container = WorkersContainer`

```bynk,ignore
provides Container = WorkersContainer
```

### `AiSearch = WorkersAiSearch`

```bynk,ignore
provides AiSearch = WorkersAiSearch
```

### `MtlsCertificate = WorkersMtls`

```bynk,ignore
provides MtlsCertificate = WorkersMtls
```

### `AnalyticsSql = WorkersAnalyticsSql`

```bynk,ignore
provides AnalyticsSql = WorkersAnalyticsSql
```

### `Tcp = WorkersTcp`

```bynk,ignore
provides Tcp = WorkersTcp
```

## Source

`bynk/cloudflare.bynk`, as the toolchain embeds it:

{{#stdlib-source bynk.cloudflare}}
