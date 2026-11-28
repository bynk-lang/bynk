---
level: minor
probes: ast_importers, diagnostic_coverage, emit_diagnostics, explained_codes, ts_writes
raises: ts_writes — the event-queue entry passes two string values the runtime compares, not TypeScript text: a subscriber's qualified name (`<context>.<service>`, the D11 claim's consumer) and its queue's environment-qualified prefix (`<queue>-`); and the event driver's name `__sysdrive_event_<svc>` has one home in `harness_names`, as its siblings do; identifiers and string literals are strings in `bynk-ts`, so there is no typed node to build them from (#3898)
changelog: Ahead of durable event delivery, each `from Events` service's Worker consumes its compiler-owned event queue (a `[[queues.consumers]]` with a dead-letter queue, `D1_IDEMPOTENCY` for its `eventId` claims), verifying each message as signed by the event's owner before decoding it, and a `system` case's `svc.event(e)` now delivers through that queue instead of being refused (`bynk.test.event_needs_in_process` is retired); nothing sends to the queues yet (durable event delivery track, slice 3b)
---
