---
level: patch
surface: tooling
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: An adapter binding that imports a file beside it by a relative path is now refused as `bynk.adapter.binding_import_unresolved`, naming the import, instead of failing `tsc` with a module that is not found
---
