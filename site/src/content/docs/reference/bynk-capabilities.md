---
title: "First-party `bynk` capabilities"
---
Bynk ships a small set of capabilities with the compiler, under the reserved
`bynk` namespace. You consume them like any capability — `consumes` the unit,
then `given` the capability in the handlers that need it — but you never declare
or provide them: the toolchain injects the implementation for the target
platform. The `bynk` root namespace is reserved, so your own code can never
collide with it.

There are three units:

| Unit | Consume with | Portability |
|---|---|---|
| **`bynk`** | `consumes bynk { … }` | Portable — the same source runs on the `cloudflare` and `node` platforms. |
| **`bynk.cloudflare`** | `consumes bynk.cloudflare { … }` | Platform-locked — consuming it pins the deployment unit to Cloudflare. |
| **`bynk.crypto`** *(experimental)* | `consumes bynk.crypto { … }` | Portable — `cloudflare`, `node` and `browser`, over Web Crypto. |

For *why* a capability is the unit of outside-world access, see
[Understand the capability model](/book/concepts/effects-and-capabilities/understand-the-capability-model/);
for the general `capability` / `provides` / `given` rules, see
[Capabilities & providers](/reference/capabilities/).

## The portable surface — `bynk`

`consumes bynk { … }` brings these into scope. They are implemented identically
on every platform (the host `Date.now`, `crypto`, `fetch`, `console`,
environment), so code that stays on this surface is portable.

