---
level: patch
changelog: Running `bynk check --fix` now migrates the v0.644.0 cron change: a cron handler's `at: Int` parameter becomes `at: Instant` with each read of it as `at.toEpochMillis()`, and an `Int` address in a test's `svc.schedule("…", n)` is wrapped as `Instant.fromEpochMillis(n)`; a body that binds the name again, and an address that is not an `Int`, are left alone with their diagnostic
---
