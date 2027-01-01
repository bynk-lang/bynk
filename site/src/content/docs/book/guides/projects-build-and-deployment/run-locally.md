---
title: "Run your project locally with `bynk dev`"
---
**Goal:** build your project and serve it on a local URL in one step — no
compile flags to remember, no `cd` into a generated directory, no Cloudflare
account.

```sh
bynk dev          # from anywhere inside the project
```

That's the whole thing. `bynk dev` finds your project root (the nearest
`bynk.toml`), compiles it to Workers, and runs
[`wrangler dev`](https://developers.cloudflare.com/workers/wrangler/) for you —
one per context, with the service bindings between them wired. Your service comes
up on `http://localhost:8787`.

> **Understand — local dev needs no provisioning.** `wrangler dev` runs in
> *local mode* (Miniflare), which simulates KV, Durable Objects, and queues
> keyed by **binding name**. The `id = "<KV_NAMESPACE_ID>"` placeholders in the
> generated `wrangler.toml` are only read when you deploy for real — local mode
> ignores them. So a KV- or agent-backed project runs locally against the
> generated config untouched; there is no namespace to create first.

## What it does

`bynk dev` collapses the manual recipe (compile → `cd` → `wrangler dev`) into
one command. In order, it:

1. **Locates the project** — walks up for `bynk.toml` and reads your `[paths]
   include`/`exclude` layout, so you can run it from any subdirectory.
2. **Pre-flights** — checks that Node and `wrangler` are usable, with
   the same report (and fix-it lines) as [`bynk
   doctor`](/reference/tooling/editor-and-tooling/doctor/). A missing tool fails here, before
   anything is built.
3. **Compiles** — the same project shape as `bynk compile <project-root>
   --target workers`, into a managed build directory (see [The build
   directory](#the-build-directory) below).
4. **Selects the workers** — every context, unless you narrow with
   `--context`; see [Multi-context projects](#multi-context-projects).
5. **Serves** — runs one `wrangler dev` per context, from inside its worker
   directory, and wires the service bindings between them.
6. **Watches** — while serving, your `.bynk` sources are watched: saving a
   file rebuilds in place and the running workers hot-reload. A rebuild that
   fails type-checking reports the errors and keeps serving the last good
   build — fix the file and save again.

`bynk` type-checks as part of compiling, so a type error stops you here with
the usual diagnostics — there is no separate `check` step to run.

## The build directory

`bynk dev` compiles into a driver-managed **`.bynk/dev/`** under your project
root — the same relationship `cargo`'s `target/` has to your source. It is
created and gitignored automatically (a `.bynk/.gitignore` containing `*` is
written on first build), so a `dev` run never dirties `git status` and you never
edit your own ignore file. Your own `bynk compile --output out` builds, if you
keep any, are left alone — `out/` stays yours.

## Multi-context projects

A project with several contexts compiles to several workers, and `bynk dev`
serves **all of them**, with the service bindings between them wired. A
cross-context call — `Payment.authorise(total)` from your orders context —
resolves against the payment worker actually running next to it:

```sh
bynk dev
```

```
bynk dev: serving 2 contexts — service bindings between them are wired.
  commerce-orders   http://localhost:8787
  commerce-payment  http://localhost:8788
```

Each context gets its own port, allocated from `--base-port` (8787 by default) in
the order listed. Every context is addressable, so you can exercise one directly
or call it through another.

> **Understand — why all of them, and not one.** A `consumes` relationship
> compiles to a Cloudflare [Service
> Binding](https://developers.cloudflare.com/workers/runtime-apis/bindings/service-bindings/),
> and a binding only resolves when the worker it points at is up too. Serving one
> context of a multi-context project would leave every cross-context call
> dangling — so "several contexts" isn't an ambiguity to resolve, it's the shape
> your architecture is meant to have.

To run fewer workers, narrow with `--context`. It's repeatable, and accepts the
context name in either form (`commerce.payment` or its worker-directory form
`commerce-payment`):

```sh
bynk dev --context commerce.payment                        # just one
bynk dev --context commerce.orders --context commerce.payment  # a chosen pair
```

A context you leave out simply isn't running: calls into it will fail, exactly as
they would if you'd stopped it.

## Passing options through to wrangler

`bynk dev` owns the flags that are its own concepts — `--context`, and the port
allocation (`--base-port`, `--inspect-port`) — and forwards everything after `--`
to `wrangler dev` verbatim, so it stays stable as wrangler evolves:

```sh
bynk dev --base-port 9000                     # move the whole allocation
bynk dev -- --var AUTH_JWT_SECRET:dev-secret  # supply a local secret
bynk dev -- --persist-to "$PWD/.local-state"  # control where local state lives
```

Ports are the one exception to the passthrough. Each worker needs a port of its
own, so `bynk dev` allocates them and `--base-port` moves the block; passing
`-- --port` yourself is an error that tells you so. (A single-context project
left on the default port is unaffected: `bynk dev -- --port 8788` still works
there, because there's nothing to allocate.)

If your service reads secrets (a `Bearer` actor's `AUTH_JWT_SECRET`, a webhook
`WEBHOOK_SECRET`, …), pass them with `-- --var KEY:VALUE` for local runs — you
don't need real Cloudflare secrets to develop.

> Local data (an agent's state, KV, D1, R2) is kept between runs, so what you
> saved is still there after you stop `bynk dev` and start it again. Each context
> keeps its own under `.bynk/dev/workers/<context>/.wrangler/state/`. For a clean
> slate, stop `bynk dev` and delete `.bynk/dev/`.
>
> A relative `--persist-to` is taken from that context's directory, not from where
> you ran the command, so give an absolute path to keep the data somewhere else.

A `D1` database runs locally too. Before a Worker serves, `bynk dev` applies
its [migrations](/reference/bynk-capabilities/#schema-migrations) with
`wrangler d1 migrations apply --local`, into the same place the server keeps
its state, including a `--persist-to` you pass. A migration file you add while
it serves is applied when you save it. One that fails is reported, and the
session keeps serving. Editing a file that has already been applied changes
nothing, because a migration runs once, by name: add a new file instead.
`bynk dev` points out such an edit only for a file it applied in the same
session; after a restart it can't tell. To run an edited migration from the
beginning, delete `.bynk/dev/`, which also deletes your local data. With `-- --remote` nothing is applied.

## A local Postgres database

`wrangler dev` does not reach Hyperdrive: a [`Postgres`
instance](/reference/bynk-capabilities/#postgres-databases-postgres)
(`capability Main = Postgres`) connects to a database of your own. Name the
environment variable that holds its connection string in `bynk.toml`, per
capability:

```toml
[dev.hyperdrive.Main]
connection_env = "MAIN_LOCAL_DATABASE_URL"
```

```sh
export MAIN_LOCAL_DATABASE_URL="postgres://postgres:postgres@localhost:5432/shop"
bynk dev
```

`bynk dev` reads the variable and sets
`CLOUDFLARE_HYPERDRIVE_LOCAL_CONNECTION_STRING_HYPERDRIVE_MAIN` (the capability's
binding, `HYPERDRIVE_<NAME>`) on that Worker's `wrangler dev`, and on nothing else.
The string is not written to `bynk.toml`, a file under the build directory, an
argument or a log. A variable `bynk.toml` names but the environment lacks stops
`bynk dev` before it serves, naming the variable and the capability. A `Postgres`
instance with no `[dev.hyperdrive]` entry is left to
`CLOUDFLARE_HYPERDRIVE_LOCAL_CONNECTION_STRING_<BINDING>` already in your
environment, and `bynk dev` warns when neither is there. Under `-- --remote` the
Worker uses the account's config and no local string applies.

## Debugging the workers (`--inspect`)

`bynk dev --inspect` serves with the V8 inspector enabled, so you can attach a
JavaScript debugger and set breakpoints **in your `.bynk` source**:

```sh
bynk dev --inspect                 # inspector on port 9229
bynk dev --inspect --inspect-port 9300
```

Each context gets its own inspector port, allocated from `--inspect-port` just as
the HTTP ports are allocated from `--base-port` — so in a two-context project the
inspectors land on 9229 and 9230, and you attach to whichever context you want to
break in. Narrow with `--context` if you'd rather debug one alone.

`--inspect-port` is honoured whether or not you pass `--inspect`. `wrangler`
always starts an inspector, so without a port of its own every session would
claim 9229 and two `bynk dev` sessions started together (two terminals, two
projects) would collide. A single context with neither flag is therefore told to
take any free port, which `wrangler` picks as it starts; `--inspect` (or several contexts) starts from 9229. If the port is
already taken, `bynk dev` says so before starting wrangler, and it does the same for a context's HTTP port (`--base-port`), so a server already answering there is never mistaken for your Worker.

It prints an inspector URL per context on start. Attach any CDP client — VS Code's built-in
JavaScript debugger, Chrome DevTools — and breakpoints set in `.bynk` bind and
pause on real requests: the compiler emits source maps (per statement
in handler bodies), and `wrangler`/esbuild composes them into the
worker bundle, so the debugger resolves the running code back to your `.bynk`
lines.

> One wrinkle: `wrangler`'s inspector requires an `Origin` header on the
> WebSocket connection. VS Code's debugger sends one automatically; a hand-rolled
> CDP client must set it (`Origin: http://localhost`), or the connection is
> rejected with `400 Bad Request`.

## See what a request did (`--trace-events`)

`bynk dev --trace-events` writes one JSON `request` event per request to stdout,
with the route, the status, how long it took, and the steps it took: the calls
to other contexts, the agent calls and the capability ops, each with the `.bynk`
line that made it.

```sh
bynk dev --trace-events
```

```json
{"event":"request","context":"shop-orders","id":"5d5e…","parent":null,"route":"POST /orders","status":201,"duration_ms":12.4,"steps":[{"kind":"call","target":"shop.payment.authorise","span":{"file":"src/shop/orders.bynk","line":23,"col":14},"start_ms":1.0,"ms":3.1,"outcome":"ok","request":"9a41…"}],"truncated":false,"fault":null}
```

A call to another context is one step, and the callee's own request is its own
event with the caller's id as its `parent`, so you can follow a request across
the Workers. It implies `--format json`, so stdout carries events only. The steps hold no
argument values, so nothing you passed to a call reaches the output. Traces are
for `bynk dev` only: a deployed Worker records nothing. See [Request
traces](/reference/tooling/bynk-cli/#request-traces) for every field.

## Inspecting your agents

While `bynk dev` is running, a second terminal can list the agent instances the
session has seen and read their stored state:

```sh
bynk dev inspect agents                  # every instance, by class and key
bynk dev inspect agents --class Cart
bynk dev inspect agent Cart u1           # one instance's state, as JSON
```

An instance is listed once a handler has addressed it in this session. Reading
one shows its stored state (the same shape that crosses the wire), its schema
version and its storage layout; a large `Map`, `Set`, `Cache` or `Log` comes a
page at a time (`--field NAME --limit N`, then `--after` the `next` cursor it
returned). It also shows the instance's last 50 committed transitions, oldest
first: which handler committed each and the cells and collection sizes before and
after. A transition an invariant refuses never commits, so it is not listed. Inspecting changes nothing: it does not run a handler, migrate a
record or write to storage.

This is for the local session only. A build for [`bynk deploy`](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/)
carries none of it, and the Worker has no inspection route there. The JSON
shapes are in the [`bynk dev inspect` reference](/reference/tooling/bynk-cli/#inspecting-agents).

## From VS Code

The [VS Code extension](/reference/tooling/vscode-bynk/) runs `bynk dev` for you.
**Bynk: Start Dev Server** serves the project in a terminal, and asks which
context to serve when there are several. A status-bar item then shows each
context's URL; click it to open one in the browser or to stop the server. The
same server is the `bynk: dev` task, so a launch configuration can start it as
its `preLaunchTask`. **Bynk: Show Worker Logs** shows what the workers print, and
an error thrown in a handler appears with its stack frames at the `.bynk` lines
(a `Ctrl`/`Cmd`-click opens them): `bynk dev` rewrites them from the compiler's
source maps, so the terminal gets them too (see
[Worker logs](/reference/tooling/bynk-cli/#worker-logs)).

A script or another tool can follow the same session with `bynk dev --format
json`, which writes one [lifecycle event](/reference/tooling/bynk-cli/#lifecycle-events) per
line: the ports each context got, and each rebuild's outcome. To wait until
every context answers before sending requests, pass `--ready-json FILE`: the file
appears, listing each context's URL, once they all do (see
[Readiness](/reference/tooling/bynk-cli/#readiness)).

## When `wrangler` isn't installed

`bynk dev` resolves `wrangler` the same way `doctor` does: a project-local
`node_modules/.bin/wrangler` wins, then a global install, then your package manager's runner (`npx`, `pnpm dlx` or
`bunx`, by the package manager bynk detects). If it can only be reached through a
runner, `bynk dev` says which — a runner *downloads* wrangler on first use, so it's a one-time pause, not a missing tool. What it downloads is one exact, tested Wrangler version (see [Installing npm packages](/reference/tooling/bynk-cli/#installing-npm-packages)); one you have installed always wins. Run [`bynk doctor
--only deploy`](/reference/tooling/editor-and-tooling/doctor/) to see exactly what you have.

## Deploying

`bynk dev` is for local development only and provisions nothing. Use [Deploy to
Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/)
to provision the required KV namespace and publish a Worker. After that first
deploy, `bynk dev -- --remote` uses the recorded namespace id for remote dev.

If you deployed to a [named environment](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#environments)
(`bynk deploy --env staging`), pass the same name so `--remote` reads the right
one — `bynk dev --env staging -- --remote`. Omit it and `--remote` reads the
default environment, same as before.

## Related

- [Target Cloudflare Workers](/book/guides/projects-build-and-deployment/cloudflare-workers/) — the two emission targets
  and the manual recipe `bynk dev` runs for you.
- [Check your environment with `bynk doctor`](/reference/tooling/editor-and-tooling/doctor/) —
  the same capability check `bynk dev` pre-flights.
- Reference: [the `bynk` driver CLI](/reference/tooling/bynk-cli/).
