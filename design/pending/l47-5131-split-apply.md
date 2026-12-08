---
level: patch
probes: diagnostic_coverage, explained_codes
changelog: `bynk deploy --percentage N` now starts, adjusts and resumes a gradual deployment of every Worker (upload the candidate, record it, route it, confirm it against the account), and a run that stops part-way is `bynk.split.partial`; `--promote` is still planned only
---
