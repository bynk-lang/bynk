---
title: "Write tests, stub collaborators, and pin a `Val[T]`"
---
**Goal:** write and run tests, state expectations, fabricate values, stub a
collaborator, and promote a case across tiers.

Tests live in a project's `tests/` tree (see
[Lay out a project](/book/guides/projects-build-and-deployment/layout/)). A test file is a `suite` block naming
its target unit, containing named `case`s.

## Write and run

```bynk,fragment
suite counters {
	case "a fresh counter starts at zero" {
		let n <- Counter(CounterId.unsafe("fresh")).current()
		expect n == 0
	}
}
```

Run the suite:

```sh
bynk test .
```

`bynk test` compiles the project, type-checks it with `tsc`, and runs it with
Node, so both must be on your path. `expect` is valid only inside a `case`. It
takes the same `Bool` predicate an `invariant` does (`is`, `implies`, the
operators, pure methods) — one predicate surface across code and tests — and a
failure reports the predicate structure: `expected` versus `actual`.

## Keep what an `expect … is` binds

A statement-form `expect … is P(x)` keeps `x` bound for the rest of the block, so a
case reads straight down instead of nesting a `match`:

```bynk,fragment
suite counters {
	case "a stored count comes back" {
		let r <- Counter(CounterId.unsafe("c1")).stored()
		expect r is Some(n)
		expect n == 0
	}
}
```

