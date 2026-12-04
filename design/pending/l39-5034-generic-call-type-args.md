---
level: patch
changelog: A call to a generic function keeps its explicit type argument in the emitted TypeScript, so `failure[Board](error)` in the `else` arm of a `let … else match` in an HTTP handler with `given Events` no longer infers `unknown` and fails `tsc`
---
