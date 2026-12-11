---
level: patch
changelog: `bynk revert` prints the registered code of a refusal in its short output (for example `bynk.revert.split_pinned`), as the JSON always carried it, and removing the last accepted contract from `bynk.contracts.lock` now deletes the file instead of leaving an empty `[accepts]` table (an emptied lock writes no table at all)
---
