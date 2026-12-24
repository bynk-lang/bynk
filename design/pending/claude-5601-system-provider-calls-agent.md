---
level: patch
surface: internal
changelog: **A system test builds when an agent handler is `given` a capability whose provider calls an agent** (#5601). The generated TypeScript did not type-check, so no `as system` case in that context could run. Deployed code was not affected.
---
