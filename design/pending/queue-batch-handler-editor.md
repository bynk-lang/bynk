---
level: minor
changelog: The editor knows `on batch`. Hover covers the `batch` handler form, `Queued`, `Handle`, `BatchResult` and their fields, a test's `svc.batch` and the `acked`, `retried` and `skipped` of its outcome. Completion offers `batch` after `on` in a queue service that has no `on message`, `batch` or `message` after a queue service's name in a case by its handler kind, the `BatchOutcome` fields after `r.`, and the types a `consumes` list can name. `batch` is a `keyword` semantic token and signature help shows `svc.batch(messages, deliveries?)`
---
