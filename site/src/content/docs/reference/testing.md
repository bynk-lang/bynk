---
title: Testing
---
## `suite` blocks {#suite-blocks}

A test file is a `suite` block naming its target unit, containing named `case`s:

```bynk,fragment
suite counters {
	case "a fresh counter starts at zero" {
		let n <- Counter(CounterId.unsafe("fresh")).current()
		expect n == 0
	}
}
```

Case descriptions within a suite must be unique
(`bynk.suite.duplicate_case_name`); the target must exist
(`bynk.suite.unknown_target`). Test files live under the project's `tests/` tree —
see [Lay out a project](/book/guides/projects-build-and-deployment/layout/).

A case drives the target's services by their natural surface — resolved against
the declared handler and checked for arity and argument types:

| service | address |
|---|---|
| `on call` | `svc.call(args)` |
| `from http` | `svc.GET("/path")`, `svc.POST("/path", body)` — the path is the route **pattern**, then the handler's params (path params, a [rest](/reference/http/#rest-segments) as the raw rest of the path, `files.GET("/files/*key", "/a/b.png")`, which is `""` or starts with `/` and holds no `?`, `#` or dot segment (`bynk.test.rest_argument`), then body); a `system` case may add a trailing [`RequestHeaders`](#request-headers) when the route declares no `headers:`. A [pass-through route](/reference/http/#pass-through-routes) (`on ANY`) is addressed by the method sent, below `system`: [Testing a pass-through route](#pass-through) |
| `from cron` | `svc.schedule("<expr>", at)` — matched to the handler with that schedule; `at` is an `Instant` when the handler declares it |
| `from queue` | `svc.message(msg)` for an `on message` consumer; `svc.batch(msgs)` or `svc.batch(msgs, deliveries)` for an `on batch` one, which yields a `BatchOutcome` (`acked`, `retried`, `skipped`: the positions settled each way; `skipped` is a body that did not decode or a message the consumer's `by` refused, which the handler never saw). One `QueueDelivery` per message, or none (`bynk.test.queue_address_mismatch`); `consumes bynk.cloudflare { BatchOutcome }` brings the result type into a `system` suite (at `system` it drives the Worker's real `queue` entry through a batch double; a signed consumer takes `by`) |
| `from Events(E)` | `svc.event(e)`, `svc.event(e, env)` — [one delivered event](#event-address) |
| `from websocket` | `svc.open(tc, route…)`, `svc.message(tc, frame)`, `svc.close(tc)` — [a connection's lifecycle](#websocket-address) |

A route/schedule the service does not declare is `bynk.test.service_unknown_route`;
`svc.call(...)` on a service with no `on call` handler is
`bynk.test.service_no_call_handler`.

### Call a route that has path parameters {#path-parameters}

A `from http` route is addressed by its **declared pattern**, with the value of
each path parameter passed as an argument after it, in the order the parameters
appear in the path, then the body if the handler takes one:

```bynk,fragment
// on GET("/events/last-hour/:kind") (kind: String) -> …
let r <- api.GET("/events/last-hour/:kind", "signup") by Visitor
```

The pattern is the route as it is written, `:name` and `*rest` segments included.
A URL with the values filled in, `"/events/last-hour/signup"`, is not the route, and
is `bynk.test.service_unknown_route`. A rest is passed as the raw rest of the path
(`files.GET("/files/*key", "/a/b.png")`).

**An empty value.** The router ignores empty path segments (see
[Routing](/reference/http/#route-order)). At `system`, where the case goes through the
Worker's router, an empty value for `:id` makes the path `/items`, which a route
`/items/:id` does not match: the answer is `NotFound` (or `405` where another
method matches `/items`), and the handler, with whatever check it makes for an
empty id, is never reached. At `unit` and `integration` the case calls the handler
directly with the typed argument, so the empty value reaches it. A case that
wants the handler's own rejection of an empty or malformed id therefore asserts it
at `unit`, and a case about what a client sees asserts the `404` at `system`.

At `unit` and `integration` the `schedule` and `message` addresses run the
handler in process. At `system` they run it through the deployable Worker's own
entry points; see [Cron and queue at `system`](#cron-queue-system).

The `call` address works at `unit` and `integration` only. An `on call` service is
internal to a deployment and signed per caller, so a `system` case that calls it
is `bynk.test.call_needs_in_process`; drive an `http` route that reaches the
handler instead.

The outcome is typed by what the addressed handler returns. `let r <-
api.GET("/x")` on a handler that returns `Effect[HttpResult[User]]` binds `r`
as an `HttpResult[User]`, so `Ok(u)` binds `u` as a `User`. The same holds for
`svc.call(…)`, `svc.schedule("…")` (usually a `Result[(), String]`) and
`svc.message(m)` (a `QueueResult`, whose `Retry(reason)` binds a `String`). A
match or `is` test on the outcome is checked like any other: an unknown variant,
a wrong arity, or a method the payload's type lacks is an error.

A handler that detaches an effect (`e.detach()`) runs in a case as on the Worker: the effect is
handed to the execution context's `waitUntil`, and the runner awaits every
such effect after the call returns, so the case's expectations see its effects.
A failure the detached effect reports (a fault, or an `Err` when it is a
`Result`) does not fail the case, as on the Worker: the runner prints each
under the case and counts them as `detached_failures` in `--format json`.

```bynk,fragment
suite app.web {
	case "the greeting names the visitor" {
		let r <- api.GET("/hello") by Visitor
		expect r is Ok(greeting)
		expect greeting.startsWith("Hello")
	}
}
```

A call that reaches past the handler's types yields an
[`HttpOutcome`](#httpoutcome) instead. Such calls drive a raw `Wire(…)`
argument, drive `by Nobody`, or use a method the path declares no handler for.
A [static asset](#assets) fetch yields an `HttpResult[()]`.

### Delivering an event — `svc.event(e)` {#event-address}

A case delivers one event to a `from Events(E)` service with `svc.event(e)`, or
`svc.event(e, env)` to choose its [envelope](/book/concepts/events/understand-events/#the-envelope-and-idempotent-handling).
The event goes through the service's generated handler, the same path the
queue entry uses, so the subscription's pattern filter and `via schema(N)` guard
apply. An event they reject reaches no handler code.

```bynk,fragment
suite shop.ledger {
	case "an event delivered twice is counted once" {
		let e = OrderPlaced { id: "o1" }
		let env = EventEnvelope {
			eventId: "evt-1",
			publisherId: "shop.orders",
			emittedAt: Instant.fromEpochMillis(0),
			schemaVersion: 1,
		}
		let _ <- OnPlaced.event(e, env)
		let _ <- OnPlaced.event(e, env)
		let t <- Books("main").totals()
		expect t.orders == 1
	}
}
```

With no envelope, the case supplies one as an emission would mint it:

| field | default |
|---|---|
| `eventId` | fresh on every call (`"test-event-1"`, `"test-event-2"`, …), so two deliveries are two emissions |
| `publisherId` | the context that publishes `E` to the target: the target itself, or the one context it consumes that declares `E` |
| `emittedAt` | the test clock's reading, `Instant.fromEpochMillis(0)`; the clock is not called |
| `schemaVersion` | the event's current version, the one an emission embeds |
| `trace` | `None`: a test emission happens outside any trace |

The payload must be the event the service subscribes to. Another event is
`bynk.test.event_not_subscribed`, and any other wrong payload or envelope is
`bynk.types.argument_mismatch`. `EventEnvelope` comes from `bynk`, so a suite can
build one only when its target `consumes bynk`. `svc.event` on a service of
another protocol is `bynk.test.service_bad_address`. When two consumed contexts
both declare `E`, a default envelope has no single publisher, so the case must
pass its own (`bynk.test.event_publisher_ambiguous`).

At `unit` and `integration` the address calls the generated handler directly. No
queue is involved and no deduplication runs: the case is a test of the handler.

At `system` the event travels the way its publisher will send it once delivery
is durable. The case builds
the signed queue message the event's owner would send: the
[signed queue message](/reference/wire-format/#signed-queue-messages) format, signed under the owner's
edge key, for the subscriber's own event queue, with the envelope's `eventId` as
its id. It then drives the subscriber Worker's real `queue` entry with a
one-message batch, as `q.message(m)` does for a queue consumer. The entry
verifies the message, claims its `eventId`, decodes it, and runs the guard and the
handler. So, at `system`:

- the same `env` delivered twice runs the handler once. The second delivery is a
  replay of an `eventId` the subscriber already handled, and it is acknowledged
  without running any handler code;
- with no `env`, each call is a fresh emission, with a new `eventId`;
- an event the guard excludes is acknowledged, and runs no handler code;
- a handler that faults is not acknowledged. Its delivery is retried after the
  retry delay (10 seconds times the attempt), so the case fails with an error that
  names the retry, as a faulting handler fails a `unit` case.

The address yields `()` at every tier. A run against a deployment (`--against`)
can't deliver to a queue, so it refuses the case (`bynk.test.remote_unsupported_queue`).

### Driving a WebSocket service — `svc.open(tc, …)` {#websocket-address}

A case drives a `from websocket` service by the handlers it declares, against a
`TestConnection[F]()` that records what the server sends. `F` is the service's
`out` frame type.

```bynk,fragment
suite chat {
	case "a joiner is welcomed and then hears the broadcast" {
		let alice = TestConnection[ServerFrame]()
		let bob = TestConnection[ServerFrame]()
		let room = RoomId.unsafe("r1")
		let _ <- ChatGateway.open(alice, room) by Participant(UserId.unsafe("alice"))
		let _ <- ChatGateway.open(bob, room) by Participant(UserId.unsafe("bob"))
		expect alice.sent() == [ServerFrame { text: "welcome" }]
		let _ <- ChatGateway.message(alice, ClientFrame { text: "hi" })
		expect bob.sent() == [ServerFrame { text: "welcome" }, ServerFrame { text: "hi" }]
		let _ <- ChatGateway.close(bob)
	}
}
```

| address | what it does |
|---|---|
| `svc.open(tc, route…) by A(…)` | runs `on open` with `tc` as the `connection`, the handler's route values and the principal |
| `svc.message(tc, frame)` | runs `on message` with one decoded `in` frame |
| `svc.close(tc)` | runs `on close`: the client went away, closing normally (`CloseInfo { code: 1000, reason: "", clean: true }`) |
| `svc.close(tc, info)` | the same, with the `CloseInfo` the handler's `close: CloseInfo` parameter receives |

#### WebSocket at `system` {#websocket-system}

In a `suite … as system` the same case runs unchanged, but `open` performs a **real upgrade** through the
participant's deployable Worker and its Durable Object, as a browser would: the route values in the upgrade
URL's query string, and the credential the actor reads, presented as the [handshake below](#websocket-system-handshakes)
lists. So the handshake, the Worker-side authentication, the routing to the
object, the socket's attachment and the decoding of every frame are exercised, and `tc.sent()` holds the frames
the server actually wrote, in the order they arrived, read after the exchange has gone quiet.

```bynk,fragment
suite chat as system {
	case "a joiner is welcomed and then hears the broadcast" {
		let alice = TestConnection[ServerFrame]()
		let _ <- ChatGateway.open(alice, "r1") by Participant("alice")
		expect alice.sent() == [ServerFrame { text: "welcome" }]
	}
}
```

- **`by A(…)` mints the credential** as an HTTP `system` call does, and the [failure principals](#failure-principals)
  apply to it. The Worker refuses each bad credential at the upgrade; no connection exists. What is presented
  for each kind of actor is the platform's own handshake, the one the generated client
  ([`bynk client`](/reference/http-client/#websocket-services)) uses, so a case and a browser cannot disagree:

  <span id="websocket-system-handshakes"></span>

  | Actor | The upgrade carries | Failure principals |
  |---|---|---|
  | none (a public service) | no credential | none |
  | `Bearer` | `Sec-WebSocket-Protocol: bynk.bearer, <token>`, a token signed with the actor's secret, with its declared `iss` and `aud` | `Nobody`, `Forged`, `Expired`, `WrongIssuer`, `WrongAudience` |
  | `Oidc` | `Sec-WebSocket-Protocol: bynk.oidc, <token>`, a token the test issuer signs and publishes at the actor's `jwks` | `Nobody`, `Forged`, `Expired`, `WrongIssuer`, `WrongAudience`, `WrongAlgorithm`, `NoSubject` |
  | `SignedCookie` | the session `Cookie` the actor issues, and an `Origin` the service's `cors` lists (the first one) | `Nobody`, `Forged`, `Expired` |
  | a refinement of a `Bearer` or `Oidc` actor | the base actor's credential, its token carrying the claims the predicate reads | those of the base actor |
  | an actor sum (`by who: Staff \| Visitor`) | the credential of the member the case acts as: its `Bearer` token, or none for an anonymous member | none |

  A refinement is presented the way the HTTP driver presents it (see [passing token claims](#token-claims)):
  `by Manager("ann")` carries the claims `Manager`'s predicate needs, derived from it, or the ones a
  `TokenClaims.of` line gives; acting as the base actor (`by Staff("ann")`) carries none, and the
  Worker refuses it with `Some(403)`. An actor sum is one `Bearer` member and the anonymous ones, since a
  WebSocket admits no other (and peers must differ in scheme): `by Staff("ann")` offers the token and
  `by Visitor` offers none. An anonymous member resolves any upgrade whose token is missing or bad, so such a sum
  has no failure principals (`bynk.test.nobody_needs_secured_route`).

  A `SignedCookie` upgrade is refused with `403` before the cookie is read when its `Origin` is not one the
  service lists, because a WebSocket is not bound by the same-origin policy. A case always presents a listed
  one; the refusal is tested on a real `workerd` (`ws_system_actors_workerd.rs`), since a case cannot name a
  header. `by Revoked` does not apply: a WebSocket does not admit a `SignedCookie` actor with `sessions = true`.
- **A refused upgrade** makes `open` complete with no connection, and the case reads what happened with
  `tc.refusedWith()`: an `Option[Int]`, the status the Worker answered with (`Some(401)`, `Some(403)`,
  `Some(400)`), and `None` when the upgrade was accepted. `message` or `close` on a refused connection fails the
  case, naming the status, rather than writing on a socket that does not exist.
- **`refusedWith()` below `system`** is `bynk.test.ws_refusal_needs_system`: a `unit` or `integration`
  connection is never refused, so the read would be `None` whatever the case did, and an assertion on it would
  fail misleadingly or pass vacuously. Assert a refusal in a `suite … as system`.
- **`svc.close(tc)` is a client close frame**, and the case waits for the object's `on close` to finish, so a
  following address sees its effects. The client going away does not set `closed()`; the server closing does,
  with `closeCode()` and `closeReason()`, as at `unit`. That holds when `on close` removes the held connection from
  an agent's store, which closes it: the platform answers a client's close frame with a close frame whether or not
  the connection is dropped, so a close after the client's completes that handshake and is not the server closing.
- **Frames cross the wire form**: the case's frame is written by the `in` type's codec and the server's frames are
  read by the `out` type's, so a frame the server's own type would refuse fails the case. A service with
  `in: Bytes` or `out: Bytes` sends and reads binary messages.
- A target whose only service is `from websocket` has a serialisation edge, so `suite … as system` needs
  nothing else (`bynk.tier.system_needs_wire`).

- **The connection remembers `open`.** `message` and `close` take neither route
  values nor `by`. The connection carries both from `open`, as the platform
  recovers them from the socket, so a case cannot present values production
  never sees. A `by` on either is `bynk.test.ws_lifecycle_by`. To act as another
  principal, open a new `TestConnection`. A `message` or `close` on a connection
  that was never opened fails the case.
- **Reading the connection.** `tc.sent()` is the frames the server wrote, in
  order (`List[F]`), `tc.closed()` is `true` once the server closed it, and
  `tc.closeCode()` and `tc.closeReason()` are the code and reason it closed with
  (`Option[Int]` and `Option[String]`; `None` when it gave none). The client
  going away (`svc.close(tc)`) does not set `closed()`, nor does a close that
  follows it (an agent removing the held connection), though a `send` on that
  connection fails. All are plain
  reads, not effects. `message` takes a decoded frame of the service's `in`
  type; there is no raw-text form.
- **Handing a connection to an agent.** `tc.connection()` gives the owned
  `Connection[F]` an agent's handler takes, so a case can drive the agent
  without the service: `Room(r).join(u, tc.connection())`. A `TestConnection`
  gives up one connection; asking again fails the case.
- **Frame limits.** `svc.open(tc, …)` hands the `TestConnection` the service's `limits { maxFrame }`, so a
  `connection.send` of a frame over it faults the send, as in production; a `TestConnection` given to an agent
  directly is not bounded. A service with `in: Bytes` takes a `Bytes` frame in `message`.
- **Tiers.** The address works at every tier, and the same case keeps its
  meaning when it is promoted: see [WebSocket at `system`](#websocket-system).
  `tc.refusedWith()` is the one read that only a `system` case has an answer
  for.
- `svc.message` is the WebSocket address on a `from websocket` service and the
  queue address on a `from queue` service. `TestConnection` can be named only
  in a `suite`.

### Fetching a static asset — `svc.GET(asset)` {#assets}

A case can name the [static assets](/reference/assets/) its target's
Worker ships (the target's own, those of the commons it `uses`, and the
content-hashed ones of the contexts it consumes) and fetch one through any of its HTTP
services by passing the asset instead of a route:

```bynk,fragment
suite t.web {
	case "the stylesheet is served" {
		let r <- api.GET(style)
		expect r is Raw(body, ct)
		expect ct == "text/css; charset=utf-8"
	}
}
```

The platform serves an asset before the Worker runs, so no handler is
involved, at any tier: the call answers as the platform would, with
`Raw(body, contentType)` for a file the target's Worker ships (the content type
the platform sends for its extension) and `NotFound` for any other path. Only
`GET` fetches an asset (`bynk.test.asset_address_method`), it takes the asset
alone (`bynk.test.service_call_arity`), and it carries no `by`: an asset is
public (`bynk.test.principal_on_asset`). At the `system` tier, a request a
handler route would receive for an asset's path still goes to the Worker; only
`svc.GET(asset)` reaches the asset tier.

### Passing token claims — `by Workload("id", TokenClaims.of([…]))` {#token-claims}

A handler guarded by an [`Oidc` or `Bearer` actor](/reference/actors/#reading-claims)
reads its token's claims through its binder. At `unit` and `integration` a case
supplies them as the principal's second argument, from `"name: value"` lines;
with none, the handler sees no claims:

```bynk,fragment
suite ci.release {
	case "a release from the trusted workflow" {
		let r <- api.POST("/release") by Workload("wid", TokenClaims.of(["repository: acme/money"]))
		expect r is Ok(_)
	}
}
```

Each line is a string claim. Only an `Oidc` or `Bearer` actor's principal takes claims
(`bynk.test.principal_claims_not_oidc`). A `system` case mints the token itself:
the [driver is the issuer](#failure-principals), signing a token whose `sub` is
the identity and whose claims are those lines (for a refinement of a `Bearer` actor, beside the
claims its predicate needs, which the principal's own override), and the Worker's real seam
verifies it. There the claims must be written as a literal `TokenClaims.of([…])`
in the principal (`bynk.test.system_claims_need_literal`), because the driver
writes the lines into the token.

### Sending request headers — `RequestHeaders.of` {#request-headers}

A handler that declares [`headers: RequestHeaders`](/reference/http/#request-headers)
takes them as an ordinary argument, in the parameter's position. A case builds one
from `"name: value"` lines, or an empty one:

```bynk,fragment
suite reg.api {
	case "a bearer token is read from the headers" {
		let r <- api.GET("/whoami", RequestHeaders.of(["Authorization: Bearer abc"])) by Visitor
		expect r == Ok("token abc")
	}

	case "no token" {
		let r <- api.GET("/whoami", RequestHeaders.empty()) by Visitor
		expect r is RawError(401, _, _)
	}
}
```

A line with no colon is ignored, and names are case-insensitive, as on the wire.
A name given twice is one header, its values joined with `", "`, except `Cookie`,
whose lines are joined with `"; "` into one cookie-string, as a browser sends it.
At the `unit` and `integration` tiers the value reaches the handler directly; at
`system` the driver sends the lines as the request's headers, beside the ones it
sets itself (`content-type`, and the credential of an actor's `by`), which win.
The one exception is a [`SignedCookie`](/reference/actors/#signed-cookies) route's
`Sec-Fetch-Site`: the driver sends `same-origin`, as a browser's own page would, so a case that
sets `Sec-Fetch-Site` and `Origin` itself probes the route's CSRF check
(`RequestHeaders.of(["Sec-Fetch-Site: cross-site", "Origin: https://evil.example"])`).

### Sending typed headers

A handler that declares [`headers: T`](/reference/http/#typed-headers), a record, takes a `T` value as
its argument, in the parameter's position. At `unit` and `integration` the value reaches the handler
directly. At `system` it is sent as the request's headers, each field under its `@name`, and a `Wire`
argument sends header text instead, one `name: value` line per header, to probe the router's decoding:

```bynk,fragment
suite reg.api as system {
	case "a bad content-length is refused before the handler" {
		let r <- api.PUT("/archives/:name", "a", Wire("Content-Length: lots"), Wire("zip"))
		expect r is Rejected(StructuralMismatch(_))
	}
}
```

A route that declares a typed `headers` takes no trailing `RequestHeaders` argument: the record is
the case's headers.

A route that declares no `headers:` parameter can still be sent headers in a
`system` case, by a trailing `RequestHeaders` argument after the route's own
arguments. A route that negotiates `Locale.current()` against `Accept-Language`
is tested this way:

```bynk,fragment
suite greeter.web as system {
	case "the locale is negotiated from Accept-Language" {
		let r <- api.GET("/hello", RequestHeaders.of(["Accept-Language: fr"])) by Visitor
		expect r is Ok("Bonjour, Ada !")
	}
}
```

The extra argument is accepted only at `system`; at `unit` and `integration` the
route sees only its declared parameters, so it stays an arity error
(`bynk.test.service_call_arity`). A route that declares `headers:` takes the
argument in that parameter, and a second `RequestHeaders` is an arity error. A
literal `Authorization` line is refused
(`bynk.test.extra_headers_authorization`): the case's `by <Actor>` owns the
credential the driver sends.

### Sending a form {#sending-a-form}

A handler marked [`@form`](/reference/http/#form-bodies) takes its `body` record
as an ordinary argument. At the `unit` and `integration` tiers the record reaches the
handler as it is, without the boundary. At `system` the driver sends it as the form
the record encodes to (`application/x-www-form-urlencoded`), so the router decodes it:

```bynk,fragment
suite signup.api as system {
	case "a typed form round-trips through the router" {
		let r <- api.POST("/signup", SignupForm {
			email: "a@b.c",
			age: Some(41),
			plan: Pro,
			tags: ["x"],
			remember: true,
		})
		expect r is Ok(_)
	}
}
```

A `Wire(…)` body is sent as a form too, so a case can probe the decoding rules with
the text a browser sends, and observe the boundary's rejections:

```bynk,fragment
suite signup.api as system {
	case "an empty age is absent" {
		let r <- api.POST("/signup", Wire("email=a%40b.c&age="))
		expect r is Handled(Ok(_))
	}

	case "a bad email is refused before the handler" {
		let r <- api.POST("/signup", Wire("email=nope"))
		expect r is Rejected(RefinementViolation(_))
	}
}
```

On a `@form` route the driver's own `content-type` is the default: a trailing `RequestHeaders`
with a `Content-Type` line replaces it, which is how a case probes the route's `415`:
`api.POST("/signup", Wire("{}"), RequestHeaders.of(["Content-Type: application/json"]))`.
(On a [`@raw`](/reference/http/#raw-request-bodies) route, a `Wire` body is sent as
`text/plain` instead, which is how a case probes the `415`.)

### Sending a multipart body {#sending-a-multipart-body}

A [`@multipart`](/reference/http/#multipart-bodies) route's `body` record is passed
like a form's. A `File` is a record literal (`File { filename: Some("a.png"), contentType:
"image/png", bytes: png }`). At `unit` and `integration` the record reaches the handler as it
is; at `system` the driver sends it as the `FormData` it encodes to, a `Blob` per `File`.
A `Wire(…)` body is the multipart text itself, framed with the boundary `bynk-boundary`, so
a case can send what a browser would, and observe the boundary's rejections:
`Rejected(MalformedForm(_))` for a body that is not multipart, `Rejected(PayloadTooLarge(_))`
for a file over `maxFile` or too many parts.

### Sending a streamed body {#sending-a-streamed-body}

A [`@raw`](/reference/http/#streamed-request-bodies) route whose `body` is a
`Stream[Bytes]` takes a stream as its argument, in the parameter's position, usually
`Stream.of([…])`. At the `unit` and `integration` tiers the stream reaches the handler as it
is, without the boundary, so no cap is applied there. At `system` the driver sends it as a
chunked request body with no `content-length`, so the router's counted read is what runs: a
body past the cap is `Rejected(PayloadTooLarge(_))`, as the buffered route's is. A `Wire(…)`
body is sent as one streamed chunk of text, under `text/plain`, so a `"*/*"` route takes it,
and a route declaring another media type answers `Rejected(UnsupportedMediaType(_))`. A
handler that reads the stream twice faults with `bynk: a stream can be read only once`.

### Sending cookies — a typed `cookies` {#sending-cookies}

A handler that declares [`cookies: T`](/reference/http/#cookies) takes the record as an
ordinary argument, in the parameter's position. At the `unit` and `integration` tiers the
record reaches the handler as it is, without the boundary. At `system` the driver sends it as
the request's `Cookie` header, so the router parses and validates it. A `Wire(…)` argument is
the header text itself, so a case can send what a browser would and observe the boundary's
rejections:

```bynk,fragment
suite web.api as system {
	case "a signed-in visitor" {
		let r <- api.GET("/me", Wire("sid=abc; theme=Dark"))
		expect r is Handled(Ok(_))
	}

	case "a refinement violation is refused" {
		let r <- api.GET("/me", Wire("sid=a-token-that-is-far-too-long"))
		expect r is Rejected(RefinementViolation(_))
	}
}
```

A raw `cookies: RequestCookies` parameter takes a `RequestCookies.of(["__Host-sid=abc", "theme=dark"])`
(or `RequestCookies.empty()`) at every tier; at `system` the driver sends it as the `Cookie`
header. `Wire("a=1; b=2")` sends the header text itself.
An entry with no `=` (for example `RequestCookies.of(["sid"])`) is dropped, exactly as the
server drops it from a real `Cookie` header.

### Reading the cookies a result sets — `cookies()` {#result-cookies}

A result that [sets cookies](/reference/http/#setting-cookies) carries them, and
`result.cookies()` reads them as a `List[Cookie]`, at every tier. At `system` they are the
`Set-Cookie` headers the router sent, parsed back, so a case sees what a browser would:

```bynk,fragment
suite auth.api as system {
	case "login sets the session cookie" {
		let r <- api.POST("/login", Login { user: "ada" })
		expect r.cookies().map((c) => c.name) == ["sid"]
	}
}
```

### Sending a query — a typed `query` and `RequestQuery.of` {#request-query}

A handler that declares a [`query`](/reference/http/#query-strings) takes it as
an ordinary argument, in the parameter's position, as it takes `headers` and
`body`. For a typed `query: T` a case passes a `T`:

```bynk,fragment
suite activity.api {
	case "a filter reaches the handler" {
		let r <- api.GET("/activity", ActivityFilter {
			repo: Some("bynk-lang/bynk"),
			since: None,
			tag: [],
			limit: 100,
		})
		expect r is Ok(_)
	}
}
```

For a raw `query: RequestQuery` a case builds the view from `"name=value"` pairs
(parsed as a query string, so `+` is a space and `&` starts another pair), or an empty one:
`RequestQuery.of(["q=one", "q=two"])`, `RequestQuery.empty()`.

At the `unit` and `integration` tiers the value reaches the handler directly,
without the boundary. At `system` the driver sends it as the request's query
string, so the router decodes and validates it. A `system` case drives a rejection
by passing the query as raw text with [`Wire`](#driving-a-rejection-with-wire), in
the query's slot:

```bynk,fragment
suite activity.api as system {
	case "a limit out of range is refused before the handler" {
		let r <- api.GET("/activity", Wire("?limit=0"))
		expect r is Rejected(RefinementViolation(_))
	}
}
```

The text is appended to the path as given, so it starts with `?`.

### Acting as an actor — `by <Actor>(<identity>)` {#call-site-by}

A handler guarded by an actor (`by u: User`) runs as a verified identity. A case
supplies that identity with a call-site `by` clause on the effect-let:

```bynk,fragment
case "each owner's list is private" {
  let _    <- api.POST("/todos", AddRequest { title: "bob's" }) by User("bob")
  let mine <- api.GET("/todos")                                 by User("carol")
  expect mine is Ok(_)
}
```

- `by User("bob")` — the actor and the identity value. The value is typed against
  the actor's identity type, so `by User("")` fails `UserId`'s refinement.
- `by Visitor` — a unit-identity actor takes **no** argument
  (`bynk.test.actor_no_identity` if one is given; `bynk.test.actor_identity_required`
  if an identity-carrying actor is written bare).
- `by Admin("root")` — a [refinement actor](/book/guides/actors/authorisation/)
  carries its base actor's identity, so it takes the base's identity value (a
  bare `by Admin` is `bynk.test.actor_identity_required`). At the `unit` and
  `integration` tiers its claim is given, not checked. At the `system` tier the
  signed token carries claims that satisfy the refinement's predicate, so the
  Worker admits it, and a case acting as the base (`by User("root")`) gets the
  `403` a real token lacking the claim would. The claims are derived from the
  predicate when it is a closed-catalogue predicate or is written in the forms
  that replace it: `claims.get("n") == Some("v")`, `claims.getBool("n") == Some(true)`,
  `claims.get("n") is Some(s) && s != ""`, `claims.getList("n") is Some(_)`,
  `claims.getList("n") is Some(xs) && !xs.isEmpty()` and `claims.has("n")`, joined by
  `&&`, `||` and `!`; the harness signs a boolean, a string or an array as the reader
  accepts and checks the predicate holds on what it signs. For any other predicate
  (one over `identity`, say, or a comparison outside those forms) the harness
  cannot tell which claims satisfy it: a case acting as the refinement fails and says so, and
  you give the claims yourself by acting as the base actor,
  `by User("ada", TokenClaims.of(["role: ops"]))`. A case's own claims replace the
  harness's. They are strings, as `TokenClaims.of` reads them.
- `by Visitor` or `by User("ada")` on a handler guarded by an
  [actor sum](/book/guides/actors/multiple-callers/) (`by who: User | Visitor`)
  — the case names any member, with the identity that member carries, and the
  handler runs with its binder bound to that member's arm. At `system` the
  driver sends that member's credential: a token for a Bearer member, a
  signature for a `Signature` member, nothing for `Visitor`. A non-member is
  `bynk.test.principal_identity_mismatch`; a case with no `by` is
  `bynk.test.principal_required`.
- `by Caller("orders")` — an `on call` handler that binds its caller
  (`by c: Caller`) reads the calling context's name, and a case has no calling
  context, so it must name one; without it the call is
  `bynk.test.actor_identity_required`.
- cron and queue run as their internal actor and need no `by`.

At the `unit` tier the identity is *given*, not verified — the handler runs
in-process against fresh, per-case agent state. **Promote the same case to `as
system`** and the identical body drives the *deployable* Worker: the address
becomes a real `fetch` into the public route table, `by User("bob")` is signed
into a JWT the real auth seam verifies, and the `HttpResult` is decoded from the
`Response`. The developer writes no auth — the framework signs a valid credential
from the `by` clause; *proper* auth (real IdPs, expired/forged tokens) is an
end-to-end concern, not the system tier's. A single-context `from http` service
qualifies for `as system` (it has a real serialisation edge); a `cron`-only target
does not (`bynk.tier.system_needs_wire`).

### Cron and queue at `system` {#cron-queue-system}

At `system`, `svc.schedule(…)` and `q.message(m)` drive the participant Worker's
real `scheduled` and `queue` entry points, and each address still yields the
handler's own result, so `expect r is Ok(_)` reads the same at every tier.

```bynk,fragment
suite shop.inventory as system {
	case "a delivery is counted once, however often it is delivered" {
		let d = Delivery {
			id: "d1",
			sku: "widget",
			qty: 6,
		}
		let a <- deliveries.message(d)
		let b <- deliveries.message(d)
		expect a is Ack
		expect b is Ack
		let s <- api.GET("/stock/widget") by Admin("root")
		expect s is Ok(6)
	}
}
```

- **`svc.schedule("<expr>", at)`** calls `scheduled` with `{ cron: "<expr>",
  scheduledTime: at }`. The scheduled time, an `Instant`, is required, as at
  `unit`, when the handler declares it; a handler that doesn't is fired at the
  epoch. The address yields
  the handler's `Result`, which the test build's entry hands back to the harness.
  A cron handler that faults fails the case, as it does at `unit`. A handler that
  returns `Err` is reported to the platform by the entry; the double records that
  report without counting it, since the case already reads the `Err` as its result.
- **`q.message(m)`** (or `q.message(m, QueueDelivery { attempts: 4, sentAt: t })` when the
  handler declares a `QueueDelivery`) serialises `m` as the producer does, sends it through a JSON
  round trip, and calls `queue` with a one-message batch. A message whose type
  doesn't survive the round trip fails as it would on the platform. The batch
  records whether the consumer called `ack()` or `retry()`, and the address yields
  `Ack` or `Retry(reason)` with the reason the consumer gave. A consumer that
  faults is retried, as on the platform, so the address yields `Retry`. A body
  that does not decode as the message type (a refined value built with `unsafe`
  that its own refinement refuses, say) is dead-lettered or dropped, never
  retried, so the address yields `Undecodable`: `expect r is Undecodable`. It is a
  value of the test address only; it is not a `QueueResult` variant, a handler
  cannot return it, but a case can receive it, so a `match` of a `QueueResult` must name it or have a wildcard arm.
- **`q.batch(messages)`** (or `q.batch(messages, deliveries)`, one `QueueDelivery` per message) addresses a consumer
  that takes its whole batch (`on batch`). It yields a `BatchOutcome`: the positions in `messages` that were
  `acked`, `retried` and `skipped`, each a `List[Int]`, together covering every position once. At `system` the
  messages are serialised as the producer does and the Worker's real `queue` entry is called with a batch of
  them, through a double that records each message's `ack()` or `retry()` and the batch's `ackAll()` or
  `retryAll()`; the outcome is read as Cloudflare settles it: a message's own call beats the batch-wide one, and
  the first call wins. So a handler that names no handle reads as every position `acked` (the entry `ackAll`s),
  and a handler that faults reads as every position it was given `retried`. A body that does not decode, or a
  message a signed consumer refuses (`by A`, as for `q.message`: an unsigned message, or a replay of a message an
  earlier batch handled), is `skipped`: settled before the handler ran. A duplicate inside one batch is not a
  replay: the first copy's id is still held, so the second is deferred and reads as `retried`. A
  delivery list of another length than the messages fails the case
  (`bynk.test.queue_address_mismatch` when both are literals, at run time otherwise). `consumes bynk.cloudflare
  { BatchOutcome }` brings the result type into a `system` suite. At `unit` and `integration` the handler is
  called in process with the same handles and the same reading of its result.
- **The execution context is settled**: any detached effect the handler hands to
  `waitUntil` finishes before the address returns.
- **State carries through the case.** Every address in a `system` case reaches
  the same participants, so a later `api.GET(…)` reads what the sweeper or the
  consumer wrote. Each case still starts from fresh state.

A queue-only target qualifies for `system` on its own, because the message
crosses the platform's serialisation. A cron-only target doesn't: a scheduled
event carries only a string and a time. A cron address is legal in a suite that
already qualifies.

### Against a deployment

The same `system` cases can run against Workers that are already deployed:
`bynk test --against <name>` sends each driver's request to the Worker's URL
from a target named under `[test.targets]` in `bynk.toml`, signing with
secrets read from the environment. The route's own answer is what the case sees, a
redirect included: a `303` reads as `SeeOther(_)` (with its `Location`), as it does in a
process, and is not followed to the page it names. Only the public `http` routes are
reachable there, so a case that moves the clock, runs an agent's timer with `fire`, addresses an `on call`
service, delivers a queue message or an event, runs a cron handler, or fetches an asset is refused (`bynk.test.remote_unsupported_*`), or skipped under
`--skip-unsupported`. A case that reads a participant's database with
[`D1.peek`](#peek-a-database) is refused the same way
(`bynk.test.remote_unsupported_peek`), and skipped, naming why, under
`--skip-unsupported`: a deployment has no in-process database, and reaching a
deployed one would make a test run touch real data. A case that seeds one with
[`D1.seed`](#seed-a-database) is refused and skipped the same way
(`bynk.test.remote_unsupported_seed`), since seeding would write it. A case that drives a route an
`Oidc` actor guards is refused and skipped the same way (`bynk.test.remote_unsupported_oidc`): the driver
mints the token in process and answers the Worker's JWKS fetch itself, which a real target does not
ask of it. See
[Running against a deployment](/reference/tooling/bynk-cli/#running-against-a-deployment).

### The run's identity — `run.id` {#run-id}

A deployment keeps its state between runs, so a case that creates
`order-1` finds it already there the second time. `run.id` is a `String` that
names the test run: always `"local"` in process, and fresh for each
`bynk test --against` run (every `bynk dev` session of one `--against dev` run
shares it). Build what a case creates from it:

```bynk,fragment
case "a new order is accepted" {
  let r <- api.POST("/orders/:id", "order-\(run.id)") by Visitor
  expect r is Ok(true)
}
```

- **It is read in a `case` body.** `run` names the test run only where the
  case hasn't bound a `run` of its own: `let run = …` shadows it, and a
  [history property's](#history-properties) `for all run: History[…]` is an
  ordinary binding.
- **In process it is fixed**, so a case reads the same every run and the
  in-process run stays deterministic.
- See the guide
  [Testing against a running system](/book/guides/testing/against-a-running-system/).

### Driving a rejection with `Wire`

A typed argument is valid by construction, so the boundary can never reject it. To
test the *rejection* path — the part the boundary exists for — a `system`-tier case
passes a raw `Wire(<String>)` argument: the string reaches the router
**unvalidated**, exactly as an over-the-wire request would, so a refinement
violation or malformed JSON is refused *before the handler runs*.

```bynk,fragment
case "an empty sku is rejected at the boundary" as system {
  let r <- api.POST("/cart", Wire("{\"sku\": \"\"}")) by User("alice")
  expect r is Rejected(_)
}
```

A suite can't mix `system` cases with others
([`bynk.tier.mixed_system_suite`](/reference/diagnostics/bynk.tier.mixed_system_suite/)), so keep a
case like this one in a suite of its own, declared `suite … as system`.

A `Wire` stands in any slot of the address. In a typed [`query`](#request-query)'s
slot it is the raw query string, `?` and all: `api.GET("/activity", Wire("?limit=0"))`.
In a path parameter's slot it is the raw path segment, so `api.GET("/orders/:id", Wire("%E0%A4%A"))`
is `Rejected(MalformedPath(_))`, a path that does not percent-decode.

A `Wire`-carrying call yields an `HttpOutcome[T]` instead of the handler's
`HttpResult[T]`.

### The `HttpOutcome` type {#httpoutcome}

```text
HttpOutcome[T]    = Rejected(BoundaryRejection) | Handled(HttpResult[T])
BoundaryRejection = RefinementViolation(detail: String)
                  | MalformedJson(detail: String)
                  | StructuralMismatch(detail: String)
                  | Unauthorized
                  | MethodNotAllowed
                  | PayloadTooLarge(detail: String)
                  | UnsupportedMediaType(detail: String)
                  | MalformedForm(detail: String)
                  | MalformedPath(detail: String)
                  | RateLimited(detail: String)
```

`Rejected` means the request was refused before the handler ran. `Handled`
means the handler ran, and it carries the handler's typed result. A valid raw
body reaches the handler, so `expect r is Handled(_)` holds, and
`Handled(Created(item))` binds `item` with the handler's type. A nested pattern
tests the rejection's kind:

```bynk,fragment
expect r is Rejected(_)                       // any boundary rejection
expect r is Rejected(RefinementViolation(_))  // specifically a refinement violation
expect r is Rejected(MalformedJson(_))        // specifically malformed JSON
```

`PayloadTooLarge` is the router's `413` to a body past its route's cap, counted
on the bytes read, so a `Wire` body longer than the cap probes it.
`UnsupportedMediaType` is its `415` to a [`@raw`](/reference/http/#raw-request-bodies)
route's other `Content-Type`. A `Wire` body is text, so on a `@raw` route the
driver sends it as `text/plain`: a route declaring another media type answers
`Rejected(UnsupportedMediaType(_))`, and a `"*/*"` route takes it (use one to
probe the cap with a `Wire` body). A typed call to a raw route sends the `Bytes`
under the declared type. A case that matches `BoundaryRejection` exhaustively
needs an arm for each of the two.

The body and path rejections carry `detail`, the router's one-line
description of what it refused:

```bynk,fragment
match r {
  Rejected(RefinementViolation(d)) => expect d.contains("sku")
  _ => expect false
}
```

`HttpOutcome` and `BoundaryRejection` are checked like any sum, so a mistyped
kind name is a compile error. Neither can be constructed: only a case's service
address produces them, and a case tests them with `is` or `match`. A source file
names `BoundaryRejection` only as the parameter of
[`on rejected`](/reference/http/#rendering-rejections).

A service with `on rejected` answers a rejection with its own body, so the
driver no longer finds the router's `{ kind }` and decodes the response by its
status: a rendered `413` reads as `Handled(PayloadTooLarge(message))`, its
`message` the body's `error` field if it has one. A `405` keeps its `Allow`, so it
still reads as `Rejected(MethodNotAllowed)`, and a rendering the router refused
(another status) reads as the default rejection. `Wire` is legal **only** as a
service-address argument in a `system`-tier case. At `unit` there is no wire to
be raw about (`bynk.test.wire_needs_system`). It drives an http body or path
segment only: on a queue, cron, `on call` or event address it is
`bynk.test.wire_http_only`, and a queue message is passed as a typed value. No refined value is ever built
from it: the router validates the raw string, which is the whole point.

### Acting with an envelope {#acting-with-an-envelope}

On a route whose `Signature` actor declares an [envelope](/reference/actors/#envelope), a case gives the envelope in
its `by`, as the record the actor's clauses declare:

```bynk,fragment
case "a push names its branch" {
  let r <- api.POST("/github", Push { branch: "main" }) by PushEvent(GitHubEnvelope { event: "push", delivery: "d1" })
  expect r is Ok("pushed to main")
}
```

When [several handlers share the route](/reference/actors/#handlers-by-envelope), the actor in the `by` names the
handler the case calls, and so the type of its `body` and of `r`. At `unit` and `integration` that handler runs with
the envelope given. At `system` the fields are sent as the headers they name and the Worker chooses, so a case whose
envelope says something else than its actor reaches the handler the *headers* pick: that is how a case sends a
spoofed event.

To leave a header out or send text its type refuses, act as the bare actor and send the headers yourself, at `system`:
`api.POST("/ping", RequestHeaders.of(["X-GitHub-Event: push"])) by GitHub`. `by Nobody`, `by Forged` and
`by Stale` take no envelope.

### Testing the auth seam with `by Nobody`, `by Forged`, `by Stale`, `by Expired`, `by WrongIssuer`, `by WrongAudience`, `by WrongAlgorithm`, `by NoSubject`, `by Revoked`, `by Malformed` and `by Unknown` {#failure-principals}

`by User("bob")` presents a valid, framework-signed credential the real seam
verifies. To test the *rejection* — an unauthenticated request — a `system`-tier
case drives the route as **`by Nobody`**: the request carries no credential, so
the seam refuses it before the handler runs.

```bynk,fragment
case "no credential is rejected at the seam" as system {
  let r <- api.POST("/cart", Item { sku: "widget" }) by Nobody
  expect r is Rejected(Unauthorized)
}
```

A route whose actor is a **`Signature`** (HMAC webhook) actor needs no `by` at
all: the actor has no identity, so at `system` the driver signs every call the
way the actor declares — its `secret`, `header` and `timestamp` — over exactly
the bytes it sends (the serialised JSON of a typed call, the raw string of a
`Wire(…)` call). The Worker's real seam verifies it. The secret is the suite's
[`env`](#env) entry for the actor's `secret`, else a fixed test secret. Below
`system` nothing changes: the handler runs in process and the seam is skipped.

On a route an **`ApiKey`** actor guards, `by Client("acct-7")` at `system` presents a real key:
the harness mints one for the identity into the participant's in-process key store, under the
suite's [`env`](#env) entry for the actor's pepper (else a fixed test pepper), once per identity
per run, so the real seam verifies it. Below `system` the identity is given, as for every actor.
A case that revokes that identity's keys (`revokeAll`, or `revoke` of the one key) then presents
the same key again, so the seam refuses it: that is how a case checks a revoked key is refused on
the next request.

Eleven reserved principals drive the failures. Each yields the same
[`HttpOutcome[T]`](#httpoutcome) as a `Wire` call, with the seam's `401` as
`Rejected(Unauthorized)`:

| Principal | What the `system` driver sends | Legal on |
|---|---|---|
| `by Nobody` | no credential: no `Authorization` header, no session cookie, no API key, or no signature headers | a route with a Bearer, `Oidc`, `SignedCookie`, `ApiKey` or `Signature` actor |
| `by Forged` | on a `Signature` route, a signature made with a secret the seam does not hold; on a Bearer route, a well-formed token (a valid `sub`, a future `exp`) signed with a secret the seam does not hold; on a `SignedCookie` route, a well-formed cookie signed with a key the seam does not hold; on an `Oidc` route, the same, signed by a key the test JWKS does not publish; on an `ApiKey` route, a real key's id with a secret its store does not hold | a route with a `Signature`, Bearer, `SignedCookie`, `Oidc` or `ApiKey` actor |
| `by Stale` | a correct signature, timestamped `tolerance + 60` seconds in the past | a route with a `Signature` actor that declares `timestamp` and `tolerance` |
| `by Expired` | a Bearer or `Oidc` token, or a `SignedCookie` cookie, with a valid `sub`, correctly signed, whose lifetime ended an hour before the test clock; on an `ApiKey` route, a real key minted the actor's `ttl` and an hour before the harness clock | a route with a Bearer, `SignedCookie` or `Oidc` actor, or an `ApiKey` actor with a `ttl` |
| `by WrongIssuer` | an `Oidc` or `Bearer` token correctly signed and unexpired, whose `iss` is not the actor's issuer | a route with an `Oidc` actor, or a single `Bearer` actor that declares an `issuer` |
| `by WrongAudience` | an `Oidc` or `Bearer` token correctly signed and unexpired, whose `aud` is not the actor's audience | a route with an `Oidc` actor, or a single `Bearer` actor that declares an `audience` |
| `by WrongAlgorithm` | two otherwise valid `Oidc` tokens under an algorithm the seam must refuse: one with `alg: none` (no signature), and one `HS256`-signed with the JWKS public key as the HMAC secret (algorithm confusion) | a route with an `Oidc` actor |
| `by NoSubject` | two correctly signed, unexpired `Oidc` tokens with a `sub` the seam must refuse: one empty, one absent | a route with an `Oidc` actor |
| `by Revoked` | a `SignedCookie` cookie correctly signed and unexpired, for a session that was issued and then revoked in the actor's session agent (`revokeAll`); on an `ApiKey` route, a key minted and then revoked (`revoke`) | a route with a single `SignedCookie` actor declared with `sessions = true`, or a single `ApiKey` actor |
| `by Malformed` | a key with the actor's prefix and a bad checksum, which the seam refuses before any lookup | a route with an `ApiKey` actor |
| `by Unknown` | two well-formed keys that were never minted: a key number its store never held, and a handle no store holds (on an actor sum, the first) | a route with an `ApiKey` actor |

On an `ApiKey` route the driver also counts the key store's comparisons, and fails the case unless
the seam did the work its contract says: none for `by Malformed`, one against a fixed dummy hash for
each `by Unknown` key and for `by Revoked` (revoking deletes the record), and one against the record
for `by Forged` and `by Expired` (expiry is checked after the compare). So "an unknown key costs the
same as a wrong one" is pinned by every run, not by timing. `Malformed`, `Unknown`, `Forged`,
`Revoked` and `Expired` get byte-identical responses.

An `ApiKey` key's expiry and last use are stamped by `mint` with the program's `Clock`, so at
`system` they follow the harness clock: `advance Clock by 91.days` expires a key whose actor has
`ttl = 90.days`, and `advance Clock by 1.hour` lets the next admission record its use again. (A JWT
`exp` or a `Signature` tolerance stays on wall-clock time, as below.)

On an [actor sum](/book/guides/actors/multiple-callers/) a bad credential is presented to
one member's seam, so the principal names the member in parentheses:
`by Forged(Browser)`, `by Expired(Machine)`, `by Stale(Hook)`. The name is a bare member
of the handler's `by` sum, resolved against it and never evaluated (an actor's identity is a
value, `by Browser("ada")`; a bad credential carries none). Each member is tested with the
credential its own scheme checks: a `SignedCookie` member gets a forged or expired session
cookie, a Bearer or `Oidc` member a forged or expired token, a `Signature` member a forged
or stale signature, and an `ApiKey` member a malformed, unknown, forged or (with a `ttl`)
expired key of its own prefix: `by Malformed(Client)`. A sum is not driven `by Revoked` at an
`ApiKey` member. On a sum, the driver does not count the key store's comparisons; the
[seam's contract](/reference/actors/#api-keys-in-an-actor-sum) is pinned by the compiler's own
tests. A member whose seam cannot refuse the credential (`by Stale(Browser)`)
is refused with the principal's own error, and a name that is not a member is
`bynk.test.principal_identity_mismatch`.

Without a name, `by Forged`, `by Expired`, `by Stale`, `by Revoked`, `by Malformed` or `by Unknown` still reaches the one
member that can refuse it, whatever its scheme, when there is exactly one (`by Expired` on
`Browser | Hook` presents the expired cookie to `Browser`). When more than one member could
refuse it, the principal must name one (`bynk.test.bad_principal_needs_arm`). A sum that admits
`Visitor` (`by who: Processor | Visitor`) never answers `401`: a request with a missing or bad
credential resolves as `Visitor`. So none of them is legal there. `by WrongIssuer`,
`by WrongAudience`, `by WrongAlgorithm` and `by NoSubject` are not offered on a sum: they take
no member name and reach the sum's `Oidc` member.

All eleven are `system`-tier only: below it the seam is skipped and the identity
is given, so there is no credential to forge (`bynk.test.forged_needs_system`).
`by Expired` on any other route is `bynk.test.expired_needs_bearer_route`, and
`by WrongIssuer`, `by WrongAudience`, `by WrongAlgorithm` or `by NoSubject` on a
route with no `Oidc` actor is `bynk.test.wrong_issuer_needs_oidc_route`,
`bynk.test.wrong_audience_needs_oidc_route`,
`bynk.test.wrong_algorithm_needs_oidc_route` or
`bynk.test.no_subject_needs_oidc_route`. `by Revoked` on a route without a `sessions = true`
`SignedCookie` actor or an `ApiKey` actor is `bynk.test.revoked_needs_sessions_route`. `by Malformed` or `by Unknown`
on a route without an `ApiKey` actor is `bynk.test.key_principal_needs_api_key_route`, and
`by Expired` on an `ApiKey` route whose actor has no `ttl` is `bynk.test.expired_needs_bearer_route`,
since its keys do not expire.

```bynk,fragment
case "unsigned, forged and stale notices are refused" as system {
  let n = Notice { id: "evt_1", event: "payment.captured" }
  let none <- webhooks.POST("/webhooks/processor", n) by Nobody
  let forged <- webhooks.POST("/webhooks/processor", n) by Forged
  let stale <- webhooks.POST("/webhooks/processor", n) by Stale
  expect none is Rejected(Unauthorized)
  expect forged is Rejected(Unauthorized)
  expect stale is Rejected(Unauthorized)
}
```

They name no actor and present no identity (`by Nobody(...)` is an error).
They are meaningful only at `system`, where the real seam exists:
`bynk.test.credential_needs_system` for `Nobody`, `bynk.test.forged_needs_system`
for `Forged` and `Stale`. `Forged` on a route with no `Signature`, Bearer or `Oidc`
actor, or `Stale` on one with no `Signature` actor, is `bynk.test.forged_needs_signature_route`, and `Stale` on an actor with
no `timestamp` and `tolerance` is `bynk.test.stale_needs_timestamp`.

#### An `Oidc` route: the driver is the issuer {#oidc-issuer}

A route an [`Oidc` actor](/reference/actors/#reading-claims) guards needs no
fake issuer of your own. At `system` the driver generates a key pair for the
test process, answers the Worker's JWKS fetch for the actor's `jwks` URL with it,
and mints the token a call presents: `by Workload("wid", TokenClaims.of([…]))`
sends a valid one (`iss` and `aud` the actor's, `sub` `"wid"`, the claim lines as
string claims), and the failure principals above send the tokens the seam must
refuse. The Worker is the unmodified emitted one: the key pair, the JWKS answer
and the minting exist only in the test module, and nothing in the deployed
Worker trusts them. Other requests, including any other `fetch` the code makes,
go to the real network.

```bynk,fragment
suite ci.release as system {
	case "a trusted workflow's token is admitted" {
		let r <- api.POST(
			"/release",
			Release { tag: "v1" }
		) by Workload("wid", TokenClaims.of(["repository: acme/money"]))
		expect r is Ok(_)
	}

	case "tokens the seam must refuse are refused" {
		let forged <- api.POST("/release", Release { tag: "v1" }) by Forged
		let expired <- api.POST("/release", Release { tag: "v1" }) by Expired
		let wrongIss <- api.POST("/release", Release { tag: "v1" }) by WrongIssuer
		let wrongAud <- api.POST("/release", Release { tag: "v1" }) by WrongAudience
		expect forged is Rejected(Unauthorized)
		expect expired is Rejected(Unauthorized)
		expect wrongIss is Rejected(Unauthorized)
		expect wrongAud is Rejected(Unauthorized)
	}

	case "algorithm confusion and an unusable subject are refused" {
		// `alg: none` and an HS256 token keyed with the JWKS public key
		let alg <- api.POST("/release", Release { tag: "v1" }) by WrongAlgorithm
		// an empty `sub` and a missing `sub`, even when the identity type is refined
		let sub <- api.POST("/release", Release { tag: "v1" }) by NoSubject
		expect alg is Rejected(Unauthorized)
		expect sub is Rejected(Unauthorized)
	}
}
```

`by WrongAlgorithm` and `by NoSubject` each present two tokens, one after the
other, and the call reads the first outcome that is *not* the seam's refusal, or
the refusal when every token was refused. So one `expect … is
Rejected(Unauthorized)` fails if the seam admits any of them, and the failing
outcome is the one the seam gave. The tokens are otherwise valid (`iss`, `aud`,
`exp` and the signature are all right), so only the algorithm, or the `sub`, is
at fault. The seam refuses a missing or empty `sub` before the handler runs, so
the identity type's refinement (`String where NonEmpty`, say) is never asked
about it.

If the actor declares [`trustFrom`](/reference/actors/#trust-roots-from-the-environment)
and the suite's [`env`](#env) sets that variable, the driver mints for, and
answers the JWKS URL of, the roots the variable names, exactly as the seam reads
them. A malformed value fails the case, as the seam refuses every request.

The key is ES256 (the seam accepts RS256 as well; its RS256 path is covered by
the compiler's own tests). Against a [remote target](/reference/testing/)
the deployed Worker fetches its own JWKS, which the driver cannot answer, so a
call that mints an `Oidc` token fails with a message saying so; `by Nobody` still
works there.

### Testing a pass-through route — a stub of `exchange` {#pass-through}

A [pass-through route](/reference/http/#pass-through-routes) (`on ANY`) is addressed by the
method the client sends, then the pattern and its parameters, as any route is:
`proxy.GET("/blog/*path", "/posts/x")`. Any of the seven methods it forwards works, `HEAD` and
`OPTIONS` among them, which address only an `ANY` route (`bynk.test.service_bad_address` on
an ordinary one, where the router answers them itself). The handler's `request` is built from
the method and what the case gives after the route's own parameters, in any order and each at
most once: a [`RequestHeaders`](#request-headers), which may hold a `cookie` or `authorization`
so a case can show they are never sent on, a [`RequestQuery`](#request-query) and a
`Stream[Bytes]` body (not on `GET` or `HEAD`). The client's address is read from a
`cf-connecting-ip` header, as on Workers. The result is the handler's `PassThrough`.

An `Upstream` instance in a suite runs the real `forward`, its path and origin checks
included, and only the network step beneath them is the suite's: the instance's `exchange`.
Stub it for what the upstream answers, with `Forwarded.of(status, headerLines, body)`, and
observe it for what the policy sent, an `UpstreamRequest` named `sent`:

```bynk,ignore
suite demo {
  consumes bynk { Forwarded, PassThrough, UpstreamRequest }

  case "no inbound cookie is sent" {
    stub Pages.exchange(_) returns Ok(Forwarded.of(200, ["content-type: text/html"], Stream.of([Bytes.fromUtf8("<h1>hi</h1>")])))
    let r <- proxy.GET("/blog/*path", "/posts/x", RequestHeaders.of(["cookie: session=s1"])) by Visitor
    expect r is Forward(_)
    expect Pages.exchange called once with sent.url == "https://upstream.example/posts/x" && sent.headers.get("cookie") == None
  }

  case "a dot segment is never sent" {
    stub Pages.exchange(_) returns Ok(Forwarded.of(200, [], Stream.of([Bytes.fromUtf8("x")])))
    let r <- proxy.GET("/blog/*path", "/a/%252e%252e%252fadmin") by Visitor
    expect Pages.exchange called 0 times
  }
}
```

An unstubbed `exchange` faults: a test never reaches an upstream. Stub `forward` instead
(`stub Pages.forward(_, _) returns Err(Timeout)`) to test only the handler's own branches; that
replaces the policy too, so such a case says nothing about it. A `system` case can't address a
pass-through route (`bynk.test.pass_through_system_address`): the deployed Worker has no
upstream to reach.

### Testing the wrong method — the `405` fall-through {#wrong-method}

Address an **existing path with a method it declares no handler for** to test the
router's method fall-through. The path must be a declared route (a genuinely
unknown path is still `bynk.test.service_unknown_route`); the wrong method drives
the `405`:

```bynk,fragment
case "DELETE is not allowed on /cart" as system {
  let r <- api.DELETE("/cart")           // /cart is declared for POST, not DELETE
  expect r is Rejected(MethodNotAllowed)
}
```

No handler runs, so the call takes no arguments and no `by` clause. Like the
other boundary refusals it yields an [`HttpOutcome`](#httpoutcome), over `()`
because no handler's result is involved: a `405` is
`Rejected(MethodNotAllowed)`.

## `expect` {#expect}

`expect <bool-predicate>` checks a predicate. It exists in both statement form (a
line in a `case` body) and expression form (e.g. inside a `match` arm). The
predicate must be `Bool` (`bynk.expect.not_bool`), and `expect` is valid **only**
inside a `case` (`bynk.expect.outside_case`). It is the **same predicate surface**
as `invariant`/`ensures` — `is`, `implies`, the operators, pure methods — so it pairs naturally with `is`: `expect r is
Ok(_)`. When the predicate is a top-level comparison (`==`, `!=`, `<`, `<=`, `>`,
`>=`), a failure reports the predicate and its **expected-vs-actual** operands, not
just a location.

A failed case's report hangs at one level under its `✗`: the predicate, the
operands (`expected:` and `actual:`), what a subject `was`, the `file:line:col`
(`at`) and, for a failing `property`, its counterexample and reproduce lines all
start in the same column, and the lines a block inside the report holds (the
leaves under `none held:`, or the entries under a case's `logs:`) are indented one
level further. (The cases sit under their suite's heading, so in a run the `✗` is
at two spaces and the lines under it at four; the examples below leave the heading
out.) `--format json` carries the message as it was built, without the human
print's extra indent.

A failed `is` reports the value it tested. When the subject is a name or a field
path, the failure adds `<subject> was <value>`, so the case that fails says what
it got:

```text
✗ is reports actual
  expect r is Ok(_)
  r was Err("not a number: x")
  at tests/t.test.bynk:4:12
```

An `expect false` that is a whole `match` arm, as in `_ => expect false`, names the
arm and shows the value that was matched, when that is a name or a field path:

```text
✗ the greeting names the visitor
  expect false (in the `_` arm of `match r`)
  r was NotFound
  at tests/web.test.bynk:7:10
```

The value is shown as Bynk writes it (`Err("…")`, `Circle(radius: 5)`, a record as
`{ order: "o1", amount: 2500 }`), by the same printer every failure report uses, and only when
the claim fails. A subject
that is not plain data (a function, a stream, a held connection)
shows its type instead (`r was an Option[Stream[Int]]`). A value of a redacted type
(`SigningKey`, `VerifyKey`, `TokenClaims`) shows `<redacted>`. A `Duration` or `Instant` inside the
value prints as a Bynk value (`3.seconds`, `Instant.fromEpochMillis(0)`), as does a
counterexample of a failing `for all` over one, whether it sits directly in the type or in a
list, `Option`, `Result`, record or sum; inside a `Map` or `Set`, or deeper than six named
levels, it prints as its millisecond count. The message cuts a long
value at 2,000 characters and says so; `--format json` carries the whole value as
`actual` ([Machine-readable output](#machine-readable-output---format-json)). A subject that is a
call, or any other expression, reports no value: bind it first (`let r = f(x)`), then
state the claim about `r`.

A failed `&&`, `||` or `implies` names the leaves that failed, so you do not have to
split the claim to find out which part did:

```text
✗ the order is settled
  expect holding == 3 && left + holding == 10
  failed: left + holding == 10
    expected: left + holding == 10
    actual:   7 == 10
  left was 4
  holding was 3
  at tests/orders.test.bynk:12:10
```

A failed `&&` names the first conjunct that failed; a failed `||` reports `none held:`
and every disjunct; a failed `implies` says the antecedent held and names the
consequent that failed. A comparison leaf shows its two sides the way a top-level
comparison does. When a side is a computation (`left + holding`), the names it reads
(`left`, `holding`) follow, each with its value; a side that is only a name (`a == 1`)
adds no such line, since the comparison already shows it. A leaf that is a `Bool` name,
or `name is Pattern`, shows the value of that name.

The report is built only after the claim has failed, and re-reads only names, literals and
arithmetic or comparisons over them. A leaf that calls a function, or divides, is named by
its source alone: it is never run a second time, so its operands are not shown. A predicate
that binds a name with `is` (`expect r is Ok(n) && n > 3`), or whose operands need
statements of their own before they can be read (a `?`), keeps the plain message of
`expect <source>` and no more. `--format json` carries the failed leaves as `failed` and
the names shown above as `operands`, each with its value. The same report shows in a
`property`'s failure, under its shrunk counterexample, cut at twelve lines. An `ensures` or
`requires` clause that is compound names the part that failed
([Contracts](#contracts)); an agent `invariant` does not (see there).

The predicate is **pure**: it states a claim, it does not run anything. A call that
has an effect, such as a capability operation or a service call, is refused
inside it (`bynk.expect.impure_predicate`), even when it is held in a list or
returned by a lambda, because it would run when the claim is checked and be
recorded as if the unit under test had made it. Run the call first and state the
claim about its result:

```bynk,fragment
expect [Logger.log("x")].length() == 1   // ✗ bynk.expect.impure_predicate
let r <- authorise.call(100)
expect r is Ok(_)                         // ✓
```

The rule reads the predicate, not what runs: a lambda that would make such a call
is refused even if nothing applies it (`[() => Logger.log("x")].length() == 1`).
`expect`'s own forms are the exceptions: a [fault claim](#faults) runs its call,
and an [observation](#observation) or `trace(Cap.op)` reads the calls already
recorded.

### Names an `is` binds stay bound {#expect-is-bindings}

A statement-form `expect … is P(x)` keeps the names `P` binds for the rest of the
enclosing block (the case body, or the `if` or `match` arm body the statement sits
in). A failed `expect` ends the case, so nothing after it runs unless the predicate
held:

```bynk,fragment
let r <- api.GET("/hello") by Visitor
expect r is Ok(greeting)
expect greeting.startsWith("Hello")
```

The older staircase, `match r { Ok(greeting) => …, _ => expect false }`, still works,
and a failed `_ => expect false` arm [reports the value it matched](#expect).

- The whole predicate holding is what binds: `expect r is Ok(a) && o is Some(b)`
  binds `a` and `b`. An or-pattern, `expect s is Circle(k) | Square(k)`, binds what
  every alternative binds. A predicate that does not prove the test (`||`, `!`)
  binds nothing, as in an `if`.
- Only names directly inside the pattern bind (`Ok(code)`, `Some(n)`, a record's
  fields, an or-pattern's shared names), as in an `if`. A nested sub-pattern's names
  (`Rejected(RefinementViolation(d))`) do not: use a `match` for that shape.
- A bound name that shadows an existing one is renamed in the output the way a
  re-`let` is, and reads as the new binding afterwards.
- An `expect` used as an expression (inside a `match` arm's expression, a lambda)
  binds nothing beyond itself.
- A `property` body binds nothing across its claims: it evaluates them once per
  input, and a binding that carried on would complicate the shrunk report.

### `?` in a case {#question-in-case}

A `case` body returns no `Result`, so `?` has nowhere to propagate to. Instead,
`?` **fails the case**: on a `Result`, when the operand is `Err`, whatever its error
type; on an `Option`, when it is `None`. On `Ok` or `Some` it yields the value. The
failure reports the `?` expression, what the operand was and the `?`'s
`file:line:col`, as a failed `expect` does; an `Err` shows its error value (a string as itself, anything else as Bynk writes it), and
a `None` reports `the operand was None`.

```bynk,fragment
case "an order round-trips" {
  let o = Order.from(draft)?            // Result[Order, OrderError]
  let saved <- place.call(o)
  let id = saved?                       // Result[OrderId, PlaceError]
  let line = o.lines.first()?           // Option[Line]
  expect line.qty > 0
}
```

```text
✗ an order round-trips
  saved?
  the operand was Err: OutOfStock(sku: "w", left: 0)
  at tests/orders.test.bynk:4:12
```

This holds anywhere in the case, including inside `if` and `match` arms, and in a
`property` body, where it fails the property for that input and the shrinker treats
it as it treats a failed `expect`. Two things keep their ordinary meaning: a `?`
inside a **lambda** returns from the lambda, by the lambda's own return type, and a
`?` in a suite's **helper `fn`** follows that function's return type.

### Claiming a fault — `expect <call> faults` {#faults}

A **fault** is not a value. A capability that fails (a [`stub … fails`](#stub), or a
real provider's failure) and an invariant violation both *throw*: the fault
propagates out of the handler, and out of the case, failing it before its next
`expect` runs. A fault is untyped, and no caller can handle it, so it never
surfaces as an `Err`. To test that a call faults, claim it:

```bynk,fragment
case "a store fault faults the quote" {
  stub Kv.get(_) fails
  expect Prices(Val[AcctId]).quote("GBP") faults
}
```

`expect <call> faults` awaits the call and holds when it **throws**. When the call
returns instead, the case fails with `the call returned without faulting`. Any
fault satisfies the claim, whatever raised it; a failed `expect` inside the call is
the case failing, not the call faulting, and propagates as usual.

- **The subject is the call itself**, an `Effect[_]`, not a value bound from it.
  `let r <- svc.call()` has already run the call, so `expect r faults` is
  `bynk.expect.faults_not_effect`.
- **The claim is a test's observation, not a handler.** It exists only in a `case`
  (`bynk.expect.outside_case`); production code still cannot catch a fault.
- **It needs an in-process call.** At `system` a fault reaches the case as an error
  response from the deployed Worker, never a throw, so a `system`-tier case cannot
  claim one (`bynk.test.faults_needs_in_process`); assert the response instead.
  The Worker answers a fault with a `500` that carries no `error` payload, which
  the driver decodes as `ServerError("")`, so `expect r is ServerError(_)` is the
  closest assertion. It cannot tell a fault from a handler that returns
  `ServerError(...)` on purpose (even an empty message is a legal return): at
  `system`, the response is all there is to observe.
- **It takes a call-site `by` clause** between the call and `faults`, as `let r <-`
  does, so a handler that reads a caller identity can be claimed against:

  ```bynk,fragment
  case "a store fault faults bob's order" {
    stub Kv.put(_, _) fails
    expect api.POST("/orders", Order { sku: "w" }) by User("bob") faults
  }
  ```

  The principal is checked against the addressed handler exactly as an effect-let's
  is, so leaving it off a handler that needs an identity is still
  `bynk.test.principal_required`. `by Nobody` is the exception: it exercises the
  `system`-tier auth seam, where no fault can be claimed, so a fault claim driven
  `by Nobody` is `bynk.test.faults_needs_in_process` at any tier; assert its
  `Rejected(Unauthorized)` response with `let r <- … by Nobody` instead.

A [sequenced stub](#sequenced-stub--returns-each) makes a fault and a later success
observable in one case:

```bynk,fragment
case "the store recovers" {
  stub Kv.get(_) returns each [fails, Some(row)]
  expect Prices(Val[AcctId]).quote("GBP") faults    // the first call faults
  let r <- Prices(Val[AcctId]).quote("GBP")          // the second returns
  expect r is Ok(_)
}
```

### Claiming a refused commit — `expect <call> violates <name>` {#violates}

`expect <call> faults` holds for any fault, so a case meant to prove that
`paid_has_payment_ref` refuses a bad state also passes when a stub fails or a
different invariant refuses the commit. `violates` names what refused it:

```bynk,fragment
case "an unpaid order can't become paid without a reference" {
  expect Order(Val[OrderId]).markPaid() violates paid_has_payment_ref
}

case "a paid order can't go back" {
  do Order(o).pay(ref)
  expect Order(o).reopen() violates paid_is_terminal
}
```

The claim awaits the call and holds only when the commit was refused by the named
[invariant or transition](/reference/agent-invariants/) of an agent the suite reaches.
It fails with what happened instead:

| What happened | The failure says |
|---|---|
| The call returned | `the call returned without faulting` |
| Another fault | `the call faulted, but not with a refusal: <kind>` |
| Another declaration refused the commit | `the commit was refused by invariant few_lines, not paid_has_payment_ref` |

- **The name is one declaration.** An invariant or a transition is named by its own
  name. A `@unique` constraint is named by its field and key: `violates customers.email`
  for `store customers: Map[…] @unique(by: email)`. An unknown name is
  `bynk.expect.unknown_invariant`, which lists the reachable names. When several
  declarations would refuse the commit at once, the runtime reports the first in
  declaration order, and the claim matches that one.
- **Two agents with one name need the agent.** If two agents the suite reaches declare
  the same name, write `Agent.name`; the bare name is `bynk.expect.ambiguous_invariant`.
- **It needs an in-process call**, as `faults` does: at `system` a refused commit is a
  `500` with no payload, so a `system`-tier case cannot claim one
  (`bynk.test.violates_needs_in_process`).
- **It takes a call-site `by` clause** between the call and `violates`, as `faults` does.

#### Claiming a refused precondition {#violates-requires}

`violates` also names a **function's `requires` clause**. The call may be pure: it
needs no `Effect[_]`, because a refused precondition is a fault of the function itself.

```bynk,fragment
case "a negative charge is refused" {
  expect fakeCharge("o1", -1) violates a_charge_is_positive
}

case "a precondition breached deeper in the chain" {
  expect api.checkout("o1", -1) violates fakeCharge.a_charge_is_positive
}
```

- **A bare name** resolves first against the `requires` clauses of the function the
  case calls directly, then against the agents the suite reaches. A name matching
  both is `bynk.expect.ambiguous_invariant`; qualify it.
- **A qualified `fn.clause`** names a precondition breached deeper in the call chain,
  in any free function the suite reaches.
- **Matching uses structured fields** on the fault (kind, function, clause), not the
  message text, so rewording a message never changes a claim.
- **An `ensures` clause cannot be claimed**: it is a postcondition, a defect in the
  function rather than a refused call (`bynk.expect.postcondition_not_claimable`);
  the help points to `requires`.
- A name nothing can raise stays `bynk.expect.unknown_invariant`.
- Only free-function `requires` clauses are enforced today; a method's `requires`
  is not yet checked at run time, so it cannot be claimed.
- `bynk test --mutate` kills a weakened `requires` (`>` to `>=`) when a case claims it.

### Snapshotting a value — `expect <value> matches snapshot "<name>"` {#snapshots}

Asserting a large structured value field by field is unreviewable when it is big and
rots when its shape grows. A **snapshot** compares the whole value instead: `expect
v matches snapshot "name"` encodes `v` the way `Json.encode` does and compares that
JSON with the snapshot stored for the case.

```bynk,fragment
case "an issues delivery reads whole" {
  let r = read("{\"id\":\"d-1\",\"action\":{\"kind\":\"Opened\"}}")
  expect r matches snapshot "issues opened"
}
```

- **The value need only be `Codable`**, not a `Bool`: the domain `Json.encode`
  accepts (`bynk.test.snapshot_not_codable` otherwise). `Option`s and sums are in
  their tagged form, and an `Err` is a value like any other. A value that
  mentions an instant or a random id is not stable; stub `Clock` and `Random`
  (already deterministic under test) so it is.
- **A page is snapshotted as text.** `Html` and `Href` are not `Codable` (typed HTML, experimental
  behind `bynk.html.typed`), so `expect page matches snapshot "home"` on one is
  `bynk.test.snapshot_not_codable`, with a note that says so. Snapshot its markup instead:
  `expect page.toString() matches snapshot "home"`. A short page is as easily pinned with
  `expect page.toString() == "…"`, or `contains` for one part of it. There is no structural
  assertion, because the output is deterministic text and the runtime holds no HTML parser.
- **The name is a string literal**, unique within its case
  (`bynk.test.snapshot_name_not_literal`, `bynk.test.snapshot_duplicate_name`), so
  the compiler knows every snapshot a suite takes. `matches` and `snapshot` are
  contextual words: elsewhere they are ordinary names.
- **Snapshots are stored per suite file**, in `snapshots/<suite file>.snap.json`
  under the project root (the file's path from the project root, without `.bynk`,
  so `tests/hooks.bynk` has `snapshots/tests/hooks.snap.json`). The file is one
  JSON object keyed by case name, then snapshot name; keys are sorted at every
  level and the text is indented two spaces, so a change is a readable diff. The
  files are ordinary text, reviewed in the pull request like code.
- **The compiler inlines the stored file into the test module**, so the harness
  reads nothing at test time. Only `bynk test --update-snapshots` writes, from the
  driver, never from the emitted test.

The outcomes, by run:

| State | `bynk test` | `bynk test --update-snapshots` |
|---|---|---|
| The value equals the stored snapshot | passes | nothing changes |
| The value differs | fails, showing a line diff (`-` stored, `+` actual) | the file is updated, and counted *updated* |
| No snapshot is stored | **fails** — never passes silently, so CI cannot pass an unreviewed snapshot | the snapshot is written, and counted *written* |
| A stored snapshot no case takes any more (**obsolete**) | passes, and is counted *obsolete* | it is deleted |

An obsolete snapshot is one whose case or name is gone from the suite, or whose
whole suite file no longer takes a snapshot. The run reports the **written**,
**updated** and **obsolete** counts in every output format: a `snapshots:` line in
`rich`, a `snapshots` object `{ "written", "updated", "obsolete" }` on the
[JSON document](#machine-readable-output---format-json) and on the NDJSON
`run-end`. They are absent for a project with no snapshot. With `--case` or
`--suite`, only the snapshots of the cases that ran are compared or updated, and
none is obsolete because its case was filtered out.

A snapshot is for a case in a unit-tier suite. It is refused in a `property`
(`bynk.test.snapshot_in_property`: the body runs for many inputs) and in a
`system`-tier case or an integration or system suite
(`bynk.test.snapshot_needs_unit_suite`). `--update-snapshots` is refused with
`--against`, `--smoke`, `--coverage`, `--inspect` and `--no-run`: a snapshot is
recorded from an in-process run of the project's own suites.

## Tiers — the `as <tier>` clause {#tiers-the-as-tier-clause}

A `case` runs at one of three **tiers**, declared with an `as <tier>` clause in its
header. The three names are the testing pyramid — `unit`, `integration`, `system` —
and a tier is **one body promoted, not a distinct kind of test**:

| Tier | Collaborators | Wire crossed? |
|------|---------------|---------------|
| `unit` (default, elided) | in process; a seam may be stubbed with `stub` | no |
| `integration` | real, **within one context** | no |
| `system` | contexts stood up as the Workers they deploy as | **yes** — the real serialise → JSON → deserialise edge |

```bynk,ignore
suite money {
  case "never negative"                   { … }  // as unit, by default
  case "used in a payment" as integration { … }  // real collaborators, one context, no wire
  case "checkout end to end" as system    { … }  // contexts wired across the real edge
}
```

A consumed adapter's capability is a seam at the `unit` tier: with no `stub`, it
has no provider. At the `integration` tier the adapter's real binding runs, and the
binding's own `given` capabilities take the tier's doubles, and any `stub` the case
puts on one the target also reaches. At the `system` tier the deployed Worker builds
the binding, as it does in production.

A `suite` may target an **adapter**. The binding is the unit under test, so it runs
at every tier. A case calls the adapter's capabilities directly
(`let s <- Greeter.hello("ann")`), and the binding's `given` capabilities take their
doubles and stubs as above.
An [observation](#observation) works there as it does on a context: `expect Secrets.get called once
with name == "GREETING"` checks the call the binding made to a platform capability it consumes, and
`Greeter.hello called once` the adapter's own.

`unit` is the default and is **never written**. `as` also sits on the **`suite`**
header, setting a default every `case` inherits and may override (case wins):

```bynk,ignore
suite checkout as integration {          // every case defaults to integration…
  case "small order authorises"       { … }  // as integration (inherited)
  case "a unit-level edge"    as unit { … }  // case overrides the suite default
}
```

A case's effective tier is `case.tier ?? suite.tier ?? unit`. Between `unit` and
`integration`, promotion changes **only** the header, and the body is identical.

- **`system` is a suite of its own.** A `system` case runs against deployed
  Workers and addresses a service by its context path (`shop.orders.place(…)`),
  not `place.call(…)`, so a `system` suite holds `system` cases only. Mixing
  tiers in one suite is `bynk.tier.mixed_system_suite`.
- **Crossing a context needs `system`, or a stub.** Below `system` a case runs
  in-process: no consumed context is stood up. A `unit` or `integration` case, or
  a `property` (always in-process), that reaches another context's service,
  directly or through a service or agent handler that calls one, is
  `bynk.tier.cross_context_needs_system` for each such service it does not
  [`stub`](#stub-services); a stubbed service is answered by its double, so the
  case compiles and runs in-process.
- **Participants are inferred**, not listed: `system` derives its wired
  collaborator set from the unit under test's transitive `consumes` graph. There
  is no `wires` clause.
- **`system` needs a serialisation edge**: a `system` suite must cross a real
  serialise → JSON → deserialise boundary — either two or more wired contexts, **or**
  a single target that exposes an `http` or `queue` service (its public boundary,
  or the platform's serialisation of a message). A target with neither is
  `bynk.tier.system_needs_wire`. A `cron`-only target doesn't qualify, but a
  `system` case may address a `cron` service in a target that does
  ([Cron and queue at `system`](#cron-queue-system)). `integration` carries no
  such rule — it is real collaborators within one context, no wire.
- Tiers are **`case`-only**: a `property` generates and does not promote, so a
  suite-level `as` binds its `case` members only, and a `property` header has no
  place for an `as` (it does not parse).
- The **agent-state lifecycle is fixed across tiers**: the unit under test is
  always a real in-memory instance, keyed normally, fresh per case; only its
  collaborators' realness and whether sends cross a serialisation boundary change.

See [Test tiers](/book/guides/testing/integration/) for the full guide, and
[`bynk.tier.*` errors](/reference/diagnostics/#test-tiers).

## `stub` — per-seam test doubles {#stub}

`as <tier>` sets the *default* provision of every seam; a **`stub`** clause
overrides *one* method's provision under test — an explicit call pattern on the
left, a value or `fails` on the right, **never a computed body**:

```bynk,fragment
suite pricing {
	stub Rates.lookup("GBP") returns 1.25  // suite-scoped: applies to every case

	stub Rates.lookup(_) returns 1.0  // fallback; first matching clause wins

	case "a store fault faults the quote" {
		stub Kv.get(_) fails  // case-scoped: overrides for this case
		expect Prices(Val[AcctId]).quote("GBP") faults
	}
}
```

This substitutes a consumed seam of the unit under test — the third of the seam
triad: `consumes` *declares* a seam, `given` *requires* it, and `stub`
*substitutes* it under test.

A [generic operation](/reference/capabilities/#generic-operations) is stubbed at a
type argument, written as at a call site: `stub Idempotency.dedup[Int](_) returns
Some(7)`. The clause is typed against the operation with the type argument
substituted, and it answers only calls made at that type argument, so
`dedup[Int]` and `dedup[String]` carry separate stubs. The test build passes the
call's type arguments as a trailing marker argument that the real binding
ignores; the code the compiler emits for a production build is unchanged.

- **The left is `Cap.method(<pattern>, …)`** — the capability, the method, and an
  **argument pattern** per parameter. A pattern is the [one predicate
  surface](/reference/testing/#expect): a literal (`"GBP"`, `1000`), `_`
  (any), or an `is` narrowing. Clauses for the same method are tried **top to
  bottom, first match wins**, so put specific before fallback.
- **The right is `returns <value>` or `fails`** — a *value* or a *fault*. An `Err`
  is an in-band outcome: stub it with `returns Err(…)` and assert it with `expect r
  is Err(_)`. `fails` injects a capability *fault*: the operation throws, as a real
  provider's failure would, and the fault propagates out of the handler and out of
  the case unless the case [claims it with `faults`](#faults). It is never a
  block: a double that needs logic is the signal to promote the tier.
- **`stub` targets a capability or a consumed context's service.** An agent's
  realness is the tier's job, not a provider's, so an agent is never stubbed.
  A `stub` accepts exactly the seams `expect … called` observes: a capability the
  context declares, or names in a `consumes` list (`consumes bynk { Random }`).
  Overriding any other is `bynk.stub.not_a_seam`, including a platform capability
  the context consumes without naming, and a capability only a consumed adapter's
  own provider is `given` (a `Fetch` behind a gateway adapter): at `unit` the
  adapter is one seam, so stub its own capability, or test the adapter in its own
  suite (`suite shop.gateway`). At `integration` the adapter's binding runs, and a
  `stub` of a capability its provider is `given` reaches the binding. A call to
  an adapter's capability that no case stubs fails with `bynk: Cap.op is not
  stubbed, and the capability has no provider in this test`, whether or not
  another case stubs it. Naming an operation the capability does not declare
  (or a service the context does not declare) is `bynk.stub.unknown_op`; a
  `returns` value whose type disagrees with the operation's result type is
  `bynk.stub.rhs_type`. A service is stubbed in the next section.
- **`stub` is in-process only.** A `stub` overrides a seam at `unit` and
  `integration`. At `system` each context runs as the Worker it deploys as and
  builds its own providers, so a `stub` there is `bynk.stub.at_system`.
- **Precedence:** case `stub` > suite `stub` > the tier default, **per
  operation**. A case-scoped clause applies to its own case only. An operation
  no clause covers (for this case) reaches the tier default, so stubbing
  `Kv.get` leaves `Kv.put` working.

Bare [observation](#observation) needs **no `stub`** — the recording proxy
records calls at the seam regardless. You reach for `stub` only when the case
depends on a collaborator's *return*.

### Stubbing a consumed service {#stub-services}

A context the unit `consumes` is a seam for its **services**. `stub` substitutes a
service at `unit` and `integration`, so a handler that calls another context can
be tested without deploying it:

```bynk,fragment
suite shop.orders {
	consumes shop.pay { Receipt }

	case "an order is placed when payment succeeds" {
		stub Stock.reserve(_) returns Ok(())
		stub Pay.authorise(_) returns Ok(Receipt { id: "r1" })
		let r <- placeOrder.call("widget", 100)
		expect r is Ok(_)
		expect Pay.authorise called once
	}
}
```

- **The left names the service through the consuming file's name for the
  context:** `Pay.authorise(<pattern>, …)` when it is consumed `as Pay`,
  `shop.pay.authorise(…)` otherwise. The argument patterns are a capability's, and
  the right side is typed against the service's declared return type, so a
  contract change breaks the stub at compile time.
- **`returns`, `returns each`, `fails`, `after` and `never` mean what they mean for
  a capability.** `fails` is a fault in the call, and `returns Err(…)` is the
  service's in-band failure.
- **A stub makes the call legal; an unstubbed one is still refused.**
  `bynk.tier.cross_context_needs_system` is reported only for the services a case
  reaches without a stub, naming each, so a case cannot run a real cross-context
  call in-process by accident.
- **Observation works on services:** `expect Pay.authorise called once`, `never
  called`, `called 2 times`, `with …` and `before …` read the double's recorded
  calls as they read a capability's. The subject is the context's alias (or, with
  none, the last segment of its path).
- A service stub still ends at `system` as a capability's does:
  `bynk.stub.at_system`.
- **At `integration` a stubbed call crosses the wire codecs**. Its
  arguments are encoded and decoded, and so is its result, through the consumed
  context's own codecs, as a real call does. At `unit` the values reach the
  handler directly. A value the wire cannot carry (a `Float` that is `NaN` or
  infinite, say) passes at `unit` and fails the call at `integration`, with the
  codec's error. A bare `Float`, `Int` or other base-typed argument or result crosses
  its codec too. The wire needs the consumed context's `workers` output, which
  `bynk test` builds for a suite that stubs a service at `integration`.
- **A call's failure is stubbed with `rejected`, `faulted` and `unreachable`**,
  the outcomes `<context>.<service>.outcome(args)` hands back as a `CallOutcome`:

  ```bynk,fragment
  suite shop.orders {
  	consumes shop.pay { Receipt }

  	case "a refused payment is undone" {
  		stub Stock.reserve(_) returns Ok(())
  		stub Pay.authorise(_) rejected NotAdmitted
  		let r <- placeOrder.call("widget", 100)
  		expect r is Err(_)
  	}
  }
  ```

  `returns <value>` is `Handled(value)`. `rejected <Refusal>` is `Rejected(<Refusal>)`, for
  one of `TooLarge`, `NotAuthenticated`, `UnsupportedWire`, `NoSuchService`, `NotAdmitted`,
  `StaleContract` or `Undecodable`. `faulted` is `Faulted`, and `unreachable` is
  `Unreachable(None)`. These words belong to a consumed service alone
  (`bynk.stub.outcome_word`; a capability's `stub` faults with `fails`), and are not
  accepted inside `returns each`. A plain call to such a stub, written without
  `.outcome`, faults as a real failed call does.

### Stubbing an agent operation {#stub-agents}

An agent call goes through the agent's own factory, not through `deps`, so nothing else makes an
agent busy or fault on demand at `unit`. `stub <Agent>.<op>(<args>)` with `faulted` or
`unreachable` makes the calls it matches end as that outcome:

```bynk,fragment
suite shop.basket {
	stub Basket.add(_) unreachable  // every call to `add`, whatever the key, is busy

	case "a busy basket is undone" {
		let r <- place.call("a", 2)  // `Basket(id).add.outcome(n)` is `Unreachable(None)`
		expect r is Err("busy")
	}

	case "a faulting basket is undone" {
		stub Basket.add(7) faulted  // case-scoped, and only for the argument `7`
		let r <- place.call("a", 7)
		expect r is Err("faulted")
	}
}
```

- **The address matches every instance.** `stub Basket.add(_)` is about the operation, not a key.
  Argument patterns are the usual ones: `_`, or a value the argument must equal, and the first
  matching clause wins, a case's before the suite's. A call no clause matches runs the real agent,
  as does every operation no clause names.
  A handler's call to its own instance (`Basket`'s `add` calling its sibling) runs the real
  operation, since that call goes to the instance itself, not through the agent's queue.
- **The words:** `unreachable` is what `Basket(id).add.outcome(…)` reports for a busy agent,
  `Unreachable(None)`, and `faulted` is `Faulted`. A plain call to a stubbed operation, written
  without `.outcome`, faults, as a busy or faulting agent would. A `faulted` call is logged once
  as `AgentFaulted <Agent>.<op>`, as a real fault is.
- **There is no `returns <value>`:** a stubbed answer would bypass the agent's state and its
  invariants. Test those through the real agent.
- **Only an agent of the context under test, and only at `unit`.** Another context's agents are
  reached through its services, which [stub](#stub-services) as any service does. An agent stub
  in an `integration` case or suite, which runs the real agent, is refused, as one at `system` is
  (`bynk.stub.at_system`). Both, an agent of another context, and a word other than `faulted` and
  `unreachable`, are `bynk.stub.agent_stub`. An operation the agent does not declare is
  `bynk.stub.unknown_op`.
- **A stub lasts one case.** The agent registries are reset before each case, and the stubs with
  them. A `History[…]` property keeps them across its driven sequences, so a suite-scoped stub
  applies in each.

### Sequenced `stub` — `returns each`

A single value cannot express a collaborator whose successive calls differ — an
advancing clock, a `Kv.get` that returns `None` then `Some`, a network that fails
twice then succeeds. The **return-sequence** form supplies one outcome per call, in
order:

```bynk,fragment
stub Clock.now()  returns each [1000, 2000, 3000]      // three successive successes
stub Kv.get(_)     returns each [None, Some(row)]        // None, then Some…
stub Net.fetch(_)  returns each [fails, fails, ok(resp)] // fails twice, then succeeds
```

- `returns each [<outcome>, …]` — the `each` distinguishes "one outcome per call"
  from a single call that returns a *list value* (`returns [a, b]` still returns the
  two-element list once). Each `<outcome>` is a value (a success), the atom `fails`
  (a fault), or `ok(v)` when a fault and a success value must sit in one sequence.
- **Exhaustion: the last outcome repeats** (steady state). `[fails, fails, ok(resp)]`
  is "fails twice, then succeeds forever"; `[1000, 2000, 3000]` holds at `3000`
  after the third call. A malformed sequence (e.g. empty) is
  `bynk.stub.bad_sequence`.
- A collaborator that must *compute* its next return (a delta-advancing clock, a
  threaded cursor) exceeds a fixed sequence and is a reserved **virtual fixture**, which is planned and
  not yet supported.

### Scripting a TCP connection — `connects` {#stub-connects}

A `stub` of a scoped operation (`Tcp.withConnection`, which runs a closure on a connection) can
script the peer instead of answering the call. The closure then runs on the capability's own provider
(the real `WorkersTcp`), over a socket whose peer is the script, so the closure's framing, buffering
and limits are the production ones:

```bynk,fragment
stub Cache.withConnection(_) connects {
	write "PING\r\n"
	read "+PONG\r\n"
	close
}
```

| Step | The peer |
|---|---|
| `read <String \| Bytes>` | hands the closure a chunk when it reads |
| `write <String \| Bytes>` | expects these bytes next, matched against the written byte stream |
| `reset` | ends the script with a reset connection (`Reset`) |
| `close` | ends it with an orderly end of stream (`Closed`) |
| `hang` | leaves a read pending (`Timeout` once the instance's `@timeout` passes) |

- **`write` matches the byte stream.** Joining or splitting the closure's writes is not a bug: two
  sends that together make the bytes satisfy one `write`, and one send can satisfy two consecutive
  `write` steps. A mismatch fails the case with the offset, the bytes expected and the bytes written.
- **`reset`, `close` and `hang` are terminal.** A step after one is `bynk.stub.step_after_terminal`.
- **A script is a conversation, taken in order, and fails the case when it is misused.** A read after
  the script runs out and a write past its end fail ("the script is exhausted"; it is never a silent
  `close`), as does a write while the script expects a `read` first. A script not fully consumed when
  the closure returns fails too, naming the step left over: an unread `read` or a `write` never made.
- `read` and `write` take a `String` or `Bytes` (`bynk.stub.step_type`). `connects` is accepted at
  `unit` and `integration`, and only on an operation that runs a closure on a scoped resource
  (`bynk.stub.connects_not_scoped`).
- `returns` still works for a case that does not care what the closure does: it answers without
  running it.

### Latency and virtual time — `after`, `never` {#stub-latency}

A stub can take time, to test a [`within`](/reference/capabilities/#within):

```bynk,fragment
stub Pricing.quote(_) returns 7 after 3.seconds   // completes when the clock reaches 3s
stub Pricing.quote(_) never                        // never completes
```

- `returns <value> after <d>`: the call completes once the case's harness clock has
  advanced `d` from the call. `d` is a `Duration` (`bynk.stub.after_type`). `after`
  goes on `returns` only. `never` is a right-hand side of its own.
- A stub with neither resolves at once, as before.
- **The harness clock has a timer queue.** `within` registers its deadline on it, in
  place of the host's `setTimeout`, and so does an `after` stub. `advance Clock by d`
  fires every timer due by then. A module whose target calls `within`, or whose stubs
  take time, runs on this clock; any other keeps the plain counter, byte for byte.
- **Auto-advance.** When an addressed call has not settled after the microtasks have
  run, the harness moves the clock to the earliest timer, but only if every capability
  call in flight is a stub waiting on `after` or `never`. A call into a real provider
  holds the clock back, so a test never times out work that is simply doing I/O.
  `within(2.seconds)` against a stub `after 3.seconds` therefore yields
  `Err(TimedOut { after: 2.seconds })` every time, with no sleeping. **A tie goes to
  the effect:** a stub that completes exactly at the deadline wins.
- **Observing a call never changes the clock.** A call a provider makes to another
  capability, and the call a handler makes, are recorded alike (`expect Rates.rate called
  once` sees a nested call), but only the calls the addressed call makes through its
  capabilities count as in flight, so a case advances the clock the same way with an
  `expect … called` in it as without one.
- **A stall fails the case, it does not hang it.** If the clock cannot move (a call in flight
  is not a stub waiting on `after` or `never`) and nothing else moves either (no timer fires,
  no capability call is issued or settles) for 30 seconds of real time, the case fails
  with the state it was in: how many capability calls are in flight, how many wait on virtual
  time, how many timers are pending, and a hint to look for a non-stub call nested under a
  `within`. A call into a real provider that is only slow (a database starting, a heavy
  query) settles inside that time. The limit applies to the cases that run on virtual time
  (`unit` and `integration` cases whose target calls `within` or whose stubs take time);
  there is no other per-case time limit.
- **Abandoned effects settle at the end of the call**, as detached effects do. An abandoned
  `after` effect completes by moving the clock on; an abandoned `never` is left, since
  nothing will ever finish it. A call that can never complete and has no `within` to
  end it faults the case.
- **Calls are recorded when they are issued,** so `expect Pricing.quote called once`
  sees a call `within` gave up on, and `before` compares issue order.
- **A race ([`race`](/reference/capabilities/#race)) is decided by the same
  stubs.** `stub Prices.get("east", _) returns 1 after 2.seconds` against
  `stub Prices.get("west", _) returns 2 after 1.second` makes the west mirror win. Stubs
  match by argument. **A same-instant tie goes to the receiver:** stubs are scheduled in
  issue order, and the earlier side wins. The loser is recorded and settles at the end of
  the call, like an abandoned `within`. A race between two *contexts* runs at
  `integration`, since stubs replace capabilities only. At `system`, `race` is real time.
- Latency exists where `stub` does: `unit` and `integration`. At `system`, and under
  `bynk test --against`, `within` reads real time; test the timeout path at `unit`.

See [`bynk.stub.*` errors](/reference/diagnostics/#stubs).

## Helper functions in a suite {#helpers}

A suite may declare plain **`fn`s** for its cases and properties to call: a
request builder, a fixture, an expected value. They sit among the suite's other
items, in the fragment form and inside a block `suite x { … }` alike, and are
written like any function:

```bynk,fragment
suite hooks.github

--- Request headers for one GitHub delivery.
fn gh(event: String, delivery: String) -> RequestHeaders {
	RequestHeaders.of(["X-GitHub-Event: \(event)", "X-GitHub-Delivery: \(delivery)"])
}

case "an issue event is recorded" {
	let r <- github.POST("/github", gh("issues", "d-1"), Bytes.fromUtf8("{}")) by GitHub
	expect r is Ok("accepted")
}
```

- **Every tier.** A helper is callable from a `case` or `property` at `unit`,
  `integration` and `system`, from the other helpers of its suite, and in the
  value of a `stub … returns`, such as `stub Fetch.send(_) returns reply(200)`.
- **Test-only.** A helper is checked in the suite's view and emitted into the
  test module alone. The deployable output is the same with or without it, and a
  helper adds nothing to the target's surface. So a helper may use what a test
  body may, such as [`Val[T]`](#val), `RequestHeaders.of`, `RequestQuery.of` and `TokenClaims.of`.
- **Pure, or effectful with `given`.** A helper returns a value. One that returns
  an `Effect` declares the capabilities it uses, as a context function does:
  `fn seed() -> Effect[()] given Stock { … }`. Without `given` it is
  `bynk.suite.fn_effectful`: build the value in the helper and run the effect in
  the `case`. A method (`fn Type.name`) is `bynk.suite.fn_method`. See
  [Effectful helpers](#helpers-effectful).
- **Private to its suite.** Another suite, even one targeting the same unit,
  cannot call it, and may declare a helper of the same name. A suite split across
  files is, as for [`stub`](#stub) and [`env`](#env), one suite per file.
- **No shadowing.** A helper whose name is already in a case's scope (a function,
  type, constant, embed, asset, service or agent of the target or of a commons
  it `uses`) is `bynk.suite.fn_name_clash`. Two helpers of one suite with one
  name are `bynk.suite.duplicate_fn`.
- **Not exported.** A suite's helpers are private to it; to share them across suites,
  put them in a [test-only commons](#test-only-commons).

### Effectful helpers {#helpers-effectful}

Setup that runs effects (create a table, seed rows, open a session) is a helper
that declares `given`:

```bynk,fragment
suite shop.stock

fn freshTable() -> Effect[()] given Stock {
	let _ <- Stock.run("CREATE TABLE items (id TEXT, qty INTEGER)", [])
	Effect.pure(())
}

case "an empty table counts zero" {
	do freshTable()
	let rows <- Stock.select[Counted]("FROM (SELECT count(*) AS n FROM items)", [])
	expect rows == Ok([Counted { n: 0 }])
}
```

- **Where it is called.** From a `case` or `property` body and from another
  helper, which declares the capabilities it passes on, as a context function
  does (`bynk.given.missing_for_call`). Each case calls its setup by name, so the
  dependency is visible where it is used. A `stub … returns` value cannot call
  one: a stub supplies a value and never runs logic
  (`bynk.given.missing_for_call`).
- **Capabilities.** `given` names the target's capabilities (its own, and those
  of the adapters it consumes; a consumed service is not a capability). A case already has them, so it does
  not declare them to call the helper. The case's `stub`s and call recording
  apply inside the helper, so `expect Stock.run called` sees the helper's calls.
- **Tiers.** At `unit` and `integration` a helper may declare `given`. A `system`
  case names no capability, so a `given` helper in a `system` suite is
  `bynk.test.helper_given_at_system`.
- **Faults and `expect`.** A fault in a helper fails the case as it would inline.
  `expect` stays case-only (`bynk.expect.outside_case`): a helper returns values
  for the case to check.

## Types and constants in a suite {#suite-types-consts}

A suite may also declare its own **`type`** and **`const`** items, for the
shapes and values only its tests care about: a row type to read a count back
through `select[T]`, a repository name or a limit shared by several cases.

```bynk,fragment
suite shop.stock

type Counted = {
	n: Int,
}

const Repo: String = "bynk-lang/bynk"

case "a count reads back as a typed row" {
	let _ <- Stock.run("CREATE TABLE items (id TEXT)", [])
	let rows <- Stock.select[Counted]("FROM (SELECT count(*) AS n FROM items)", [])
	expect rows == Ok([Counted { n: 0 }])
}
```

- **Private to the suite, like a helper.** The items are visible to the suite's
  cases, properties and helper `fn`s, and to each other in any order. Another
  suite, even one targeting the same unit, cannot see them and may declare the
  same name. A suite split across files is one suite per file.
- **Test-only.** They are emitted into the test output alone, with their JSON
  codecs, so `select[T]`, `firstAs[T]`, `Json.encode` and `Json.decode` work on a
  suite type. The deployable is the same with or without them.
- **Checked as a unit's own are.** A type is any non-generic declaration the
  language has (a record, a sum, a refined or opaque type); a generic one is
  `bynk.suite.type_generic`, and methods stay `bynk.suite.fn_method`. A constant
  has an upper-camel name and a static initialiser, and cannot refer to itself
  (`bynk.resolve.const_name_case`, `bynk.resolve.bad_const_initialiser`,
  `bynk.resolve.const_cycle`).
- **No shadowing.** A name already in a case's scope (a declaration of the
  target or of a commons it `uses`, or a sum variant) is
  `bynk.suite.type_name_clash` or `bynk.suite.const_name_clash`. A name repeated
  in the suite is `bynk.suite.duplicate_type` or `bynk.suite.duplicate_const`.
- **In a suite-level `stub` value too.** The value and the argument patterns of a
  `stub … returns` may name the suite's types and constants, whether the stub is
  written before or after them (the order of a suite's items does not matter), and
  for a stub of a consumed service as for one of a capability.


## Sharing between suites {#test-only-commons}

A commons marked **`for tests`** holds what several suites share: helpers, types,
constants, and test-only values such as `Val[T]` and `RequestHeaders.of`.

```bynk,fragment
commons shop.testkit for tests

fn gh(event: String, delivery: String) -> RequestHeaders {
	RequestHeaders.of(["X-GitHub-Event: \(event)", "X-GitHub-Delivery: \(delivery)"])
}

const Repo: String = "bynk-lang/bynk"
```

```bynk,fragment
suite hooks.github

uses shop.testkit

case "an issue event is recorded" {
	let r <- github.POST("/github", gh("issues", "d-1"), Bytes.fromUtf8("{}")) by GitHub
	expect r is Ok("accepted")
}
```

- **Marker.** `for tests` is a contextual suffix on the commons header. It is part of
  the file, so moving the file does not change what it means.
- **Who may use it.** A suite and another test-only commons. A context, a production
  commons or an adapter that `uses` one is `bynk.uses.test_only_commons`. A
  test-only commons may itself `uses` production commons.
- **What it holds.** What a commons holds: helpers, types and constants, checked as a
  suite's are, with the test-only forms allowed. It has no services, agents,
  providers or `stub`s. A helper that declares `given` is not available in it (a
  commons has no one capability set), so keep effectful setup in the suite.
- **Build.** A deployable build leaves a test-only commons out, as it does a suite;
  `bynk test` emits it, and `bynk check` checks it. Its names are in scope in a suite only when that suite
  `uses` it, as for any commons; another suite of the same target that does not is
  `bynk.resolve.unknown_name`.

## What a suite consumes — `consumes` {#suite-consumes}

A suite file consumes what it names, as a unit's file does. It sees all of its
target's own declarations, but a name from another unit (a type, a capability it
`stub`s, a service it calls) is in scope only through a `consumes` in **that suite
file**. The target's `consumes` clauses are not inherited, and a suite split
across files needs a clause in each file that names the thing.

```bynk,fragment
suite shop.checkout

consumes bynk { Claim }
consumes bynk.cloudflare { D1 }

case "a held claim" {
	let c: Claim = Claimed
	expect c == Claimed
}
```

- **Where.** After any `uses`, before the first `stub`, `env`, `fixture`, `type`,
  `const`, `fn`, `case` or `property` of a fragment-form suite; anywhere among the
  members of a braced one.
- **What a clause may list.** Anything the target's consumed unit exports: types,
  whose variants come with them, and capabilities. A bare `consumes U` brings in
  all of `U`'s names for this file. Types a listed capability's signatures use
  (`Response` through a `Fetch` stub) need listing in the suite as well.
- **Suite types win.** A suite's own `type` still takes the name over an unlisted
  standard-library type, as it does for a unit.
- **Naming what the suite does not consume is an error.** A suite file that
  names something its own `consumes` does not bring in is
  `bynk.consumes.type_not_selected`, `bynk.consumes.capability_not_selected` or
  `bynk.consumes.unit_not_consumed`; `bynk check --fix=<code>` adds the clause to
  the suite file.

## Test input from a file — `fixture` {#fixtures}

A suite reads a project file's text into a `String` constant with a `fixture`
declaration, so a realistic payload sits in `fixtures/` instead of an escaped
literal in a case:

```bynk,fragment
suite github.events

fixture issueOpened = "fixtures/github/issues-opened.json"

case "a real issues delivery decodes" {
	let r = read(Some("issues"), Some("d-1"), Bytes.fromUtf8(issueOpened))
	expect r is Ok(_)
}
```

It is visible to its own suite at every tier, and is never deployed. See
[Test fixtures](/reference/fixtures/).

## Configuring a suite — `env { … }` {#env}

A suite or case declares the variables and secrets its participants see with an
**`env`** clause. Each entry is a name and a `String` literal, the shape a
Worker's `env` holds, or the name of a [`fixture`](/reference/fixtures/)
the same suite declares:

```bynk,fragment
suite shop.orders as system {
	env {
		AUTH_JWT_SECRET = "test-secret"
		PAYMENTS_PROCESSOR = "fake"
	}

	case "the fake processor is chosen" {
		let r <- api.GET("/processor") by Visitor
		expect r is Ok("fake")
	}

	case "a case can switch it back" {
		env {
			PAYMENTS_PROCESSOR = "live"
		}
		let r <- api.GET("/processor") by Visitor
		expect r is Ok("live")
	}
}
```

- **Every tier.** At `system` the entries go on each participant's Worker `env`,
  as Wrangler would put them there, so `Secrets.get` (and anything else that
  reads `env`) sees them. At `unit` and `integration` they are what the
  [`Secrets` double](#platform-doubles) answers: `Some(secret)`, a [`Secret`](/reference/bynk-capabilities/#the-secret-type) wrapping the
  entry, for a name an entry gives, `None` for any other. The same body with the same `env` runs at
  every tier.
- **Not a `stub`.** `env` sets the environment and replaces no seam, so it is
  legal at `system`, where a [`stub`](#stub) is not.
- **One map for every participant.** Each participant sees the same entries.
- **A case layers over its suite**, name by name: a case's entry replaces the
  suite's entry of the same name, and the suite's other entries still apply. A
  suite's `env` applies to its own cases; another suite targeting the same unit
  does not see it, and a `property` runs with none.
- **Test secrets.** An entry naming a `Bearer` actor's declared `secret` replaces
  the fixed test secret: the `system` driver signs the token with it, and the
  Worker's seam verifies with it. Without one, the fixed test secret is used.
- **Use throwaway values.** An `env` exists only in the test build, but it is
  still source: never paste a real secret into a test file.

- **A fixture as a value.** `KEY = appKey` gives the text of the suite's
  `fixture appKey`, so a long value such as a test-only private key lives in
  one file under `fixtures/` instead of pasted into every suite that needs it.
  The text is verbatim: a file's trailing newline is part of the value. Only a
  fixture of the same suite can be named, in its own `env` or a case's. A
  fixture used only in an `env` counts as used.

A name given twice at one scope is `bynk.suite.duplicate_env`. A value that is
neither a `String` literal nor a fixture of the suite is
`bynk.suite.env_not_literal`. At `system`, a name a
participant's Worker already binds (a Service Binding, KV namespace or Durable
Object namespace), or a key the test harness sets there itself (a call edge's
`BYNK_CALL_FROM_…`/`BYNK_CALL_TO_…` key, or a `Foreign` caller's secret), is
`bynk.suite.env_binding_clash`. That check runs on an
otherwise clean build, after the Worker bindings are known.

## Platform capabilities under test {#platform-doubles}

A platform capability that a context consumes (`consumes bynk { Clock, Logger }`,
`consumes bynk.cloudflare { Kv }`) has no real provider in a test. At the `unit`
and `integration` tiers `bynk test` gives each one a **deterministic test
double** instead. It returns the same answer on every run, does no I/O, and is
fresh for each case:

| Capability | Under test |
|---|---|
| `Clock` | `now()` reads the case's [harness clock](#time-in-tests): the epoch (`Instant.fromEpochMillis(0)`) plus what the case has advanced |
| `Random` | `uuid()` counts up (`00000000-0000-4000-8000-000000000001`, `…002`, …); `int(lo, hi)` draws from a fixed seed |
| `Secrets` | `get(name)` is the [`env`](#env) entry for `name` as a `Secret`, else `None` |
| `Locale` | `current()` is `"en"` |
| `Logger` | records every level (`log` too), prints nothing |
| `Events` | records, delivers nothing |
| `Idempotency` | in memory; `remember`'s and `claim`'s `expiresAfter` are honoured on the harness clock at `unit` (the real clock at `integration`), so `advance Clock` lapses a window; `dedup` and `remember` store the JSON the call encodes, so a value written as one type and read as another is a miss |
| `Kv` | in memory, values kept as bytes with their metadata; `putTtl`'s TTL and `putWith`'s expiry are kept and listed but not enforced; the new operations check the platform's limits that a type does not (an `At` expiry, a key, metadata, a page `limit`; `KvTtl` and `KvCacheTtl` carry the TTL floors), and `listPage` pages in key order |
| `R2` | each instance an in-memory bucket, honouring `putWith`'s conditions, metadata and `list`'s paging |
| `RateLimit` | each instance counts calls per key over windows of its `@period`, allowing `@limit` per window — on the harness clock at `unit`, the real clock at `integration` |
| `Queue` | each instance accepts every send, checking each body is JSON and a delay is in range; nothing is delivered — at `integration` and `system` each Worker binds a recorder |
| `Analytics` | each instance accepts every write within the platform's limits (20 blobs totalling 16 KB, 20 finite doubles, a 96-byte index) and faults on one over them — at `integration` and `system` each Worker binds a recorder |
| `Version` | `current()` is a fixed version: id `"test"`, no tag, `deployed` at the epoch — at `system` each Worker binds version `"integration"` |
| `StoredSecret` | each instance's `get()` **faults** until stubbed: a test never reads the Secrets Store, and the stubbed `Secret` is never printed; stub one with `Secret.of("…")` |
| `Email` | each instance is the binding's own provider over an in-memory outbox: a send needs no stub, is recorded (`expect Mail.send called with …`), answers `"test-message-N"`, and faults on 51 recipients, 33 attachments, 25 MiB, neither `text` nor `html`, and a reserved or line-broken header — at `integration` and `system` each Worker binds an outbox |
| `Postgres` | each instance's `all(_, _)`, `first(_, _)`, `run(_, _)` and `transaction(_)` **fault** until stubbed: a test never reaches a database — at `integration` each Worker's `env.HYPERDRIVE_<NAME>` faults on its connection string until the instance is stubbed. With `[test] postgres = "pglite"` each instance is instead the binding's own provider over a real in-memory Postgres ([PGlite](#postgres-under-test)): statements run for real, on a database that starts each case from `schema.sql` |
| `MySql` | each instance's `all(_, _)`, `first(_, _)`, `run(_, _)` and `transaction(_)` **fault** until stubbed: a test never reaches a database, and there is no in-memory double — at `integration` each Worker's `env.HYPERDRIVE_<NAME>` faults on its connection until the instance is stubbed |
| `Service` | each instance's `send(_)` **faults** until stubbed: a test never reaches the Worker behind it |
| `Fetch` | `send(_)`, `sendWith(_, _)`, `receiveBytes(_, _)`, `sendBytes(_, _, _)`, `receiveStream(_, _)` and `sendStream(_, _, _)` **fault**: a test never reaches the network |

### Postgres under test {#postgres-under-test}

By default a `Postgres` instance has no database in a test, and every operation
faults until a case [stubs](#stub) it. A project that wants its statements run
for real opts in, in `bynk.toml`:

```toml
[test]
postgres = "pglite"
```

Each `Postgres` instance is then the binding's own provider over
[PGlite](https://pglite.dev/), Postgres compiled to WebAssembly, at the `unit` and
`integration` tiers alike (at `integration` each Worker's Hyperdrive binding
carries a database of its own). A case starts from an empty database with the
project's `schema.sql`, when it has one, applied; that file is also what switches
[the statement check](/reference/bynk-capabilities/#postgres-sql-checked-for-syntax)
on. A test that needs more than the schema creates it itself, with `run`. A
`schema.sql` that does not apply faults the case, naming the failure.

Statements behave as they do on Postgres: a unique violation is `PgConstraint`
with SQLSTATE `23505`, a missing table is `PgFailed` with `42P01`, a `transaction`
that fails applies none of its statements, and values read under the same rules as
a deployed Worker (`int8` and `numeric` as text, `timestamptz` as ISO-8601, `bytea` as
base64, `json` and `jsonb` nested). A `stub` still answers first, so a case forces
what a single connection cannot make happen:

- **`PgSerialization` (SQLSTATE `40001`) cannot arise.** It needs two concurrent
  transactions, and the double has one session. Stub the operation to test a retry.
- **`PgConnection` cannot arise** for the same reason: there is no network.
- The server is PGlite's PostgreSQL (PGlite 0.6 runs PostgreSQL 19), which is
  not the version your database runs. A behaviour that changed between the two
  versions differs, and so do extensions: the managed service's may be missing
  here.

The cost is start-up, so it is opt-in: the package is about 27 MB installed, a
database takes about 1.5 s to start (once for each instance, for the whole run:
a case resets it in a few milliseconds, not starts a new one), and it holds about
a gigabyte of memory. `bynk test` installs the package (pinned exactly, as a
first-party dependency) only for a project that opts in.

Expiry is not modelled for `Kv`: a value written with a TTL stays readable for the
whole case, so a test of TTL expiry on `Kv` stubs the read instead
(`stub Kv.get(_) returns each [Some(v), None]`). `Idempotency` does model it:
`advance Clock by` past a `remember` or `claim` window and the entry is gone. An agent `Cache` store's
`@ttl` does consult the `Clock`, so stubbing `Clock.now` drives its expiry.

A case reads a different answer with an ordinary [`stub`](#stub), which
overrides just the operations it names. Every other operation keeps the double:

```bynk,fragment
case "a session expires after its ttl" {
  stub Clock.now() returns each [Instant.fromEpochMillis(0), Instant.fromEpochMillis(1860000)]
  do Sessions("s").login("t1", "ann")
  let who <- Sessions("s").whoami("t1")
  expect who is None
}
```

A handler that calls `Fetch.send` needs a `stub Fetch.send(_) returns …`; without
one, the case fails with a message naming the missing stub. Platform
capabilities are seams like the context's own, so
[observation](#observation) works on them too
(`expect Logger.info called once with msg == "…"`).

## Time in tests {#time-in-tests}

Each case has one **harness clock**. It starts at the epoch
(`Instant.fromEpochMillis(0)`), and only an `advance` statement moves it:

```bynk,fragment
case "a hold older than fifteen minutes has expired" {
  let r <- api.POST("/holds/:id", "h1") by Visitor
  expect r is Ok(true)
  advance Clock by 16.minutes
  let e <- api.GET("/holds/:id", "h1") by Visitor
  expect e is Ok(true)
}
```

- **At every tier the case reads the same time.** At `unit` and `integration`
  the `Clock` double reads the harness clock. At `system` every participant's
  first-party `Clock` reads it too, because the harness puts it in the
  environment it gives each Worker, as it does the in-memory KV and Durable
  Object namespaces. A case that passes at `unit` therefore promotes to `system`
  unchanged.
- **`advance Clock by <Duration>`** is a statement in a `case` body. It names
  `Clock`, the one time source the harness owns, and its amount is a
  `Duration`. A computed negative amount faults the case, because the clock
  only moves forward. Outside a case it is `bynk.test.advance_outside_case`; on
  another capability, `bynk.test.advance_not_clock`; with another type,
  `bynk.test.advance_not_duration`.
- **It isn't a `stub`.** A `stub` overrides one operation of one context's seam,
  so `stub Clock.now` stays refused at `system` (`bynk.stub.at_system`). The
  harness clock is the single time source every participant reads. Where both
  apply, at `unit` and `integration`, a `stub Clock.now` wins over the clock for
  the operations it names.
- **It governs the first-party `Clock` only.** A context's own `provides Clock`
  is untouched. So are the runtime's own clocks: JWT `exp`, the `Signature`
  tolerance and the retries of an agent's event deliveries keep reading wall-clock
  time, so a test token never expires because a case advanced the clock. Two things
  are exceptions, because the `Clock` stamped their times: an `ApiKey` key's expiry
  and last use, and [an agent's timers](#testing-timers).
- **The scheduled time isn't defaulted.** A cron address still takes its
  scheduled time explicitly when the handler declares it
  ([Cron and queue at `system`](#cron-queue-system)).
- **Against a real runtime it is wall-clock time.** Under `bynk test --against`
  the Workers read their own clock, which the runner can't reach, so `advance`
  is refused (`bynk.test.remote_unsupported_advance`). An `expect` that
  compares an `Instant` built from a constant, such as
  `Instant.fromEpochMillis(0)`, is warned about
  (`bynk.test.remote_clock_dependent`): compare instants the run produced
  (`expires > created`) instead.

## Testing an agent's timers {#testing-timers}

An agent's [timers](/reference/agents/#timers) run on the harness clock. `advance Clock by` runs each
one that falls due on the way, in order, and waits for it:

```bynk,fragment
case "an unpaid order expires after half an hour" {
  do Basket("b1").place("o1", 100)
  advance Clock by 29.minutes
  let before <- Basket("b1").expired()
  expect before == 0
  advance Clock by 1.minute
  let after <- Basket("b1").expired()
  expect after == 1
}
```

- **The clock stops at each due time.** A timer that reads the `Clock` reads the time it was due, and one
  that schedules another within the span has that one run in the same `advance`.
- **A timer that faults is retried** as it is in production: it is logged, and tried again when the clock
  reaches the next attempt. The case doesn't fail for it, so assert what should have happened.
- **At every tier.** At `system` the timer runs inside the participant's own Worker.
- **A `stub Clock.now`** doesn't move timers. They follow the harness clock.

**`fire <instance>.<timer>(<payload>)`** runs a timer at once, whether or not one is pending. It is the
way to test that a repeated run does no harm:

```bynk,fragment
case "expiry is safe to repeat" {
  do Basket("b1").place("o1", 100)
  fire Basket("b1").expire("o1")
  fire Basket("b1").expire("o1")
  let expired <- Basket("b1").expired()
  expect expired == 1
}
```

- **A pending timer with the same payload is used up**, as it would be by its own run.
- **A handler that faults fails the case.**
- **`fire` is a statement of a `case` body** (`bynk.test.fire_outside_case`) and names a timer of one agent
  instance (`bynk.test.fire_not_a_timer`). In a `system` case the instance is written with its context:
  `fire shop.Basket("b1").expire("o1")`. `fire` stays an ordinary name everywhere else.
- **Against a deployment** it is refused (`bynk.test.remote_unsupported_fire`), or skipped under
  `--skip-unsupported`: a deployed Worker has no way to run a timer from outside.

## Reading a participant's database {#peek-a-database}

A `system` case drives the whole app through its real boundaries, so it cannot
name a capability: `Orders.all(…)` there is `bynk.resolve.unknown_name`. To check
what a request stored, `D1.peek` gives the case a **read-only handle** on one
participant's test D1 database:

```bynk,fragment
case "placing an order stores it" {
  let r <- api.POST("/orders", "A1") by User("bob")
  expect r is Ok(_)

  let db = D1.peek(shop.orders.Orders)
  let rows <- db.all("SELECT sku, qty FROM orders WHERE owner = ?1", [Text("bob")])
  expect rows is Ok(_)
}
```

- **It names a participant and its D1 capability**, as
  `D1.peek(<participant>.<Capability>)`. It is valid only in a `system` case
  (`bynk.test.peek_outside_case` in a `unit` or `integration` case, a `property`
  or a function body, none of which has a participant database: a single-context
  `integration` case is checked in its own unit's scope, and reads the capability
  it names), on a capability derived from
  `D1` (`bynk.test.peek_not_a_database`) that the participant declares
  (`bynk.test.peek_unknown_capability`).
- **It is bound by `let`**: `let db = D1.peek(…)`, then `db.all(…)`. A `D1.peek`
  anywhere else is `bynk.test.peek_not_bound`.
- **It offers the reads**, with the capability's own signatures: `all`, `first`,
  and `select[T]` / `firstAs[T]`. A literal statement is checked against the
  migrations' schema like any other D1 call. The `D1` value types (`SqlValue` and
  the rest) are in scope in the case, with no `consumes`.
- **It is read-only.** `run` and `batch`, and any statement that would write
  (`INSERT`, `UPDATE`, `DELETE`, a schema change), are `bynk.test.peek_write`.
  The leading keyword is enough to refuse one, so this holds under
  `[check] d1_sql = false` too; with the schema, a write the keyword hides
  (`WITH … DELETE`) is found from the prepared statement. To get state into the
  database, drive the app.
- **It reads the database the app wrote.** It is the same in-memory database
  the participant's own D1 calls run against in this case, with the
  participant's migrations applied.
- **It is local.** Under `bynk test --against`, a case that uses it is refused
  (`bynk.test.remote_unsupported_peek`), or skipped under `--skip-unsupported`.
- **A guide.** [Check what a request stored](/book/guides/testing/check-what-the-app-stored/)
  walks through an example.
- **Seeding is `D1.seed`.** To start a case from known rows, see
  [Seeding a participant's database](#seed-a-database).

## Seeding a participant's database {#seed-a-database}

`D1.seed` is the write counterpart of `D1.peek`: it gives a `system` case a
**write handle** on one participant's test D1 database, to start the case from
known rows instead of placing them through the app's own routes:

```bynk,fragment
case "an existing order blocks a second one" {
  let seed = D1.seed(shop.orders.Orders)
  let s <- seed.run("INSERT INTO orders (id, owner, qty) VALUES (?1, ?2, ?3)", [Text("o1"), Text("bob"), Integer(5)])
  expect s is Ok(_)

  let r <- api.POST("/orders/:id", "o1") by Visitor
  expect r is BadRequest("no")
}
```

- **It names a participant and its D1 capability**, as
  `D1.seed(<participant>.<Capability>)`, in a `system` case, where `D1.peek`
  resolves (`bynk.test.seed_outside_case` elsewhere: a `unit` or `integration`
  case seeds through a helper `fn` that names the capability), on a capability derived from `D1`
  (`bynk.test.seed_not_a_database`) that the participant declares
  (`bynk.test.seed_unknown_capability`). It is bound by `let`
  (`bynk.test.seed_not_bound`).
- **It offers the writes**: `run` and `batch`, with the capability's own
  signatures. A read on it (`all`, `first`, `select`, `firstAs`) is
  `bynk.test.seed_read`: read what the app stored with `D1.peek`.
- **Its SQL is checked against the migrations.** A statement is a literal, prepared
  against that participant's migrations as the app's own statements are, so a seed
  that names a column the migrations lack is an error at `bynk check`
  (`bynk.d1.sql_invalid`). A statement is one `INSERT`, `UPDATE`, `DELETE` or
  `REPLACE`: anything else (a schema change, a `SELECT`, `BEGIN`, a `PRAGMA`, a
  `WITH … INSERT`, or a second statement after a `;`) is
  `bynk.test.seed_not_a_row_write`, so a seeded database can't drift from the
  migrations and nothing rides behind a data statement. That holds under
  `[check] d1_sql = false` too. A `batch` is a list literal of `SqlStatement`
  records written inline, so every statement is seen
  (`bynk.test.seed_batch_not_inline`). The database's own constraints and foreign
  keys still apply.
- **It writes the database the app uses.** It is the same in-memory database the
  participant's own D1 calls and `D1.peek` run against in this case, so a seed
  runs in case order: seed before driving the app to start from known rows.
- **Each case starts from an empty database.** A seed is per case: what one case
  seeds is gone in the next, and nothing is shared between cases or suites.
- **A seed is the case's claim.** It can write a row the app's own code never
  would, so it is the arrangement the case chooses, not something the app produced.
  Prefer driving the app where that is cheap, and seed what the app cannot reach.
- **It is local.** Under `bynk test --against`, a case that uses it is refused
  (`bynk.test.remote_unsupported_seed`), or skipped under `--skip-unsupported`:
  seeding a deployed database would write real data.

## Seeding an agent's stored record — `seed` {#seeding-agent-state}

An agent's stored record carries a schema version, and a `migrate` step carries an
older record to the current shape. To prove a step, or that old records still load
after a type changes, a case has to start from a record an earlier build wrote.
`seed` writes one instance's stored record before the case first touches it:

```bynk,ignore
case "a record from a build before the `__v` marker loads as version 1" {
  seed Cart("a") raw "{\"owner\":\"ann\"}"
  let o <- Cart("a").owner()
  expect o == "ann"
}

case "a record from a newer build faults on load" {
  seed Cart("n") raw "{\"__v\":99,\"owner\":\"cy\"}"
  expect Cart("n").owner() faults
}
```

- **It writes the record and stops.** `seed <instance> raw <json>` puts the JSON object
  in the instance's storage under the key a handler's commit writes (`"state"`),
  as given and unchecked, and nothing is loaded. The instance's **first call** runs the
  real `loadState`: the stored version marker (`__v`) is checked, the nearest
  `migrate` step runs, the record is zero-merged and validated. A record that does
  not load faults as it would in production (`NewerSchema`, `NoMigrationPath`,
  `RehydrationViolation`), and the case sees that fault. A record with no `__v` is
  version 1.
- **The instance is `Agent(key)`.** The agent class applied to its key, as a call
  of that agent writes it. Anything else is `bynk.test.seed_not_an_instance`.
- **The record is a `String`** holding a JSON object: the stored record, as a build
  wrote it. Text that is not valid JSON, or is not an object, fails the case when
  the seed runs, naming the problem.
- **It is per case.** Agent state starts empty for each case and is reset between
  them, so a seed lasts for its case: the next case starts from nothing, seeded or
  not. A `seed` is a statement of a `case` body; in a service, an agent, a function
  or a `property` it is `bynk.test.seed_outside_case`.
- **Seed before use.** The seed writes the record under an instance that, if it has already
  served a call, has loaded its state from the old one: the write would bypass the agent's
  queue and leave what the instance holds and what is stored disagreeing. A `seed` of an
  `Agent(key)` that a statement above it in the case already built is
  `bynk.test.seed_after_use`; seed first, then call. The check follows the instance by
  its written key, so it does not see an instance reached through another route.
- **Tiers.** It works at `unit` and at `integration` within the target's own context,
  where the agent is in scope, and at `system`, where a case names a participant's agent
  by the participant: `seed shop.carts.Cart("c1") raw "{…}"`. The record goes into the
  participant's own in-process Durable Object namespace, so what its services then
  read through the wire is the seeded record. Under `bynk test --against` a case with a
  `seed` is refused (`bynk.test.remote_unsupported_seed`), or skipped under
  `--skip-unsupported`: a deployment's storage is out of the runner's reach.

  ```bynk,ignore
  suite shop.orders as system {
    case "a seeded cart is what the service reads" {
      seed shop.carts.Cart("c1") raw "{\"owner\":\"ann\"}"
      let o <- shop.orders.whose("c1")
      expect o == "ann"
    }
  }
  ```

  The participant must declare the agent (`bynk.test.seed_not_an_instance` otherwise). At
  `system` the check for a seed after use cannot see which service call built an
  instance, so the seed goes first in the case by convention there.
- **It is a test statement.** The code that writes the record is part of the test
  build only, and a deployable bundle carries no way to write an instance's storage.
- **The typed form: `seed <instance> at N { field: value, … }`.** It writes the record a
  build at schema version `N` wrote, so a case can prove a `migrate from N` step without
  knowing how the record is stored. The version is an integer literal naming a version
  `bynk.schema.lock` holds a snapshot of (`bynk.test.seed_unknown_version`). A build that reads
  no lock, such as an editor session, types the values against the agent as it is declared
  and leaves the version and field names to a build that does (a lock that was read yet holds
  no history of the agent is `bynk.test.seed_needs_lock`). Each field is one that version stored
  (`bynk.test.seed_unknown_field`), every field a seed can write is written
  (`bynk.test.seed_missing_field`), and each value has the stored type. The runtime stamps
  `__v: N` on the record and writes a `store Map` as the object of its entries, the layout builds
  wrote before per-entry storage; a number written anywhere in a value must be finite; the instance's first load upgrades it, as it does an old record.

  ```bynk,ignore
  case "a version-1 cart migrates its owner" {
    seed Cart("c1") at 1 {
      owner: "ann",
      total: 7,
      qty: Map.empty()
    }
    let who <- Cart("c1").owner()
    expect who == "ann"
  }
  ```

  A typed seed writes `Cell` and `Map` fields (a `Set`, `Log` or `Cache` field starts empty
  and is left out; writing one is `bynk.test.seed_unsupported_kind`). The value is written as the
  literal of the stored type, read against the structural type the lock recorded for that
  version, so a case needs no name for an old record shape:

  | Stored type | Written as |
  |---|---|
  | `String`, `Int`, `Float`, `Bool` | the literal (`-1` for a negative number) |
  | `Option[T]`, `Result[T, E]` | `None`, `Some(v)`; `Ok(v)`, `Err(e)` |
  | `List[T]`, `Set[T]` | `[a, b]`, `List.empty()`; `Set.of([a, b])`, `Set.empty()` |
  | `Map[K, V]` | `Map.of([{ key: k, value: v }])` (or `MapEntry { … }`), `Map.empty()` |
  | a record | `{ field: value, … }`, every field named |
  | a sum | `Variant`, or `Variant { field: value, … }` for a payload |

  A record is written as an anonymous record, which a parser admits only as a typed seed's value
  (anywhere else it is `bynk.parse.expected_expression`). Fields and variants are named as the
  lock spells them, by their wire names, and a payload is always written by name: `Paid(7)` is
  refused, `Paid { amount: 7 }` is the form. A bare variant name is read against the field's stored
  sum, not against the names in scope, so it still means the variant when a binding of that name
  stands in the case. A variant the stored sum lacks is `bynk.test.seed_unknown_variant`; a value
  that is computed (a name, a call, an operator) is `bynk.test.seed_not_a_literal`; a value of the
  wrong shape is `bynk.types.type_mismatch`; a nested field the type lacks, leaves out or repeats
  is `bynk.test.seed_unknown_field`, `bynk.test.seed_missing_field` or
  `bynk.resolve.duplicate_field_init`. A leaf with no literal (`Duration`, `Instant`, `Bytes`,
  `Decimal`, `()`), a type the lock holds only by name, a `Cell` that holds a `Set` itself, and a type
  that recurses through a refined collection or a generic (the lock numbers its `@N` back-references over
  those too) are `bynk.test.seed_unsupported_type`; leave such a field out and it starts from its default,
  unless a `migrate` step reads it: a step decodes the old record before the default is merged
  in, so a field the step reads, and that has no zero value, must be in the
  record. A seed cannot write it, and it is refused with `bynk.test.seed_unsupported_type`;
  seed the whole record with `raw`. A field written twice is
  `bynk.resolve.duplicate_field_init`. Only the structural type of a value is checked: a
  refinement on the stored type is not, so a seed can write a value the real type would refuse,
  and the first load faults as it would for such a record. A `Map` field written with a value that is not a map is
  `bynk.test.seed_kind_mismatch`. A newer `__v`, a malformed marker or a record with no marker
  is not a shape the lock describes: seed it with `raw`. Both forms work at every tier, in
  `system` suites with the participant named, and are refused under `bynk test --against`.
  Seeding a D1 database is a different statement, [`D1.seed`](#seed-a-database).

## `Val[T]` — value fabrication {#val}

`Val[T]` fabricates a valid inhabitant of `T` drawn from its refinement domain;
`Val[T](pin)` pins a specific one, refinement-checked at compile time. A refined type and an opaque type over a refined base are both pinned and fabricated this way.

| Kind | Bare `Val[T]` yields |
|---|---|
| `Int where Positive` | `1` |
| `Int where NonNegative` | `0` |
| `Int where InRange(a, b)` | `a` |
| `String where MinLength(k)` / `Length(k)` | a string of length `k` |
| `String where Matches(…)` / `IsoDate` | its `@example` ([below](#val-example)); **error** without one — must pin (`bynk.val.needs_pin`) |
| sum | the first variant (payloads recursively fabricated) |
| `List[T]`, `Set[T]`, `Map[K, V]` | the empty collection |
| `Option[T]` | `None` |
| record | every field fabricated, an inline `where` on a field narrowing it as a refined type's does (`qty: Int where Positive` is `1`; a field `where Matches(…)` takes its `@example`, or must pin) |
| opaque over a base | as its base would be, with the refinement honoured: the same rows as above (an `@example` first, then the predicates; `bynk.val.needs_pin` for a `Matches` or `IsoDate` refinement with no example), built with the type's `.unsafe` wrapper |

The plain types are **not** `Val` types: `Val[Bool]`, `Val[Bytes]`, `Val[Decimal]`,
`Val[Duration]`, `Val[Float]`, `Val[Instant]`, `Val[Int]` and `Val[String]` are each refused
(`bynk.val.unsupported_kind`), so write the value you mean. A refined or opaque
type over one is fabricated as the rows above say. `Val` of a record or sum fills
a plain `Int`, `String`, `Bool`, `Float` or `Decimal` field with `0`, `""`,
`true`, `0.0` or `0` (scale 0), a `Bytes` field with no bytes, a `Duration` with `0.seconds` and
an `Instant` with `Instant.fromEpochMillis(0)`. A `File` is a whole, empty upload that a
`@multipart` route accepts: `filename` `Some("file")`, `contentType`
`"application/octet-stream"` and empty `bytes`.

`Val[T]` is test-only (`bynk.val.outside_test`). A pin must be a compile-time
literal (`bynk.val.pin_not_literal`), must satisfy the refinement
(`bynk.val.literal_violates`), and is only accepted where the kind supports it
(`bynk.val.pin_unsupported`). See
[`bynk.val.*` errors](/reference/diagnostics/#value-fabrication).

### `@example` — a value for a pattern {#val-example}

`Val` cannot invent a string that matches an arbitrary regex, so a `Matches` (or
`IsoDate`) refinement can carry an example that bare `Val` uses instead of
asking for a pin. The annotation follows the refinement, on a type declaration or
on a record field's inline `where`:

```bynk,fragment
type Code = String where Matches("[A-Z]{3}") @example("ABC")
type Tag = { code: String where Matches("[a-z]+") @example("abc") }
```

The example may also be a constant declared exactly the base type and bound to a
literal (`@example(CodeSample)`).

`Val[Code]` is `"ABC"`, and `Val[Tag]` is a `Tag` whose `code` is `"abc"`, as does
any record or sum that reaches them. The compiler checks the example at the
declaration, against every predicate of the refinement (so
`Matches("[a-z]+") && MaxLength(3)` refuses `"abcd"`), whether or not a test
uses it:

| Code | Raised when |
|---|---|
| `bynk.types.example_violates` | the example does not satisfy the refinement |
| `bynk.types.example_not_literal` | the argument is not exactly one literal of the base type |
| `bynk.types.example_unneeded` | the refinement is one `Val` already generates (only `Matches` and `IsoDate` take an example) |
| `bynk.types.example_on_named_field` | the annotation is on a field whose type is a named type; put it on that type |
| `bynk.types.duplicate_example` | a refinement carries more than one `@example` |
| `bynk.types.unknown_annotation` | the annotation after a refinement is not `@example` |

A named type's example is the type's own: a record field that narrows such a type with
extra inline predicates needs a pin, since the example was never checked against them.

An example is a test witness only: it changes neither what the type accepts, nor
its wire format, contract hash or emitted code. A pinned `Val[T](lit)` overrides
it. An example serves `Val` only: a `for all` over such a type draws from the pattern
itself ([below](#properties)) and does not use it. `bynk test --smoke` uses examples, so a route with a patterned path
parameter or body field has its *answers* case run.

## `property` / `for all` — generative tests {#properties}

A `property` is the generative sibling of `case`, legal in the same `suite`. Where
a `case` supplies its subjects, a `property` **generates** them and checks that a
claim holds across many:

```bynk,fragment
property "more discount, never a higher price" {
  for all p: Price, a: Percent, b: Percent where a <= b {
    expect discount(p, b) <= discount(p, a)
  }
}
```

`for all x: T` binds `x` to a *generated* inhabitant of `T` (comma-separated for
multiple bindings). An optional `where <pred>` — a pure `Bool` — filters generated
tuples before the body runs (a non-`Bool` filter is `bynk.property.where_not_bool`).
A property asks for 100 cases and draws up to 25 times that many to find them. A `where`
that no draw satisfies **fails** the property, with a message that names the property and says
no draw satisfied the `where` in N attempts; one that lets some through but fewer than 100
**passes**, and the rich output prints "passed after R of 100 cases; the `where` rejected N
draws" under its `✓` line. A failing property's shrink has a budget of 400 body runs; a
whole-number binding shrinks by binary search to a local minimum, and the report says
"(shrinking stopped at its budget)" when the budget ended first.
A draw that makes the body or the `where` [overflow `Int`](/reference/operators/#int-overflow) is
neither a pass nor a failure: it is set aside, another is drawn in its place, and the `✓` line
says so, "passed after 100 cases; 1 draw overflowed `Int` and was set aside, the first with
n = 9007199254740991". A property whose every draw overflows **fails**. The same goes for the
calls `bynk test` generates to attack a [contract](#contracts), so a clause on a plain `Int` need
not exclude the ends of the range. In a `case`, an overflow fails the case, as any fault does.
The body is one or more `expect`s: the **same predicate surface** as a `case`, an
`invariant`, or an `ensures`.

Generation draws from `T`'s **refinement domain** and includes boundary values:

| Type | `for all` generates |
|---|---|
| `Int where Positive` | `1`, small positives, and the boundary |
| `Int where NonNegative` | `0` and small non-negatives |
| `Int where InRange(a, b)` | `a`, `b`, and interior values |
| `String where MinLength(k)` / `Length(k)` | strings at and above length `k` |
| `String where Matches(…)` | members of the pattern's language, drawn by a random walk of the pattern that includes the shortest member and members at each repeat's bounds (`{3,8}` gives 3- and 8-character runs); shrinks to shorter members, then to earlier characters. Length predicates bound the walk; any other predicate (a second `Matches`, `IsoDate`) filters the draws, and a draw budget that runs out fails the property naming the combination. Every draw is re-checked against the pattern, so a disagreement fails loudly. A pattern the walk cannot honour (a lookaround, a backreference, a word boundary or an anchor inside the pattern, a Unicode property escape, a negated class under `(?i)`) is `bynk.val.needs_pin`, naming the construct |
| `String where IsoDate` | real calendar dates across 0000 to 9999, mostly the present era, biased to leap days, month ends and the first and last years; shrinks toward `0000-01-01` |
| sum | each variant |
| `List[T]`, `Set[T]` | up to eight elements, each drawn from `T`: the empty and the one-element collection lead, and a `Set` keeps distinct members. Nested collections share a size budget, so a `List[List[T]]` stays small. Shrinks by dropping elements (all, each half, one at a time) and then shrinking those left |
| `Map[K, V]` | as a `Set[K]`, each key with a value drawn from `V` |
| `Option[T]` | `None` or `Some` of a `T`; shrinks to `None`, then shrinks its payload |
| record | each field generated; under `for all`, a field with an inline `where` (`qty: Int where Positive`) draws from that refinement, as the rows above |
| opaque | over the base type |
| plain `Bool` | `true` and `false` |
| plain `Bytes` | 0 to 64 octets, with `0` and `255` over-represented, led by empty, `[0]`, `[255]` and `[0, 255]`; shrinks toward empty, then to shorter and all-zero |
| plain `Decimal` | any sign, scale 0 to 8 and coefficients up to ±10¹⁸, led by `0`, `±1`, `±0.05` and `12.345`; shrinks toward `0` at scale 0 |
| plain `Duration` | any sign, in whole milliseconds across a day, a month, a present-day epoch and up to ±8.64 × 10¹⁵ (a JavaScript `Date`'s reach), led by `0`, `±1` ms, a day and the limits; shrinks toward `0` through whole values |
| plain `Float` | finite values only: mostly `-1000` to `1000`, plus `0`, `-0` and magnitudes from about `1e-300` to `1e300`, led by `0`, `-0`, `±1`, `±1e300` and `5e-324`; shrinks toward `0`. Never `NaN` or `±Infinity`: the [wire](/reference/wire-format/) encoding and `==` for the non-finite values are not settled |
| plain `Instant` | as a plain `Duration`, as milliseconds from the epoch (so present-day timestamps appear); shrinks toward the epoch |
| plain `Int` | one magnitude tier per power of ten from 10 to 10⁹ and 2³¹ (plus one per integer literal a clause names), and the boundaries `0`, `±1` and the safe-integer limits `±(2⁵³ − 1)`; shrinks toward `0` |
| plain `String` | 0 to 64 characters: letters of either case, digits, whitespace, punctuation, accented, CJK and astral characters, led by `""`, `" "`, `"A"`, a newline, `"é"` and `"😀"`; shrinks toward shorter strings, a code point at a time |

A plain `Int` is drawn across the whole safe-integer range, with a magnitude tier for each power of
ten from 10 to 10⁹ (and the 32-bit limit), so a value of every size is as likely as any other. An
integer written in a contract's `requires` or `ensures`, or in a property's `where` or body, is
where its edge is: the attack also tries it, one below it and one above it, for every `Int`
binding whose range admits it (at most 16 values per attack, the lowest and highest eight if
there are more), and takes its magnitude as a draw tier. A named `const` of type `Int` counts as
the literal it denotes, whether declared in the unit or imported through `uses`, and one defined
from another follows the chain; a constant of any other type (a refined one, a `String`) and a
computed value are not read. Because the attack reaches the edges of a range, a contract
or property can fail on a boundary value.

A **refinement narrows the draw**: `Int where InRange(a, b)` stays in `[a, b]`, `Float
where InRange(…)` in its range, `String where MaxLength(k)` within `k` characters, and
so on. A plain `Int`'s draw reaches the safe-integer limits only through its boundary
values, so a property that adds or multiplies two generated `Int`s can lose precision at the
limit (property bodies use plain `number` arithmetic, so `n + 2 - 2 == n` fails at `2⁵³ − 1`
by rounding, silently, not by a fault): that is a finding about the claim, not about the
generator.


The plain rows are what a bare `for all x: T` draws. A record field of that type
draws from the same range, but without the boundary values or shrinking: a record
is led by its all-default value and is not shrunk. A refined `Decimal`, `Float` and
`Int` take their bounds from the refinement.

A recorded seed is meant to be replayed on the release that recorded it: another release may draw
different values, and the seed may then reproduce a different failure (or none).

Records and sums containing these types are generable too, including a type that recurses through one (`Tree = { children: List[Tree] }`): the empty collection and `None` end the recursion. A counterexample prints as it is
written (`[0,0,0]`, `Some(0)`, `Set.of([…])`, `Map.of([…])`). When a binding cannot be generated,
`bynk.val.needs_pin` names the path to the part that cannot, for example
``Order.lines`: `Slug`: `Matches("…")` uses a lookahead``.

A type must be **refinement-generable** to appear in `for all` (or `Val`): a
`String where Matches(re)` whose pattern the walk cannot honour, and a `Cron`
refinement, have no generator and must be pinned instead (a bare `Val` still pins every
`Matches`, `IsoDate` and `Cron`: only a `for all` draws them); an **agent**
cannot be generated (`bynk.val.agent_not_generable`) — behavioural agent testing
over handler sequences is planned.

**When a `property` earns its keep.** Reach for a `property` when a claim should
hold across a *range* of inputs — a relationship between inputs and an output
(monotonicity, a round-trip, an ordering). Reach for a `case` when one specific,
named scenario is the point. A `property` that merely re-checks a refinement its
type already guarantees (e.g. `for all q: Quantity { expect q >= 1 && q <= 1000 }` when
`Quantity` is `Int where InRange(1, 1000)`) proves nothing and is flagged
`bynk.property.restates_refinement`. The check is conservative and syntactic: it fires
when the property's one `expect` is exactly an end of the refinement over the bound value, or
the `&&` of such ends. It reads `Positive`, `NonNegative`, `InRange`, `AtLeast` and `AtMost`
as `v >= x`, `v > x - 1` (lower end) and `v <= x`, `v < x + 1` (upper end), and
`MinLength`, `MaxLength`, `Length` and `NonEmpty` the same way over `v.length()` (`Length(n)`
also as `v.length() == n`, `NonEmpty` also as `v != ""`). One end alone counts, as `v > 0` does
for `Positive`. A weaker or stronger bound, an off-by-one, an `||` and a mirrored comparison
(`1 <= v`) are not flagged.

On failure a property reports the case count, the run's root seed, and a **shrunk**
counterexample with a copy-paste reproduce line — see
[Run your tests](/book/guides/testing/run-tests/) and
[`bynk.val.*` errors](/reference/diagnostics/#value-fabrication).

## History properties — `for all run: History[Agent]` {#history-properties}

A `property` generates *values*; a **history property** generates a *run* of an
agent. `for all run: History[Wallet]` binds `run` to a generated, driven
call-history of the `Wallet` agent — the generative sibling of `property`, spanning
values *and* whole behaviours:

```bynk,fragment
suite demo.wallet {
	property "no accepted spend without a prior accepted top-up" {
		for all run: History[Wallet] {
			expect run.all((s) => (s.call is Spend && s.accepted)
				implies run.upTo(s).any((p) => p.call is TopUp && p.accepted))
		}
	}
}
```

The runner:

1. **generates** a bounded random sequence of `Wallet`'s handler calls — each
   handler chosen uniformly, each argument drawn from its parameter's refinement
   domain (the same generator, seed, and shrinker a value `for all` uses), or
   [reused from an earlier call](#history-reuse) in the same sequence;
2. **drives** the sequence against a **fresh** `Wallet` from its initial state,
   invoking the **real** handlers and their real invariants — so every state in
   `run` is one a handler actually reached (reachability by construction, never a
   fabricated state);
3. **binds** `run` and evaluates the predicate; on failure it reports the seed and a
   **shrunk minimal failing sequence**.

### A history is a `List[Step]`

`run` is an ordinary `List` — assert it with the surface you already know (`.all` /
`.any` / indexing / `.length()`), exactly as [`trace(Cap.op)`](#observation) is a
`List`. There is no temporal vocabulary: "always P" is `run.all((s) => P)`,
"eventually P" is `run.any((s) => P)`, and "P before Q" is a quantified prefix check
via `run.upTo(s)` (the history strictly before step `s`). Each `Step` carries:

| Field | Type | Meaning |
|---|---|---|
| `.call` | a sum over the agent's handlers (`Spend { amount }`, `TopUp { amount }`) | which handler ran, with its generated arguments — matched with `is` / `match`. The variant is the handler name with its first letter upper-cased. |
| `.accepted` | `Bool` | whether the handler **committed** a new state (vs. rejected — an `invariant` / `transition` refusal leaves the state uncommitted) |
| `.old` / `.new` | the agent's state | the committed old→new pair (the same `old`/`new` a `transition` sees), so a step is a reached edge of the state graph |

### Calls that refer to each other {#history-reuse}

A handler keyed by an id an earlier call introduced (a `commit` or a `release` of an
order that a `reserve` made) is only exercised when two calls name the same id, which
two independent draws almost never do. So when a call's argument is drawn, with
probability one half it **reuses a value already drawn earlier in the same sequence for
a parameter of the same type**, if there is one, and is drawn fresh otherwise. "The same
type" is nominal, as the checker has it: an `opaque` type and the type it wraps are
two types, and so are two named types that do not alias. A sequence of
`reserve`, `commit` and `release` calls on one order is then an ordinary one, and a property over
it can fail.

```bynk,fragment
suite shop.inventory {
	property "a release never finds a hold" {
		for all run: History[Inventory] {
			expect run.all((s) => !(s.call is Release(_) && s.new.available > s.old.available))
		}
	}
}
```

Over an `Inventory` whose `reserve`, `commit` and `release` take an `OrderId` (an
`opaque String where NonEmpty`), this property is false, since a release after a reservation
puts stock back, and it fails with a shrunk sequence such as `[Reserve("n", 1), Release("n")]`.
Before arguments were reused it passed, because no generated release ever named an order that
held stock.

Generation stays deterministic for a seed. A value that a call reused shrinks in the call that drew
it and in every call that reused it, together (so the link between the calls survives shrinking);
two draws that happen to be equal are not linked. When the linked shrink no longer reproduces the
failure, each call's argument shrinks on its own.

### What the runs reached {#history-reached}

A passing history property says nothing about a handler whose generated calls never did
anything. When a handler that can write state was generated but none of its steps changed the
agent's state (`old` and `new` differ) in any run, the report says so under the `✓` line, in the
style of the note a [`property`](#properties) gives when its `where` rejected draws:

```text
  ✓ the count only grows
    passed after 60 runs; no generated `Rewind` step changed the agent's state (seed 0x5f3a)
```

The calls are drawn at random, so a handler that rarely changes the state can be named in one run
and not in the next, with nothing changed in the project. `bynk test --seed 0x5f3a` draws the same
calls again and gives the same note. A handler named in every run is one the generated calls
rarely or never bring to a change, so cover it with a `case`.

Two or more handlers are named together (`` `Commit` or `Release` ``). A handler that cannot
write state (a query) is never named, and a failing property prints no such line: the failure is
the news. A generated sequence that overflows `Int` is set aside and another drawn, and the same
line counts them. Under `--format json` a passing history property's case carries `"reached"`, one entry
per handler in declaration order with `"handler"`, `"steps"` (how many calls of it were
generated, over every run) and `"changed"` (how many of those changed the state), after `"ran"`.
A change to the stored layout version a fresh agent stamps on its first commit is not a change
of the agent's state.

### Rules

- `History[T]` requires `T` to be an **agent** — only an agent has handlers to
  sequence and reachable states to observe (`bynk.history.not_an_agent`). It is
  legal **only** in `for all` position inside a `property`; anywhere else it is
  `bynk.history.outside_property` (it is a generator, not a value type).
- The agent must be **drivable**: every handler parameter must be
  refinement-generable, else `bynk.history.not_generable`.
- A history property carries **no** `as` — it runs in-process against the real
  handlers, on the generative, flake-free tier ([tiers](#tiers-the-as-tier-clause)
  are `case`-only). Capability seams a driven handler calls are still recordable and
  still [`stub`](#stub)-stubbable, so observation and test doubles compose
  inside a driven run.
- A history property that merely restates a declared `invariant` / `transition`
  (e.g. `run.all((s) => s.new.balance >= 0)` when the agent carries `invariant
  nonneg: balance >= 0`) re-checks a guarantee every reached state already has, and
  is flagged `bynk.history.restates_invariant` (a conservative, syntactic check).

**The bounded-reach ceiling.** A history property is a runner *sample* over
bounded, generated runs — never a proof. **Unbounded** liveness ("eventually P" over
an infinite run) is deliberately *not expressible*: a bounded run can only witness
bounded reach. This is the design choice that keeps history properties cheap and
flake-free and out of model-checking territory. An always-on-every-path guarantee, if
you need one, belongs to a policy / `system`-tier guarantee, not a history property.

On failure a history property reports the run count, the run's root seed, and a
**shrunk minimal sequence** with a reproduce line — see
[`bynk.history.*` errors](/reference/diagnostics/#history-properties). Single-agent
histories are the v1 surface; multi-agent / cross-context protocols are a named
follow-on.

## Contracts — `requires` / `ensures` {#contracts}

A **contract** is the invariant predicate attached to a function. Between a pure
function's return type and its body, declare any number of named `requires`
(preconditions) and `ensures` (postconditions):

```bynk
commons commerce.money

fn discount(p: Int, pct: Int) -> Int
	requires p_nonneg: p >= 0
	requires pct_in_range: pct >= 0 && pct <= 100
	ensures never_above: result <= p
	ensures never_negative: result >= 0
{
	p - (p * pct) / 100
}
```

- **`requires <name>: <pred>`** is a precondition over the parameters. `result`
  is **not** in scope (`bynk.contract.result_in_requires`).
- **`ensures <name>: <pred>`** is a postcondition over the parameters **and**
  `result` — the return value (the awaited element for an `Effect` return).
  Outside an `ensures`, `result` is an ordinary identifier.
- Each predicate is the **same predicate surface** as a `case`, a `property`, or
  an `invariant`: a pure `Bool` with `implies`, `is`, operators, and pure methods
  — no effects, capabilities, `expect`, or `Val`
  (`bynk.contract.impure_predicate`, `bynk.contract.not_bool`).
- A record literal in a clause must be **parenthesised**: `requires r: (p == P { x: 1 })`.
  The `{` after a clause opens the function body, so a bare `P { … }` is not read
  as a record construction there (as in an `if`/`match` condition).

**Checked at two points, for free.** A contract needs no test to run:

1. **At every call** in the dev/test build, a call-site guard checks each
   `requires` on entry and each `ensures` on exit, throwing a contract failure
   that names the clause and the offending arguments/`result`. The guard is
   **stripped from the deploy build** (`bynk compile`) — contracts add no
   production cost and never change production behaviour.

   A clause that is an `&&`, `||` or `implies` also names the part that failed, as a failed
   `expect` does. A clause `a && b` is checked as the guards `a` then `b`, in that order, so the
   failure names the one that did not hold (`failed: result < 5`); a failed `a || b` says
   `none held:` and names each disjunct; a failed `p implies q` says `the antecedent held: p`
   and names `q`. What it prints is fixed when the code is built, from the source of each part,
   and nothing is evaluated again: the values are the arguments and `result` the message
   already shows. An agent `invariant` keeps its message (the agent and the invariant, never
   a value): it runs in the deployed Worker, where agent state stays out of the logs,
   so it is not extended
   to name a part.
2. **By the runner.** For every contracted function reachable from a test target,
   the runner **generates** arguments over the parameter domains (the same engine
   `for all` uses — boundary-inclusive, seeded, shrinking), **filters** them by the
   `requires` (exactly as a `for all … where` does — inputs failing a precondition
   are discarded), calls the function, and checks the `ensures`. A failure reports
   the case count, the seed, and a shrunk counterexample with the same reproduce
   line a `property` gives. A contract is a property that is always on.

   The runner attacks a function wherever the generator can draw every parameter: a
   primitive or refined primitive, and a **record, sum type, list, set, map or `Option`**
   (refined collections too) and any nesting of them, drawn by the same engine `for all`
   uses. A contracted function it does not attack is **guard only**: point 1 still holds,
   so its `ensures` are checked at every call a test makes, but nothing generates arguments
   for it. That is the case for an **effectful return**, a **method**, and a parameter
   the generator **cannot inhabit**: a `Cron` or an unsupported `Matches` refinement,
   a `Result`, or a type that does not bottom out within the generator's depth. The run
   says so, after the suite's cases, one line per function:

   ```text
   demo.c:
     ✓ the contracted functions answer
     ✓ contract times
     · contract Qty.double (guard only: a method)
     · contract viaResult (guard only: a parameter the generator cannot inhabit (`Result[Int, String]` has no generator))
   ```

   The line is not a case: it is not run, not counted in the totals, and does not fail
   the run, and `--case` leaves the printed line out (the JSON document still carries the
   list, as it does for any suite it reports). `bynk test --format json` carries the same list as
   the suite's `guard_only` (`[{"name": "contract Qty.double", "reason": "a method"}]`),
   a key a suite with none omits, and `--no-run --format json` lists it before any run.
   A function with no `ensures`, or with no parameters (nothing to generate), has no line.
   A claim about a guard-only function can still be generated: state it as a `property`
   over the same arguments (`for all`).

**`ensures` vs `property`.** A claim about *one* result belongs in `ensures` —
checked everywhere and generated for free. A `property` earns its keep only when
the claim is **relational or spans calls** (monotonicity, a round-trip) — which no
per-call postcondition can express. A `case`/`property` that merely restates a
contract already declared at the source is redundant and flagged
`bynk.contract.restated_by_test`. The check is conservative and syntactic: it fires in a `case` or in a `property`'s `for all` body, whether the result is bound first (`let r = f(x)`) or the `expect` calls `f(x)` directly, and it compares clauses that use `is` and `implies` structurally. A different argument, constant or pattern is not a restatement.

See [`bynk.contract.*` errors](/reference/diagnostics/#contracts).

## Step invariants — `transition` {#transitions}

Where an `ensures` constrains one function *call* and an `invariant` constrains one
committed *state*, a **`transition`** constrains the *move* between two committed
states — declared on the agent, over the `old`/`new` state pair:

```bynk,fragment
agent Order {
  key id: OrderId

  store status: Cell[OrderStatus] = Pending

  transition paid_is_terminal:
    old.status is Paid implies new.status is Paid

  on call pay() -> Effect[()] {
    status := Paid
    ()
  }
}
```

A `transition` is checked at the **commit boundary**, from the second commit
onward (the genesis commit has no `old` and is skipped), so — like an invariant —
it is carried by the agent and inherited by *every* `case` for free, at every tier;
you never write a test for it. It is **not** attacked by the runner: a fabricated
agent state is valid but not necessarily reachable, so behavioural generation over
transitions is a runner-driven handler-sequence concern, not value fabrication.

Full reference: [Agent invariants → Step invariants](/reference/agent-invariants/#step-invariants).
See [`bynk.transition.*` errors](/reference/diagnostics/#transitions-step-invariants).

## Observation — `expect Cap.op called …` {#observation}

An observation's subject is a capability operation, or a [stubbed consumed
service](#stub-services) (`expect Pay.authorise called once`).

Where the rungs above assert over *values* and *state*, observation asserts over
*interaction*: that the unit under test called a capability, with what arguments,
how many times, and in what order. Because a capability is injected at a known
seam, its calls are **recorded automatically** in the test build — a
pure-observation `case` needs no `stub` or setup at all:

```bynk,fragment
suite orders {
	case "an oversized order is rejected and logged" {
		let r <- place.call(50000)
		expect r is Err(_)
		expect Logger.log called once with msg == "rejected: amount too large"
		expect Store.put never called  // a rejected order writes nothing
	}
}
```

The subject is a **`Cap.op` reference** — the capability and one of its operations,
*named, not called* (no argument list). The sugar forms are:

| Form | Holds when |
|------|-----------|
| `expect Cap.op called` | at least one call |
| `expect Cap.op never called` | zero calls |
| `expect Cap.op called once` | exactly one call |
| `expect Cap.op called <n> times` | exactly `<n>` calls (`<n>` an integer literal) |
| `expect Cap.op called with <pred>` | at least one call whose arguments satisfy `<pred>` |
| `expect Cap.op called <n> times with <pred>` | exactly `<n>` calls, and they match |
| `expect A.op before B.op` | both occurred, and the first `A.op` precedes the first `B.op` |

A generic operation is observed per type argument: `expect Idempotency.dedup[Int]
called once` counts only the calls made at `Int`. Without the type argument an
observation counts the calls at every type argument.

`before` compares the order calls were **issued** in, not the order they finished.
Inside a [`par` block](/reference/capabilities/#par) the first call of each
binding is issued in source order, so between two bindings' first calls it is
source order; a later call inside a composite binding (a function that makes
several calls) is issued when its earlier ones complete, so it follows completion
order. Neither is evidence that one effect finished first, and a test that needs
completion order is testing a race: write it against a stub that controls it.

A **`with` predicate** is the ordinary predicate surface with the operation's
parameters in scope by their declared names (`Logger.log(msg: String)` → `msg`), so
`with msg == "…"` reads directly; it must be pure `Bool`. It is checked against
every recorded call, so an effectful call inside it is refused
(`bynk.observe.impure_with`) rather than run once per call.

For anything the sugar does not cover, the **escape hatch** binds the recorded calls
as an ordinary value:

```bynk,fragment
let calls = trace(Logger.log)
expect calls.length() == 2
expect calls.all((c) => c.msg.length() > 0)
```

`trace(Cap.op)` yields a `List` of per-operation call records in call order — each
record's fields are the operation's parameters (`{ msg: String }` for `Logger.log`)
— so it is asserted with the `List` surface you already know (`length()`, `all` /
`any`, indexing). There is no test-only iteration construct: "for every recorded
call …" is `calls.all((c) => …)`.

A parameter that is a [`Secret` or an `Authorization`](/reference/bynk-capabilities/#the-secret-type) is
not recorded: its field is simply absent from the record, so a case that traces a call sees every
other argument and never the secret.
A `with` predicate cannot name one: the name is refused, and says why
(`bynk.observe.unrecorded_argument`: "`token` is a `Secret`, which a call record does not hold"), so the
mistake is found by `bynk check`, not later in generated code. The parameter still shadows an outer
name of the same spelling, as every parameter does, so a case's own `let token = …` is not read in
its place: it is refused too, never quietly compared. The same goes for `trace`, whose
record has no field for it. Compare the arguments that are recorded, or assert on what the secret
did (the call's result, or the state it changed). A name a lambda in the predicate binds is its own
and is not affected.

**A failed observation lists the calls that were recorded.** The claim says what was expected;
the report adds what the harness saw, so a count that is off by one, or a `with` that matched
nothing, is not a guess:

```text
✗ a placed order charges the total
  expect Pay.authorise called once with amount == 7500
  recorded: 2 calls
    { order: "o1", amount: 2500 }
    { order: "o2", amount: 2501 }
at tests/shop/placing.bynk:34:9
```

Each call prints its arguments under the operation's parameter names, as the other failure reports
print a value (a `Decimal`, a `Duration` or an `Instant` as Bynk writes it). A call made at a type
argument (`Idempotency.dedup[Int]`) says which (`at [Int]`). When nothing was recorded it says
`recorded: no calls`. A list longer than twelve calls is cut there, and says how many were cut
(`… 3 more calls`); an argument printed at more than 2,000 characters is cut as a comparison's
operand is, naming how many characters were cut. A failed `before` lists the calls of both operations in the order they were
issued:

```text
✗ stock is reserved before the card is charged
  expect Stock.reserve before Pay.authorise
  recorded, in the order issued:
    Pay.authorise { order: "o1", amount: 2500 }
    Stock.reserve { sku: "a" }
```

and, when one of the two was never called, says so with a line of its own
(`(no calls to Stock.reserve)`); when neither was, it reads `recorded: no calls to
Stock.reserve or Pay.authorise`.

A `Secret` or an `Authorization` an operation takes is left out of the list, as it is left out of
the record `trace` yields; the other arguments are shown. One held inside another argument (a
`Request`'s `authorization`) prints as the fixed `<secret>` marker a secret prints as. The report
is built only after the claim has failed, from the calls the claim counted, and is for the
statement form of `expect`. `--format json` carries the whole list, uncut, as the case's `actual`,
in the same printed form (`[{ order: "o1", amount: 2500 }, …]`; for `before`, each call is
prefixed with its operation, in issue order), with no `failed` or `operands`.

### Assert on a credential {#assert-on-a-credential}

A request's `authorization` is an `Authorization`, which has no text in the program, and `==` on one
is refused (comparing text is variable-time). A suite checks it with `matches(other)`, which compares in
constant time as `Secret.matches` does, against an `Authorization` it builds from a `Secret`. The
request is an argument the record holds (a top-level `Authorization` parameter is not recorded), so the
`with` predicate reads it by its parameter name:

```bynk,fragment
case "the request carries the installation token" {
	let r <- sync.call(1)
	expect Fetch.send called once with req.authorization.any((a) => a.matches(Secret.of("ghs_test").bearer()))
}
```

`Secret.of("…")` is allowed in a test case, so the case spells the credential it expects. When the
check fails, the report lists the call with the credential as `<secret>`, never its text. For a
structured check, such as reading a JWT's claims, `reveal()` returns the text, inside a test case
only (`bynk.secret.authorization_reveal_outside_test` elsewhere):

```bynk,fragment
expect Fetch.send called once with req.authorization.any((a) => a.reveal().startsWith("Bearer ey"))
```

Recording is emitted **only** under `bynk test`; the deploy build calls the seam
directly, so observation adds no production cost. Observation is *scenario-specific*
— a claim about one case; a *universal* guarantee ("every payment audits, on every
path") is a policy, not a test.

See [`bynk.observe.*` errors](/reference/diagnostics/#observation).

## System tests — a flow across Workers {#system-tests}

A `case as system` exercises a **flow across several contexts**, each stood up as
the Worker it actually deploys as — so the real cross-context wire (serialise →
JSON → deserialise → structural projection) is under test, which the in-process
tiers never touch. Its participants are **inferred** from the unit under test's
`consumes` graph, so there is nothing to wire by hand:

```bynk,fragment
suite checkout as system {
	case "small order authorises across the wire" {
		let r <- shop.orders.place(100)
		expect r is Ok(_)
	}
}
```

- A case calls into a participant by **qualified name** —
  `shop.orders.place(100)` (a service) — exactly as a cross-context caller would.
  The call travels a simulated Service Binding into the target Worker; any further
  cross-context calls it makes (e.g. `orders → payment`) cross the wire too.
- The inferred set must span **at least two contexts** (the target and a consumed
  one); otherwise `bynk.tier.system_needs_wire`. The closure under `consumes` is
  derived automatically, so a consumed context can never be left unwired.
- A `stub` is not legal at `system`, suite- or case-scoped
  (`bynk.stub.at_system`). Each participant runs as the Worker it deploys as, and
  that Worker builds its own capability providers, so there is no seam to put a
  double in. A case that needs a stubbed seam stays at `unit` or `integration`.

Cross-context capabilities (`given B.Cap`) are wired as in production: the
provider is instantiated locally in the consumer Worker.
**Agents** (Durable Objects) work too: a participant's agents are backed by
in-memory Durable Object instances — same key, same instance **within a case**;
state starts empty and is **fresh per case**. See
[Test tiers](/book/guides/testing/integration/).

`bynk test` runs `system` cases in plain Node alongside the in-process tiers — it
compiles the inferred participants in workers mode under `out/workers/`, stands
them up in-process, and routes the real wire between them. No
`wrangler`/`miniflare` needed.

## Doc examples {#doc-examples}

A fenced `bynk` block in a doc-block is a **doc example**, and `bynk test`
checks it. The block becomes a `case` in a synthetic `suite` that targets the
unit declaring the doc, so it has that unit's scope and the usual test
semantics. The checks run after the project itself compiles, and a failing
example fails the run before any test runs.

A fence of statements and expressions (an `expect`, a `let`) is the body of the
`case`. A fence of declarations (`type`, `fn`, `capability`, …) is checked as a
sibling `commons` of its own, which `uses` the declaring unit when that is a
`commons`, so the example may build on it. A declaration fence in a `context`
is checked in a copy of the context with the fence's items added. An item that
redeclares a name the context already has replaces that declaration in the
copy, so a doc on `type Order` can show `type Order = …`. Only diagnostics
inside the fence are reported, not an error the replacement causes elsewhere.
Use `bynk fragment` to opt a fence out. A fence that is neither is a parse error at the fence.

Doc examples are **type-checked, not run**, unless marked `bynk test` (below). A
diagnostic is reported at the example's own line in the source file, with its
usual category.

### Running an example {#doc-examples-run}

Mark a fence of statements `bynk test` to run it too. It becomes an ordinary
case, named `doc example <file>:<line>` after its opening fence, in the suite of
the unit that declares the doc. It appears in `--no-run --format json` discovery
and in a run's output beside the unit's own cases, and a failing `expect` is
reported at its own line and column in the source file:

````text
---
Doubles a number.

```bynk test
expect double(2) == 4
```
---
fn double(n: Int) -> Int { n * 2 }
````

In the `--format json` and `ndjson` output a doc example's case carries
`"origin": "doc"`, after the case's other optional fields. No other case has an
`origin` field, so a reader treats a missing one as an ordinary `case`, and a
document with no doc examples is unchanged.

`bynk test` is for an example that makes sense as a test: its `expect`s are the
assertions. A fence of declarations marked `bynk test` is checked, as above, but
has no case to run. A fence without the mark stays check-only, so a doc can show
code that is correct but shouldn't run (it needs a stub, say) without a case
failing.


The fence's info string decides what happens. The first word must be `bynk`, and
further words follow after a space or comma (`bynk ignore` and `bynk,ignore` are
the same):

| fence | effect |
|---|---|
| `bynk` | type-checked |
| `bynk test` | type-checked, and run as a case |
| `bynk ignore` | skipped |
| `bynk fragment` | skipped: a partial snippet with no scope to check against |
| `bynk fail` | skipped |
| any other language | not looked at |

Only `---` doc-blocks on a `commons` or `context` hold examples. See [Write
examples that stay true](/book/guides/program-structure/document-your-code/#examples).

## Smoke tests — `bynk test --smoke` {#smoke}

`bynk test --smoke` writes a `system` suite for each context with a `from http`
service, and runs it instead of the project's own suites. The cases use only
the surface above: arguments from [`Val`](#val), a [`by`](#call-site-by)
principal, a [`Wire`](#driving-a-rejection-with-wire) body and
[`by Nobody`](#failure-principals). For a route `PUT /cart/:sku` guarded by
`by u: User`, `bynk test --smoke --print` shows:

```bynk,fragment
case "smoke: PUT /cart/:sku answers" {
  let r <- api.PUT("/cart/:sku", Val[Sku], Val[Item]) by User(Val[UserId])
  expect !(r is ServerError(_) || r is NotImplemented(_) || r is BadGateway(_) || r is ServiceUnavailable(_) || r is GatewayTimeout(_))
}
case "smoke: PUT /cart/:sku rejects a malformed body" {
  let r <- api.PUT("/cart/:sku", Val[Sku], Wire("{not json")) by User(Val[UserId])
  expect r is Rejected(_)
}
case "smoke: PUT /cart/:sku refuses no credential" {
  let r <- api.PUT("/cart/:sku", Val[Sku], Val[Item]) by Nobody
  expect r is Rejected(Unauthorized)
}
```

- **answers** is made for every route. It passes unless the answer is a 5xx,
  even one the handler builds itself: its input is valid by construction.
- **rejects a malformed body** is made for a route with a JSON `body` (not a
  [`@raw`](/reference/http/#raw-request-bodies) one). On a service with
  `on rejected`, a rendered `400` (`Handled(BadRequest(_))`) passes too.
- **refuses no credential** is made for a route whose actor isn't public.

A route's `headers` argument is built from the type the route declares: an empty
`RequestHeaders` for the raw view, and for a record the router decodes
(`headers: UploadHeaders`) a `Val` of it, which fills each field within its
refinement. A streamed upload's `Stream[Bytes]` body is one chunk of a byte.

In a smoke run decoding is strict: a status no `HttpResult` carries, or a JSON
body that doesn't decode as the route's declared type, fails the case. A route
`Val` can't fill (a `Matches` type, in a path parameter or a header record's field, or a principal it can't build) is skipped and
named with the checker's reason. An `answers` case that gets a non-5xx status
its route doesn't declare still passes, with a
`bynk.test.smoke_undeclared_status` warning naming the route, the status and
the declared statuses. See
[Smoke-testing every route](/reference/tooling/bynk-cli/#smoke-testing-every-route) for
the flags, and for which routes run against a deployment. To smoke a deploy you
have just made, add
[`--deployed <environment>`](/reference/tooling/bynk-cli/#right-after-a-deploy).

## Running

```sh
bynk test .
```

`bynk test` compiles the project (including tests), type-checks the output with
`tsc`, and runs it with Node — both must be on your path. `--no-run` emits the
TypeScript without running it. Exit code is non-zero if any test fails.

If `tsc` rejects the generated TypeScript, that is a compiler bug, not a problem
with your tests. `bynk test` reports it as `bynk.codegen.tsc_failed` at the Bynk
source line the failing generated line came from, with the `tsc` error and the
generated line attached, so you can report it. Under `--format json` it is a
`compile` error whose `diagnostics` hold those lines and whose `stderr` holds the
raw `tsc` output. `bynk check --emit` runs the same `tsc` step without the
tests.

A project that declares no tests is not a failure by default: `bynk test` prints
`warning: no tests found in <dir>` on stderr and exits 0, so a library or a
freshly scaffolded project can run it before it has tests. Pass
`--require-tests` to make that an `error:` with exit code 1, so CI does not pass
a project that never wrote a test. It applies with `--no-run` too, so a
discovery-only step can enforce it. At a workspace root, every member must
declare at least one test.

### Debugging under Node (`--inspect`)

`bynk test --inspect` launches the test runner under Node's inspector
(`node --inspect-brk`) and prints an inspector URL:

```sh
bynk test . --inspect
# → Debugger listening on ws://127.0.0.1:9229/…
```

The inspector uses Node's default port, 9229, when it is free. If another
process already holds 9229, it takes a free port instead and says so; attach to
the URL it prints.

Attach any JavaScript debugger to that URL (VS Code's built-in Node debugger,
Chrome DevTools, …). Breakpoints set in your **`.bynk` sources** bind and pause
there — the compiler emits source maps and, under `--inspect`, runs
the emitted TypeScript directly so those maps resolve breakpoints back to `.bynk`.
This requires **Node ≥ 22.6** (it relies on Node's TypeScript type-stripping) and
does not run `tsc`. Breakpoints bind on the statement you click — both in the code a
test exercises and **inside the test body itself** (test-case and
handler bodies are mapped per statement). A one-click VS Code launch is in progress.

### Logs {#case-logs}

A `system` case runs the deployable Worker in the runner's own process, so the Worker's
`Logger.*` calls and `console.*` writes would land among the result lines, and where they landed
depended on timing. A run that has a `system` suite keeps them with the case (a run of
`unit` and `integration` suites only has none to keep: their platform `Logger` is a
[recording double](#platform-doubles) that prints nothing). Each case's console lines
(`debug`, `info`, `log`, `warn`, `error`; an object is one line of JSON) are held until the case
finishes, and a case that wrote logs waits for further ones until 50 ms pass with no new line, or
500 ms in all, whichever is first. A case that wrote none never waits.

- A **passing** case prints no logs.
- A **failing** case prints them, indented, under its failure report, after a `logs:` label, each
  line marked with its level (`[error] charged`).
- `--logs` prints every case's logs that way, passing ones included.
- `--format json` and `--format ndjson` always carry a case's `logs` (`[{ "level", "text" }]`,
  after `actual`, `cases` and `ran`; omitted when empty).
- A line that arrives after its case has reported is printed under `logs (unattributed):` at the
  **end of its suite**, never between results, and is the suite's `unattributed_logs` in the
  document. It is labelled with the case that caused it (`[case "name"] [log] …`; `case` in the
  document), because each case runs in its own async context, which follows the Worker's timers,
  `waitUntil` work and promises whatever the timing; long-lived work started in a case keeps that
  case's context, so its later lines are labelled with it too. A suite waits one quiet window for
  such lines if any of its cases wrote logs. A line with no case context is the running case's if a
  case is open, and otherwise prints as it would without `bynk test` (the runner's own output).
- A line that arrives after its **suite** has reported (a timer outliving its suite) is written to
  standard error when the run ends, under `logs (unattributed, after their suite):`, labelled with
  its suite and case. It is never written to standard output, so it cannot corrupt `--format json`
  or `ndjson`, and is not in the document.

Which lines land where is exact for lines that arrive in the windows above; where a late line
arrives relative to a window depends on timing, though its label does not. An `Error` is written as
`Name: message`, without its stack, which carries paths that differ between machines. A remote run
(`--against`) captures none: its Workers log in their own process, and `bynk dev`'s output stays in
`.bynk-dev-<n>.log`. Case names are unique across a target, so a case's logs are one case's.

### Machine-readable output (`--format json`)

`bynk test --format json` emits a single pinned JSON document of results
instead of the human ✓ / ✗ output — one `suites` array of `{ name, kind, cases }`,
each case `{ name, outcome, message?, location? }` with `outcome` one of `"pass"`
or `"fail"`. A case that failed an `expect … is …` (or a `match`-arm `expect false`)
also carries `actual`: the whole value tested, as the message prints it, where the
message shows at most 2,000 characters of it. A case that failed an observation
(`expect Pay.authorise called once …`) carries as its `actual` the calls the harness recorded,
all of them, in the printed form of the [report](#observation) (the message cuts the list at
twelve). It is absent when the subject shows its
type instead, or is redacted. A case that failed an `expect` over `&&`, `||` or `implies` also carries `failed` (the source
of each leaf that failed, in order) and `operands` (a list of `{ expr, value }` for the names
read inside a computed side of a failed comparison), both absent otherwise.
A project that doesn't compile yields `error.kind == "compile"`
(the diagnostic lines); a runner that crashes mid-stream yields
`error.kind == "runtime"` with the observed prefix and captured stderr. A project
with no tests yields an empty `suites` array, or, under `--require-tests`,
`error.kind == "no_tests"` and a non-zero exit.

A project that takes [snapshots](#snapshots) gains a last field, `snapshots`: `{ "written", "updated", "obsolete" }`, the counts of snapshots the run wrote, updated and found obsolete (deleted, under `--update-snapshots`).

Add `--no-run` for **discovery**: `bynk test --no-run --format json` lists every
suite and case **without running them** — a pure compile (no `tsc`, no Node, no
`out/` written). Each case carries `outcome: "discovered"` and its declaration
`location` (the `case "…"` name). The suite/case names match a normal run's, so a
consumer can list tests first and fold in pass/fail from a later run. This is how
the VS Code Test Explorer populates its tree before you run anything.
