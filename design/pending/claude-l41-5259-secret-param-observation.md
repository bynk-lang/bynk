---
level: patch
changelog: A `with` predicate or a `trace` on a capability operation that takes a `Secret` or `Authorization` no longer fails `bynk test` with a type error in the generated code, and reads the other arguments by their own positions; the secret stays out of the recorded call
---
