---
level: patch
probes: ts_writes
changelog: An agent handler's deps type on Workers no longer carries `__eventsDispatch`, which nothing read once the agent outbox took over its emissions; the emitted code is smaller and behaves the same
---

## ADR: outbox-agents-take-no-events-callback-on-workers
title: An agent handler on Workers takes no `__eventsDispatch`
summary: Since the outbox, an agent's emissions are written and flushed by the handler itself, so the compose-supplied callback and its rebuild in the Durable Object are removed on Workers

**Context.** #4799, found while building #4788. Since slice 5 of #3898 an agent handler on Workers commits its emissions to its outbox and flushes them with `__bynkFlushAfterReply`; nothing reads `deps.__eventsDispatch`. It was still declared in every emitting agent handler's deps type, rebuilt from the Durable Object's `env` in the `/_bynk/agent/` branch and in each websocket entry point, and required of every caller that handed its deps on.

**Decision.** On Workers an agent handler's deps type has no `__eventsDispatch`; the RPC branch and the three websocket entry points no longer rebuild `__eventsDeps` (`events_deps_const_stmt` and `WsDepsRebuild::uses_emit` are gone); a websocket body and a service handler that only hand their deps to an agent handler no longer declare the field to forward it. Everything that still reads the callback keeps it: a service handler that emits directly, the context deps interface and compose root that supply it to such handlers, and the `bundle` and other in-process targets, where agents still dispatch through it. The agent's constructor still stores `env` (the outbox reads `this.__env`), so that decision is unchanged.

**Consequences.** No behaviour change: four golden handlers shrink (the deps type, the `__eventsDeps` rebuild, one unused import) and nothing else moves. A later change that gives agents a use for the callback on Workers would have to reintroduce it.
