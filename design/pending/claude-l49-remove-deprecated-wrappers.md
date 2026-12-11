---
level: minor
probes: diagnostic_coverage, emit_diagnostics, explained_codes
changelog: The deprecated `bynk.list`, `bynk.map`, `bynk.set` and `bynk.string` commons are removed; their functions are the `List`, `Map`, `Set` and `List[String]` methods
breaking: The deprecated `bynk.list`, `bynk.map`, `bynk.set` and `bynk.string` commons are removed, so `uses` of any of them is now `bynk.uses.unknown_commons`, with a note naming the replacement. `bynk.list` is the `List` methods (`map(xs, f)` is `xs.map(f)`, `reverse(xs)` is `xs.reverse()`), `bynk.map` is the `Map` methods (`getOr(m, k, d)` is `m.getOrElse(k, d)`), `bynk.set` is the `Set` methods (`union(a, b)` is `a.union(b)`), and `bynk.string` is `List[String]`'s `parts.join(sep)`. Before upgrading past this release, run `bynk check --fix=bynk.list.deprecated_function` on your current release, and likewise `bynk.map.deprecated_function`, `bynk.set.deprecated_function` and `bynk.string.deprecated_function`: each rewrites every call to the method form, and cannot be run on this release. Then delete the `uses` lines that remain.
---

## ADR: remove-deprecated-wrapper-commons
title: The deprecated bynk.list, bynk.map, bynk.set and bynk.string commons are removed after the two-release window
summary: Why the wrappers go now, the rule that says their window has run, and what an upgrader sees

**Context.** ADR 0116 D6 deprecated the `bynk.list` free functions, and ADR 0934 and the `Map` and `Set` increments did the same for `bynk.string`, `bynk.map` and `bynk.set`, each with a non-failing warning (ADR 0117) and a machine-applicable fix. ADR 0117 defines the warning channel but not how long a deprecation lasts. The one recorded rule is decision 3 of the envelope-refinement track: two releases, the warning with its fix and then the removal. The standard-library track (#5340, Q6) removes them before 1.0, because after 1.0 a stable item is removed only in a major release.

**Decision.** The four commons are removed, with their sources, their goldens and the two deprecation lints. By decision 3 the window has run for all four. `bynk.list`, `bynk.map` and `bynk.set` first shipped deprecated in v0.655.0 (24 November 2026) and seven releases have been published since. `bynk.string` first shipped deprecated in v0.884.8 (2 December 2026), because v0.884.5 was cut but never published, and five releases have been published since. A `uses` of a removed commons is `bynk.uses.unknown_commons`, whose note names the replacement and the fix to run on the last release that still had it. The four `*.deprecated_function` codes are retired with tombstones. The data for the note lives in `bynk-std` (`REMOVED_UNITS`), so the compiler names no removed unit, and the units' `id_block`s are recorded as never to be reused.

**Consequences.** A program that still `uses` any of them stops building, and the upgrading note says to run the existing fixes on the current release first, because they no longer exist on this one. The core-only ratchet loses its retired tier. Nothing in the first-party library is deprecated now, so the wasm reference carries no deprecation notes.
