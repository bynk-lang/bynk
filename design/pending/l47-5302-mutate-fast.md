---
level: patch
changelog: `bynk test --mutate --mutate-fast` runs each mutant without `tsc` (its emitted TypeScript has its types stripped in process and is run with `node`) and runs again, as a normal run, each survivor, each crash and each kill by a `TypeError` or `ReferenceError`, so a survivor is never a mutant `tsc` rejects; a mutant `tsc` rejects that a case fails by an assertion or a contract is reported `killed` rather than `invalid`, and one that also loops is a `timeout` rather than `invalid`, the two differences from a default run, and `mutation.fast` counts the mutants run again (part of #5302, part of #3156)
---
