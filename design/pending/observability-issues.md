---
level: patch
surface: tooling
changelog: `[workers.observability]` takes `issues = true`, which keeps [Cloudflare's Issues](https://developers.cloudflare.com/workers/observability/issues/) on for the project's Workers, and a worker group can override it (#5719). Before, switching Issues on in the dashboard lasted only until the next `bynk deploy`
---

## ADR: issues-setting-is-passed-through
title: Cloudflare's Issues is switched by one key, and unset stays unset
summary: How `[workers.observability] issues` maps to Wrangler's setting, and why Bynk doesn't turn it on

**Context.** Cloudflare turns Issues off at a deploy whose configuration lacks `observability.issues`. Bynk writes that configuration, so switching Issues on in the dashboard lasted only until the next deploy (#5719).

**Decision.** `issues` is a boolean in `[workers.observability]` and a worker group's own table, written as `issues = { enabled = … }`. Unset writes nothing. It doesn't depend on `enabled`, because the two are separate switches at Cloudflare.

**Consequences.** A project that says nothing generates the same `wrangler.toml` as before. If Cloudflare's table gains more keys, `issues` can take a table as well as a boolean.
