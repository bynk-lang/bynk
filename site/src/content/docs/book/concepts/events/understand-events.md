---
title: Understand events
---
A context sometimes needs to tell other contexts that something happened,
without knowing — or caring — who is listening. Bynk's `event`/`Events`/`from
Events(E)` trio is in-system pub-sub: one context declares a typed fact and
emits it, any number of others subscribe to it, and the compiler — not your
code — wires the delivery.

This page is the mental model for the emit/subscribe core (slice 0),
subscription pattern filtering (slice 1), the runtime envelope (slice 2),
event field defaults (slice 3a), `@schema(N)` event versioning (slice 3b),
the cross-build schema registry that verifies it (slice 3c), and
version-aware dispatch with `via schema(N)` (slice 4) and its ranges (slice 4b).
For the track's remaining scope (replay), see
[Versioning & roadmap](/project/versioning-and-roadmap/).

## The three pieces

```mermaid
flowchart LR
  A["commerce.order<br/>event PaymentConfirmed"] -->|"Events.emit[E]"| B["queue per subscriber"]
  B -->|"delivered"| C["commerce.notifications<br/>from Events(E)<br/>on event(e: E)"]
```

- An **`event`** is a typed fact, declared inside a context — a record shape,
  nothing more:

  ```bynk
  context commerce.order

  exports transparent { PaymentConfirmed }

  event PaymentConfirmed = {
    orderId: String,
  }
  ```

- **`Events`** is the first-party capability that emits one: `Events.emit[E](value)`,
  `given Events` on the handler. Like every generic capability operation
  whose arguments determine its type parameter (`Idempotency.remember`, see
  [First-party `bynk` capabilities](/reference/bynk-capabilities/)), the
  type argument is inferred from `value`; writing `Events.emit[E](value)` means the same.

  ```bynk,fragment
  service markPaid {
    on call(orderId: String) -> Effect[()] by Caller given Events {
      Events.emit[PaymentConfirmed](PaymentConfirmed { orderId: orderId })
    }
  }
  ```

- **`from Events(E)`** is a service protocol — the seventh member of the closed
  protocol set alongside `call`/`http`/`cron`/`queue`/`websocket`/`email`. A service
  with this protocol has exactly one handler, `on event`, and is not called
  directly; it runs whenever a matching event arrives. A subscriber is delivered
  one event at a time, so it has no batch form: `on batch` is for a `from queue`
  consumer (`bynk.queue.batch_on_event_subscriber`).

  ```bynk,fragment
  context commerce.notifications

  consumes commerce.order
  consumes bynk { Logger }

  service OnPayment from Events(PaymentConfirmed) {
    on event(e: PaymentConfirmed) -> Effect[()] given Logger {
      Logger.info(e.orderId)
    }
  }
  ```

  With no pattern on the header, every emission of `PaymentConfirmed` reaches
  every subscriber of `PaymentConfirmed`. A subscriber that wants only some
  of them names them with a pattern, and on Workers the others are never sent
  to it — see the next section.

## Filtering delivery with a pattern

A subscription may narrow which emissions it receives with a structural
pattern on the payload:

```bynk,fragment
context commerce.notifications

consumes commerce.order
consumes bynk { Logger }

