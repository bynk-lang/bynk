---
level: patch
changelog: `bynk deploy --cancel-move <context>` with no agent move under way for the context is now refused as `bynk.deploy.cancel_move_unused`, saying to put the context's placement back, even while `bynk.toml` still puts it on another Worker (before, that `bynk.toml` was met first as a move without `--move-agent`). The deploy guide says what else a cancel does: each receiver's cancel push is a new version of it, and a note that rotates the edge key from a caller not yet rebound to the receiver is harmless (#3565)
---
