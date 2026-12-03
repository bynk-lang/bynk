---
level: patch
probes: emit_diagnostics
changelog: A suite's own `uses` of a first-party unit (`uses bynk.decode`, `bynk.ordering`, `bynk.validation`) now brings that unit's prelude type (`DecodeErrorKind`, `Ordering`, `ValidationRule`) into scope in the suite's cases, as the target's would; before, it did so only when the target context used the unit as well, and a case naming `Malformed` or `Less` was refused as not in scope (#4940)
---