service OnDomesticPayment from Events(PaymentConfirmed { region: Region.Domestic, .. }) {
	on event(e: PaymentConfirmed) -> Effect[()] given Logger {
		// e.region is NOT statically Region.Domestic here — e is
		// PaymentConfirmed as always. Only *delivery* is filtered: this
		// subscriber only runs for emissions where region == Domestic.
		Logger.info(e.orderId)
	}
}
```

A pattern lists a subset of the event's declared fields; listing any field
requires a trailing `..` (`from Events(E { })` is rejected — use the bare
`from Events(E)` form for an unfiltered subscription). A field's value is a
literal (`Int`/`String`/`Bool`) or a nullary sum-type variant, written bare
(`Domestic`) or qualified (`Region.Domestic`); a variant that carries a
payload is rejected — matching only the tag while ignoring a payload would
silently admit emissions the pattern looks like it should exclude. Multiple
listed fields compose with AND. There is no nested-field sub-pattern yet.

**The publisher filters, and the subscriber checks again.** On Workers the
publishing Worker evaluates each subscriber's pattern before it sends, so an
emission a pattern excludes is never put on that subscriber's queue: it costs no
queue operation and no invocation. The subscriber's own generated handler still
evaluates the pattern as a guard and no-ops if it doesn't match, so a message
that arrives anyway (an older publisher, one deployed before the pattern changed)
runs no handler body. The publisher decides from the routing table it was built with:
if you change a subscriber's pattern and deploy it alone with `--context`, the
publisher keeps filtering by the old one until it is deployed again, and
`bynk deploy` warns and names the publishers to deploy. On the other targets
every emission still reaches every subscriber, which filters on entry. This is
why `e`'s type is unaffected — the filter is a runtime check at the top of the
handler body, not a language-level type refinement. A future increment may
add static narrowing once the design's own open refinement-propagation
question is settled; today, a handler that needs to act on the fact that its
pattern matched still reads `e.region` at its full declared type.

## The envelope, and idempotent handling

An `on event` handler may declare a second, optional parameter —
`env: EventEnvelope` — carrying runtime metadata about the emission:

```bynk,fragment
context commerce.notifications

consumes commerce.order
consumes bynk { Idempotency, Claim, EventEnvelope }

service OnPayment from Events(PaymentConfirmed) {
	on event(e: PaymentConfirmed, env: EventEnvelope) -> Effect[()] given Idempotency {
		let Claim.Claimed <- Idempotency.claim(env.eventId, 7.days) else { () }
		// react to e here, once per eventId
		()
	}
}
```

`EventEnvelope` is `{ eventId: String, publisherId: String, emittedAt:
Instant, schemaVersion: Int, trace: Option[String] }`. Two things worth knowing before you reach
for it:

- **`eventId` is minted once per emission, not once per delivery.** If two
  sibling subscribers both declare `env`, they observe the *same*
  `eventId` for the same emission — it identifies the emission, not the
  delivery.
- **`publisherId` names the emitting *context*, not the emitting agent.**
  `Events.emit` is legal from a plain `service` handler with no agent
  instance at all, so there is no per-agent identity to report uniformly;
  `publisherId` is the emitting context's qualified name (e.g.
  `"commerce.order"`) every time.

**The idempotency idiom.** On Workers a subscriber's handler runs once per
`eventId`: the subscriber's Worker claims each id before it runs the handler and
skips a repeat (see "Delivery, concretely, per platform", below), so a redelivered
message does not double-apply. Claiming `env.eventId` yourself is still the right
habit for an effectful subscriber on the Bundle target, and for a duplicate you
cause yourself, such as a caller that emits the same fact twice. Use the already-documented
[`Idempotency`](/reference/bynk-capabilities/) capability, exactly as
shown above. `claim` is atomic and is released if the handler fails, so a
second delivery after a failure would run the work again, and one after success
would be skipped. This is the ordinary capability, not new syntax —
`env.eventId` is just a `String` key like any other, and two different
subscriber services claiming the same `eventId` never collide (each
handler's key is scoped to its own qualified name automatically). A
subscriber that only reads or transforms state, taking no effect, is
trivially idempotent already and needs no `env` parameter at all.

`schemaVersion` reflects the version the cross-build schema registry computes
for the event (below) — verified against a declared `@schema(N)` annotation
when one is present, or `1` for a brand-new event with neither.

`trace` is the id of the trace the event was emitted in, so a handler can tie
what it logs to the request that caused it. It is `None` when the emission
happened outside a trace, and it is optional on the wire: an envelope from a
publisher that predates it, or one with a malformed id, simply has `None`. A
test that builds an `EventEnvelope` by hand may leave it out.

**Testing the idiom.** A test case delivers an event straight to a
subscriber with `svc.event(e)` or `svc.event(e, env)`, at the `unit` or
`integration` tier. It runs the subscriber's pattern filter and `via schema(N)`
guard as delivery does, so delivering the same envelope twice checks the claim:

```bynk,fragment
suite commerce.notifications {
	case "the same payment delivered twice is handled once" {
		let e = PaymentConfirmed { orderId: "o1" }
		let env = EventEnvelope {
			eventId: "evt-1",
			publisherId: "commerce.order",
			emittedAt: Instant.fromEpochMillis(0),
			schemaVersion: 1,
		}
		let _ <- OnPayment.event(e, env)
		let _ <- OnPayment.event(e, env)
		expect Idempotency.claim called 2 times
	}
}
```

With no envelope, the case gets a fresh `eventId` on every call, the
publishing context as `publisherId`, and the event's current schema version.
A `system` case calls the handler that emits the event instead. See
[Delivering an event](/reference/testing/#event-address).

## Evolving an event's shape with field defaults

An event's fields can carry a default (`field: T = expr`), so a field added
later doesn't break subscribers still holding an older wire event that never
had it:

```bynk
context commerce.order

