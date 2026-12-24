---
level: patch
surface: tooling
changelog: **`bynk check --int-overflow` and `--unsafe-html` print no listing when the check fails** (#5595). They printed what they had found so far, which could read as "none in this build" for a project the check had not finished looking at. The errors go to stderr and the exit code is non-zero, as before.
---
