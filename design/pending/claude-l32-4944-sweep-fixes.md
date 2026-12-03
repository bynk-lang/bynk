---
level: patch
changelog: The on-event CI sweep fails its job when the scan fails instead of reading as an all-clear, reports its own failure on the CI-health issue, runs one at a time with the cron sweep, and a `/ci` dispatched run no longer cancels another run in its pull request's concurrency group (review follow-up to #4952, #4944)
---
