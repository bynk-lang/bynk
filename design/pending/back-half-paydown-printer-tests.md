---
level: patch
surface: internal
changelog: Internal only, no change to emitted output. The TypeScript printer's tests are split into one file per concern (back-half paydown 2.6c)
---

`bynk-ts/src/printer/tests.rs` was one 7,156-line file. Its 250 tests now sit in eight files under
`printer/tests/`, seven of them named after the printer module they test, and `tests.rs` keeps only
the builders they share. No test was added, removed or edited.
