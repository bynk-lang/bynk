---
level: patch
changelog: A `D1` database of a context in a `[deploy.workers]` group is now named by the group's directory (`core-notes`) under `bynk check` and `bynk test` as well as `bynk build --target workers` and `bynk deploy`, so one `migrations/core-notes/` directory serves a test run and a deploy, and `bynk check` no longer warns `bynk.d1.migrations_unused` for it
---
