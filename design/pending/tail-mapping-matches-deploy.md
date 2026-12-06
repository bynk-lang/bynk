---
level: patch
changelog: `bynk tail --format json` reports on `tail_started` whether its build matches the last deploy recorded in `bynk.deploy.lock` (`mapping`: `same`, `differs` or `unknown`) and the sampling rate that deploy used (`trace_sample`); `bynk revert` restores both recorded values from the restored version, and the build identity covers the shared modules' source maps (#5049, #5052)
---
