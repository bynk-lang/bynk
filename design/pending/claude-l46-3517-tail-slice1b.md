---
level: patch
changelog: Tail Workers (#3517) slice 1b, behind `bynk.tail`: a `from tail` service now emits the Worker `tail` export, decoding the platform's trace items leniently into `TraceEvent` and running `on trace` under `ctx.waitUntil`, and a case at the unit, integration or system tier drives it with `svc.trace(events)` (the system tier through the real `tail()` entry)
probes: emit_diagnostics, diagnostic_coverage, explained_codes, ast_importers
---

## ADR: tail-slice1b-emit
title: Tail Workers slice 1b: the `tail` export, lenient decode and tests at every tier
summary: Records how the Worker `tail` export decodes and runs a `from tail` handler, why `TraceEvent.sample()` is not added, how the unit, integration and system tiers drive it (the system tier fails a case on a handler fault the entry logs), and what is left to slice 1c

- **Provenance:** Slice 1, PR B of #3517 (lane L46), on top of the language surface of slice 1a.
- **The export** is `tail(events, env, ctx)`, a short call into the runtime's `handleTail` (`runtime/src/tail.ts`, as `email()` is into `handleEmail`). The handler runs under `ctx.waitUntil`, so a slow consumer does not delay the delivery; with no `ctx` it is awaited. A fault in the handler is logged by its error type only, never thrown: a trace item can carry user data, so no part of one is logged.
- **Lenient decode:** an unknown `outcome` reads `OutcomeUnknown`; a null `scriptName` or `eventTimestamp` reads `None`; an item that is not a `fetch` event has `request` and `status` of `None`; `scriptVersion` (an object with an `id`, or a bare string) reads `version`; a log's message array is joined and capped at 4096 characters; an unknown log level reads `LevelOther`. A garbage item decodes to an `OutcomeUnknown` event and never throws.
- **Keying:** the handler is keyed `queue_<service>_0` on the compose surface, as a queue consumer's is, so the export, the unit tier and the compose wrapper share one name.
- **Unit tier:** a case addresses the handler with `svc.trace(events)`, which passes the list straight to the handler in process. There is no `TraceEvent.sample()`: every field but `outcome` has a default, so `TraceEvent { outcome: OutcomeOk }` is the sample, and a second constructor would be a second way to write the same value.
- **System tier:** a case's `TraceEvent`s become platform-shaped items (`__bynkTailItem`) handed to the Worker's real `tail()` entry, so the lenient decode runs; a `from tail` service counts as a serialisation edge for `as system`. The integration tier reaches the handler in process, as the unit tier does. `TraceLog.at` and `TraceException.at` default to `None`, like `TraceEvent`'s optional fields.
- **Faults at the system tier:** the entry never throws, so the system driver reads back the fault it logs (`tail: handler faulted (…)`) and fails the case, instead of passing over a handler that does not run.
- **Docs:** the user-facing page, `svc.trace` and the wiring are in slice 1c's `reference/tail-workers`.
- **Not in this slice:** the workerd conformance fixture (slice 1c). A system case will not assert an `OutcomeException` for a handler throw: that reading is production-only (a local run reports `ok`).
