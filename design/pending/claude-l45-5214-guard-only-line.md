---
level: patch
changelog: `bynk test` lists each contracted function it does not attack (a record, sum, list, map, set, `Option`, `Result` or refined-collection parameter, an effectful return, a method, a parameter it cannot generate) as `contract f (guard only: …)`, not counted as a case, and `--format json` carries it as the suite's `guard_only`; the testing reference states the limit (part of #5214)
---
