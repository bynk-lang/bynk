---
level: minor
surface: stable-core
probes: emit_diagnostics, diagnostic_coverage
changelog: A flag group inside a regex pattern, such as `(?i:…)`, and a group name used twice, such as `(?<y>a)|(?<y>b)`, are now refused with `bynk.types.regex_needs_newer_node`, which was a warning in 1.5 and 1.6 ([#5735](https://github.com/bynk-lang/bynk/issues/5735))
breaking: A regex pattern with a flag group inside it, such as `(?i:…)`, or with a group name used twice, such as `(?<y>a)|(?<y>b)`, is refused with `bynk.types.regex_needs_newer_node`. Put the flags at the start, as in `(?i)…`, which applies them to the whole pattern; to ignore case in one part only, write both cases, as in `[Ii]ssue`. Give each group its own name
soundness: A program that passes `bynk check` runs on every Node version Bynk supports, and Node 22 throws when it builds one of these patterns. 1.5 and 1.6 warned
---
