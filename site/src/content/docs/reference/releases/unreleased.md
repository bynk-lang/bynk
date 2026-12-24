---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.0.0**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5619** | Inbound email (#3328) is behind the experimental gate `bynk.email`, as its documentation already said it was experimental: a `from email` service and the `bynk.cloudflare` types it uses need `"bynk.email"` in `[unstable] allow` |
| **#5618** | **An invalid `bynk.toml` no longer empties `bynk.lock`** (#5616). Any command that resolves dependencies, `bynk check` included, read a manifest it could not parse as one with no dependencies and rewrote the lock without its pins, registry keys and npm approvals. The lock is now left alone, and `bynk fetch`, `update` and `add` report the problem and exit non-zero, where `fetch` and `update` exited 0. The same goes for a path dependency whose `bynk.toml` is missing or invalid. `bynk deps` also reports an invalid dependency table instead of listing nothing. |
| **#5618** | **`bynk add` without a range takes the latest release, not a newer pre-release** (#5610). It now agrees with `bynk search`; a pre-release is taken only when the package has no release, or when you name one. A project that already ran `bynk add` may hold a range such as `^2.0.0-beta.1` in `bynk.toml`: change it by hand if you did not want the pre-release. |
| **#5618** | **A system test builds when an agent handler is `given` a capability whose provider calls an agent** (#5601). The generated TypeScript did not type-check, so no `as system` case in that context could run. Deployed code was not affected. |
| **#5618** | **`bynk check --int-overflow` and `--unsafe-html` print no listing when the check fails** (#5595). They printed what they had found so far, which could read as "none in this build" for a project the check had not finished looking at. The errors go to stderr and the exit code is non-zero, as before. |
