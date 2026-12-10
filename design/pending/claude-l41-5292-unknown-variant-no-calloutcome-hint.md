---
level: patch
changelog: A test case that matches `Handled` or `Rejected` against a route's `HttpResult` below `system` is no longer also told to `consume bynk { CallOutcome }`, the type of a different call; it gets only `bynk.types.is_unknown_variant`, whose note now says those variants are `HttpOutcome`'s and come from a `system` case's address. A pattern matched against a real `CallOutcome` still gets the hint
---