exports transparent { PaymentConfirmed, Region }

type Region = enum { Domestic, International }

event PaymentConfirmed = {
	orderId: String,
	region: Region = Region.Domestic,
}
```

If a subscriber receives a wire event whose payload has no `region` key at
all — minted before this field existed — it deserialises with the default
(`Region.Domestic`) instead of failing. This is checked at compile time: the
default must be a static, wire-representable value of the field's declared
type (a literal, a sum variant, `Some`/`None`/`Ok`/`Err`, a record, or
`T.unsafe(lit)` for an opaque type), with no reference to `self`, a
parameter, or a capability. Ordinary record types take defaults under the
same rule (see [Records](/reference/types/#field-defaults)); on an event,
a default is also what lets the schema registry count an added field as
additive.

**A default only rescues an absent key, not a present-but-different one.**
This matters for `Option[T]` fields in particular. For an `Option` field with a
default:

- a wire event with no key for the field uses the default;
- a key set to `null` is a real `None`, not the default;
- a key set to `{ "kind": "None" }` is a real `None` too.

In the last two cases the field was sent, just empty, which is a different fact
from "this field didn't exist yet." An `Option` field with no default decodes an
absent key as `None`. Any other field with no default still fails with a
structural-mismatch error if its key is missing, exactly as before.

## The schema registry: automatic versions, verified

Every build reconciles each event's field shape (names, types, which fields
carry a default) against `bynk.schema.lock` — a file committed alongside
`bynk.toml`, written automatically by `bynk compile` and by `bynk dev`/`bynk
deploy`'s build step. You don't create or edit it by hand; its diff across a
pull request *is* the human-readable record of how an event's schema evolved.

For a brand-new event, the first compile baselines it at version `1` (or
at its declared `@schema(N)`, if one is present — see below). From then on,
every later compile compares the event's current shape against what the
registry last recorded:

- **Unchanged shape** — the version stays exactly what it was.
- **A purely additive change** — every added field carries a default, and
  nothing was removed or retyped — auto-bumps the version by one. No
  annotation is required for this; it happens for every event, annotated or
  not.
- **Anything else** — a field removed, retyped, added *without* a default,
  or one that lost a default it used to have, **at any depth**: the registry
  looks inside a record an event carries (and inside an `Option`, a `List` or a
  sum that holds one), so a nested field removed or retyped counts, and a
  nested `@name` change does too unless the field says `replaces` the old key —
  fails the build with
  `bynk.event.non_additive_schema_change`. The registry is not guessing at
  intent here: none of these are safe for a subscriber still holding an
  older wire event to decode. Give the new shape a new event type name
  instead (see [Only the declaring context may
  emit](#only-the-declaring-context-may-emit) below for why that's cheap) —
  this track's prescribed path for an actual breaking change.

```bynk,fragment
event PaymentConfirmed = {
  orderId: String,
  region: Region = Region.Domestic,
}
```

Compiling this for the first time writes:

```toml
[events."commerce.order.PaymentConfirmed"]
schema = 1
fields = [
  { name = "orderId", type = "String", default = false },
  { name = "region", type = "Region", default = true },
]
```

Add a further defaulted field later and the next compile bumps `schema` to
`2` on its own — commit the updated lock file alongside the source change,
the same way you would `Cargo.lock`.

### Renaming an event field

Renaming a field is a removal plus an addition, which the registry refuses. To rename one, say so
with `replaces` after the field's type:

```bynk,fragment
event PaymentConfirmed = {
	orderId: String,
	total: Int replaces amount,
}
```

The registry then reads the recorded `amount` as `total`: a rename on its own is additive, so it bumps
the version by one and records `renamed_from = ["amount"]` on the field. An event written under the old
schema still decodes, because the decoder reads the old key when the new one is absent, and a subscriber
built against it keeps working. A rename beside a retype, or a field removed or added without a default,
is still `bynk.event.non_additive_schema_change`; naming an old field the registry does not record is
`bynk.field.replaces_unknown`. Keep the clause until no event written under the old name can still be
delivered, then delete it: the recorded history stays in the lock.

### Checking against the lock without writing it

`bynk check` and `bynk test` reconcile against
the committed `bynk.schema.lock` too, but **read-only**: a non-additive change
fails them with the same `bynk.event.non_additive_schema_change` a build
reports, so a CI gate of format, check and test (such as
[`bynk-lang/bynk-ci`](https://github.com/bynk-lang/bynk-ci)) goes red on a
breaking event change before anything deploys. They never write the lock: an
additive change passes and leaves the file untouched, and only `bynk compile`
or `bynk dev`/`bynk deploy` records the bump, so run one of those before you
commit. A project with no lock yet is a fresh project, and neither command
complains or creates one.

The editor does the same, also read-only: the language server reads the lock,
re-reads it whenever it changes (a `git checkout`, or a `bynk compile` that
records a bump), and shows a non-additive change, a corrupt lock or a mismatched
`@schema(N)` as a diagnostic at the top of `bynk.toml`, without waiting for you
to run `bynk check`. In VS Code, **Bynk: Show Contract Diff** lists every event
and agent class that has changed since the lock, as compatible or breaking, under
the same rules.

## Asserting a schema version with `@schema(N)`

An event may also declare its current version explicitly:

```bynk,fragment
event PaymentConfirmed @schema(2) = {
  orderId: String,
  region: Region = Region.Domestic,
}
```

`N` must be a positive `Int` literal. Unlike a plain field-shape change, this
is not silently trusted: the compiler **verifies** `N` against the version
the registry computes from the event's build history, and a mismatch fails
the build with `bynk.event.schema_version_mismatch`, naming the version the
registry actually computed. Declare `@schema(N)` when you want the version
number itself reviewable in a diff of the *source*, not only in
`bynk.schema.lock`; omit it and the registry still tracks the version for
you, silently, embedding whatever it computes into `env.schemaVersion`.

`@schema` is the only annotation an event accepts today — any other name is
rejected, and `@schema` itself may appear at most once per event.

## Dispatching by version with `via schema(N)`

A subscriber can filter delivery by the envelope's `schemaVersion`, using a
`via` clause after the `from Events(...)` header's closing `)`:

```bynk,fragment
service OnPaymentV1 from Events(PaymentConfirmed) via schema(1) {
  on event(e: PaymentConfirmed) -> Effect[()] {
    // handles the original shape
  }
}

