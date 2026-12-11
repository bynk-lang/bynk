---
level: minor
probes: diagnostic_coverage, explained_codes
changelog: A package states the oldest `bynk` it compiles with in `[package] toolchain`, and an older toolchain refuses it with `bynk.package.toolchain_too_old`
---

## ADR: package-minimum-toolchain
title: A package states a minimum `bynk` in `[package] toolchain`, checked in the graph and in registry selection
summary: The key's name and form, where it is checked, what it covers, and what an older toolchain says

**Context.** The standard-library track (#5340, Q5) keeps adding core methods, and a third-party package can already be published. A package that uses a newer kernel method fails on an older `bynk` with `bynk.types.method_not_found`, which does not say the toolchain is the cause. Half the mechanism existed unused: every registry index line carries a signed `toolchain` field, and selection already skipped a version that needs a newer `bynk`. Nothing wrote the field, no manifest key existed, and a path or git dependency had no check at all. Fetch reported the skip as `bynk.package.version_conflict`, whose meaning is that no version satisfies every range.

**Decision.**

*A. The key is `toolchain`.* It matches the index field and its documentation. `bynk` already names the organisation, the registry and the command, and `rust-version` is the analogue.

*B. The value is a bare minimum version.* It is strict semver (`0.925.0`), never a range, because Q5 settled "a minimum, nothing more" and the index keeps a bare version. The manifest check and registry admission refuse anything else. Selection fails closed on an index value that is not a version: that version is not chosen, and the error names the value.

*C. It is checked in two places.* The package graph checks every dependency once its manifest is read, for path, git and registry dependencies alike, including a locked registry dependency served from the store. Registry selection checks the index line before anything is fetched, and fetch and `bynk add` report `bynk.package.toolchain_too_old` with the least minimum that would help. `bynk.package.version_conflict` keeps its registered meaning.

*D. The root package is checked too.* A root `[package]` that states `toolchain` is checked on every command, so its author learns at once. A `[project]` root has no such key, because it is not a package.

*E. An older toolchain is not changed.* A `bynk` released before the key reads it as an unknown key in `[package]`, which for a path or git dependency surfaces as `bynk.package.dependency_not_found` naming that key. The documentation says that an unknown `toolchain` key means upgrade. A registry consumer on an older `bynk` is unaffected only when the line's `toolchain` is at least the release that introduces the key, because selection reads the index line first and skips the version. A lower value, or `null` from a registry not yet updated to write the field, lets a `bynk` from before the key select the version and then refuse its manifest. So the release that introduces the key is the effective floor for a package that uses it. Refusing a lower value at admission is possible once that release number is known, and is not decided here.

**Consequences.**
- The key is additive and ships before 1.0, so every 1.0 toolchain understands it. Shipped later, every 1.0.x toolchain would refuse it.
- An author names a *released* version they have tested against, since versions are given out at merge (ADR 0206).
- A toolchain that is too new is not covered. From 1.0, Foundations stability keeps a package's source compiling, so a minimum is enough, and an upper bound can still be added later as a new optional key.
- The hosted registry runs its own `admit`. The wasm boundary gains an optional `toolchain` in its answer, so an older hosted registry ignores it and keeps writing `null` until its pinned `bynk` is bumped.
