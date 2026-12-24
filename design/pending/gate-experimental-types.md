---
level: minor
surface: experimental
probes: emit_diagnostics
changelog: The types that only an experimental standard-library item uses, such as `R2Object` for `R2`, need that item's `[unstable] allow` entry, as the documentation already said, and the editor marks them experimental (#5621). An entry for a feature that has since been stabilised or removed warns and no longer fails
breaking: A project that names a type of an experimental item without opting in to the item, such as `R2Object` without `"bynk.cloudflare.R2"`, is refused with `bynk.stability.experimental`. Add the entry the error names to `[unstable] allow` in `bynk.toml`. Where several items use the type, any one of their entries is enough. A project that already uses the item needs no change
---

## ADR: experimental-types-share-their-gate
title: A type that only experimental items use is behind their gate
summary: How types are gated, what admits a shared one, and how a closed gate is remembered

**Context.** ADR 0468 made each standard-library item stable or experimental, and later records
(ADR 0813 among them) called the records of an experimental capability stable. The published
reference said the opposite: that an entry covers "the types that only that item uses". The compiler
followed the records, so `R2Object` compiled with no opt-in and its shape would have been frozen for
1.x while `R2` itself was free to change. Separately, a language feature's gate was known only from
the list of what is experimental now, so promoting one would have made its `[unstable] allow` entry
an unknown name, an error, in every project that lists it.

**Decision.** This amends ADR 0468 and the parts of ADR 0813 and its siblings that call such records
stable (#5621, slice S1 of the feature gates track, #5620).

- A type that only experimental items use is experimental. The opt-in names the item, never the type.
- A type that several experimental items use is admitted by any one of their gates. A project using
  one of the items therefore never needs a further entry for its types.
- A type a stable item uses is stable, whatever else uses it.
- The table in `bynk-std` is written by hand and checked against the first-party signatures by a
  test. What a signature cannot show, a type used by a compiler-lowered operation or by the language,
  is listed in that test with the reason.
- A closed gate is remembered, with whether it was stabilised or removed and in which release. Its
  entry warns and never fails.
- A type of a unit consumed whole (`consumes bynk.cloudflare`) is checked where it is written, since
  no list names it.

**Consequences.** A program that names such a type without the item's entry stops compiling and needs
one line in `bynk.toml`. The published reference had never promised these types, and none of the
programs frozen at 1.0.0 names one. A new experimental operation cannot leak its types, because the
test fails until the table names them.
