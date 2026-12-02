---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: A test addresses an `on batch` consumer with `svc.batch(messages)`, or `svc.batch(messages, deliveries)` to give each message its `QueueDelivery`, and reads back a `BatchOutcome` (`acked`, `retried` and `skipped`, the positions of the messages settled each way); a handler that faults retries every message, as the Worker does. Addressing a consumer with the other form is `bynk.test.queue_address_mismatch`. The `system` tier's batch double is still to come
---
