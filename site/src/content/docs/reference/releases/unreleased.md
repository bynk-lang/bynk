---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.0.0-rc.6**, the latest release. They ship in
the next one. Each increment's row is added here when it merges.

| Version | Highlights |
|---|---|
| **v1.0.0-rc.10** | A helper that only passes an effect or function on to helpers that only apply it is accepted while a connection is in scope |
| **v1.0.0-rc.9** | `bynk.option.error_discarded` on `let Ok(p) = r else { None }` now has a machine-applicable `--fix`, which rewrites it to `let Some(p) = r.ok() else { None }`, and its note shows that spelling (#5446) |
| **v1.0.0-rc.8** | `bynk doctor` shows the whole version of a tool it finds, pre-release suffix included, so a `bynk-lsp` from a release candidate reads `v1.0.0-rc.6` and no longer `v1.0.0`, which looked like the stable release (#5445) |
| **v1.0.0-rc.7** | A `bynk` installed with `cargo install bynk` now embeds the Book and the Upgrading page, so `bynk book` and `bynk upgrade-notes` work there as in the release binaries (#5450) |
