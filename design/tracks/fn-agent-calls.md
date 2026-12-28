# Calling an agent from a `fn`

- **Status:** Settled (21 December 2026). The maintainer accepted every
  recommendation as written: Q1 to Q8 (§9; the ruling is recorded in a comment
  on #5534, comment 7908503411). Spine issue: #5534. S0 to S6 are built as one
  increment (#5698), experimental behind `bynk.given.agents`; retiring the app's
  marked sites is its own work.
- **Realises:** #5534, *Track: calling an agent from a fn*. The slices (§7)
  were built together under #5698, a sub-issue of it.
- **Posture:** Feature track per
  [ADR 0076](../decisions/0076-feature-track-posture.md), run per
  [ADR 0167](../decisions/0167-feature-tracks-run-github-native.md). It
  qualifies on two axes: it spans several increments, and it touches the
  capability boundary that
  [`agent-capability-encapsulation.md`](agent-capability-encapsulation.md)
  is still settling.
- **Governing records:**
  [ADR 0726](../decisions/0726-given-on-context-functions.md) (`given` on
  context functions: the inclusion rule and the hidden `deps` parameter),
  [ADR 0693](../decisions/0693-exec-context-in-functions.md) (the hidden
  execution-context parameter),
  [ADR 0781](../decisions/0781-serialise-agent-handlers.md) (one handler at a
  time per instance; `ReentrantAgentCall`),
  [ADR 0109](../decisions/0109-handler-atomic-commit.md) (the handler is the
  atomic unit),
  [ADR 0008](../decisions/0008-cross-context-capabilities-local.md) and
  [ADR 0092](../decisions/0092-cross-context-caller-value.md) (the
  cross-context boundary the encapsulation track mirrors).
- **Related tracks:**
  [`agent-capability-encapsulation.md`](agent-capability-encapsulation.md)
  (Settled; an agent method provisions its own capabilities),
  the capability-parameters track ([`retired-tracks.md`](../archive/retired-tracks.md); a commons
  function binds a capability its caller names).
- **Code on `main`:** cited by symbol, never by line, as of `fb3a7e24`. The
  book's reference pages are cited from `site/src/content/docs/reference/`.
- **Evidence base:** agilearn's `api/src` after its handler split carries 13
  `TODO(bynk#5534)` sites. The reference clone available to this draft
  predates that split, so the worked examples (§4) use the same handler
  shapes as they stand in the clone's `service.bynk` and the descriptions in
  #5534. Counts and line totals are #5534's, not re-measured here.

## 1. The theme

### 1.1 The questions

A plain `fn` in a context cannot call an agent. `SignInLink(id).redeem()`
inside a `fn` is `bynk.resolve.unknown_function`; a parameter typed with an
agent's name is `bynk.resolve.unknown_type`; `given SignInLink` is
`bynk.given.unknown_capability`. The same call in a service handler or an
agent handler checks and runs. A handler that does a few agent calls
interleaved with pure and capability work therefore cannot be factored: only
the agent-free slice (about a quarter to a third of a large handler, per
#5534) can move into a `fn`, and the middle stays behind.

This track settles:

1. **Whether and how a `fn` reaches an agent** (§5): a `given` entry, a handle
   passed as a value, or nothing.
2. **What that means for the capability boundary** (§2.3, Q3): does a `fn`
   that calls an agent need the agent's capabilities in its `given`?
3. **Tests, diagnostics, re-entrancy and the generated TypeScript** for the
   chosen spelling (§5.4).

### 1.2 Recommendations in one place

| # | Question | Recommendation |
|---|---|---|
| Q1 | Which option? | **(a)** `given` the agent: `fn f(..) -> Effect[T] given SignInLink`. |
| Q2 | May a handler call such a `fn` without naming the agent? | Yes: a handler (service or agent) already addresses every agent of its context, so ADR 0726 B is waived for agent entries there. |
| Q3 | Does the caller carry the agent's own capabilities? | **No.** None, once encapsulation slice 1 lands; this track is sequenced after it. |
| Q4 | Which agents may a `fn` name? | Agents of its own context only; a consumed context's agents stay unreachable, as in a handler. |
| Q5 | Agent calls in a commons `fn`? | No. A commons has no agents (ADR 0726 A). |
| Q6 | A handle as a value (`Ref[A]`)? | Not in this track. Reserve the spelling. |
| Q7 | `SignedCookie` session calls (#5514)? | Out of scope; this track supplies the mechanism #5514's "name the dependency" branch needs. |
| Q8 | Re-entrancy diagnostics in a `fn` called from an agent? | Same runtime rule as today (ADR 0781 D3); no static check. |

## 2. What is true today

### 2.1 The gap, by symbol

The restriction is a **seam between two name tables**, not a stated rule.

- **Resolver.** `bynk-check/src/resolver.rs` holds `ResolvedCommons.agents`
  (`HashMap<String, Arc<AgentDecl>>`), but the walk that checks a `fn` body
  (`check_body_refs`, through `RefCheckCtx`) reports an unresolved name
  itself. For handler and provider bodies `RefCheckCtx::defer_names` sets
  `unknown_name` and `unknown_function` aside for the checker, because a
  handler reaches namespaces a `fn` does not: agents, actors, consumed
  contexts, and a queue's `Ack`. A `fn` walk has no such deferral, so
  `unknown_function_note` fires first. Its note already says what the
  construction would have been: "`SignInLink(...)` constructs an agent, but no
  agent named `SignInLink` is declared in this unit or one it uses".
- **Checker.** The agent-construction branch in `checker/calls.rs` (the
  `ctx.input.agents.get(&name.name)` arm) records `Callee::AgentInit`, checks
  `bynk.agent.construction_arity` and `bynk.agent.key_mismatch`, and types the
  result `Ty::Named { name: agent, kind: NamedKind::Record }`. A method call on
  that value resolves against the agent's handler set
  (`check_agent_outcome_call` in `checker/call_outcome.rs`). The checker's
  tables hold agents; it is the resolver that never lets a `fn` body through
  to them.
- **A local agent already answers its own call** where the checker, not the
  resolver, settles the name (`shadowed_import_error`). So the data a `fn`
  needs is present on the checker side.

### 2.2 Is it deliberate?

Not as a decision about agents. A search of `design/bynk-design-notes.md`,
`design/bynk-type-system.md` and the ADRs finds no passage that makes agent
calls handler-only. What the documents do say:

- The design notes say a cross-agent call is "made by constructing an agent
  with its key and calling a handler (`Counter(id).bump()`), from a service or
  from another agent", and that `Ref[A]` "was never built". The type-system
  doc repeats "from a service or from another agent". That names two *callers*;
  it does not rule `fn` out.
- The `given` model is deliberate about what a `fn` carries. ADR 0726 A admits
  `given` on context-level free functions only, and C says a function that
  declares `given` gains a hidden `deps` parameter "typed as exactly the
  capabilities it names". An agent was never a capability, so there was nothing
  to name.
- There is one explicit precedent for the same shape.
  `bynk.actor.session_call_in_fn` says `revokeAll` and a sessions actor's
  `expire()` "reach the session agent through a service handler's dependencies,
  which a function does not carry", with a note to call them in the handler and
  pass what the function needs. #5514 records it as a known restriction with
  two ways out: name the dependency in `given`, or infer it. That is this
  track's question for one agent.

So the restriction is an accident of where the agent tables sit, reinforced by
one deliberate sibling diagnostic. It is open to a decision either way.

### 2.3 How it meets the capability-encapsulation track

[`agent-capability-encapsulation.md`](agent-capability-encapsulation.md)
(Draft) fixes the intended rule: an agent method owns and provisions its own
capabilities, and a call across the agent boundary forwards nothing, mirroring
the cross-context boundary (ADR 0008, ADR 0092).

**Source-level, the rule holds for a handler today.** A handler that calls an
agent method declaring `given Clock` needs no `given Clock` itself: the source
checks clean, and the emitter widens the handler's emitted `deps` type with the
callee's capabilities (`effective_given`; the encapsulation track's §2.1), so
`const r = await __makeSignInLink(id).redeem(deps);` type-checks.

That widening is applied to handlers and not to a `given` function, whose
`deps` is typed exactly as the capabilities it names. A `fn` agent call whose
callee needs `Clock` would pass source checks and fail `tsc`, so this track
needs the encapsulation track's S1, which gives a `given` function the same
widening.

Consequences for this track:

- **The correct answer to "does the `fn` need the agent's capabilities in its
  `given`?" is none.** The agent provisions its own. Putting `Clock` in the
  `fn`'s `given` merely because `SignInLink.redeem` uses it would be exactly
  the leak the encapsulation track removes.
- **This track is sequenced after encapsulation slice 1** (the deps split and
  the `given`-function widening there). Until it lands, a `fn` agent call
  would fail `tsc` or must be refused at emit. Slice order in §7 reflects that.
- The `__exec` execution context is the one item the encapsulation track says
  must cross the boundary (gated on `~>`); it already reaches a `fn` through
  ADR 0693's hidden parameter, so a `fn` that calls an agent passes it exactly
  as a handler does.

### 2.4 What a handler does today, for comparison

A handler or an agent handler can write `Org(id).isAdmin(address)` anywhere in
its body. The call is `Effect[T]`, awaited with `<-`. It runs on the target
instance, queued behind that instance's other handlers (ADR 0781). The caller's
own handler is not yet committed; the callee commits independently on return
(ADR 0109). A call that leads back to a running instance faults
`ReentrantAgentCall` on Workers (the chain of instance ids rides an internal
request header added by an instance's own `env` stubs) and `AgentBusy` on the
bundle target. The checker has no cross-agent call graph, so this is a run-time
rule.

## 3. Goals and non-goals

**Goals.** A shared step that calls agents can live in a `fn`. The `fn`'s
signature says it reaches them. No new value kind unless it earns its place.
The agent boundary stays as the encapsulation track defines it.

**Non-goals.**
- Reaching another context's agents (§5.3, Q4).
- Agent calls in a commons or a suite helper (Q5).
- A first-class agent reference stored in state or sent over the wire (Q6).
- Static re-entrancy analysis (Q8). ADR 0781 settled that it is a run-time
  rule; a `fn` neither helps nor hurts that.
- `SignedCookie` session store calls (#5514, Q7).

## 4. The agilearn evidence

The two real shapes below are from the reference clone's `api/src/agilearn/api/
service.bynk` (the file the split has since broken up); the 13 `TODO(bynk#5534)`
comments in `api/src` mark handler middles of exactly this form.

### 4.1 The nine-route manager guard

Nine of the organisation seat routes open with the same guard (the caller's
profile, then `isAdmin`, then the pure `managerCheck`):

```bynk
on GET("/organisations/:org/seats") (org: OrganisationId)
    -> Effect[HttpResult[List[Seat]]]
    by learner: Learner given Clock, Secrets {
  let now <- Clock.now()
  let paidFrom <- paidAccessFrom()
  let profile <- LearnerRecord(learner.identity).profile(now, paidFrom)
  let admin <- match profile {
      None => Effect.pure(false),
      Some(me) => match me.email {
          None => Effect.pure(false),
          Some(address) => Organisation(org).isAdmin(address),
      },
  }
  match managerCheck(profile, admin) {
      NoSession => Unauthorized.withCookie(Learner.expire()),
      NotManager => NotFound,
      IsManager => { ... }
  }
}
```

`managerCheck(profile: Option[Me], admin: Bool) -> ManagerCheck` is pure and
already a `fn`. The four lines before it cannot be, because they call two
agents. A loop variant does `ids.traverse((id) => Organisation(id).isAdmin(address))`.

### 4.2 Sign-in consume

`POST /auth/email/consume` calls `SignInLink(body.link).redeem()` (an agent
with `key id: LinkId`, a `Cache[String, PendingLink] @ttl(15.minutes)` store
and `on call redeem() -> Effect[Option[PendingLink]] given Clock`), then
`LearnerDirectory(link.email).resolve()`, `LearnerRecord(found).signIn(..)`,
`LearnerDirectory(..).release(found)` and two id traversals, interleaved with
`Crypto`, `Clock`, `Secrets` and a rate limit. Nothing in it is
agent-free in the middle, so the handler is 100+ lines that cannot be split.

## 5. The options

Each option is shown on the manager guard, then judged on the five questions
the brief sets (§5.4 collects the answers in one table).

### 5.1 Option (a): `given` an agent

```bynk
fn managerGuard(identity: LearnerId, org: OrganisationId)
    -> Effect[ManagerCheck] given Clock, LearnerRecord, Organisation {
  let now <- Clock.now()
  let paidFrom <- paidAccessFrom()
  let profile <- LearnerRecord(identity).profile(now, paidFrom)
  let admin <- match profile { ... Organisation(org).isAdmin(address) ... }
  Effect.pure(managerCheck(profile, admin))
}

on GET("/organisations/:org/seats") (org: OrganisationId)
    -> Effect[HttpResult[List[Seat]]] by learner: Learner given Clock, Secrets {
  match <- managerGuard(learner.identity, org) {
    NoSession => ..., NotManager => NotFound, IsManager => { ... }
  }
}
```

Rules:

- `given A` where `A` is an agent of the context is legal on a context-level
  `fn` (ADR 0726 A), and a body may then write `A(key).handler(..)` exactly as a
  handler does.
- A `fn` that calls `A(..)` without `given A` is a new
  `bynk.given.missing_for_agent_call`, with the machine-applicable fix that adds
  it. `given A` unused is the existing `bynk.given.unused_capability`.
- ADR 0726 B (the caller's `given` includes the callee's) holds for a `fn`
  calling a `fn`. For a **handler**, agent entries are waived, since a handler
  addresses every agent of its context anyway (Q2). `Clock` in the example is
  a capability and follows B as today.
- `given A` does not bring in `A`'s own capabilities (Q3). The guard's `given
  Clock` is there because the guard itself calls `Clock.now()`.

**Test contexts.** A `case` calls the `fn` with the harness's `deps` (ADR 0726,
*Tests*). Agent calls inside it go through the same registry the test runtime
already intercepts, so `stub Agent.handler(..)` (`stubAgents`, #4215: an agent
stub is "not a `deps` entry") applies unchanged, and the real agent, with its
store, runs when it is not stubbed. A test needs no new way to pass a fake.

**Unreachable.** The caller is a handler or a `fn`. A handler reaches the agent
whatever its `given`. A `fn` caller without `given A` gets
`bynk.given.missing_for_agent_call: this function calls agent `A` and does not
declare it`, with the fix. A `fn` in a context that does not declare `A` still
gets `bynk.resolve.unknown_function`, now with the note extended to say a `fn`
may name an agent after `given`.

**Re-entrancy and transaction boundary.** Identical to a cross-agent call in a
handler (§2.4): the `fn` is not a boundary. It runs inside whichever handler
called it, so the handler's state is committed once at its end, the callee
commits on return, and a call that returns to a running instance faults
`ReentrantAgentCall` (D3) provided the `fn` reaches the agent through the
*calling instance's own* `env`; §5.5 treats that as a slice 0 emit requirement.

**Generated TypeScript.** The `fn` takes ADR 0726's hidden `deps` trailing
parameter, now typed to include whatever the agent factories need (the Durable
Object namespace binding on Workers). An agent entry is not a `bynk.*`
capability; the shape is a field of the deps record, so callers add it as they
add `Clock`. `__makeA(key)` is then called with the namespace from that field.
The callee's own capabilities are not forwarded (Q3, after encapsulation).

**Actors, `by`, `SignedCookie`.** Unchanged. `by` is a service-boundary item
(taxonomy in the encapsulation track); a `fn` still has no `who`, so the guard
takes `learner.identity` as a parameter. Rule H (`by` on an agent `on call`
handler refused) is untouched. This option gives #5514 its mechanism (§8).

**Why it fits.** `given` already means "this `fn` reaches something outside
itself, and its signature says so", and it is transitive without a graph walk.
Agents are the only context-level thing a `fn` cannot reach.

### 5.2 Option (b): an agent handle as a value

```bynk
fn managerGuard(me: LearnerRecord, org: Organisation, now: Instant, ...)
    -> Effect[ManagerCheck] { ... me.profile(now, paidFrom) ... org.isAdmin(a) ... }

on GET(...) ... {
  match <- managerGuard(LearnerRecord(learner.identity), Organisation(org), ...) { ... }
}
```

This is what `fn progressOf(r: LearnerRecord)` in #5534 asks for. The pieces
are mostly there: `Agent(key)` already has a type (`Ty::Named`, record kind),
and the checker types method calls on it. What is missing is the resolver
letting an agent name stand as a type in a signature and the emitter treating
the value as a proxy to pass.

- **Test contexts.** A test builds `Basket(key)` and passes it; the same
  `stubAgents` interception covers it. A hand-written fake is not possible
  (an agent is not an interface); a `stub` is the fake.
- **Unreachable.** The caller cannot construct the agent: `bynk.agent.*` as in
  a handler. Nothing new at the `fn`.
- **Re-entrancy.** The proxy built in a handler is built on that handler's
  `env`, so the chain header survives. A handle that outlived its handler would
  not. That is why it must never be stored or returned (below).
- **TypeScript.** No `deps` change; the proxy is an argument.
- **Cost.** It adds a value kind. The handle needs rules: not storable in a
  `store` or a `Cell`, not an `on call` parameter or result, not in an event,
  not a wire type, not captured by a closure that outlives the handler
  (`~>` and `detach` would carry it past the commit). Those are new
  diagnostics and a new "unserialisable" class. It also invites passing an
  `Organisation` where the `fn` really needs "the org with this id", and moves
  the key construction to every call site.
- **Actors / `by`.** None, but `Learner.expire()`-style session handles would
  need the same rules as an agent value.

### 5.3 Option (c): keep agent calls handler-only and document the pattern

Handlers do the agent calls and pass results into pure `fn`s, as
`managerCheck` already does. Document it in the guide.

- It is the current behaviour, so every question above answers "no change".
- It does not remove #5534: the guard is nine copies of four agent-touching
  lines, and 34 handlers stay above 40 lines. Only the agent-free quarter to
  third moves, as the issue measured.
- A variant that already works: fold the guard into an agent handler
  (`Organisation(org).isManager(identity)`). It pays for it in ways a `fn` would not: the call
  queues behind the instance's other handlers, a manager check that reaches
  `LearnerRecord` from `Organisation` is a cross-agent call that can be a cycle
  (ADR 0781), and it puts request-shaped logic in a data agent.

### 5.4 Side by side

| | (a) `given A` | (b) handle value | (c) handler-only |
|---|---|---|---|
| Removes #5534's duplication | Yes | Yes | No |
| New surface | one `given` entry kind | agent name as type, value rules | none |
| Signature says it reaches an agent | Yes | Yes (the type) | n/a |
| Test fake | `stub Agent.m(..)`, unchanged | same | same |
| Caller cannot reach agent | `missing_for_agent_call` + fix | n/a (caller built it) | n/a |
| Re-entrancy | as a handler call; needs own-`env` factory | as a handler call; handle must not escape | as today |
| Transaction boundary | the calling handler's | the calling handler's | as today |
| TypeScript | `deps` gains agent entries | proxy argument | none |
| Depends on encapsulation slice 1 | Yes | Yes | No |
| Loop / traverse inside a `fn` | natural (`ids.traverse(...)`) | works, if the handle is built in the lambda | n/a |
| #5514 | supplies the mechanism | does not | none |

### 5.5 An option beyond the three: (d) inferred dependencies

Infer that a `fn` which calls an agent needs deps, and have every caller pass
them on (#5514's second branch). Not recommended: ADR 0726 chose the visible
`given` precisely so the capability set shows in every signature on a path, and
inference would hide the first agent call behind an unrelated edit.

**Recommendation: (a).** It reuses the `given` machinery, keeps the
capability set visible, needs no new value kind or escape rules, and is the
mechanism #5514 asks for.

#### 5.5.1 The emit requirement under (a)

The factory, `__makeSignInLink(key, env?)`, takes the Durable Object namespace
as an optional argument and reads it from `env`. The build probed here was the
default target, where the call site passed no `env`. On Workers, the call must
use **the calling instance's own `env`**, so the chain header of ADR 0781 D3
sees the call. A `fn` has no `this`, so slice 1 must thread that env (or the
chain) through the hidden `deps`. If it does not, a cycle through a `fn` is
caught by the 30-second wait as `AgentBusy` rather than `ReentrantAgentCall`.
The probe covered the bundle path only; the Workers path is to be checked in
slice 0, not assumed.

## 6. The 1.0 position

The change is additive (a `fn` that compiled keeps compiling) and experimental
until the app has used it. It does not touch the compiler's wire formats or the
agent state shape. It reads the encapsulation track's `given`-function widening, so
it must not ship before that.

## 7. Slices

All built in #5698, except S6's last part, which belongs to the app.

| # | Slice | Depends on |
|---|---|---|
| S0 | ADRs (below), and a Workers-target probe of the factory's `env` | rulings |
| S1 | Resolver: let a context `fn` body reach the checker's agent tables when `given A` names the agent; `given A` accepted for an agent of the context | S0, encapsulation slice 1 |
| S2 | Checker: `bynk.given.missing_for_agent_call` with fix; waive B for agent entries in handlers (Q2); refuse commons and suite helpers (Q5) | S1 |
| S3 | Emit: agent entries in the `fn` deps record, calling instance's `env` threaded for the chain (§5.5.1); no capability forwarding | S1, encapsulation slice 1 |
| S4 | Tests: `case` calling such a `fn`, `stub Agent.m` observed, `ReentrantAgentCall` through a `fn` on Workers | S3 |
| S5 | Tooling: hover, signature help and completion show the agent entry; the formatter and tree-sitter need nothing | S2 |
| S6 | Docs and agilearn: the guide section; retire the 13 `TODO(bynk#5534)` sites | S4 |

**ADRs to land up front.** (1) *A context `fn` may declare `given A` for an agent
of its context*, extending ADR 0726 A and B (the inclusion rule and the waiver
for handlers). (2) *An agent call in a `fn` forwards no capabilities and no
caller `deps`*, which is the encapsulation track's rule restated for this
caller; if that track's ADR has landed, this is a one-line amendment.

## 8. Risks

- **Sequencing.** A `fn` agent call before encapsulation slice 1 is a `tsc`
  failure. S1 and S3 are gated on it.
- **Chain loss.** A `fn` that builds its factory without the calling
  instance's `env` loses the `ReentrantAgentCall` chain (§5.5.1).
- **Hidden fan-out.** A `fn` that calls several agents makes a handler's
  cost opaque at the call site. `given` in the signature is the mitigation.
- **Transaction expectations.** A reader may expect the `fn` to be atomic. It
  is not: it is part of the calling handler, and each agent commits on its own
  return. The guide says so.
- **#5514.** The session store is compiler-generated and not nameable, so the
  `given` form does not directly solve it. This track supplies the
  "name the dependency" half; naming that agent is a separate ruling.

## 9. Decisions: the questions and their recommendations

**Q1. Which option?** *(Ruled: accepted as recommended.)* (a), `given` an agent. Reasons in §5.5.

**Q2. Does a handler calling such a `fn` need the agent in its `given`?** *(Ruled: accepted as recommended.)* No.
A handler already addresses every agent of its context, and requiring it would
add noise with no safety benefit. The waiver is for agent entries only;
capabilities follow ADR 0726 B.

**Q3. Does the `fn` carry the agent's capabilities?** *(Ruled: accepted as recommended.)* No. The agent provisions
its own, per the encapsulation track. If the maintainer prefers to ship before
that track, the alternative is to refuse a `fn` call to an agent method that
declares `given` at all, until the split lands. Recommended: sequence after.

**Q4. Whose agents?** *(Ruled: accepted as recommended.)* The `fn`'s own context's. A consumed context's agents
are not addressable from a handler either, so there is nothing to extend.

**Q5. Commons and suite helpers?** *(Ruled: accepted as recommended.)* Refused, as ADR 0726 A refuses `given`
there. A commons is shared by contexts that may declare different agents.

**Q6. Should this track add `Ref[A]` or an agent-typed parameter?** *(Ruled: accepted as recommended.)* No. It
costs the escape rules of §5.2 and #5534's own cases are served by (a). The
spelling `Ref[A]` stays reserved, and an agent name stays unusable as a
parameter type, with the diagnostic's note pointing at `given`.

**Q7. Should #5514 be folded in?** *(Ruled: accepted as recommended.)* No. It is a different name (the session
store) and a different decision (whether it is nameable). Record that (a) is
the mechanism its first branch needs.

**Q8. Re-entrancy in a `fn`?** *(Ruled: accepted as recommended.)* Keep ADR 0781's run-time rule and add no static
check. A `fn` adds no new edge the checker could see that a handler's own
call does not.

## 10. Docs delta

- The Book's guide on sharing steps between handlers, and a "Calling an agent
  from a function" section, once S6 is built; both say "experimental" once.
- The reference page for `given` and the diagnostics index, for
  `bynk.given.missing_for_agent_call` and the extended `unknown_function` note.
- `design/bynk-design-notes.md` and `design/bynk-type-system.md`: the existing
  statements ("from a service or from another agent") gain "or from a `fn`
  that declares it".

## 11. Findings (probes)

All against a scratch context declaring `agent SignInLink { key id: LinkId, ... on call redeem() -> Effect[..] given Clock }`:

- `fn` body `SignInLink(id).redeem()`: `bynk.resolve.unknown_function`.
- `fn takes(a: SignInLink)`: `bynk.resolve.unknown_type`.
- `given SignInLink`: `bynk.given.unknown_capability` and an
  `unused_capability` warning.
- The same call in a service handler checks clean, with no `given Clock` on the
  handler, and `bynk build` emits `await __makeSignInLink(id).redeem(deps)`
  against `redeem(deps: { Clock: bynk.Clock })`: the forwarding §2.3 describes.
