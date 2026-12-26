---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.1.0**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5673** | A `from tail` service in a `[deploy.workers]` group is deployed with its handler; the group's Worker had no `tail()` export, so it received nothing. A `system` suite over a group with a `from cron` service type-checks again (#3517) |
| **#5673** | A `from tail` handler reads the stack of each exception, as `TraceException.stack`; Cloudflare maps a handler's own frame to its `.bynk` line when the producer's source maps are uploaded, as `bynk deploy` does by default (#3517) |
| **#5672** | `String` gains `nfc()`, `nfd()`, `nfkc()` and `nfkd()`, the Unicode normalisation forms, so text that looks the same can be compared. Experimental, behind `bynk.String.normalise` (#5488) |
| **#5642** | `bynk check --int-overflow` follows a local `let` and a division by a positive number, so it no longer lists a product that one of them keeps in range (#5596) |
| **#5639** | Registry admission returns a package's `description`, `license` and `repository` as its manifest gives them, so a registry can show them (#5638) |
| **#5633** | A package that needs an experimental feature gives one error for each feature, at its entry in your own `bynk.toml`, where it gave one for each use in the package's source. `bynk add` and `bynk publish` name the experimental features a package lists (#5632) |
| **#5628** | The macOS release binaries are built on Linux and checked on a Mac before they are published; the oldest macOS versions they run on are unchanged |
| **#5627** | CI asks every new feature for a gate. `design/surface.txt` lists the public names, and a pull request that adds one without a gate says why in `ungated:`, or names the gate it promotes in `stabilises:` (#5626) |
| **#5623** | The types that only an experimental standard-library item uses, such as `R2Object` for `R2`, need that item's `[unstable] allow` entry, as the documentation already said, and the editor marks them experimental (#5621). An entry for a feature that has since been stabilised or removed warns and no longer fails |
