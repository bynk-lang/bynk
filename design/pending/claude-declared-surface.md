---
level: patch
surface: internal
changelog: Every change now declares which part of the 1.0 promise it touches, and from 1.0.0 one that would break a promised part is refused before it merges
---

## ADR: declared-surface
title: Every change declares the part of the 1.0 promise it touches
summary: A required `surface:` key names the tier; from 1.0.0 `check-pending` refuses a break the promise does not allow

**Context.** The 1.0 definition promises different things for different parts of
Bynk. A pending file recorded `breaking:` as free text, so nothing could tell a
break to a formatter flag from a break to Foundations. The guard was a reviewer
remembering.

**Decision.** A pending file has a required `surface:` key that lists one or
more of eight tiers: `foundations`, `stable-core`, `stable-platform`, `state`,
`wire`, `experimental`, `tooling` and `internal`. `cargo xtask check-pending`
holds the file to them.

From 1.0.0 until a 2.0 line opens:

- A `breaking:` change to `foundations` or `stable-core` is refused, unless
  `soundness:` names the documented guarantee that the checker failed to
  enforce.
- A `breaking:` change to `stable-platform` is refused, unless `carve_out:`
  names the change the platform made.
- A `breaking:` change to `wire` needs a new wire-format version in the same
  change.

At every version, a `state` change names in `reencodes:` the classes whose
re-encoding step it ships, and is never `breaking:`. `level: major` is refused
until there is a 2.0 line.

The Upgrading entry quotes the `soundness:` or `carve_out:` reason. The stamp
records `level` and `surface` on the increment's line in `design/stamped.txt`,
which is where a release will read them.

*A wire change that only adds.* The track asked every `wire` change to move the
version. The published format already allows additive changes within a version,
and moving it for each would make callers negotiate for nothing, so only a break
needs a new one.

*Why the rules wait for 1.0.0.* The candidates exist to carry breaking changes.
The key is required from now on, so the declaration is a habit before it counts.

*Why nothing is inferred.* A tier guessed from the files a change touches is a
silent default, and the wrong guess is the one that matters.

**Consequences.** The check trusts the author. A change that declares the wrong
tier passes it, and the compatibility corpus is what catches that change.
A pull request that breaks one tier and only adds to a promised one is refused
too, and is split.
