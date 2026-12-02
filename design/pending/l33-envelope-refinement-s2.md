---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: The closed claim catalogue (`hasClaim`, `claimEquals`) is deprecated with the warning `bynk.actor.claim_predicate_deprecated`, which fixes `claimEquals` exactly and never fixes a `hasClaim`; an `Oidc` actor can now be refined with an open predicate over `identity` and `claims`
---
