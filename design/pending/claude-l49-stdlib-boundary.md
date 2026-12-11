---
level: patch
changelog: The standard-library boundary is recorded: a bundled core the compiler may name, packages it may not, and package-tier units that keep resolving unchanged when they move to the registry
---

## ADR: stdlib-core-package-boundary
title: The standard library has a bundled core and independent packages, and package units keep resolving without new manifest lines
summary: The three tiers and which units are core, that the compiler names only the core, that the core never depends on a package, and how package-tier units keep resolving after the registry lift

**Provenance.** Slice 0 of the standard-library track
([#5340](https://github.com/bynk-lang/bynk/issues/5340),
`design/tracks/stdlib-core-and-packages.md`). It records the track's Q2 and Q9 as a
1.0-facing commitment. It builds on ADR 0463 (the first-party sources are data in
`bynk-std`), ADR 0465 (the `UNITS` registry and its injection) and packaging D2, D9 and D10.
It adds no code and no test.

**Context.** The standard library has two kinds of unit that the language does not tell
apart. Some are code the compiler cannot work without: emitted TypeScript calls them, or kernel
methods return their types. Others are ordinary libraries that happen to ship in the same
binary, such as `bynk.crypto`, `bynk.cloudflare` and `bynk.range`. The compiler also names
some of the second kind. It hard-codes `bynk.crypto`'s key types as never `Codable`, and it
names `bynk.cloudflare` in 23 source files.

Packaging D9 plans to publish the second kind through the registry under the reserved `bynk`
org (slice 8, after the ABI freeze and the registry's go-live). Packaging D2 and the
standard-library rule P-3 promise that the move renames no unit: `uses bynk.crypto` keeps
working.

Without a recorded boundary, 1.0 would imply that every `bynk.*` unit is built in. A program
that `uses bynk.crypto` would be written against that implication. If the later lift then
needed a manifest line for the unit, a program that compiled under 1.0 would stop compiling
under 1.0.x. That is a break the Foundations stability promise rules out, so the boundary has
to be settled before 1.0, not at the lift.

**Decision.**

*D1. Three tiers.*

| Tier | Units | Versioned | Named by the compiler |
|---|---|---|---|
| **Core** | `bynk` (the L2 surface), `bynk.ordering`, `bynk.validation`, `bynk.decode`, `bynk.url`, `bynk.html`, `bynk.locale`, `bynk.locale.types`, `bynk.testing`, and the new core units that later slices add to hold moved kernel logic | With the toolchain, in lockstep | Yes |
| **Packages** | `bynk.range`, `bynk.crypto`, `bynk.cloudflare` (with its sub-units such as `bynk.cloudflare.d1`), and future growth | On its own, by semver | No |
| **Retired** | `bynk.list`, `bynk.map`, `bynk.set`, `bynk.string` (deprecated wrappers) | Removed before 1.0 (slice 4) | Until removed |

*D2. What puts a unit in the core.* Either of two reasons, and the test is prescriptive: what
the compiler *must* name, not what it names today.
- The compiler must name it, because emitted code calls it or kernel methods return its types.
  Today's naming of `bynk.crypto` and `bynk.cloudflare` is debt that slices 7a and 7b remove. It
  is not a reason for either to be core.
- Its types routinely cross package boundaries in ordinary services. `bynk.url` is core on this
  ground alone.

*D3. The compiler names only the core.* Emitted code calls only core Bynk. The checker gives a
package item special treatment only through a marker the package declares in its own source,
never through a hard-coded unit or item name (the track's Q9). Until slices 7a and 7b land,
`bynk.crypto` and `bynk.cloudflare` remain a recorded exception, and the retired tier remains one
until slice 4. The exceptions may only shrink. A structural test enforces D3: the compiler's
sources may name only core units, with an allow-list that starts with the retired tier,
`bynk.crypto` and `bynk.cloudflare`, and may only shrink. It is part of slice 0 and lands as the
second pull request of that slice, directly after this record. It is not part of this record.

*D4. The core never depends on a package.* A core unit may `uses` or `consumes` only core units. The tiers
meet it as they stand: `bynk.html` `uses bynk.url`, and both are core.

*D5. A package-tier unit resolves with no new manifest lines when it moves to the registry.*
This is the commitment that has to exist before 1.0. It holds in every mode: the lift needs no
network, no lock change and no new approval for a 1.0 program.
- The name stays. A program writes `uses bynk.crypto` before the lift and after it
  (packaging D2, P-3). Nothing in a consumer's source or manifest names a tier.
- First-party units are not an alias and not an entry in the consumer's `[dependencies]`
  (packaging D2: "an alias may not be `bynk`"; the first-party surface "keeps its reserved full
  names").
- The first-party surface is an **implicit dependency**. Today it is an implicit dependency on
  the toolchain itself: the units are embedded and injected (ADR 0465 D5). After the lift it is
  an implicit dependency on the reserved `bynk` org, pinned by the toolchain version.
- The toolchain carries the pinned, signed first-party package archives for its own version and
  seeds the store from them. Nothing is fetched.
- Implicit first-party dependencies are **not written to `bynk.lock`**. So a project's committed
  lock does not change, and `--locked`, `--offline`, `bynkc` and the language server behave
  exactly as before.
- Only a project that actually reaches a package-tier unit gets the implicit dependency. A
  project that uses none gets none.
- First-party packages signed by the pinned root are exempt from approval of their npm
  requirements (packaging slice 5). That keeps the trust equivalent to embedding, and a 1.0
  program using `bynk.cloudflare` or `bynk.crypto` needs no `bynk approve`.
- A project may take an explicit `[dependencies]` entry on a first-party package, to pick a newer
  version than the toolchain's. That is when the lock and approval apply as they do for any
  package.
- Slice 8 implements this. Anything it cannot meet is a breaking change, which 1.0 forbids. The
  exact version pin, and how the seeded store is laid out, are slice 8's proposal.

*D6. What the commitment does not cover.* It does not say when the lift happens: that stays
gated on the ABI freeze, the registry's go-live and slices 7b and 7c (Q1). It does not make the
package-tier units' stability tiers any different from ADR 0468's, which stay per item.

**Consequences.**
- A program that `uses bynk.crypto`, `bynk.cloudflare` or `bynk.range` under 1.0 keeps
  compiling when slice 8 lifts those units to the registry, with no change to its source or its
  manifest.
- Slice 8 must ship the implicit first-party dependency as D5 states it, and its tests must hold
  a program written against the embedded units to the same result against the seeded archives,
  including under `--locked` and `--offline`. That is a gate on the lift, not on 1.0.
- A later slice that touches a first-party unit asks which tier it is in. A unit that needs a
  hard-coded name in the compiler is in the wrong tier, or is debt that D3 lists.
- The reserved `bynk` org, which cannot be rebound to another registry (`bynk.registry.reserved_org`,
  packaging §6.2) and which only the pinned first-party registry serves (ADR 1213), together with
  packaging D2's rule that no alias may be `bynk` and the reserved `bynk` unit root
  (`bynk.namespace.reserved`), is what stops a project from supplying its own `bynk.crypto`.
- Slices 2, 6 and 7 build on this record. The ADRs for methods on built-in types, `@builtin`
  declarations, declared markers and binding-backed functions are separate.
