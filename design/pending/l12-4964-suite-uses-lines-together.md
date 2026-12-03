---
level: patch
changelog: "`bynk fmt` now keeps a suite's `uses` lines together, as it does in a commons or context header, instead of putting a blank line between every two; a comment above a `uses` keeps the blank line the source had before it and adds none, and a second format changes nothing. An existing suite with two or more `uses` is reformatted once; semantics don't change (#4964)"
---
