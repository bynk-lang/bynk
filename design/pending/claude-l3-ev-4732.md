---
level: patch
changelog: A `from websocket` handler's direct `Events.emit` on Workers no longer emits TypeScript that fails to compile, and its emissions are at least once through the agent's outbox, like every other agent handler's
---

## ADR: a-websocket-handlers-emissions-go-through-the-agent-outbox
title: A hosted websocket handler's direct emissions use the agent's outbox
summary: The `on message` and `on close` bodies that emit declare an events buffer and end with the emit-only outbox commit and the after-reply flush; the hosting agent gets the alarm for them

**Context.** #4732 recorded that an agent's `from websocket` handlers emit at most once, through `deps.__eventsDispatch`. A probe showed the situation was different: a websocket handler that calls an agent handler which emits was already at least once (that handler commits and flushes through the outbox, ignoring the callback), and a handler that emits directly (`on message` or `on close`; `on open` cannot declare `given`) emitted `__events.push(…)` with no `__events` in scope, so the Worker did not typecheck.

**Decision.** (A) A hosted lifecycle body that emits directly is emitted as the emit-only case of the agent outbox (5b's case D): `const __events = []` at the top, the body in a closure, then, when anything was emitted, `__bynkCommitOutbox(this.state.storage, this.__env, __events)` (the rows and the alarm in a transaction of their own) and `__bynkFlushAfterReply(...)`. It has no state of its own to commit (it reaches state only through agent handlers, each of which commits itself), so it needs no `commitState` stage. The three entry points (`fetch`'s open branch, `webSocketMessage`, `webSocketClose`, including the credential-expiry close) all run through these methods, so one wrapper covers them. (B) An agent whose websocket bodies emit counts as having an outbox (`agent_has_outbox`), so it gets the `alarm()` that flushes the rows and the wake flush. (C) A body that emits directly no longer carries `__eventsDispatch` in its deps; one that calls an agent handler needing the callback still does. The callback stays in agent handlers' deps types for now: it is unused by outbox agents, and removing it is a change across every handler's signature, left for a later cleanup. (D) A body that faults after emitting commits nothing, as for every other handler.

**Consequences.** Delivery for every agent emission on Workers is at least once from its commit. `on open` still cannot emit directly, by the checker's rule.
