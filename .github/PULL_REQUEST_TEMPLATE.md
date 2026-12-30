## What and why

<!-- What does this change, and why? -->

<!-- "Part of #" instead, for a feature behind a gate: its issue stays open until it is stabilised. -->
Closes #

## Kind of change

- [ ] Bug fix or non-language change (`level: patch`)
- [ ] Language or tooling increment (an accepted proposal; `level: minor`)
- [ ] Docs only (no version bump)

## Checklist

- [ ] `cargo xtask ci` passes locally
- [ ] Tests and fixtures added or updated
- [ ] A feature PR adds `design/pending/<slug>.md` (no version or ADR number; see `design/pending/README.md`), and its `surface:` names every part of the 1.0 promise this touches
- [ ] Spec and book (`site/src/content/docs/book/`) updated, or this says why they are unaffected: <!-- reason -->
- [ ] For a language change: hover, completion, semantic tokens and signature help addressed, or "unchanged, because ..."
- [ ] For a new feature: the showcase project it will get (open its issue when this merges), or why there is no example: <!-- project or reason -->
- [ ] A change to what `bynk fmt` writes adds a `breaking:` note to the pending file (it turns `fmt --check` red on unchanged source), or says why not
