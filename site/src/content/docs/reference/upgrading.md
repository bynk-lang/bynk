---
title: Upgrading
---
A 1.x release breaks an existing program only in the few cases that
[Stability and compatibility](/reference/stability/) names. Releases before 1.0.0 broke
them more freely. This page is the record of every breaking change, newest first: what
breaks, the diagnostic you will see, and the fix (`bynk check --fix` where it is
machine-applicable).

To move a project from one release to another, read the entries between the two
versions. Each [GitHub release](https://github.com/bynk-lang/bynk/releases)
repeats the entries since the previous release under **Upgrading from vX**, so
the release you are moving to tells you what to change.

A change to the layout `bynk fmt` writes counts as a breaking change here, because it turns
`bynk fmt --check` red on a project that changed no source. Its entry says so;
the fix is to run `bynk fmt` (not only `--check`) once after upgrading, and to
commit the result.

The [releases](/reference/releases/) are the history of *every* increment;
this page is only the ones that break something. A breaking change is added here
soon after it merges, under **Unreleased** until a release carries it, so the page is up to date even when its newest entry is several
releases old. **If there is no entry between your two versions, there is nothing to
change.** [`bynk upgrade-notes --from <version>`](/reference/tooling/bynk-cli/#bynk-upgrade-notes),
run with the new `bynk` and naming the version you are leaving, does that check for you. If something broke and it isn't here, please
[open an issue](https://github.com/bynk-lang/bynk/issues/new?template=bug_report.yml).

<!-- stamp:breaking-entries -->

## v1.7.0

A regex pattern with a flag group inside it, such as `(?i:…)`, or with a group name used twice, such as `(?<y>a)|(?<y>b)`, is refused with `bynk.types.regex_needs_newer_node`. Put the flags at the start, as in `(?i)…`, which applies them to the whole pattern; to ignore case in one part only, write both cases, as in `[Ii]ssue`. Give each group its own name (Soundness fix: A program that passes `bynk check` runs on every Node version Bynk supports, and Node 22 throws when it builds one of these patterns. 1.5 and 1.6 warned) (#5786)

## v1.6.0

`bynk check` and `bynk test` now refuse a history property that repeats a declared `transition` or `invariant` written with alternatives (`Placed | Cancelled`) or a payload pattern (`Some(_)`), with `bynk.history.restates_invariant`. The rule already holds on every step, so delete the property (#5769)

## v1.5.0

An agent handler with a parameter named like one of its `store` `Cell` fields now reads the parameter by that name; it read the cell, and the parameter was ignored. There is no diagnostic unless the types differ (`bynk.types.type_mismatch`). To keep reading the cell, rename the parameter (Soundness fix: A local hides an outer binding of its name, and the emitted code reads what the checker resolved; the parameter was silently dropped. No warning came first, because the old behaviour was a wrong result and not a refused program) (#5752)

## v1.4.0

A sign-in route (not a `GET`) that calls `Actor.issue` through something it calls (a function, another context's service, a capability or an agent) now answers `403` to a cross-site request and to a client that sends neither `Sec-Fetch-Site` nor `Origin`, as a route that calls it directly always has. This is a security fix, and no diagnostic reports it. Browsers on the service's own origin need no change. For a sign-in from another origin, list it in the service's `cors { origins: [...], credentials: true }`. A client that is not a browser sends a listed `Origin` or `Sec-Fetch-Site: same-origin`. Also, on a route shared by several actors, a `Signature` actor that declares a `timestamp` no longer accepts a request without that header: the next actor is tried, and if none accepts it the answer is `401`. A sender that signs the body alone must also sign and send the timestamp (Soundness fix: the reference says a non-`GET` route that issues a session is refused a cross-site request before its body runs, and the compiler left that check out when the call was in a function. It drew no warning first because the gap was itself a security fault) (#5740)

## v1.2.0

A project that names a type of an experimental item without opting in to the item, such as `R2Object` without `"bynk.cloudflare.R2"`, is refused with `bynk.stability.experimental`. Add the entry the error names to `[unstable] allow` in `bynk.toml`. Where several items use the type, any one of their entries is enough. A project that already uses the item needs no change (#5623)

## v1.1.0

A project with a `from email` service, or one that names `InboundEmail`, `InboundAttachment`, `EmailHeader`, `EmailReply`, `EmailActions`, `EmailVerdict`, `DmarcVerdict` or `SenderIdentity` from `bynk.cloudflare`, is refused with `bynk.stability.experimental` until its `bynk.toml` opts in. Add `allow = ["bynk.email"]` under `[unstable]`, or `"bynk.email"` to the list already there; no source changes. A project that uses such a package adds it to its own `bynk.toml`. Sending email is not affected (#5619)

## v1.0.0

Not a break: this is where the [compatibility promise](https://bynk-lang.org/reference/stability/) starts. A program that compiles on 1.0.0 and uses nothing experimental keeps compiling, and keeps its documented behaviour, on every later 1.x release, apart from the few exceptions that page names. Coming from v1.0.0-rc.28, there is nothing to change. Coming from v0.940.0, read the v1.0.0-rc.27 entry, on `Int` arithmetic that overflows: it is the only breaking change among the candidates.

## v1.0.0-rc.28

Not a break, but a step to hold back until you are on this release: if a `migrate from` step reads a `Map` and the step's old type gives that field no default, don't run the step on v1.0.0-rc.27 or earlier. A record whose map was empty when it was written fails to load there, with a `TypeError`. This release reads the missing map as empty. A default you added to avoid the fault (`= Map.empty()`) keeps working, and you can leave it in (#5599)

The same goes for a step that reads an old `store Map` whose keys are a `Bool`, `Instant`, `Duration`, `Decimal`, `Bytes`, `Option`, `List`, record or sum: before this release, a record with an entry in that map fails to load with `RehydrationViolation`. No default avoids that one (#5603)

## v1.0.0-rc.27

`+`, `-` and `*` on `Int`, `Duration` and `Instant`, and `sum`, now fault with `Int overflow: … is past the safe Int range` when the result is past ±(2^53 − 1), where they silently gave a rounded number. No diagnostic reports this, because it depends on the values: run `bynk check --int-overflow` once after upgrading, which lists every multiplication whose operands' types allow it, your dependencies' included. For each entry that real data could reach, give an operand a bounded type (`Int where InRange(0, 1000)`), take `.mod(m)` after each step of a hash, or use `Decimal` for a number that is really that large. Leave an entry that real data can't reach as it is: the listing is not a warning and does not fail the check, and [the reference](https://bynk-lang.org/reference/tooling/bynk-cli/#finding-multiplications-that-can-overflow) says how to read it. Most programs need no change.

**What isn't listed.** `+`, `-`, `sum` and `Instant` arithmetic are not, because they leave the range only when a value is already within a factor of two of the limit, or a total adds up very many large ones. A present-day `Instant` is about 1.8 × 10^12 milliseconds, some 5,000 times below the limit, so ordinary dates and times are safe. Check by eye only a total of very many very large values.

**What a fault looks like.** It is an ordinary handler fault: the log names `BynkIntOverflow` and the operands, and an agent handler that faults stores nothing. An HTTP route answers `500`, a cron run is recorded as failed, and a queue message or an event is retried. A handler that called the one that faulted faults too, unless it took the call's `.outcome`, which is then `Faulted`.

**Values already stored.** Nothing needs migrating. An agent's state holds no `Int`, `Duration` or `Instant` past the range, because storing one has faulted since v0.338.0, and a value in range loads as before. The change can't repair a number that was rounded and then came back into range before it was stored, for example by a division: it looks like any other. A number you bound into SQL yourself was not checked, so look at a column that holds large computed products. If you add a bound, put it on a parameter or a local value rather than on a stored field: an agent whose stored value is outside a new bound [fails to load](https://bynk-lang.org/reference/agents/#rehydration-validation).

`bynk test` sets aside a generated input that overflows and says so on the test's line, so a contract that holds needs no edit (#5578)

Not a break, but a file that changes: when `CLOUDFLARE_ACCOUNT_ID` is set, the next `bynk deploy` of an environment records that `account` for each Worker it pushes in `bynk.deploy.lock`. Commit it as usual; the ID is not a credential. [`bynk migrate sweep`](https://bynk-lang.org/reference/tooling/bynk-cli/#bynk-migrate-sweep) uses it to sweep each environment on its own account. For an environment with no account recorded yet, name it with `--account ENV=ID`, or the sweep raises no floor (#5585)

## v0.935.0

The experimental `HtmlRewriter` is now a built-in type and `Rule` is gone, so a program that wrote either out by hand, or held a rewriter in a record field or sum payload, no longer compiles; `bynk.html.rewriter_construction` is retired and `HtmlRewriter.empty().on(…)` is unchanged.

## v0.932.0

A `Secret.of(name)` whose name an immutable `let` in the same body binds to a string literal, a `const`, or text built only of those is now `bynk.secret.literal_in_source`, as `Secret.of("…")` already was; read the credential with `Secrets.get`, decode it from a token exchange's reply, or compute it at run time

## v0.931.0

Not a break, but the way to assert on the credential a request carries: `Authorization.matches(other)` compares in constant time and is available everywhere (`req.authorization.any((a) => a.matches(Secret.of("…").bearer()))` in an observation's `with`), and `Authorization.reveal()` is valid inside a test case only, `bynk.secret.authorization_reveal_outside_test` elsewhere

## v0.929.2

Not a break in a program, but a change for a tool that reads `bynk tail --format json`: it now writes an `invocation` event for every request, queue batch or cron firing Wrangler reports, including those that log nothing, so a consumer that assumed every event was a log line or an exception should skip the kinds it does not know.

## v0.929.0

The deprecated `bynk.list`, `bynk.map`, `bynk.set` and `bynk.string` commons are removed, so `uses` of any of them is now `bynk.uses.unknown_commons`, with a note naming the replacement. `bynk.list` is the `List` methods (`map(xs, f)` is `xs.map(f)`, `reverse(xs)` is `xs.reverse()`), `bynk.map` is the `Map` methods (`getOr(m, k, d)` is `m.getOrElse(k, d)`), `bynk.set` is the `Set` methods (`union(a, b)` is `a.union(b)`), and `bynk.string` is `List[String]`'s `parts.join(sep)`. Before upgrading past this release, run `bynk check --fix=bynk.list.deprecated_function` on your current release, and likewise `bynk.map.deprecated_function`, `bynk.set.deprecated_function` and `bynk.string.deprecated_function`: each rewrites every call to the method form, and cannot be run on this release. Then delete the `uses` lines that remain.

## v0.928.0

Not a break, but the way to authenticate with a credential obtained at run time: decode a token exchange's reply into a record with a `Secret` field (`type InstallationToken = { token: Secret, … }`, filled by `Json.decode`; a `Secret` is never encoded), or wrap a credential the program computes, such as a JWT it signed, with `Secret.of(jwt)`, where a string literal or a `const` is `bynk.secret.literal_in_source` outside a test case; a record that holds a `Secret` is refused wherever it would be stored, sent or returned (`bynk.types.secret_at_boundary`)

## v0.924.20

A method's `requires` and `ensures` are now enforced in the dev and test build, with `self` in scope, exactly as a free function's are. They were accepted and never checked, so a call that breached one passed silently; it now raises `BynkContractError`, and a `bynk test` case that relied on the breach fails. Fix the caller or the clause.

## v0.924.4

A `bynk deploy --percentage` that changes a contract, even a compatible one such as a new optional response field, is now refused with `bynk.split.contract_changed`. It used to start, and then failed every call between the two versions with a contract mismatch. Ship the contract change with an ordinary `bynk deploy` (`--accept-compatible-skew` if callers lag behind), then split changes that leave every contract the same. Superseded by v0.925.2: a split that changes a contract now goes ahead, with the candidate caller pinned to the candidate callee, and `bynk.split.contract_changed` is replaced by `bynk.split.contract_callee_fixed`, `bynk.split.contract_not_accepted`, `bynk.split.pin_stale` and `bynk.split.pins_too_large`.

## v0.923.0

**A property that restates a refinement.** `bynk.property.restates_refinement` now recognises the bounds of `InRange`, `AtLeast`, `AtMost`, `MinLength`, `MaxLength`, `Length` and `NonEmpty`, not only `Positive` and `NonNegative`. A property whose whole claim is one end of such a bound, or the `&&` of its two ends (`for all q: Quantity { expect q >= 1 && q <= 1000 }` over `Quantity = Int where InRange(1, 1000)`), no longer builds. Such a property proves only what the type already guarantees. Delete it, or claim something about what your code does with the value.

## v0.922.0

**`stub` accepts the seams `expect … called` observes.** At `unit`, a `stub` of a capability the context neither declares nor names in a `consumes` list is refused with `bynk.stub.not_a_seam`. Before, it was accepted and silently had no effect. This covers a platform capability consumed without naming it (`consumes bynk`): name it (`consumes bynk { Random }`). It also covers a capability only a consumed adapter's own provider is `given` (a `Fetch` behind a gateway adapter): stub the adapter's own capability instead, or test the adapter in its own suite. At `integration` such a stub is accepted and now reaches the adapter's binding.

## v0.921.1

**`bynk test` prints values in Bynk syntax.** A failed `expect` or a property counterexample shows a `Result` as `Ok(x)` / `Err(x)`, a variant without a payload as its bare name (`Declined`) and a variant with one as `Circle(radius: 5)`, not the value's JSON. The `actual` field of `bynk test --format json` changes the same way. A tool that parses `actual` as JSON needs to read the new form.

## v0.920.3

**Wider `Int` draws can fail a run that passed.** A plain `Int` in a property or contract attack is now drawn across every power of ten from 10 to 10⁹, and both also try the integer literals their clauses name (one below, at and one above each). A `bynk test` run can find an edge violation it missed before and fail where it passed. Fix the code, or the clause, that the counterexample exposes.

## v0.920.1

**`bynk deploy` waits for an open gradual deployment.** While a gradual deployment is open for a Worker it would deploy, a plain `bynk deploy` is refused with `bynk.split.open` and changes nothing. Finish or abandon the gradual deployment first.

## v0.920.0

**Contracts over records are attacked.** `bynk test` now attacks a contracted function whenever the generator can draw every parameter, records, sum types, lists, sets, maps and `Option` included, not only primitives. A function whose `ensures` was false but never attacked can start to fail. Fix the function or its contract.

## v0.919.1

**A property whose `where` rejects every draw fails.** It used to pass having checked nothing. Loosen the `where`, or narrow the bindings' types so the generator draws values it accepts.

## v0.917.0

**A `Result`'s error dropped into `None`.** `bynk.option.error_discarded` is a new warning, so a build that was clean can now print it. It fires where a `Result`'s error is thrown away with `_` and the answer is a literal `None`: a `match` arm `Err(_) => None`, `if r.isErr() { None } else { … }` (or the `isOk` form), and `let Ok(p) = r else { None }`. `Option` means "legitimately absent", and this turns a failure into an absence. Keep the `Result` (propagate it with `?`, or map the error to what the caller should see), or write `.ok()` when the discard is deliberate. `bynk check --fix=bynk.option.error_discarded` rewrites exactly `match r { Ok(v) => Some(v), Err(_) => None }` to `r.ok()`; every other shape needs a hand edit.

## v0.908.8

**`bynk fmt` lays out long signatures differently.** A handler or function signature that does not fit the line width is now broken by clause (`->`, `by`, `given`, `where`) before its parameter list is wrapped, so a file formatted by an earlier release is no longer canonical and `bynk fmt --check` fails on it (`not canonically formatted`), with no source change. Run `bynk fmt` once; the source's meaning is unchanged.

## v0.907.0

**Claim predicates.** `hasClaim` and `claimEquals` are retired, in any form, and a refinement actor's `where` is an ordinary expression over `claims`; a project that still calls either name no longer builds (`bynk.actor.claim_predicate_retired`, an error). Run `bynk check --fix=bynk.actor.claim_predicate_retired`, or accept the editor quick-fix, to rewrite `claimEquals`: `claimEquals("role", "ops")` becomes `claims.get("role") == Some("ops")` and admits exactly the same tokens. `hasClaim("n")` is not rewritten for you: it admitted a boolean `true`, a non-empty string, a non-zero number and every array or object (an empty `groups: []` included), and no single replacement matches that. Write the test for the claim's actual type: `claims.getBool("n") == Some(true)` for a boolean, `claims.getList("n") is Some(_)` for an array of strings, `claims.has("n")` for presence alone (which also admits `false`, `0`, `""` and `null`). Check the tokens your identity provider issues, in particular array-valued `groups`, `roles` and `amr` claims. A `hasClaim` inside `!(…)` needs the same decision, and a wrong guess there widens admission; `!claims.has("n")` refuses more than `!hasClaim("n")` did. A project upgrading from before the deprecation warning never saw it, and uses the same fix. An `Oidc` actor can be refined in the same way.

## v0.902.7

**`bynk fmt` keeps a suite's `uses` lines together.** A suite with two or more `uses` lines used to get a blank line between each; it now has none, as in a commons or context header, so `bynk fmt --check` fails on such a suite until you run `bynk fmt` once. A comment above a `uses` keeps the blank line the source had before it. The source's meaning is unchanged.

## v0.897.0

A record literal (or a spread override) that writes a literal outside a field's inline refinement (`Line { qty: 0 }` for `qty: Int where Positive`) is now refused with `bynk.refine.literal_violates`, where it used to compile; and a record built from a value outside the bound now faults with a `RefinementViolation` at the construction, where it used to be built and rejected only by a wire decode. Use a value inside the bound, or loosen the field's refinement.

## v0.893.0

A handler that emits an `event` whose field is outside the bound the event declares (`qty: Int where Positive` emitted with `0`) now faults with a `RefinementViolation` at the `Events.emit`, where it used to emit and be rejected only by a Workers subscriber's decode; emit a value inside the bound, or loosen the bound.

## v0.890.1

An `event` field whose refinement does not fit its base type (such as `String where Positive` or `Int where MaxLength(2)`), or whose bounds contradict each other, is now refused with `bynk.types.predicate_base_mismatch`, the matching bound diagnostic, or any other diagnostic the same `type` record field would get (such as `bynk.types.field_refinement_not_base`), where it used to compile with the refinement unvalidated; correct or remove the refinement, as for a `type` record field.

## v0.888.0

A subscriber Worker no longer answers `/_bynk/event/<service>` (the route a publisher's old fan-out Durable Object delivered to), so a publisher deployed before durable event delivery (v0.884, which cut publishers over to the subscribers' queues) can no longer deliver to a subscriber deployed by this release; its events to it are dropped until the publisher is redeployed. A project deployed as a whole is unaffected. `bynk deploy --context <subscriber>` refuses while such a publisher is outside the run (`bynk.deploy.event_publisher_pre_cutover`, naming each publisher and the command that deploys it; `--force` deploys anyway), so redeploy each publisher first, or the whole project, then the subscriber.

## v0.887.0

A refinement actor's seam now projects the identity before it evaluates the predicate, so a token that fails both the predicate and the identity's own refinement answers `401` where it answered `403`; a token that fails only one is unchanged. No source change is needed.

## v0.866.0

An emitting agent's Durable Object gains outbox rows (`o/…` keys, part of its stored data), a Durable Object alarm and an `alarm()` entry, and a subscriber can now see a repeat of an agent's event (its handler still runs once per `eventId`). An emission from a handler that erases the agent (and any outbox rows still pending from earlier handlers, which the erase discards with the alarm that would have retried them), or from a `from websocket` handler of an agent, is still sent at most once (a failed send after the commit is logged, not retried).

## v0.858.1

**A `let` that takes the name of a declared function or type.** In a service or agent handler, `let ended <- …` where `ended` is a declared function is now the error `bynk.resolve.let_shadows_fn`, and a `let` named after a declared type is `bynk.resolve.let_shadows_type`, as in a `fn`. Both were accepted before, so a project that has one stops building. Rename the binding; there is no `--fix` for it, since the new name is yours to choose. The same release makes a call to a method that a built-in type's statics lack (`List.range(0, 3)`) the error `bynk.resolve.unknown_static_member`; it used to pass the checker and stop the build with `bynk.internal.missing_checker_fact`.

## v0.857.4

**`bynk fmt` formats the expressions inside an `html"…"` fragment's holes.** A hole's expression is now written as the formatter writes it anywhere else, and the markup is left exactly as written, so a fragment with a hole written another way fails `bynk fmt --check` until you run `bynk fmt` once. The source's meaning is unchanged.

## v0.857.0

Event delivery on Workers changes meaning with no source change. A subscriber can see an event more than once (its handler runs once per `eventId`), events from one publisher are no longer delivered in emission order, a publisher no longer waits for its subscribers, and an event over 127,000 bytes as a queue message faults the emitting handler with `EventTooLarge` before it commits (it was accepted up to 1 MiB; `bynk.event.unbounded_payload` warned a release earlier). An agent's emission is sent after its commit and is still at most once: a failed send is logged, not retried. A `--context` deploy of a publisher is refused (`bynk.deploy.event_subscriber_not_ready`) until each of its subscribers has been deployed once by this release, so deploy the whole project, or each subscriber first.

## v0.856.1

A project that moved a context back to a Worker an earlier move left, on an older bynk, may have edges answering 401 (`BoundaryError: Transport` from the caller); run `bynk deploy --force` once to repair them. A project that moved a context forward on an older bynk must run a plain `bynk deploy` once on this version before moving it back, so the ledger records the pair the edge was keyed against; moves made after that re-key their edges themselves.

## v0.855.0

A client generated by `bynk client` now carries a larger runtime, so a committed client fails `bynk client --check` until it is regenerated (`bynk client`); nothing else changes for a route without an `ApiKey` actor.

## v0.850.0

A Worker that consumes two queues named `A` and `A-<environment>` can no longer be deployed with `--env <environment>`, since there one queue's messages would reach the other's consumer; rename one of the two queues, or deploy to another environment

## v0.844.7

The `actual` of a `StructuralMismatch` the generated TypeScript client returns for a request it refuses to send used to hold the caller's own value (a header value, the whole cookie string, a path segment, or the text of an error thrown while building the request). It now holds a fixed description: `an invalid header value`, `an invalid header list item`, `an invalid cookie value`, `an invalid cookie name`, `an invalid path segment`, `a typed header`, `typed cookies`, or the thrown error's class name (`TypeError`). `kind`, `path` and `expected` are unchanged. A caller that read the value back out of `actual` must keep it from the arguments it passed, which it already has.

## v0.843.1

A generated TypeScript client that sets a `Cookie` header (in `headers`, the call's `init`, or as typed `cookies`) on a call to a remote `http://` base URL now throws a `CleartextCredential` error before sending, where it used to send the cookie in the clear. Use an `https://` base URL. `http://` to `localhost`, a `*.localhost` name, `127.0.0.0/8` or `[::1]` still works, and so do anonymous calls, a `viaBinding` Service Binding, and a page's own cookie jar (`credentials: "include"`), which sets no header the client controls.

## v0.841.1

The message of a `DecodeError` reads differently. A number that is not a safe integer was `expected safe integer, got 3.5` and is now `expected safe integer, got non-integer number` (`integer outside the safe range` for a whole number past ±(2^53 − 1)); a non-finite number was `got Infinity` and is now `got non-finite number`; a sum or `Result` tag that names no variant was `got <the tag>` and is now `got unrecognised variant`; text that is not JSON was the parser's own text (which can quote the input) and is now `not valid JSON at offset N`, or `not valid JSON` where the engine gives no offset. The `kind` and `path` are unchanged. A program that matched on a message's text, or an `expect` that compares it, needs updating; match on `e.kind` and `e.path` instead.

## v0.841.0

`PgNumeric(value: String)` and `MySqlDecimal(value: String)` now take a `Decimal`, so a program that passes a string no longer compiles (`PgNumeric("12.50")` becomes `PgNumeric(12.50d)`, or `PgNumeric(Decimal.parse(s)…)` for a string that is not a literal). A `SqlValue`, `PgValue` or `MySqlValue` `match` over every variant needs the new `SqlValue` arms, `Numeric` and `Timestamp`. A typed read of a MySQL row no longer refuses an `Instant` field.

## v0.838.0

Two `from Events` services whose compiler-owned event queue names coincide (an 8-digit hash collision, vanishingly rare) now fail with `bynk.event.queue_name_collision`; rename one of the two services

## v0.837.2

A service whose signature names a type of a first-party adapter (`consumes bynk { CloseInfo, Cookie }`, an R2 or D1 type) now has that type's shape in its contract, so its contract hash changes. A caller built before this and a callee built after it (or the reverse) refuse each other's calls on that service with a contract mismatch until both are rebuilt and redeployed: redeploy both sides of a call whose signature names an adapter type. A call to a service whose signature names only your own, commons' or consumed contexts' types is not affected.

## v0.837.1

A generated TypeScript client that sends an `Authorization` header (a bearer or OIDC token) to a remote `http://` base URL, or whose WebSocket `connect` offers a token to a remote `ws://` one, now throws a `CleartextCredential` error before sending, where it used to send the token in the clear. Use an `https://` (or `wss://`) base URL. `http://` to `localhost`, a `*.localhost` name, `127.0.0.0/8` or `[::1]` (what `bynk dev` and the test tiers use) still works, and so do anonymous calls, cookie credentials (a server-side call that forwards a `Cookie` is not checked) and a `viaBinding` Service Binding, which never reaches the network. The check is on the parsed URL's hostname, so `http://localhost.evil.com` is remote. A relative `baseUrl` is checked against `location.origin`.

## v0.834.0

A `Queue @name("…")`, `from queue("…")` or `deadLetter: "…"` whose name starts with `bynk-ev-` or `bynk-dl-` now fails with `bynk.queue.reserved_name`; rename the queue (any other name, including other `bynk-` names, is unaffected)

## v0.833.0

A `uses` of a unit that declares a `messages` bundle no longer brings that unit's `render` in (`bynk.messages.cross_unit_render`), and a literal `message("code")` in a unit that declares a bundle must name a code of its `@reference` block (`bynk.messages.unknown_code`). Declare the code in the unit's reference bundle, or export a function from the unit that owns the bundle that renders it and call that, as `greeter.web` calls `greet` from `greeter.messages`.

## v0.826.0

An `out` frame that holds an `Option` now carries `{ "kind": "Some", "value": … }` or `{ "kind": "None" }`, where it carried the runtime's `{ "tag": "Some", "value": … }` or `{ "tag": "None" }`. A client that read the old shape must read the new one. A `Decimal` or `Instant` field, which the old encoding could not write (a `Decimal` threw) or wrote in its runtime form, is now its codec text or epoch milliseconds. A frame of strings, numbers, booleans, lists and plain records is unchanged. Connections open across the deploy keep the old `Option` shape until they reconnect: a socket accepted before this change records no service name and is sent as before.

## v0.825.0

Every deploy of a project that consumes, sends to or dead-letters into a queue now needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` (the token with "Queues: Edit"), even when nothing is created, because each deploy checks its queues; `wrangler login` alone is no longer enough. So does a `--prune` that deletes an orphaned queue. Without them the deploy stops before its confirmation with `set CLOUDFLARE_… to check, create or delete the account's queues: …`, having changed nothing. Set both variables. A failed queue call now reads as a REST failure, such as `POST /queues: Cloudflare answered 403 […]`, instead of wrangler's text.

## v0.820.2

A project with a `Postgres` instance has `postgres` 4.1.1 in its `bynk.lock` and `package.json` now (was 4.0.0). A build run with `--locked` is refused with `bynk.package.lock_out_of_date` ("`bynk.lock` is out of date with the manifests, and `--locked` was given") until you run `bynk fetch` and commit the lock. Nothing else changes: parameter binding, result types and the statement's wire sequence read the same as on 4.0.0.

## v0.820.0

Two HTTP routes of one context whose emitted handler names collide (`GET /a-b` beside `GET /a_b`, both `http_GET_a_b`, in one service or two), where one handler silently answered both paths, are now refused as `bynk.http.handler_name_collision`; spell one route differently

## v0.818.0

Every deploy of a project that declares a `Vectorize` now needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` (the token with "Vectorize: Edit"), even when nothing is created, because each deploy checks its indexes; `wrangler login` alone is no longer enough. Without them the deploy stops before its confirmation with `set CLOUDFLARE_… to check, create or delete the account's Vectorize indexes: …`, having changed nothing. Set both variables. A failed Vectorize call now reads as a REST failure, such as `GET /vectorize/v2/indexes?page=1: Cloudflare answered 403 […]`, still followed by the permission hint when the token lacks it.

## v0.817.0

A non-GET route whose body calls `Actor.issue(...)` now answers 403 to a request that is cross-site, or that sends neither `Sec-Fetch-Site` nor an `Origin` the service lists, where it used to run the body. A browser sign-in from another origin needs the service to declare `cors { origins: [...], credentials: true }` with that origin; a service with no `cors` accepts an issuing request from its own origin only. A non-browser client (a native app or a server) posting to a sign-in route must send an `Origin` listed in `cors` or `Sec-Fetch-Site: same-origin`, or the route should use a Bearer actor instead.

## v0.812.1

`bynk check <dir>` and `--emit` on a directory that has no `bynk.toml` or `src/` of its own but sits in a project's `[paths] include` trees now run on the enclosing project, where they used to treat the directory as a standalone source tree. `--fix` still edits only the directory named. A run that passed because the manifest was not read (its `[unstable] allow`, `[paths]` and `[env]` ignored) can now fail, or report other findings, as `bynk check` from the project root always did. A directory outside the project's sources, excluded from them, or with its own `src/` is still checked as itself. To check a tree standalone, run `bynk check` from a directory outside any project, or pass a single `.bynk` file; `--each` keeps its refusal inside a project.

## v0.812.0

Creating an R2 bucket or a D1 database now needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` (the token with "Workers R2 Storage: Edit" or "D1: Edit"), where `wrangler login` used to be enough. A deploy that needs them and lacks one stops before its confirmation with `set CLOUDFLARE_… to create the account's R2 buckets: …` (or `… D1 databases: …`), having created nothing. Set both variables. A redeploy whose buckets and databases are all recorded still works with `wrangler login` alone, and D1 migrations still run through wrangler. A failed create now reads as a REST failure after the unchanged `could not create …:` prefix, such as `POST /r2/buckets: Cloudflare answered 409 […]`.

## v0.811.0

`Response`, `BytesResponse` and `StreamResponse` gain a `setCookies` field (default `[]`), so a program that `Json.encode`s one now writes `"setCookies":[]` too, and a hand-written TypeScript binding that returns one must supply `setCookies`. A Bynk `Response { … }` literal, including every `stub Fetch.send(_) returns Ok(Response { … })`, still compiles unchanged.

## v0.810.2

building Bynk from source now needs Rust 1.98 or newer (the minimum was 1.95), because `oxc` 0.159 and later set that floor; with `rustup`, run `rustup update stable` or let the repository's `rust-toolchain.toml` install it. A released `bynk` binary, and the output it writes, are unaffected.

## v0.809.0

a `match` that covers an `HttpResult` (at top level, or inside a `Result` or `Option`) by listing every variant, with no wildcard or binding arm, is now the error `bynk.types.extensible_match_needs_wildcard`. Add a last arm `_ => …` (`Ok(_) => …` or `Some(_) => …` where it is wrapped) for the statuses a later release may add; the editor's fill-missing-arms quick-fix inserts it. A `match` in a suite case and `expect r is …` are unaffected.

## v0.807.0

Creating or pruning a KV namespace now needs `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` (the token with "Workers KV Storage: Edit"), where `wrangler login` used to be enough. A deploy that needs them and lacks one stops before its confirmation with `set CLOUDFLARE_… to create or delete the account's KV namespaces: …`, having created nothing. Set both variables (`bynk doctor` shows which is missing). A redeploy whose namespaces are all recorded still works with `wrangler login` alone, with a plan note that the account was not checked for namespaces deleted by hand. A failed KV operation now reads as a REST failure after the unchanged `could not create …:` prefix, such as `POST /storage/kv/namespaces: Cloudflare answered 400 […]`, instead of wrangler's banner.

## v0.805.0

A `Bearer` actor that already wrote `issuer` or `audience`, which were silently ignored, now enforces them, so tokens that lack or differ in that claim start getting `401`: mint them with the claim (`bynk token <Actor>` does) or remove the key. Any other `Bearer` config key is now `bynk.actor.bearer_unknown_key`. Two `Bearer` actors on one secret are now `bynk.actor.bearer_secret_shared`: declare a distinct `audience` on each, mint each actor's tokens with its own (`bynk token <Actor>`), or give each its own secret.

## v0.802.0

A WebSocket frame over 1 MiB, which used to be parsed, is now closed with `1009` unless the service sets a larger `limits { maxFrame }`. A service whose `in:` is `Bytes` now reads and sends binary messages, where it exchanged base64 JSON text; and a binary message to any other service is closed with `1003`, where it used to be read as UTF-8 and parsed. A frame the server sends over `maxFrame` now faults the send.

## v0.800.0

a decode failure on a `@name`d field of a `cookies`, `headers`, `query` or `@form`/`@multipart` `body` record now reports the wire name in its error path (`query.page-size`), not the Bynk name (`query.pageSize`), as every other codec path does; and an enum read from a path, query, header or cookie value is read by its variant's wire name. A client that matches the path text should read the wire name. The codes `bynk.types.field_name_not_request_record` and `bynk.types.field_name_record_not_boundary` are retired, because the restriction they enforced is lifted.

## v0.795.0

a `cors` origin that a browser can never send is now `bynk.http.cors_invalid_origins` at the entry, with the form to write: a trailing slash, a path, a query or fragment, an upper-case scheme or host, no scheme, a default port written out (`:443` for `https`, `:80` for `http`), or a wildcard subdomain (`https://*.example.com`). Such an entry compiled before and matched no request, so every cross-origin call from that site was refused. Write the origin as `scheme://host[:port]` in lower case, for example `"https://app.example.com"`. The origin `"null"` beside `credentials: true` is now `bynk.http.cors_wildcard_credentials`; drop `"null"` or set `credentials: false`.

## v0.791.1

a literal `Route` tag that breaks the header rules (not `X-`, characters other than letters, digits and `-`, a line break in a value) written in a helper function is now the error `bynk.email.bad_tag`, as it already was in a handler body; before, the runtime dropped the entry. Rename the tag or fix the value.

## v0.787.2

A WebSocket client that closes with a code now sees that code and reason echoed back in the server's close frame where it used to see `1005` (no status) when `on close` removed the held connection; a client that relied on `1005` there sees its own code.

## v0.786.2

A WebSocket connection opened with a Bearer token is now closed with `1008` at the first frame after that token's `exp`, where it used to keep acting indefinitely; the client reconnects with a fresh token. A connection accepted before this release has no `exp` recorded and is not closed until it reconnects.

## v0.786.0

a `Producer` refinement that names a context declaring no `Queue @name(...)` for the queue is now the error `bynk.queue.producer_never_sends`; declare the `Queue` in that context or remove the name from the refinement.

## v0.784.0

`Request.authorization` is now `Option[Authorization]`, not `Option[String]`. Build one from a `Secret`: `authorization: Some(token.bearer())`, or `Some(password.basic("alice"))` for HTTP Basic; a string such as `Some("Bearer …")` no longer type-checks, and a credential that must be text goes in `headers` with a visible `reveal()`. A request is no longer `Codable` or comparable with `==`, because it holds a secret. A hand-written `Fetch` binding reads `req.authorization.value.reveal()`.

## v0.781.0

A `from websocket` service without an `on close` handler is now the error `bynk.ws.missing_close`; add an `on close` that releases the connection `on open` handed to an agent (with the same leading route parameters and `by` as `on open`), which a departed client's connection needed anyway, since a later broadcast to it raised.

## v0.777.0

`DecodeError.kind` is a `DecodeErrorKind`, not a `String`, so `e.kind == "Malformed"` and `e.kind.concat(…)` are type errors (`bynk.types.type_mismatch`; `bynk check --fix` rewrites a comparison with a kind's name to `e.kind == Malformed`, and a string that names no kind gets no fix), and `"\(e.kind)"` still prints the name. A single-file program can no longer read `e.kind` at all: `DecodeErrorKind` is declared in the first-party `bynk.decode` commons, which a single-file program cannot reach (as it cannot reach `ValidationRule` to read `e.rule`), so there `e.kind` is `bynk.types.unknown_field` where it was a `String`; move the code into a project to keep reading it (#4475 tracks lifting this for every prelude type). The `400` bodies are unchanged.

## v0.776.0

`Secrets.get(name)` is now `Effect[Option[Secret]]` and `StoredSecret.get()` is `Effect[Secret]`, not `String`. Read the text where it must leave with `secret.reveal()`, compare with `secret.matches(candidate)` (`==` and `!=` on a `Secret` are `bynk.types.secret_not_comparable`), and stub one with `Some(Secret.of("…"))` (`consumes bynk { Secret }`). A `Secret` cannot be interpolated, JSON-encoded, used as a `Key`, or put in a record, event or `store` field, or a handler's parameter or result (`bynk.types.secret_at_boundary`). A hand-written binding that reads `Secrets.get` gets a `Secret`, not a string: call `.reveal()`.

## v0.771.0

A plain-JSON route and `Json.encodePlain` now write a payload-less sum (`enum`) as its variant's name (`"Opened"`, not `{"kind":"Opened"}`), a `String`-keyed `Map` as a JSON object and an `Instant` as an RFC 3339 string; a non-Bynk client of such a route must read those shapes. Bynk's decoder reads both forms, and tagged mode and cross-context calls are unchanged.

## v0.770.1

A WebSocket client that offers the Bearer token alone, `new WebSocket(url, [token])`, is now refused with `400` and a fixed message; offer the pair `["bynk.bearer", token]`. Only a client that does not enforce the subprotocol standard (Node's `ws`, a test harness) could use the old form.

## v0.768.0

`AnalyticsSql.query(sql, params)` is now `AnalyticsSql.query(dataset, sql, params)` and refuses SQL built at run time (`bynk.types.sql_not_literal`): pass the `Analytics` instance first and write `{dataset}` where the table name was interpolated; `stub AnalyticsSql.query(_, _)` becomes `_, _, _`.

## v0.762.0

A generated client's response union for a route with `@rateLimit` gains a `RateLimited` member (`{ status: 429, kind: "RateLimited", ... }`), so a `switch (res.kind)` that ends in an exhaustive `never` check on such a route no longer type-checks until it handles it; regenerate the client with `bynk client` and add a `case "RateLimited":` (for example, wait `Retry-After` seconds and retry). The route's contract hash moves with it, for `@rateLimit` routes only.

## v0.761.0

`bynk deploy --env <name>` no longer writes the source's `from email` addresses for a named environment (Wrangler applies `addresses` at the top level only, so they were production's, and a deploy either took production's rules over or failed after the Worker was live); the environment now claims none, and the plan says `email: none (no mapping for ...)`. To give it an address, map one: `[deploy.email."support@shop.example"]` with `address = { staging = "support@staging.shop.example" }`

## v0.760.0

every generated `wrangler.toml` gains the `nodejs_als` compatibility flag, which gives a Worker the `AsyncLocalStorage` the trace is held in; it is left out where the project's `[workers] compatibility_flags` already lists `nodejs_compat`, which provides it. A project that commits its generated `wrangler.toml` or reads its flags sees a diff on the next build. A `Logger.log` record gains `fields.trace` inside a request, replacing a field of that name, and the text of a fault or call log line ends ` trace=<id>`; a log query that matches those lines exactly needs to allow the suffix.

## v0.758.0

Mail to `user+tag@domain` now reaches the service that claims `user@domain` instead of the domain's catch-all; a catch-all that relied on receiving tagged mail should claim the tagged address explicitly (`from email("user+tag@domain")`) or read `mail.subaddress` in the service that now receives it

## v0.752.0

On an actor sum, a bare `by Forged`, `by Expired` or `by Stale` that more than one member could refuse is now `bynk.test.bad_principal_needs_arm`; name the member, as `by Forged(Browser)` (it used to act on the sum's first Bearer or Signature member).

## v0.743.0

`BoundaryRejection` gains `RateLimited(detail)`: a `match` over it with no wildcard stops compiling (`bynk.types.non_exhaustive_match` names the missing variant); add an arm for `RateLimited(_)`, or a wildcard

## v0.724.1

a program that gives an `Effect` to a generic type's parameter where the type's declaration puts that parameter directly under an `Effect` (`type Wrap[T] = { v: Effect[T] }` used as `Wrap[Effect[Int]]`, written or returned by a generic call) now gets `bynk.types.nested_effect`; such a program type-checked before but had a field `Effect[Effect[Int]]`, which cannot exist at run time.

## v0.724.0

An email `on message` handler with no `by` clause, and no `by` on its service header, is now a compile error (`bynk.actor.missing_by_on_email`). It meant "any mail, whatever its DMARC verdict" before; the fix inserts `by Sender`, which means the same, so behaviour is unchanged once migrated

## v0.723.0

A route whose typed headers record has a required field reading a header the route's actor consumes (authorization on a Bearer, Oidc or sum route, a signature header, cookie on a SignedCookie route) no longer compiles; the field was never present, except `cookie` on a SignedCookie route, which was present when the request carried a second cookie and is refused on purpose, so read cookies through a `cookies` record and the identity through the actor.

## v0.718.0

A bounded generic type applied to a type parameter that lacks the bound (`fn mk[U](xs: List[U]) -> Sorted[U]` over `type Sorted[T: Ord]`), or built by a literal whose inferred argument fails the bound (`Sorted { items: [true] }`), is now an error: `bynk.generics.missing_ord_bound` (and `missing_eq_bound`, `missing_key_bound`, `missing_codable_bound`) or `bynk.types.not_orderable` (and `not_comparable`, `not_keyable`, `not_codable`); `bynk check --fix` declares the missing bounds down a chain of generic types and functions

## v0.709.0

An `on message` handler with no `by` clause, and no `by` on its service header, is now a compile error (`bynk.actor.missing_by_on_queue`). It meant "any producer on the Cloudflare account" before; the fix inserts `by Producer`, which means the same, so behaviour is unchanged once migrated: run `bynk check --fix=bynk.actor.missing_by_on_queue`

## v0.706.0

`Instant.toString()` and `Duration.toString()` no longer give the bare millisecond count. They give RFC 3339 UTC text (`2026-11-22T10:00:00.000Z`) and unit text (`1h30m`). Code that read the old text back as a number should call `toEpochMillis()` or `toMillis()`. No diagnostic marks it, because the new text names its units and cannot be mistaken for the old number.

## v0.701.0

a program that writes `Effect[Effect[T]]`, or that instantiates a generic function so it wraps one effect in another (`wrap(e)` with `e: Effect[_]`, or `Effect.pure(e)`), now gets `bynk.types.nested_effect`; such a program type-checked before but failed at run time when a method was called on the flattened value. Sequence the effects with `andThen` or `<-` instead.

## v0.694.0

A project that sends a type its own consumer cannot accept now fails to compile (`bynk.queue.message_type_mismatch`); it already failed at run time as a message the consumer could not decode

## v0.693.0

a unit that declares its own two-parameter `type MapEntry[A, B]` now gets `bynk.resolve.duplicate_type`, because `MapEntry[K, V]` is the prelude record; rename the type.

## v0.692.0

A response with `Content-Type: text/html` now carries `Content-Security-Policy: frame-ancestors 'none'` and `Referrer-Policy: strict-origin-when-cross-origin`, so a page meant to be embedded in another site's frame stops rendering there; name the embedder with `security { frameAncestors: ["https://embedder.example"] }`.

## v0.688.0

`QueueSend.delay` is an `Option[QueueDelay]` instead of an `Option[Duration]`, so a computed `Duration` is refused with `bynk.types.some_value_mismatch` until it goes through `QueueDelay.of(d)`

## v0.687.0

A route guarded by a `Bearer`, `Oidc`, `SignedCookie` or `Signature` actor now sends `Cache-Control: private` on every response that has no `@cache` of its own, and `@cache(scope: public)` on such a route is refused with `bynk.http.cache_public_authenticated`; move a response that is the same for everyone to a `Visitor` route, or use `scope: private`.

## v0.684.0

A body-taking HTTP route with no `@limit` or `limits { maxBody }` now answers `413` for a body over 1 MiB; the build hints `bynk.http.body_cap_defaulted` name those routes, and `@limit(maxBody: …)` on a route or `limits { maxBody: … }` on the service raises the cap.

## v0.680.0

`parTraverse` on a `store Map` or a held `Map[K, Connection]` (the query form that runs a step per element concurrently and returns `()`) is now `parForEach`; the old spelling is the error `bynk.query.par_traverse_renamed`, and `bynk check --fix` renames the call.

## v0.679.0

`QueueResult` has a third variant, `RetryAfter`, so a `match` over a `QueueResult` (in a test case or elsewhere) must now name it or have a wildcard

## v0.678.0

a project whose `derives Ord` type is reordered, past what was recorded, fails the build with `bynk.types.ord_order_changed` until `bynk lock accept-order` accepts it; a project that does not reorder is unaffected

## v0.677.2

A `400 RefinementViolation` body no longer carries `violation.value`; a client that read it must stop

## v0.675.0

A queue message that does not decode is no longer retried (and eventually deleted); it is dead-lettered or dropped visibly, a `system` case that expected `Retry` for one now sees `Undecodable`, and a `match` of a queue verdict in a case must now name `Undecodable` or have a wildcard

## v0.672.0

An HTTP route whose agent call hits `AgentBusy` now answers `503` with `Retry-After: 1` instead of `500`, and is no longer reported to the platform as a fault, so a client or alert that matched the `500` must match the `503`; a cross-context call that does so is `503` too, unmarked, so its caller reads it as unreachable rather than `CalleeFaulted`.

## v0.667.0

`Kv.putTtl` takes a `KvTtl` (a `Duration` of at least 60 seconds) instead of `Int` seconds, `KvExpiration.After` takes a `KvTtl` and `KvGet.cacheTtl` an `Option[KvCacheTtl]`, so `Kv.putTtl(k, v, 86400)` is a type error: write `1.day`, or `KvTtl.of(d)` for a computed span, which for an `Int` count of seconds is `KvTtl.of(TOKEN_CACHE_SECONDS * 1.second)` (`TOKEN_CACHE_SECONDS.seconds` is not a `Duration`); the observation parameter `ttlSeconds` is now `ttl: KvTtl`, so `expect Tokens.putTtl called with … && ttlSeconds == 86400` becomes `ttl == 1.day`; a TTL under 60 seconds (30 for `cacheTtl`) is now a compile error or a `ValidationError` instead of a run-time fault, and a part second rounds towards zero rather than up

## v0.664.0

`Bytes.compare` returns an `Ordering` (`Less`, `Equal` or `Greater`) instead of `-1`, `0` or `1`; a program that compares the result with an `Int` must match on the `Ordering`

## v0.661.0

**A queue consumer with no dead-letter queue.** `bynk.queue.no_dead_letter` is a new warning on every `from queue` service whose `delivery { }` section (or lack of one) names no `deadLetter`, because a message that reaches the retry limit is then deleted. A build that was clean now prints it, once per consumer. Add `delivery { deadLetter: "<queue>" }` to keep those messages (`bynk deploy` qualifies and creates the queue), or write `deadLetter: None` to say that deleting them is intended. There is no `--fix` for it, as the queue name is yours to choose.

## v0.660.0

a `Matches` or regex-method pattern that is valid without the `u` flag but not with it (an identity escape such as `\-` outside a class, a `[\w-.]` range) is `bynk.types.invalid_regex`, with a note naming Unicode mode; drop the needless backslash

## v0.659.0

Routes that overlap are now tried by position, not by spelling: at the first segment where two routes of a method differ, a literal beats a `:name` (so `GET /a/b/:y` now beats `GET /a/:x/c` for `/a/b/c`, where the alphabetical tie-break picked `/a/:x/c`), and a route that every other route of its method answers first is refused with `bynk.http.unreachable_route`: remove it or make it match a path the others do not. Literal routes also now ignore empty segments (`/items/` reaches `GET /items`) and compare percent-decoded.

## v0.658.0

A cron `Err` is no longer logged as `cron <expr> failed <payload>`; the log is now a structured record with the error's type and variant only, so an alert keyed on the old line stops matching, and the payload no longer reaches the log

## v0.656.0

A context that writes a bare `consumes bynk` (no braces) and declares its own `CallOutcome`, `CallFailure` or `Refusal` now fails as `bynk.consumes.name_conflict`; rename the type, or consume only what you use with `consumes bynk { … }`.

## v0.655.1

`BoundaryRejection` gains `MalformedPath(detail)`: a `match` over it with no wildcard stops compiling (`bynk.types.non_exhaustive_match` names the missing variant); add an arm for `MalformedPath(_)`, or a `_` arm. A request whose path cannot be decoded now answers `400`, where it answered `500` and was reported as a fault.

## v0.654.0

A JSON `body` route now answers `415 UnsupportedMediaType` to a request whose `Content-Type` is present and is neither `application/json` nor a `+json` type, where it tried to parse the body (a form post got a `400 MalformedJson`). A client that posts JSON labelled as a form, such as `curl -d '{…}'` without a header, must send `Content-Type: application/json`; a request with no `Content-Type` is still accepted.

## v0.652.0

A cron schedule with irregular whitespace (a double space, a tab, a leading or trailing space) now fails as `bynk.cron.invalid_schedule`, as does any schedule Cloudflare would reject (`61 * * * *`); write the fields separated by single spaces (the note gives the corrected form). A schedule that smuggled a `"` or `\` into a field, which the old field-count check let reach `wrangler.toml`, is refused too, closing that TOML-injection path.

**Two advisory warnings on a valid schedule.** A schedule that Cloudflare accepts can now draw `bynk.cron.numeric_weekday` and `bynk.cron.uneven_step`. The first fires when a day of the week is a number: on Cloudflare `1` is Sunday, so a number is a day earlier than standard cron's (`5` is Thursday, not Friday). Write the name (`FRI`) to say which day you mean, and check that an existing number still means what you intended. The second fires on a `*/n` step in the minute or hour field that does not divide the field's range (`*/7` in the minutes), so the last gap before the range restarts is shorter than `n`. List the times you mean, or use a step that divides it. Neither has a `--fix`; both are silenced by writing a name or an explicit list.

## v0.651.0

`1.hours` (and every `1.<plural unit>`) no longer parses as a `Duration` literal: it is `bynk.duration.unit_agreement`, with a machine-applicable fix-it writing `1.hour`. Run `bynk check --fix=bynk.duration.unit_agreement` to apply it. `5.hour` is the same error, and a word after an integer literal that names no unit (`5.hr`) is `bynk.duration.unknown_unit`, where it used to be a field access on an `Int`.

## v0.648.1

A handler on a `by` route that reads `headers.bearer()` or `headers.get("authorization")` (or the `Signature` header) now gets `None`, because the seam consumed it; take the identity from the `by` binding instead.

## v0.647.0

`String` `<`, `sortBy`, `min`, `max` and `Ord` now order by code point, not UTF-16 code unit, so text mixing a character above U+FFFF with one in U+E000..U+FFFF sorts differently; `MinLength`, `MaxLength` and `Length` now count code points at run time too (an emoji counts once). No diagnostic; no fix-it is needed for BMP-only text.

## v0.646.0

"`List.parTraverse` now returns `Effect[List[U]]`, the steps' values in input order; the old behaviour (steps returning `Effect[()]`, result `Effect[()]`) is `parForEach`. A call whose step returns `()` still type-checks but is the warning `bynk.list.par_traverse_unit`, and where its result is used as `Effect[()]` it is also a type error; `bynk check --fix` renames the call to `parForEach` in both cases. `parTraverse` on a `store` query or a held `Map` is unchanged."

## v0.645.0

`T.of(x)` on a named type with no predicate (`type Id = Int`) now returns `T`, not `Result[T, ValidationError]`, so `Id.of(n)?` or a `match` on it stops compiling (`bynk.types.question_on_non_result`, with a machine-applicable "drop the `?`" fix-it); the emitted TypeScript `Id.of(n)` returns the branded value, not a result object. Adding a predicate later turns `.of` back into a `Result`. A `Float` named type stays fallible.

## v0.644.0

A cron handler declared `(at: Int)` is now `bynk.cron.bad_params`, and a test's `svc.schedule("…", 3600000)` address needs an `Instant`; write `(at: Instant)`, `Instant.fromEpochMillis(3600000)`, and `at.toEpochMillis()` where the body needs the number. `bynk check --fix` makes both edits from v0.644.0 on: it declares the parameter an `Instant` and reads each use of it as `at.toEpochMillis()`, and wraps an `Int` address as `Instant.fromEpochMillis(…)` around the whole expression (`due() + 5 * 86400000` becomes `Instant.fromEpochMillis(due() + 5 * 86400000)`). A handler whose body binds the same name again, and an address that is not an `Int`, are left as they are, with the diagnostic, for you to rewrite.

## v0.642.0

An `on call` handler with no `by` clause, on the handler or the service header, is now `bynk.actor.missing_by_on_call`; it used to default silently to `Caller`. Run `bynk check --fix=bynk.actor.missing_by_on_call` to insert `by Caller`, which is what the handler did before, then narrow it if you want fewer callers. Agents, cron, queue and `Events` handlers are unchanged.

## v0.641.0

The compiled JavaScript moves from `<output>/../out-js` to `<output>/out-js`, and the emitted `tsconfig.json` now has `"outDir": "./out-js"` and excludes `out-js`; anything that read `../out-js` (a script running the `tsc`-built JavaScript, a Wrangler or CI step pointing at it) must read `<output>/out-js`, and a `tsconfig.json` copied from an earlier output needs the same two changes. `out-js` is now compiler-owned: a later `bynk build` or `bynk test` into the same `--output` removes the `.js`, `.map` and `.json` files it did not write, so copy `out-js` elsewhere (or run it) before the next build.

## v0.640.0

A route containing `*`, `{` or `}`, such as `on GET("/files/*key")`, used to match those characters literally and is now refused with `bynk.http.reserved_route_syntax`. To match one literally, take the segment as a `:name` parameter and check its value in the handler.

## v0.639.57

A service that declares two `on call` handlers no longer compiles (`bynk.service.duplicate_call_handler`). Only the last one ever ran, so delete the other, or move it into a service of its own.

## v0.639.35

An `expect` predicate that holds an effectful call, such as `expect [Logger.log("x")].length() == 1`, is now `bynk.expect.impure_predicate`, and an effectful call in a `with` predicate is now `bynk.observe.impure_with`. Run the call first with `let x <- …` and state the claim about `x`.

## v0.633.0

a `[test.targets.*]` `vars` entry named `BYNK_DATASET_…` is now a manifest error ("`vars.BYNK_DATASET_…` is reserved"), because `bynk` writes that name to carry an `Analytics` dataset's qualified name; rename the variable

## v0.619.0

`consumes` is per file, for every unit and for suites: a file that names a type (or a variant), a capability or a service that its own `consumes` does not bring in now fails `bynk check` with `bynk.consumes.type_not_selected`, `bynk.consumes.capability_not_selected` or `bynk.consumes.unit_not_consumed` (these were warnings since v0.614.0). Run `bynk check --fix=bynk.consumes.type_not_selected,bynk.consumes.capability_not_selected,bynk.consumes.unit_not_consumed` to add the clauses to each file, on this version or on v0.614.x, where the fixes are attached.

## v0.611.0

A bundle with a composition root (some context consumes another context's service or capability, emits events, or derives a capability) whose context requires a capability it declares but does not provide now fails `bynk check` with `bynk.capability.not_provided`; its `compose.ts` never type-checked. Add `provides Cap = …` to that context; a test `stub` still replaces it in the cases that stub it

## v0.606.1

A project with a `Postgres` instance has `postgres` 4.0.0 in its `bynk.lock` and `package.json` now (was 3.4.5). A build run with `--locked` is refused with `bynk.package.lock_out_of_date` ("`bynk.lock` is out of date with the manifests, and `--locked` was given") until you run `bynk fetch` and commit the lock. Bynk keeps postgres.js 3's parameter typing (`infer: true`), so `PgTimestamp`, `PgBoolean` and `PgBytea` bind as documented. One difference remains: a statement with several commands and no parameters (`create table a(…); create table b(…)`) now reports an empty row for each command and a `rowCount` of the commands, where it reported none and 0; a single statement is unchanged.

## v0.605.0

`~>` is removed; run `bynk check --fix` on v0.603.x first, or rewrite `~> e` as `e.detach()` (written `do e.detach()` as a statement). A program that still contains `~>` fails with `bynk.parse.removed_send_arrow`.

## v0.603.10

The release added the standard-library names `Claim`, `Claimed` and `AlreadyClaimed` (`bynk`) and `ContainerError`'s variants `StartFailed`, `Unavailable`, `Timeout` and `Network` (`bynk.cloudflare`). They were in scope for any `consumes bynk` or `consumes bynk.cloudflare`, even a selective one, so a suite `type Claim` or `type Claimed` was refused with `bynk.suite.type_name_clash`, `firstAs[Claim]` in a suite read the standard-library enum (`bynk.types.sql_row_shape`), and a bare `Unavailable(…)` of your own sum was `bynk.resolve.ambiguous_variant`. Rename the declaration, or qualify the variant (`ClaudeOutcome.Unavailable(…)`).

## v0.603.8

A project with an inbound email service has `postal-mime` 4.2.0 in its `bynk.lock` and `package.json` now (was 4.1.4). A build run with `--locked` is refused with `bynk.package.lock_out_of_date` ("`bynk.lock` is out of date with the manifests, and `--locked` was given") until you run `bynk fetch` and commit the lock.

## v0.603.6

`bynk doctor`, `bynk dev` and `bynk deploy` now want wrangler 4.162.0 or newer: an older one is warned about, and `bynk deploy` refuses to push a context with an agent on it (`bynk: wrangler X is older than 4.162.0 …`); upgrade with `npm install -g wrangler@4`.

## v0.602.1

`IndexInfo.metric` (the result of the experimental `Vectorize.describe`) is now `Option[String]`, because a real index reports no metric; code that reads `info.metric` as a `String` fails to type-check, so match it as `Some(metric)` or `None`

## v0.594.1

A `Vectorize` instance declaring `@dimensions` below 32 is now `bynk.capability.invalid_option` at compile time; Cloudflare refuses to create such an index, so a deploy could never have succeeded. Declare at least 32 dimensions.

## v0.587.0

`Idempotency.dedup[T]` and `remember[T]` now require `T: Codable` (bynk.types.not_codable otherwise), so `dedup[()]`/`remember[(), ()]`, the presence-marker idiom, is refused: use `Idempotency.claim(key, …)` for a key-only check, or `dedup[Bool]`/`remember[Bool]` for a cached marker. A Worker that calls `dedup`/`remember` now gets an implicit D1 database (`<worker>-idempotency`) created by `bynk deploy`, and starts with an empty cache.

## v0.584.0

The `Idempotency` test double now honours `expiresAfter` on the harness clock, so a case that `advance`s `Clock` past a `remember` window sees `dedup` return `None`, and a zero or negative `expiresAfter` lapses at once; before, the entry never lapsed.

## v0.583.0

A user-declared capability operation whose return type mentions a `Codable` type parameter was `bynk.generics.codable_op_return`; it is now `bynk.generics.codable_op_return_not_first_party`. Return plain data, such as a `String`, and decode it where you call the operation with `Json.decode[T]`.

## v0.582.0

A `claim` in a service handler that fails (a fault, a returned `Err`, or a 5xx `HttpResult`) is now released, so a retry can claim again; before this change a claim was held for its whole window whatever the outcome.

## v0.579.0

The `Idempotency` test double now honours `expiresAfter` on the harness clock, so a case that `advance`s `Clock` past a `remember` window sees `dedup` return `None`, and a zero or negative `expiresAfter` lapses at once; before, the entry never lapsed.

## v0.578.0

A `Cookie { name, value }` literal named for a field of a `cookies` record whose literal `value` that field's decoder rejects (`value: "dark"` for an enum read as `Dark`) is now the error `bynk.http.cookie_value_undecodable`, and an untyped `Cookie` literal named like a `SignedCookie` actor's session cookie is `bynk.actor.signed_cookie_write_literal`; fix the value, write it with `Record.field.cookie(v)`, or write the session cookie with `Actor.issue`/`Actor.expire`.

## v0.576.1

A `MySql.run` whose `insertId` or `affectedRows` is past 2^53 now answers `Err(MySqlFailed(0, …))`, where it read as `0`; match `MySqlFailed` as for any other failure.

## v0.549.4

Generated Workers pin `compatibility_date = "2026-08-04"`, so `bynk dev` needs wrangler 4.120.1 or newer; `bynk doctor` and `bynk dev` warn about an older one. Update with `npm install -g wrangler@4`.

## v0.545.0

`parTraverse`, `parTraverseAll` and `parTraverseTry` closures that write an agent's `store` (`put`, `remove`, `update`, `upsert`, `add`, `append`, or `:=`) are now refused with `bynk.par.store_write_in_closure`: run the loop with `forEach` (or `traverseAll`/`traverseTry`), or do the writes after the parallel part.

## v0.542.0

`BoundaryRejection` gains `MalformedForm(detail)`: a `match` over it with no wildcard stops compiling (`bynk.types.non_exhaustive_match` names the missing variant); add an arm for `MalformedForm(_)`, or a `_` arm.

