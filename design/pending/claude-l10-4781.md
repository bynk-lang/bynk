---
level: patch
changelog: `bynk tail --format json` reads Wrangler's output as a stream of JSON values, so it reports the `log` and `exception` events of a real deploy (Wrangler pretty-prints each message across many lines, which the line-by-line reader dropped silently); output it cannot read is reported on stderr (#4781)
---
