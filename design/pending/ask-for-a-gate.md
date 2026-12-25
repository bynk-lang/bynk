---
level: minor
surface: internal
changelog: CI asks every new feature for a gate. `design/surface.txt` lists the public names, and a pull request that adds one without a gate says why in `ungated:`, or names the gate it promotes in `stabilises:` (#5626)
---

## ADR: new-surface-is-gated-by-default
title: A new public name needs a gate or a stated reason, and CI compares the list
summary: `design/surface.txt` lists what 1.x promises by name, and `check-pending --base` holds a change to it to `ungated:` and `stabilises:`

**Context.** From 1.0.0 every public name without a gate is promised for all of 1.x. Inbound email
shipped that way by oversight. A pending file's `surface:` records what an author declares, so it
cannot catch what an author did not notice. The base revision's gates are Rust constants, and reading
them would mean building the base.

**Decision.** (#5626, slice S2 of the feature gates track, #5620.)

- `design/surface.txt` is a committed, generated list of every stable library name, every open gate
  and every closed one. A test holds it to the compiler, and `cargo xtask check-pending --base`
  compares it with the base.
- A new stable name needs `ungated:` with a reason, whatever `level:` and `surface:` say, unless the
  change promotes a gate. `ungated:` is only for a `level: minor` change to a promised tier, so a new
  public name is always a minor increment.
- A `level: minor` change to `foundations`, `stable-core` or `stable-platform` needs `ungated:` or
  `stabilises:`. `soundness:` and `carve_out:` are reasons of their own.
- `stabilises:` names the gates a change promotes. Each needs a program in the compatibility corpus
  that names it and compiles with no opt-in.
- Each line carries the release it dates from. A name or gate no release has carried may be
  withdrawn without a `breaking:` note, so reverting an unreleased addition stays possible.
- Only a change's own pending files are judged against the base.

**Consequences.** Forgetting a gate fails CI. The list sees names only: new syntax, and a new field,
variant or parameter on something already listed, still rest on the declaration and its review. The
file changes with every public name, so two pull requests can conflict in it, and regenerating it
settles that. The hold on new language features and new stable items is lifted.
