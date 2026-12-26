---
level: minor
surface: tooling
probes: emit_diagnostics
changelog: A package that needs an experimental feature gives one error for each feature, at its entry in your own `bynk.toml`, where it gave one for each use in the package's source. `bynk add` and `bynk publish` name the experimental features a package lists (#5632)
---

## ADR: package-gates-are-reported-at-the-projects-entry
title: A dependency's experimental features are reported at the project's own entry
summary: One error per package and gate on the `[dependencies]` entry; `bynk add` and `bynk publish` name what a package lists

**Context.** Only the project being built opts in to an experimental feature, for its dependencies
too, because its owner is the one an upgrade can break. The error did not say so: it was raised once
for each use, inside the package's source, and named "`bynk.toml`" without saying whose (#5632,
slice S4 of the feature gates track).

**Decision.**

- **One error for each package and gate**, at the project's `[dependencies]` entry that brings the
  package in, with the route when that is another package. It keeps the code
  `bynk.stability.experimental`: the fault and the remedy are the same.
- **Three of the package's uses are shown**, then a count. They are in source the reader can't edit.
- **`bynk add` names the gates the package's manifest lists** that the project does not allow. It
  can't say which will be needed, because nothing uses the package yet. It never edits `[unstable]`.
- **`bynk publish` names them to the author and refuses nothing.** Starting to need a gate is a
  breaking change of the package, and the guide says so. Checking it would be the first
  compatibility rule `bynk publish` applies, and would suggest that the others are checked.

**Consequences.** The errors are folded when a round's diagnostics are collected, so the build and
the editor share the code. An error can now have a position in `bynk.toml`: it carries that file's
text, since the manifest is no project source. The manifest's other errors have no position yet.
What is refused does not change.
