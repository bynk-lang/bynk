# 1284 — Cloudflare's Issues is switched by one key, and unset stays unset

- **Status:** Accepted (#5721)

**Context.** Cloudflare turns Issues off at a deploy whose configuration lacks `observability.issues`. Bynk writes that configuration, so switching Issues on in the dashboard lasted only until the next deploy (#5719).

**Decision.** `issues` is a boolean in `[workers.observability]` and a worker group's own table, written as `issues = { enabled = … }`. Unset writes nothing. It doesn't depend on `enabled`, because the two are separate switches at Cloudflare.

**Consequences.** A project that says nothing generates the same `wrangler.toml` as before. If Cloudflare's table gains more keys, `issues` can take a table as well as a boolean.
