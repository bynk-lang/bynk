---
title: Testing against a running system
---
**Goal:** run the `system` suites you already have against a real runtime,
first a local `bynk dev` and then a preview deployment, without changing a
case.

In process, a `system` suite stands each context up as the Worker it deploys
as and crosses the real serialisation edge. What it can't show is the
platform itself: the real Workers runtime, real Durable Objects, real
bindings. `bynk test --against` sends the same cases' requests to Workers
that are actually running.

## 1. Against a local `bynk dev`

```sh
bynk test --against dev
```

The runner builds the project, starts a local [`bynk dev`](/reference/tooling/bynk-cli/#bynk-dev)
for the run, waits for it, sends each `system` case's requests to it, and stops
it. Unit and `integration` suites still run in process. Nothing reaches
Cloudflare: `bynk dev` runs `wrangler dev` locally.

A case's [`env`](/reference/testing/#env) is applied to the Workers, so
cases with different `env` maps run against separate `bynk dev` sessions, one
after another. See
[Running against `bynk dev`](/reference/tooling/bynk-cli/#running-against-bynk-dev).

## 2. Against a preview deployment

Name the deployment under `[test.targets]` in `bynk.toml`:

```toml
[test.targets.preview]
url.shop-orders = "https://shop-orders-preview.example.workers.dev"
secrets = ["AUTH_JWT_SECRET"]
vars = { PAYMENTS_PROCESSOR = "fake" }
```

Then run against it, with each listed secret in the environment:

```sh
AUTH_JWT_SECRET=… bynk test --against preview
```

The runner prints the target and each Worker's URL before the first request.
Three guards keep a run off production:

- `--against` takes only `dev` or a name from `[test.targets]`, never a URL;
- a target marked `production = true` is refused;
- a case's `env` must agree with the target's `vars`, so a suite written for a
  fake payment processor can't run against one wired to the real one.

If you have just deployed, add `--deployed <environment>`. For some seconds after
a deploy a few requests still reach the version before it, so a plain run can pass
on the old version. With the flag, only the build `bynk deploy` recorded in
`bynk.deploy.lock` may answer:

```sh
bynk deploy --env staging
AUTH_JWT_SECRET=… bynk test --against preview --deployed staging
```

See [Right after a deploy](/reference/tooling/bynk-cli/#right-after-a-deploy) for
what it does with a write, and what it can't tell apart.

See [`[test.targets]`](/reference/tooling/manifest/#test) and
[Running against a deployment](/reference/tooling/bynk-cli/#running-against-a-deployment).

## 3. Write cases that hold on a real system

A real system differs from the in-process harness in three ways. Each has a
tool.

**State persists.** A deployment keeps what earlier runs wrote. Key what a case
creates by [`run.id`](/reference/testing/#run-id), fresh for each
`--against` run and `"local"` in process:

```bynk,fragment
case "a new order is accepted" {
  let r <- api.POST("/orders/:id", "order-\(run.id)") by Visitor
  expect r is Ok(true)
}
```

**Writes land a moment later.** A failing `expect` is retried, replaying the
safe reads before it, until it holds or `--settle` expires (default `5s`, for
each retried stretch rather than the whole case). A `POST` is never replayed,
and an `expect` after a `let … else` isn't retried. Each case's retry count is reported, so an ordering
bug shows up as retries rather than hiding behind a pass. See
[Waiting for a real system](/reference/tooling/bynk-cli/#waiting-for-a-real-system).

**The clock is real.** The Workers read wall-clock time, which the runner
can't move: `advance Clock` is refused, and an `expect` comparing an `Instant`
built from a constant draws a `bynk.test.remote_clock_dependent` warning.
Compare instants the run produced (`expires > created`) instead of absolute
ones.

## 4. Smoke-test every route

Before you write a case, check that every route answers at all:

```sh
bynk test --smoke --against dev
```

`--smoke` writes a `system` suite from your `from http` services and runs it
instead of yours. Each route is called with arguments
[`Val`](/reference/testing/#val) fabricates, and must not answer a 5xx or
a body that doesn't decode as its declared type. A route with a JSON body must
reject a malformed one, and a route behind an actor must refuse a call with no
credential.

A route `Val` can't fill, such as one whose path parameter is a
`String where Matches(…)` with no `@example`, is skipped and named. Give the
type an [`@example`](/reference/testing/#val-example) and the route is run. `bynk test --smoke --print`
prints the suites, so you can copy one into `tests/` and finish it by hand.
Against a named target only `GET` routes are called, unless you pass
`--smoke-unsafe`. See
[Smoke-testing every route](/reference/tooling/bynk-cli/#smoke-testing-every-route).

A smoke shows that each route answers as declared. It can't tell you what the
answer should be, or what a sequence of requests does: that is what your own
cases are for.

## 5. What can't run remotely

A deployment answers only on its public `http` routes. A case that moves the
clock, addresses an `on call` service, delivers a queue message, runs a cron
handler, or fetches an asset is refused with a `bynk.test.remote_unsupported_*`
diagnostic. Add `--skip-unsupported` to skip such cases instead; each is named,
with the reason, and counted as skipped. A case that reads a participant's
database with [`D1.peek`](/book/guides/testing/check-what-the-app-stored/) is
refused the same way (`bynk.test.remote_unsupported_peek`), and skipped under
`--skip-unsupported`: a deployment has no in-process database to read. So is a case that signs in to a
route an `Oidc` actor guards (`bynk.test.remote_unsupported_oidc`): the target fetches its own JWKS from
the identity provider, and the driver, which mints the token, cannot answer that fetch.

The in-process run stays the gate: it is deterministic, fast, and checks
everything. Run against a real system to catch what only the platform can
show.
