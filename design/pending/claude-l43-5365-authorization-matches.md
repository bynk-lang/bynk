---
level: minor
probes: diagnostic_coverage, emit_diagnostics, explained_codes
changelog: `Authorization.matches(other)` compares two credentials in constant time and is available everywhere, so a test can assert on the credential a request carries, and `Authorization.reveal()` is valid inside a test case only (`bynk.secret.authorization_reveal_outside_test` elsewhere)
---
