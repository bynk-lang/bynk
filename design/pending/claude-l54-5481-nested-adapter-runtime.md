---
level: patch
surface: internal
changelog: An adapter binding in a nested directory (an adapter named `acme.jsonld`) imports the runtime as `./runtime.js` from where it sits, as the docs say, instead of failing `tsc` with a module that is not found
---
