---
level: patch
surface: tooling, experimental
changelog: `TraceEvent.commit` is given on Cloudflare (#5767). It was always `None` there, because Cloudflare gives a Tail Worker a version's id and not its message. A Worker now logs `built from commit <hash>` in a run that faults or answers `500`, and the commit is read from that line
---

## ADR: a-worker-logs-its-commit-beside-a-fault
title: A Worker logs the commit it was built from beside a fault
summary: How a Tail Worker learns the commit, now that the version's message is known not to reach it

**Context.** ADR `a-version-names-its-commit` read `TraceEvent.commit` from the version's message. On Cloudflare a Tail Worker's `scriptVersion` has the version's `id` alone: `tag` and `message` were undefined on a real account, though both are stored on the version. So `commit` was always `None`.

**Decision.** `bynk deploy` and a split also record the commit in the version's facts (`BYNK_DEPLOY_FACTS`). The runtime reads it from the importable `env` once in an isolate, and logs `built from commit <hash>` where an entry point reports a fault to the platform and where a handler answers `500`, at most once in a run. `TraceEvent.commit` is that line's hash, and the line is left out of `TraceEvent.logs`.

Two others were turned down. The diagnostics channel is made for this, but needs `nodejs_compat`, and Bynk builds with `nodejs_als` alone. Looking the version up through Cloudflare's API needs a token in every Tail Worker.

**Consequences.** A run that Cloudflare stops at a CPU or memory limit logs no line, so it has no commit, and neither has a run that went well. A deploy with the user's own `-- --message` has one now. A Worker deployed before this must be deployed again.
