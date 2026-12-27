---
level: patch
surface: tooling
changelog: `bynk deploy` attaches the `routes` and `custom_domains` of a `[deploy.workers.<key>]` group, which it planned and then left out. The next deploy to the default environment claims them, taking a custom domain from any other Worker that holds it. A named environment (`--env staging`) claims none (#5678)
---

## ADR: routes-belong-to-the-default-environment
title: A worker group's routes and custom domains are the default environment's
summary: A named environment claims none, `workers.dev` stays on, and `bynk dev` ignores them

**Context.** `routes` and `custom_domains` were planned and never written to `wrangler.toml` (#5678).
Writing them raises three questions the manifest does not answer: what `--env staging` does, what
becomes of `workers.dev`, and what `wrangler dev` does with them.

**Decision.**

- **The default environment only.** The keys name no environment, Wrangler lets a named one inherit
  `routes`, and Cloudflare gives a custom domain to the Worker that claimed it last. So a named
  environment's block carries `routes = []`, and its plan says it claims none. Inbound-email
  addresses follow the same rule (#3883). A per-environment mapping can be added later without
  changing what the plain list means.
- **`workers.dev` stays on.** Wrangler turns it off by default once a Worker has a route. The
  manifest documents an unset `workers_dev` as on, so the file says `workers_dev = true`.
- **`bynk dev` serves without them.** `wrangler dev` presents each request under the first route's
  host, so a handler would see production's domain instead of `localhost`.

**Consequences.** A project that already lists a domain has it attached by its next deploy, and
in CI Wrangler replaces another Worker's claim or a DNS record without asking. Emptying the list
detaches nothing, because Wrangler makes no call when it has no route to publish.
