---
level: patch
probes: diagnostic_coverage, explained_codes
changelog: `bynk revert` refuses across an agent move: a Worker that is a source or receiver of a move under way is refused before the account is read (`bynk.revert.move_open`; other Workers are judged as usual), and a version from the middle of a move, a receive, commit or cancel phase, is refused as a target, or as the live version when `bynk.deploy.lock` has no move under way (`bynk.revert.move_version`, which no `--accept-*` flag clears). A receiver's go-live version is judged as usual, and a move is undone by moving the context back with `--move-agent`. A `bynk deploy` stopped mid-move now exits non-zero (130 for a Ctrl-C) and says where the move stopped and how to resume or cancel it, so a paused move never looks like success (#3565)
---
