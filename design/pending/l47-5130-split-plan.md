---
level: patch
probes: diagnostic_coverage, explained_codes
changelog: `bynk deploy --percentage N --dry-run` plans a gradual deployment (every `bynk.split.*` check and what each Worker would do, in the plan's `splits`, `refusals` and `warnings`); a real run is refused with `bynk.split.not_yet` until it can be applied
---
