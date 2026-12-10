---
level: patch
changelog: A `bynk test --coverage` run that includes `system` cases says that the lines they reach only through their Workers are not counted, so a route tested only at `system` is not read as untested; the text report ends with a note and `--format json` carries `coverage.unmeasured` with the count of `system` cases and the note. A run with no `system` case is unchanged
---
