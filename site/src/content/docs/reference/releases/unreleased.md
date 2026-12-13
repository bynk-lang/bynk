---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.0.0-rc.2**, the latest release. They ship in
the next one. Each increment's row is added here when it merges.

| Version | Highlights |
|---|---|
| **v1.0.0-rc.6** | A unit or integration test scripts a TCP connection, so the closure `withConnection` runs is exercised |
| **v1.0.0-rc.5** | Running `bynk check --fix` now migrates the v0.644.0 cron change: a cron handler's `at: Int` parameter becomes `at: Instant` with each read of it as `at.toEpochMillis()`, and an `Int` address in a test's `svc.schedule("…", n)` is wrapped as `Instant.fromEpochMillis(n)`; a body that binds the name again, and an address that is not an `Int`, are left alone with their diagnostic |
| **v1.0.0-rc.4** | Add `bynk upgrade-notes --from VERSION`, which prints the Upgrading entries between a version and the running toolchain, ordered by semver (pre-releases included) and refusing an unknown version (#5367) |
| **v1.0.0-rc.3** | A helper that only applies an effect or function is accepted while a connection is in scope |
