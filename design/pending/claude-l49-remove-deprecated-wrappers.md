---
level: minor
probes: diagnostic_coverage, emit_diagnostics, explained_codes
changelog: The deprecated `bynk.list`, `bynk.map`, `bynk.set` and `bynk.string` commons are removed; their functions are the `List`, `Map`, `Set` and `List[String]` methods
breaking: The deprecated `bynk.list`, `bynk.map`, `bynk.set` and `bynk.string` commons are removed, so `uses` of any of them is now `bynk.uses.unknown_commons`, with a note naming the replacement (the `List`, `Map`, `Set` and `List[String]` methods, such as `xs.map(f)` for `map(xs, f)`). Before upgrading, run `bynk check --fix=bynk.list.deprecated_function` on your current release, and likewise `bynk.map.deprecated_function`, `bynk.set.deprecated_function` and `bynk.string.deprecated_function`: each rewrites every call to the method form, and it can no longer be run on this release. Then delete the `uses bynk.list` lines (and the others) that remain.
---
