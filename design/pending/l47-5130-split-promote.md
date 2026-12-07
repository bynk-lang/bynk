---
level: patch
probes: diagnostic_coverage, explained_codes
changelog: `bynk deploy --percentage` and `--promote` check every pair of versions that can meet across a service binding, and `--promote --dry-run` plans promoting an open gradual deployment (`bynk.split.none` when there is none); a real run is still refused with `bynk.split.not_yet`
---
