---
level: minor
changelog: A `SignedCookie` actor's `issue`, `expire` and `revokeAll` resolve in any file of its context and, for `issue` and a stateless `expire`, in any `fn`; `u.expire()` on a `by` binding says to write `User.expire()`
probes: diagnostic_coverage, explained_codes, emit_diagnostics
---
