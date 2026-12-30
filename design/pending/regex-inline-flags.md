---
level: patch
surface: stable-core
probes: emit_diagnostics, diagnostic_coverage, explained_codes
changelog: A flag group inside a regex pattern, such as `(?i:…)`, or a group name used twice, such as `(?<y>a)|(?<y>b)`, draws the new warning `bynk.types.regex_needs_newer_node`, because Node 22 throws when it builds the pattern. Put the flags at the start, as in `(?i)…`, and give each group its own name. A later 1.x release will refuse both ([#5735](https://github.com/bynk-lang/bynk/issues/5735))
---
