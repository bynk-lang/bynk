---
level: patch
surface: stable-core
changelog: A flag group inside a regex pattern, such as `(?i:…)`, draws the new warning `bynk.types.regex_inline_flags`, because Node 22 throws when it builds the pattern. Put the flags at the start, as in `(?i)…`. A later 1.x release will refuse the group ([#5735](https://github.com/bynk-lang/bynk/issues/5735))
---
