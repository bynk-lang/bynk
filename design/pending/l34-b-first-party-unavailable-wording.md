---
level: patch
changelog: The "isn't live yet" messages for an organisation no registry serves now say what is true of the build, `this release of bynk has no first-party registry`, and what to do about it; the docs say the same. The first-party registry is still not available
---

## ADR: first-party-unavailable-wording
title: One wording for "no first-party registry in this build", and what it says after go-live
summary: The sites that say the first-party registry isn't live share one constant, say what is true of the build, and are retired by the go-live pin

- **Provenance:** Slice R6.2 of the first-party registry track ([#2413](https://github.com/bynk-lang/bynk/issues/2413)), the second of three PRs after the trust and identity PR (#4878). It changes wording and tests only; `FIRST_PARTY` is still `None`.
- **Relates:** ADR 0564 (trust and routing: `FIRST_PARTY`).

**Context.** Four sites told a user the first-party registry "isn't live yet" (`bynk/src/registry/mod.rs` twice, `bynk-project/src/packages.rs`, and the account commands' hint), as did the manifest reference, the glossary, the editor page, the diagnostic's description and the track doc. "Isn't live yet" reads as a promise about timing the toolchain cannot make, and each site worded it separately.

**Decision.**

1. **One constant for the wording.** `FIRST_PARTY_UNAVAILABLE` and `FIRST_PARTY_UNAVAILABLE_FIX` in `bynk-project/src/lock.rs` are the single source; the resolver, the dependency-graph check and (through the resolver's message) the account commands use them.
2. **It states what is true of this build**: "this release of `bynk` has no first-party registry to resolve it on", plus the remedy ("add a `[registries.<name>]` whose `organisations` lists the organisation"; the account commands add "or pass `--registry <name>`"). It promises nothing about when that changes.
3. **The tests pin the wording**, in the three registry integration suites and the malformed-config system test, and assert the old phrase is gone.
4. **After go-live** (the maintainer's PR that sets `FIRST_PARTY`): in a release build `first_party()` is always `Some`, so these branches are unreachable there. That PR deletes the constants, the four messages and the three "unavailable" test expectations (they become the Decision E tests: the fallback resolving against a local root, a mirror of `bynk` verifying against the pinned root, and `bynk login` defaulting to `bynk`), and the docs say that an unrouted organisation resolves on the first-party registry at its index URL.

**Consequences.** The wording changes in one place at go-live. Anyone matching on the old message text will need to match the new one; the diagnostic code `bynk.registry.unavailable` is unchanged.
