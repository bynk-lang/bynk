---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: A refinement actor over a `Bearer` actor takes an open admission predicate, an ordinary pure `Bool` expression over `identity` and `claims`, evaluated fail-closed at the seam (a predicate that throws is `403`); `TokenClaims` gains `getBool` and `getList`
breaking: A refinement actor's seam now projects the identity before it evaluates the predicate, so a token that fails both the predicate and the identity's own refinement answers `401` where it answered `403`; a token that fails only one is unchanged. No source change is needed.
---
