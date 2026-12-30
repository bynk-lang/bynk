---
level: patch
surface: foundations
changelog: A `migrate from` step keeps a field that an earlier version renamed with `replaces`. A record stored before the rename used to load that field as its zero, and the next write stored the zero ([#5732](https://github.com/bynk-lang/bynk/issues/5732)). `bynk test` also type-checks an agent whose `Map`, `Set`, `Cache` or `Log` was renamed
---
