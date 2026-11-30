---
level: patch
changelog: The PGlite test double that `bynk test` installs for `[test] postgres = "pglite"` moves from 0.5.16 to 0.6.1, so a postgres case now runs on PostgreSQL 19, not 18
---

## ADR: pglite-0-6-1
title: The first-party PGlite pin moves from 0.5.16 to 0.6.1
summary: One pin in `FIRST_PARTY_NPM`, the runtime's matching dev dependency and lock row, and the documented server version; no behaviour change in the runtime module

**Context.** ADR 0816 pins `@electric-sql/pglite` exactly in `FIRST_PARTY_NPM`, and a test (`first_party_pins_match_the_runtime`, ADR 0799 C) holds that pin equal to `bynk-emit/runtime/package.json`. Dependabot's #4746 moved only the runtime's dev dependency (to 0.6.0, then 0.6.1), so the test failed. The move was made in two steps, #4765 to 0.6.0 and #4767 to 0.6.1, while #4746 was refreshed between them. 0.6.0 and 0.6.1 are PostgreSQL 19.0 where 0.5.16 was 18.6; the package ships no changelog, so the move was checked by running it: the runtime's type-check and 1,297 tests (including the PGlite double's own), the `3321_pglite_*` and other pglite fixtures, and the system tests.

**Decision.** The pin in `bynk-std` and the runtime's `package.json` and lock row move together to 0.6.1, and the testing reference's note on the server version says PostgreSQL 19. ADR 0816's measurements stay as they were taken, against 0.5.16.

**Consequences.** A project that opts in to `[test] postgres = "pglite"` installs 0.6.1 and its cases run on PostgreSQL 19. The documented gap to a deployed database (a different major version) is unchanged in kind, and a project's `bynk.lock` records the new version for the first-party row. #4767 supersedes #4746.
