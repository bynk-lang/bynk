---
level: patch
surface: tooling
changelog: Registry admission returns a package's `description`, `license` and `repository` as its manifest gives them, so a registry can show them (#5638)
---

The index line and its signature do not change. The values are the author's own text: a registry
that keeps them limits and checks them itself.
