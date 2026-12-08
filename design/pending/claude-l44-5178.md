---
level: minor
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: A `Result`'s error dropped into a literal `None` (`Err(_) => None`, the `if` equivalents, or `let Ok(p) = r else { None }`) now warns with `bynk.option.error_discarded`, and `.ok()` is the deliberate form
---
