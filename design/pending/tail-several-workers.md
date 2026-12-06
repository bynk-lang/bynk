---
level: patch
changelog: `bynk tail --context a,b` and `--all` tail several Workers in one run (one build, one `wrangler tail` each), with a `tail_started` per Worker and a `tail_ended` event when one ends (#5048)
---
