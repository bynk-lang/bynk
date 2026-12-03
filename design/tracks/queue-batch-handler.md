# Queue batch handler: `on batch` for `from queue` consumers

- **Status:** Complete (3 December 2026). Settled on 2 December 2026: the maintainer's ruling on
  [#3882](https://github.com/bynk-lang/bynk/issues/3882) is given (§2), and the maintainer agreed all
  eight leanings in §11 the same day (each is marked *Decided*). All eight slices of §10 have landed:
  0 (#4843, the ADR), 1 (#4859, syntax and model), 2 (#4883, the checker), 3 (#4913, the emitter), 4
  (#4923, the `unit` and `integration` test address), 5 (#4925, the `system` batch double), 6 (#4932,
  the editor) and 7 (this slice, the docs close-out). The track doc is retired by its own PR.
- **Theme:** language surface, v1. It completes the queue-consumer increments
  [#3877](https://github.com/bynk-lang/bynk/issues/3877) (`delivery { }`),
  [#3878](https://github.com/bynk-lang/bynk/issues/3878) (undecodable bodies) and
  [#3880](https://github.com/bynk-lang/bynk/issues/3880) (`QueueDelivery`), all of which have landed.
- **Posture:** feature track per [ADR 0076](../decisions/0076-feature-track-posture.md). It
  qualifies on two axes: it spans several increments (§10) and its surface is not yet settled (§11).
  It is not a security boundary, but one rule is safety-shaped: a verdict must never silently drop a
  retry (§5).
- **Not a build authorisation.** Merging this doc settles direction. Each slice in §10 is cut as an
  ordinary increment proposal.
- **No code, no pending file.** This PR is docs-only; a release is in flight.

Facts about the repository are from `main` at `f49a27d7` and carry a file reference.

---

## 1. The problem

Cloudflare delivers messages in batches of up to `batchSize` (1 to 100, set by
`delivery { }` since #3877). `on message` sees one at a time, so work that is naturally bulk cannot
be done in bulk: one D1 statement for many rows, one `sendBatch`, one call to an external API for
many items. A handler either repeats the work per message or needs state across invocations, which
a service does not have.

What exists today, which the design builds on:

- The generated `queue` entry loops over `batch.messages`; per message it decodes the body,
  calls the handler, and settles the message explicitly (`ack()`, or `retry()` through
  `__bynkRetryMessage` for `Retry`/`RetryAfter`). A thrown fault is logged, reported through
  `__bynkReportFault` and retried per message. A body that does not decode is dead-lettered or
  dropped and skipped (`bynk-emit/src/emitter/workers_entry/queue.rs`, `emit_queue_handler`).
- The consumer is one `queue_<service>_<index>` method on the composed surface, found by
  `collect_queue_routes` (same file), which matches `IrHandlerKind::Message` on a
  `ServiceProtocol::Queue` service.
- `validate_queue_handler` (`bynk-check/src/context_checks.rs`, ~8689) checks a queue handler, and
  the one-consumer rules are `bynk.queue.duplicate_consumer`, in the same file (per context) and in
  `bynk-check/src/queue_consumers.rs` (across contexts).
- Cloudflare's `MessageBatch` has `queue`, `messages`, `ackAll()` and `retryAll(options)`. A call on
  an individual message *takes precedence* over a batch-wide one, and *the first method call wins in
  all cases* (quoted in #3882). The entry's structural `batch` type already declares `retryAll`.
- A `from Events(E)` subscriber is a queue consumer too since #3898, but its handler is
  `on event(e: E)`, not `on message` (`HandlerKind::Event`), and it has its own idempotent,
  envelope-aware delivery (`bynk-emit/src/emitter/workers_entry/event_queue.rs`).

## 2. The ruling and what it fixes

The maintainer ruled on 2 December 2026 (issue comment):

1. `on batch` is in v1, for ordinary `from queue` consumers **only**. Event subscribers stay on their
   per-message delivery, and the checker refuses `on batch` on them with a clear diagnostic (§3.4).
2. **Decision B:** the verdict is handle-keyed, `BatchResult { retry: List[Handle] }`. Everything not
   named in `retry` is acknowledged; acknowledging the whole batch is the default.
3. **A, C, D, E take the issue's leanings:** elements are
   `Queued[T] = { message: T, delivery: QueueDelivery }` with decode failures handled by #3878 and left
   out of the list; a fault retries the batch; the test address is `q.batch([...])`; the reference
   says a batch can be any size from 1 to `batchSize`.

One consequence of B the ruling does not spell out: a handle-keyed verdict needs each element to carry
its handle, and the record in A has no such field. This doc adds `handle: Handle` as a third field of
`Queued[T]` (§3.2). It is the smallest way to make B and A fit together; §11 Q1 asks the maintainer to
confirm it.

## 3. Syntax and typing

### 3.1 The handler form

```bynk,ignore
context ingest

consumes bynk.cloudflare { Queued, BatchResult }

service rollup from queue("page-views") {
  delivery { batchSize: 50, batchWait: 10.seconds, deadLetter: "page-views-dlq" }

  on batch(items: List[Queued[PageView]]) -> Effect[BatchResult] by Producer given Db {
    let rows = items.map(i => i.message)
    let saved <- Db.insertMany(rows)          // one statement for the whole batch
    match saved {
      Ok(_) => BatchResult {}                 // acknowledge everything (the default)
      Err(_) => BatchResult { retry: items.map(i => i.handle) }
    }
  }
}
```

`on batch` is a contextual keyword matched as plain identifier text at the position right after `on`,
as `on event` and `on message` are: no lexer reservation, so `batch` stays an ordinary identifier
everywhere else. It adds `HandlerKind::Batch` to `bynk-syntax/src/ast.rs`. The service header, the
`by` clause (§3.5), `given`, and the `delivery { }` section are unchanged. `on batch` and
`on message` are different handlers of the same protocol, so the syntax needs nothing new beyond the
kind.

### 3.2 The types (in the `bynk.cloudflare` prelude, beside `QueueDelivery`)

```bynk,ignore
type Queued[T] = {
  message: T,
  delivery: QueueDelivery,   // #3880: attempts, sentAt
  handle: Handle,            // §4
}

type Handle = opaque …       // §4: one message of one batch

type BatchResult = {
  retry: List[Handle] = [],  // omitted = nothing is retried = the whole batch is acknowledged
}
```

- `Queued[T]` is an ordinary generic record (a record body may be generic). `QueueDelivery` is exactly
  the #3880 type, so `delivery.attempts` and `delivery.sentAt` mean what they do for `on message`.
- `BatchResult` is a record, not a sum, because the verdict is one list; a default on `retry` is what
  makes `BatchResult {}` the acknowledge-all spelling, using the record-default rule `QueueSend` already
  uses (`delay: Option[QueueDelay] = None`).
- There is deliberately no `ackAll`/`retryAll` constructor and no per-element `RetryAfter`: see §11
  Q3 and Q4.

### 3.3 What the checker enforces on an `on batch` handler

A sibling of `validate_queue_handler`, `validate_batch_handler`:

- **Parameters:** exactly one, of type `List[Queued[T]]` where `T` is wire-deserialisable, exactly as
  an `on message` message type must be (the entry decodes it). There is no separate `QueueDelivery`
  parameter (each element carries its own). Anything else is `bynk.queue.bad_params`, with a note
  that a batch handler takes the whole list.
- **Return type:** `Effect[BatchResult]` (`bynk.queue.return_not_batch_result`, the sibling of
  `bynk.queue.return_not_queue_result`).
- **Queue name:** the same checks as `on message` (`bynk.queue.invalid_name`,
  `bynk.queue.reserved_name`).
- **One consumer per queue:** an `on batch` and an `on message` for one queue, in one service or two,
  are `bynk.queue.duplicate_consumer`. The existing per-context loop only visits
  `HandlerKind::Message`, so it is widened to `Batch`; `queue_consumers.rs` already works on services,
  not handler kinds, and needs no change.
- **A service has at most one `on batch`** and not both forms (the per-queue rule above covers it).
- **`Handle` is not a wire value** (§4.2).

### 3.4 Where `on batch` is refused

`on batch` is valid only on a `from queue` service.

- On a `from Events(E)` subscriber: `bynk.queue.batch_on_event_subscriber`, at the handler, with a
  note that a subscriber's handler is `on event` and that its delivery is idempotent per event, which a
  batch would not extend (the ruling's reason).
- On any other protocol (`http`, `cron`, `websocket`, `email`, `call`): `bynk.queue.batch_not_queue`.
  It is its own code, not a reuse of `bynk.queue.delivery_not_queue`, because that one names a
  section, not a handler.

The ruling says subscribers "stay on `on message`"; in the tree they stay on `on event`. The rule is
the same either way: the refusal is by protocol, so it holds whichever name a subscriber's handler has.

### 3.5 The `by` clause

A queue handler requires `by` (`bynk.actor.missing_by_on_queue`), and a signed consumer admits per
message (`__bynkQueueAdmit`). For a batch, admission still runs per message: a refused message is
acknowledged and reported and is left out of the list, exactly like an undecodable one. A batch
handler can therefore take `by Producer`, `by` a refinement of `Producer`, or `by` a lone `Foreign`
actor, none of which binds anything. A **sum** (`by who: Legacy | Partner`) hands each message its own
signer, which a list cannot carry; in v1 that is refused on `on batch` as `bynk.queue.batch_by_sum` (§11 Q5).

## 4. What a Handle is

### 4.1 Representation

A `Handle` names one message of **one invocation's batch**. At run time it is a small object the entry
mints for each element of the list it builds: the position of that element in the **list the handler
receives**, plus a per-invocation brand (a fresh `Symbol`/object created when the entry starts the batch).

```ts
const __brand = {};                                    // one per invocation
const __items = decoded.map((d, i) => ({ message: d.value, delivery: ..., handle: { __brand, i } }));
```

The index is into the filtered list (§5 keeps `__at[i]`, the platform message behind element `i`), not
into `batch.messages`. Every valid index then maps to a message that reached the handler, and a message
settled in phase 1 (undecodable or refused) has no index, so it cannot be named. The entry's bounds
check and its settle loop both use this one scheme.

### 4.2 Opaque and unforgeable

Two layers, because the language and the platform fail differently:

1. **In the language, it cannot be made.** `Handle` is declared `opaque` in `bynk.cloudflare` and is
   **not exported as constructible** (`exports opaque { Handle }`, as `SigningKey` is in
   `bynk.crypto`). There is no `Handle.of`, no literal, no conversion from `Int` or `String`. The only
   source of a `Handle` in a program is the `handle` field of a `Queued` element the entry gave it.
2. **It cannot outlive its batch or leave the invocation.** `Handle` is **not a wire value**: it is
   refused in a `Codable` position, a store field, an event or message payload, an `on call`
   parameter or result, and a `Queue.send*` body (`bynk.queue.handle_escapes`, using the check that
   already refuses a held `Connection` at a boundary, `type_ref_is_held`, extended with a second
   non-wire kind). So a handle cannot be written to an agent and read by a later batch, which is the
   only way a stale one could otherwise exist: Bynk has no module-level mutable state. Equality and
   `List` operations (`map`, `filter`, `contains`) work on it, so a handler may pick handles by
   predicate.

The type system is the guarantee; the run-time brand is defence in depth for what the type system
cannot see (a bug in a later compiler change, a hand-edited generated Worker, a handler composed from
another invocation's surface). It costs one property comparison.

### 4.3 A `retry` that names a handle not in the batch

By §4.2 this cannot happen in a well-typed program, so the run-time rule is about failing safe, not
about a case a user is meant to meet:

- **A handle whose brand is not this invocation's, or whose index is outside the batch, is a fault.**
  The entry logs it (the queue name and the count, never a body), reports it through
  `__bynkReportFault`, and **retries the whole batch**, the same verdict as any thrown fault
  (Decision C). It is not skipped: skipping would acknowledge a message the handler asked to retry,
  and that is data loss, which is the one direction this verdict must never fail.
- **A repeated handle** is not an error: the retry set is a set, and naming a message twice retries it
  once.
- **A handle for an element the entry did not give out** (an undecodable or refused message, which
  has none) cannot be named, for the same reason as the first rule.

At `unit` and `integration` the test host mints handles with the same brand check, so a case that
somehow produced a foreign one sees the same fault, not a silent pass.

## 5. The generated entry

The `queue` entry already dispatches on `__bynkQueueRoute(...)` and has a `for (const msg of
batch.messages)` loop per route. A batch route replaces that loop with two phases around one handler
call. Per route, in outline (TypeScript, informative):

```ts
case "page-views": {
  const __brand = {};
  const __items: Array<{ message: PageView; delivery: QueueDelivery; handle: Handle }> = [];
  const __at: Array<typeof msg> = [];                       // messages that reached the list
  for (const msg of batch.messages) {
    // Phase 1, per message, exactly as `on message` today:
    //   admission (signed consumers), then decode; a refusal or an undecodable body is settled
    //   there and then (#3878, #3899) and `continue`s, so it never reaches the list.
    ...
    __items.push({ message: __r.value, delivery: { attempts: msg.attempts, sentAt: msg.timestamp.getTime() },
                   handle: { __brand, i: __at.length } });
    __at.push(msg);
  }
  if (__items.length === 0) return;                          // nothing left to handle (§5.2)
  try {
    const result = await surface.queue_rollup_0(__items);    // Phase 2: one call, whole list
    const retry = __bynkBatchRetries(result.retry, __brand, __at.length);   // validates (§4.3)
    for (let i = 0; i < __at.length; i++) {
      if (retry.has(i)) __at[i].retry(); else __at[i].ack();                 // + signed settle
    }
  } catch (e) {
    console.error("queue page-views threw", fault_detail(e));
    __bynkReportFault(...);
    batch.retryAll();                                        // Decision C
  }
  return;
}
```

### 5.1 Mapping to Cloudflare's semantics

- **The verdict is applied per message, explicitly.** Every element of the list ends with its own
  `ack()` or `retry()`. A per-message call takes precedence over a batch-wide one, so nothing the
  entry settled in phase 1 (an undecodable or refused message) is overridden by what follows.
- **`ackAll()` is an optimisation, not the model.** When `retry` is empty and the consumer is not
  signed, the loop may be one `batch.ackAll()`. Because an earlier per-message settlement wins, this
  is equivalent to the loop; it saves calls on a 100-message batch. A signed consumer keeps the loop,
  since each element's `__a.settle(true)` must run before its `ack()`.
- **`retryAll()` is the fault verdict** (Decision C): a handler that throws, a rejected promise, or an
  invalid handle (§4.3) retries every message not already settled, and reports. `retryAll` is already
  in the entry's structural `batch` type. The batch's retry honours the consumer's `retryDelay`; a
  per-message delay is not part of `BatchResult` (§11 Q4).
- **The reported fault does not rethrow**, as today: a rethrow would turn the verdict into the
  platform's whole-batch retry and lose phase 1's settlements' meaning.
- **A message beyond retries** goes to the dead-letter queue or is deleted exactly as for `on message`
  (the `delivery { }` policy is unchanged; `retries` counts per message either way).

### 5.2 The list can be shorter than the batch, and may be empty

Cloudflare delivers 1 to `batchSize` messages (Decision E; fewer when `batchWait` elapses). The list
is that batch **minus** the messages settled in phase 1. It can be any length from 0 to `batchSize`.
When it is empty the entry does not call the handler: there is nothing to handle and no verdict to
apply. The reference says so in those words, with the 1-to-`batchSize` range, and the guide says a
batch handler must not assume it is full or that it is the same size twice.

### 5.3 Other emission sites

- `workers_group.rs` (a `[deploy.workers]` member's entry) and the `compose` surface carry the same
  route; a batch route is a different shape of the existing per-route code, not a new entry.
- `wrangler.toml` is unchanged: `batchSize`, `batchWait` and the rest are the same
  `[[queues.consumers]]` keys. A batch consumer with no `delivery { }` keeps Bynk's default
  `max_batch_size = 10`; the guide recommends setting `batchSize` for a batch handler.
- A new runtime snippet `__bynkBatchRetries` joins the queue fault helpers in `respond.rs` and the
  runtime's tests (`bynk-emit/runtime/test/queue_route.test.ts`). It is carried only by a Worker with
  a batch route, as `__bynkRetryMessage` is carried only with queue routes.

### 5.4 Faults, at-least-once, limits

A handler that does partial work and then faults retries the whole batch and re-runs the done part:
the same at-least-once guidance as `on message`, and the guide's "Process a batch" recipe pairs
`BatchResult` with `Idempotency.claim` (§9). One invocation handles up to 100 messages inside
Cloudflare's wall-time and configurable CPU limits; the reference says to size `batchSize` to the
work, and does not add a Bynk-side timeout.

## 6. The test address

`q.batch([m1, m2])` at every tier, symmetric with `q.message(m)`. A batch address on an `on message`
consumer, or `q.message` on an `on batch` one, is `bynk.test.queue_address_mismatch`, naming the
other. (The check lives beside the existing `message` address check in
`bynk-check/src/checker/calls.rs`.)

It yields a **`BatchOutcome`**, the *settled* verdict by position in the submitted list, the way
`q.message` already yields the settled `RetryAfter`:

```bynk,ignore
type BatchOutcome = {
  acked: List[Int],        // positions in the list given to q.batch
  retried: List[Int],
  skipped: List[Int],      // #3878 and refusals: left out of the handler's list
}
```

Positions, not `Handle`s, because a test cannot name a handle (§4.2) and a position is what it
wrote. The type is test-only, like `Undecodable`: a handler cannot return or construct it.

```bynk,ignore
case "one bad row is retried and the rest saved" {
  let r <- rollup.batch([view("a"), view("b"), view("poison")])
  expect r.acked == [0, 1]
  expect r.retried == [2]
}
```

- **Delivery metadata.** `q.batch(ms)` delivers each with `attempts: 1` and `sentAt` the harness
  clock's now (ADR 0523); `q.batch(ms, deliveries)` takes a `List[QueueDelivery]` of the same length
  (a literal length mismatch is a check error, a computed one fails the case).
- **`unit` and `integration`.** The test host builds the `Queued` list from the messages (JSON round
  trip, as `unit` does for `q.message`), mints handles, calls the handler once, and maps the returned
  `retry` back to positions. A handler that faults yields `retried` for every position the handler was given, as the entry
  would; positions settled before it (undecodable or refused) keep their `skipped` entry. No wire, no entry.
- **`system`.** The address calls the Worker's real `queue` entry with a **batch double**: N message
  doubles recording `ack()`/`retry()`, plus `ackAll`/`retryAll` recorders
  (`bynk-emit/runtime/src/testing/jobs.ts` and `bindings.ts` hold the message double today). The
  outcome is read from what the double recorded, applying Cloudflare's precedence (per-message beats
  batch-wide, first call wins), so a faulting handler reads as every position retried and a batch
  that the entry `ackAll`s reads as every position acked. This is what ties the generated entry to
  the language-level verdict.
- **Signed consumers at `system`** keep `by`: `rollup.batch(ms) by Legacy`, signing each as
  `q.message ... by` does; a message replayed from an earlier batch is refused (acknowledged and reported) and shows
  in the outcome's `skipped` positions (§11 Q6). A duplicate inside one batch is not a replay: the
  first copy's id is still held while the second is admitted, so the entry defers it (`in_flight`, a
  retry), as it does for `on message`, and the outcome lists it as `retried`.

## 7. The four tooling surfaces (ADR 0156: silence is an oversight)

- **Hover.** `batch` after `on`, with the handler form and the 1-to-`batchSize` note; `Queued`,
  `Handle`, `BatchResult` and each field of `Queued`/`BatchResult`; `.handle` on an element says what
  it is for. `q.batch` hovers its outcome type.
- **Completion.** `batch` after `on` inside a `from queue` service (not offered in a `from Events`
  service, an HTTP service, or an agent); `Queued`, `BatchResult` and `Handle` in a `consumes
  bynk.cloudflare { … }` list; fields after `.` on an element; `retry:` inside a `BatchResult { … }`
  literal; `batch` versus `message` after `q.` by the consumer's handler kind; `acked`, `retried` and
  `skipped` after `r.` on a `BatchOutcome`.
- **Semantic tokens.** `batch` after `on` highlights as the handler keyword `message` does. It is
  contextual, so the token is lexical, like the `delivery` keyword
  (`bynk-ide/src/queue_delivery.rs`).
- **Signature help.** `q.batch(` shows `(messages: List[T], deliveries: List[QueueDelivery])`, the
  second optional. `BatchResult { … }` is a record literal, not a call, so it has no signature; its
  field completes instead.

The mechanical coverage test ADR 0156 describes is extended to include `HandlerKind::Batch`. The
formatter (`bynk-fmt`) and the tree-sitter grammar (`tree-sitter-bynk`) gain the handler form; neither
is one of the four surfaces but both break silently if forgotten, so they are in slice 1's acceptance.

## 8. Diagnostics (new)

`bynk.queue.batch_on_event_subscriber`, `bynk.queue.batch_not_queue`,
`bynk.queue.batch_by_sum` (§3.5: a `by` sum on `on batch`, a v1 limitation that may lift later),
`bynk.queue.return_not_batch_result`, `bynk.queue.handle_escapes`, `bynk.test.queue_address_mismatch`;
`bynk.queue.bad_params` and `bynk.queue.duplicate_consumer` gain the batch wording. Each gets an
`explain` entry and an example (`bynk-tests/tests/integration/explain_examples.rs` checks them).

## 9. Docs delta

- **`reference/queue.md`:** the handler form gains `on batch`; a new "Batch handler" section (the
  list, `Queued`, `BatchResult`, the default, the 1-to-`batchSize` statement, `Handle` and its limits,
  the fault rule, the subscriber refusal); "Emission" gains the batch route; "Delivery policy" says
  `batchSize` matters for correctness here.
- **`guides/entry-points/queue.md`:** a "Process a batch" recipe (one statement for many rows; retry
  only the failures; `Idempotency.claim` for the done part) and a note on choosing `on message`
  versus `on batch`.
- **`reference/testing.md`:** `q.batch`, `BatchOutcome`, and the `system` batch double, beside
  `#cron-queue-system`.
- **Prelude reference** for `bynk.cloudflare`: `Queued`, `Handle`, `BatchResult`.
- **The spec:** the handler grammar chapter and the emission chapter (the queue entry).
- **Book, events:** one line that a `from Events` subscriber has no batch form.
- **Changelog and version history:** written by the stamp from each slice's pending file (its
  `changelog` line); slices do not hand-edit the changelog or the releases page. **Roadmap:** the v1 list moves #3882 to done at the last slice.
- **ADR:** one new ADR (slice 0, an `## ADR:` block in a pending file; the stamp numbers it) records §2, §3.2, §4 and §5.1, so the load-bearing, hard-to-reverse
  parts (the record shape, the opaque handle, fail-towards-retry) are fixed before code.

## 10. Slice plan

Each slice is an ordinary increment proposal, a sub-issue of the spine, and carries its own
reference text, its tooling surfaces where it changes them, and one `design/pending/<slug>.md`
(`level: minor` for the language slices, plus a `changelog` line; the stamp assigns the version and any
ADR number at merge, per ADR 0206 and `design/pending/README.md`).

| # | Title | Acceptance criterion |
|---|---|---|
| 0 | ADR: the batch handler, its record, its handle and its verdict | An ADR (an `## ADR:` block in a pending file) records §2, §3.2, §4 and §5.1 and cites ADR 0076, ADR 0156 and the queue-consumer issues #3877, #3878 and #3880; the §11 decisions are recorded in it. Docs only. |
| 1 | Syntax and model: `HandlerKind::Batch` and the three prelude types | `on batch(items: List[Queued[T]]) -> Effect[BatchResult]` parses, formats idempotently (`bynk-fmt`) and parses in `tree-sitter-bynk`; `Queued[T]`, `Handle` (opaque, not constructible) and `BatchResult` resolve from `bynk.cloudflare`; `IrHandlerKind` carries `Batch`; a parse-level golden and a formatter round-trip test pass. No checking or emission yet. |
| 2 | Checker: handler shape, one consumer, protocol refusal, `Handle` containment | `validate_batch_handler` enforces §3.3; `on batch` on a `from Events` service is `bynk.queue.batch_on_event_subscriber` and on any other protocol `bynk.queue.batch_not_queue`; mixing `on batch` and `on message` for one queue is `bynk.queue.duplicate_consumer`; a `Handle` in a store field, payload, `on call` signature or `Queue.send*` is `bynk.queue.handle_escapes`; a `by` sum on `on batch` is `bynk.queue.batch_by_sum` (§3.5); a negative fixture per code, each with an `explain` example. |
| 3 | Emitter: the batch route in the `queue` entry, group members and `compose` | A `from queue` service with `on batch` generates the §5 entry for single-context and worker-group output: per-message admission and decode first, one handler call over the list, per-message `ack()`/`retry()` from `retry`, `retryAll()` and a fault report on a throw or an invalid handle, no call on an empty list, `ackAll()` only when nothing is retried and the consumer is unsigned; positive golden fixtures for each, and `queue_route.test.ts` covers `__bynkBatchRetries` including a foreign and a repeated handle. Slices 2 and 3 are merged back to back behind a temporary gate (`bynk.queue.batch_unavailable`, refused by both the checker and the build) so that no release carries a checker that accepts `on batch` ahead of its emitter; this slice's PR removes the gate, and also makes a producer's `Queue.sendValue` check against a batch consumer's `T`. |
| 4 | Test address at `unit` and `integration`: `q.batch` and `BatchOutcome` | `q.batch(ms)` and `q.batch(ms, deliveries)` type-check, yield a `BatchOutcome` by position, and `bynk.test.queue_address_mismatch` refuses the wrong address on either consumer kind; a behavioural fixture shows `acked`, `retried` and a faulting handler reading as all retried. |
| 5 | Test address at `system`: the batch double | `q.batch` at `system` drives the generated `queue` entry through a batch double with `ackAll`/`retryAll` recorders and reads the settled outcome under Cloudflare's precedence; a behavioural fixture (`expected_run.txt`) shows a partial retry, an undecodable body in `skipped`, an all-acked batch (via `ackAll`) and a fault; a signed consumer's `q.batch(...) by A` works. |
| 6 | Editor: hover, completion, semantic tokens, signature help | The four surfaces of §7 each have a test that fails without them, and the ADR 0156 coverage test includes `HandlerKind::Batch`. |
| 7 | Docs close-out: guide, spec and book | The delta of §9 is complete; `guides/entry-points/queue.md` has a "Process a batch" recipe whose code compiles in the docs build; the roadmap row moves to done; every doc statement of "batch of 1 to `batchSize`" and "acknowledge all by default" matches a fixture. |

Order: 0, then 1, then 2; 3, 4 and 6 can proceed in parallel once 2 lands; 5 needs 3 and 4; 7 closes.
Slices 1 and 2 are additive and unreachable from a program without `on batch`; slice 3 is the first
that changes a generated golden, and only for programs that use it.

## 11. Questions and decisions (each with its leaning)

The maintainer agreed every leaning on 2 December 2026, so each question below is closed as leaned.

1. **The handle field.** The ruling's `Queued[T]` has two fields; B needs a way to name an element.
   This doc adds `handle: Handle`. *Alternatives:* make `retry` take `List[Queued[T]]` (against the
   ruling's `List[Handle]`), or put the handle in `QueueDelivery` (changes `on message`'s type and
   makes the handle appear where it is meaningless). *Leaning:* the third field, as written.
   *Decided 2 December 2026: as leaned.*
2. **The name `Handle`.** A bare `Handle` in `bynk.cloudflare` is generic and may collide with an
   author's own type. *Leaning:* keep `Handle` as ruled, since a collision is a normal name clash the
   author resolves with the module path, and revisit only if the ADR review finds a prelude name rule
   that says otherwise. (`QueueHandle` is the fallback.)
   *Decided 2 December 2026: as leaned.*
3. **`ackAll`/`retryAll` spellings.** Acknowledge-all is `BatchResult {}`; retry-all is
   `BatchResult { retry: items.map(i => i.handle) }`. *Leaning:* no sugar in v1: both are one line, and
   an added constructor is a second way to say the same thing.
   *Decided 2 December 2026: as leaned.*
4. **A per-message retry delay.** `on message` has `RetryAfter` (#3881); `BatchResult` has none.
   *Leaning:* not in v1. Retries honour the consumer's `retryDelay`. If wanted later, it is additive
   (a second field `retryAfter: List[(Handle, Duration)]`), so deferring forecloses nothing.
   *Decided 2 December 2026: as leaned.*
5. **`by` sums on a batch.** *Leaning:* refuse in v1 (§3.5); a sum's per-message signer has no place in
   a list. Allowing it would need `Queued` to carry the signer, which is a different, larger type.
   *Decided 2 December 2026: as leaned.*
6. **Replay and admission refusals in `BatchOutcome`.** A refused (unsigned, wrongly signed or replayed)
   message is acknowledged and reported and left out of the list. *Leaning:* report it in the existing
   `undecodable` list renamed `skipped`, since to the handler the two are the same fact (a message it
   never saw). Rename now, while `Undecodable` is only a test value.
   *Decided 2 December 2026: as leaned.*
7. **Handler never called on an empty list.** *Leaning:* as §5.2: skip, since a handler cannot act and
   there is no verdict to apply. Cloudflare never delivers an empty batch, but phase 1 can empty the
   list (every message undecodable or refused); calling with `[]` would make every handler open with an
   emptiness check for a case where it has nothing to do.
   *Decided 2 December 2026: as leaned.*
8. **Default `batchSize` for a batch handler.** Bynk's default is 10 (Cloudflare's), a poor fit for
   bulk work. *Leaning:* no change to the default and no new warning; the guide recommends setting
   `batchSize`. A warning would be a policy the ruling did not ask for.
   *Decided 2 December 2026: as leaned.*