service OnPaymentV2 from Events(PaymentConfirmed) via schema(2) {
  on event(e: PaymentConfirmed) -> Effect[()] {
    // handles the shape after the schema bumped to 2
  }
}
```

`N` must be a positive `Int` literal, matched against `env.schemaVersion` by
exact equality. A subscriber with no `via` clause receives every version,
same as before this slice. `via schema(...)` is independent of the payload
pattern from [Filtering delivery with a
pattern](#filtering-delivery-with-a-pattern) — a service may carry either,
both, or neither, in any combination.

You never need to declare `env: EventEnvelope` yourself just to use `via
schema(...)` — the compiler threads the envelope's version into the guard
whether or not your handler's own parameter list mentions it. Declare `env`
anyway if your handler body also needs another envelope field (`eventId`,
`publisherId`, `emittedAt`).

**A `via schema` clause filters like a pattern.** On Workers the publisher
evaluates it before sending, and each subscriber's own generated handler
evaluates the version guard again, exactly like the payload pattern does. This
means **sibling subscribers with the same or overlapping version coverage
are not flagged as ambiguous** — `via schema(1)` on two different services
both fire for a version-1 emission, and there is no compiler check pushing
you toward mutually-exclusive ranges. Keep sibling `via schema(...)` clauses
disjoint by convention if you want exactly-one-handler-per-version
semantics; the compiler does not enforce it for you.

## Dispatching a range of versions

`via schema(...)` also takes a range of versions, the same `lo..hi`, `lo..` and
`..hi` that [a `match` takes](/book/guides/type-system/match-on-a-range-of-numbers/),
and `_`:

```bynk,fragment
service OnV1 from Events(PaymentConfirmed) via schema(1) {
  on event(e: PaymentConfirmed) -> Effect[()] {
    // version 1 only
  }
}

