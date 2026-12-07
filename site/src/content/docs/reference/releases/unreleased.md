---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v0.909.1**, the latest release. They ship in
the next one. Each increment's row is added here when it merges.

| Version | Highlights |
|---|---|
| **v0.909.12** | A context's own type named like a `bynk` export (such as `Refusal`) no longer clashes with it in the generated test suite (TS2451) |
| **v0.909.11** | A `migrate from` step can repair a narrowed refinement in place, because only the step's output is validated on load; carried fields the step does not assign are still validated before it runs |
| **v0.909.10** | A `traverse` nested in a lambda is treated as effectful, and a cross-context service call makes a lambda effectful as a capability call does, instead of either being refused as a pure-context call |
| **v0.909.9** | A function's import is no longer dropped when a variant field or parameter elsewhere in the file shares its name (TS2552) |
| **v0.909.8** | A `migrate from` step carrying a stored `Map` into a narrowed `Map` of a refined value type now emits TypeScript that passes `tsc --strict`, with the carried values validated on load |
| **v0.909.7** | The `bynk.tier.mixed_system_suite` note says a `system` case addresses an `http`, `queue` or `email` service by its name and an `on call` handler by its context path, and that it runs against the Workers runtime (local unless `--against`) |
| **v0.909.6** | Bumps `serde_json` to 1.0.157, the patched release for RUSTSEC-2026-0649 and RUSTSEC-2026-0650 |
| **v0.909.5** | A method call on a qualified enum variant, such as `S.Open.wireName()`, is no longer refused as a cross-context service call |
| **v0.909.4** | `expect Events.emit[E] called with …` observes an emitted event's payload, and an unannotated `Events.emit called with …` says to name the event |
| **v0.909.3** | `bynk tail` builds into a directory of its own per run under `.bynk/tail`, so concurrent runs no longer share a build; it is removed on exit and a killed run's is swept by the next |
| **v0.909.2** | A `system` case keeps the names a statement-form `expect r is Ok(b)` binds, as a unit case does, instead of failing the emitted TypeScript with `Cannot find name` |
