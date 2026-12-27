---
level: patch
surface: tooling
changelog: The deploy plan lists the secrets a function reads: a `Secrets.get` in a `fn … given Secrets`, the context's own or one of a commons it calls, was missing while the plan said its list was complete. A computed name in a function now warns with `bynk.secrets.computed_name` too (#5674)
---
