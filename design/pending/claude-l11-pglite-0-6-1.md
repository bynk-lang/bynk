---
level: patch
changelog: The PGlite test double that `bynk test` installs for `[test] postgres = "pglite"` moves from 0.6.0 to 0.6.1; the embedded server is still PostgreSQL 19
---

## ADR: pglite-0-6-1
title: The first-party PGlite pin moves from 0.6.0 to 0.6.1
summary: The same three places as the 0.6.0 move: the `FIRST_PARTY_NPM` pin, the runtime's dev dependency and lock row, and the pin's comment

**Context.** The 0.6.0 move (above, in the pending file for #4765) was made while Dependabot's #4746 stood at 0.6.0. Dependabot then refreshed #4746 to 0.6.1, so the runtime's dev dependency and the emitter's pin (which `first_party_pins_match_the_runtime` holds equal) would part again. 0.6.1 embeds the same PostgreSQL, 19.0, as 0.6.0, so the testing reference's note on the server version stands.

**Decision.** The pin in `bynk-std`, the runtime's `package.json` and lock row, and the pin's comment move together to 0.6.1. ADR 0816's measurements stay as taken against 0.5.16.

**Consequences.** A project that opts in to `[test] postgres = "pglite"` installs 0.6.1, with cases still on PostgreSQL 19. This supersedes #4746.
