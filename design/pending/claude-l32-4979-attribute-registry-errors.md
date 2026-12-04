---
level: patch
probes: explained_codes
changelog: The platform-native capability errors (`bynk.target.vendor_required`, `bynk.target.vendor_conflict`) and the two event-schema errors (`bynk.event.schema_version_mismatch`, `bynk.event.non_additive_schema_change`) now point at their own file and line (the `consumes` clause, or the event declaration) instead of being reported with no source location (#4979)
---
