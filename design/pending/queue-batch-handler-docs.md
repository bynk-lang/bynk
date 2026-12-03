---
level: patch
changelog: The queue batch handler is documented end to end. The queue reference gains a "Batch handler" section (the list, `Queued`, `BatchResult` and its acknowledge-all default, `Handle` and its limits, the fault rule, the refusals) and the batch route of the generated entry; the queue guide gains "Process a batch"; the testing reference describes `q.batch` and its `system` double; the `bynk.cloudflare` reference lists `Queued`, `Handle`, `BatchResult` and `BatchOutcome`; the spec's static-semantics and emission chapters carry the handler and its entry; and a `from Events` subscriber is documented as having no batch form
---
