---
level: patch
surface: tooling
changelog: `bynk check --int-overflow` follows a local `let` and a division by a positive number, so it no longer lists a product that one of them keeps in range (#5596)
---

The result of `let x <- e`, a `let … else` and a lambda's parameter still count as any number of
their type. ADR 1267 (a listing, not a diagnostic) is unchanged.
