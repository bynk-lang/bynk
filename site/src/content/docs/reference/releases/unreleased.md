---
title: Unreleased
description: The increments merged since the latest Bynk release.
---
The increments merged since **v1.2.0**, the latest release. They ship in
the next one. Each increment's row, which names its pull request, is added here
soon after it merges.

| Change | Highlights |
|---|---|
| **#5705** | A webhook actor can name the request headers its handlers read, `envelope event: String = Header("X-GitHub-Event")`, and several handlers can share one route, chosen by those headers after the signature is verified. Experimental, behind `bynk.actor.envelope` (#918) |
| **#5712** | `bynk test --against <target> --deployed <environment>` takes answers only from the build last deployed there, so a smoke test run straight after a deploy can't pass on the version before it. Every deployed Worker now refuses, with a `412`, a request that names another build in `X-Bynk-Build` |
| **#5709** | A function in a context can call the context's agents by naming them in its `given` (`fn seatsLeft(id: String) -> Effect[Int] given Employer`), behind `[unstable] allow = ["bynk.given.agents"]` (#5698) |
| **#5708** | `bynk revert` works on a release `wrangler deploy` published by uploading a version and then deploying it, as it does for an existing Worker with no Durable Object change. It refused these with `bynk.revert.history_unplaceable`, and so did `bynk-deploy`'s automatic revert |
| **#5702** | A handler that reaches a `given` capability through two or more agent calls, or an emitting agent in another file of its context, compiles to TypeScript that passes `tsc --strict` (#5697) |
| **#5701** | `bynk deploy --secret NAME` during a gradual deployment now says the secret is part of the problem (`bynk.split.secrets`) when a handler reads it with `Secrets.get`, not only when an actor declares it |
| **#5694** | `bynk forecast` can leave out the request charge for routes that another Worker calls through a service binding, which Cloudflare doesn't bill as requests: set `service_binding = true` in `[defaults]` or on a route |
| **#5684** | `bynk forecast` works out what a project will cost on Cloudflare in a month. It reads the routes, schedules and calls from the code, and the numbers the code can't give (visits, list sizes, CPU time) from a `forecast.toml` that `--init` writes. `--scenario` tries other numbers, such as ten times the users. It reads no Cloudflare account |
| **#5682** | The sequence diagram (`bynk/sequenceModel`) shows calls it used to leave out: an agent called through a variable (`let limiter = Limiter(client)`, then `limiter.hit(1)`), `.outcome(…)` calls, a call that is a handler's last expression or a branch's value, and a consumed context called by its full dotted name |
| **#5679** | `bynk deploy` attaches the `routes` and `custom_domains` of a `[deploy.workers.<key>]` group, which it planned and then left out. The next deploy to the default environment claims them, taking a custom domain from any other Worker that holds it. A named environment (`--env staging`) claims none (#5678) |
| **#5679** | The deploy plan lists the secrets a function reads: a `Secrets.get` in a `fn … given Secrets`, the context's own or one of a commons it calls, was missing while the plan said its list was complete. A computed name in a function now warns with `bynk.secrets.computed_name` too (#5674) |
