---
level: patch
surface: tooling
changelog: Every failure report prints a record as Bynk writes it (`{ order: "o1", amount: 2500 }`): a comparison, `is`, `?`, contract or counterexample line printed one as JSON. `Val` of a record with a `File`, `Bytes`, `Duration` or `Instant` field now fills it, so `bynk test --smoke` answers a `@multipart` route instead of failing with a `TypeError`
---
