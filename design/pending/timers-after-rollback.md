---
level: patch
surface: experimental, internal
changelog: An agent that emits events no longer wakes about once a second after a rollback to a build in which it has no timers, while a timer of the newer build is due. It looks again each hour, and the timer runs once the newer build is back ([#5749](https://github.com/bynk-lang/bynk/issues/5749))
---
