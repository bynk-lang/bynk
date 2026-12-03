---
level: patch
probes: explained_codes
changelog: `bynk explain` now explains the last four codes that were reported with no source file (`bynk.agent.class_removed`, `bynk.event.non_additive_schema_change`, `bynk.event.schema_version_mismatch`, `bynk.target.vendor_required`), each backed by a compiled example through an `unplaced.txt` that waives the line check for an error that really has no file and is refused once it has one (#3853)
---
