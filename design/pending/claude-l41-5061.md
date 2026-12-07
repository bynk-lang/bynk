---
level: patch
changelog: A `traverse` nested in a lambda is treated as effectful, and a cross-context service call makes a lambda effectful as a capability call does, instead of either being refused as a pure-context call
---
