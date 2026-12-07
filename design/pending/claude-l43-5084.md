---
level: patch
changelog: `bynk tail` builds into a directory of its own per run under `.bynk/tail`, so concurrent runs no longer share a build; it is removed on exit and a killed run's is swept by the next
---
