---
level: patch
changelog: The client now refuses the registry id `bynk` from any registry but the pinned first-party one, and expects the first-party `config.json` to say `"id": "bynk"`; the first-party pin is resolved in one place, with a test-only override that no release build contains. The first-party registry itself is not live yet
---

## ADR: first-party-registry-go-live
title: The first-party registry's identity, its test seam, and the decisions go-live rests on
summary: Only the pinned registry may be `bynk`; the pin is a value read through one function a release cannot override; and Decisions A to H of R6 (#2413) are recorded

- **Provenance:** Slice R6.2 of the first-party registry track (`design/tracks/first-party-registry.md`, [#2413](https://github.com/bynk-lang/bynk/issues/2413), sub-issue of [#2308](https://github.com/bynk-lang/bynk/issues/2308)); the R6.2 scope comment of 25 October 2026; the maintainer's ruling of 2 December 2026 that the registry is required for 1.0. This is the first of three PRs for R6.2 (trust and identity; the "isn't live yet" wording; the "Publish a package" guide). It does **not** set `FIRST_PARTY`.
- **Relates:** ADR 0564 (trust and routing: `FIRST_PARTY`), the R5b ADR on delegation and revocation (#2316), ADR 0593 (withdrawn versions), ADR 0591 (the service's architecture), ADR 0611 (the hosted tombstone), #4512 (`init` accepts the id `bynk`).

**Context.** A registry's identity was its key, never its id. The id is a self-asserted field in `config.json` that every index line signs over, and nothing checked it: "only one registry is called `bynk`" was a convention. A registry a user routed organisations to could call itself `bynk`, and gained no trust (its lines verify only under its own key), but the first-use notice reads "trusting registry `<name>` (id `bynk`)", which can pass for first-party. Separately, setting `FIRST_PARTY` makes every unrouted organisation in CI reach for the network, so the client needs a seam a test can point at a local registry, and a shipped binary cannot.

**Decision (this increment: identity and the seam).**

1. **The id `bynk` belongs to the pinned first-party registry alone.** In `Client::open`, a registry opened under any name other than `bynk` whose `config.json` says `"id": "bynk"` is refused as `bynk.registry.key_mismatch`, naming the registry. That covers a registry configured directly and a mirror read under its own name. The check runs before the lock or the first-use notice is consulted.
2. **The pin covers the id as well as the key.** A first-party `config.json` (read from the pinned index, or from a mirror of `bynk`) whose id is not `bynk` is `bynk.registry.key_mismatch`. A config with no id fails to parse and is refused as unavailable. The key is still checked as before: the chain must lead from the pinned root.
3. **A `mirror-of = "bynk"` keeps the same trust.** It is the first-party registry read elsewhere: the mirror's `config.json` must say `bynk` and its keys must lead from the pinned root. The mirror's own `key` is never consulted for `bynk`.
4. **The name `bynk` is never read from `[registries]`.** The manifest already reserves it; `open` also ignores any entry under it, so the pin cannot be displaced by a hand-built configuration.
5. **One function resolves the pin** (`bynk_project::lock::first_party()`), reading the `FIRST_PARTY` constant. Only under `#[cfg(any(test, feature = "test-first-party"))]` may it read `BYNK_TEST_FIRST_PARTY` (`<index> <key>`). The override's value is read from an environment variable, but only in a `test-first-party` build: the gate is a Cargo feature, so the environment cannot switch a release binary. A malformed override resolves to "unavailable", never to the constant and never to half an override. The value stays `None` in this increment.

**Decision (go-live, recorded for R6; unchanged from the issue).** Where the issue marks a decision settled it is settled; the rest are recommendations awaiting the maintainer's review.

- **A. The production origin is `https://registry.bynk-lang.dev/`** (settled). The service, `config.json`, `dl` and `api` share it, which keeps the token-origin rule simple and one purge reaching everything.
- **B. Archives are edge-cached before go-live and purged on takedown** (edge caching settled; the specifics recommended). `/dl/sha256/:hex` carries a strong `"<hex>"` tag and `immutable`, and the takedown purges `dl:<hex>`, reporting `"edge": "purged"` or `"purge_failed"` (a repeat retries it). `immutable` without a purge is rejected (the R5a.2 problem).
- **C. `config.json` and the index files are never long-cached** (recommended): `@cache(maxAge: 60.seconds, scope: public)` with no purge, so a revocation or withdrawal is visible everywhere within a minute.
- **D. The publication rule** (strictness settled, specifics recommended): every registry dependency must have a live (not withdrawn) version here that its range admits. A yanked version counts; a same-tree retry is exempt; the rule lives in the service, not in `bynk-registry-core`.
- **E. The test seam** (recommended; implemented here as item 5 above). The resolver takes the pin as a value. It is a Cargo feature, never a runtime variable in a release: a shipped binary that honoured an environment override of the pinned root would be a trust hole. The `release` workflow asserts the feature is off, and runs a test that proves the override is inert in a build without it.
- **F. Staging has its own root, apart from production's** (recommended), so a leak in staging never touches the key `bynk` ships. Production's root signs one delegation at launch and is then put away.
- **G. `bynk-probe/hello` in production and `bynk-conformance` in staging** (recommended): both fall under the reserved `bynk-*`, so only an operator can claim them.
- **H. R6 lands as two PRs and two releases** (recommended): R6.1, readiness, in `bynk-lang/registry`; then R6.2, go-live, here. A failed production deploy then blocks only R6.2, and no released `bynk` pins a registry that is not serving.

**Consequences.**

- Setting the pin at go-live is a one-line change to `FIRST_PARTY` in `bynk-project/src/lock.rs` (the real index URL and root key), made by the maintainer in the go-live release. No other trust code changes with it.
- `bynk`'s own tests now build with `test-first-party` (a self dev-dependency), so the shipped `bynk` binary and the one the integration tests spawn differ by that feature. The release workflow's assertion and the inert-override test are what keep the release side honest.
- A registry that wore the id `bynk` (a private registry that copied the first-party `config.json`, say) is now refused outright rather than trusted under a misleading label. Nobody is known to rely on this; `init` accepted `bynk` only from #4512.
- Whether a mirror of `bynk` stays allowed after go-live is the maintainer's to decide; this increment keeps it, under the pinned trust, because the issue's scope comment says so.
