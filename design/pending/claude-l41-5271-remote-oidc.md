---
level: minor
changelog: A case that drives a route an `Oidc` actor guards is now refused before a `bynk test --against` run (`bynk.test.remote_unsupported_oidc`, naming the target) and skipped under `--skip-unsupported`, instead of running and failing with a runtime error about an in-process Worker
probes: diagnostic_coverage, emit_diagnostics, explained_codes
---
