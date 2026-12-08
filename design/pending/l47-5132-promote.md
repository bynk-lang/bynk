---
level: patch
probes: diagnostic_coverage, explained_codes
changelog: `bynk deploy --promote` now promotes every open gradual deployment (the candidate becomes each Worker's only version, in dependency order, with its record moved in one write; a promotion whose record was lost is recorded by a re-run), and `bynk.split.not_yet` is gone
---
