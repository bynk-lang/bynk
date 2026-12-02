---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: A `from queue` consumer can take its whole batch with `on batch`: the generated Worker decodes each message, calls the handler once over the list of `Queued[T]` and settles each message from the `BatchResult { retry }` it returns (a fault retries the batch); the test address `q.batch` is still to come
---
