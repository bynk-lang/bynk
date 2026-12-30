---
level: patch
surface: foundations
changelog: A service that takes or returns a type from `bynk` or another first-party adapter, such as a `Cookie`, can be called from another context. Before, the generated TypeScript named the type through the called context, which does not export it, and the build failed with `bynk.codegen.tsc_failed`
---
