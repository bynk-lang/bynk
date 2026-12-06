---
level: patch
changelog: `bynk deploy` records each Worker's build identity (a hash of the sources its source maps name) and its `trace_sample` rate in `bynk.deploy.lock` and in the deploy facts of the version it pushes (#5049, #5052)
---
