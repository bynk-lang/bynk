---
level: minor
changelog: An event is no longer sent to a subscriber whose pattern or `via schema` guard excludes it, because the publishing Worker evaluates the guard before it sends. The subscriber's own guard stays, and `bynk deploy --context` warns when a subscriber's guard differs from the one its publishers were built with
probes: ts_writes
raises: ts_writes — the routing table's per-route guard is JSON the emitter writes as text, like the table itself (#3898)
---

## ADR: events-are-filtered-at-the-publisher
title: A publisher evaluates each subscriber's guard before it sends
summary: The routing table carries each subscriber's pattern and schema range, so an excluded subscriber's queue gets no message; the handler guard stays, and the plan warns when a `--context` deploy leaves a publisher on a stale guard

**Context.** Slice 4 sent every event to every subscriber's queue and let the subscriber's guard discard it, so an excluded subscriber still cost a queue operation, an invocation and an idempotency claim per event (D6 of the track).

**Decision.** (A) The guard as data. The subscriber's shape, captured at its check time, now carries its pattern (`Int`, `String` and `Bool` literals, and variant tags) and its `via schema` version or range. The compose plan hands it to each subscription, and the publisher's producer binding carries it as JSON, which becomes a `guard` on that subscriber's route in the routing table: `{"when":[[field, "int"|"str"|"bool"|"tag", value], …], "schema":[lo, hi]}`, each part present only when the subscription has it (a subscription that filters nothing has none; `via schema(_)` filters nothing). (B) Where it is evaluated. `routesOf`, which every send and the outbox read, drops a route whose guard rejects the event, so a send, a retry and an outbox row all see the same routes and an excluded subscriber has no row to deliver. A field test compares the payload's field (`tag` compares the field's variant tag) and the version test is inclusive with an open end, as the handler's own. (C) The handler guard stays. It is the check a message gets that did not come through a publisher's filter, and it keeps `unit` and `system` cases that drive a subscriber directly refusing as they did. (D) Staleness. The table is fixed at the publisher's build, so a subscriber deployed alone with a wider pattern is under-served until its publishers are deployed again. A push records the guard each publisher carries per subscriber queue in the ledger (`event_routes`, additive); a `--context` deploy compares it with the guard the source now compiles to and prints a warning naming each publisher to deploy again. It is a warning, not a refusal, because a narrower guard only over-delivers, which the handler discards, and the old behaviour is the fallback. A publisher with no record (pushed before this release) is not named.

**Consequences.** Where a subscriber's pattern excludes most events, the queue, invocation and claim costs fall with it. A routing table now depends on the subscribers' guards, so a guard change shows in the publisher's `wrangler.toml` and a publisher is rebuilt for it.
