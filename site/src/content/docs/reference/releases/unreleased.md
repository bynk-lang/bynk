---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.0.0-rc.28**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5579** | The documentation, the site and `bynk mcp` describe Bynk as stable across 1.x instead of pre-1.0 |
| **#5602** | The publishing guide says how the first-party registry ties names to GitHub: you claim your own login, or an organisation you own that has the registry's GitHub App installed. `bynk org claim --help` no longer says names are first come |
| **#5607** | An `Email` attachment reaches the recipient as its own bytes; it was delivered as base64 text, so an image or a PDF could not be opened |
