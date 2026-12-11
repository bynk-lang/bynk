---
level: minor
probes: diagnostic_coverage, emit_diagnostics, explained_codes
changelog: A record field typed `Secret` is now filled by `Json.decode` from a JSON string, so a token exchange's reply keeps its token a `Secret` (encoding one stays refused), and `Secret.of(expr)` now makes a `Secret` of a credential computed at run time outside a test case, where a string literal or a `const` argument is the new `bynk.secret.literal_in_source`
breaking: Not a break, but the way to authenticate with a credential obtained at run time: decode a token exchange's reply into a record with a `Secret` field (`type InstallationToken = { token: Secret, … }`, filled by `Json.decode`; a `Secret` is never encoded), or wrap a credential the program computes, such as a JWT it signed, with `Secret.of(jwt)`, where a string literal or a `const` is `bynk.secret.literal_in_source` outside a test case; a record that holds a `Secret` is refused wherever it would be stored, sent or returned (`bynk.types.secret_at_boundary`)
---
