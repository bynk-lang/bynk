---
level: patch
changelog: New guide, Publish a package (sign in, claim an organisation, mint a token, publish, yank, what a takedown does), written for a registry with accounts since this release has no first-party registry; the track and packaging §9 4b status now say what is done and what is not
---

## ADR: publish-a-package-guide
title: The Publish a package guide is written for what exists, and go-live status is stated, not assumed
summary: The guide says up front that this release has no first-party registry and uses `--registry <name>`; the track and packaging §9 4b are not marked done before the pin is set

- **Provenance:** Slice R6.2 of the first-party registry track ([#2413](https://github.com/bynk-lang/bynk/issues/2413)), the third of three PRs after #4878 (trust and identity) and #4888 (the "unavailable" wording). Docs and status wording only; no code.
- **Relates:** ADR 0564 (trust and routing).

**Context.** R6's docs delta calls for a "Publish a package" guide and for packaging §9 4b and the track's R6 row to be marked done. The first-party registry is not live: `FIRST_PARTY` is `None` until the maintainer's go-live release sets it. A guide that assumed a live registry, or a status line that said "done", would be wrong for every release before then.

**Decision.**

1. **The guide is written for a registry that has accounts, not for the first-party one.** It opens by saying this release has no first-party registry, and every command that talks to one names it with `--registry <name>`. It covers sign-in (`bynk login`), claiming and blocking an organisation, members, minting and saving a publish token, `bynk publish` (with `--dry-run`), the publication rule, CI publishing, yank versus takedown (what a takedown does to users and what it cannot reach), and where to report a problem.
2. **It states only what the client and protocol docs establish.** Service-side detail that those documents do not hold, such as how an owner configures trusted publishing and the exact refusal text of the publication rule, is not invented here: the guide says so and points to the registry service's own documentation.
3. **Status is stated as it is.** packaging §9 4b is not marked done: it says the service now lives in `bynk-lang/registry`, and is done when the go-live release sets `FIRST_PARTY`. The track's header and R6 row say R6.1 and R7 are done, R6.2's repository work is landing, and the key ceremony, zone, first production deploy and the pin remain.
4. **At go-live** (the maintainer's PR): drop the opening caution, make `--registry` optional in the text (an unrouted organisation then resolves on the first-party registry), mark packaging §9 4b and the R6 row done, and fill in the trusted-publishing setup from the service's documentation.

**Consequences.** The guide stays true before and after go-live except for the opening note and the `--registry` flags, which the go-live PR edits. Nothing in it promises a date.
