---
level: minor
probes: diagnostic_coverage, emit_diagnostics, explained_codes
changelog: `Authorization.matches(other)` compares two credentials in constant time and is available everywhere, so a test can assert on the credential a request carries, and `Authorization.reveal()` is valid inside a test case only (`bynk.secret.authorization_reveal_outside_test` elsewhere)
breaking: Not a break, but the way to assert on the credential a request carries: `Authorization.matches(other)` compares in constant time and is available everywhere (`req.authorization.map((a) => a.matches(Secret.of("…").bearer())).getOrElse(false)` in an observation's `with`), and `Authorization.reveal()` is valid inside a test case only, `bynk.secret.authorization_reveal_outside_test` elsewhere
---
