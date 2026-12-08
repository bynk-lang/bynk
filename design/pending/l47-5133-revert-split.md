---
level: patch
changelog: `bynk revert` puts a Worker with an open gradual deployment back to its stable (by `versions deploy` of the stable at 100%) and removes the split record; with a split open a plain revert touches only the split Workers, and `--all` reverts every Worker; `--format json` lists the splits it would end
---