service OnV2To4 from Events(PaymentConfirmed) via schema(2..4) {
  on event(e: PaymentConfirmed) -> Effect[()] {
    // versions 2, 3 and 4
  }
}

service OnV5Up from Events(PaymentConfirmed) via schema(5..) {
  on event(e: PaymentConfirmed) -> Effect[()] {
    // version 5 and later
  }
}

service OnAny from Events(PaymentConfirmed) via schema(_) {
  on event(e: PaymentConfirmed) -> Effect[()] {
    // every version
  }
}
```

- Both ends are **inclusive**, as in `InRange(lo, hi)`: `2..4` is versions 2, 3
  and 4. `2..` is version 2 or later and `..4` is version 4 or earlier.
- Every bound must be a positive `Int` literal
  (`bynk.event.bad_schema_dispatch`), and `lo` must not exceed `hi`
  (`bynk.types.empty_range_pattern`, whose fix swaps the bounds).
- `_` matches every version, exactly like omitting the clause. It is for writing
  every case of a family of subscribers explicitly; the envelope is still
  threaded to the handler.
- As with a literal, sibling subscribers whose ranges overlap, or leave a gap, are
  **not** flagged: each subscriber's range is its own filter, checked by the
  publisher on Workers and again by the subscriber.

## Only the declaring context may emit

`Events.emit[E]` compiles only when `E` is an event declared **in the emitting
context itself** — even though `E` is visible cross-context for subscription
via the ordinary `consumes` you'd expect (`commerce.notifications` above
`consumes commerce.order` precisely to name `PaymentConfirmed` in its `from
Events(...)` header). A foreign context attempting to emit it fails closed:

```
context commerce.notifications
consumes commerce.order
consumes bynk { Events }

service leak {
  on call() -> Effect[()] by Caller given Events {
    Events.emit[PaymentConfirmed](PaymentConfirmed { orderId: "x" })
  }
}
→ [bynk.event.emit_outside_owner] `PaymentConfirmed` is not declared in this
  context — only the context that declares an event may emit it
