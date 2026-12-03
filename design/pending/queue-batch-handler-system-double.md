---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: A `system` case addresses an `on batch` consumer with `svc.batch(messages)` and reads a `BatchOutcome` from the Worker's real `queue` entry, driven through a batch double that records each message's `ack()`/`retry()` and the batch's `ackAll()`/`retryAll()` under Cloudflare's precedence; a body that does not decode, or a message a signed consumer refuses, is `skipped`, a signed consumer takes `by`, and a duplicate inside one batch is deferred. A unit that declares its own `BatchOutcome`, or its own `QueueDelivery` for the two-argument form, is `bynk.test.queue_type_shadowed`
---
