---
level: minor
probes: diagnostic_coverage, emit_diagnostics, explained_codes
changelog: A record field typed `Secret` is now filled by `Json.decode` from a JSON string, so a token exchange's reply keeps its token a `Secret` (encoding one stays refused), and `Secret.of(expr)` now makes a `Secret` of a credential computed at run time outside a test case, where a string literal or a `const` argument is the new `bynk.secret.literal_in_source`
---