```

This is deliberate, and new: every other cross-context boundary in Bynk
governs what a context may *name* (`uses`/`consumes`) — this is the first that
restricts what a context may *do* with something it can already see. A type
being subscribable does not make it forgeable.

## Emission never reports an outcome, and release-at-commit

`Events.emit[E]` returns `Effect[()]` — the emitting handler never learns
whether a subscriber ran, or how it went. On Workers it does **wait** for
delivery to finish, though: a slow subscriber slows the publisher (see
"Delivery, concretely, per platform", below). What emission *does* guarantee: an
emission only ever reaches a subscriber if the emitting handler itself
**committed**. An agent handler that emits and then goes on to violate one of
its own invariants emits nothing — the invariant violation throws before the
event is released, exactly as if `Events.emit` had never been called:

```bynk,fragment
agent Ledger {
  key id: String
  store total: Cell[Int] = 0

  invariant total_stays_small:
    total < 10

  on call bump(amount: Int) -> Effect[()] given Events {
    let _ <- total.update((n) => n + amount)
    do Events.emit[PaymentConfirmed](PaymentConfirmed { orderId: "ledger-event" })
  }
}
```

Calling `bump` with an amount that pushes `total` past `10` throws
`InvariantViolation` — the state write never commits, and the emission above
it never reaches `OnPayment` either. This is not a special case for `Events`:
it is the same all-or-nothing handler-commit boundary agents already have
(store writes vs. invariants), extended to cover an emission raised anywhere
in the same handler body, including one raised inside a plain `service` that
calls into the agent.

## An event's field bounds hold when it is emitted

A field of an `event` can carry a refinement, written as on a `type` record's
field. The compiler checks it as it checks a record's: a predicate that does not
fit the field's type is refused with `bynk.types.predicate_base_mismatch`, and
bounds that contradict each other are refused too.

```bynk,fragment
event Placed = {
  id: String,
  qty: Int where Positive,
}
```

The bound holds when the event is emitted, on every target. `Events.emit[Placed]`
checks `qty` before the event is buffered, and before the Workers target encodes
it for delivery. An emission outside a bound faults the emitting handler with a
`RefinementViolation` that names the field, the rule and the offending value, so
the handler never commits, and (as in release-at-commit, above) nothing it emitted
reaches a subscriber. An in-process subscriber and a Workers subscriber therefore
see only events inside their declared bounds.

One thing is not re-checked at the emission: a field whose type is a named
refined type (`sku: Sku`) is valid by construction. A length bound on an event's
`List`, `Map` or `Set` field is checked like any other: `event Filled = { lines:
List[Line] where MaxLength(10) }` faults the emitting handler with a
`RefinementViolation` for an eleventh line, and it is the bound that quiets
`bynk.event.unbounded_payload` below.

A record nested in an event (`event E = { line: Line }`) is checked where that record
is built: a record's own bounds hold wherever it is constructed (see
[refined literal admission](/book/concepts/type-system/refined-literal-admission/)).

## Keeping an event small

Durable event delivery ([#3898](https://github.com/bynk-lang/bynk/issues/3898))
carries each event to each subscriber as one Cloudflare Queue message. A message
holds at most 128 KB, so the budget for an event's message, envelope and
signature included, is **127,000 bytes**. An emission over it faults its handler
with `EventTooLarge` before the handler commits, so nothing is persisted and
nothing is lost. Two warnings find the events that would come near it:

- **At run time, `EventNearLimit`.** `Events.emit` measures the message each
  emission will be sent as, on every target, and logs `EventNearLimit` with the
  event type, its size and the budget once an emission reaches 96,000 bytes,
  about three quarters of the budget. It is logged once per event type in each isolate
  (or process), so run the project as usual, or under `bynk test`, and search the
  logs for it.
- **At compile time, `bynk.event.unbounded_payload`.** An `event` whose payload
  reaches a `Bytes`, or a `List`, `Map` or `Set` of records, sums with payloads
  or other collections, is warned of: that is where large events come from. A
  collection, or a `Bytes`, bounded above by `MaxLength(n)` or `Length(n)` is not
  (a lower bound alone does not bound it), and nor is a payload of scalars,
  `String`s and enums. A `Bytes` bound counts octets and travels as base64, so it
  must also fit the budget: `MaxLength(95250)` does, and `MaxLength(1048576)` is
  warned of as a bound too large to send.

To keep an event small, store the large value (in R2 or D1) and send a reference to it:

```bynk
context media