Only the names directly inside the pattern bind (`Some(n)`, `Ok(code)`, a record's
fields), not names in a nested sub-pattern (`Rejected(RefinementViolation(d))`
binds nothing: unwrap it in two steps or use a `match`). A `property` body binds
nothing across its claims. See [`expect`](/reference/testing/#expect-is-bindings).

## Share a fixture with a helper `fn`

When several cases need the same request or value, declare a `fn` in the suite
instead of repeating it in each case. A helper can build test-only values and is
never part of the deployable:

```bynk,fragment
suite hooks.github

fn gh(event: String) -> RequestHeaders {
	RequestHeaders.of(["X-GitHub-Event: \(event)"])
}

fn payload() -> Bytes {
	Bytes.fromUtf8("{\"ref\":\"main\"}")
}

case "a push is recorded" {
	let r <- github.POST("/github", gh("push"), payload()) by GitHub
	expect r is Ok("recorded")
}

case "a ping is acknowledged" {
	let r <- github.POST("/github", gh("ping"), payload()) by GitHub
	expect r is Ok("pong")
}
```

A helper is private to its suite; see
[Helper functions in a suite](/reference/testing/#helpers).

## Share setup that runs effects

Setup that runs effects, such as creating a table or seeding rows, is a helper
that declares `given`. Each case calls it by name, so what a case depends on stays
visible where it is used:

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

The helper runs with the case's capabilities, so the case's `stub`s and
`expect Stock.run called` apply inside it. Other suites do not see it; see
[Effectful helpers](/reference/testing/#helpers-effectful) for where it can be called.

## Build N fixtures with `List.range`

A case that needs N rows, N requests or N polls builds them from `List.range(start, end)`,
the integers from `start` up to but not including `end`. It is half-open, so
`List.range(0, 3)` is `[0, 1, 2]`, and `List.range(1, n + 1)` runs to `n`:

```bynk,fragment
suite shop.stock

fn skus(n: Int) -> List[String] {
	List.range(0, n).map((i) => "sku-\(i)")
}

case "a hundred skus are distinct" {
	expect skus(100).distinct().length() == 100
}

case "the first three skus are numbered from zero" {
	expect skus(3) == ["sku-0", "sku-1", "sku-2"]
}
```

For the same thing N times, map each index to it: `List.range(0, n).map((_) => "x")`. A
range of more than a million elements faults with a message instead of exhausting the Worker;
see [List methods](/reference/types/#list-methods).

## Test with a real payload

Capture a real input from its producer (a webhook delivery, an API response)
into the project's `fixtures/` folder, and read it with a `fixture`:

```bynk,fragment
suite github.events

fixture issueOpened = "fixtures/github/issues-opened.json"

case "a real issues delivery decodes" {
	let r = read(Some("issues"), Some("d-1"), Bytes.fromUtf8(issueOpened))
	expect r is Ok(_)
}
```

The file is never part of the deployable. See
[Test fixtures](/reference/fixtures/).

## Call a route that has path parameters

A case addresses an HTTP route by the **pattern its handler declares**, not by a
URL, and passes the value of each path parameter as an argument after it:

```bynk,fragment
// the service declares: on GET("/events/last-hour/:kind") (kind: String) -> …
case "signups in the last hour" {
	let r <- api.GET("/events/last-hour/:kind", "signup") by Visitor
	expect r is Ok(_)
}
```

`"/events/last-hour/:kind"` is the route exactly as it is declared, `:kind`
included, and `"signup"` is the value of `kind`. Writing the URL a client would
send, `"/events/last-hour/signup"`, matches no declared route and is
[`bynk.test.service_unknown_route`](/reference/diagnostics/bynk.test.service_unknown_route/).
A route with several parameters takes several arguments, in the order they appear
in the path, and then the request body if the handler takes one.

Two things to know when a value is empty or malformed. The router ignores empty
path segments, so at `system` an empty value turns `/items/:id` into `/items`, which
that route does not match (`NotFound`, or `405` when another method answers
`/items`), and the handler's own check never runs; at `unit` and `integration` the
case calls the handler directly, so an empty `""` does reach it. To test the
router's rejection of a value that cannot be a path segment, pass it as a
[`Wire`](/reference/testing/#driving-a-rejection-with-wire). The full rule is in
[Call a route that has path parameters](/reference/testing/#path-parameters).

## Unwrap a fixture with `?`

In a `case`, `?` unwraps a `Result` or an `Option`, and an `Err` or a `None` **fails the
case** rather than propagating. The failure names what the operand was and the `?`'s
location, like a failed `expect`. A refined type's `.of` returns a `Result`, but any
`Result` works, whatever its error type, which is what you want for the code under test:

```bynk,fragment
case "a day reads" {
  let d = Day.of("2026-11-01")?        // Result[Day, ValidationError]
  let saved <- place.call(d)
  let id = saved?                      // Result[OrderId, PlaceError]: an Err fails the case
  let line = lines.first()?            // Option[Line]: a None fails the case
  expect len(d) == 10
}
```

The same holds in a `property` body, where it fails the property for that input. A `?`
inside a lambda, or in a helper `fn`, keeps its ordinary meaning: it returns from that
function. See [`?` in a case](/reference/testing/#question-in-case).

## Fabricate values with `Val[T]`

`Val[T]` produces a value of `T`. For a refined type it satisfies the
refinement; pass an argument to pin a specific value:

```bynk,fragment
suite quantities {
	case "vals" {
		let a = Val[Quantity]  // a valid Quantity
		let b = Val[Quantity](50)  // pinned to 50
		expect a == a
		expect b == b
	}
}
```

A `Matches`-refined string cannot be fabricated blindly by `Val` (a `for all` draws members
of its pattern instead) — a bare `Val` of one is rejected ([`bynk.val.needs_pin`](/reference/diagnostics/bynk.val.needs_pin/)); pin it
instead, or give the type an example once, where it is declared, so every `Val`
of it (and the derived smoke) has a value:

```bynk,fragment
type Code = String where Matches("[A-Z]{3}") @example("ABC")
```

The compiler checks that the example matches the pattern
([`@example`](/reference/testing/#val-example)). `Val[T]` is test-only.

## Snapshot a decoded value

A decoder's result is often a record with many fields; asserting each one by hand
is long to read and goes stale as the shape grows. Snapshot the whole value instead:

```bynk,fragment
suite github.events {
	case "an issues delivery reads" {
		let r = read("{\"id\":\"d-1\",\"action\":{\"kind\":\"Opened\"}}")
		expect r matches snapshot "issues opened"
	}
}
```

The first run fails, because nothing is stored yet. Record the snapshot, then read
it in the diff before you commit it:

```sh
bynk test --update-snapshots
git diff snapshots/
bynk test
```

The value is stored as JSON in `snapshots/<suite file>.snap.json`, with keys sorted,
so the file is a reviewable record of what the decoder produces. When the decoder
changes, the case fails with a line diff of the stored value against the new one;
run `bynk test --update-snapshots` when the change is intended, and the diff of
the snapshot file is the review. A snapshot whose case you delete is reported as
obsolete and removed by the same command. Stub `Clock` and `Random` so the value
is stable. See [Snapshots](/reference/testing/#snapshots).

## Constrain a function with `requires` / `ensures`

A **contract** states what a pure function guarantees, right on its signature —
between the return type and the body. `requires` clauses are preconditions over
the parameters; `ensures` clauses are postconditions over the parameters and
`result`, the return value:

```bynk
commons commerce.money

fn discount(p: Int, pct: Int) -> Int
	requires p_nonneg: p >= 0
	requires pct_in_range: pct >= 0 && pct <= 100
	ensures never_above: result <= p
{
	p - (p * pct) / 100
}
```

You write no test for this: in the dev/test build every call checks the contract,
and the runner **generates** arguments (filtered by `requires`) to attack the
`ensures` — reporting a shrunk counterexample if one breaks. In the deploy build
the checks are stripped, so contracts cost nothing in production. A contract is a
property that is always on; reach for a `property` only when a claim is relational
or spans calls. The runner attacks a function whenever it can draw every parameter, a record,
a list or an `Option` included; one it cannot (an effectful return, a method, a `Result`
or `Cron` parameter) is listed in the run as `guard only` and is checked only at the
calls your tests make. See the [testing reference](/reference/testing/#contracts).

To prove that a function *refuses* a call, a case can claim the refused precondition by
name: `expect charge(-1) violates a_charge_is_positive`. The claim holds only when that
`requires` clause refused the call, not when something else faulted. See
[Claiming a refused precondition](/reference/testing/#violates-requires).

## Constrain a state change with `transition`

Where an `ensures` constrains one function call and an `invariant` constrains one
committed state, a **`transition`** constrains the *move* between two — declared on
the agent, over the `old`/`new` state pair:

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

Again you write no test: a `transition` is checked at the commit boundary (from the
second commit — the first has no `old`), so it holds under every `case` at every
tier for free. See
[Agent invariants → Step invariants](/reference/agent-invariants/#step-invariants).

## Check a claim across inputs with `property` / `for all`

Where a `case` supplies its subjects, a `property` **generates** them and checks a
claim holds across many. `for all x: T` binds `x` to a generated inhabitant of
`T`; an optional `where` filters the generated tuples:

```bynk,fragment
suite pricing {
	property "more discount, never a higher price" {
		for all p: Price, a: Percent, b: Percent where a <= b {
			expect discount(p, b) <= discount(p, a)
		}
	}
}
```

Generation draws from each type's refinement domain (including boundary values).
Reach for a `property` when a claim should hold across a *range* of inputs; reach
for a `case` when one named scenario is the point. On failure a property prints a
shrunk counterexample and a reproduce line — see
[Run your tests](/book/guides/testing/run-tests/) and the
[testing reference](/reference/testing/).

## Stub a collaborator with `stub`

When a case depends on what a collaborator *returns*, override that one seam with a
`stub` clause — the capability, the method with an argument pattern, and a value
(or `fails`) on the right. It is the same seam word production uses, scoped to the
test:

```bynk,fragment
suite pricing {
	stub Rates.lookup("GBP") returns 1.25  // suite-scoped; applies to every case

	stub Rates.lookup(_) returns 1.0  // fallback; first matching clause wins

	case "a store fault faults the quote" {
		stub Kv.get(_) fails  // case-scoped; overrides for this case
		expect Prices(Val[AcctId]).quote("GBP") faults
	}
}
```

`fails` injects a *fault*, not an `Err`: the operation throws, as a real provider
failure would, and the fault propagates out of the handler. Left unclaimed it
fails the case, so a case that expects one says so with `expect <call> faults`,
giving the call itself rather than a value bound from it. To test an in-band
error instead, stub the `Err` as a value (`returns Err(…)`) and assert `expect r
is Err(_)`. See [Claiming a fault](/reference/testing/#faults).

The right-hand side is a *value* or `fails`, **never a block** — a double that
needs logic is the signal to promote the tier instead. For a collaborator whose
successive calls differ, use the **sequenced** form (one outcome per call, last
repeats):

```bynk,fragment
stub Clock.now() returns each [1000, 2000, 3000]   // three ticks, then holds at 3000
stub Net.fetch(_) returns each [fails, fails, ok(resp)]  // fails twice, then succeeds
```

`stub` is capability-only, at suite scope (every case) and case scope
(precedence: case > suite > the tier default). See the
[`stub` reference](/reference/testing/#stub).

## Script a TCP connection with `connects`

`stub Cache.withConnection(_) returns …` answers a TCP call without running the closure you wrote,
so the protocol inside it, the sends and the framed reads, is never tested. To run the closure,
script the *peer* instead. The right-hand side `connects { … }` lists what the peer does, in order:

```bynk,fragment
suite shop.cache {
	case "a ping is written and its reply read" {
		stub Cache.withConnection(_) connects {
			write "PING\r\n"
			read "+PONG\r\n"
			close
		}
		let r <- api.GET("/ping") by Visitor
		expect r is Ok("+PONG")
	}
}
```

- `read <String | Bytes>` hands the closure a chunk when it reads. Several `read`s split a reply
  across chunks, which is how a framing test is written: the real connection reassembles them.
- `write <String | Bytes>` is what the closure must write next. It is matched against the *bytes
  written*, not against the calls, so two sends that together make `"PING\r\n"` satisfy one `write`,
  and one send can satisfy two. A mismatch fails the case and names the offset, the bytes expected
  and the bytes written.
- `reset`, `close` and `hang` end the script: the connection is reset (`Reset`), ends cleanly
  (`Closed`), or never answers (`Timeout` once the instance's `@timeout` passes). Nothing may follow
  one (`bynk.stub.step_after_terminal`).

The closure runs on the real connection, so framing, buffering and limits are production's. Only the
socket is scripted. A script is a conversation, taken in order, so it fails the case, saying where, if
the closure reads past its end (end it with a terminal step to say what happens next), writes past
its end, or returns with a step left over, an unread `read` or an unmade `write`. Use it at `unit` or
`integration`; `connects` on an operation that does not run a closure on a connection is
`bynk.stub.connects_not_scoped`.

## Move the clock with `advance Clock by`

A case has one clock that starts at the epoch and moves only when the case says so.
`stub Clock.now() returns …` fixes what `Clock.now` answers; to let time pass
instead, `advance` the clock, and a window, an expiry or a rate limit that depends
on it moves with it:

```bynk,fragment
case "a hold older than fifteen minutes has expired" {
	let r <- api.POST("/holds/:id", "h1") by Visitor
	expect r is Ok(true)           // the hold is placed
	advance Clock by 16.minutes
	let e <- api.GET("/holds/:id", "h1") by Visitor
	expect e is Ok(true)           // this route answers whether it has expired
}
```

A `Log` read is cut from the same clock: `Log.append` stamps each entry with it,
so `advance Clock by 1.hour` between two appends puts them an hour apart for a
later `since`, `before` or `between`. See
[Time in tests](/reference/testing/#time-in-tests) for what each tier does with it
(`advance Clock` is refused against a deployment).

## Aliased types in a suite

A context may rename a consumed type (`consumes bynk.crypto { Digest as
CryptoDigest }`), but a suite is not a consuming context and does not see the
alias: a case that writes `CryptoDigest` is `unknown name`. Name the type by the
name its unit declares (`Digest.Sha256`). A `stub` pattern resolves in the context
under test, so it may use either name.

## Promote a case across tiers

A test declares *how much of the real world runs* with an `as <tier>` clause on its
header — `unit` (the default, elided), `integration`, or `system`. The body does
not change; only the header does:

```bynk,ignore
case "a small order prices with tax"                { … }  // as unit (default)
case "a small order prices with tax" as integration { … }  // real collaborators, one context

suite shop.orders as system {                                // contexts wired across the real edge
  case "a small order authorises end to end" { let r <- shop.orders.place(100) … }
}
```

Reach for `as integration` when the point is a unit with its **real** collaborators
in one process (no stub), and a `suite … as system` when the flow crosses
**contexts**. A `system` case addresses an `http`, `queue` or `email` service by its name (`api.GET(…)`) and an `on call` handler by its context path, and its
participants are inferred from the `consumes` graph, so there is no list to
maintain. Below `system` a case can't reach another context
(`bynk.tier.cross_context_needs_system`). A green `unit` case that *fails* when promoted means a real collaborator's
invariant caught a defect the stub was hiding. See [Test
tiers](/book/guides/testing/integration/).

## Observe a call with `expect Cap.op called …`

To assert *that* a collaborator was called — not just what the unit returned — name
the seam and a matcher. Calls are recorded automatically in the test build, so a
pure-observation case needs no `stub`:

```bynk,fragment
suite payments {
	case "a rejected charge is logged and writes nothing" {
		let r <- authorise.call(-1)
		expect r is Err(_)
		expect Logger.log called once with msg == "rejected"
		expect Store.put never called
	}
}
```

The matchers are `called`, `never called`, `called once` / `called <n> times`,
`called … with <pred>` (the predicate reads the operation's parameters by name), and
`A.op before B.op` (ordering). For anything richer, `trace(Cap.op)` binds the
recorded calls as an ordinary `List` you assert with `length()`, `all` / `any`, and
indexing:

```bynk,fragment
let calls = trace(Logger.log)
expect calls.length() == 2
expect calls.all((c) => c.msg.length() > 0)
```

## Related

- Tutorial: [Test it](/book/tutorials/testing/).
- Reference: [testing](/reference/testing/).
- Diagnostics: [`bynk.val.*` errors](/reference/diagnostics/#value-fabrication), [`bynk.observe.*` errors](/reference/diagnostics/#observation).