| Capability | Operations |
|---|---|
| **`Clock`** | `now() -> Effect[Instant]` — the current instant (an absolute point in time; epoch-millis under the hood). |
| **`Random`** | `uuid() -> Effect[Uuid]` · `int(lo: Int, hi: Int) -> Effect[Int]` (lo-inclusive, hi-exclusive) · `bytes(n: Int) -> Effect[Bytes]` — `n` random bytes. `int` is **not** for secrets; use `bytes`. |
| **`Logger`** | `info(msg: String) -> Effect[()]` · `error(msg: String) -> Effect[()]` · `warn(msg: String) -> Effect[()]` · `debug(msg: String) -> Effect[()]` · `log(level: LogLevel, msg: String, fields: Map[String, String]) -> Effect[()]` — a structured record (experimental). See [Log levels and structured fields](#log-levels-and-structured-fields). |
| **`Fetch`** | `send(req: Request) -> Effect[Result[Response, FetchError]]` — an outbound HTTP request · `sendWith(req: Request, options: FetchOptions) -> Effect[Result[Response, FetchError]]` — with a timeout and a redirect policy (experimental) · `receiveBytes(req: Request, options: FetchOptions) -> Effect[Result[BytesResponse, FetchError]]` · `sendBytes(req: Request, body: Bytes, options: FetchOptions) -> Effect[Result[BytesResponse, FetchError]]` — binary bodies (experimental) · `receiveStream(req: Request, options: FetchOptions) -> Effect[Result[StreamResponse, FetchError]]` · `sendStream(req: Request, body: Stream[Bytes], options: FetchOptions) -> Effect[Result[StreamResponse, FetchError]]` — streamed bodies (experimental). See [Timeouts and redirects](#timeouts-and-redirects), [Binary bodies](#binary-bodies) and [Streamed bodies](#streamed-bodies). |
| **`Secrets`** | `get(name: String) -> Effect[Option[Secret]]` — read a secret from the platform's store; `None` if unset. A [`Secret`](#the-secret-type) has no text to print: read it with `reveal()` or compare it with `matches`. |
| **`Locale`** | `current() -> Effect[LocaleTag]` — the locale to render messages in. On Cloudflare, negotiated from the request's `Accept-Language` against a context's message bundle; a fixed `"en"` on every other platform, and on Cloudflare without a detectable bundle. See [Understand localisation](/book/concepts/localisation/understand-localisation/). |
| **`Idempotency`** | `dedup[T, K: Key](key: K) -> Effect[Option[T]]` · `remember[T, K: Key](key: K, value: T, expiresAfter: Duration) -> Effect[()]` · `claim[K: Key](key: K, expiresAfter: Duration) -> Effect[Claim]` — mechanical dedup for at-least-once senders (a retried command, a resent webhook). See below. |
| **`Events`** | `emit[E](event: E) -> Effect[()]` — emit an `event` declared by the calling context. On Workers each event is sent to the queue of every subscriber whose pattern admits it (at least once, from completion for a service emitter and from the commit for an agent), and the emitter does not wait for a subscriber. See below. |

`Fetch` sends a request over the public internet. On Cloudflare that holds even
when the URL is another Worker on the same account, such as a sibling Bynk
service's `workers.dev` address, because every emitted Worker carries the
`global_fetch_strictly_public` compatibility flag (see
[`[workers]`](/reference/tooling/manifest/#workers)). Contexts in the same project don't
need `Fetch` for each other: `consumes` reaches them through Service Bindings.

### Naming `bynk`'s types in a commons

A commons names the types `bynk` exports as `transparent` (`Uuid`, `CronSchedule`,
`Method`, `Request`, `Response`, `FetchError`, `LogLevel`, `Claim`, and the other
data types its surface lists) with no `consumes`, since a commons has none. A
shared constant or function can then carry one:

```bynk,ignore
commons ops.schedules

const Nightly: CronSchedule = "0 2 * * *"

fn parseId(raw: String) -> Result[Uuid, ValidationError] {
  Uuid.of(raw)
}
```

The compiler reaches `bynk` for the commons by a type-only clause that selects the
names the file writes, so the unit gains no capability and stays pure. Three rules
bound it:

- **Capabilities are not types.** `Clock`, `Logger`, `Fetch` and the others are
  not nameable in a commons. Naming one is `bynk.resolve.unknown_type`, and the
  error says it is a capability: a context uses one with `consumes bynk { Clock }`
  and `given`.
- **Only `bynk`'s transparent types.** An opaque type, or a type of another
  first-party adapter (`bynk.cloudflare`, `bynk.crypto`), is not reached, so a
  commons does not depend on a platform.
- **A name the commons declares is its own.** A commons that declares `type File`,
  or a sum with a variant `File`, or that `uses` a commons that does, keeps that
  declaration and reaches no `bynk` type of the name.

A context that `uses` the commons gets the constant and the functions, and still
writes `consumes bynk { … }` for any `bynk` type it names itself.

### The `Secret` type {#the-secret-type}

`Secrets.get` and `StoredSecret.get` return a `Secret`, not a `String`. A `Secret` is
a value read from the platform's secret store, built so it cannot leak by accident:

- **It has no string form.** `"{token}"` is refused, and a `Secret` is not `Codable`, so
  `Json.encode` refuses it, and it is not a `Key`, so it cannot key a `Map` or a `Set`.
- **It cannot be stored, sent or returned.** A `Secret` is refused as an event or `store`
  field, as a sum-variant payload and as a handler parameter or result
  (`bynk.types.secret_at_boundary`). A record may have a `Secret` field, which `Json.decode`
  fills (below), directly or through a record or a `List` or `Option` of one; the record is then
  refused wherever it would cross a boundary, and a sum-variant payload that holds one is refused. Keep a
  `Secret` in a local binding and use it where it is read. A capability operation may take or
  return one, which is how `Secrets.get` produces it.
- **It cannot be compared with `==`.** Text comparison stops at the first differing
  character, so how long it takes tells a caller how much of a guess was right.
  `==` and `!=` on a `Secret`, or on a type that holds one, is
  `bynk.types.secret_not_comparable`.
- **It is never written in source.** `Secret.of("…")` with a string literal or a `const`
  is valid only inside a test case body, where it stands in for a secret the platform
  would supply; anywhere else it is `bynk.secret.literal_in_source`. Its `of` returns the
  `Secret` directly: there is no predicate to fail.

#### A credential obtained at run time {#a-credential-obtained-at-run-time}

An OAuth, GitHub App or JWT flow produces a credential the program did not write and the
platform did not supply. There are two ways to keep it a `Secret`, and neither makes it a
`String`.

A token exchange's reply is **decoded** into a record with a `Secret` field. `Json.decode`
(of a `Fetch` response's body, say) fills the field from the JSON string, and nothing
encodes one back: `Json.encode` of the record is `bynk.types.json_uncodable`.

```bynk,fragment
type InstallationToken = {
	token: Secret,
	expires_at: Int,
}

fn authorise(body: String) -> Option[Authorization] {
	match Json.decode[InstallationToken](body) {
		Ok(t) => Some(t.token.bearer()),
		Err(_) => None,
	}
}
```

A credential the program **computes**, such as a JWT it signed with `Crypto.sign`, is made
a `Secret` with `Secret.of(expr)`, in a context as well as in a test case, when `expr` is
not a compile-time constant:

```bynk,fragment
fn bearer_for(jwt: String) -> Authorization {
	Secret.of(jwt).bearer()
}
```

A string literal or a `const` argument outside a test case is refused,
`bynk.secret.literal_in_source`, so a secret is never written in source. The check also follows an
immutable `let` in the same body back to a string literal, a `const`, or text built only of those
(`let t = "…"` then `Secret.of(t)`, a chain of such `let`s, or one in an interpolation hole). It
does not follow a call, a parameter, a value decoded or read at run time, a field, or a value that
only some branch makes, and a later `let` or a parameter of the same name ends the trail, so it
guards against writing a secret in source by accident and is not a proof that none is.

Four methods use one:

| Method | Result |
|---|---|
| `reveal()` | the secret's text, as a `String`. The one deliberate exit: write it where the value has to leave. |
| `matches(candidate: String)` | `true` if `candidate` is the secret. It takes the same time however the two differ, and never returns early on a length mismatch. |
| `bearer()` | the `Authorization` `Bearer <secret>`, to set as a request's `authorization`. |
| `basic(user: String)` | the `Authorization` `Basic <user:secret>` (RFC 7617), with this secret as the password. A `user` holding `:` or a control character is not a Basic user and faults. |

An `Authorization` carries a secret into `Fetch` without ever being text. It has every
restriction a `Secret` has (no string form, not `Eq`, a `Key` or `Codable`, never stored,
sent or returned) and a program has no reader of it: `Fetch.send` is the one place it is revealed.
It has `matches(other: Authorization)`, which compares in constant time and is available everywhere, so a
suite can assert on the credential a request carries (see [Assert on a
credential](/reference/testing/#assert-on-a-credential)), and `reveal()` inside a test case only
(`bynk.secret.authorization_reveal_outside_test` elsewhere). Set it as `authorization: Some(token.bearer())`:

```bynk,fragment
let res <- Fetch.send(Request {
	method: Get,
	url: "https://api.example.test/me",
	authorization: Some(token.bearer()),
})
```

A secret with a stray newline makes `Fetch.send` return `Err(InvalidHeader)` before anything is
sent. Header values in `Request.headers` stay `String`, so a credential put there is written
with a visible `reveal()`.

At run time a `Secret` is a wrapper whose `toString`, `toJSON` and inspection all render
as `<secret>`, so one that reaches a log line or a thrown error's message through a path
the checker cannot see still shows no text. A failing test prints `<secret>` for one too.

```bynk
context gate

consumes bynk { Secrets }

service api from http {
	on POST("/admin/:token") (token: String)
		-> Effect[HttpResult[String]]
		by Visitor
		given Secrets
	{
		let expected <- Secrets.get("ADMIN_TOKEN")
		match expected {
			Some(secret) => if secret.matches(token) { Ok("welcome") } else { Ok("denied") },
			None => Ok("denied"),
		}
	}
}
```

### The `Idempotency` capability

`Idempotency` makes at-least-once delivery (a retried command, a resent webhook) safe. It is also the habit to carry into event subscribers: a Workers event subscriber already runs once per `eventId`, but claiming `env.eventId` is still the habit for the Bundle target and for a duplicate you cause yourself:
check `dedup` for a cached outcome, and on a miss, cache the value you compute with
`remember` so a later call with the same key gets it back instead of recomputing:

```bynk,ignore
on reserve(orderId: OrderId) -> ReserveOutcome given Idempotency {
  let cached <- Idempotency.dedup[ReserveOutcome](orderId)
  match cached {
    Some(outcome) => outcome,
    None => {
      let outcome = ... compute the real outcome ...
      let _ <- Idempotency.remember[ReserveOutcome](orderId, outcome, 24.hours)
      outcome
    }
  }
}
```

The **key** may be any [`Key`](/reference/types/#keys) type: a `String`, a typed id such as
`OrderId`, a record, a sum, an `Int`. A type that is not a key (a `Float`, a `Map`, a record
holding one) is `bynk.types.not_keyable`, because two such keys could not be told apart. Two
keys of one type share an entry exactly when they are `==`. A key that is text (a `String`, or
a refined or opaque `String`) is stored as it is written, so entries made with
`Json.encode(id)` or any other string still match; any other key is stored under the canonical
encoding value collections use, with a `k:` prefix. Keys of *different* types are not kept
apart: a `String` key spelled `k:…`, or two records of different types with the same fields,
can land on one entry in the same handler. Do not build a text key from untrusted input if a
typed key of the same handler could have the same encoding; give each key its own type and
keep client-supplied text out of the `k:` prefix. Type `K` is inferred from the key, so you
write only the type arguments no argument determines:
`Idempotency.dedup[Quote](deliveryKey)`.

Both operations are written with their type argument here (`dedup[ReserveOutcome]`,
`remember[ReserveOutcome]`). `dedup` has no argument that mentions `T`, so it is always written;
`remember` takes `T` from its `value` argument, so `Idempotency.remember(key, outcome, 1.hour)`
infers it (see [Capabilities & providers](/reference/capabilities/#generic-operations)). Calling
`dedup` alone does **not** cache anything — `remember` is what writes the entry, so
forgetting to call it after a cache miss means that key is recomputed every time, not an
error.

The cached type must be **`Codable`**: the value is stored as its JSON encoding, so a
function, an effect or `()` is a compile error at the call site (cache a `Bool` as a presence
marker rather than `()`). A stored value that no longer decodes as the type you ask for, such
as one an older deploy wrote with another shape, reads as a **miss** (`None`), with a warning
on the runtime console, not as a fault: `dedup` is a cache, and the next `remember` replaces
the entry.

On **Cloudflare** `dedup`, `remember` and `claim` are durable and shared between isolates: a
Worker that calls any of them gets a D1 database with no declaration (see
[the idempotency database](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#the-idempotency-database)),
holding claims and remembered values, and each call costs one round trip to it. On Node and
in the browser they are an in-memory map, lost on restart and not shared between instances.
`dedup` then `remember` is still check-then-act: use `claim` for work that must run once.

A remembered value larger than about 1 MB is not stored on Cloudflare (a warning is logged
and the handler carries on), because `dedup` is a cache. Keys are scoped to the calling
function or handler, so a generic helper that wraps `dedup`/`remember` shares one key space
across every caller of that helper: include whatever tells the callers apart in the key.

#### `claim`: first delivery wins

`dedup` then `remember` is check-then-act: two deliveries of one key that arrive together
can both miss and both run. `claim` is the race-free form. The first call for a key
returns `Claimed`, and every later call within `expiresAfter` returns `AlreadyClaimed`:

```bynk,ignore
consumes bynk { Idempotency, Claim }

on POST("/hooks/:id") (id: String) -> Effect[HttpResult[String]] by Visitor given Idempotency {
  let Claim.Claimed <- Idempotency.claim(id, 7.days) else { Ok("duplicate") }
  Ok("processed")
}
```

`claim` records no outcome, so there is nothing to replay: use it when the work should run
at most once. It is separate from `dedup`/`remember`, which never see a claim.

In a service handler or an agent handler, the compiler settles the claims the handler made when it exits:

- **A failure releases the claim**, so a retry can claim again. A failure is a fault, a
  returned `Err`, or an `HttpResult` that is a 5xx (`ServerError`, `ServiceUnavailable`
  and the rest). A 4xx, or any other result, is a completed outcome, and the claim is held
  for the full `expiresAfter`.
- **A claim is a lease until it is settled.** It holds for at most 30 seconds, matching
  the `waitUntil` limit, and only then for `expiresAfter`. If the instance dies before the
  handler settles, the claim lapses and a retry can claim again. A handler that runs
  longer than 30 seconds can be re-claimed by a concurrent retry while it is still running;
  when it settles it leaves the retry's claim alone, releasing or confirming only a claim
  that is still its own.

The guarantee is **at-most-once completion, not exactly-once side effects**: work done
before a failure, such as a call to another service, can repeat on the retry. Make those
calls idempotent too. A `claim` in a service handler or an agent handler is settled, an agent
handler's after its state commit and events flush, so a failure of either releases it. A
`claim` anywhere else is not settled: it is held for `expiresAfter` whether or not the
work succeeds. Settling an agent's claim releases only the claim: state the handler wrote before
returning an `Err` is still committed, and a retry repeats that write.

The key is scoped to the calling handler as for `dedup`. The in-memory provider makes the
claim atomic within one process; it is no more durable than `dedup`.

`claim` is atomic on Cloudflare: the claim is one `INSERT … ON CONFLICT` in the Worker's D1
database, so two deliveries of one key, on
different isolates or after a restart, yield exactly one `Claimed`. A claim that has
lapsed is taken over, and a few expired rows are deleted with each claim, so the table
stays small. It costs one database round trip per `claim`. On Node and in the browser
`claim` is atomic within one process and lost on restart, as `dedup` is. This is the
Cloudflare platform's binding of the portable `Idempotency` capability, chosen by the
build's platform, not by the author.

The `key` you pass is automatically scoped to the calling handler's own qualified name
before it reaches the provider — `Idempotency.dedup[T]("order-1")` (and `remember`, `claim`) inside `on call` of
service `ordering` in context `shop.reserve` actually stores against
`"shop.reserve.ordering.call::order-1"`. Two unrelated handlers can therefore never
collide on the same literal key by accident; only two calls that are genuinely the *same*
call site (including the same call reached via a cross-context alias) ever share a scope.
This doesn't stop two different *callers* of the same handler from colliding if the key
you supply doesn't itself distinguish them (two tenants both calling `reserve` with the
same order ID, say) — differentiating those is still on you, the same discipline any
caller-supplied idempotency key requires.

### The `Events` capability

`Events` emits an `event` — a typed fact a context declares — for any number
of other contexts to subscribe to with `from Events(E)`:

```bynk
context commerce.order

consumes bynk { Events }
exports transparent { PaymentConfirmed }

event PaymentConfirmed = {
	orderId: String,
}

service markPaid {
	on call(orderId: String) -> Effect[()] by Caller given Events {
		Events.emit[PaymentConfirmed](PaymentConfirmed { orderId: orderId })
	}
}
```

`emit`'s type argument is inferred from the value, as for `Idempotency.remember` above:
`Events.emit(PaymentConfirmed { orderId: orderId })`. Writing it (`Events.emit[PaymentConfirmed](…)`)
is allowed and means the same. Only the context that declares an event
may emit it, even though the type is visible cross-context for subscription
(`bynk.event.emit_outside_owner` otherwise); emission is released only if the
emitting handler itself commits, so an aborted handler emits nothing. A provider has no
commit of its own, so it can't emit (`bynk.event.emit_in_provider`): emit in the handler
that calls it. See
[Understand events](/book/concepts/events/understand-events/) for the full
model, the subscriber side (`from Events(E)`, `on event`), and how delivery
differs between Cloudflare and Bundle targets.

The `bynk` unit also exports the types these operations use (`Authorization` is opaque):

```bynk
type Uuid       = String where Matches("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
type CronSchedule = String where Cron
type Method     = enum { Get, Post, Put, Delete, Patch, Head, Options }
type FetchError = enum { Network, Timeout, InvalidHeader, InvalidBody }
type Redirect   = enum { Follow, Manual }
type LogLevel   = enum { Debug, Info, Warn, Error }

type FetchOptions = {
  timeout:  Option[Duration] = None,
  redirect: Redirect = Redirect.Follow,
}

type ParOptions = {
  limit: Int,
}

type Authorization = opaque String  // made from a Secret: see "The Secret type"

type Request = {
  method: Method,
  url: String,
  contentType: Option[String] = None,
  authorization: Option[Authorization] = None,
  headers: Map[String, String] = Map.empty(),
  body: Option[String] = None,
}

type Response = {
  status: Int,
  headers: Map[String, String],
  body: String,
  setCookies: List[String] = [],
}

type EventEnvelope = {
  eventId:       String,
  publisherId:   String,
  emittedAt:     Instant,
  schemaVersion: Int,
}
```

`EventEnvelope` is an `on event` handler's optional second parameter — see
[Understand events](/book/concepts/events/understand-events/#the-envelope-and-idempotent-handling).

### Request and response headers

`contentType` and `authorization` are typed slots for the two common request
headers. `authorization` takes an [`Authorization`](#the-secret-type), which is
made from a `Secret` (`token.bearer()`, `password.basic("alice")`), so a
credential never has to be text. Any other header goes in `headers`. All four
optional fields of a `Request` (`contentType`, `authorization`, `headers` and
`body`) default to `None` or an empty map, so a request that sends none of
them is just `Request { method: Get, url: "…" }`:

```bynk,fragment
let req = Request {
  method:  Get,
  url:     "https://api.github.com/repos/bynk-lang/bynk",
  headers: Map.empty()
             .insert("user-agent", "bynk-examples/1.0")
             .insert("accept", "application/vnd.github+json"),
}
```

Header names are case-insensitive. `Fetch.send` returns `Err(InvalidHeader)`
without sending anything when `headers`:

- names `Content-Type` or `Authorization` while the matching typed slot is
  `Some` — neither silently wins. While the slot is `None`, `headers` may
  supply that header itself;
- names a header the platform owns: `host`, `content-length`, `connection`,
  `keep-alive`, `te`, `trailer`, `transfer-encoding`, `upgrade` or `expect`;
- names the same header twice in different case (`X-Id` and `x-id`); or
- holds a name or value that is not a legal HTTP header (a newline in a value,
  say).

A typed slot whose value is not a legal header value (a secret read with a
stray newline) is `Err(InvalidHeader)` too, even with an empty `headers`.
Retrying cannot fix any of these, which is why they are not `Network`.

A `Get` or `Head` request with a `body` is `Err(InvalidBody)`, with nothing
sent: HTTP gives those methods no body. Retrying cannot fix that either.

`Response.headers` carries the response's headers with lowercased keys, so
`res.headers.get("etag")` or `res.headers.get("retry-after")` reads one
whatever case the server sent; a header the server repeated arrives as one
value, joined with `", "`.

`set-cookie` is the one header that cannot be joined. A cookie's `Expires`
attribute contains a comma (`Expires=Wed, 09 Jun 2027 10:18:14 GMT`), so a
joined `set-cookie` cannot be split back into its cookies. So every response
type also carries `setCookies: List[String]`: each `set-cookie` value separately,
exactly as received and in the order received, with `[]` when there was none.
`headers.get("set-cookie")` keeps the joined value, for compatibility. A value
is the header text, not parsed:

```bynk,fragment
let res <- Fetch.sendWith(login, FetchOptions { redirect: Manual })
res.ok().andThen((r) => r.setCookies.find((c) => c.startsWith("session=")))
```

A runtime too old to have `Headers.getSetCookie()` is read one value at a time
where it yields them that way; one that already joined them cannot be split
back, and `setCookies` then holds the joined text as its one element.

A `stub Fetch.send(_) returns Ok(Response { … })` in a test
gives it `headers: Map.empty()` (a `Response` has no default for `headers`, but
`setCookies` defaults to `[]`, so a stub names it only when the case needs a
cookie), and an
`expect Fetch.send called once with req.headers.get("user-agent") == Some("…")`
matches on what was sent.

### Timeouts and redirects

`send` follows redirects and waits as long as the platform does. `sendWith`
takes the same request with a `FetchOptions`:

```bynk,fragment
let res <- Fetch.sendWith(req, FetchOptions { timeout: Some(5.seconds), redirect: Manual })
```

Each field defaults to what `send` does, so a caller writes only the options it
changes: `FetchOptions { timeout: Some(5.seconds) }` bounds the call and still
follows redirects, and `FetchOptions {}` is `send`. The same holds for `KvGet`,
`KvPut`, `R2Put` and `QueueSend` (see [Field defaults](/reference/types/#field-defaults)).

- `timeout` bounds the whole exchange, the response body included, except for
  the [streamed operations](#streamed-bodies), where it bounds the response
  head only. When it elapses the result is `Err(Timeout)`. A timeout of zero or less, or over
  2,147,483,647 ms (about 24 days, the longest a platform timer takes),
  faults the call, with nothing sent. `None` waits as long as `send` does.
- `redirect: Follow` follows redirects, as `send` does. `Manual` returns the
  `3xx` itself, with its `location` header, so the service decides whether to
  follow it (to refuse a redirect to an internal host, say).

The options are a record of their own, not fields of `Request`, so `send` keeps
its one-argument form and every request literal stays as it is. A later option
is a new `FetchOptions` field with a default, which no caller has to write. `sendWith` is experimental: list `"bynk.Fetch.sendWith"` under
`[unstable] allow`. A test stubs it as it does `send`:
`stub Fetch.sendWith(_, _) returns Ok(Response { … })`.

`Method` also has `Patch`, `Head` and `Options`. A `Head` response's `body` is
`""`. `Method` is extensible, so a `match` on it needs a wildcard arm.

### Binary bodies

`send` and `sendWith` carry text: a `String` request body, and a response body
decoded as UTF-8, where any byte that is not UTF-8 is lost. Two operations
carry bytes instead, and both return a `BytesResponse`, whose `body` is every
byte the server sent:

```bynk
type BytesResponse = {
  status:     Int,
  headers:    Map[String, String],
  body:       Bytes,
  setCookies: List[String] = [],
}
```

- `receiveBytes(req, options)` sends `req` as `sendWith` does, its `String`
  body included, and returns the response as bytes: a download, or a JSON
  request that answers with a binary.
- `sendBytes(req, body, options)` sends `body` as the request body and returns
  the response as bytes too. `req.body` must be `None`: a request with both is
  `Err(InvalidBody)`, with nothing sent, so neither silently wins. A `Get` or
  `Head` with a `Bytes` body is `Err(InvalidBody)` too. An empty `Bytes` is an
  empty body, not a missing one.

```bynk,fragment
let options = FetchOptions { timeout: Some(10.seconds), redirect: Follow }
let got <- Fetch.receiveBytes(download, options)
let sent <- Fetch.sendBytes(upload, image, options)
```

A binary body gets no `Content-Type` of its own: set `req.contentType` (to
`Some("application/octet-stream")`, say). To read a response that is really
text, call `res.body.decodeUtf8()`, which is `None` when it is not UTF-8.
Bodies are buffered whole, so they suit what fits in a Worker's memory; for
more, see [Streamed bodies](#streamed-bodies). Both operations are experimental: list
`"bynk.Fetch.receiveBytes"` and `"bynk.Fetch.sendBytes"` under
`[unstable] allow`. A test stubs them as it does `send`:
`stub Fetch.sendBytes(_, _, _) returns Ok(BytesResponse { status: 201, headers: Map.empty(), body: Bytes.empty() })`.
In the browser playground they throw, as `send` does.

### Streamed bodies

`receiveStream` and `sendStream` are `receiveBytes` and `sendBytes` without the
buffering. Both return a `StreamResponse` as soon as the response head
arrives, and its body arrives as it is read:

```bynk
type StreamResponse = {
  status:     Int,
  headers:    Map[String, String],
  body:       Stream[Bytes],
  setCookies: List[String] = [],
}
```

- `receiveStream(req, options)` sends `req` as `receiveBytes` does, its
  `String` body included.
- `sendStream(req, body, options)` sends `body` chunk by chunk. `req.body`
  must be `None`, and a `Get` or `Head` can't carry it: both are
  `Err(InvalidBody)`, with nothing sent.

A proxy re-serves an upstream without holding it, through `RawStreamed`:

```bynk,fragment
let got <- Fetch.receiveStream(upstream, FetchOptions { timeout: Some(10.seconds), redirect: Follow })
match got {
  Ok(r) => RawStreamed(r.body, r.headers.get("content-type").getOrElse("application/octet-stream"))
  Err(_) => BadGateway("the upstream could not be reached")
}
```

- **The timeout bounds the head only.** It runs until the response head
  arrives (for `sendStream`, that normally includes sending the body), then
  stops, so a long download isn't cut off. A head that doesn't arrive in time
  is `Err(Timeout)`.
- **A failure partway through the body faults the read.** The result is
  already `Ok`, so a dropped connection surfaces in the `collect`, `map` or
  `RawStreamed` that is reading it; a `RawStreamed` response is cut short.
- **A body is read once.** `r.body` is single-pass, as every `Stream` is: a
  second read faults. A `StreamResponse` carries a stream, so it can't be a
  handler's result, an event field or stored; serve its body with
  `RawStreamed`, or `collect` it.
- **An unread body holds its connection** until the request ends, so a
  proxy shouldn't leave one unread on a busy path. A read that stops early (a
  `take`, say) releases it, as does a `HEAD` answered from a `RawStreamed`
  `GET`.
- **Handing a stream to `sendStream` consumes it,** whatever the outcome,
  `InvalidBody` included. A fault from the stream itself, while it is sent,
  faults `sendStream`; it isn't reported as `Err(Network)`.
- **A streamed upload has no `content-length`.** It is sent chunked, and some
  endpoints refuse that (an S3 presigned `PUT`, for example). Use `sendBytes`
  for those.
- **`sendStream` doesn't follow redirects.** The body can't be sent twice, so a
  `3xx` comes back as it is, `location` included, whatever `options.redirect`
  says. `receiveStream` follows them as `receiveBytes` does.

Both operations are experimental: list `"bynk.Fetch.receiveStream"` and
`"bynk.Fetch.sendStream"` under `[unstable] allow`. A test stubs them as it
does `send`, and a stub's value is built afresh for each call, so each call
gets a stream of its own:
`stub Fetch.receiveStream(_, _) returns Ok(StreamResponse { status: 200, headers: Map.empty(), body: Stream.of([Bytes.fromUtf8("x")]) })`.
In the browser playground they throw, as `send` does.

### Forwarding to an upstream: `Upstream` {#upstream}

`Upstream` is the capability a [pass-through route](/reference/http/#pass-through-routes)
forwards with. Each instance names one upstream **origin**, declared, never computed:

```bynk,ignore
consumes bynk { Upstream, InboundRequest, PassThrough, UpstreamError }

const BlogOrigin: String = env(BLOG_ORIGIN, "https://bynk-blog.pages.dev")

capability Pages = Upstream @origin(BlogOrigin) @timeout(30.seconds)
```

- **`@origin`** (required) is a serialised origin, `scheme://host[:port]`: lower case, with
  no path, query, fragment, user information or trailing slash. It is a string literal or a
  `String` constant, an [`env(…)`](/reference/constants/#values-that-differ-per-environment)
  one included, read the way `cors` origins are. The scheme is `https`, or `http` for a
  loopback host only (`localhost`, `127.0.0.1`, `[::1]`). Anything else is
  `bynk.capability.invalid_option`.
- **`@timeout`** bounds the wait for the upstream's response head, a positive whole number
  of seconds (default 30). The body streams after it.
- **`@forwardHeaders([…])`** names the credential headers the instance forwards, from
  `"authorization"` and `"cookie"`; both are stripped otherwise. Any other name is
  `bynk.capability.invalid_option`: every other end-to-end header is forwarded already, and the
  rest never may be. A header the route's actor consumes (`authorization` for a `Bearer`,
  `Oidc` or `ApiKey` actor, alone or in an actor sum) is hidden from the handler, so it is never
  forwarded; naming it on an instance such a route is given is
  `bynk.http.forward_consumed_credential`. A `SignedCookie` route's session cookie stays
  hidden even when `cookie` is forwarded.
- **`@forwardedFor(false)`** stops `X-Forwarded-For`, the visitor's address, being sent: for
  a third party, it is personal data leaving the service. It is on by default.
- **`@propagateTrace(true)`** sends the current trace as a [`traceparent`](/reference/wire-format/) with a new span id, for an upstream the author runs. It is off by default.
- **`@responseCookies(true)`** keeps the upstream's `Set-Cookie`, re-scoped to the proxy (see
  [What comes back](#upstream-answers)), for an upstream whose sessions the proxy's visitors
  use. It is off by default, and every `Set-Cookie` is stripped.

`forward(request: InboundRequest, path: String) -> Effect[Result[Forwarded, UpstreamError]]`
sends the route's request to the origin with `path` and the request's raw query. The URL is
built textually, origin then path then query, and its origin is checked before anything is
sent, so no `path` can change the host: `//other.example/x` is a path on the upstream. A
`path` that doesn't start with `/`, holds `?`, `#` or a control character, or has a `.` or
`..` segment (encoded or not, with `\` read as `/`, as a URL parser does) is
`Err(InvalidPath)`, with nothing sent. So is a segment whose decoding holds `/` or `\` and
has a `.` or `..` component (`..%2F..%2Fadmin`, `..%5Cadmin`), which an upstream that decodes
and then normalises would climb out of the mount by. A segment is checked through three rounds
of decoding, since a cache or framework in front of an upstream may decode a path again: a
`.` or `..` component (`%252e%252e`) or a control character (`%0d%0a`, which would let a
decoding upstream write a header or a log line) at any round is refused, and so is a segment
still encoded after the third. An encoded slash with no dot component (`a%2Fb`, an R2 key)
is sent as received.

**What `forward` sends.** Every end-to-end header the handler sees (`accept*`, `if-*`,
`range`, `content-type`, `user-agent`, `origin`, `referer`, `sec-fetch-*`, client hints,
custom headers) passes as received, with these exceptions, compared case-insensitively:

| Header | Policy |
|---|---|
| Hop-by-hop (`connection`, `keep-alive`, `proxy-connection`, `te`, `trailer`, `transfer-encoding`, `upgrade`) and every name `Connection` lists | Always stripped. On Workers, the runtime removes `Connection` before the handler runs, so a header that only the client's `Connection` names as hop-by-hop can't be identified and is forwarded. |
| `host`, `content-length`, `expect` | Never copied: the platform sets `Host` to the upstream's and frames the body. |
| `proxy-authorization`, `cf-*` (`cf-access-*` among them) | Always stripped. |
| `x-forwarded-*`, `forwarded`, `x-real-ip` | Always stripped, and replaced: a client's value never reaches the upstream. |
| Other client-address headers an upstream may trust: `true-client-ip`, `x-client-ip`, `x-cluster-client-ip`, `client-ip`, `fastly-client-ip`, `x-originating-ip`, `x-remote-ip`, `x-remote-addr` | Always stripped: a visitor can set any of them. |
| `traceparent`, `tracestate` | Always stripped: a client's trace is never believed. `@propagateTrace(true)` sends ours. |
| `authorization`, `cookie` | Stripped unless the instance names them in `@forwardHeaders`. |
| Added: `x-forwarded-for` | The client's address as the platform reports it (`CF-Connecting-IP` on Workers, which the edge sets). On a platform that reports none, and with `@forwardedFor(false)`, it is left out. |
| Added: `x-forwarded-proto`, `x-forwarded-host` | The scheme and host the client used. |

Cloudflare's edge and workerd both consume a client's `Connection` header before the Worker
runs, so the names it lists can't be seen there and are forwarded as end-to-end headers. Don't
rely on `Connection` to keep a header from the upstream.

On Workers, two things are the platform's own, which the live checks confirmed:
- a client's `cf-connecting-ip` is refused by Cloudflare's edge (a `403`, error 1000) before
  the Worker runs, so `X-Forwarded-For` is always the address the edge saw;
- `cf-ipcountry` and the other `cf-*` headers an upstream receives are set by the platform on
  the subrequest, never a client's.

The method passes, `GET` and `HEAD` without a body; any other method's body streams to the
upstream unread. A redirect is returned, never followed. A response head that doesn't arrive
within `@timeout` is `Err(Timeout)`, and an upstream that can't be reached is
`Err(Unreachable)`. A request is forwarded at most once: a second `forward` of it faults.

`UpstreamError` is `Timeout`, `Unreachable` or `InvalidPath`, and may gain variants, so a
`match` on it needs a wildcard.

`InboundRequest` and `Forwarded` live for the request they belong to. A record or sum may
hold one, but no value holding one is stored, sent or returned across a boundary
(`bynk.types.inbound_request_at_boundary`). A program gets a `Forwarded` only from `forward`,
and `status()` and `header(name)` read it.

`exchange(sent: UpstreamRequest) -> Effect[Result[Forwarded, UpstreamError]]` is the network
step beneath `forward`: it sends what the policy built. It is a [test seam](/reference/testing/#pass-through),
declared so a suite can stub what the upstream answers and observe what was sent, and it is
refused anywhere but a suite (`bynk.test.upstream_exchange_outside_suite`), in a context, a
commons or a dependency alike. The platform's `exchange` faults if it is reached all the same.
`UpstreamRequest` is the record a suite reads: `method`, `url`, `headers` (a
`Map[String, String]`, lower-case names) and `hasBody`. `Forwarded.of(status, headerLines,
body)` builds an upstream's answer in a suite (`bynk.test.forwarded_outside_suite` anywhere
else).

All of it is experimental: it needs `bynk.Upstream`, `bynk.InboundRequest`,
`bynk.Forwarded`, `bynk.PassThrough`, `bynk.UpstreamError` and `bynk.UpstreamRequest` in
`[unstable] allow` (`bynk.http.ANY` and `bynk.http.rest` for the route).

#### What comes back {#upstream-answers}

The `Forwarded` that `forward` returns is what the route passes on:

- It lacks the headers a pass-through answer never passes on: hop-by-hop ones and the names
  `Connection` lists, `proxy-authenticate`, and the upstream's own `strict-transport-security`.
- Its `set-cookie` is stripped, unless the instance has `@responseCookies(true)`.
- **`Location`** is rewritten when it points into what the route forwarded. Take a route
  mounted at `M` that sent the request as `B` + the rest: `/blog/*path` forwarding `path` has
  `M` = `/blog` and `B` = `""`, and `/shop/*path` forwarding `"/v1".concat(path)` has `M` =
  `/shop` and `B` = `/v1`. A `Location` on the upstream's origin whose path is `B`, or
  starts with `B/`, comes back as `M` + the rest, its query and fragment kept: `/v1/y?a=1`
  is `/shop/y?a=1`. The match is on a segment boundary, so `/v1beta/x` is not under `/v1`.
  Any other `Location` on the upstream's origin is made absolute, since it names a page the
  proxy doesn't serve. One on another origin passes unchanged. The redirect is never
  followed. `M` is the path the visitor used, so a parameter in the mount (`/t/:tenant/*path`)
  stays as they sent it, and a root mount's `M` is `""`. A rewritten value that wouldn't be
  a path on the proxy (`//host`, `/\host`) is made absolute too, so a rewrite never makes an
  open redirect.
  A `Location` made absolute names the upstream's origin, so a visitor sees its host name: if
  that host is meant to stay private, make the upstream answer with paths under what the route
  forwards.
- **`Set-Cookie`**, with `@responseCookies(true)`, loses its `Domain`, so the cookie belongs
  to the proxy's host. Its `Path` (or the default path, the request path up to its last `/`)
  is mapped onto the mount the way `Location` is. A cookie whose path isn't under `B` is
  dropped, and a warning is logged without its value. So is a `__Host-` cookie (the prefix in any case, as browsers read it) whose mapped
  path isn't `/`, which happens under any mount but the root.

  A kept cookie lands on the proxy's own host, so it shares a namespace with the proxy's own
  cookies. An upstream cookie is therefore dropped, and logged without its value, when it is
  named like one the program owns:
  - a `SignedCookie` session (the actor's `cookie`, `__Host-session` by default);
  - a field of a handler's [`cookies` record](/reference/http/#typed-cookie-write), under its
    wire name, which is what a typed cookie write sets and the router reads.

  So an upstream can never replace a visitor's session or a cookie the program reads.

  Names are compared exactly once a `__Host-` or `__Secure-` prefix (in any case) is set aside,
  so `session`, `__Host-session` and `__SECURE-session` all collide with `__Host-session`. A
  browser keeps those apart; the comparison errs towards dropping on purpose, for a server that
  reads either name. A nameless cookie (`=session=evil`, or one with no `=`) is always dropped,
  since a browser sends it back as its bare value, which the server reads as whatever name it
  starts with. Every `SignedCookie` actor and `cookies` record in the program counts, since
  Workers may share a host. A cookie written from a plain `Cookie { name, value }` literal, in
  no record, isn't known to the compiler, so choose such names so an upstream won't use them.

### Log levels and structured fields

`debug`, `info`, `warn` and `error` write the message as it is, through the
console method of that name (`info` through `console.log`). `log` writes a
structured record:

```bynk,fragment
let _ <- Logger.log(Warn, "slow checkout", Map.empty().insert("orderId", id).insert("ms", ms.toString()))
```

The record is `{ message, level, fields }`, with `level` in lowercase:

- **On Cloudflare** it is logged as one object, and Workers Logs indexes its
  keys, so `fields.orderId` is queryable. Bynk turns Workers Logs on in every
  generated `wrangler.toml`; [`[workers.observability]`](/reference/tooling/manifest/#workers-logs)
  switches it off or samples it.
- **Under Node** it is one JSON line.
- **In the browser** it is the message, then the fields.

Fields are nested under `fields`, so a field named `message` or `level` cannot
overwrite the record's own. Inside a request, `log` adds `trace`, the request's
[trace id](/book/guides/projects-build-and-deployment/follow-a-request-across-contexts/),
to `fields` (a field of your own named `trace` is replaced); `debug`, `info`, `warn` and
`error` write the message as it is and carry none. Values are text: format a number with `toString()`
and a structure with `Json.encode`. `log` is experimental: list
`"bynk.Logger.log"` under `[unstable] allow`. In tests every level is a no-op
that `expect Logger.log called once with …` can observe.

## The Cloudflare surface — `bynk.cloudflare`

`consumes bynk.cloudflare { … }` exposes the platform's own infrastructure.
Consuming it **locks the deployment unit to Cloudflare** (it cannot then target
`node`), and the generated `wrangler.toml` gains the matching binding stanza.

| Capability | Operations |
|---|---|
| **`Kv`** | `get(key: String) -> Effect[Option[String]]` · `put(key: String, value: String) -> Effect[()]` · `putTtl(key: String, value: String, ttl: KvTtl) -> Effect[()]` · `delete(key: String) -> Effect[()]` · `list(prefix: Option[String]) -> Effect[List[String]]` · *(experimental)* `getWith(key, options: KvGet) -> Effect[Option[KvEntry]]` · `putWith(key, value: String, options: KvPut) -> Effect[()]` · `getBytes(key) -> Effect[Option[Bytes]]` · `putBytes(key, value: Bytes, options: KvPut) -> Effect[()]` · `listPage(options: KvList) -> Effect[KvListing]` · `getValue[T: Codable](key) -> Effect[Option[T]]` · `putValue[T: Codable](key, value: T, options: KvPut) -> Effect[()]`; see [Metadata, expiry and binary values](#metadata-expiry-and-binary-values) and [Typed values](#typed-values). |
| **`Service`** *(experimental)* | `send(req: Request) -> Effect[Result[Response, FetchError]]`. Used only through a named instance; see below. |
| **`R2`** *(experimental)* | `get(key) -> Effect[Option[Bytes]]` · `head(key) -> Effect[Option[R2Object]]` · `put(key, body: Bytes) -> Effect[R2Object]` · `putWith(key, body, options: R2Put) -> Effect[Option[R2Object]]` · `delete(key) -> Effect[()]` · `list(prefix: Option[String], cursor: Option[String]) -> Effect[R2Listing]` · `getStream(key) -> Effect[Option[R2Body]]` · `getRange(key, range: R2Range) -> Effect[Option[R2Partial]]` · `getStreamIf(key, onlyIf: R2GetIf) -> Effect[R2Read]` · `listWith(options: R2List) -> Effect[R2Listing]` · `putStream(key, body: Stream[Bytes], size: Int) -> Effect[R2Object]` · `putStreamWith(key, body, size, options: R2Put) -> Effect[Option[R2Object]]` · `createUpload(key, options: R2UploadOptions) -> Effect[R2Upload]` · `uploadPart(upload, partNumber: Int, body: Bytes) -> Effect[R2Part]` · `completeUpload(upload, parts: List[R2Part]) -> Effect[R2Object]` · `abortUpload(upload) -> Effect[()]`. Used only through a named instance; see below. |
| **`RateLimit`** *(experimental)* | `allow(key: String) -> Effect[Bool]`. Used only through a named instance that sets its limit and window; see below. |
| **`EdgeCache`** *(experimental)* | `purge(prefixes: List[String]) -> Effect[Bool]`. Used only through a named instance, at most one per context, which turns Cloudflare's edge cache on for the context's Worker; see below. |
| **`Tcp`** *(experimental)* | `withConnection[T](f: TlsConn -> Effect[T]) -> Effect[Result[T, TcpError]]`. Used only through a named instance that fixes where it connects; see [Outbound TCP](#outbound-tcp-tcp). |
| **`Version`** *(experimental)* | `current() -> Effect[WorkerVersion]`. One per Worker, used bare; see [The running version](#the-running-version-version). |
| **`Ai`** *(experimental)* | `run(model: String, input: String) -> Effect[Result[String, AiError]]` · `generate(model, request: GenerateRequest) -> Effect[Result[Generation, AiError]]` · `embed(model, texts: List[String]) -> Effect[Result[List[List[Float]], AiError]]` · `runStream(model, input: String) -> Effect[Result[Stream[String], AiError]]` · `generateStream(model, request: GenerateRequest) -> Effect[Result[Stream[String], AiError]]` · `generateValue[T](model, request) -> Effect[Result[T, AiError]]`, typed output (compiler-lowered). One per Worker, used bare; see [Workers AI](#workers-ai-ai). |
| **`Images`** *(experimental)* | `info(image: Bytes) -> Effect[Result[ImageInfo, ImagesError]]` · `transform(image: Bytes, options: TransformOptions, output: OutputOptions) -> Effect[Result[ImageResult, ImagesError]]` · `transformStream(image: Stream[Bytes], options, output) -> Effect[Result[ImageStream, ImagesError]]`. One per Worker, used bare; see [Images](#images-images). |
| **`AnalyticsSql`** *(experimental)* | `query(dataset: Analytics instance, sql: String, params: List[SqlValue]) -> Effect[Result[AnalyticsSqlResult, AnalyticsSqlError]]`. One per Worker, used bare; reads Analytics Engine datasets. The SQL is a literal or constant, with `{dataset}` for the named instance's table. See [Reading events](#reading-events-analyticssql). |
| **`StoredSecret`** *(experimental)* | `get() -> Effect[Secret]`. Used only through a named instance that names its store and its secret; see [Account secrets](#account-secrets-storedsecret). |
| **`Email`** *(experimental)* | `send(message: EmailMessage) -> Effect[Result[String, EmailError]]`. Used only through a named instance, which may restrict its senders and recipients; see [Outbound email](#outbound-email-email). |
| **`Postgres`** *(experimental)* | `all(sql: String, params: List[PgValue]) -> Effect[Result[String, PgError]]` · `first(sql, params) -> Effect[Result[Option[String], PgError]]` · `run(sql, params) -> Effect[Result[PgRun, PgError]]` · `transaction(statements: List[PgStatement]) -> Effect[Result[List[PgRun], PgError]]`, and the compiler-lowered typed reads `select[T]` and `firstAs[T]`. Used only through a named instance; see [Postgres databases](#postgres-databases-postgres). |
| **`MySql`** *(experimental)* | `all(sql: String, params: List[MySqlValue]) -> Effect[Result[String, MySqlError]]` · `first(sql, params) -> Effect[Result[Option[String], MySqlError]]` · `run(sql, params) -> Effect[Result[MySqlRun, MySqlError]]` · `transaction(statements: List[MySqlStatement]) -> Effect[Result[List[MySqlRun], MySqlError]]`, and the compiler-lowered typed reads `select[T]` and `firstAs[T]`. Takes an optional `@tls("…")`. Used only through a named instance; see [MySQL databases](#mysql-databases-mysql). |
| **`Vectorize`** *(experimental)* | `upsert(vectors: List[Vector]) -> Effect[Result[Mutation, VectorError]]` · `insert(vectors) -> Effect[Result[Mutation, VectorError]]` · `upsertValue[M: Codable](vectors: List[VectorOf[M]]) -> Effect[Result[Mutation, VectorError]]` · `queryValue[M: Codable](vector, options) -> Effect[Result[List[VectorMatchOf[M]], VectorError]]` · `getByIdsValue[M: Codable](ids) -> Effect[Result[List[VectorReadOf[M]], VectorError]]` (compiler-lowered over `query` and `getByIds`) · `query(vector: List[Float], options: QueryOptions) -> Effect[Result[List[VectorMatch], VectorError]]` · `getByIds(ids: List[String]) -> Effect[Result[List[Vector], VectorError]]` · `deleteByIds(ids) -> Effect[Result[Mutation, VectorError]]` · `describe() -> Effect[Result[IndexInfo, VectorError]]`. Used only through a named instance that states its dimensions and metric; see [Vector indexes](#vector-indexes-vectorize). |
| **`Container`** *(experimental)* | `send(instance: String, req: Request) -> Effect[Result[Response, ContainerError]]` · `receiveBytes(instance, req) -> Effect[Result[BytesResponse, ContainerError]]` · `sendBytes(instance, req, body: Bytes) -> Effect[Result[BytesResponse, ContainerError]]`. Used only through a named instance that names its image and port; see [Containers](#containers-container). |
| **`AiSearch`** *(experimental)* | `search(query: String, options: SearchOptions) -> Effect[Result[List[SearchHit], SearchError]]` · `answer(messages: List[ChatMessage], options: SearchOptions) -> Effect[Result[SearchAnswer, SearchError]]`. Used only through a named instance that names an existing AI Search instance; see [AI Search](#ai-search-aisearch). |
| **`MtlsCertificate`** *(experimental)* | `send(req: Request) -> Effect[Result[Response, FetchError]]` · `receiveBytes(req) -> Effect[Result[BytesResponse, FetchError]]` · `sendBytes(req, body: Bytes) -> Effect[Result[BytesResponse, FetchError]]`. Used only through a named instance that names a client certificate in the account; see [Mutual TLS](#mutual-tls-mtlscertificate). |

`Kv` is backed by a Worker KV namespace bound as `env.KV`; the
`[[kv_namespaces]]` stanza is derived for you.

#### Consistency

Workers KV is **eventually consistent**. A write is visible at once in the
location that made it, but can take time to be seen elsewhere: Cloudflare
documents up to about 60 seconds. A key that was read recently may also be served
from a location's cache, including a "not found" for a key that has since been
written, so a `get` straight after a `put` from another location can return the
old value or `None`. Do not use `Kv` for anything that must be read back
consistently, such as a session that is revoked, a counter or a lock; use
[an agent's state](/book/guides/agents-and-state/stateful-agent/) or [`D1`](#sql-databases-d1) for
that. See Cloudflare's
[How KV works](https://developers.cloudflare.com/kv/concepts/how-kv-works/) for
the platform's figures.

### Several namespaces: derived capabilities

For more than one namespace, declare each as a derived capability:
`capability Sessions = Kv` is a distinct instance of `Kv`, with `Kv`'s
operations and its own namespace, bound as `env.KV_SESSIONS`. A context may use
the bare `Kv` alongside its instances, and the bare `KV` stanza is emitted only
when it does. See [Derived capabilities](/reference/capabilities/#derived-capabilities).

### Metadata, expiry and binary values

Five more `Kv` operations reach what the platform has beyond text (`getValue` and `putValue`, [below](#typed-values), store values of your own types). They are
experimental: list each one you use under `[unstable] allow`
(`"bynk.cloudflare.Kv.putWith"` and so on). The existing operations are
unchanged.

```bynk
type KvTtl      = Duration where AtLeast(60.seconds)
type KvCacheTtl = Duration where AtLeast(30.seconds)
type KvExpiration = | Never | After(ttl: KvTtl) | At(instant: Instant)
type KvPut      = { expiration: KvExpiration = KvExpiration.Never, metadata: Map[String, String] = Map.empty() }
type KvGet      = { cacheTtl: Option[KvCacheTtl] = None }
type KvEntry    = { value: String, metadata: Map[String, String] }
type KvKey      = { name: String, expiration: Option[Instant], metadata: Map[String, String] }
type KvList     = { prefix: Option[String], cursor: Option[String], limit: Option[Int] }
type KvListing  = { keys: List[KvKey], cursor: Option[String] }
```

- `putWith(key, value, options)` writes text with an expiry and metadata.
  `After(ttl)` is relative and `At(instant)` is absolute. Either must be at
  least 60 seconds away: for `After`, the `KvTtl` type carries that floor, and
  whole seconds are taken, rounding towards zero (as `Duration.toSeconds` does).
  Metadata is at most 1024 bytes once serialised as JSON. `putTtl` stays as the
  short form of `After`, with the same `KvTtl`.
- `getWith(key, options)` reads a value with its metadata. `cacheTtl` lets
  Cloudflare's edge serve the read from cache for that long; a `KvCacheTtl`
  is at least 30 seconds, and `None` keeps the platform's 60.
- `getBytes` and `putBytes` read and write binary values. `putBytes` takes the
  same `KvPut`.
- `listPage(options)` reads one page of keys, in key order, with each key's
  expiry and metadata. `limit` is 1 to 1000 (`None` for 1000). Pass the
  previous page's `cursor` for the next; the last page's is `None`. A page can
  be short and still have a cursor, so loop until the cursor is `None`. The
  draining `list` still returns every key at once.

```bynk,fragment
let _ <- Sessions.putWith(id, body, KvPut { expiration: After(30.minutes), metadata: Map.empty().insert("user", who) })
let page <- Sessions.listPage(KvList { prefix: Some("s:"), cursor: None, limit: Some(100) })
```

Text and binary values share a namespace, as on the platform. `getBytes` of a
text value gives its UTF-8 bytes, and reading a binary value as text decodes it
as UTF-8, replacing what isn't. Keep each key to one kind.

A key over 512 bytes, metadata over the limit, an `At` expiry under 60 seconds
away or a `limit` outside 1 to 1000 faults the call before the platform sees
it. A TTL under 60 seconds or a `cacheTtl` under 30 never gets that far:
`KvTtl` and `KvCacheTtl` refuse it first. A literal or constant
(`const Retention: KvTtl = 30.days`) is checked when the program compiles, and
a computed span goes through `KvTtl.of(d)`, which returns a `ValidationError`
when it is too short; `30.seconds` is `bynk.refine.literal_violates`. A value over 25 MiB faults with the platform's
error. In tests the namespace is in memory: it keeps metadata and expiry
(expiry is not enforced), checks the same limits, and pages in key order.

### Typed values {#typed-values}

`putValue` and `getValue` store and read any `Codable` value without a hand-written
`Json.encode` and `Json.decode` at every call site. They are experimental, listed as
`"bynk.cloudflare.Kv.putValue"` and `"bynk.cloudflare.Kv.getValue"` under
`[unstable] allow`.

```bynk,fragment
let _ <- Sessions.putValue(id, session, KvPut { expiration: After(30.minutes), metadata: Map.empty() })
let s <- Sessions.getValue[Session](id)          // Option[Session]
```

Here `Session` is any `Codable` type, such as `{ user: UserId, created: Instant, roles: List[Role] }`.

- `putValue(key, value, options)` stores `Json.encode(value)`, so `Json.decode` of a
  `get` result reads it, and `getValue[T]` reads what `putValue` wrote exactly. `options`
  is `putWith`'s `KvPut`, so expiry and metadata work the same; the 25 MiB limit applies
  to the encoded text.
- `getValue[T](key)` is `None` for a missing key.
- **A stored value that does not decode as `T` faults**, naming the capability
  instance, the operation, the type and the path, never the value:
  `Kv.getValue returned a value that does not decode as Session: at $.created: expected
  number, got string`. Text that is not JSON at all faults too, in the binding's own words
  (`bynk.cloudflare.Kv: getValue returned a value that is not JSON`): only the call site
  knows the instance, the type and the path, and it sees a reply that already parsed. There is no
  miss-on-undecodable form; read with `get` and `Json.decode` to treat a bad value as
  absent.
- **Changing `T` while values are stored under the old shape** faults at the first read of
  an old value. Keep the type additive (a new field takes a default or is an `Option`),
  or version the key prefix (`v2:`), as for stored agent state.

In tests the namespace stores the encoded text, so a case runs the round trip production
does.

### Calling a Worker outside the project: `Service`

`Service` calls a Worker that is not part of the Bynk project over a Service
Binding: Cloudflare's private channel, not the public internet that `Fetch`
uses. Each Worker is a named instance that names it, and a bare
`given Service` is refused (`bynk.capability.instance_only`):

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Service }

capability Billing = Service @worker("legacy-billing")
```

`Billing` binds as `env.SERVICE_BILLING`, a `[[services]]` entry with
`service = "legacy-billing"`. `send` has `Fetch.send`'s shape: the same
`Request`, `Response` and `FetchError`, and the same header rules. The call is
untyped; a typed client is ordinary Bynk over it. `Service` is experimental, so
list `"bynk.cloudflare.Service"` under `[unstable] allow`. See
[Call a Worker outside the project](/book/guides/effects-and-capabilities/call-a-foreign-worker/).

### Object storage: `R2`

`R2` stores objects in an R2 bucket. Each bucket is a named instance, and a
bare `given R2` is refused (`bynk.capability.instance_only`):

```bynk,fragment
consumes bynk.cloudflare
consumes bynk.cloudflare { R2 }

capability Archives = R2
capability Indexes = R2 @jurisdiction("eu")
```

`Archives` binds as `env.R2_ARCHIVES`, an `[[r2_buckets]]` entry. The second
`consumes` line names the types below. `@jurisdiction("eu")` (or `"fedramp"` or `"us"`)
pins the bucket's jurisdiction when `bynk deploy` creates it; any other value
is `bynk.capability.invalid_option`. An agent takes the same annotation
([data residency](/reference/agents/#jurisdiction)).

`get`, `put` and `putWith` move objects whole, as `Bytes`, buffered in the
Worker's memory, so keep each well under the 128 MB isolate limit. Larger
objects stream, or are uploaded in parts (below).

- `get` and `head` give `None` for a missing key. `head` returns the object's
  `R2Object`: `key`, `size`, `etag`, `uploaded` (an `Instant`), `contentType`
  (`Option[String]`) and custom `metadata` (`Map[String, String]`), without the
  body. `delete` is idempotent.
- `put` writes unconditionally and returns the new `R2Object`.
- `putWith` takes an `R2Put { contentType, metadata, onlyIf }`. `onlyIf` is an
  `R2Condition`: `Always`, `Absent` (create only: what content-addressed
  storage needs) or `EtagMatches(etag)` (compare and swap: what rewriting an
  index needs). It returns `None`, writing nothing, when the condition fails.
  `R2Condition` is extensible, so a `match` over it needs a wildcard.
- `list` returns one `R2Listing { keys, cursor, prefixes }`: up to 1000 objects in key
  order, optionally under a prefix. Pass the previous page's `cursor` for the
  next; `None` on the last page. A page may be shorter than 1000 while more
  remain, so trust the cursor, not the length.
- `getStream` gives an `R2Body { object, body }`: the object's `R2Object`, and
  its body as a `Stream[Bytes]` read from R2 as it is pulled. Serve it with
  `RawStreamed(o.body, contentType)`, or `collect` it. The body can be read
  once; a second read faults. `R2Body` carries a stream, so it can't be stored,
  sent or JSON-encoded.
- `listWith(R2List { prefix, cursor, delimiter })` is `list` with a **delimiter**. A
  key that holds the delimiter after the prefix is not listed: the key up to and
  including the delimiter appears once in `prefixes` instead, so listing under
  `photos/` with delimiter `/` gives the immediate children of that path (`keys` the
  files, `prefixes` the folders) without listing everything beneath it. A page counts
  keys and prefixes together; `prefixes` is empty unless a delimiter was given, and
  `list(prefix, cursor)` stays as the short form.
- `getRange(key, range)` reads part of an object as a stream, for video, audio, resumed
  downloads and `Range` requests. `R2Range` is `Span(offset, length)` (`length` bytes
  from `offset`, to the end when `length` is `None`) or `Suffix(length)` (the last
  `length` bytes). It gives `None` for a missing key, else an
  `R2Partial { object, offset, length, body }`: the whole object's metadata (`object.size`
  is its full size), the `offset` and `length` of the bytes `body` holds (a length past
  the end is clamped, and a suffix longer than the object gives the whole object), and
  the body, read once as `getStream`'s is. An HTTP `Content-Range` is
  `bytes <offset>-<offset + length - 1>/<object.size>`. A range that **starts at or past
  the end** of the object is not clamped: R2 refuses it
  (`get: The requested range is not satisfiable (10039)`) and the read faults; check
  `head`'s `size` first to answer such a request with `416`. The body is still
  streamed, never buffered.
- `getStreamIf(key, onlyIf)` reads only when an etag condition holds. `R2GetIf` is
  `Unconditional`, `IfEtagMatches(etag)` or `IfEtagDiffers(etag)` (the read-side
  counterpart of `R2Condition`, with distinct names so that `EtagMatches(etag)` stays
  `R2Condition`'s alone; `Absent` means nothing for a read), and is extensible.
  The answer is an `R2Read`: `Present(body)` (an `R2Body`, as `getStream` gives),
  `Missing` for a key that holds nothing, or `NotModified(object)` with the object's
  metadata when the condition did not hold, so a cache revalidation (`IfEtagDiffers`
  with the etag the client already has) does not transfer an unchanged object. A
  failed `IfEtagDiffers` is a cache hit (HTTP `304`); a failed `IfEtagMatches` is
  HTTP `412 Precondition Failed`, which the name `NotModified` fits less well.
- `putStream(key, body, size)` writes a stream of exactly `size` bytes. R2 needs
  a stream's length up front (on Workers it goes through a
  `FixedLengthStream`), so a stream holding more or fewer bytes faults the
  write and nothing is stored. `putStreamWith` adds `putWith`'s `R2Put`. To
  copy an object, pass its `getStream` body with `o.object.size`.
- A multipart upload builds one object from parts, in any order and across
  requests. `createUpload(key, R2UploadOptions { contentType, metadata })`
  returns an `R2Upload { key, uploadId }`, plain data that can be kept or
  handed to a client. `uploadPart(upload, n, bytes)` uploads part `n` (1 to
  10,000) and returns its `R2Part { partNumber, etag }`; `completeUpload`
  takes every part and returns the stored `R2Object`; `abortUpload` discards
  the upload. Every part but the last must be the same size, at least 5 MiB;
  a completion R2 refuses faults, and R2 aborts an upload left incomplete for
  7 days.

A range read answers the bytes and says what they are:

```bynk,fragment
on GET("/videos/:key") (key: String, start: Int, count: Int) -> Effect[HttpResult[()]] by v: Visitor given Videos {
  let found <- Videos.getRange(key, Span(start, Some(count)))
  match found {
    Some(p) => RawStreamed(p.body, p.object.contentType.getOrElse("application/octet-stream"))
      .withHeader("Content-Range", "bytes \(p.offset)-\(p.offset + p.length - 1)/\(p.object.size)")
      .withHeader("Accept-Ranges", "bytes")
    None => NotFound
  }
}
```

`HttpResult` has no `206 Partial Content` variant yet, so the response above is a `200`
carrying the `Content-Range` of the bytes it holds; a client that sent `Range` needs the
`206`, which is a follow-up.

A `@raw` handler whose `body` is a `Stream[Bytes]` can pass it to `putStream`, so a
client's upload streams into R2 without being held: read the length from the request's
`content-length` header for `size`. See
[Streamed request bodies](/reference/http/#streamed-request-bodies). A chunked
upload has no length, so send a large object that way as a multipart upload, a part a
request.

Each instance has its own in-memory bucket in tests, honouring conditions, ranges,
delimiters, metadata, paging, declared sizes and part rules (all but the 5 MiB minimum, so
a test needn't build 5 MiB of bytes), so `stub Archives.get(_)` and `expect Archives.get called`
work as for any capability. `R2` is experimental: list `"bynk.cloudflare.R2"`
under `[unstable] allow`. `bynk deploy` creates and names the buckets; see
[Deploy to Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#r2-buckets).

### Rate limiting: `RateLimit`

`RateLimit` counts calls per key over a fixed window, on Cloudflare's Rate
Limiting binding. Each limiter is a named instance that sets both its limit and
its window, and a bare `given RateLimit` is refused
(`bynk.capability.instance_only`):

```bynk,fragment
consumes bynk.cloudflare
consumes bynk.cloudflare { RateLimit }

capability PublishLimit = RateLimit @limit(20) @period(60.seconds)
capability ReadLimit = RateLimit @limit(1000) @period(10.seconds)
```

`PublishLimit` binds as `env.RATELIMIT_PUBLISH_LIMIT`, a `[[ratelimits]]`
entry with `simple = { limit = 20, period = 60 }`.

- `@limit(n)` is the number of calls allowed per key in one window: a positive
  `Int` literal.
- `@period(d)` is the window: `10.seconds` or `60.seconds` (`1.minute` is the
  same), the only two the platform offers.
- Both are required (`bynk.capability.missing_option`). A limit that isn't a
  positive `Int` literal, or another window, is `bynk.capability.invalid_option`.

`allow(key)` counts one call for `key` and gives `true` while `key` is within
the limit, `false` once it is over. Refuse the request, typically with
`TooManyRequests`:

```bynk,fragment
on PUT("/api/:token") (token: String) -> Effect[HttpResult[String]] by Visitor given PublishLimit {
	let allowed <- PublishLimit.allow(token)
	if allowed {
		Ok("published")
	} else {
		TooManyRequests("slow down: 20 publishes a minute per token")
	}
}
```

**Counting is approximate.** Cloudflare keeps the counts per location, and they
are eventually consistent, so a key can get somewhat more than its limit,
especially from many locations at once. That suits abuse and cost control. For
an exact quota (billing, a hard per-account cap), use an agent, one per key,
as the [rate limiter example](/by-example/projects/rate-limiter/) does. Each
instance counts on its own: two limiters never share counts.

A limit keyed on the client's address needs no handler code: name the limiter on the route
with `@rateLimit(PublishLimit, key: clientIp)` and the router refuses a client over its limit
with a `429` before it reads the body (see [HTTP → Rate limiting](/reference/http/#rate-limiting)).

In tests each instance is a counter per key over windows of its `@period`, on
the [harness clock](/reference/testing/#time-in-tests), so a case can
exhaust a limiter and recover with `advance Clock by`. `stub PublishLimit.allow(_)`
and `expect PublishLimit.allow called` work as for any capability. `RateLimit`
is experimental: list `"bynk.cloudflare.RateLimit"` under `[unstable] allow`.
`bynk deploy` allocates each limiter's `namespace_id`; see
[Deploy to Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#rate-limiters).

### Sending to a queue: `Queue`

`Queue` sends messages to a Cloudflare Queue. Each producer is a named
instance that names its queue, and a bare `given Queue` is refused
(`bynk.capability.instance_only`):

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Queue }

capability OrderEvents = Queue @name("order-events")
```

`OrderEvents` binds as `env.QUEUE_ORDER_EVENTS`, a `[[queues.producers]]`
entry with `queue = "order-events"`.

- `@name("…")` is the queue's name on the Cloudflare account: 1 to 63 lowercase
  letters, digits or `-`, starting and ending with a letter or digit. It is
  required (`bynk.capability.missing_option`); anything else is
  `bynk.capability.invalid_option`. The option is `@name`, not `@queue`,
  because `queue` is a keyword.
- The name is account-wide. Every Worker that names the same queue shares it,
  and a Bynk consumer reads it with `service … from queue("order-events")`.

A body is JSON text, normally `Json.encode(value)`, and the consumer decodes it
with its own message type:

```bynk,fragment
on POST("/orders") (order: Order) -> Effect[HttpResult[String]] by Visitor given OrderEvents {
	let _ <- OrderEvents.send(Json.encode(order))
	Created("queued")
}
```

- `send(body)` sends one message.
- `sendWith(body, QueueSend { delay: Some(30.seconds) })` holds the message
  back before it can be delivered. The delay is a `QueueDelay`, a `Duration` from
  0 seconds to 24 hours (Cloudflare's `delaySeconds` range).
  A literal such as `30.seconds`, or a constant declared as a `QueueDelay`, is
  checked when the program compiles (`2.days` is a compile error); a computed span goes through
  `QueueDelay.of(d)`, which gives a `ValidationError` when it is out of range
  (handle that `Err`: `.ok()` of it is `None`, which delivers at once).
  The delay is whole seconds, and a part second rounds up, so a message is
  never delivered early (a retry's `RetryAfter` rounds up for the same reason).
- `sendBatch(bodies)` sends its bodies in one call, all or none.
- `sendValue(message)` takes any `Codable` value and sends exactly the message
  `send(Json.encode(message))` would. The call site does the encoding, so nothing
  can go wrong with the text: `OrderEvents.sendValue(order)`.
- `sendValueWith(message, QueueSend { delay: Some(30.seconds) })` is `sendWith`
  for a `Codable` value, with the same delay rules. `sendValueBatch(messages)`
  is `sendBatch` for a `List` of `Codable` values: all or none, and a message
  that cannot be encoded faults before anything is sent. The message type is
  inferred from the arguments.

Text that is not JSON faults the send, and so does going over the platform's
caps: 128 KB a message, and 100 messages or 256 KB a batch. Delivery is at least
once and the platform stores the messages, so make consumers idempotent and keep
secrets out of bodies.

When a context in the project consumes the queue the instance names, the typed sends
are checked against the consumer's message type: a `sendValue`, `sendValueWith` or
`sendValueBatch` (its elements) that sends a type the consumer cannot accept is
`bynk.queue.message_type_mismatch`, by the comparison a cross-context call gets, so a
stronger refinement is admitted where the consumer expects a weaker one. `send`,
`sendWith` and `sendBatch` take JSON text the compiler cannot check, so they warn
(`bynk.queue.untyped_send`) and name the typed form; they stay legal for forwarding a
body that is already encoded. A queue nobody in the project consumes is not checked.
See [Queue](/reference/queue/#producers-and-consumers-agree).

In tests each instance accepts every send, checking that each body is JSON (and
a delay is in range) as the platform binding does; nothing is delivered to a
consumer. `stub OrderEvents.send(_)` and `expect OrderEvents.send called` work as
for any capability. `Queue` is experimental: list `"bynk.cloudflare.Queue"`
under `[unstable] allow`. `bynk deploy` creates the queue when it is missing;
see [Deploy to Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#queues).

A consumer reads what the platform knows about a delivery by taking a `QueueDelivery` as a
second `on message` parameter: `attempts: Int`, the times the consumer has been given the
message starting at 1, and `sentAt: Instant`, when it was sent. It is a plain record of
`bynk.cloudflare` (`consumes bynk.cloudflare { QueueDelivery }`), not experimental. See
[Queue](/reference/queue/#delivery-metadata).

An `on batch` consumer takes its batch as `List[Queued[T]]` and answers with a `BatchResult`: all three are plain
types of `bynk.cloudflare` (`consumes bynk.cloudflare { Queued, BatchResult }`), not experimental, beside
`QueueDelivery`.

- **`Queued[T]`** is `{ message: T, delivery: QueueDelivery, handle: Handle }`, one message of the batch.
- **`Handle`** is opaque: it names one message of one batch, can only be had from a `Queued`'s `handle`, and is not a wire
  value (`bynk.queue.handle_escapes`).
- **`BatchResult`** is `{ retry: List[Handle] = [] }`. A message not named in `retry` is acknowledged, so
  `BatchResult {}` acknowledges the batch.
- **`BatchOutcome`** is `{ acked: List[Int], retried: List[Int], skipped: List[Int] }`, what a test's `svc.batch(…)` yields.

See [Queue](/reference/queue/#batch-handler) and [Testing](/reference/testing/#cron-queue-system).

### Writing events: `Analytics`

`Analytics` writes events to a Workers Analytics Engine dataset. Each dataset is
a named instance that takes no options, and a bare `given Analytics` is refused
(`bynk.capability.instance_only`):

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Analytics }

capability Signups = Analytics
```

`Signups` binds as `env.ANALYTICS_SIGNUPS`, an `[[analytics_engine_datasets]]`
entry. The dataset's name is derived, never written: the context's Worker and
the capability in snake case, so `shop.cart`'s `Signups` writes to
`shop_cart_signups`, and to `shop_cart_signups_staging` under `--env staging`.
Underscores, not hyphens, because the dataset is the table you query in the SQL
API (`SELECT … FROM shop_cart_signups`). An option is
`bynk.capability.unknown_option`, `@dataset("…")` included.

A data point is a `DataPoint`:

```bynk,fragment
on POST("/signup/:plan") (plan: String) -> Effect[HttpResult[String]] by Visitor given Signups {
	let _ <- Signups.write(DataPoint { index: Some(plan), blobs: [plan, "web"], doubles: [1.0] })
	Created("counted")
}
```

- `index` is the sampling key, at most 96 bytes; `None` samples the dataset as
  a whole. In SQL it is `index1`.
- `blobs` are text dimensions, at most 20 and at most 16 KB in total
  (`blob1`…`blob20`, in order).
- `doubles` are numbers, at most 20, each finite (`double1`…`double20`).

#### Typed points: `writeValue`

A record type can be the data point's schema, so the order of the columns is
written once, in the type, and not in every `DataPoint`:

```bynk,fragment
type Signup = {
	@index plan: String,
	channel: String,
	country: String,
	amount: Decimal,
	seconds: Duration,
}
```

```bynk,fragment
on POST("/signup/:plan") (plan: String) -> Effect[HttpResult[String]] by Visitor given Signups {
	let _ <- Signups.writeValue(Signup { plan: plan, channel: "web", country: "GB", amount: 9.99d, seconds: 2.seconds })
	Created("counted")
}
```

`writeValue` is lowered over the instance's `write`, so a point that is over a limit faults the
same way and a test stubs and observes `Signups.write`. The type argument is the argument's record
type unless you write it (`Signups.writeValue[Signup](…)`). The compiler computes the mapping from
the record, in declaration order:

| Field | Column |
| --- | --- |
| `String`, or a refined or opaque `String` | `blob1`, `blob2`, … |
| a payload-less enum | a blob, the variant's name |
| `Bool` | a blob, `"true"` or `"false"` |
| `Int`, `Float` | `double1`, `double2`, … |
| `Decimal` | a double, its float value (a double cannot hold every `Decimal` exactly) |
| `Duration`, `Instant` | a double, in milliseconds (`Instant` since the epoch) |
| one `@index` field, a `String` | `index1` |

A record with over 20 blob or 20 double fields, a second `@index`, an `@index` that is not a
`String`, or a field of any other type (a `List`, an `Option`, a nested record, `Bytes`) is
`bynk.types.analytics_point_shape`, naming the field. Reordering the fields changes what each column
holds, so keep a point's fields in the order its reports were written against; appending a field is
safe. Use `write` for a point whose shape is not a record.

The typed read, [`AnalyticsSql.select[T]`](#typed-reads-selectt), reads a record back by the same
mapping.

**The lock.** Points already written keep their column positions, so the mapping of each
instance is recorded in `bynk.schema.lock` under `[analytics]`, and a build refuses a change to it
(`bynk.analytics.mapping_changed`): a field moved, retyped (text to number, a `Bool` to a `String`)
or removed, or a different `@index`. Appending a field, and renaming one in place, are allowed and
the lock follows. If the change is intended, `bynk lock accept-analytics <Instance>` rewrites the
entry; commit the lock with the change.

A point over a limit faults the write; the platform's own cap of 250 writes per
Worker invocation faults with the platform's error. The write is sent after the
response, so it never delays one. Reading is [`AnalyticsSql`](#reading-events-analyticssql).
The platform keeps data for three months, readable with any account
analytics token, so keep secrets and personal data out of it.

`dataset()` is the dataset's name as a table in a query: `events.analyticsEngine.shop_cart_signups`,
and `events.analyticsEngine.shop_cart_signups_staging` under `--env staging`. A query reads the
environment it runs in without writing either name: [`AnalyticsSql.query`](#reading-events-analyticssql)
takes the instance (`Signups`) and fills `{dataset}` in its SQL with this name.

The name comes from one `[vars]` entry per dataset in the generated configuration,
`BYNK_DATASET_ANALYTICS_SIGNUPS` for `Signups`, which `bynk deploy` qualifies for each environment
as it does the binding's `dataset`. Names starting `BYNK_DATASET_` are reserved: a
`[test.targets]` `vars` entry with one is refused. In tests `dataset()` answers a stand-in
(`events.analyticsEngine.test_signups`), and `stub Signups.dataset() returns …` gives another.

In tests each instance accepts every write within the limits, and faults on one
over them, as the platform binding does. `stub Signups.write(_)` and
`expect Signups.write called` work as for any capability. `Analytics` is
experimental: list `"bynk.cloudflare.Analytics"` under `[unstable] allow`.
`bynk deploy` has nothing to create, since the platform makes a dataset on its
first write; see
[Deploy to Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#analytics-engine-datasets).

### Reading events: `AnalyticsSql`

`AnalyticsSql` reads Analytics Engine datasets through the account's
[SQL API](https://developers.cloudflare.com/analytics/sql-api/workers-binding/). It is
bound once per Worker and used bare, as `Ai` is: there are no named instances, and
`capability X = AnalyticsSql` is refused (`bynk.capability.base_not_instantiable`).

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Analytics, AnalyticsSql, AnalyticsSqlError }

capability Signups = Analytics

type Row = { n: Int }

service report from http {
	on GET("/signups/:country") (country: String) -> Effect[HttpResult[Int]] by Visitor given AnalyticsSql, Signups {
		let res <- AnalyticsSql.query(Signups,
			"SELECT sum(_sample_interval) AS n FROM {dataset} WHERE blob1 = $1 AND timestamp > NOW() - INTERVAL '1' DAY",
			[Text(country)])
		match res {
			Ok(r) => {
				let rows = Json.decode[List[Row]](r.data)
				match rows {
					Ok([first]) => Ok(first.n),
					_ => ServerError("the reply was not one count"),
				}
			},
			Err(SqlRetryable(_)) => ServerError("try again shortly"),
			Err(_) => ServerError("the query was refused"),
		}
	}
}
```

**Editor support.** In the first argument of `query` and `select` the editor offers the project's
`Analytics` instances; hovering `{dataset}` in the SQL literal shows the table it stands for, and
the placeholder has its own semantic token. Hovering a field of a record an instance is written
with shows the column it goes to (`blob3`, `double1`, `index1`), a field-name position in a record
read by `select[R]` offers the fields the instance is written with, `@index` is highlighted as an
annotation, signature help shows the type argument of `writeValue[T]` and `select[T]`, and the
lock's `bynk.analytics.mapping_changed` appears in the editor as it does on `bynk check`.

`query(dataset, sql, params)` takes, first, the `Analytics` instance whose dataset it reads, which
must be in the handler's `given` like any capability it uses. The SQL is **a string literal, a
`"""` block or a `String` constant bound to one**, as for [`D1`](#sql-databases-d1), so no request
data can reach the text, and a value that did could read another dataset on the account or drop the
time bound. A `{dataset}` in the SQL is replaced, in the Worker, with the instance's table for the
environment it runs in: `events.analyticsEngine.shop_cart_signups`, or the `_staging` one under
`--env staging`. It may appear any number of times, or not at all. A query over several datasets is
a later extension. SQL built at run time is `bynk.types.sql_not_literal`, which names the
replacement; values go in `params`.

The binding is `CF_ANALYTICS_SQL`, an `[analytics]` stanza that names no resource, so
`bynk deploy` has nothing to create. A result is:

```bynk,fragment
type AnalyticsSqlStatistics = { elapsedMs: Int, rowsRead: Int, bytesRead: Int }
type AnalyticsSqlResult     = { data: String, rows: Int, statistics: AnalyticsSqlStatistics }
type AnalyticsSqlError      = | SqlRetryable(message: String) | SqlRejected(message: String)
```

- `data` is the result rows as JSON text, an array of objects keyed by column; decode it
  with `Json.decode`. `rows` is how many result rows there are, which is not what a `count()`
  counted: `SELECT count()` without a `GROUP BY` is always one row, with the count in `data`.
- `SqlRetryable` is a failure the platform marks as worth another try; `SqlRejected` is
  every other failure, and a reply that is not the documented shape. `AnalyticsSqlError`
  is an [extensible enum](#extensible-enums): a `match` over it needs an `Err(_)` arm.
- Parameters are `SqlValue`s, as for `D1`, and bind positionally as `$1`, `$2`, and so
  on. The query may be one `Sql` instead, `AnalyticsSql.query(Signups, sql"… WHERE blob1 =
  \(country)")`, whose holes are the parameters, numbered `$1`, `$2`, … in order; `{dataset}`
  in its text is a literal brace, not a hole, and is filled as in a `String`. A hole's value
  is the `SqlValue` its type gives for `D1`, so one the platform cannot take (`Bytes`) is
  `SqlRejected`. A test stubs `AnalyticsSql.query(_, _, _)` and sees the lowered text and the
  values as `params`. Analytics SQL takes `Null`, `Integer`, `Real`, `Text` and `Boolean`; a `Blob`,
  an `Integer` outside the exactly-representable range or a non-finite `Real` is
  `SqlRejected`, and nothing is sent.

The rules of the SQL API apply as the platform states them, and the query is checked
only by the platform:

- A dataset is read as `events.analyticsEngine.<DATASET>`; `{dataset}` stands for the name of
  one of yours, for the environment the Worker runs in. Any other dataset on the account is named directly in the SQL text.
- Bound the query's time range from below (a lower `timestamp` bound), so it reads a
  window rather than the whole retention period.
- Do not filter on `accountTag` or `zoneTag`, and do not add a `FORMAT` clause: the
  binding scopes the query to your account and returns JSON itself.

#### Typed reads: `select[T]`

A record read back is `select[T]`, the counterpart of the [typed point](#typed-points-writevalue)
written with `writeValue`. The compiler writes the `SELECT` list from `T` and the record the
instance is written with, so the columns are never counted by hand:

```bynk,fragment
type Signup  = { @index plan: String, country: String, seats: Int }
type Seats   = { plan: String, seats: Int }
type ByCountry = { country: String, n: Int }
```

```bynk,fragment
let seats <- AnalyticsSql.select[Seats](Signups, "FROM {dataset} WHERE timestamp > NOW() - INTERVAL '1' DAY", [])
// SELECT index1 AS "plan", double1 AS "seats" FROM {dataset} WHERE …

let by_country <- AnalyticsSql.select[ByCountry](Signups,
	", sum(_sample_interval) AS n FROM {dataset} WHERE timestamp > NOW() - INTERVAL '1' DAY GROUP BY country", [])
// SELECT blob1 AS "country", sum(_sample_interval) AS n FROM {dataset} WHERE … GROUP BY country
```

- The tail is a literal, as for `query`, and starts at `FROM`, or at a comma that continues the
  select list with what the compiler cannot know, as `sum(_sample_interval) AS n`.
- The tail may instead be one `Sql`, with no third argument: `AnalyticsSql.select[Seats](Signups,
  sql"FROM {dataset} WHERE blob1 = \(plan)")`. Its holes are the parameters, `$1`, `$2`, … in order,
  and `{dataset}` stays a literal brace. The checker has to read the `Sql`, so it is a literal in
  place, a constant, or a call of a function whose body is one `sql` literal (otherwise
  `bynk.types.sql_not_literal`).
- Each field of `T` is a field of the record `Signups` is written with (`Signups.writeValue`
  anywhere in the context), read from its column, or an alias the tail defines with `AS`. An
  alias the tail defines takes the place of the written column of that name, so a field can total
  itself (`, sum(double1) AS seats FROM …`). Aliases are found at the top level of the select
  list, in any case, bare or quoted; an `AS` inside a cast or a subquery is not one. A field
  that is neither is `bynk.types.sql_row_shape`, naming it; so is a field read as the wrong kind
  (text for a number column, or a number for a blob), and a `T` that is not a record.
- A text field is a `String` (or a refined or opaque one) and reads a blob or the index; a number
  field reads a double as the type it was written with, or as `Float` (a `Float` column read as
  `Int`, or an `Instant` as a `Duration`, is refused, because the first fractional value would
  fail); an `Option` of either is read too. An `Int` field also reads a 64-bit integer the platform
  returns as text, as `count()` may be. A `Bool` or an enum is written as text, so it is read as a `String`.
- `Signups` written with more than one record type is refused
  (`bynk.types.argument_mismatch`): which columns a typed read means would be a guess.
- The call gives `Result[List[T], AnalyticsReadError]`: `AnalyticsQuery(error)` is the query's
  own failure, `AnalyticsDecode(error)` a row that did not fit `T`.
- It runs over `query`, so a test stubs `AnalyticsSql.query(_, _, _)` and sees the written SQL.

There is no local implementation, so under `bynk dev` a query runs on your Cloudflare
account and reads your deployed datasets. The development copy of the Worker's
configuration marks the binding `remote = true`, and `bynk dev` warns once, on the first
query, unless `analytics-sql = "allow"` is under `[dev]` in `bynk.toml`.

A test never reads Analytics Engine: `query` **faults** until
`stub AnalyticsSql.query(_, _, _) returns …` gives it a reply, so a test never reaches
the account. `AnalyticsSql` is experimental: list `"bynk.cloudflare.AnalyticsSql"`
under `[unstable] allow`.

### The running version: `Version`

`Version` reports which version of the Worker is running, from Cloudflare's
Version metadata binding. A Worker has one such binding, so `Version` is used
bare, with no named instances (`capability Build = Version` is
`bynk.capability.base_not_instantiable`):

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Version, WorkerVersion }

type Health = { version: String, tag: Option[String] }

service api from http {
	on GET("/health") () -> Effect[HttpResult[Health]] by Visitor given Version {
		let v <- Version.current()
		Ok(Health { version: v.id, tag: v.tag })
	}
}
```

`current()` gives a `WorkerVersion`: `id`, the version's id; `tag`, its tag, or
`None` when it was uploaded without one; and `deployed`, the `Instant` the
version was created. It is the same for every call in a deployment. Report it
from a health route, or write it beside an `Analytics` point, to tell which
version served a request.

A Worker whose code reaches `Version`, directly or through a provider's `given`,
declares `[version_metadata]` bound as `env.CF_VERSION_METADATA`; one that does
not declares nothing, and consuming `bynk.cloudflare` for `Version` alone
declares no KV namespace. There is nothing for `bynk deploy` to create.

Under `bynk dev` the id is a local one. In a test, `Version` reports a fixed
version (id `"test"`, no tag, `deployed` at the epoch), so a result never
depends on when or where the test runs, and `stub Version.current() returns …`
gives another. A `system` test's Workers report id `"integration"`. `Version` is
experimental: list `"bynk.cloudflare.Version"` under `[unstable] allow`.

### Workers AI: `Ai`

`Ai` runs a model on Cloudflare's [Workers AI](https://developers.cloudflare.com/workers-ai/)
through the Worker's `[ai]` binding, which needs no API token and no account id.
A Worker has one such binding, so `Ai` is used bare, with no named instances
(`capability Chat = Ai` is `bynk.capability.base_not_instantiable`):

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Ai, AiError }

service translate from http {
	on POST("/translate") (text: String) -> Effect[HttpResult[String]] by Visitor given Ai {
		let reply <- Ai.run("@cf/meta/m2m100-1.2b", Json.encode(TranslateIn { text: text, source_lang: "en", target_lang: "fr" }))
		match reply {
			Ok(json) => Ok(json),
			Err(ModelNotFound) => NotFound,
			Err(_) => ServerError("model unavailable"),
		}
	}
}
```

`run(model, input)` runs any model by its id. `input` is the model's JSON input
as text and the reply is the model's JSON output as text, so a model Cloudflare
ships tomorrow works today: build the input with `Json.encode` and read the
reply with `Json.decode` in a second step, which returns a matchable error
instead of faulting when a model's output is not the shape you expected. The
model id is a string, checked only for being 1 to 128 characters of
`A-Z a-z 0-9 @ / . _ : -`; an `input` that is not a JSON object is a fault. A
model that answers with binary data (an image, say) is `AiFailed`.

`generate` and `embed` are typed for the two tasks whose shape is the same across
models:

```bynk,fragment
type ChatRole = enum { System, User, Assistant }
type ChatMessage = { role: ChatRole, content: String }
type GenerateRequest = {
	messages: List[ChatMessage],
	maxTokens: Option[Int] = None,
	temperature: Option[Float] = None,
	topP: Option[Float] = None,
	seed: Option[Int] = None,
}
type TokenUsage = { promptTokens: Int, completionTokens: Int }
type Generation = { text: String, usage: Option[TokenUsage] }
```

`generate(model, request)` is chat-style generation: `request.messages` must not be
empty (a fault), a setting left `None` is the model's own default, and the
`Generation` has the model's `text` and, when the platform reported it, its token
`usage`. The text comes from the model's `response`, or from
`choices[0].message.content` for a model that answers in that shape instead. `embed(model, texts)` embeds a batch and returns one vector per text, in
order and all the same length, which pairs with a vector index's `List[Float]` unchanged; an empty `texts`
is a fault. `embed` does not check how many texts one call may carry, since the
limit is the model's and drifts: a call over it is `InvalidInput`. The
embeddings use the platform's default pooling, so an index built from them stays
consistent. Both return `BadReply(message)` when the platform answers but not in
the shape they promise (a model that is not of that kind, or an embedding reply whose vectors are empty or of different lengths), and never fault on
it; `run` returns the model's JSON as given and cannot be a `BadReply`.

`runStream(model, input)` is `run` with the reply streamed, for serving a model's
output as it is produced:

```bynk,fragment
service chat from http {
	on GET("/chat") () -> Effect[HttpResult[String]] by Visitor given Ai {
		let started <- Ai.runStream("@cf/meta/llama-3.2-1b-instruct", "{\"prompt\": \"Tell me a story\"}")
		match started {
			Ok(events) => Streaming(events),
			Err(_) => ServerError("model unavailable"),
		}
	}
}
```

Each element is one event of the model's own stream, as the JSON text of that
event, so the client sees what Workers AI sends (the shape is the model's: a
handler that wants text deltas uses `generateStream` below, which reads them). The
binding asks the model to stream; the terminal `[DONE]` marker is consumed, not
yielded. A refusal before the stream starts (an unknown model, a usage limit) is
the `Err`, so the handler can answer with an ordinary response; a failure after
the first event faults the stream and aborts the response, as a failing producer
does. A model that does not stream is `AiFailed`. A client that hangs up cancels
the model's stream, once the Worker next writes to it. A stream a handler never
reads or serves is never cancelled, as with any `Stream`: read it or serve it. Like every `Stream`, the
result is read once and cannot cross a service boundary: the handler that calls
`runStream` is the one that serves it.

`generateStream(model, request)` is `generate` streamed, and what a chat UI wants:
the same `GenerateRequest`, and a `Stream[String]` of the **text** each event added,
ready for `Streaming(…)`:

```bynk,fragment
service chat from http {
	on POST("/chat") (body: String) -> Effect[HttpResult[String]] by Visitor given Ai {
		let request = GenerateRequest {
			messages: [ChatMessage { role: ChatRole.User, content: body }],
		}
		let started <- Ai.generateStream("@cf/meta/llama-3.2-1b-instruct", request)
		match started {
			Ok(deltas) => Streaming(deltas),
			Err(Overloaded) => ServiceUnavailable("try again shortly"),
			Err(_) => ServerError("model unavailable"),
		}
	}
}
```

An event's text is its `response`, or `choices[0].delta.content` for a model that
answers in that shape, as `generate` reads both. A known event that adds no text
is skipped: a `usage` report (alone, or with the padding field `p`), a role-only
or finishing `choices` delta, and an empty or `null` `response`. Any other event
faults the stream, naming the event's top-level keys and never its values (they
may echo what a user wrote), so a shape Cloudflare adds shows as a fault and not
as silent empty text. A refusal before the first event is the `Err`, as for
`runStream`, and a model that does not stream is `AiFailed`. Token usage is not in
the stream. The stream is read once, like every `Stream`. In a test, stub it with
the deltas: `stub Ai.generateStream(_, _) returns Ok(Stream.of(["Hel", "lo"]))`.
`generateStream` is experimental, like `Ai`.

An `AiError` is `ModelNotFound` (an id the platform does not know, or has
retired), `InvalidInput(message)` (a request refused as malformed or too large),
`QuotaExceeded` (a usage limit of the account, or a model its plan does not
include), `Overloaded` (temporary capacity, worth retrying), `BadReply(message)`
(`generate` and `embed` only: the reply was not the shape promised) or
`AiFailed(message)` (anything else, with the platform's message). Cloudflare
adds error codes over time, so a `match` over `AiError` needs a wildcard.

A Worker whose code reaches `Ai`, directly or through a provider's `given`,
declares `[ai]` bound as `env.AI`; one that does not declares nothing. There is
nothing for `bynk deploy` to create.

Workers AI is a remote service on your Cloudflare account, so a call may incur
charges, and a model's reply is untrusted input like any other user text. See
Cloudflare's [Workers AI pricing](https://developers.cloudflare.com/workers-ai/platform/pricing/)
for what applies, and put a `RateLimit` in front of any handler an anonymous
caller can reach. In a test every `Ai` operation faults until it is stubbed
(`stub Ai.run(_, _) returns …`), so a test never reaches Workers AI, and a
`system` test's Workers behave the same. `Ai` is experimental: list
`"bynk.cloudflare.Ai"` under `[unstable] allow`.

#### Typed output: `Ai.generateValue[T]`

`Ai.generateValue[T](model, request)` asks the model for structured data and gives it back as a
`T`: it returns `Effect[Result[T, AiError]]`. The compiler writes `T`'s JSON Schema into the call,
the binding asks Workers AI for schema-constrained JSON (`response_format`), and the reply is
decoded and checked as `T` by the ordinary decoder, refinements included.

```bynk,fragment
type Severity = enum { Low, Medium, High }
type Triage = { severity: Severity, summary: String where MaxLength(200), tags: List[String] }
```

```bynk,fragment
let t <- Ai.generateValue[Triage]("@cf/meta/llama-3.3-70b-instruct-fp8-fast", GenerateRequest {
	messages: [ChatMessage { role: ChatRole.System, content: "Classify the ticket." },
	           ChatMessage { role: ChatRole.User, content: body }],
})
match t {
	Ok(triage) => Ok(triage.summary),
	Err(BadReply(why)) => ServerError(why),   // did not decode as Triage; `why` is the path, never the text
	Err(_) => ServerError("the model is unavailable"),
}
```

The schema is the shape a plain-JSON route writes: an `enum` is a string, an `Option` is the value
or `null`, a `String`-keyed `Map` is an object, an `Instant` is RFC 3339 text and a sum with
payloads is an object with `"kind"` beside the payload fields. `T` may be a record, an enum, a sum,
a `List`, an `Option` or a refined base type. A model's JSON mode answers with an object, so a `T`
that is not a record is asked for as the one field of one, `{"value": …}`, and the call unwraps it:
the model is shown `{"value": "High"}` for a `Severity`, and the handler gets `High`. A type with no
schema (one that contains itself, a generic type, a `Map` with a key that is not a `String`) is
`bynk.types.ai_value_shape`, naming the field, and so is one whose schema is larger than 32 KiB
(the schema is sent on every call). A named type the schema uses more than once is defined once,
under `$defs`, and referred to with `$ref`; one it uses once is written where it is used, so a type
that reuses its parts is not larger for the reuse. The schema is `bynk openapi`'s for the same type
in the shape a model is asked for: no prose, every object closed with all its properties required,
a `Duration` as a whole number of milliseconds, and a refinement stated only where the schema can
bound it (a length, a range), since a pattern, a date and a cron schedule are checked when the
reply is decoded.

A reply that is not JSON, or that does not decode as `T`, is `Err(BadReply(message))`, never a
fault: models do not always follow a schema. The message names the kind of failure and the path
(`the reply is not a Triage (StructuralMismatch at $.severity)`) and never the model's text, which
may echo what the user wrote. A model that does not take `response_format` is refused by the
platform and that refusal is the `Err` as it comes, usually `InvalidInput` with the platform's
message: Bynk does not fall back to asking in prose. Which models take a schema is Cloudflare's to
say, and changes; see its [JSON mode](https://developers.cloudflare.com/workers-ai/features/json-mode/)
page. The reply is still untrusted input: it is checked as `T`, not trusted because it matched.

In a test, `generateValue` reads the text of a stubbed `generate`: `stub Ai.generate(_, _) returns
Ok(Generation { text: "{…}", usage: None })` is the JSON the model answered, and the case runs the
same decode production does. Unstubbed, it faults, like every `Ai` operation. `generateValue` is
experimental, like `Ai`: `"bynk.cloudflare.Ai"` under `[unstable] allow` covers it. In the editor,
hovering the call shows the schema it sends.

### Images: `Images`

`Images` resizes, rotates, blurs, converts and draws on images inside the Worker,
through Cloudflare's [Images binding](https://developers.cloudflare.com/images/optimization/binding/).
The image is the bytes you hold (an upload, an object from R2), not a URL. A
Worker has one such binding, so `Images` is used bare, with no named instances
(`capability Resizer = Images` is `bynk.capability.base_not_instantiable`):

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Images, ImageFormat, ImageFit, TransformOptions, OutputOptions }

service avatars from http {
	@raw(contentType: "*/*")
	@limit(maxBody: 1048576)
	on POST("/avatar") (body: Bytes) -> Effect[HttpResult[String]] by Visitor given Images {
		let options = TransformOptions { width: Some(256), height: Some(256), fit: Some(ImageFit.Cover) }
		let r <- Images.transform(body, options, OutputOptions { format: ImageFormat.Webp })
		match r {
			Ok(img) => Raw(img.body, img.contentType),
			Err(InvalidImage(m)) => BadRequest(m),
			Err(ImageTooLarge) => BadRequest("image too large"),
			Err(_) => ServerError("could not process image"),
		}
	}
}
```

`info(image)` reads an image's format and size without transforming it, and
Cloudflare does not bill it. It answers `Raster(format, width, height, size)`
(`size` in bytes) or `Svg`, which the platform reports without dimensions. A
format `ImageFormat` does not name is `ImagesFailed`, and an empty or non-image
input is `InvalidImage`.

`transform(image, options, output)` reads `image` (at most 20 MB), applies
`options` and writes the result as `output` says; the result is buffered whole.
`TransformOptions` has `width` and `height` in pixels, a `fit`
(`ScaleDown`, the platform's default, `Contain`, `Cover`, `Crop`, `Pad` or
`Squeeze`), a `rotate` of 90, 180 or 270 degrees (applied before the resize), a
`blur` radius and a list of `overlays`; a field left `None` is the platform's
default. An `Overlay` is `Bytes` drawn over the image at an offset from `top`,
`left`, `bottom` or `right`, at an `opacity` from 0 to 1, optionally tiled with
`repeat`; overlays are drawn in order. `OutputOptions` needs a `format`
(`Jpeg`, `Png`, `Webp`, `Avif` or `Gif`: the platform has no default; `Heic` is
read only, so it is `InvalidImage` as an output) and takes an
optional `quality` from 1 to 100. The result is an `ImageResult` with the `body`
and the `contentType` it was written with.

`transformStream(image, options, output)` is `transform` over streams, for an
image too large to hold: it reads `image` as a `Stream[Bytes]` and answers an
`ImageStream`, a `body: Stream[Bytes]` with the `contentType`, that a handler
serves with `RawStreamed` as it is read. The options are the same, and the
overlay images stay `Bytes`. A refusal before the stream starts (a non-image, an
option out of range) is the `Err`, so the handler can answer with an ordinary
response; a failure after the first chunk faults the stream. Like every
`Stream`, both are read once, and the result cannot cross a service boundary:
the handler that calls `transformStream` is the one that serves it. The
platform's input limit still applies. In a test it faults until stubbed
(`stub Images.transformStream(_, _, _) returns …`).

An uploaded image is untrusted input, so a bad one is a value, not a fault. An
`ImagesError` is `InvalidImage(message)` (the input is not an image, or an
option is out of range), `UnsupportedImage` (a format the platform cannot read
or write), `ImageTooLarge` (over the platform's size or area limit) or
`ImagesFailed(message)` (anything else, with the platform's message).
The binding itself refuses an empty image, a `width` or `height` below 1, a
`rotate` other than 90, 180 or 270, an `opacity` outside 0 to 1, a `quality`
outside 1 to 100 and an overlay positioned from both opposite edges, as
`InvalidImage`, without calling the platform. The platform's own limits
(dimensions, area, blur radius) are not repeated here: it enforces them and
reports them as an `ImagesError`, so see Cloudflare's
[Images limits](https://developers.cloudflare.com/images/get-started/limits/).
Cloudflare adds formats, fits and error codes over time, so a `match` over
`ImageFormat`, `ImageFit` or `ImagesError` needs a wildcard.

A Worker whose code reaches `Images`, directly or through a provider's `given`,
declares `[images]` bound as `env.IMAGES`; one that does not declares nothing.
There is nothing for `bynk deploy` to create.

Calls are billed by Cloudflare as unique transformations; see Cloudflare's
[Images pricing](https://developers.cloudflare.com/images/pricing/) for what
applies, and put a `RateLimit` in front of any handler an anonymous caller can
reach. Under `bynk dev` the binding runs locally in Cloudflare's low-fidelity
form, which supports only `width`, `height`, `rotate` and the output format:
`fit`, `blur`, `overlays`, `quality` and some formats are not reproduced there,
so check the output on a deployed Worker. In a test every `Images` operation
faults until it is stubbed (`stub Images.info(_) returns …`), so a
test never reaches Cloudflare Images, and a `system` test's Workers behave the
same. There is no fake transform, because an image handed back unchanged would
make a test pass for the wrong reason. `Images` is experimental: list
`"bynk.cloudflare.Images"` under `[unstable] allow`.

### Account secrets: `StoredSecret`

`StoredSecret` reads one secret of a Cloudflare [Secrets Store](https://developers.cloudflare.com/secrets-store/).
A Secrets Store belongs to the account, not to a Worker: its secrets are shared
across Workers, rotated in one place, and bound one secret to a binding. That is
what separates it from [`bynk.Secrets`](#the-portable-surface--bynk), whose per-Worker
secrets are portable and are read by name at run time. Each stored secret is a
named instance that says which store and which secret; both options are
required, and a bare `given StoredSecret` is refused
(`bynk.capability.instance_only`):

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { StoredSecret }

capability StripeKey = StoredSecret @store("payments") @secret("stripe-live")

type Charged = { ok: Bool }

service billing from http {
	on POST("/charge") () -> Effect[HttpResult[Charged]] by Visitor given StripeKey {
		let key <- StripeKey.get()
		Ok(Charged { ok: key.reveal().length() > 0 })
	}
}
```

`StripeKey` binds as `env.SECRET_STRIPE_KEY`, a `[[secrets_store_secrets]]`
entry. `@store` and `@secret` are names, each 1 to 255 letters, digits, `-` or
`_` (`bynk.capability.invalid_option`); the store is named, never given by id,
so ids stay out of source.

`get()` returns the value as a [`Secret`](#the-secret-type), not an `Option`. The
binding exists only if `bynk deploy` found the secret, so a missing value at run
time is a platform fault, not something a handler can act on. A `Secret` cannot
be logged or interpolated by accident; `reveal()` is the one deliberate way to
its text.

`bynk deploy` **links** a stored secret and never creates one. It resolves the
store by name through Cloudflare's API, checks the secret is in it, and records
the store's id in `bynk.deploy.lock`, keyed by environment, Worker and
binding. A missing store or secret fails the deploy before anything is pushed,
naming both and the command that creates the secret
(`wrangler secrets-store secret create`). It needs `CLOUDFLARE_API_TOKEN` and
`CLOUDFLARE_ACCOUNT_ID`, the token with "Secrets Store: Read"; see
[Deploy to Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#account-secrets-secrets-store).

Under `bynk dev` the secret is read from the local store, not the account's:
create it with `wrangler secrets-store secret create <store> --name <secret>
--scopes workers` (without `--remote`), where `<store>` is the name written in
`@store`. A test never reads a store: `get()` **faults** until
`stub StripeKey.get() returns` a `Secret` gives it a value, and the value is not
printed by a passing or a failing test. `StoredSecret` is experimental: list
`"bynk.cloudflare.StoredSecret"` under `[unstable] allow`.

### Outbound email: `Email`

`Email` sends mail through Cloudflare's [Email Service](https://developers.cloudflare.com/email-service/)
`send_email` binding. Each use is a named instance, and a bare `given Email` is
refused (`bynk.capability.instance_only`). The instance's annotations are
deploy-time policy, all optional and a closed set (an unknown one is
`bynk.capability.unknown_option`):

| Annotation | Effect on `[[send_email]]` |
|---|---|
| `@to("ops@shop.example")` | `destination_address`: every message goes to this one recipient |
| `@allowedRecipients(["a@x.example", …])` | `allowed_destination_addresses`: the recipients the instance may send to |
| `@allowedSenders(["orders@shop.example", …])` | `allowed_sender_addresses`: the senders the instance may send as |

An address is `name@domain`, with no spaces, control characters, angle brackets,
quotes or commas (`bynk.capability.invalid_option`), and a list has at least one.

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Email, EmailError, EmailMessage }

capability Mail = Email @allowedSenders(["orders@shop.example"])

service orders from http {
	on POST("/receipt") (to: String) -> Effect[HttpResult[String]] by Visitor given Mail {
		let sent <- Mail.send(EmailMessage {
			from: "orders@shop.example",
			to: [to],
			subject: "Your receipt",
			text: Some("Thanks for your order"),
		})
		match sent {
			Ok(id) => Ok(id)
			Err(RateLimited) => Ok("try again later")
			Err(_) => Ok("not sent")
		}
	}
}
```

`Mail` binds as `env.EMAIL_MAIL`. `send` returns the platform's message id, or an
`EmailError` for an outcome a handler acts on: `SenderNotVerified`,
`RecipientNotAllowed`, `RateLimited`, `DailyLimit`, and `SendFailed(message)` for any
other platform error. Cloudflare has further error codes, so `EmailError` is
extensible and a `match` over it needs a wildcard. The catch-all is `SendFailed`,
not `Failed`, so it never shares a name with `SqlError`'s variant.

`EmailMessage` has `from`, `to`, `subject`, and optionally `cc`, `bcc`,
`replyTo`, `text`, `html`, `attachments` (`EmailAttachment`: `filename`,
`contentType`, `content: Bytes`, `inline`) and `headers`. Addresses are plain
`String`s, `"orders@shop.example"` or `"Shop <orders@shop.example>"`; the
platform judges their syntax. An inline attachment's content id is its filename,
so an `html` body refers to it as `cid:logo.png`.

**Faults, not errors.** A platform refusal is a value, because a handler can act
on it. Breaking a documented limit is a programming error, so the call **faults
before anything is sent**: more than 50 recipients across `to`, `cc` and `bcc`,
more than 32 attachments, more than 25 MiB in total (subject, bodies, headers and
attachments, measured as sent: an attachment counts as base64, a third larger
than its bytes), no recipient at all, neither `text` nor `html`, and custom
`headers` over 16 KB.

**Header injection.** `headers` may not set `From`, `To`, `Cc`, `Bcc`, `Subject`
or `Reply-To` (in any case): the message's own fields set those. A header name
that is empty or holds a colon, a space or a control character, and any name or
value holding a line break (CR, LF, U+0085, U+2028 or U+2029), and a value holding another control character (a tab is fine), is refused too. Each faults before the
call, naming the header but never echoing a value, so data that reaches a header
cannot add another.

**Contents are never logged.** Bynk does not log a message body, a header value
or an attachment's content, and a fault names the limit and the count, never the
content.

`bynk deploy` **checks** each `@allowedSenders` domain and never configures one:
it finds the domain's zone on the account and fails, before anything is pushed
and naming every offender, when the domain has no Email Sending enabled; see
[Deploy to Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#sender-domains-email-sending).
Without `@allowedSenders`, an unverified `from` surfaces at run time as
`SenderNotVerified`.

Attachments reach the platform as bytes, not as base64 text, which it would
deliver undecoded. The local simulator under `bynk dev` accepts bytes too, so an
attachment works locally and `--remote` is not needed for one. Cloudflare is
reported to add a line break to the end of a `text/*` attachment, so its size or
checksum may differ on arrival.

A handler that sends mail is a spam relay if anyone can call it: put a
[`RateLimit`](#rate-limiting-ratelimit) in front of it.

A test needs no stub: the unit double is the binding's own provider over an
in-memory outbox, so a send is recorded for `expect Mail.send called with …`,
answers a deterministic id (`"test-message-1"`, then `-2`), and faults on the same
limits and headers. `stub Mail.send(_) returns Err(SenderNotVerified)` forces an
error. At `integration` and `system` each Worker binds its own outbox. `Email` is
experimental: list `"bynk.cloudflare.Email"` under `[unstable] allow`.

### Postgres databases: `Postgres`

`Postgres` queries an existing Postgres database through
[Cloudflare Hyperdrive](https://developers.cloudflare.com/hyperdrive/), over
[postgres.js](https://github.com/porsager/postgres). Each database is a named
instance that takes no options, and a bare `given Postgres` is refused
(`bynk.capability.instance_only`). It is **experimental**: list
`"bynk.cloudflare.Postgres"` under `[unstable] allow`. The step-by-step version
is [Connect an existing Postgres database](/book/guides/effects-and-capabilities/connect-an-existing-postgres-database/).

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Postgres, PgError, PgValue }

capability Main = Postgres

service orders from http {
	on GET("/orders/:id") (id: Int) -> Effect[HttpResult[String]] by Visitor given Main {
		let row <- Main.first("select id, name from orders where id = $1", [PgInteger(id)])
		match row {
			Ok(Some(json)) => Ok(json)
			Ok(None) => Ok("not found")
			Err(PgConstraint(_, _)) => Ok("conflict")
			Err(_) => Ok("failed")
		}
	}
}
```

`Main` binds as `env.HYPERDRIVE_MAIN`, a `[[hyperdrive]]` entry whose `id`
`bynk deploy` fills in. `bynk.toml` says where the connection string comes from,
by the name of an environment variable and never the string:
`[deploy.hyperdrive.Main] connection_env = "MAIN_DATABASE_URL"` makes (or updates)
the Hyperdrive config at deploy, or `config_id = { production = "…" }` adopts one
that exists; `[dev.hyperdrive.Main] connection_env = "MAIN_LOCAL_DATABASE_URL"`
names the local database `bynk dev` serves. See
[Deploy to Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#postgres-databases-hyperdrive)
and [Connect an existing Postgres database](/book/guides/effects-and-capabilities/connect-an-existing-postgres-database/).

**The statement.** The SQL is a string literal (or a `String` constant bound to
one), as for [`D1`](#sql-databases-d1), so data reaches a statement only as a
parameter: placeholders are `$1`, `$2`, …, and `params` binds them in order.
The statement may instead be a [`sql` literal](#sql-literals), whose holes are the
parameters and which `all`, `first`, `run` and `transaction` take in place of the text and the
list. Without a `schema.sql`, Bynk does not check the statement or the parameter count:
Postgres does, and answers a `PgError`.

| `PgValue` | Binds |
|---|---|
| `PgNull` | `NULL` |
| `PgInteger(Int)` · `PgReal(Float)` | a number |
| `PgText(String)` | text |
| `PgBytea(Bytes)` | `bytea` |
| `PgBoolean(Bool)` | `boolean` |
| `PgTimestamp(Instant)` | a `timestamptz` |
| `PgJson(String)` · `PgNumeric(Decimal)` | JSON text and a `Decimal` as its canonical text, which the server types from the column or a cast (`$1::jsonb`, `$2::numeric`) |

The variants carry the `Pg` prefix because a bare `Null`, `Integer`, `Real`,
`Text` or `Boolean` would resolve to `SqlValue`'s. `PgError` is likewise
`PgConstraint`, `PgSerialization`, `PgConnection` and `PgFailed`, since
`Constraint` and `Failed` are `SqlError`'s.

**The rows.** `all` gives every row as a JSON array of objects keyed by column
name, `first` the first row as one object or `None`, for `Json.decode`. The rules
are fixed: `int8` and `numeric` arrive as **strings** (so nothing past 2^53 is
lost), `timestamptz` as ISO-8601 text, `bytea` as base64 (a `Bytes` field decodes
it), `json` and `jsonb` nested as JSON, and a `boolean` as `true` or `false`
(`D1`'s `0` and `1` do not apply). `first` takes the first row of the statement
as written; add `limit 1` when you want the database to stop early. `run` reports
`PgRun { rowCount }`: the rows the statement inserted, updated or deleted, or a
`SELECT` returned.

**The errors.** Every operation answers a `PgError` rather than faulting:

| Variant | When |
|---|---|
| `PgConstraint(sqlstate, message)` | an integrity-constraint violation, SQLSTATE class `23`: unique, not-null, check, foreign key |
| `PgSerialization(message)` | a serialization failure, `40001`, which a retry may clear |
| `PgConnection(message)` | the connection could not be made or was lost; the message is the driver's code, never the host |
| `PgFailed(sqlstate, message)` | anything else, with its SQLSTATE (empty when the driver gave none) |

Postgres has further failure kinds, so `PgError` is extensible and a `match`
over it needs a wildcard. A missing binding is a deployment mistake and faults.

**Connections.** Each statement opens its own connection from
`env.HYPERDRIVE_MAIN.connectionString`, runs with `{ prepare: true }` (so
Hyperdrive can cache it), and closes it before it answers; a Worker may not carry
a socket between requests, and Hyperdrive pools the connections to your database.
Cloudflare allows **six simultaneous connections per Worker invocation**, so a
[`par`](/book/guides/effects-and-capabilities/run-independent-calls-at-the-same-time/)
over more than six statements waits for its turn. The connection string is a
secret: it is never logged and never appears in an error.

**A Worker with a `Postgres` instance** gets `postgres` (pinned to an exact
version) in `out/package.json`, and a `first-party` `[[npm]]` row in `bynk.lock`
that needs no approval. It needs `nodejs_compat`, which the compatibility date
the toolchain emits already provides. `bynk dev` and `bynk deploy` stop and name
the package when it is not installed in the build directory.

**Tests.** There is no in-memory Postgres: a test never reaches a database, so
every operation of an instance **faults until the case stubs it**, as a
`Service` does: `stub Main.run(_, _) returns Ok(PgRun { rowCount: 1 })`, or
`returns Err(PgConstraint("23505", "duplicate key"))` to force an error. At
`integration`, each Worker's `env.HYPERDRIVE_MAIN` faults on its connection
string until the case stubs the instance. `Postgres` has no `system`-tier
behaviour, where a stub has no effect.

A typed read lowers over `all` and `first`, so stubbing those stubs it, with the
rows as JSON text: `stub Main.all(_, _) returns Ok("[{\"id\":\"1\"}]")`.
`transaction` faults the same way until `stub Main.transaction(_) returns …`.

#### Postgres typed reads: `select[T]` and `firstAs[T]`

`select[T]` and `firstAs[T]` read rows straight into a record, as they do for
[`D1`](#d1-typed-reads), so the column list is not spelt twice.
The first argument is the statement **from `FROM` on**, a string literal (or a
`String` constant bound to one) that must not begin with `SELECT`
(`bynk.types.select_tail_has_select`); the compiler writes `SELECT` and `T`'s
fields as quoted identifiers, in declaration order, ahead of it at compile time,
so the SQL is still a constant. Quoting is Postgres': double quotes, with an
embedded quote doubled.

```bynk,fragment
type Order = { id: Int, name: String, placed: Instant, note: Option[String] }

service feed {
	on call(min: Int) -> Effect[Result[List[Order], PgReadError]] by Caller given Main {
		Main.select[Order]("FROM orders WHERE id > $1 ORDER BY id", [PgInteger(min)])
	}
}
// runs: SELECT "id", "name", "placed", "note" FROM orders WHERE id > $1 ORDER BY id
```

A field selects the column of the same name; there is no renaming, so a computed
column stays with `all` and `Json.decode`. The tail is a literal
(`bynk.types.sql_not_literal`), and `T` is the row itself, so `select[List[Row]]`
is refused (`bynk.types.sql_row_shape`).

The tail may instead be one `Sql` (`sql"FROM …"`), whose holes are the parameters, with no second
argument; the column list binds nothing, so they are `$1`, `$2`, … in order. A `MySql` read takes a
`Sql` tail the same way, each hole a `?`. The tail follows the same rules as a `D1` one: a literal
written in place, a constant, or a function whose body is one literal.

```bynk,fragment
Main.select[Order](sql"FROM orders WHERE id > \(min) ORDER BY id")
// runs: SELECT "id", "name", "placed", "note" FROM orders WHERE id > $1 ORDER BY id
```

`select` gives `Result[List[T], PgReadError]` and `firstAs`
`Result[Option[T], PgReadError]`. `PgReadError` is `PgSql(PgError)` for the
statement's own failure and `PgDecode(DecodeError)` for a row that did not
decode. The variants carry the `Pg` prefix because `Sql` and `Decode` are
`SqlReadError`'s.

A row field is one of the [column types](#sql-column-types) (or a refined or
opaque type over a scalar one, or an `Option` of either). Three of the rows' text
forms are read for you, and only in a typed read:

- An `Int` field reads an `int8` that arrives as text, when it is a whole number
  within ±2^53. A larger one fails the decode, naming the field, rather than
  losing digits; read it as a `Decimal` or a `String` column instead. A
  `Duration` field reads a `bigint` of milliseconds the same way.
- An `Instant` field reads a `timestamptz`'s ISO-8601 text and normalises it to
  UTC. The forms are the driver's (`2026-11-11T12:34:56.789Z`) and Postgres' own
  text (`2026-11-11 12:34:56.789+00`, `…+05:30`, `…-0800`, a fraction of up to six
  digits, truncated to milliseconds). A `timestamp` column (no zone, so no
  instant), a `date` column, `infinity` and a `BC` year fail the decode, and a
  `String` field reads each as the server's text: the executor keeps those as
  text, and only a finite `timestamptz` is read as an instant. `Json.decode`
  still reads an `Instant` as epoch milliseconds, as before.

#### Postgres transactions: `transaction`

`transaction(statements)` runs a fixed list of statements **in order, all or
none**, on one connection. A `PgStatement` is `{ sql, params }`, with the `sql` a
literal as for `all`; if one statement fails, every earlier one is rolled back,
the later ones do not run, and the result is that statement's `PgError`. It gives
one `PgRun` per statement, in order.

```bynk,fragment
Main.transaction([
	PgStatement { sql: "insert into orders (name) values ($1)", params: [PgText(name)] },
	PgStatement { sql: "update stock set qty = qty - 1 where name = $1", params: [PgText(name)] },
])
```

A `PgStatement` stays where it is built, as a `SqlStatement` does: it cannot be
stored, sent, received or decoded (`bynk.types.sql_statement_at_boundary`), since
one from outside would carry SQL that was never a literal. An empty list is
`Ok([])` and opens no connection (a missing binding still faults first).

`transaction` runs a list known up front. A read whose result decides a later
write needs the transaction held open between them; Bynk does not offer that, so
make the decision in one statement (`insert … select`, `update … where`) or retry
on `PgSerialization`.

#### Postgres SQL checked for syntax {#postgres-sql-checked-for-syntax}

Bynk does not own your Postgres schema: it is made and changed outside the
project, so there are no migrations to check a statement against, as there are for
[`D1`](#sql-checked-against-the-migrations). A project that keeps a schema file
can still have each literal statement checked. Put a `schema.sql` at the project
root (beside `bynk.toml`) and `bynk check` checks every literal statement of a
`Postgres` capability, in `all`, `first`, `run` and the statements of a
`transaction`:

- `bynk.postgres.sql_param_count` (an **error**): the statement's highest `$n`
  differs from the number of elements in the `params` list written out in place
  (or `let`-bound). The count follows Postgres' rule and is exact: a `$n` inside a
  string, a quoted name, a comment or a dollar-quoted body is text, not a
  parameter.
- `bynk.postgres.sql_invalid` (a **warning**): the statement does not parse with
  the Postgres dialect of [sqlparser](https://github.com/apache/datafusion-sqlparser-rs),
  or is more than one command (a prepared statement takes one). It is a warning
  because that parser is not Postgres' own and can refuse valid SQL, a newer or
  rarer form; it never blocks a build.

Nothing is checked against the tables and columns the file defines: the file's
presence is the switch, and the same file seeds the
[PGlite test double](/reference/testing/#postgres-under-test). Without a
`schema.sql` nothing is checked, and deleting it turns the check off. The typed
reads (`select[T]`, `firstAs[T]`) are not checked, since their text is a tail the
compiler completes. The parser is pure Rust, so the check runs everywhere Bynk
does, the playground included.

### MySQL databases: `MySql`

`MySql` queries an existing MySQL (or MariaDB) database through
[Cloudflare Hyperdrive](https://developers.cloudflare.com/hyperdrive/), over
[mysql2](https://github.com/sidorares/node-mysql2). It is `Postgres`'s twin: the
same operations, the same row and transaction rules and the same deploy path, with
MySQL's placeholders, types and errors. Each database is a named instance, and a
bare `given MySql` is refused (`bynk.capability.instance_only`). It is
**experimental**: list `"bynk.cloudflare.MySql"` under `[unstable] allow`. The
step-by-step version is
[Connect an existing MySQL database](/book/guides/effects-and-capabilities/connect-an-existing-mysql-database/).

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { MySql, MySqlError, MySqlValue }

capability Legacy = MySql

service orders from http {
	on GET("/orders/:id") (id: Int) -> Effect[HttpResult[String]] by Visitor given Legacy {
		let row <- Legacy.first("select id, name from orders where id = ?", [MySqlInteger(id)])
		match row {
			Ok(Some(json)) => Ok(json)
			Ok(None) => Ok("not found")
			Err(MySqlConstraint(_, _)) => Ok("conflict")
			Err(_) => Ok("failed")
		}
	}
}
```

`Legacy` binds as `env.HYPERDRIVE_LEGACY`, a `[[hyperdrive]]` entry (the prefix is
`Postgres`'s, since both are Hyperdrive). `bynk.toml` names the connection string's
environment variable exactly as for `Postgres`
(`[deploy.hyperdrive.Legacy] connection_env`), and the string is a
`mysql://user:password@host:3306/database` URL: it is a secret, and never reaches
the ledger, a generated file, a log, the plan or an error message.

**TLS.** `@tls("…")` says how Hyperdrive secures its connection **to your
database**; the Worker's own connection to Hyperdrive is not part of it. The modes
are `"required"` (the default: encrypted, certificate not checked), `"verify-ca"`
and `"verify-identity"` (the server's certificate is checked against a CA
certificate, and for `"verify-identity"` its host name too). Anything else is a
compile error (`bynk.capability.invalid_option`). `bynk build` writes the mode
beside the Worker's `wrangler.toml`, in `bynk-hyperdrive.json`, which also tells
`bynk deploy` the config is MySQL's. `bynk deploy` sends `"required"` as the
config's `sslmode` (`REQUIRED`). The two `verify` modes need a CA certificate your
Cloudflare account holds, which `bynk deploy` does not upload: for a `verify` mode
it stops and says to upload the CA (`wrangler cert upload certificate-authority`),
make the config with `wrangler hyperdrive create … --ca-certificate-id <id>
--sslmode VERIFY_IDENTITY`, and adopt it with `config_id`. Cloudflare does not
support `DISABLED` or `PREFERRED`.

**The statement.** The SQL is a string literal (or a `String` constant bound to
one), so data reaches a statement only as a parameter. Placeholders are `?`, and
`params` binds them in order. mysql2's `query` substitutes each `?` that is not inside a
single-quoted string, a backtick name or a `-- ` or `/* */` comment with an escaped value
before the statement is sent. **A `?` inside a `"…"` string, or after a `#`, is
substituted too, so it counts as a parameter:** write string literals with single
quotes, and comments with `--`. Bynk uses `query`, not a prepared statement, because a prepared
statement does not survive Hyperdrive's transaction pooling and cannot bind
`LIMIT ?, ?`. `??` (mysql2's identifier placeholder) is not supported.

The statement may instead be a [`sql` literal](#sql-literals), whose holes are the parameters, each written as a `?`,
which `all`, `first`, `run` and `transaction` take in place of the text and the list.

| `MySqlValue` | Binds |
|---|---|
| `MySqlNull` | `NULL` |
| `MySqlInteger(Int)` · `MySqlReal(Float)` | a signed number |
| `MySqlUnsigned(String)` | an unsigned integer, as its digits: an `Int` is signed, and a `BIGINT UNSIGNED` reaches past it |
| `MySqlText(String)` | text |
| `MySqlBytes(Bytes)` | a `BLOB` |
| `MySqlBoolean(Bool)` | `1` or `0`: a `TINYINT(1)`, MySQL's flag |
| `MySqlDecimal(Decimal)` · `MySqlJson(String)` | a `DECIMAL` as its canonical text and JSON text for a `JSON` column, so neither loses a digit |
| `MySqlDateTime(String)` | the wall-clock text of a `DATETIME` (`2026-11-12 09:30:00`): no zone, not an instant |
| `MySqlTimestamp(Instant)` | an `Instant` as UTC text (`2026-11-12 09:30:00.000`): right for a `DATETIME` that holds UTC by convention, and for a `TIMESTAMP` only when the session's zone is UTC |

The variants carry the `MySql` prefix so nothing collides with `PgValue`'s or
`SqlValue`'s.

**The rows.** `all` gives every row as a JSON array of objects keyed by column
name, `first` the first row as one object or `None`, for `Json.decode`. The rules
are fixed: a `BIGINT` (signed or unsigned) and a `DECIMAL` arrive as **strings**,
a `TINYINT(1)` as `true` or `false` (any other `TINYINT` is a number, and `D1`'s
`0` and `1` do not apply), a `BLOB` as base64, a `JSON` column nested, and
`DATETIME`, `TIMESTAMP` and `DATE` as the server's text with no zone put on it
(a typed read's `Instant` field reads a `DATETIME` or `TIMESTAMP` as UTC, as
`MySqlTimestamp` binds it, and refuses a `DATE`; a `String` field reads any of
them as the text). `run` reports `MySqlRun { rowCount, insertId }`: the rows affected
and the `AUTO_INCREMENT` id the statement inserted (`0` when none),
since MySQL has no `RETURNING`. An id or a count past 2^53 is not an `Int`, so
`run` answers `Err(MySqlFailed(0, …))` naming it instead of a `0` that would read
as "inserted none" (outside a transaction the statement has still been applied, so do not retry on it blindly; inside one, the failure rolls the transaction back).

**The errors.** Every operation answers a `MySqlError` rather than faulting, keyed
on MySQL's error number:

| Variant | When |
|---|---|
| `MySqlConstraint(code, message)` | `1062` duplicate key, `1048` null in a `NOT NULL` column, `1452` and `1451` a foreign key, `3819` a check |
| `MySqlSerialization(code, message)` | `1213` a deadlock or `1205` a lock wait timeout, which a retry may clear |
| `MySqlConnection(message)` | the connection could not be made or was lost; the message is the driver's code, never the host, the user or the password |
| `MySqlFailed(code, message)` | anything else, with its error number (`0` when the driver gave none) |

MySQL has further failure kinds, so `MySqlError` is extensible and a `match` over
it needs a wildcard.

**Connections.** Each statement opens its own connection from
`env.HYPERDRIVE_LEGACY`'s `host`, `port`, `user`, `password` and `database`, with
`disableEval: true` (Workers forbid `eval`, which mysql2 otherwise uses), and
closes it before it answers. Cloudflare's guide asks for mysql2 **3.13.0 or
later** and `nodejs_compat`, which the compatibility date the toolchain emits
already provides. A Worker with a `MySql` instance gets `mysql2` (pinned to an
exact version) in `out/package.json`, and a `first-party` `[[npm]]` row in
`bynk.lock` that needs no approval. Cloudflare allows six simultaneous connections
per Worker invocation, as for `Postgres`.

**Typed reads and transactions.** `select[T]` and `firstAs[T]` and `transaction`
behave as `Postgres`'s, with backtick-quoted columns (an embedded backtick
doubled), a `MySqlStatement { sql, params }` per transaction statement, and
`MySqlReadError` (`MySqlSql`, `MySqlDecode`). A row field is one of the
[column types](#sql-column-types) (or a refined or opaque type over a scalar one,
or an `Option` of either); an `Int` or a `Duration` reads a `BIGINT` that arrives
as text, and an `Instant` reads a `DATETIME` or `TIMESTAMP` as UTC.

**Tests.** There is no in-memory MySQL: a test never reaches a database, so every
operation of an instance **faults until the case stubs it**:
`stub Legacy.run(_, _) returns Ok(MySqlRun { rowCount: 1, insertId: 41 })`, or
`returns Err(MySqlConstraint(1062, "Duplicate entry"))` to force an error.
`expect Legacy.run called with sql == "…"` works as for any capability. A
`MySql` instance has no PGlite-style double and no `system`-tier behaviour.

#### MySQL SQL checked for syntax {#mysql-sql-checked-for-syntax}

A project that keeps a `schema.sql` at its root (beside `bynk.toml`) has each
literal `MySql` statement checked, in `all`, `first`, `run` and the statements of a
`transaction`, with [sqlparser](https://github.com/apache/datafusion-sqlparser-rs)'s
MySQL dialect. It is the switch `Postgres`'s check uses:

- `bynk.mysql.sql_param_count` (an **error**): the statement's `?` placeholders
  differ in number from the elements of the `params` list written out in place (or
  `let`-bound). A `?` inside a single-quoted string, a backtick name or a comment
  (`-- ` or `/* */`) is text, not a parameter. The count follows mysql2, which
  substitutes inside a double-quoted string and after `#` too: write string
  literals with single quotes.
- `bynk.mysql.sql_invalid` (a **warning**): the statement does not parse, or is more
  than one command. It is a warning because the parser is not MySQL's own (and
  MariaDB has forms of its own); it never blocks a build.

Nothing is checked against the tables the file defines. Without a `schema.sql`
nothing is checked, and the typed reads are not checked either.

### Vector indexes: `Vectorize`

`Vectorize` is a Cloudflare [Vectorize](https://developers.cloudflare.com/vectorize/)
index: vectors with an id, searched by similarity. It is used only through a named
instance that states the index's fixed shape, because Cloudflare cannot change an
index's dimensions or metric after it exists:

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Vectorize, Vector, QueryOptions, Condition, FilterEq, MetaText }

capability Docs = Vectorize @dimensions(768) @metric("cosine") @indexed(["category:string", "year:number"])

service search from http {
	on GET("/search") (q: String) -> Effect[HttpResult[String]] by Visitor given Docs {
		let hits <- Docs.query(embedding, QueryOptions {
			topK: 5,
			filter: [Condition { field: "category", op: FilterEq(MetaText("faq")) }],
		})
		match hits {
			Ok(found) => Ok(Json.encode(found)),
			Err(_) => ServerError("search unavailable"),
		}
	}
}
```

`capability Docs = Vectorize …` binds as `VECTORIZE_DOCS`, a `[[vectorize]]` entry
naming the index. `@dimensions(n)` (an `Int` from 32 to 1536, the range Cloudflare creates an index with; one outside it is `bynk.capability.invalid_option`) and `@metric("cosine" |
"euclidean" | "dot-product")` are both required; a bare `given Vectorize` is
`bynk.capability.instance_only`. `@indexed([…])` lists the metadata properties a
query may filter on, each written `name:type` with the type `string`, `number` or
`boolean`, at most 10; a malformed entry, an unknown type or more than 10 is
`bynk.capability.invalid_option`. Nothing ties `@dimensions` to an embedding model:
`Ai.embed`'s output length is a runtime fact (768 for
`@cf/baai/bge-base-en-v1.5`, which pairs with `@metric("cosine")`), and a vector of
the wrong length is the platform's `DimensionMismatch`, returned as a value.

A `Vector` is `{ id, values: List[Float], metadata: Option[String], namespace:
Option[String] }`. `upsert` replaces a vector with the same id in full (the platform
does not merge values or metadata) and `insert` keeps an existing id's vector and
writes only new ones. Metadata is a JSON object as text: write it with `Json.encode`
and read it back with `Json.decode` in a second step, so a vector written by an older
version of the program can be skipped or repaired instead of faulting the query.
`upsertValue(vectors)` is `upsert` with typed metadata: a `VectorOf[M]` is a `Vector`
whose `metadata` is an `Option[M]`, encoded by `M`'s codec as `Queue.sendValue` encodes
a message (`M` is inferred from the argument), so `Docs.upsertValue([VectorOf { id,
values, metadata: Some(meta) }])` writes what `upsert` writes with `Json.encode(meta)`.
Metadata is a JSON object on the platform, so an `M` that does not encode to an object
(a bare `String`, say) faults. Writes are typed, and so are the reads `queryValue` and `getByIdsValue`; `query` and `getByIds` stay as text for metadata written outside Bynk. An `Option` field of `M` is written as a tagged object, as `Json.encode` writes it, so keep the properties you filter on non-`Option`.
`queryValue[M](vector, options)` and `getByIdsValue[M](ids)` are `query` and `getByIds`
with each vector's metadata read as `M` on its own, for what `upsertValue` writes: a
`VectorMatchOf[M]` (a `VectorReadOf[M]` for `getByIdsValue`) has `metadata: Option[Result[M,
DecodeError]]`, `None` when the vector has none or the query omitted it, `Some(Ok(m))` when it
reads and `Some(Err(e))` when it does not (a vector stored by an older shape of `M`), so one stale
vector is one `Err` and the rest still read. The error names the path, what was expected and the JSON kind found, never the stored value, so
it is safe to log. Use `returnMetadata: All` with them: an `Indexed` read returns only the
filterable properties, which decode as `M` only when `M` has just those fields. `query` and
`getByIds` are unchanged, for metadata written outside Bynk. They are experimental with the rest of
`Vectorize`, and compiler-lowered over `query` and `getByIds`, so `stub Docs.query(_, _) returns …`
feeds `queryValue` too.

`query(vector, options)` returns the nearest matches, best first, as `VectorMatch`es
with a `score` whose meaning depends on the metric (a larger cosine score is nearer;
a smaller euclidean distance is nearer). `QueryOptions` carries `topK` (5 by default),
`returnValues`, `returnMetadata` (`Omit`, `Indexed` or `All`), an optional `namespace`
and `filter`, a list of `Condition`s that must all hold. A condition tests one
metadata property with `FilterEq`, `FilterNe`, `FilterLt`, `FilterLte`, `FilterGt`,
`FilterGte`, `FilterAnyOf` or `FilterNoneOf`, over a `MetaText`, `MetaNumber` or
`MetaFlag`. The filter is typed, so a user-supplied string can never become an
operator. Before calling, the binding refuses what the platform cannot take whatever
the data (an empty property name, one with a double quote or a leading `$`, one over
512 characters, a range over a flag, or conditions on one property that are not one
lower and one upper bound) as `VectorInvalidInput`; the limits that drift (the
filter's size, `topK`, a batch, metadata) are the platform's to say, and come back as
`VectorInvalidInput(message)` as well (a `topK` over the limit, for one: the platform
refuses a `topK` over 50 with `returnValues` or `returnMetadata: All`). A property can be filtered on only when it is
in `@indexed` and the vector was written after the metadata index existed.

A write (`upsert`, `insert`, `deleteByIds`) returns a `Mutation { id }` and is
queryable only once the platform has processed it, which takes some seconds: a
handler that writes and then queries in the same request will not see its own write.
`getByIds` reads vectors back with their values and metadata. `describe` reports the
index's `dimensions`; its `metric` is an `Option[String]`, `None` because the
platform's `describe` does not report one (the declaration states it, so the metric
of a bound index cannot be checked at run time, so create a development index
with the declared metric: under `bynk dev` only its dimensions are checked, and a
different metric would quietly change scores and ordering).

A `VectorError` is `DimensionMismatch(message)`, `VectorInvalidInput(message)`,
`VectorRateLimited` (worth retrying later) or `VectorFailed(message)` (anything else,
with the platform's message), the `Vector` prefix because `InvalidInput`,
`RateLimited` and `Failed` belong to other error types. Cloudflare adds error cases
over time, so a `match` over `VectorError` needs a wildcard. A call on an index that
does not exist is a platform fault: the deploy creates the index.

A Worker whose code reaches a `Vectorize` instance declares `[[vectorize]]` with
`binding` and `index_name`, the index named for the context and the capability
(`shop.cart`'s `Docs` is `shop-cart-docs`). (`shop.cart`'s `Docs` is `shop-cart-docs`). In a test each `Vectorize` instance is
an exact in-memory index built from its declaration, so a test never reaches
Cloudflare and a retrieval flow runs end to end. It ranks exactly where production
ranks approximately, and a write is visible at once where production takes some
seconds; those are its two differences. A query that names no namespace returns the vectors of every namespace, as on the
platform, and one that names a namespace returns only that namespace's. It enforces
the dimensions, namespaces,
insert versus upsert, all eight filter operators and the platform's limits as read
on 13 November 2026 (a limit it refuses is `VectorInvalidInput`); a filter on a
property that is not in `@indexed` faults, naming the difference, since production
silently matches nothing for it. `stub Docs.query(_, _) returns …` still replaces
any operation. Vectorize is a remote service on your Cloudflare account, so a call
may incur charges; see Cloudflare's [Vectorize pricing](https://developers.cloudflare.com/vectorize/platform/pricing/)
for what applies, and put a `RateLimit` in front of any handler an anonymous caller
can reach. `Vectorize` is experimental: list `"bynk.cloudflare.Vectorize"` under
`[unstable] allow`.

### Mutual TLS: `MtlsCertificate`

`MtlsCertificate` makes an outbound call that presents one of your account's client
certificates, for an origin that requires [mutual TLS](https://developers.cloudflare.com/workers/runtime-apis/bindings/mtls/):
the origin proves its identity during the handshake, and so does the Worker. Each
certificate is a named instance that says which certificate; the option is
required, and a bare `given MtlsCertificate` is refused
(`bynk.capability.instance_only`):

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { MtlsCertificate }

capability Backend = MtlsCertificate @certificate("acme-client")

service orders from http {
	on GET("/orders") () -> Effect[HttpResult[String]] by Visitor given Backend {
		let req = Request {
			method: Get,
			url: "https://orders.acme.example/v1/orders",
		}
		let res <- Backend.send(req)
		match res {
			Ok(r) => Ok("status \(r.status)"),
			Err(_) => ServerError("the origin is unreachable"),
		}
	}
}
```

`Backend` binds as `env.MTLS_BACKEND`, an `[[mtls_certificates]]` entry. `@certificate`
is the certificate's **name** as it was uploaded to the account, never its id, so an
id stays out of source; it is used as written in every environment, and an empty name
is refused (`bynk.capability.invalid_option`). The generated stanza carries the name in
`certificate_id`, which `bynk deploy` replaces with the id it resolves.

`send` has [`Fetch.send`](#the-portable-surface--bynk)'s shape and rules: the same
`Request` (its headers checked the same way), the same `Response`, and `Network` when the
call itself fails, a handshake the origin refuses included. `receiveBytes` and `sendBytes` are
[`Fetch`'s byte forms](#binary-bodies) over the same certificate, with `Fetch`'s defaults for
the timeout and redirects. Unlike [`Service`](#calling-a-worker-outside-the-project-service),
the URL's host **is** the destination: this is a real outbound call, and the certificate is
presented to whatever origin the URL names. `Request`, `Response` and `FetchError` are
`bynk`'s types, so a context that calls `send` also writes `consumes bynk`.

The certificate belongs to whoever uploaded it, with its private key, which never reaches
Bynk or the Worker. Upload it with Wrangler's `mtls-certificate upload`, the dashboard or the
API; see Cloudflare's [mTLS binding page](https://developers.cloudflare.com/workers/runtime-apis/bindings/mtls/)
for what it supports. In particular, Cloudflare does not support presenting a certificate to an
origin that is a proxied zone on Cloudflare: the call fails with a `520`.

`bynk deploy` **links** a certificate and never uploads one. It lists the account's mTLS
certificates through Cloudflare's API, matches the name (client certificates only, never a CA),
writes the id into the Worker's configuration and records the link in `bynk.deploy.lock`, keyed
by environment, Worker and binding. A missing or ambiguous name fails the deploy before anything
is pushed, naming it; an expired or soon-expiring certificate is a warning. It needs
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, the token with "SSL and Certificates: Read";
see [Deploy to Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#mtls-certificates).

There is no local simulation of the binding, so under `bynk dev` a call runs on Cloudflare,
presenting your account's certificate to the origin. The development copy of the Worker's
configuration marks the binding `remote = true` and binds the certificate by the id the last
deploy recorded for the environment, so run `bynk deploy` once first; a certificate no deploy has
linked is reported and a call through it fails. `bynk dev` warns once, on the first call, unless
`mtls = "allow"` is under `[dev]` in `bynk.toml`.

A test never presents a certificate: every operation **faults** until
`stub Backend.send(_) returns …` (or `receiveBytes`, `sendBytes`) gives it a reply, so a test never
reaches the origin.
`MtlsCertificate` is experimental: list `"bynk.cloudflare.MtlsCertificate"` under
`[unstable] allow`.

### AI Search: `AiSearch`

`AiSearch` is a Cloudflare [AI Search](https://developers.cloudflare.com/ai-search/)
instance: a managed retrieval service that indexes a data source (an R2 bucket, a
website, files uploaded to it) and answers from it. Unlike a `Vectorize` index, an
instance is configured and owned by someone (its data source, models, chunking and
sync), so Bynk never creates it: you make it in the Cloudflare dashboard, with
`wrangler` or the REST API, and the Worker only queries it. It is used only through a
named instance that names it:

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { AiSearch, ChatMessage, ChatRole, SearchOptions }

capability Kb = AiSearch @instance("support-docs")

service ask from http {
	on POST("/ask") (body: String) -> Effect[HttpResult[String]] by Visitor given Kb {
		let reply <- Kb.answer([ChatMessage { role: ChatRole.User, content: body }], SearchOptions {})
		match reply {
			Ok(a) => Ok(a.text),
			Err(_) => ServerError("search unavailable"),
		}
	}
}
```

`capability Kb = AiSearch @instance("support-docs")` binds as `AI_SEARCH_KB`, an
`[[ai_search]]` entry naming the instance as written, in every environment.
`@instance("…")` is required; a bare `given AiSearch` is
`bynk.capability.instance_only`, and a missing or empty name is
`bynk.capability.missing_option` or `bynk.capability.invalid_option`.

`bynk deploy` links the instance and never creates it: it looks the instance up by
name before anything is pushed, records it in `bynk.deploy.lock`, and fails, naming
it, when it is missing; a paused instance is a warning. See [Deploy to
Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#ai-search-instances).
Under `bynk dev` the binding is proxied to the deployed instance (the development
copy of `wrangler.toml` carries `remote = true`; the generated file the deploy reads
does not), so a call runs on your Cloudflare account: the first one in a session
prints a one-time warning with a link to Cloudflare's pricing, unless the project
has acknowledged it with `ai-search = "allow"` under `[dev]` in `bynk.toml`.

`search(query, options)` returns the best-matching chunks, best first, as `SearchHit`s
(`id`, `score` from 0 to 1, `text`, `key` the source path or URL, `timestamp` in unix milliseconds and
`metadata` as JSON text when the item has them), for a handler that shows results or
builds its own prompt with `Ai.generate`. `answer(messages, options)` retrieves the
same way and has the instance's own generation model write the reply from the
conversation, which must not be empty; a `SearchAnswer` is `{ text, hits, usage }`. The
generation model is the instance's setting and a call cannot override it. Retrieved
text and generated answers are untrusted input.

`SearchOptions` carries `maxResults` (1 to 50), `matchThreshold` (0 to 1) and
`retrieval` (`Vector`, `Keyword` or `Hybrid`), each `None` to leave the platform's
default; `rewriteQuery` and `rerank`; and `filter`, a list of the same typed
`Condition`s `Vectorize` takes, which must all hold, over the items' `folder`,
`timestamp` and `filename` and the instance's custom metadata. A text value is
matched on its first 64 bytes only. The binding refuses an out-of-range option, or a
filter the platform cannot take (an empty attribute name, a leading `$`, a range over
a flag, or conditions on one attribute that are not one lower and one upper bound), as
`SearchInvalidInput`.

A `SearchError` is `SearchInvalidInput(message)`, `SearchRateLimited` (worth retrying
later), `SearchQuotaExceeded` or `SearchFailed(message)` (anything else, and a reply
that is not the shape the operation promises), the `Search` prefix because the other
names belong to other error types. Cloudflare adds error cases over time, so a
`match` over `SearchError` needs a wildcard. A call on an instance that does not
exist is a platform fault. A freshly written file is not searchable until the instance
has indexed it, and a query against an instance that has indexed nothing is an empty
list, not an error.

In a test every `AiSearch` operation faults until it is stubbed
(`stub Kb.search(_, _) returns …`), so a test never reaches AI Search; `Vectorize` has
an in-memory double for retrieval logic a test wants to run. AI Search is a remote
service on your Cloudflare account, so a call may incur charges; see Cloudflare's
[AI Search pricing](https://developers.cloudflare.com/ai-search/platform/limits-pricing/)
for what applies, and put a `RateLimit` in front of any handler an anonymous caller
can reach. `AiSearch` is experimental: list `"bynk.cloudflare.AiSearch"` under
`[unstable] allow`.

### Containers: `Container`

`Container` runs a server from a Docker image on Cloudflare
[Containers](https://developers.cloudflare.com/containers/) and reaches it over HTTP.
It is used only through a named instance that names the image's build directory and
the port the server listens on:

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { Container, ContainerError }

type TenantId = String where NonEmpty
actor Member { auth = Bearer(secret = "AUTH_SECRET"), identity = TenantId }

capability Renderer = Container @build("containers/renderer") @port(8080) @sleepAfter(5.minutes) @instanceType("standard-1")

service render from http {
	on GET("/render") () -> Effect[HttpResult[String]] by m: Member given Renderer {
		let req = Request {
			method: Get,
			url: "http://renderer/render",
		}
		let res <- Renderer.send("tenant-\(m.identity)", req)
		match res {
			Ok(r) => Ok(r.body),
			Err(Unavailable) => ServiceUnavailable("no capacity"),
			Err(_) => ServerError("render failed"),
		}
	}
}
```

`capability Renderer = Container …` binds as `CONTAINER_RENDERER`, a Durable Object
namespace whose class the compiler generates (`__Container_Renderer`). `@build` (a
`String`) and `@port` (a TCP port, 1 to 65535) are required; a bare `given Container`
is `bynk.capability.instance_only`. `@build` is the project-relative directory that holds the
`Dockerfile`: it must stay inside the project (`bynk.container.build_path`) and hold a
`Dockerfile` (`bynk.container.build_missing`). Bynk does not read or generate the
Dockerfile, and the image must be built for `linux/amd64`.

The optional annotations set how an instance starts. `@sleepAfter(d)` stops an idle
container after `d` (a whole number of seconds, more than zero and at most 6 hours),
applied each time the container starts. Left out, the platform stops the container
shortly after the instance goes inactive, and Bynk states no figure. `@instanceType` is
`"lite"` (the platform's default when none is given), `"standard-1"`, `"standard-2"`,
`"standard-3"` or `"standard-4"`, passed as the instance type when the container
starts. `@forward(["NAME", …])` names Worker secrets passed to the container's process
as environment variables. Their values stay in the Worker's secrets: they are never
written into source, config or the lock file, but every process and dependency in the
image can read them and Bynk cannot scope them further. `@instances(by: K)` types
the instance's names (see below). There is no `@maxInstances`:
the platform has no per-application ceiling for these containers, so only the account's
own limits apply, and `@sleepAfter` and a small `@instanceType` are the levers an
author has.

`send(instance, req)` sends `req` to the container named `instance` and returns its
response; `receiveBytes` returns the body as `Bytes`, and `sendBytes` sends `body` as
the request body (`req.body` must be `None`). `Request`, `Response` and `BytesResponse`
are `bynk`'s, with the same header and body rules as `Fetch`, and the URL's host is not
used for routing. `instance` names one container instance, one process: the same name
reaches the same instance, and a new name starts a new one, so a handler can use one
per tenant, named from who is calling (the example above names it from the
authenticated identity). A name is 1 to 256 bytes with no control character, otherwise the call
faults before anything is sent; it is not a secret, because names appear in
Cloudflare's dashboards and logs. The first call to an instance starts its container,
which takes noticeable time, longer for a larger image, and a container's disk is
ephemeral: a container is not storage. Bynk adds no queue: the container serves
concurrent requests as its own server does. A slow call from inside an agent handler
holds that agent's queue, so call from a service and hand the result to the
agent.

A `ContainerError` is `StartFailed(message)` (the image would not start, or its port
never listened), `Unavailable` (the platform would not start another instance, from
the account's limits), `Timeout` or `Network`, returned as values. Cloudflare adds
error cases over time, so a `match` over it needs a wildcard.

A container has no internet access: Bynk always starts it with outbound access off,
and there is no option to open it in this release. Containers must be pushed to
Cloudflare's own registry; Docker Hub, Amazon ECR and Google's registry
references are not supported for this kind of container. In a test every `Container`
operation faults, naming the instance, until it is stubbed (`stub Renderer.send(_, _)
returns …`), so a test never starts a container, and the system tier gives each Worker
a binding that faults the same way.

**Do not let a caller choose the name.** Every distinct name starts its own
container, a running container costs money, and there is no ceiling to stop it. A
name built from a request's own input (a path or query parameter, the body, a
header or a cookie) on a route anyone can call lets any caller start as many
containers as they have values to send, and `bynk check` warns
(`bynk.container.unbounded_instances`), naming the input and the route. The check
follows the handler's parameters, and the locals bound from them, into the first
argument of `send`, `receiveBytes` and `sendBytes`. It does not warn when the name
comes from a constant, from the authenticated identity, from a closed set (a
`match` over an enum's names), or from a route served `by` an actor that
authenticates; and it does not follow a name through a function, which is where
an author bounds the set, so a name laundered through one is not warned about,
rather than warned about wrongly. A refined type limits what a name looks like, not
how many there are: bound the count with an authenticated actor, a `RateLimit`, or
a closed set.

**A typed key.** `@instances(by: K)` makes the instance's operations take a `K`
where they take a `String`: `send`, `receiveBytes` and `sendBytes` then refuse a
bare `String`, and the key's construction is where the author decides which names
exist.

```bynk,fragment
type TenantId = String where Matches(r"[a-z0-9-]{3,32}")

capability Renderer = Container @build("containers/renderer") @port(8080) @instances(by: TenantId)

service render from http {
	on GET("/render/:tenant") (tenant: TenantId) -> Effect[HttpResult[String]] by m: Member given Renderer {
		let res <- Renderer.send(tenant, req)
		Ok("done")
	}
}
```

`K` is a type declared in the context: a refined type with a refinement, or an
opaque type, over `String`; any other is `bynk.capability.invalid_option`, as is
writing the option without `by:`. The key's string form is the instance's name,
so the limits on a name above (1 to 256 bytes, no control character) still apply
to it. A refined type limits what a name looks like, not how many there are: a
route anyone can call that takes a `TenantId` still lets a caller send any
`TenantId`, so pair a key with an authenticated actor, a `RateLimit`, or a closed
set (a `match` over an enum that builds the key). A key does not make a route
anyone can call safe, so a keyed instance is checked like any other:
`bynk.container.unbounded_instances` warns when its name comes from request input
on a route whose `by` has an open member (`Visitor`, or a sum that includes one),
and does not warn on a route served by an authenticated actor. A `RateLimit` reduces
the rate but does not bound the number of instances (it is usually keyed per client,
so it slows each caller without limiting how many distinct names arrive across many
callers), so `bynk check` does not take it into account and it does not clear the
warning.

A running container costs money. See Cloudflare's
[Containers pricing](https://developers.cloudflare.com/containers/pricing/) and
[limits](https://developers.cloudflare.com/containers/platform/limits/) for what
applies; Bynk states no rates. This release emits the configuration and the generated
class: deploy with `wrangler deploy`, with Docker running.
`Container` is experimental: list `"bynk.cloudflare.Container"` under
`[unstable] allow`.

### SQL statements: `sql` literals {#sql-literals}

A `sql"…"` or `sql"""…"""` literal is a SQL statement whose `\(expr)` holes are bound parameters,
not text spliced into the statement. Its type is `Sql`, an opaque type that only a literal builds,
and a `D1`, `Postgres` or `MySql` operation takes it in place of the statement's text and
parameters. The form is experimental: a project opts in with `bynk.sql.typed` under `[unstable]` in
`bynk.toml`, and a unit that writes one names the type with `consumes bynk.cloudflare { Sql }`.
For a walk-through, see [Writing SQL statements](/book/guides/effects-and-capabilities/write-sql-statements/).

```bynk,fragment
fn byOwner(owner: String, minTotal: Int) -> Sql {
	sql"SELECT id, total FROM orders WHERE owner = \(owner) AND total >= \(minTotal) ORDER BY id"
}

service orders {
	on call(owner: String) -> Effect[Result[String, SqlError]] by Caller given Orders {
		Orders.all(byOwner(owner, 100))
	}
}
```

**Holes.** Each hole is one parameter, numbered in the order the holes are written, so a value
used twice is bound twice. The type of the hole's expression picks the value that is bound, and
the backend that runs the statement picks its family:

| Hole type | `D1` | `Postgres` | `MySql` |
|---|---|---|---|
| `String` | `Text` | `PgText` | `MySqlText` |
| `Int` | `Integer` | `PgInteger` | `MySqlInteger` |
| `Float` | `Real` | `PgReal` | `MySqlReal` |
| `Bool` | `Boolean` | `PgBoolean` | `MySqlBoolean` |
| `Decimal` | `Numeric` | `PgNumeric` | `MySqlDecimal` |
| `Instant` | `Timestamp` | `PgTimestamp` | `MySqlTimestamp` |
| `Bytes` | `Blob` | `PgBytea` | `MySqlBytes` |
| `Option[T]` | `Null` when `None`, else as `T` | `PgNull`, else as `T` | `MySqlNull`, else as `T` |
| `SqlValue`, `PgValue`, `MySqlValue` | itself, in a `D1` statement | itself, in a `Postgres` statement | itself, in a `MySql` statement |

A refined or opaque type over one of these binds as its base. A hole is a value, so no hole is
an identifier or a list, and any other type is `bynk.sql.hole_type`: bind a `Duration` as its
milliseconds, and a list as one JSON text expanded in the statement
(`WHERE id IN (SELECT value FROM json_each(\(Json.encode(ids))))`). A `?`, `?1` or `$1` written in
the text is `bynk.sql.placeholder_in_literal`, since the literal numbers its own holes; a PostgreSQL
`jsonb` existence test is written with `jsonb_exists`, `jsonb_exists_any` or `jsonb_exists_all`,
which are the same tests as functions.

**A value of one backend.** A hole of `SqlValue`, `PgValue` or `MySqlValue` binds as itself, in a
statement of its own backend. A `Sql` carries no backend, so such a hole is accepted only where the
backend that runs the statement is in view: the literal is written directly in the consuming call
(or as an element of the list `batch` or `transaction` takes), or is read out on the literal itself
with `asD1()`, `asPostgres()` or `asMySql()`. Written there for another backend, it is
`bynk.sql.value_backend_mismatch`; written anywhere else (a `let`, a constant or a function body) it
is the same code, and the hole is bound from a plain value instead, which binds in every backend.

**Where a statement goes.** The operation lowers the statement to the text its backend reads, with
the holes' values as the parameters, so a `stub` or an `expect … called with` sees that text:

| Backend | Operations that take a `Sql` | Placeholders |
|---|---|---|
| `D1` | `all`, `first`, `run`; `batch` takes a `List[Sql]`; the tail of `select[T]` and `firstAs[T]` | `?1`, `?2`, … |
| `Postgres` | `all`, `first`, `run`; `transaction` takes a `List[Sql]`; the tail of `select[T]` and `firstAs[T]` | `$1`, `$2`, … |
| `MySql` | `all`, `first`, `run`; `transaction` takes a `List[Sql]`; the tail of `select[T]` and `firstAs[T]` | a bare `?` for each hole |
| `AnalyticsSql` | `query` takes the instance and a `Sql`; the tail of `select[T]` | `$1`, `$2`, … |

A `D1` statement binds at most 100 parameters, D1's limit (`bynk.sql.too_many_parameters`). A typed
read's tail starts at `FROM`, the compiler writing the column list, which binds nothing, so the
tail's holes are numbered from the first. The checker has to read the tail to hold it to that rule,
so it is a literal written in the call, a constant, or a call of a function whose body is a single
`sql` literal; any other `Sql` is `bynk.types.sql_not_literal`. A `Sql` is a whole statement, so it is
never the `sql` of a `SqlStatement`, `PgStatement` or `MySqlStatement`: the error says to pass the
`Sql` values to `batch` or `transaction` directly, as a `List[Sql]`.

**Checking.** A statement the checker can read is checked as a string literal is: a `D1` one against
the migrations ([SQL checked against the migrations](#sql-checked-against-the-migrations)), a
`Postgres` or `MySql` one against the project's `schema.sql`
([Postgres](#postgres-sql-checked-for-syntax), [MySQL](#mysql-sql-checked-for-syntax)). A literal
written in the call, a hole-free constant, and a call of a function whose body is a single `sql`
literal are all read; a `Sql` that arrives some other way (a parameter, a field) is not checked
against a schema, and a typed read refuses it.

**Reading a `Sql` out.** `q.asD1()`, `q.asPostgres()` and `q.asMySql()` give the `SqlStatement`,
`PgStatement` or `MySqlStatement` that backend's operation takes: the text numbered as the backend
numbers it, and the holes' values as `params`. A test reads them to assert on a statement without a
database. A `Sql` is not `Codable`: it cannot be a service parameter or result, a record or event
field, a store field or a `Json` target (`bynk.types.sql_statement_at_boundary`), because one that
came from outside would carry SQL that was never a literal.

A multi-line string tagged `sql` that is a `D1` statement's text draws the hint
`bynk.sql.tagged_statement` in a project that allows `bynk.sql.typed`, and
`bynk check --fix=bynk.sql.tagged_statement` rewrites one written at the call with its `params` as a
list literal. The static rules are in [Static semantics, Sql literals](/reference/spec/static-semantics/#sql-literals).

### SQL databases: `D1`

`D1` queries a D1 database, Cloudflare's SQLite. Each database is a named
instance that takes one optional option, `@jurisdiction`, and a bare `given D1` is refused
(`bynk.capability.instance_only`):

```bynk,fragment
consumes bynk
consumes bynk.cloudflare { D1 }

capability Orders = D1
```

`Orders` binds as `env.D1_ORDERS`, a `[[d1_databases]]` entry. The database's
name is derived, never written: the context's Worker and the capability in
kebab case, so `shop.cart`'s `Orders` is `shop-cart-orders`, and
`shop-cart-orders-staging` under `--env staging`. `@jurisdiction("eu")` (or
`"fedramp"` or `"us"`, the values `R2` and agents take) pins the database to
that [Cloudflare jurisdiction](/book/guides/projects-build-and-deployment/keep-data-in-a-jurisdiction/)
when `bynk deploy` creates it; any other value is
`bynk.capability.invalid_option`. Any other option is
`bynk.capability.unknown_option`.

Statements are SQL text with positional parameters, `?1`, `?2` and so on. Each
parameter is a `SqlValue`, named by SQLite storage class: `Null`,
`Integer(Int)`, `Real(Float)`, `Text(String)`, `Blob(Bytes)`,
`Boolean(Bool)`, which binds as `1` or `0`, `Numeric(Decimal)`, which binds as
its canonical text, or `Timestamp(Instant)`, which binds as integer
milliseconds. (`Decimal` is a keyword, so the variant is `Numeric`, as
`PgNumeric` is.) A `Duration` binds as `Integer(d.toMillis())`, and an enum as
`Text` of its variant's name, a `match` over its variants. A value is always
bound, never spliced into the text.

The SQL must be a string literal, or a bare reference to a `String` `const`
bound to one: the first argument of `all`, `first` and `run`, and the `sql` of
every `SqlStatement`. A constant's value is fixed at compile time and can carry
no run-time input, so a query used in several places can be declared once
(`const CountSql: String = "SELECT count(*) AS n FROM deliveries"`). That
covers a constant bound to a `"""` block, one that names another constant, and
one imported from a commons. A parameter, a `let` binding, an interpolated
string, `"a" + B` (not a constant at all) or any other expression is
`bynk.types.sql_not_literal`, so request
data can't reach the SQL text: write `?1` and pass `Text(id)`. A long
statement reads best as a multi-line string, `"""…"""`, which strips the
closing delimiter's indentation and takes no interpolation holes here (a hole
makes it an interpolated string). Tag it `"""sql` and editors highlight the
statement as SQL; the tag is not part of the value. The statement may instead be a
[`sql` literal](#sql-literals), a `Sql` whose holes are the parameters, which each operation takes
in place of the text and the list; a project that allows `bynk.sql.typed` is hinted from a tagged
`D1`, `Postgres` or `MySql` statement toward that form (`bynk.sql.tagged_statement`).
`bynk check --fix=bynk.sql.tagged_statement` rewrites one written inline with a list literal of
`params`, and a statement in a `const` is hinted with the function form as its suggestion.
A `SqlStatement` stays in the code that built it: it can't be a service
parameter or result, a record or event field, an agent store field or a `Json`
target (`bynk.types.sql_statement_at_boundary`), because one that came from
outside would carry SQL that was never a literal. Send the values instead and
build the statement where it runs.

Rows come back as JSON text, which you decode with `Json.decodeSql` into a
record of your own. It's
[`Json.decode`](/reference/types/#the-json-codec) for SQL rows: SQLite has
no boolean, so a flag column arrives as `0` or `1`, and `Json.decodeSql` reads
those two numbers as `false` and `true` at a `Bool` field:

```bynk,fragment
type Order = { id: String, total: Int, paid: Bool }

service api from http {
	on GET("/orders/:id") (id: String) -> Effect[HttpResult[Order]] by Visitor given Orders {
		let row <- Orders.first("""sql
			SELECT id, total, paid
			FROM orders
			WHERE id = ?1
			""", [Text(id)])
		match row {
			Ok(Some(text)) => match Json.decodeSql[Order](text) {
				Ok(order) => Ok(order)
				Err(_) => ServerError("the order did not decode")
			}
			Ok(None) => NotFound
			Err(_) => ServerError("the query failed")
		}
	}
}
```

- `all(sql, params)` gives every row as a JSON array of objects keyed by
  column name, for `Json.decodeSql[List[Row]]`.
- `first(sql, params)` gives the first row as one object, or `None` when there
  is none.
- `select[T](tail, params)` reads every row into a `List[T]`, and
  `firstAs[T](tail, params)` the first into an `Option[T]`, with the column list
  written from `T` (see below).
- `run(sql, params)` executes a write and gives a `SqlRun { changes, lastRowId
  }`: the rows it changed, and the rowid of the last row it inserted.
- `batch(statements)` runs a `List[SqlStatement { sql, params }]` in order, in
  one transaction: every statement applies, or none does and the result is the
  failing one's error. It gives one `SqlRun` per statement.

A failed statement is never a fault. Every operation gives a `Result` whose
error is a `SqlError`: `Constraint(message)` for a UNIQUE, CHECK, NOT NULL or
foreign-key violation, which a handler answers (a duplicate key is typically a
`Conflict`), or `Failed(message)` for anything else, with the database's
message. `SqlError` is extensible, so a `match` over it needs a wildcard.

`Json.decodeSql[T]`'s `T` is a row: a record whose fields are one of the
[column types](#sql-column-types), a refined or opaque type over a scalar one, or
an `Option` of either (`NULL` is `None`), or a `List` of such records. A `Decimal`
field reads canonical decimal text, so declare its column `TEXT`: a `DECIMAL`,
`NUMERIC` or `REAL` column has numeric affinity in SQLite, arrives as a JSON
number and fails the decode, so the compiler warns where it can see the declared
type (`bynk.d1.decimal_numeric_affinity`). Anything else is
`bynk.types.sql_row_shape`.

#### Column types {#sql-column-types}

`D1`, `Postgres` and `MySql` read the same row field types, in typed reads
(`select[T]`, `firstAs[T]`) and in `Json.decodeSql`, by one storage convention
each. A field that does not read its convention fails the decode, naming the
field.

| Field type | `D1` (SQLite) | `Postgres` | `MySql` |
|---|---|---|---|
| `Int` | `INTEGER` | `bigint` (text, within ±2^53) | `BIGINT` (text, within ±2^53) |
| `Float` | `REAL` | `double precision` | `DOUBLE` |
| `String` | `TEXT` | `text` | `VARCHAR`, `TEXT` |
| `Bool` | `INTEGER` `0` / `1` | `boolean` | `TINYINT(1)` |
| `Bytes` | `BLOB` | `bytea` | `BLOB` |
| `Decimal` | canonical `TEXT` | `numeric` | `DECIMAL` |
| `Instant` | `INTEGER` milliseconds | `timestamptz` | `DATETIME` or `TIMESTAMP`, read as UTC |
| `Duration` | `INTEGER` milliseconds | `bigint` milliseconds | `BIGINT` milliseconds |
| a payload-less enum | `TEXT`, the variant's name | `text` | `VARCHAR`, `TEXT` |

`Instant` and `Duration` as milliseconds sort, and match the wire form; a `D1`
`Decimal` as text compares exactly only when the scales agree, so sort it
numerically with a `CAST`, or keep a separate column. A `D1` `Instant` field also
reads an RFC 3339 text with an offset, as the wire codec does; any other text
fails the decode. Where the compiler can see a `D1` column's declared type it
warns when the field's convention disagrees (`bynk.d1.column_affinity`: an
`Instant` or `Duration` over a `TEXT` column, an enum over an `INTEGER` one). Only `0` and `1` become booleans: a `Bool` column
holding `2` still fails the decode. `Json.decode` itself is unchanged and
still refuses `0`/`1` for a `Bool`, at every boundary.

#### Typed reads: `select[T]` and `firstAs[T]` {#d1-typed-reads}

`select[T]` and `firstAs[T]` read rows straight into a record, so the `SELECT`
column list isn't spelt twice. The first argument is the statement **from
`FROM` on**, a string literal (or such a constant) that must not begin with `SELECT`
(`bynk.types.select_tail_has_select`); the compiler writes `SELECT` and `T`'s
fields as quoted identifiers, in declaration order, and prepends them at compile
time, so the SQL is still a constant:

```bynk,fragment
type Activity = { id: String, event: String, receivedAt: Int }

service feed {
	on call(repo: String) -> Effect[Result[List[Activity], SqlReadError]] by Caller given Orders {
		Orders.select[Activity]("FROM deliveries WHERE repo = ?1 LIMIT 50", [Text(repo)])
	}
}
// runs: SELECT "id", "event", "receivedAt" FROM deliveries WHERE repo = ?1 LIMIT 50
```

The tail may instead be one `Sql` (`sql"FROM …"`), whose holes are the parameters, with no second
argument. The column list binds nothing, so the holes are `?1`, `?2`, … in order:

```bynk,fragment
fn forRepo(repo: String, limit: Int) -> Sql {
	sql"FROM deliveries WHERE repo = \(repo) LIMIT \(limit)"
}
```

```bynk,fragment
Orders.select[Activity](forRepo(repo, 50))
// runs: SELECT "id", "event", "receivedAt" FROM deliveries WHERE repo = ?1 LIMIT ?2
```

The tail is a literal written in place, a constant, or a call of a function whose body is one
`sql` literal; any other `Sql` is `bynk.types.sql_not_literal`. It is checked against the
migrations as a `String` tail is (`bynk.d1.sql_invalid`, `bynk.d1.select_field_missing`). See
[SQL statements](#sql-literals) for the holes and for `Postgres`, `MySql` and `AnalyticsSql`.

A field selects the column of the same name; there is no renaming, so a computed
column stays with `all` and `Json.decodeSql`. The tail is a literal
(`bynk.types.sql_not_literal`) and `T` is a row, as for `Json.decodeSql`
(`bynk.types.sql_row_shape`); `T` is the row itself, so `select[List[Row]]` is
refused.

`select` gives `Result[List[T], SqlReadError]` and `firstAs`
`Result[Option[T], SqlReadError]`. `SqlReadError` is `Sql(SqlError)` for the
statement's own failure and `Decode(DecodeError)` for a row that did not decode,
such as a column whose stored value disagrees with its field.

Three things about the JSON a row becomes:

- A `BLOB` column arrives as standard base64, so a `Bytes` field decodes it.
- A flag column arrives as `0` or `1`, which `Json.decodeSql` reads at a `Bool`
  field.
- An integer past ±2^53 cannot be represented exactly in JSON, so a field that
  reads one fails the decode rather than rounding.

#### Schema migrations

A database's schema lives in the project's `migrations/` folder, one directory
per database, named by its database name, holding numbered SQL files:

```text
migrations/
  shop-cart-orders/
    0001_create_orders.sql
    0002_add_note.sql
```

A file is `NNNN_<name>.sql`: four digits, an underscore, then letters, digits,
`_` or `-`. They apply in number order, each once, in its own transaction.
The database records which have run in its own `d1_migrations` table, so a
file that has already been applied is never applied again, even if you edit it.
To change the schema, add a new file. Neither D1 nor Bynk has down migrations.

The build checks the folder. It skips hidden files and directories
(`.DS_Store`, an editor's swap file, a `.archive/`) and editor backups ending
in `~`, and copies only what it checked:

- A file that isn't `NNNN_<name>.sql`, isn't directly in a database's
  directory, or shares its number with another is
  `bynk.d1.migration_name`.
- A file that can't be read, or isn't UTF-8, is `bynk.d1.migration_unreadable`.
  So is a symbolic link: links aren't followed, and a skipped migration would
  be a schema change that never runs.
- A directory that matches no `D1` instance is the warning
  `bynk.d1.migrations_unused`. That usually means a capability was renamed,
  and a renamed capability is a new, empty database.

#### SQL checked against the migrations

`bynk check` (and the editor) apply a database's migrations, in order, to an
empty in-memory SQLite and `prepare` each literal statement of that database
against it. Nothing runs. At the literal it reports:

- `bynk.d1.sql_invalid`: a syntax error, or an unknown table or column. The error points
  at the token SQLite refused inside an inline literal (the whole argument for a `const`
  or when the place can't be told);
- `bynk.d1.sql_param_count`: the SQL uses a different number of parameters than
  the list passes. The count is SQLite's own (the highest `?N`, a bare `?` the
  next one), the rule D1 refuses a mismatch by. It is checked when the list is a
  list literal, or a name `let`-bound to one in scope;
- `bynk.d1.select_field_missing`: a `select[T]` / `firstAs[T]` row type has a
  field with no column of that name; and the same for `Json.decodeSql[T]` (or
  `[List[T]]`) of the rows of a literal `all` / `first`, for each required field of
  `T` (an `Option` field with no column is absent, which decodes to `None`, so it
  isn't reported, nor is an extra column). The decode is linked to the statement
  when its text is followed, by name, from `let rows <- Cap.all(…)` through
  `match rows { Ok(text) => … }` (`Ok(Some(text))` for `first`) or the matching
  `let Ok(text) <- … else`; a copy, a helper `fn`, a field or a rebinding of the name
  is not followed, and is not checked.

A migration that doesn't apply is the warning `bynk.d1.migration_invalid`, and
that database's statements are then not checked. A database with no migrations
directory has no schema, so `sql_invalid` and `select_field_missing` don't apply to it; its
parameter counts are still checked, since they depend only on the SQL text and the list
(`:name` and `@name` parameters count once each, as in the test tier). The statements of a `batch` are checked when each is
written inline in the list (`batch([SqlStatement { sql: "…", params: […] }, …])`); one built
elsewhere isn't tied to a database. Statements in a context-level `fn … given Orders` are checked like a handler's. Those of a
commons function that takes its database as a [capability parameter](/reference/capabilities/#capability-parameters)
(`given Store: D1`) are checked for each database a context binds to it, also through a function that
forwards its parameter. The error is at the statement and names the call that binds the database; for
a function of a package it is at the call. Statements in the `case` and `property`
bodies of a suite (`unit` and `integration` tier) are checked against the suite target's
databases. A `system` suite (`suite … as system { … }`) can't call a capability directly,
and a suite helper `fn` can't hold a D1 call (an effectful helper is
`bynk.suite.fn_effectful`), so neither has a statement to check. Not yet
checked: a list that is neither a literal nor a `let` bound to one; and a commons function that only a
suite binds a database to. A program that creates tables
at request time, or runs DDL (such as a `CREATE TABLE` without `IF NOT EXISTS` for a
table a migration already made) that SQLite refuses at prepare time, can turn the
check off:

```toml
[check]
d1_sql = false
```

Where they run:

- **Tests:** every case's database starts with its migrations applied, at
  every tier, so a case sees the schema production has. A migration that
  fails fails each case that uses the database, naming the file.
- **`bynk dev`:** they're applied to the local database before the Worker
  serves, and a new file is applied when you save it, without a restart. With
  `-- --remote` nothing is applied: only `bynk deploy` changes a real
  database.
- **`bynk deploy`:** pending ones are applied after the database is bound and
  before the new code is uploaded. If one fails, nothing is uploaded, and the
  previous code keeps serving. See
  [Deploy to Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#d1-databases).

For a moment during a deploy the old code serves against the new schema, so
keep each migration compatible with the code before it. Add a column with a
default, deploy, and only drop what the old code read in a later migration
(expand, then contract).

#### Testing and stability

In tests each instance is a real SQLite database in memory (Node's built-in
`node:sqlite`, so Node 22.13 or later), so statements run as they do on D1.
`stub Orders.all(_, _)` and `expect Orders.run called` work as for any
capability. `D1` is stable, so it needs no `[unstable] allow`. `bynk deploy`
creates each database and records its id.

### Edge caching: `EdgeCache`

`@cache` on its own only sets `Cache-Control`: Cloudflare doesn't store a
response a Worker generates because of that header. `EdgeCache` turns on
Cloudflare's edge cache (Workers Cache) for the context's Worker, and purges it.
A context declares at most one instance (a second is
`bynk.cloudflare.edge_cache_duplicate`), and a bare `given EdgeCache` is
refused (`bynk.capability.instance_only`):

```bynk,fragment
consumes bynk.cloudflare { EdgeCache }

capability Edge = EdgeCache
```

The instance has no binding. Declaring it emits `[cache] enabled = true` in the
Worker's `wrangler.toml`. A context without one emits exactly what it did before.

An opted-in Worker answers as follows:

| Response | `Cache-Control` sent |
|---|---|
| a `2xx` from a `GET` with `@cache` | the route's, as without `EdgeCache` |
| any other response to a `GET` or `HEAD` (no `@cache`, or not a `2xx`, a `404` included) | `no-store` |
| a `304` | copied from the `200` it stands for |
| any other method | unchanged (the cache stores only `GET` and `HEAD`) |

Cloudflare serves a cached response without running the Worker until its
`max-age` runs out. Only `scope: public` is shared there, and it is shared
even when the request carried `Authorization` (`public` allows that, RFC 9111
§3.5). The cache keys a response by its URL, so a `@cache(scope: public)`
route must answer every caller alike. One whose `by`
names an actor that authenticates is
`bynk.cloudflare.edge_cache_public_authenticated`, so use `scope: private`
there. A Worker that negotiates its `Locale` from `Accept-Language` sends
`Vary: accept-language` on its `@cache` routes, and the edge keeps one
response per language.

`purge(prefixes)` removes every cached response whose path starts with one of
`prefixes`, everywhere. It gives `true` once Cloudflare has accepted the purge
and `false` when it refused one; Cloudflare rate-limits purges at its Free-tier
limits on every plan, so the caller retries. Each prefix is a path starting
with `/`, with no query, fragment or control characters, and anything else
faults. An empty list purges nothing and gives `true`. A content-addressed path
has a fixed length, so purging it as a prefix removes exactly that response:

```bynk,fragment
on POST("/takedown/:hex") (hex: String) -> Effect[HttpResult[Bool]] by v: Visitor given Edge {
	let purged <- Edge.purge(["/dl/sha256/\(hex)"])
	Ok(purged)
}
```

A purge reaches the cache only from the Worker's own `fetch`, so `Edge` is
used from service handlers and the providers and functions they call. An agent
handler that reaches it, directly or through a provider's `given`, is
`bynk.cloudflare.edge_cache_in_agent`, because an agent runs in a Durable
Object. A queue consumer that reaches it is
`bynk.cloudflare.edge_cache_in_queue`, and an `on schedule` handler is
`bynk.cloudflare.edge_cache_in_schedule`: Cloudflare accepts a cron run's purge
but it clears nothing. An exported capability whose provider
reaches it is `bynk.cloudflare.edge_cache_exported`: a consuming context would
build that provider in its own Worker. Export a service that purges instead.

In tests, each instance's double accepts every purge.
`stub Edge.purge(_) returns false` refuses one, and
`expect Edge.purge called with prefixes == ["/dl/sha256/abc"]` checks what was
purged. Under `bynk dev` there is no edge cache: every request runs the
Worker, and `purge` gives `true` after logging
`bynk: EdgeCache.purge is a no-op under bynk dev`. `EdgeCache` is
experimental: list `"bynk.cloudflare.EdgeCache"` under `[unstable] allow`. See
[Cache responses at Cloudflare's edge](/book/guides/effects-and-capabilities/cache-at-the-edge/).

> **Note** — *producing* queue messages (`send`/`sendBatch`) is the `Queue`
> capability ([Sending to a queue](#sending-to-a-queue-queue)). *Consuming* a queue is a separate entry-point feature:
> see [Process a queued message](/book/guides/entry-points/queue/) and the
> [Queue reference](/reference/queue/).

## Cryptography — `bynk.crypto`

`consumes bynk.crypto { Crypto }` brings in digests, HMAC, constant-time
comparison, key derivation, password hashing, and signing and verification with
imported keys. The unit is
**experimental**: list `bynk.crypto` under [`[unstable] allow`](/reference/tooling/manifest/#unstable)
to use it. It runs on all three platforms, over `crypto.subtle` and nothing else.
No third-party crypto runs and nothing is polyfilled.

| Operation | Result |
|---|---|
| `digest(algorithm: Digest, data: Bytes)` | `Effect[Bytes]` — SHA-256, SHA-384 or SHA-512. |
| `hmac(algorithm: Digest, key: Bytes, data: Bytes)` | `Effect[Bytes]`. The key must not be empty. |
| `verifyHmac(algorithm: Digest, key: Bytes, data: Bytes, mac: Bytes)` | `Effect[Bool]`, compared in constant time. |
| `equal(a: Bytes, b: Bytes)` | `Effect[Bool]`, compared in constant time for equal lengths. |
| `importSigningKey(algorithm: Signature, pkcs8: Bytes)` | `Effect[Result[SigningKey, CryptoError]]`. |
| `importSigningKeyFromSecret(algorithm: Signature, secret: Secret)` | `Effect[Result[SigningKey, CryptoError]]`. The key is the base64 PKCS#8 a [`Secret`](#the-secret-type) holds, so the text is never a `String` in the program. A secret that is not base64, or not a key for the algorithm, is `InvalidKey`, and the failure names none of its text. |
| `importVerifyKey(algorithm: Signature, key: Bytes)` | `Effect[Result[VerifyKey, CryptoError]]` — SPKI, or the 32 raw bytes of an Ed25519 key. |
| `importVerifyJwk(jwk: String)` | `Effect[Result[VerifyKey, CryptoError]]` — the algorithm comes from the key's `kty` and `crv`. |
| `importCipherKey(key: Bytes)` | `Effect[Result[CipherKey, CryptoError]]` — exactly 32 bytes, for AES-256-GCM; any other length is `InvalidKey`. |
| `importCipherKeyFromSecret(secret: Secret)` | `Effect[Result[CipherKey, CryptoError]]`. The key is the base64 of 32 bytes a [`Secret`](#the-secret-type) holds, so the text is never a `String` in the program. |
| `seal(key: CipherKey, plaintext: Bytes, scope: Bytes)` | `Effect[Bytes]` — AES-256-GCM with a fresh random nonce each call. The format and failure rule are described below. |
| `open(key: CipherKey, sealed: Bytes, scope: Bytes)` | `Effect[Result[Bytes, CryptoError]]`; `Err(OpenFailed)` for any failure. |
| `sign(key: SigningKey, data: Bytes)` | `Effect[Bytes]`. |
| `verify(key: VerifyKey, data: Bytes, signature: Bytes)` | `Effect[Bool]`; a malformed signature is `false`. |
| `deriveKey(secret: Bytes, salt: Bytes, info: Bytes, length: Int)` | `Effect[Bytes]` — HKDF-SHA-256 ([RFC 5869](https://www.rfc-editor.org/rfc/rfc5869)). `length` is from 1 to 8160 bytes and `secret` must not be empty; either outside that is a fault. |
| `hashPassword(password: String)` | `Effect[String]` — PBKDF2-HMAC-SHA-256 with a fresh random 16-byte salt, as the self-describing `pbkdf2-sha256$<iterations>$<salt>$<hash>` (the salt and hash in unpadded base64). The count is 600,000, except on Cloudflare Workers, where it is 100,000 — below that guidance; see [Passwords](#cryptography--bynkcrypto). |
| `verifyPassword(password: String, stored: String)` | `Effect[Bool]`, read from the parameters in `stored` and compared in constant time. A `stored` that is not in that format is `false`, and so is one whose count the platform cannot run (a Workers cap of 100,000), with a logged warning. |
| `needsRehash(stored: String)` | `Effect[Bool]` — `true` for a `stored` made at a lower iteration count than this platform uses, with a shorter salt or hash, or not in the format at all. |

`Digest` is `Sha256 | Sha384 | Sha512`. `Signature` is `Ed25519 |
EcdsaP256Sha256 | RsaPkcs1Sha256`: ECDSA over P-256 with SHA-256, signing the raw
`r || s` form, and RSASSA-PKCS1-v1_5 with SHA-256. The set is what all three
platforms support. `CryptoError` is `InvalidKey(reason)`,
`UnsupportedAlgorithm(name)` or `OpenFailed`, and carries no key material. All three are
[extensible](#extensible-enums), so a `match` over them needs a wildcard.

**Effects, not pure functions.** `crypto.subtle` is asynchronous on every
platform, so every operation is an `Effect` and there is no hashing in pure
functions, refinements or invariants. Encodings (`toHex`, `toBase64`,
`toBase64Url` and their decoders) stay pure on `Bytes`.

**Keys are handles.** `SigningKey`, `VerifyKey` and `CipherKey` are opaque: the platform holds
the key non-extractable, so its bytes can't be read back. Like a `Stream`, a key
lives for the call that imported it. It can't be stored, serialised, logged or
sent, so using one in a `store`, a record or event field, a handler parameter or
result, or a wire type is `bynk.types.key_at_boundary`. Keep the key's bytes in
[`Secrets`](#the-portable-surface--bynk) and import them where you sign or verify
(`importSigningKeyFromSecret` and `importCipherKeyFromSecret` take the secret itself).

**Encryption.** `seal` and `open` are AES-256-GCM, shaped so the usual mistakes
cannot be written. There is no way to give a nonce: every `seal` draws a fresh
random 96-bit one. `scope` is GCM's associated data and is required, so a value
is bound to where it belongs (the record id, the field name) and cannot be moved
to another row and still open; an empty `Bytes` is allowed but must be written.
What `seal` returns is `version (1 byte) ‖ nonce (12) ‖ ciphertext ‖ tag (16)`,
with version `1`, so a later algorithm can be added and every value already
stored still opens; `open` refuses a version it does not know. `open` has one
failure, `Err(OpenFailed)`, for a wrong key, a wrong `scope`, a changed or
truncated value and an unknown version alike, so which one it was is not
revealed.

```bynk,fragment
let imported <- Crypto.importCipherKey(rawKey)
match imported {
	Ok(key) => {
		let sealed <- Crypto.seal(key, Bytes.fromUtf8(email), Bytes.fromUtf8(customerId))
		Crypto.open(key, sealed, Bytes.fromUtf8(customerId))
	},
	Err(e) => Effect.pure(Err(e)),
}
```

A random 96-bit nonce is safe for about 2^32 messages under one key. Rotate keys
well before that, and give each purpose its own key with `deriveKey`. Key
management is still yours: keep the key in [`Secrets`](#the-secret-type) and
import it where it is used.

**Key derivation.** One secret should not be reused for HMAC, for encryption and
for each tenant's key. `deriveKey` takes the secret, a `salt` (which may be
empty), an `info` that names what the key is for, and how many bytes to return,
and gives a key that is unrelated to the keys of every other `info`:

```bynk,fragment
let macKey <- Crypto.deriveKey(master, appSalt, Bytes.fromUtf8("webhook-mac/v1"), 32)
```

**Passwords.** `hashPassword` and `verifyPassword` are the only password hashing
here, and they take no parameters, because the ones people choose are the ones
that go wrong: a missing salt, a low or fixed count, a comparison that stops at
the first difference. The salt is random and internal. The password is
normalised to Unicode NFC before hashing, so the same typed password always
matches. The iteration count is Bynk's to set, differs by platform, and is
written into every stored hash, so a later release can raise it and the hashes
already stored still verify; `needsRehash` tells a login flow to hash again after
a successful `verifyPassword`.

| Platform | Count `hashPassword` uses |
|---|---|
| Node, browser | 600,000, [OWASP's guidance for PBKDF2-HMAC-SHA-256](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html) |
| Cloudflare Workers | 100,000 |

**The Workers count is below that guidance.** 100,000 is about six times fewer
rounds than OWASP's 600,000, and it does not meet it. It is the most deployed
Workers will run: Web Crypto there refuses more with `NotSupportedError: Pbkdf2
failed: iteration counts above 100000 are not supported (requested N).`
(confirmed on a deployed Worker; a local `wrangler dev` accepts more, so
the limit does not show up in a local run).
Nothing in Bynk can raise it. If the Workers count is too low for what you
protect, hash somewhere that can run the stronger count, or use an identity
provider.

The cross-platform consequence follows from the count being in the hash. A hash
made off Workers at more than 100,000 cannot be checked on Workers:
`verifyPassword` there returns `false`, and logs one warning naming the stored
count and the platform's cap, so an operator can see why a login fails and does
not mistake it for a wrong password. A hash made on Workers verifies everywhere.
`needsRehash` compares with the count of the platform it runs on, so on Workers
it reports `false` for any count of 100,000 or more, and a stronger hash is
adopted only where it can be made; it is asked after a successful
`verifyPassword`, which a count Workers cannot run never is.

**Workers needs the Paid plan for this.** `hashPassword` and `verifyPassword`
spend significant CPU, and it counts against a request's CPU limit. Measured on
deployed Workers, PBKDF2-HMAC-SHA-256 at 100,000
iterations costs about 30 ms of CPU per call (23 to 42 ms over five requests,
median 33 ms), and 10,000 iterations costs 2 to 5 ms. The Workers Free plan's
limit is 10 ms per request, so at the Workers count these operations need the
**Paid** plan. Bynk does not offer a lower count: a cheaper password hash is
not a password hash, and a Free-plan mode is not part of this unit. Where the
Paid plan is not an option, an identity provider, or `Oidc`, is the better
answer. Argon2 and scrypt are not available, since Web Crypto offers neither;
the format names its algorithm, so one can be added without breaking a stored
hash.

**Timing.** `verifyHmac`, `verify` and `equal` don't return early on the first
differing byte, so they are the way to compare a secret, a MAC, a signature or a
token's digest. `equal` uses the platform primitive where there is one
(`crypto.subtle.timingSafeEqual` on Workers, `crypto.timingSafeEqual` on Node),
and in a browser it HMACs both values under a fresh random key and compares the
results with `subtle.verify`. `Bytes.compare` and `==` are not constant-time and
must never compare secrets. `digest`, `hmac` and `sign` run in time that doesn't
depend on the data in a way a program can exploit.

**The browser.** Web Crypto exists only in a secure context (HTTPS or
`localhost`). Elsewhere an operation fails loudly, naming the requirement; it is
never replaced by something weaker. An algorithm a platform lacks, such as
Ed25519 in an older browser, is an `Err(UnsupportedAlgorithm("Ed25519"))`, by
name.

**In tests,** a unit-tier case runs the real cryptography, because digests, MACs
and signatures are deterministic for given inputs; `stub Crypto.digest(_, _)
returns …` and `expect Crypto.digest called once` work as usual. `Random.bytes`
is deterministic under test, like `Random.int`.

Not in this unit: encryption and decryption, key generation and export, JWT and
JOSE helpers, and X.509. The runtime's Bearer and OIDC
verifiers are unchanged. See [Sign and verify data](/book/guides/effects-and-capabilities/sign-and-verify-data/) and
[Store a password](/book/guides/effects-and-capabilities/store-a-password/).

## Consuming a first-party capability

Consume the unit, then grant the capability with `given` in each handler that
calls it — exactly as you would a capability you declared yourself:

```bynk
context greeter

consumes bynk { Clock, Logger }

service api from http {
	on GET("/now") () -> Effect[HttpResult[Int]] by Visitor given Clock, Logger {
		let t <- Clock.now()
		let _ <- Logger.info("checked the clock")
		Ok(t.toEpochMillis())
	}
}
```

The Cloudflare surface is consumed the same way — `consumes bynk.cloudflare { Kv }`
and `given Kv` — with the portability trade-off noted above. To configure a
first-party capability (an API key for `Fetch`, say), read it from `Secrets`
rather than passing it as an argument; [Wrap a library as an adapter](/book/guides/effects-and-capabilities/wrap-a-library/)
shows the pattern.

## Stability

Every first-party item, whether a unit, an item it exports or a capability
operation, is **stable** or **experimental**.

- A **stable** item is under the compatibility promise. The kernel and the
  `bynk.*` commons change only at a major release. A capability (in `bynk` or
  `bynk.cloudflare`) only grows within a major version: it may gain items and
  operations, but an existing one is removed or reshaped only at a major
  release, after a [deprecation](/reference/deprecation/) warning. The one exception: a `bynk.cloudflare`
  item may change in a minor release when Cloudflare withdraws or changes the
  feature under it, and that release's notes say so.
- An **experimental** item carries no promise. To use one, list it under
  [`[unstable] allow`](/reference/tooling/manifest/#unstable) in `bynk.toml`.

[Stability and compatibility](/reference/stability/) has the whole promise, the language
included.

The experimental items today, each as `[unstable] allow` names it:

<!-- experimental-items -->

| Area | Items |
|---|---|
| Requests and routes | `bynk.http.ANY`, `bynk.http.rest`, `bynk.RequestHeaders.entries` |
| Forwarding to an upstream | `bynk.Upstream`, `bynk.InboundRequest`, `bynk.Forwarded`, `bynk.PassThrough`, `bynk.UpstreamError`, `bynk.UpstreamRequest` |
| Outbound HTTP | `bynk.Fetch.sendWith`, `bynk.Fetch.receiveBytes`, `bynk.Fetch.sendBytes`, `bynk.Fetch.receiveStream`, `bynk.Fetch.sendStream` |
| Logs and traces | `bynk.Logger.log`, `bynk.tail` |
| Inbound email | `bynk.email` |
| API keys | `bynk.actor.ApiKey` |
| Webhooks | `bynk.actor.envelope` |
| Text | `bynk.String.normalise` |
| Language forms | `bynk.agent.timers`, `bynk.given.agents`, `bynk.given.parameters`, `bynk.sql.typed` |
| HTML | `bynk.html.typed`, `bynk.html.rewriter` |
| Cryptography | `bynk.crypto` |
| `Kv` operations | `bynk.cloudflare.Kv.getWith`, `bynk.cloudflare.Kv.putWith`, `bynk.cloudflare.Kv.getBytes`, `bynk.cloudflare.Kv.putBytes`, `bynk.cloudflare.Kv.listPage`, `bynk.cloudflare.Kv.getValue`, `bynk.cloudflare.Kv.putValue` |
| Cloudflare storage and databases | `bynk.cloudflare.R2`, `bynk.cloudflare.Postgres`, `bynk.cloudflare.MySql`, `bynk.cloudflare.Vectorize` |
| Cloudflare AI and media | `bynk.cloudflare.Ai`, `bynk.cloudflare.AiSearch`, `bynk.cloudflare.Images` |
| Cloudflare messaging and analytics | `bynk.cloudflare.Queue`, `bynk.cloudflare.Email`, `bynk.cloudflare.Analytics`, `bynk.cloudflare.AnalyticsSql` |
| Cloudflare networking | `bynk.cloudflare.Service`, `bynk.cloudflare.Tcp`, `bynk.cloudflare.MtlsCertificate`, `bynk.cloudflare.Container`, `bynk.cloudflare.EdgeCache`, `bynk.cloudflare.RateLimit`, `bynk.cloudflare.RequestCf` |
| Cloudflare Worker settings | `bynk.cloudflare.Version`, `bynk.cloudflare.StoredSecret` |
| The toolchain's own test support | `bynk.testing` |

<!-- /experimental-items -->

An entry covers everything under it, and the types that only experimental items use:
`"bynk.cloudflare.R2"` admits `R2Object` too. Naming such a type without its item's entry is
refused. When several experimental items use a type, as `Kv.putWith`, `Kv.putBytes` and
`Kv.putValue` use `KvPut`, the entry of any one of them is enough. A type that a stable item also
uses is stable. New platform capabilities usually arrive experimental.

### Outbound TCP: `Tcp`

`Tcp` opens a TCP connection to a destination that is **fixed where it is declared**,
never computed from a request, so nothing a request carries can steer it (there is no
server-side request forgery to guard against). It is for what has no better home:
Redis, Memcached, MQTT, IRC, a custom binary protocol, SMTP submission on 587 or 465.
HTTP is `Fetch` and `Upstream`; Postgres and MySQL are Hyperdrive; receiving or sending
mail is Email Workers, never port 25.

```bynk,fragment
consumes bynk.cloudflare { Tcp, TcpError, TlsConn }

const CACHE_HOST: String = env(CACHE_HOST)

capability Cache = Tcp @host(CACHE_HOST) @port(6379) @tls(on) @timeout(2.seconds)

service api from http {
	on GET("/ping") () -> Effect[HttpResult[String]] by Visitor given Cache {
		let reply <- Cache.withConnection((c: TlsConn) => {
			let sent <- c.send(Bytes.fromUtf8("PING\r\n"))
			c.readLine()
		})
		match reply {
			Ok(Ok(line)) => Ok(line)
			_ => Ok("unavailable")
		}
	}
}
```

| Option | |
|---|---|
| `@host(text)` | Required. A host name or address, written out or a `String` constant (`env(NAME)` gives it per environment). A written literal address the platform refuses (loopback, private, link-local, carrier-grade NAT, Cloudflare's own) is `bynk.tcp.disallowed_address`; a constant is not checked, so a development environment can name a service on loopback. |
| `@port(n)` | Required. 1 to 65535. Port 25 is `bynk.tcp.port_25`. |
| `@tls(on \| starttls \| off)` | `on`, TLS from the first byte, is the default. `starttls` upgrades in place with `startTls()`. `off` is plaintext and needs `@cleartext("reason")` (`bynk.tcp.cleartext_reason` without one), and still warns, `bynk.tcp.cleartext`. |
| `@timeout(n.seconds)` | Bounds the connect and **every read**. 10 seconds when absent, at most 120 (a larger one is `bynk.capability.invalid_option`, with a fix to 120). |

An instance has no binding and no `wrangler.toml` key, and a bare `given Tcp` is
refused (`bynk.capability.instance_only`). `Tcp` is experimental: it needs
`[unstable] allow = ["bynk.cloudflare.Tcp"]`.

**`withConnection(f)`** is the only way to open a connection: it connects, runs `f`
with the connection, and closes it when `f` finishes or faults. `f` is a closure, which no
other capability operation takes: the standard library names this one operation in
a short table of **scoped operations** (`bynk_std::SCOPED_CLOSURE_OPS`), because it runs
the closure inside the call. A capability a program declares still refuses a function in
its signature (`bynk.types.function_at_boundary`), and a new scoped operation needs a ruling.
`T` is inferred from the closure, whose parameter is annotated: a `TlsConn` under `@tls(on)`,
a `TcpConn` under `@tls(off)` or `@tls(starttls)` (another is an argument mismatch).

**A connection cannot leave its closure.** It is closed when the closure finishes, so
`T` may not hold one at any depth (an `Option`, a `Result`, a `List`, a record or a sum
payload), nor a function, an `Effect` that has not run, a `Stream`, or a type parameter (a
generic wrapper such as `fn open[T](f: TlsConn -> Effect[T])` cannot know what its caller makes `T`), each of which could
reach it unseen (`bynk.tcp.connection_escapes`). A record literal of `TlsConn` or `TcpConn`
is `bynk.tcp.connection_constructed`, and an agent that reaches a `Tcp` instance, directly
or through a provider's `given`, is `bynk.tcp.in_agent`: an open socket pins the Durable
Object in memory and bills its duration. Read what you need inside the closure and return that.

`.detach()`, `.within(d)` and `.race(e)` hand an effect to the execution context to finish
after the closure has returned, so they are refused wherever a connection is in scope, held directly or inside a record, an `Option` or a `List`
(`bynk.tcp.connection_escapes`). **Per-read timeouts come from `@timeout`**, not from
`.within` on a read. **While a connection is in scope, an effect, a function or a stream is not passed to a function**
(`bynk.tcp.scoped_effect_passed`). The type system does not track what an effect captured, so
`bg(mkEffect(c))` (where `mkEffect` closed over `c` and `bg` detaches or races its argument) could run
the read after the connection is closed. The call is refused, whatever the callee does with the value.
A kernel method given a lambda literal (`List.map((n) => …)`, which runs it now and whose body is checked where it is written), the connection itself (`ping(c)`),
a constructor, and a value that was bound before the connection existed (a handler's stream or an
enclosing function's parameter, which cannot have captured it) are not affected. Two more calls are refused: a user function given to a kernel method by name (`xs.map(bg)`
where `bg` takes an effect), because the method would run it with values the checker does not follow,
and a connection given for a type parameter of a generic function, or of the type a method belongs to
(`later(c, send)`, `Box { v: c }.later(send)`), because the
function can hand it to something that runs later. Inline what the helper does, or call it outside the
closure `withConnection` runs. **A function that only applies its argument is accepted**
(`retry(3, () => c.readLine())`): the checker reads the callee's body, and an argument that is
only run now (`let r <- f()`), returned, or passed on to another function whose own parameter cannot be
kept either, cannot be kept past the call. That follows a chain of helpers, and a recursive or mutually
recursive pair of them (a cycle of only safe uses keeps nothing, and one function in it that keeps the
argument makes the whole cycle "may keep it"). Anything else is "may keep it" and refused: a method call
on it (`f().detach()`), a lambda or record that mentions it, a `let` of it, or a call that cannot be
followed. **A call is followed only to a function declared in the same file as the body that names it**,
since that is the only case where the name provably means the same function there as in your code: a
helper another module imports, a private one, or one in a sibling file is not followed, and the call is
refused. The rule covers every scoped operation
(`bynk_std::SCOPED_CLOSURE_OPS`), not `Tcp` alone. As a last line, the runtime closes the connection
when the closure finishes, so a route missed would still find it closed (`Err(Closed)`) and touch no
socket.

| Method | |
|---|---|
| `send(data: Bytes)` | `Effect[Result[(), TcpError]]` |
| `sendSecret(secret: Secret)` | A `TlsConn` only: a `Secret` is never written in the clear. |
| `readLine()` | `Effect[Result[String, TcpError]]`, up to a default line limit. |
| `readExactly(n)` · `readUntil(delimiter)` · `readAll(max)` | `Effect[Result[Bytes, TcpError]]`. The reads are framed over a buffer, so a message split across chunks reads whole and one read never swallows the start of the next. |
| `stream()` · `sendStream(body)` | The raw `Stream[Bytes]`, for bulk data. |
| `peer()` | `Option[String]`, the remote address when the platform reports one. |
| `startTls()` | A `TcpConn` only, from a `@tls(starttls)` instance: `Effect[Result[TlsConn, TcpError]]`. The `TcpConn` is dead afterwards. Call it directly in the closure `withConnection` runs, where the checker can see it against the instance's `@tls` mode (`bynk.tcp.starttls_unsupported` otherwise); a helper can take the `TlsConn` it returns. An instance declared `starttls` whose closure never calls it is `bynk.tcp.starttls_unused`; calling it on any other instance is `bynk.tcp.starttls_unsupported`. |

**Limits.** `readLine` and `readUntil` refuse a line past 64 KiB (`LimitExceeded`), however the
chunks fell, `readAll` refuses past its `max`, and `readExactly(n)` refuses an `n` above 16 MiB
without reading, so a length a peer announced cannot size a buffer. The operations on one
connection run one at a time, in the order they were called.

Check the server's reply to its STARTTLS offer before calling `startTls()`, so that a
server that does not offer it fails the call and does not fall back to plaintext. A server
that does not speak TLS gives Cloudflare nothing to report: the connection stalls, which
is why every read has a timeout.

**`TcpError`** says only what the runtime can tell. Cloudflare reports a connect that fails
with one message whatever the cause (a closed port, a refused address, a certificate that does
not verify), so a failed connect, and a failed TLS handshake under `@tls(on)`, are
`Other(message)`; never `match` on the text. `Disallowed` is a destination the platform
refuses by throwing at once, `Timeout` the instance's `@timeout`, `Closed` the peer ending
the stream early, `Reset` a read failing on an open connection, `TlsFailed` a handshake that
failed or stalled after `startTls()`, and `LimitExceeded` a read past its limit. The type is
extensible, so a `match` needs a wildcard.

Each `connect()` counts as a subrequest. Outbound TCP leaves from addresses that are not
Cloudflare's published ranges and do not use Dedicated CDN Egress IPs, so a service that
allow-lists source addresses cannot be given a stable one this way.

### Extensible enums

`FetchError` and `Method`, and `bynk.crypto`'s `Digest`, `Signature` and
`CryptoError`, are **extensible**: they may gain variants in a minor release.
So is the built-in [`HttpResult`](/reference/http/#httpresult-variants), whose
status vocabulary grows in 1.x minor releases. Listing every variant they have today is not enough, so a `match` that
covers one, at any depth, needs a wildcard:

```bynk,fail=bynk.types.extensible_match_needs_wildcard
context app.probe

consumes bynk { Fetch, Request }

service probe {
	on call(url: String) -> Effect[String] by Caller given Fetch {
		let res <- Fetch.send(Request { method: Get, url: url })
		match res {
			Ok(r) => Effect.pure("ok"),
			Err(Network) => Effect.pure("network"),
			Err(Timeout) => Effect.pure("timeout"),
			Err(InvalidHeader) => Effect.pure("header"),
		}
	}
}
```

Add the wildcard, `Err(_)` here, and the `match` keeps compiling when a new
variant arrives:

```bynk
context app.probe

consumes bynk { Fetch, Request, Method, FetchError }

service probe {
	on call(url: String) -> Effect[String] by Caller given Fetch {
		let res <- Fetch.send(Request { method: Get, url: url })
		match res {
			Ok(r) => Effect.pure("ok"),
			Err(Timeout) => Effect.pure("retry later"),
			Err(_) => Effect.pure("failed"),
		}
	}
}
```

An enum of your own with the same name is not extensible; the rule follows the
first-party enum, not the name.
(`HttpResult` is a reserved name, so no type of your own can take it.)

## Related first-party modules

Beyond capabilities, the `bynk` namespace also ships pure **commons** you bring
in with `uses` (not `consumes`) — `bynk.url` (URLs and query strings, below), `bynk.html` (HTML escaping, below) and `bynk.range`
(`If-Range`, below).
These are ordinary functions with no effects; see the
[type system reference](/reference/types/).

Each first-party unit has a page under the [Standard library](/reference/stdlib/), with its declarations, their doc comments and its Bynk source.

The `bynk.list`, `bynk.map`, `bynk.set` and `bynk.string` commons are removed (see below). The
`Ord`-bounded `List` methods `sort()`, `min()` and `max()` sit beside `xs.sortBy(key)` and `xs.min(key)`:

| Function | Returns | Notes |
|---|---|---|
| `xs.sort()` | `List[T]` | ascending and stable, in the type's own [order](/reference/types/#ordering-your-own-types) |
| `xs.min()` | `Option[T]` | the smallest element; `None` for an empty list |
| `xs.max()` | `Option[T]` | the largest element; `None` for an empty list |

```bynk,fragment
commons demo.sorting

type Priority = enum { Low, Medium, High } derives Ord

type Task = {
	priority: Priority,
	title: String,
} derives Ord

fn ranked(ts: List[Task]) -> List[Task] {
	ts.sort()
}

fn hottest(ts: List[Task]) -> Option[Task] {
	ts.max()
}
```

On `Float` they use the total order (`NaN` last).

### URLs and query strings: `bynk.url`

`uses bynk.url` brings in a `Url` record and functions over it, written in Bynk
over two `String` kernel methods, `percentEncode()` and `percentDecode()`.

```bynk
type QueryParam = { name: String, value: String }
type Url = {
  scheme: String,            // lower case
  host: String,              // lower case
  port: Option[Int],
  path: String,              // as written: percent-encoded, "" or starting with /
  query: List[QueryParam],   // decoded, in order, repeats kept
  fragment: Option[String],  // decoded
}
```

- `parse(s) -> Option[Url]` reads an absolute URL,
  `scheme://host[:port][path][?query][#fragment]`, after RFC 3986, not the
  WHATWG URL standard: nothing is repaired. A user-info part (`user:pw@`), an
  IPv6 literal, a missing `//`, a port over 65535, a malformed escape, or a
  path character RFC 3986 doesn't allow unencoded (a space, a non-ASCII
  character) is `None`. In the query, `+` reads as a space.
- `format(u) -> String` writes it back, percent-encoding the query and the
  fragment and writing the path as given. `parse(format(u))` is `Some(u)` for
  every `u` that `parse` returned.
- `formatQuery(params)` and `parseQuery(s)` work on a query string alone.
  `parseQuery` drops a leading `?` and skips a pair it can't decode;
  `decodeQuery(s)` is the strict form, `None` if any pair is malformed.
- `param(u, name)`, `params(u, name)`, `withParam(u, name, value)`,
  `withoutParam(u, name)` and `segments(u)` (the decoded path segments) cover
  the usual edits. A `Url` is a record, so `Url { ...u, path: "/v2" }` works
  too.
- `isScheme`, `isHost`, `isPath`, `parsePort` and `decodePair` are the pieces `parse` is
  built from. They were public before a commons could declare `private`
  helpers, and they stay public so code that calls them keeps compiling.

A `Fetch` caller usually needs only `formatQuery`:

```bynk,fragment
let q = formatQuery([QueryParam { name: "q", value: term }])
let res <- Fetch.send(Request { method: Get, url: "https://api.test/search?".concat(q) })
```

`Url` is a record in a commons, not a built-in type, so a project's own `Url`
type is untouched unless it also writes `uses bynk.url`.

### HTML escaping: `bynk.html`

`uses bynk.html` brings in two pure functions, written in Bynk over `String.replace`,
available on every target with no capability. Escaping a value you substitute into markup is
yours to do, since an embed hands you text and nothing more, and a missing or incomplete escape
around request data is a cross-site scripting hole.

- `escapeText(s)` is for **element text**: `&`, `<` and `>` become `&amp;`, `&lt;` and `&gt;`.
  The `&` is replaced first, so an escape it writes is not escaped again.
- `escapeAttr(s)` is for a **quoted attribute value**: everything `escapeText` escapes, and
  `"`, `'` and a backtick as `&quot;`, `&#39;` and `&#96;`, so it is safe in either quote style
  (and against old browsers that took a backtick as a quote).

```bynk,fragment
shell.replace("{{title}}", escapeText(title))
     .replace("{{alt}}", escapeAttr(alt))
```

Neither is safe in an unquoted attribute, in a URL attribute such as `href` or `src` (where
`javascript:` passes), or inside `<script>` or `<style>`; escaping cannot make an untrusted
value a safe URL or script. A [`template`](/reference/embeds/#templates) calls them for you, in
each placeholder's context, and refuses a placeholder where neither is enough.

#### `Html` and templates (experimental)

Behind `bynk.html.typed` in `[unstable] allow`, `bynk.html` also declares `Html`:
markup a page includes as is. It is an opaque type, not a `String`, so text reaches markup only
through the escape its context needs.

| Operation | Type | |
| --- | --- | --- |
| `shell.fill(fields)` | `Html` | a [`template`](/reference/embeds/#templates) with fields, given the whole record |
| `footer` | `Html` | a template with no fields |
| `html"…"`, `html"""…"""` | `Html` | a checked [fragment](#html-fragments), each `\(hole)` escaped for where it sits |
| `Html.text(s)` | `Html` | `s` as element text, escaped |
| `Html.join(xs)` | `Html` | `xs: List[Html]`, one after the other |
| `Html.empty()` | `Html` | no markup |
| `Html.unsafe(markup, reason)` | `Html` | `markup` as is: [the one escape hatch](#htmlunsafe-the-escape-hatch) |
| `h.toString()` | `String` | the markup, for a test or another kind of body |

`Html.empty()` is a function, as `Href.root()` is: a commons cannot yet declare a constant of an
opaque type that it builds itself.

`Html` has no constructor but those: `Html.of` is `bynk.html.no_constructor`, because no string becomes markup
unchecked. `Html` is not data: a type that holds one has no codec, and is refused as a request parameter
and in an agent's `store` (`bynk.html.at_boundary`). Naming `Html`, or declaring a `template`,
without the gate is `bynk.stability.experimental`. `escapeText` and `escapeAttr` keep their
names and behaviour, and need no gate.

`bynk.html` also declares `Href`, under the same gate: a URL a page may link to or load, the
whole value of a template's `href`, `src` or other URL attribute. It is checked once, where it is
made, so `javascript:` and every scheme but `http`, `https`, `mailto` and `tel` never reach a page.

| Operation | Type | |
| --- | --- | --- |
| `Href.of(s)` | `Option[Href]` | `None` for any ASCII control character, space or backslash, another scheme, or a leading `//` |
| `Href.asset(a)` | `Href` | the URL of an asset the service serves |
| `Href.fromUrl(u)` | `Option[Href]` | a `bynk.url` `Url`, formatted and checked as `Href.of` checks it |
| `Href.root()` | `Href` | `/` |
| `h.toString()` | `String` | the URL, for a test, a log line or another kind of body |

`Href.of` checks the string the browser will see, and neither decodes nor re-encodes it, so
`javascript%3Aalert(1)` is a path on the page's own origin, as the browser reads it. Like `Html`,
`Href` is not data (`bynk.html.at_boundary`): store the `String`, and call `Href.of` when it is
read back.

#### Html fragments

An `html"…"` literal is markup written in code, checked as a template is. It is tokenised when
the program compiles, as a browser would read it, and each `\(hole)` is an expression the
compiler escapes for the place it sits: element text, the text of `<title>` and `<textarea>`, a
quoted attribute value, a whole URL (an `Href`), a URL after a safe prefix such as `/orders/`
(percent-encoded), the `src` of a script or stylesheet (an asset), or the whole body of a JSON data
block (a value with a JSON codec, written as JSON). A hole in any other place
is refused with the template's codes (`bynk.template.placeholder_in_script`,
`bynk.template.unquoted_attribute` and the rest of
[the list](/reference/spec/static-semantics/#templates)), and so is a secret in any of them
(`bynk.template.secret_placeholder`). `html"""…"""` is the multi-line form, with the indentation
of its closing delimiter removed as for any multi-line string. It is a prefix, not a language
tag: `"""html` is still a plain `String` that an editor highlights as HTML, and it draws the hint
`bynk.lex.prefix_form_tag`, which points to `html"""…"""`. The markup is the
text of the literal after its escapes are read, so `\"` is a quote and `\\(` is a backslash and a
parenthesis.

```bynk,fragment
fn row(item: Item) -> Html {
    html"<li><a href=\"\(item.link)\">\(item.name)</a></li>"
}

fn list(items: List[Item]) -> Html {
    if items.isEmpty() {
        html"<p>Nothing yet.</p>"
    } else {
        Html.join([html"<ul>", Html.join(items.map(row)), html"</ul>"])
    }
}
```

A fragment starts in element text and must end there: not inside a tag, an attribute value, a
comment, or the text of `<script>`, `<style>` or `<title>`, and not after `<` (which the text
after it could turn into a tag) or `<plaintext>` (which never ends). Otherwise an `Html` value
could change how the page around it is read (`bynk.template.fragment_unclosed_state`). A fragment
need not be balanced, so `html"<ul>"` is a fragment, but every `<svg>` or `<math>` it opens must
close in it (`bynk.template.foreign_unbalanced`), and so must every `<noscript>`, since composition
cannot see inside them. Wherever you put the value, the markup around it is read as you wrote it.

#### `Html.unsafe`: the escape hatch

`Html.unsafe(markup, reason)` makes `Html` from a `String` with no escape, for markup that is only
known when the program runs: rendered Markdown, a field from a CMS. It is the one such door: there is no
`Html` constructor, no implicit conversion, and `toString()` only goes the other way. The compiler stops
checking at the call, and the markup is outside the guarantee: it is yours to have made safe.

- **`reason` is a string literal**, and not empty, so that it is written at the call, in review
  (`bynk.html.unsafe_reason_not_literal`). It is not a `const`, a name or an interpolated string.
- **A literal `markup` is a hint**: write `html"…"`, which is checked (`bynk.html.unsafe_literal`;
  the fix is machine-applicable when the literal is a valid fragment, and `bynk check --fix` applies it).
- **It is allowed in a dependency**, and every use is listed: `bynk check --unsafe-html` prints each
  call the build compiles, grouped by package with the project's own first, with its file, line and
  reason. A dependency that uses it compiles only in a project that allows `bynk.html.typed`.
  When a service has [`csp: computed`](/reference/http/#a-computed-policy), the listing has a second
  section: what that service's pages hold that the computed policy blocks, `Html.unsafe` markup
  included, since the compiler does not read it.

```text
2 `Html.unsafe` calls in this build

this project
  ./src/page.bynk:9:2: "a note the editor wrote, sanitised upstream"

acme/markdown
  ./deps/markdown/src/render.bynk:9:2: "markdown rendered by this package's own renderer"
```

`Html` and `Href` are not `Codable`, so a test asserts on a page through its text:
`expect page.toString() == "…"`, or `expect page.toString() matches snapshot "home"`. Snapshotting
the `Html` itself is `bynk.test.snapshot_not_codable`, which says so.

#### Rewriting HTML: `HtmlRewriter` (experimental)

`uses bynk.html.rewriter` (its own unit, so only a project that uses it emits it) brings in a rewriter
for markup a service did not build, such as an upstream's page: inject a stylesheet, add a
script nonce, upgrade a link, add a banner. It is experimental: it needs `bynk.html.rewriter` in
`[unstable] allow`, and the `Html` and `Href` it takes need `bynk.html.typed`. **A rewriter runs over
bytes (`transform`), in a test and on a Worker.** Applying one to a forwarded answer's stream is not yet supported.

A rewriter is a value of the built-in type `HtmlRewriter`, built with `HtmlRewriter.empty()`, `.on(selector, edits)` for each element a
selector matches and `.onEnd(edits)` for the end of the document, in the order the steps are added:

```bynk,fragment
uses bynk.html
uses bynk.html.rewriter

fn branding() -> HtmlRewriter {
  HtmlRewriter.empty()
    .on("head", [Edit.Append(html"<link rel=\"stylesheet\" href=\"/theme.css\">")])
    .on("a[href^=\"http://\"]", [Edit.SetAttr("rel", "noopener")])
    .onEnd([Edit.Append(html"<!-- served by bynk -->")])
}
```

An `Edit` is one change: `SetAttr(name, value)`, `SetUrlAttr(name, url: Href)`, `RemoveAttr(name)`,
`Before`, `After`, `Prepend`, `Append`, `Replace` and `SetInner` (each takes `Html`), the `…Text` forms of
those six (each takes a `String` and escapes it as element text), `Remove` and `KeepContent`. The checks:

- **A selector is a literal or a constant**, in the grammar the engine takes: a comma-separated list of
  compound selectors joined by a space or `>`, each a type or `*` with `.class`, `#id`, `[attribute]`
  tests (`=`, `~=`, `|=`, `^=`, `$=`, `*=`, and the `i` and `s` flags), `:first-child`, `:first-of-type`,
  `:nth-child(…)`, `:nth-of-type(…)` and `:not(…)`. Anything else, the sibling combinators and
  pseudo-elements included, is refused (`bynk.html.selector_invalid`).
- **The edits are constants.** They are written out where `.on` is called, from literals, constants and
  `html"…"` fragments with no holes (`bynk.html.edit_not_constant`). An edit that depends on the element
  or on anything computed goes in a callback, `.handle`.
- **Attribute names are literals, and the unsafe ones are refused** (`bynk.html.rewrite_unsafe_attribute`):
  `SetAttr` cannot set `on…`, `srcdoc`, `style`, `srcset` or any URL-bearing name (`href`, `src`, `action`,
  `formaction`, `poster`, …), in any letter case. A URL goes in with `SetUrlAttr`, which takes an `Href`, so
  `javascript:` cannot arrive as a string. `RemoveAttr` removes any attribute.
- **`.onEnd` appends.** The engine's document-end handler can only append, so `.onEnd` takes `Append` and
  `AppendText` and refuses every other edit (`bynk.html.end_edit_unsupported`).
- **A rewriter is a built-in type, and stays where it is built.** `HtmlRewriter` is not a record: the
  runtime holds its steps, and the callbacks of `.handle` are closures, which no record or sum may
  hold (`bynk.types.function_at_boundary`). So it is made only by `HtmlRewriter.empty()` and the calls on
  it, and, like a function value, it is a local, a parameter or a return: a record field, a sum payload,
  an event field, an agent store field, a handler signature and a capability operation all refuse it
  (`bynk.types.rewriter_at_boundary`). Keep the data a rewriter is built from, and build it where it runs.
  It is not `Codable` (`Json.encode` and `Json.decode[HtmlRewriter]` are `bynk.types.json_uncodable`) and has
  no `==` or `compare`.

##### Callbacks: `.handle`, `Element` and `transform`

An edit that depends on the element, or on anything computed, goes in a callback:
`.handle(selector, f)` calls `f: (Element) -> List[Edit]` once for each element the selector matches, and
applies the edits it answers. `Element` is a read-only snapshot, an ordinary record the engine fills in: its
`tag()` (lower-cased), `attr(name)` (an `Option[String]`, the name compared lower-cased), `hasAttr(name)` and
`attrs()` (a `List[Attr]`, each `{ name, value }`, in the order the markup wrote them). A callback is **pure**: it
returns a list, it does not run an effect. Steps run in the order they were added, constant and callback steps
alike, and a step's edits in the order it lists them.

```bynk,fragment
fn external_links() -> HtmlRewriter {
  HtmlRewriter.empty().handle("a[href]", (el) => {
    if el.attr("href").map((h) => h.startsWith("http://")).getOrElse(false) {
      [Edit.SetAttr("rel", "noopener")]
    } else {
      []
    }
  })
}
```

**Do the effect first, then close over the result.** A handler cannot wait on a capability, so a program that
needs one fetches it before it builds the rewriter, and the callback closes over the value:

```bynk,fragment
fn banner_rewriter(settings: Settings) -> Effect[HtmlRewriter] given Config {
  let text <- settings.banner()      // the effect, once
  Effect.pure(HtmlRewriter.empty().handle("body", (el) => [Edit.PrependText(text)]))
}
```

The rewriter is then built and used in the same function (it cannot be stored or sent, see above). An
effectful handler, which would need a rule for ordering and for the subrequests it spends, is not part of this.

The checks still run where they can. Every `Edit` a callback builds is checked where it is written: its attribute
name is a literal, and an unsafe one is `bynk.html.rewrite_unsafe_attribute` (any URL-bearing name, by typed HTML's own
rule, so `data-src`, `lowsrc`, `archive` and `classid` count too). What only the element can decide is checked as the
engine runs the callback. The page decides which elements a selector reaches (`[data-x]` meets whatever the page
holds), so a refusal is not a fault: `transform` answers it as `Err(Refused(reason))`, which the program handles
through the `Result`. A callback that itself faults is still a fault.

- a callback may not put content inside a `<script>` or `<style>` (`Prepend`, `Append`, `SetInner` and their
  `…Text` forms), whose content is raw text where escaping does nothing;
- `KeepContent` is refused, in a constant step as in a callback, on an element whose content is text (`script`,
  `style`, `xmp`, `iframe`, `noembed`, `noframes`, `noscript`, `textarea`, `title`): unwrapping it writes that text
  into the parent, where a browser reads it as markup;
- it may not set or remove an attribute that decides how its element is read, which typed HTML refuses a
  placeholder in too: `<meta http-equiv>`, `charset`, and `content` beside `http-equiv`; `<script type>` and
  `language`; `<link rel>` and `as`; `<iframe sandbox>`; `<template shadowroot…>`;
- it may not edit an attribute of an element outside the HTML namespace (SVG and MathML are read by different
  rules, so `<animate values>` is not judged by the HTML ones), or of `foreignObject` or a MathML text
  integration point (`mi`, `mo`, `mn`, `ms`, `mtext`, `annotation-xml`), which the engine reports as HTML.

An attribute value an `Edit` sets is **text**: the runtime writes its `&` as `&amp;`, since the engine writes a value
as given and a browser would otherwise read `&#106;avascript:` as `javascript:`. And the snapshot's attribute values
are **decoded** as a browser reads them (every character reference, from the whole HTML named table), so a callback
that looks for `javascript:` is not walked round by `java&Tab;script&colon;`. Only a rewriter built from constants says
the same to every request.

`rewriter.transform(input: Bytes) -> Effect[Result[Bytes, RewriteError]]` runs the rewriter over a page's bytes.
`RewriteError` is `Unavailable` (the platform has no `HTMLRewriter` and no engine is registered), `Refused(reason)`
(an edit met an element it may not touch, above) or `Failed(reason)` (the engine rejected the stream; `reason` is the
engine's text, never the input). Malformed markup is not an
error: the engine repairs it. Input is bytes only. Streaming a forwarded answer through a rewriter is not yet supported.

**In a test.** `bynk test` runs in Node, which has no `HTMLRewriter`, so a project that `uses bynk.html.rewriter`
tests on `html-rewriter-wasm`, the same parser compiled to WASM, which `bynk` installs for that project's test
build only. A suite checks a callback with no engine at all by building an `Element` by hand:
`Element { tagName: "a", attributes: [Attr { name: "href", value: "http://x" }] }`.

### `If-Range`: `bynk.range`

`uses bynk.range` brings in `ifRangeHolds(ifRange: Option[String], etag: String) -> Bool`, pure
and available on every target. It says whether a `Range` request may be answered with the part: `true`
with no `If-Range`, and when the `If-Range` entity tag is exactly `etag` and neither is weak. A date
`If-Range` never holds, so the handler answers the whole body. See
[the handler's validator, and `If-Range`](/reference/http/#the-handlers-validator-and-if-range).

Two more serve the `Locale` capability above.
**`bynk.locale.types`** is a dependency-free leaf declaring `LocaleTag`,
`Message` and `MessageArg` — `uses` it wherever you only need to *name* those
types, which is all a context calling `Locale.current()` requires.
**`bynk.locale`** declares the value-level API: the `message`/`withText`/
`withWhole`/`withNum`/`withMoment` builders and the bundle-free `render`
fallback. A commons declaring a `messages` bundle needs both; a context
consuming that bundle should `uses` only `bynk.locale.types`, since
`bynk.locale` and every message-bundle commons both export a `render`. See
[Localisation](/book/guides/localisation/).

> **Not available.** There are no `bynk.list`, `bynk.map`, `bynk.set` or `bynk.string` commons:
> `uses bynk.list` is `bynk.uses.unknown_commons`, with a note naming the replacement. Their
> functions are the `List`, `Map`, `Set` and `List[String]` methods: `map(xs, f)` is `xs.map(f)`,
> `reverse(xs)` is `xs.reverse()`, and so on. See the
> [`List` methods](/reference/types/#list-methods).

**See also:** [Capabilities & providers](/reference/capabilities/),
[Adapters](/reference/adapters/),
[Understand the capability model](/book/concepts/effects-and-capabilities/understand-the-capability-model/).
