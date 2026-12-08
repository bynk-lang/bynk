---
level: patch
changelog: a case-scoped `stub` whose value calls a suite helper that names a type from a context the target consumes no longer fails with `bynk.codegen.tsc_failed` (TS2304); the stub class binds the consumed contexts' types as the case runner does (#5205)
---
