---
level: patch
surface: tooling
changelog: `bynk revert` works on a release `wrangler deploy` published by uploading a version and then deploying it, as it does for an existing Worker with no Durable Object change. It refused these with `bynk.revert.history_unplaceable`, and so did `bynk-deploy`'s automatic revert
---
