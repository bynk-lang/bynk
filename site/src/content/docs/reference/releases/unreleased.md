---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.2.0**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5679** | `bynk deploy` attaches the `routes` and `custom_domains` of a `[deploy.workers.<key>]` group, which it planned and then left out. The next deploy to the default environment claims them, taking a custom domain from any other Worker that holds it. A named environment (`--env staging`) claims none (#5678) |
| **#5679** | The deploy plan lists the secrets a function reads: a `Secrets.get` in a `fn … given Secrets`, the context's own or one of a commons it calls, was missing while the plan said its list was complete. A computed name in a function now warns with `bynk.secrets.computed_name` too (#5674) |