// The bytes are stored in R2 under `key`.
event Uploaded = {
	name: String,
	key: String,
}
```

## Delivery settings

A subscriber settles how its event queue's consumer retries, batches and runs in a
`delivery { }` section, the same section a [queue consumer](/reference/queue/#delivery-policy)
writes, without `deadLetter`:

```bynk,fragment
service OnPlaced from Events(Placed) {
	delivery { retries: 5, retryDelay: 30.seconds, batchSize: 25, batchWait: 5.seconds, concurrency: 4 }

	on event(e: Placed) -> Effect[()] {
		shop.books.record(e.id)
	}
}
```

| Key | Range | Default | What it does |
|---|---|---|---|
| `retries` | `Int`, 0 to 100 | 3 | How many times a faulting subscriber is run again before the event is dead-lettered (`max_retries`). |
| `retryDelay` | `Duration`, whole seconds, at most 24 hours | 10 seconds | The base of the wait before a faulted event is redelivered: the subscriber waits `retryDelay` times the number of attempts so far, so a downstream outage does not use up the retries in a second. |
| `batchSize` | `Int`, 1 to 100 | 10 | The most events delivered at once (`max_batch_size`). |
| `batchWait` | `Duration`, whole seconds, 0 to 60 | Cloudflare's | The longest to wait for a batch to fill (`max_batch_timeout`). |
| `concurrency` | `Int`, 1 to 250 | Cloudflare's | The most consumer invocations at once (`max_concurrency`). |

`bynk deploy` writes each key into the event queue's `[[queues.consumers]]`, and
`retries` and `retryDelay` into the Worker's entry, which applies them when a handler
faults. There is **no `deadLetter`**: every event queue has a dead-letter queue of its
own (`bynk-dl-…`), which Bynk creates and names, so naming one is
`bynk.event.delivery_dead_letter`. A dead letter can be [redriven by hand](/book/guides/events/redrive-a-dead-lettered-event/).

On `bundle` (Node and the browser) the same `retries` apply in process: a faulting
subscriber is run again, at once, up to `retries` times (3 when unset), and a delivery
that keeps faulting is logged as `EventDelivery dead-lettered`. The retries are immediate
and run inside the publisher's own call, which waits for them: there is no queue to wait
in, so `retryDelay` has nothing to delay, and a subscriber that always faults holds its
publisher for `retries` plus one runs. An `eventId` a subscriber has already handled is
not handled again (an in-memory claim, the last 10,000 kept). Nothing survives a
restart: an emission in flight when the process ends is lost, and there is no dead-letter
store.

## Delivery, concretely, per platform

The delivery substrate differs by target, but the emit/subscribe surface above
does not — the same source compiles and runs the same way on every platform.
A subscription's pattern and `via schema` guard decide delivery the same way
everywhere: on Workers the publisher evaluates them before it sends, so an
excluded event never reaches the subscriber's queue, and on every target the
subscriber's generated handler evaluates them again as its first line:

| Target | Mechanism |
|---|---|
| **Cloudflare Workers** | Each `from Events(E)` service has its own compiler-owned event queue, and its Worker consumes it. The emitting handler sends each event to every subscriber's queue as a signed message (one per event and subscriber); the subscriber's Worker verifies the signature, claims the `eventId`, runs the handler, and retries a handler that faults, then dead-letters it. One subscriber's failure does not affect its siblings, which have queues of their own. |
| **Delivery guarantee (Workers), service emitters** | **At least once, from completion.** A service handler that completes has sent every emission to every subscriber's queue; a handler that faults sends nothing. A send that fails is retried twice (after 100 ms and 400 ms) and then faults the handler with `EventSendFailed`. A subscriber's handler runs once per `eventId`: a repeat delivery is skipped. |
| **Delivery guarantee (Workers), agent emitters** | **At least once, from the commit.** An agent handler that writes its state writes each emission to the agent's **outbox** in the same storage transaction as the state, so a committed emission survives a crash or a failed send; the agent flushes the outbox to the subscribers' queues after the commit, and the Durable Object's alarm flushes what that did not. A handler that emits without writing state writes its outbox rows in a transaction of their own just before the flush. A handler that erases the agent (`self.erase()`) is covered too: the erase deletes the instance's state and keeps the outbox rows (its own emissions and any still pending from earlier handlers, which hold their event payloads until they are delivered, as at-least-once delivery needs), and the instance is emptied for good once the last row is delivered. A `from websocket` handler of the agent (`on message` or `on close`) that emits directly is covered the same way: it writes its rows in a transaction of its own and flushes after the reply. (A websocket handler that calls an agent handler which emits was always covered, by that handler's own commit.) |
| **Order (Workers)** | **Best effort.** Each event is its own message, and the queue does not promise order across messages, so a subscriber that needs a total order carries its own sequence number in the payload. |
| **Publisher wait (Workers)** | A service handler waits only for the hand-off to the queues, never for a subscriber to run; an agent handler does not wait for the queues at all: its emissions are committed with its state, and it replies before the flush that sends them. After the reply, delivery is best-effort-immediate: the flush normally runs a moment later, and if it did not finish the Durable Object's alarm, set in the same commit, retries what is left, normally within about 30 seconds (later while an earlier send is failing and the alarm is backed off, up to an hour; and a retry while a queue is down is an attempt, not a delivery). Code that relied on a subscriber's side effects being visible when the publisher returned no longer can. |
| **Filtering (Workers)** | **At the publisher.** The publishing Worker evaluates each subscriber's pattern and `via schema` guard before it sends, so an event a subscriber excludes costs it no queue operation and no invocation. The publisher filters by the guards it was built with: after a `--context` deploy that changes a subscriber's guard, `bynk deploy` warns and names the publishers to deploy again. |
| **Size (Workers, Bundle)** | An event whose signed queue message (wrapper, envelope and payload) is over **127,000 bytes** faults the emitting handler with `EventTooLarge` **before** it commits, on every target. From 96,000 bytes, about three quarters of the budget, `EventNearLimit` is logged once per event type per isolate. |
| **Bundle** (node, browser) | Dispatch is in-process — no queue, no wire. The composed program calls directly into each subscriber's handler, runs a faulting one again up to its `retries` and logs it as dead-lettered when they are spent ([Delivery settings](#delivery-settings)). Not durable: nothing survives a restart. |

On Workers a publisher binds no subscriber: it sends to the subscriber's queue,
so a subscriber that also **calls** a service of its publisher is an ordinary
call, and `bynk deploy` uploads the publisher first and the subscriber second. A
`--context` deploy of a publisher is refused (`bynk.deploy.event_subscriber_not_ready`)
until each subscriber has been deployed once by this release, because a message
waits in a queue only as long as its retention (14 days on Workers Paid, 24 hours
on Free) and is then deleted; deploy the subscribers first, or the whole project.
The reverse is refused too: a `--context` deploy of a subscriber is refused
(`bynk.deploy.event_publisher_pre_cutover`) while a publisher of its events, outside
the run, was last deployed before durable event delivery and still delivers through
the old fan-out, which a current subscriber no longer serves; deploy the publisher
first, or the whole project.

What events do **not** give you: a durable log to replay from, or ordering
across messages. A subscriber that needs a total order must carry its own
sequence number in the event payload.

A subscriber's Worker no longer serves the older `/_bynk/event/` route that the
fan-out used before queues carried events: a publisher deployed before durable
event delivery cannot deliver to a current subscriber until it is redeployed, which
is why `bynk deploy` refuses to deploy the subscriber alone ahead of it. A subscriber Worker declares the
`D1_IDEMPOTENCY` database it claims `eventId`s in, and a `system` test case
delivers `svc.event(e)` through the queue
([Delivering an event](/reference/testing/#event-address)). The queue consumer is
described in [Emission](/reference/tooling/emission/#the-event-queue-consumer).

**See also:**
[First-party `bynk` capabilities](/reference/bynk-capabilities/),
[Understand the capability model](/book/concepts/effects-and-capabilities/understand-the-capability-model/),
[Understand: invariants as contracts](/book/concepts/agents-and-state/understand-invariants/),
[Diagnostics](/reference/diagnostics/).
