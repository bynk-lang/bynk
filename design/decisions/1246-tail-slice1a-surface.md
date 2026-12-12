# 1246 — Tail Workers slice 1a: the `from tail` surface and the `TraceEvent` types

- **Status:** Accepted (v0.934.2)

- **Provenance:** Slice 1, PR A of #3517 (lane L46). Language surface only: no emit, no manifest wiring.
- **Types live in `bynk.cloudflare`,** beside `InboundEmail`, not in `bynk`: they describe a Cloudflare platform payload. All are experimental behind `bynk.tail`, as is the service itself.
- **Enum variants are prefixed** (`TraceOutcome`: `OutcomeOk`, `OutcomeException`, `OutcomeExceededCpu`, `OutcomeExceededMemory`, `OutcomeCanceled`, `OutcomeStreamDisconnected`, `OutcomeScriptNotFound`, `OutcomeUnknown`; `TraceLevel`: `LevelLog` … `LevelOther`), because a bare `Ok`, `Warn` or `Error` collides with `Result` and `LogLevel`. Unknown platform outcomes decode to `OutcomeUnknown`.
- **`TraceEvent.version: Option[String]`** carries the platform's `scriptVersion`, `None` where the platform omits it (locally).
- **`scriptName`, `at` and `status` are `Option`s** because local `wrangler dev` reports `scriptName` null and a non-fetch event has no request.
- **`status` stays beside `outcome`:** on Workers a returned 500 is outcome `ok` with status 500, while a thrown handler is outcome `exception` in production (local runs report `ok` for a throw; that finding is local-only).
- **Deferred:** streaming Tail consumers (the Q12 manifest key `streaming_tail_consumers = [{ service = "…" }]`), declarative filters, preview consumers, stack mapping and diagnostics-channel events. `bynk.tail.handler_called` is not implemented because no call path reaches a `from tail` handler.
