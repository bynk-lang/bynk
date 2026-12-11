---
level: patch
changelog: A `system` suite over a context in a `[deploy.workers]` group now compiles and runs, instead of failing with TS2307 on a per-context Worker directory the group does not have; the test module imports the group's Worker and the harness names its D1, dataset and PGlite resources by the group's directory
---
