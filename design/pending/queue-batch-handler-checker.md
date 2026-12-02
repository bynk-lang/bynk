---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: Design only, `on batch` is not available yet (a valid handler is `bynk.queue.batch_unavailable` until code generation lands): the checker refuses `on batch` on event subscribers and other protocols, a second consumer of a queue, a `by` sum and a `Handle` that escapes its batch, with explanations
---
