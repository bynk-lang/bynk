---
level: minor
surface: tooling
probes: env_protocol_literals
changelog: `bynk test --against <target> --deployed <environment>` takes answers only from the build last deployed there, so a smoke test run straight after a deploy can't pass on the version before it. Every deployed Worker now refuses, with a `412`, a request that names another build in `X-Bynk-Build`
---

## ADR: requests-may-name-a-build
title: A request may name the build that must answer it
summary: How a run against a fresh deploy avoids judging the version before it

**Context.** For a while after a deploy, Cloudflare still sends some requests to the version before
it. Measured on a live account, 8 to 38% of requests in the first 9 to 14 seconds reached the older
version, and the last such answer came 39 seconds after the deploy. A smoke test run straight after
a deploy retries a failing expectation, so one answer from the older version turned a broken release
green (bynk-deploy #79). An answer does not say which version gave it, and Cloudflare's
version-override header made no difference to the measurement.

**Decision.** A request may carry `X-Bynk-Build: <id>`, the build id `bynk deploy` already records on
each version and in `bynk.deploy.lock`. The Worker's outermost `fetch` serves it only if it is that
build, and repeats the header on the answer. Any other build answers `412`, marked
`X-Bynk-Build-Refused: 1`, before a handler runs. The refusal does not reveal the running build.
Without the header, or on a version that records no build, nothing changes. `bynk test --deployed
<environment>` sends it and waits, up to two minutes in all for each Worker, until the right build
answers. It repeats a write only when no handler ran: after a refusal, or after Cloudflare's own error page (1042 or 1104) for an address whose Worker it can't find yet, which a new Worker's gives now and then for up to two minutes. In a Worker group only
the group's entry checks, since a member's response must reach its dispatcher unchanged.

Alternatives considered: waiting a fixed time after a deploy, which is a guess that makes every
deploy slower and still fails when the platform is slower; requiring several passes in a row, which
only lowers the odds; and a separate address that reports the running version, which says nothing
about where the next request goes.

**Consequences.** Every deployed Worker gains a small runtime module and one header lookup a request.
A deploy from a `bynk` without this can't refuse, so its answers are only unconfirmed: reads are sent
again, and a write that gets one fails the case. The id covers the project's `.bynk` sources and the
`bynk` version, so deploys that differ only in a secret, a variable or a TypeScript binding can't be
told apart. An id made from here on starts with `w`, which tells it from one whose Worker has no
check: `--deployed` takes any answer from such a Worker, since this `bynk` did not deploy it, and says
so. A Worker reached through a service binding is not checked.
