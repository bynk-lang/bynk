---
level: patch
surface: internal
changelog: Internal only, no change to the compiler. `bynk-driver` and `bynk` refuse wildcard arms over enums, as `bynk-ts`, `bynk-model` and `bynk-emit` do (back-half paydown exit)
---

Both crates set `[lints] workspace = true`, test code included, with no suppression. A match that
decides per construct lists its variants. A match that picks one or two variants out of many, chiefly
the scripted Cloudflare replies in tests, is an `if let`.
