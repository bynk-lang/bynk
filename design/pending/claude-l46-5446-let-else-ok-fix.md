---
level: patch
changelog: `bynk.option.error_discarded` on `let Ok(p) = r else { None }` now has a machine-applicable `--fix`, which rewrites it to `let Some(p) = r.ok() else { None }`, and its note shows that spelling (#5446)
---
