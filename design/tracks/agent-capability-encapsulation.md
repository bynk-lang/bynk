# Agent capability encapsulation — the boundary rule, `fn` reach and the Workers wire

- **Status:** Settled (21 December 2026). The maintainer accepted every
  recommendation as written: Q1 to Q8 (§9; the ruling is recorded on #5542).
  Re-grounded on `main` at `2382110c`: the original soundness bug no longer
  reproduces, so the track is narrowed (§2, §6). Spine issue: #5543. Slices S0
  to S4 (§8) become sub-issues of it; none is built until its proposal is
  `accepted`. S0 (the ADR and its regression tests) and S3 (the Reference) are
  done ahead of 1.0.0. S1 is done: agent handlers in #5697, `given` functions in
  #5698. S2 and S4 are not started. One exception to the
  rule, which §2 missed: a *provider* that calls an agent must list the agent
  handler's capabilities (`bynk.provider.agent_call_undeclared_capability`).
- **Realises / supersedes:** the cross-boundary half of the *"Inference of
  `given`"* question (`bynk-type-system.md` §2.6.4), answered by
  **encapsulation, not propagation**: an agent method owns and provisions its
  own capabilities, and a caller names none of them in its `given`. Mirrors the
  cross-context service boundary (ADR
  [0008](../decisions/0008-cross-context-capabilities-local.md) local
  instantiation, ADR [0092](../decisions/0092-cross-context-caller-value.md)
  caller-value boundary).
- **Posture:** Feature track per
  [ADR 0076](../decisions/0076-feature-track-posture.md), run per
  [ADR 0167](../decisions/0167-feature-tracks-run-github-native.md). It
  qualifies on one axis: it fixes a rule that another track leans on (§6).
- **Governing records:**
  [ADR 0127](../decisions/0127-capability-requirement-provenance.md)
  (requirement provenance, the ghost `given`, and `by` refused on an agent
  handler), [ADR 0726](../decisions/0726-given-on-context-functions.md) (`given`
  on context functions), [ADR 0693](../decisions/0693-exec-context-in-functions.md)
  (the hidden execution-context parameter),
  [ADR 0781](../decisions/0781-serialise-agent-handlers.md) (agent calls and
  re-entrancy), [ADR 0008](../decisions/0008-cross-context-capabilities-local.md)
  and [ADR 0092](../decisions/0092-cross-context-caller-value.md).
- **Consumer:** [`fn-agent-calls.md`](fn-agent-calls.md) (#5534, Settled). Its
  S1 and S3 are sequenced after this track's S1 (§8).
- **Code on `main`:** cited by symbol, never by line, as of `2382110c`. The
  book's reference pages are cited from `site/src/content/docs/reference/`.

## 1. The theme

### 1.1 What this track settles

An agent method declares the capabilities it uses (`on call put(..) given
Clock`). A caller that calls it names none of them. The track originally
existed because that combination emitted TypeScript `tsc` rejected. It no
longer does (§2.1). What is left is:

1. **The rule, stated and recorded.** Which side owns an agent's capabilities,
   per target, and what the emitted `deps` of a caller may carry (Q1, Q2).
2. **The `fn` gap.** A `fn` that calls an agent (#5534) has an exact `deps`
   type, so the rule's emit-level mechanism does not reach it (Q3).
3. **The Workers wire.** The caller's `deps` still ride the request to a
   Durable Object that ignores them (Q5).
4. **The original B1 call** (a bundle composition root), re-weighed against
   1.0 stability (Q2).

### 1.2 Recommendations in one place

| # | Question | Recommendation | Rule before 1.0? |
|---|---|---|---|
| Q1 | Is the track still needed? | Yes, narrowed: the rule, `fn` reach and the wire. Retitled accordingly. | Yes: the rule |
| Q2 | Bundle model (B1) | **B0**: keep the emit-level widening; the host supplies the capability union through the caller's `deps`; the source never names it. Defer the module-level holder (B1a) as an additive, optional fallback after 1.0. | Yes: B0 as the rule; B1a no |
| Q3 | Reach of a `fn` that calls an agent | Extend the same widening to `given` functions, with a per-function summary resolved to a fixed point over the call graph. | Yes: it unblocks #5534 S1/S3 |
| Q4 | Record the source rule | One ADR: a caller never names an agent's capabilities; the ledger never counts them against the caller. | Yes |
| Q5 | Workers wire | Stop sending the caller's `deps` to the Durable Object; it rebuilds everything from its own `env`. | No (internal route) |
| Q6 | `__exec` and the events callback on the bundle | They stay the must-cross items, threaded per call, as today. | No |
| Q7 | Test mocking | Unchanged under B0. `stub Cap.op` and `stubAgents` keep working. | No |
| Q8 | Retire this doc | When S1 to S3 land, move the rule into the book and the ADR, and remove the doc. | No |

## 2. What is true today

### 2.1 The earlier draft's repro no longer fails

The earlier draft's repro (a `Cache` agent method needing `Clock`, called from
an HTTP handler that declares no `given`) was re-run on `main` for both
targets. The handler line gains `by v: Visitor`, which an HTTP route now
requires; nothing else changed. The source checks clean. On `--target bundle`
the emitted caller is:

```ts
async http_POST_put(body: PutReq, deps: { Clock: Clock }): Promise<HttpResult<string>> {
  const __r0 = await __makeSessions(body.token).put(body.token, body.userId, deps);
```

and `tsc --noEmit -p .` on the output exits 0. The mechanism is in the emitter:
`LowerCtx::record_agent_call` folds the callee method's `given` capabilities
into the handler's requirement set, and `effective_given` (in
`emit/service.rs`) widens the handler's `deps` *type* with them. Its own
comment says why that is safe: "compose always instantiates the full capability
union into the runtime deps value, so this widening only brings the deps type in
line with the value". The same widening applies to agent handlers
(`emit/agent_dispatch.rs`) and websocket bodies (`emit/websocket.rs`).

So the original bug is closed by **emit-level propagation**, not by
encapsulation. The source is capability-free at the call; the emitted type is
not.

### 2.2 The earlier draft's two "spike findings", re-checked

1. *"Neither target self-provisions an agent's capabilities."* **Out of date for
   Workers.** The generated Durable Object rebuilds its `given` providers inside
   the `/_bynk/agent/<method>` branch (`const __givenDeps = { Clock: new
   SystemClock() }`, spread over the wire `deps`), and rebuilds `env` and its
   events fan-out from its own `this.__env` (#3132, #4554, #4799). The runtime
   strips `env` and every `__`-prefixed key from the caller's `deps` before they
   go on the wire (`stripRebuiltDeps`, `WIRE_SAFE_DEPS_KEYS` in
   `runtime/src/agent.ts`). What still goes is the rest of the caller's `deps`,
   serialised as JSON and then overridden by the rebuilt providers.
2. *"The bundle has no composition root."* **Partly out of date.** A bundle has
   `composeApp` (`emitter/compose/bundle.rs`) that builds every context's
   providers, and the agent registry has `__resetAgents`. But handlers are still
   plain module-level functions taking `deps` per call
   (`api.http_POST_put(body, deps)`), and an agent factory
   (`__makeSessions(key, env?)`) takes no capabilities. There is still no site
   where an agent could obtain a capability other than through the caller's
   `deps`, which is why B1 stays an open call (§4).

### 2.3 What `fn` gets, and does not

A `given` function's `deps` is typed "exactly the capabilities it names"
(ADR 0726 C), emitted in `BodyMode::GivenFn`. `effective_given` is applied to
service handlers, agent handlers and websocket bodies, **not** to `given`
functions. A `fn` that called `Sessions(id).put(..)` would forward its `deps`,
typed with only what it names, to a method wanting `{ Clock }`: the `tsc`
failure the old draft described, now confined to the one body kind the
widening does not cover. This is the gap the track closes for #5534.

### 2.4 What already landed from the earlier draft

The discoverability half (ADR 0127: the requirement ledger, the ghost `given`,
and `by` on an agent handler refused as `bynk.actor.by_on_agent`) is on `main`
and unchanged. The taxonomy of §5 is still the right split.

### 2.5 Test mocking today

A `case` calls a handler with the harness's `deps` (`__makeTestDeps`), which
carries every stubbed and unstubbed capability, so a widened handler receives
the capability its agent method uses from the same record. Agent calls are
stubbed by class (`stub Agent.method(..)`, `__stubAgents`), not through `deps`.
Nothing about mocking depends on where an agent obtains a capability.

## 3. Goals and non-goals

**Goals.** One recorded rule for the boundary. A `fn` can call an agent whose
method needs capabilities, with no `given` for them in the `fn`. No change to a
program that compiles today. No public-shape change to the library bundle
before 1.0.

**Non-goals.** A new surface for naming agent capabilities. Static re-entrancy
analysis (ADR 0781). Reaching another context's agents. Cross-context
capability rules, which ADR 0008 and 0092 already settle.

## 4. The open call: where the bundle composes an agent's capabilities

The earlier draft's candidates, re-weighed against what is now on `main`.

- **B0 (new): keep what exists.** The host supplies the capability union in the
  caller's `deps`; the emitter widens each caller's `deps` *type* with the
  capabilities of the agent methods it calls; the source names none. Costs
  nothing now, is the shipped behaviour, and keeps `__makeTestDeps` as is. Its
  boundary is source-level only: the caller's emitted `deps` and a host's
  composition still name capabilities the caller's `given` does not.
- **B1a: a module-level capability holder** the host populates once. Faithful
  to "the caller forwards nothing", but a required init step and a change to
  mocking. Because a bundle's handlers take `deps` per call, one holder per
  process cannot serve two different `deps` in one run, which tests do, so it
  needs a per-case reset beside `__resetAgents`.
- **B1b: the factory resolves providers.** Works only for capabilities with a
  `provides`, so it fails for the first-party case that motivated the track.
  Rejected.
- **B1c: thread the composed deps.** In effect what B0 already does.

**Recommendation: B0 now.** The motivation that favoured B1a is gone, and B1a
is a public-shape change for a rule the source already satisfies. B1a stays
available later *without breaking a host* if the holder is optional and falls
back to the caller's `deps`; that is why it need not be ruled before 1.0.

## 5. The deps-split taxonomy (normative, unchanged)

1. **Agent-owned:** capabilities (`given`) and `env` (Durable Object namespace
   bindings). On Workers the object rebuilds them from its own `env` (§2.2).
2. **Execution context:** `__exec`. On Workers the agent is its own object, so
   nothing crosses. On the bundle there is one request context, so `__exec` and
   the events callback (`__eventsDispatch`) are the must-cross items, threaded
   per call and gated on `~>` / `Events`, as in `emit/service.rs` today.
3. **Service-boundary-only:** `identity`/`who` and `surface`. Neither crosses
   (`by` on an agent handler is `bynk.actor.by_on_agent`, ADR 0127).

The request payload crosses as the method's explicit parameters.

## 6. How it meets fn-agent-calls (#5534)

The settled `fn-agent-calls.md` rules that a `fn` that calls an agent declares
`given A` and **none of the agent's capabilities** (its Q3). Under B0 that is
met in source and needs one emit change:

- Give a `given` function the same widening a handler has: its `deps` type
  gains the capabilities of the agent methods its body calls, and its callers
  (handlers or other functions) gain the function's widened set. Compose
  already builds the full union at run time, so this is a type change, not a
  runtime one.
- The widened set needs a **summary per function** (its declared `given` plus
  its callees' agent-method capabilities), resolved to a fixed point so mutual
  recursion needs no ordering. ADR 0693's execution-context parameter already
  works this way for `~>`.
- The ghost-given ledger must not count an agent method's capabilities as the
  caller's uncovered requirement, in a `fn` as in a handler. It does not in a
  handler today; S0 confirms the same for `fn`.
- On Workers a `fn`'s `deps` also needs `env` to address the agent
  (`__makeSessions(key, deps.env)`), which a handler's `deps` already has.

`fn-agent-calls.md` sequenced its S1 and S3 after "encapsulation slice 1 (the
deps split and the bundle composition root)". With Q2 = B0 the gating item is
**S1 of this track** (§8): small, with no public-shape effect. If B1a is chosen
instead, the gating item is the larger earlier slice.

## 7. The 1.0 position

B0 and the `given`-function widening are additive: a program that compiles
keeps compiling, and no wire format or library shape changes. The Workers wire
change (Q5) alters an internal route that already tolerates a missing `deps`
(`deps ?? {}`), so a rolling deploy with mixed versions is safe either way.
What must be fixed before 1.0 is the **rule**: the book and an ADR state that
an agent's capabilities are supplied to it, not named by its callers.

## 8. Slices

| # | Slice | Unblocks |
|---|---|---|
| S0 | The ADR (below) and probes: keep the §2.1 repro as a `tsc_verify`-style regression on both targets; confirm the ledger does not count agent-method capabilities against a `fn` caller | rulings |
| S1 | Widen a `given` function's `deps` with its callees' agent-method capabilities; per-function summary to a fixed point; callers widen from it | **#5534 S1 and S3** |
| S2 | Workers: stop sending the caller's `deps` to the Durable Object; keep `stripRebuiltDeps` as the guard until nothing is sent | none |
| S3 | Reference and book: the boundary rule, contrasted with the cross-context boundary | none |
| S4 | *After 1.0, optional:* the capability holder (B1a) as a fallback to the caller's `deps` | none |

**ADR to land up front.** *An agent owns its capabilities; a caller never names
them.* It records the rule and the §5 taxonomy, B0 as the bundle model with B1a
reserved, and that the ledger never counts them against a caller. It is a new
ADR (the next free number is 1265 at the time of writing; confirm at
authoring), and it amends nothing already accepted. It supersedes ADR 0127's
remark that the boundary fix awaits this track.

## 9. Decisions: the questions and their recommendations

**Q1. Is the track still needed?** *(Ruled: accepted as recommended.)* Yes, narrowed to the rule, `fn` reach and
the wire (§1.1). The `tsc` bug that justified it is closed by the emit-level
widening (§2.1). *Before 1.0: yes (the rule).*

**Q2. Which bundle model?** *(Ruled: accepted as recommended.)* B0 (§4). B1a is deferred and, when it comes, is an
optional fallback so it cannot break a host. The earlier draft's recommendation
of B1a rested on a `tsc` failure that is no longer there. *Before 1.0: B0 as
the rule, yes; B1a, no.*

**Q3. How does a `fn` that calls an agent get the agent's capabilities?** *(Ruled: accepted as recommended.)*
Through the same widening, summarised per function (§6). It is the only change
#5534 needs from this track. *Before 1.0: yes.*

**Q4. Is the source-level rule recorded?** *(Ruled: accepted as recommended.)* Yes, one ADR (§8): a caller never
names an agent's capabilities, and the requirement ledger never counts them
against it. *Before 1.0: yes.*

**Q5. Does the caller's `deps` still go to the Durable Object?** *(Ruled: accepted as recommended.)* No. The object
rebuilds providers, `env` and its fan-out from its own `env`, so the strip
becomes unnecessary. *Before 1.0: no, internal.*

**Q6. Do `__exec` and the events callback stay per-call on the bundle?** *(Ruled: accepted as recommended.)* Yes
(§5). *Before 1.0: no.*

**Q7. Does test mocking change?** *(Ruled: accepted as recommended.)* No, under B0. (Under B1a it would: a test
mocking an agent's `Clock` would have to configure the holder.) *Before 1.0:
no.*

**Q8. When does this doc go?** *(Ruled: accepted as recommended.)* When S1 to S3 land, the rule moves to the book
and the ADR and the doc is removed. *Before 1.0: no.*

## 10. Docs delta

Reader-facing, current version only, saying "experimental" once where a page
needs it:

- `reference/agents.md`, *Capabilities a handler needs*: a paragraph saying a
  caller does not declare the capabilities an agent method uses; the host or
  platform supplies them.
- `reference/bynk-capabilities.md`: the boundary rule beside the cross-context
  rule, with the contrast.
- The guide that will carry "Calling an agent from a function" (#5534 S6) links
  to it.

## 11. Findings (probes, 21 December 2026)

Scratch project, one context `commerce` with the earlier draft's repro and
`by v: Visitor` on the route (the only change):

- `bynk compile --target bundle`: emits `deps: { Clock: Clock }` on the handler;
  `tsc --noEmit -p .` on the output exits 0.
- `bynk compile --target workers`: the handler's `deps` is `{ Clock: Clock; env:
  { SESSIONS: DurableObjectNamespace } }`; the Durable Object's
  `/_bynk/agent/put` branch builds `__givenDeps = { Clock: new SystemClock() }`
  and spreads it over the (stripped) wire `deps`.
- A `fn` cannot yet call the agent (`bynk.resolve.unknown_function`), so §2.3
  is read from code (the callers of `effective_given`); S0 verifies it once
  #5534's S1 can compile the shape.
