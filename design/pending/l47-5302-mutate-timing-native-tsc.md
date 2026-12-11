---
level: patch
changelog: `bynk test --mutate --format json` gains `mutation.timing` (the wall-clock of the baseline and of the mutants, by phase: compile, tsc and node), and every path that runs `tsc` starts the platform's native executable directly when the installed `typescript` package carries it, saving about 40 ms a run, falling back to the Node launcher when it does not (part of #3156)
---
