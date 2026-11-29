---
level: patch
changelog: An event delivery's `EventDelivery` log lines (`faulted`, `dead-lettered`, `undecodable`, `mismatched`, `replayed`, `deferred` and a `refused` as `stale`, which is refused only after its signature held) now carry the emission's trace id as `trace`, on every attempt and on a redrive; a new guide covers redriving a dead-lettered event
---

## ADR: event-delivery-lines-carry-the-emissions-trace
title: A verified event delivery's log lines carry the emission's trace id
summary: The subscriber's EventDelivery lines name the trace the signed envelope carries, so a delivery is followed back to the request that emitted it

**Context.** #4714, found by the #4710 live check. The handler of an event already runs in the emission's trace (`envelope.trace`, #3895), but the runtime's own `EventDelivery …` lines named no trace, so a retry, a dead-letter or a redrive could not be followed back to the emitting request from the logs.

**Decision.** Once a message's signature has held, every `EventDelivery` line of that delivery (including `replayed`, `deferred` and a `stale` refusal, which is made only after the signature held) carries the envelope's trace id as `trace`, read from the signed body and only when it is a 32-hex trace id. A message that failed verification is not trusted, so its lines carry none, and an event emitted outside a trace adds no field. A handler's structured `Logger.log` already carries it. `Logger.info`, `warn`, `error` and `debug` write their message as it is and stay unchanged. The guides say where to look, and a new guide covers redriving a dead-lettered event (the pulled body is a JSON string; the source queue is the message's `CF-sourceQueueName`, absent on a message the subscriber dead-lettered itself).

**Consequences.** Log lines of an event delivery gain a field; nothing else changes.
