---
title: "CLI (`bynk` driver)"
---
The **`bynk`** driver is the developer front-end — it **links the compiler
pipeline in-process** and orchestrates the Node toolchain. A fresh
`cargo install bynk` is self-contained: it compiles, checks, formats and tests
with nothing else installed. This page is the argument and exit-code reference
for its subcommands.

The everyday commands — [`bynk check`](#bynk-check), [`bynk compile`](#bynk-compile), [`bynk build`](#bynk-build),
[`bynk fmt`](#bynk-fmt), and [`bynk test`](#bynk-test) — are the compiler's own
commands, run in-process: there is no separate compiler binary.

## Build progress

`bynk build`, `bynk dev` and `bynk deploy` print a line as each context compiles,
dependencies first, when stderr is a terminal:

```text
 Compiling shop.billing
  Finished shop.billing
 Compiling shop.orders
  Finished shop.orders
```

A context with errors prints `Compiling` and no `Finished`; its diagnostics
follow. `--quiet` (`-q`, accepted before or after the command) turns the lines
off. They are never printed when stderr is a pipe or a file, so a script or CI
log sees the same output as before. `bynk dev` reports its first build only: a
rebuild while watching stays quiet. `bynk check` and `bynk compile` print no
progress.

## Colour

`--color WHEN` (or `--colour WHEN`, accepted before or after the command) says
when `bynk` colours its output:

| `WHEN` | Colour |
| ------ | ------ |
| `auto` (default) | When the stream is a terminal and `NO_COLOR` is unset or empty. `FORCE_COLOR` or `CLICOLOR_FORCE`, set to anything but empty or `0`, colours it without a terminal (for `less -R` or a CI log that renders ANSI); `NO_COLOR` wins over both. |
| `always` | Always, into a pipe or a file too, whatever the environment says. |
| `never` | Never, whatever the environment says. |

Each colour has one meaning: **blue** for information, **green** for success,
**red** for an error or a failure, **amber** for a warning, and **bold** for a
heading. What is coloured:

- `bynk test`: a passing case's ✓ green, a failing case red, suite headings
  bold, and the closing tally.
- `--coverage`: each file's bar and percentage green from 80%, amber from 50%
  and red below, with its uncovered lines red.
- `--mutate`: each mutant's progress line by its outcome (killed or timed out
  green, survived red, not covered by any suite amber, invalid blue), and in the
  report the counts, the `SURVIVED` and `NO SUITE` labels, and the score, banded
  as coverage is.
- `bynk revert`: each Worker's heading bold, each check's `ok` green or
  `refused` red, and the verdict.
- The `error:`, `warning:` and `note:` label of a message on stderr, such as
  `bynk test: warning: no tests found`, and its coded form, `error[…]:`. Each
  message of the driver's own carries one after the name of who is speaking:
  `error:` when the command then fails (`bynk: error: not inside a Bynk
  project …`), `warning:` when it carries on in a degraded state, and `note:`
  when the message asks you to act. Progress and information carry none.
- `bynk doctor`'s marks, rich diagnostics, the
  [build progress](#build-progress) lines, and `--help`.

Machine-readable output (`--format json` and `ndjson`, and `bynk check`'s and
`bynk doctor`'s `--format short`) is never coloured. Under `auto` nothing
written to a pipe or a file is coloured either, so a script reading
`bynk revert`'s plan sees plain text. The choice is passed on to the `wrangler`
that `bynk dev` and `bynk tail` start, as `NO_COLOR=1` under `never` and
`FORCE_COLOR=1` under `always`.

## Installing npm packages

A generated build can depend on npm packages: `postal-mime` for inbound email,
`postgres` or `mysql2` for a database, `html-rewriter-wasm` for testing a
rewriter that `uses bynk.html.rewriter`, an approved adapter's own. `bynk test`,
`bynk dev` and `bynk deploy` install them into the directory they generate
(`out`, `.bynk/dev`, `.bynk/deploy`), before wrangler runs, and only when a listed
package is missing. A warm re-run installs nothing and needs no network. Lifecycle
scripts are always off.

The package manager is the one you already use. The first match wins:

1. `BYNK_PACKAGE_MANAGER`, then [`[build] package_manager`](/reference/tooling/manifest/#build)
   in `bynk.toml` (`npm`, `pnpm`, `bun` or `yarn`).
2. The `packageManager` field of the project root's `package.json`.
3. A lockfile at the project root: `pnpm-lock.yaml`, `bun.lock` or `bun.lockb`,
   `yarn.lock`, `package-lock.json`.
4. `npm_config_user_agent`, set when bynk runs under `pnpm exec`, `npx`, `bunx` or
   `yarn`.
5. The first of `npm`, `pnpm` and `bun` on `PATH`.

| Tool | Command |
| --- | --- |
| npm | `npm install --no-audit --no-fund --ignore-scripts` |
| pnpm | `pnpm install --ignore-scripts --ignore-workspace` |
| bun | `bun install --ignore-scripts` |
| Yarn | `yarn install --ignore-scripts --non-interactive` (Yarn classic only; Yarn Berry is refused, because its Plug'n'Play layout leaves no `node_modules`) |

The same detection chooses the tool for bynk's *own* tools (`tsc`, `tsx` and
`wrangler`). When one is not installed, bynk fetches it with the detected tool's
runner, and `bynk doctor` and the error messages give that tool's install
command, not `npx` and `npm install -g`:

| Tool | Runs a package's binary | Installs globally | Adds to the project |
| --- | --- | --- | --- |
| npm | `npx --yes -p <pkg> <bin>` | `npm install -g <pkg>` | `npm install --save-dev <pkg>` |
| pnpm | `pnpm dlx --package <pkg> <bin>` | `pnpm add -g <pkg>` | `pnpm add -D <pkg>` |
| bun | `bunx --package <pkg> <bin>` | `bun add -g <pkg>` | `bun add -d <pkg>` |
| Yarn classic | none: `npx` if it is on `PATH` | `yarn global add <pkg>` | `yarn add -D <pkg>` |

The `wrangler` that bynk fetches this way is one exact, tested version
(`wrangler@4.177.0` in this release), not "the newest 4.x", so a Wrangler release that is
broken or half-published cannot reach a first `bynk dev` or `bynk deploy`. A new
Wrangler arrives as a bynk release that bumps the pin. A Wrangler you have installed
(in the project, or globally) is yours: it runs instead of the pin, whatever its
version, and `bynk doctor` only checks it against the minimum this release supports.

Yarn classic has no runner, so a Yarn project falls back to `npx` when it is on
`PATH`, and otherwise gets the install command alone. A detected tool that is not
installed falls back to `npx` the same way. With nothing detected, bynk uses npm,
as it always has.

The generated directory has no lockfile to respect: whichever tool installs writes
its own there, in a directory bynk regenerates. [`bynk.lock`](/book/guides/projects-build-and-deployment/layout/)
stays the source of truth, and an adapter's npm packages must still be approved
with `bynk approve` before anything installs them. [`bynk doctor`](#bynk-doctor)
reports which package manager it detected and which rule chose it.

`bynk test`, `bynk dev` and `bynk deploy` take `--no-install` (or `BYNK_NO_INSTALL=1`, for CI),
for projects that provision `node_modules` themselves. A missing package then
stops the build before wrangler, naming the detected command, for example
`pnpm install --ignore-scripts --ignore-workspace`, and the directory to run it
in. `--dry-run` never installs: it reports what it would install, and with which
tool. A failed install stops with the tool's error, the command and the
directory, so it can be run by hand.

## Wrangler telemetry

`bynk dev`, `bynk deploy` and the other commands that run Wrangler leave its own
settings as they are, so Wrangler may report anonymous usage data to Cloudflare as it
does when you run it yourself. To turn that off for them, set
`WRANGLER_SEND_METRICS=false` in the environment (or `send_metrics = false` in a
Wrangler configuration); Wrangler reads it in the process Bynk starts, which inherits
it. Bynk's own test suite sets the variable for every Wrangler it starts.

## Exit codes and diagnostics

A diagnostic's **severity** decides whether it fails a build. An **`Error`**
rejects the program: `bynk compile` and `bynk check` exit non-zero and produce no
output. A **`Warning`** is surfaced but does **not** fail the build: these commands
still **succeed (exit 0)** and emit their output, with warnings reported alongside.
The build-failure gate counts error-severity diagnostics only. See the normative
rule in the [specification](/reference/spec/diagnostics/) and the
[diagnostic index](/reference/diagnostics/) (warning-severity codes are
marked *(warning)*).

```text
bynk <command> [options]
```

| Command | What it does |
|---|---|
| [`bynk doctor`](#bynk-doctor) | Check whether your machine is ready to compile, test, and deploy. |
| [`bynk new`](#bynk-new) | Scaffold a new, runnable project. |
| [`bynk dev`](#bynk-dev) | Build the project and serve it locally with `wrangler dev`. |
| [`bynk deploy`](#bynk-deploy) | Provision each context's Cloudflare resources and deploy every Worker, in dependency order. |
| [`bynk check`](#bynk-check) | Type-check a file or project without writing compiled output. |
| [`bynk build`](#bynk-build) | Build a project into its output directory with the settings in `bynk.toml`'s `[build]`; no flags needed. |
| [`bynk compile`](#bynk-compile) | Compile a project to TypeScript in a directory, optionally from unsaved editor buffers. |
| [`bynk client`](#bynk-client) | Write a typed TypeScript client for the project's `from http` services (experimental). |
| [`bynk openapi`](#bynk-openapi) | Write an OpenAPI 3.1 document for the project's `from http` services. |
| [`bynk faults`](#bynk-faults) | List the faults of the project's deployed Workers, from its copy of Bynk Faults (experimental). |
| [`bynk forecast`](#bynk-forecast) | Forecast what the project will cost on Cloudflare in a month. |
| [`bynk token`](#bynk-token) | Mint a credential for the project's own `Bearer` actor, to call a guarded route by hand. |
| [`bynk fmt`](#bynk-fmt) | Format `.bynk` source files in place. |
| [`bynk test`](#bynk-test) | Discover and run a project's tests. |
| [`bynk fetch`](#bynk-fetch) | Resolve the project's dependencies, fetch git ones into the store, and write `bynk.lock`. |
| [`bynk approve`](#bynk-approve) | Approve the npm packages dependencies' adapters bring into the build. |
| [`bynk update`](#bynk-update) | Re-resolve git dependencies' revisions and rewrite `bynk.lock`. |
| [`bynk revert`](#bynk-revert) | Make a Worker's previous deployment live again without a rebuild, after checking what makes that unsafe. |
| [`bynk migrate`](#bynk-migrate) | Show where each agent class's stored state stands, and sweep deployed instances so old `migrate` steps can retire. |
| [`bynk add`](#bynk-add) | Add a registry dependency to `bynk.toml`, then resolve and lock it. |
| [`bynk search`](#bynk-search) | Look a package up on its registry: every version, and the newest usable one. |
| [`bynk deps`](#bynk-deps) | List the project's dependencies and what `bynk.lock` resolved each to. |
| [`bynk publish`](#bynk-publish) | Check, pack and upload the package to its registry's publish API. |
| [`bynk yank`](#bynk-yank) | Yank (or un-yank) a published version through its registry's API. |
| [`bynk login`](#bynk-login) | Sign in to a registry's accounts with GitHub. |
| [`bynk logout`](#bynk-logout) | Sign out of a registry's accounts. |
| [`bynk org`](#bynk-org) | Claim and block an organisation, manage its members, and mint and revoke its publish tokens. |
| [`bynk registry`](#bynk-registry) | Build and maintain a package registry in a directory, and serve it with a publish API. |
| [`bynk explain`](#bynk-explain) | Explain a diagnostic code — what the rule is, why it exists, how to fix it. |
| [`bynk book`](#bynk-book) | Print the Bynk Book as this toolchain documents it. |
| [`bynk upgrade-notes`](#bynk-upgrade-notes) | Print the Upgrading entries since a version. |
| [`bynk mcp`](#bynk-mcp) | Serve the toolchain's read-only answers to an AI agent over the Model Context Protocol (stdio). |

---

## `bynk new`

Scaffold a new project: a complete, runnable single-context HTTP service you can
serve immediately with [`bynk dev`](#bynk-dev). See the guide [Start a new
project](/book/guides/projects-build-and-deployment/start-a-project/) for a worked
walkthrough.

```text
bynk new <PATH> [--name NAME]
```

| Argument | Default | Meaning |
|---|---|---|
| `PATH` | *(required)* | Directory to create for the new project (e.g. `hello` or `./hello`). Parent directories are created. |
| `--name NAME` | `PATH`'s final component | Project name / context identifier. Must be a legal Bynk identifier (a letter followed by letters, digits, or underscores — no dashes or dots). |

**What it writes**

```text
<PATH>/
├── bynk.toml            # [project] name/version + optional [paths] include/exclude
├── .gitignore           # /out, /.bynk, .wrangler/, node_modules/
├── .gitattributes       # *.bynk text eol=lf
├── src/
│   └── <name>.bynk      # context <name> — a GET "/" HTTP service
└── tests/
    └── <name>.test.bynk # one case that drives that route and checks its answer
```

**Behaviour** — `bynk new` is pure, offline file-writing: it shells nothing,
compiles nothing, and reads no network, so it works before Node or
`wrangler` are installed.

1. Derive the project name from `PATH`'s final component (or `--name`) and
   validate it as a legal Bynk identifier — both `[project] name` and the
   starter's context use it.
2. Refuse to clobber: if the target exists and is non-empty, fail before writing
   anything. An empty directory is fine; VCS/OS cruft (`.git`, `.gitignore`,
   `.gitattributes`, `.DS_Store`, …) doesn't count as non-empty.
3. Write the scaffold and print next steps (`cd <path>`, then `bynk test` and
   `bynk dev`). `bynk test` passes on the project as generated.

**Exit code** — `0` on a written scaffold. A non-empty target or a name that
isn't a legal identifier exits non-zero, **touching nothing**.

**Notes**

- `bynk new` never overwrites a file it didn't create, and never runs `git init`
  or writes outside the project — the scaffold drops cleanly into an existing
  repository.
- The `.gitignore` covers only `/.bynk`, the build directory
  [`bynk dev`](#bynk-dev) writes (compiled workers and local wrangler state).
- The `.gitattributes` keeps `.bynk` files LF on every platform, the line
  ending [`bynk fmt`](#bynk-fmt) writes. Neither file is written over one that
  already exists.

---

## `bynk dev`

Build the project and serve it locally — one step in place of the manual
`bynk compile` + `cd` + `wrangler dev` recipe. See the guide [Run your project
locally](/book/guides/projects-build-and-deployment/run-locally/) for a worked
walkthrough.

```text
bynk dev [PATH] [--context NAME]... [--base-port N] [--inspect] [--inspect-port N] [--env NAME] [--local-worker NAME]... [--format human|json] [--log-events] [--trace-events] [--rewrite-frames] [--ready-json FILE] [--no-install] [-- <wrangler args>]
bynk dev inspect agents|agent …   # read a running session; see Inspecting agents
```

`bynk dev` serves one project, so it refuses to run at a
[workspace root](/book/guides/projects-build-and-deployment/layout/#workspaces):
run it inside a member.

| Argument | Default | Meaning |
|---|---|---|
| `PATH` | `.` | A directory inside the project. The root is found by walking up for `bynk.toml`. |
| `--context NAME` | every context | Which context to serve. **Repeatable**; omit to serve them all with their service bindings wired. Accepts the dotted name (`a.b`) or its worker-directory form (`a-b`). A member of a [`[deploy.workers.<key>]`](/reference/tooling/manifest/#worker-groups) group serves the whole group, which is one Worker on one port, and the command says so; the group's key is accepted too. |
| `--base-port N` | `8787` | First port of the per-context allocation: context *i* is served on `N + i`, in the order listed. |
| `--inspect` | off | Serve with the V8 inspector enabled (`wrangler dev --inspector-port`) so a JavaScript debugger can attach. Breakpoints set in `.bynk` sources resolve through the emitted source maps, composed into the worker bundle. Prints an inspector URL per context on start. |
| `--inspect-port N` | `9229` under `--inspect` or with several contexts; a free port otherwise | First inspector port, allocated per context exactly as `--base-port` is, and always honoured, for a single context too. wrangler always starts an inspector, so left on its default every session would race for 9229. Several contexts, or `--inspect`, start from 9229 unless you pass a port; a single context without `--inspect` is given a free port, so sessions started together do not collide. A port something already holds is reported by `bynk dev` before wrangler starts. A range that overlaps the `--base-port` range is an error. |
| `--no-install` | off | Do not install the build's npm packages; stop, naming the detected install command, when one is missing. Also `BYNK_NO_INSTALL=1`. See [Installing npm packages](#installing-npm-packages). |
| `--env NAME` | `default` | The environment whose `[env.<name>.vars]` values the project's [`env(…)` constants](/reference/constants/#values-that-differ-per-environment) take for the build `dev` runs, so a local run can use staging's values. With `-- --remote`, it also selects which `bynk.deploy.lock` section the remote resource ids are read from. |
| `--local-worker NAME` | none | A Worker outside the project, named by a [`Service` instance](/book/guides/effects-and-capabilities/call-a-foreign-worker/) (`@worker("NAME")`), to reach in your own locally running `wrangler dev` of it instead of the stand-in `bynk dev` binds by default. **Repeatable.** A name no served context binds is warned about. |
| `--format human\|json` | `human` | `human` is the readable stream on stderr. `json` adds one JSON lifecycle event per line on stdout (see [Lifecycle events](#lifecycle-events)), and moves `wrangler dev`'s own stdout to stderr so stdout carries only events. |
| `--log-events` | off | With `--format json`, also write each line a worker prints as a `log` event (see [Worker logs](#worker-logs)). |
| `--trace-events` | off | Write one `request` event per request a worker serves: its route, status, duration and the steps it took (see [Request traces](#request-traces)). Implies `--format json` and `--rewrite-frames`. |
| `--rewrite-frames` | off | Rewrite stack frames to `.bynk` locations even on a terminal (see [Worker logs](#worker-logs)). Implied by `--log-events` and `--trace-events`. |
| `--ready-json FILE` | none | Once every served context answers an HTTP probe, write `{ "<worker>": "<url>" }` to `FILE` (see [Readiness](#readiness)). A stale `FILE` is removed at start, and `FILE` is removed when the session stops. |
| `-- <wrangler args>` | — | Everything after `--` is forwarded to `wrangler dev` verbatim (e.g. `-- --var K:V`). Ports are the driver's to allocate: passing `-- --port` or `-- --inspector-port` against an allocation is an error naming the flag that owns it. A single context with no `--inspect` or `--inspect-port` leaves `-- --inspector-port N` yours. |

**Behaviour**

1. Locate the project root and read `[paths] include`.
2. Pre-flight the `deploy` capability (Node, `wrangler`) exactly as
   [`doctor`](#bynk-doctor) does; a missing required tool fails here, before any
   build, with doctor's remedy text.
3. Compile to the managed **`.bynk/dev/`** build directory (gitignored
   automatically; the `workers/` tree is cleared when a session starts, except
   the local data wrangler keeps in it).
4. Select the workers: every context, or the `--context` subset. An unknown
   name fails and lists the available contexts.
5. Run **one `wrangler dev` per context**, each from inside its own worker
   directory, in local mode (Miniflare) — **no namespace provisioning is
   needed**. Each is served from `wrangler.dev.toml`, a copy of its generated
   `wrangler.toml` with the development bindings applied, replaced whole after
   each build so it never carries the deploy's names. The processes discover each
   other through wrangler's dev registry and wire the generated `[[services]]`
   bindings between themselves, so a cross-context call resolves locally.
   A context that binds a Worker outside the project (a `Service` instance)
   gets a local stand-in for it in its own `wrangler dev`, passed as a second
   `-c` config and written under `.bynk/dev/stand-ins/`. It runs as
   `bynk-stand-in-<context>-<worker>`, so it never answers another local
   session's binding to the real Worker, and the context's `wrangler.dev.toml`
   binds the stand-in in place of the real Worker. It
   answers every request with `503` and a body naming itself, and is listed on
   start.
   `--local-worker NAME` drops it, so the dev registry connects the binding to
   your own `wrangler dev` of that Worker. `-- --remote` runs no stand-ins, and
   a `-- -c`/`--config` while stand-ins run is an error.
   When `wrangler` resolves through a runner (`npx`, `pnpm dlx` or `bunx`) and
   several contexts are served, it is installed once (for npm,
   `npx --yes wrangler@4.177.0 --version`) before they start, so their first-run
   installs do not race in the runner's cache.
6. Watch the `.bynk` sources; a save rebuilds in place and the affected workers
   hot-reload. Any worker exiting stops the rest — a survivor's bindings would
   point at a context that is gone. So does a SIGINT or SIGTERM sent to `bynk
   dev` itself (on Linux and macOS): it stops every `wrangler` and the `workerd`
   processes they started before it exits, so a CI step or test harness that
   stops it with `kill` leaves no server holding a port. A second Ctrl-C while
   they are stopping exits at once.

**Exit code** — On a successful hand-off, `bynk dev` exits with the exit code of
the first `wrangler` to stop (a clean Ctrl-C stop is a `0`). Stopped by a
SIGTERM, it exits `143`. A pre-flight or build failure exits non-zero before
serving.

**Notes**

- `bynk dev` provisions nothing. For `bynk dev -- --remote`, a prior
  [`bynk deploy`](#bynk-deploy) must have recorded every KV namespace id the
  Worker binds (the bare `KV` and each derived instance) in `bynk.deploy.lock`.
- `wrangler` is resolved with the same provenance ordering as `doctor`
  (project-local `node_modules/.bin` → `PATH` → your package manager's runner:
  `npx`, `pnpm dlx` or `bunx`). A runner resolution is surfaced as a notice
  naming it — it downloads on first use.

### Outbound TCP under `bynk dev`

A [`Tcp` instance](/reference/bynk-capabilities/#outbound-tcp-tcp) connects with `connect()`, and
`wrangler dev` runs that for real: a service listening on your machine answers. Give `@host` a
constant with a default (`const CACHE_HOST: String = env(CACHE_HOST, "127.0.0.1")`) and a local
Redis, or a test server, stands in for the real one with no change to the code. A constant is not
checked for the addresses the platform refuses, which is what lets this work.

What the local run does **not** do is refuse what Cloudflare's network refuses once the Worker is
deployed: a connection to port 25, or to a private, link-local, carrier-grade NAT or Cloudflare
address, succeeds under `bynk dev`. The compiler refuses a *written* port 25 or address
(`bynk.tcp.port_25`, `bynk.tcp.disallowed_address`), but a constant, or a host name that resolves
to such an address, is only found out when it runs on the platform, as `Disallowed` or an
`Other(message)`. So a local pass is not proof that the deployed Worker can reach the service:
check the service is reachable from the public internet, on its public address, before relying on
it. The reads' timeouts and the `startTls()` handshake behave as they do on the platform.

### Lifecycle events

Under `--format json`, `bynk dev` writes one JSON object per line to stdout,
tagged by `event`. This is the stable scriptable surface; the VS Code extension
reads it to show what is serving. Ignore fields and events you don't know:
new ones may be added, and existing ones keep their meaning.

| `event` | When | Fields |
|---|---|---|
| `serving` | Every `wrangler dev` has been started. A worker may still be booting, so poll its `url` for readiness. | `contexts`: one `{ "name", "port", "url", "inspector_port" }` per served context. `name` is the worker-directory form `--context` accepts. `inspector_port` is `null` when none was allocated. |
| `rebuilding` | A source change was seen and a rebuild began. | — |
| `rebuild_ok` | The rebuild succeeded; the workers hot-reload. | — |
| `rebuild_failed` | The rebuild failed. Its diagnostics are on stderr, and the last good build keeps serving. | — |
| `stopped` | The session ended. | `code`: the exit code `bynk dev` returns. |
| `request` | A worker served a request. Only under `--trace-events`. | See [Request traces](#request-traces). |
| `log` | A worker printed a line. Only under `--log-events`. | `context`: the worker directory that printed it. `level`: `info`, `warn` or `error`. `text`: the line, without colour, with any stack frame already at its `.bynk` location. |

```json
{"event":"serving","contexts":[{"name":"orders","port":8787,"url":"http://localhost:8787","inspector_port":9229},{"name":"payment","port":8788,"url":"http://localhost:8788","inspector_port":9230}]}
{"event":"rebuilding"}
{"event":"rebuild_failed"}
{"event":"rebuilding"}
{"event":"rebuild_ok"}
{"event":"stopped","code":0}
```

A pre-flight or build failure before serving writes no events; the exit code
and stderr say what went wrong.

### Worker logs

`bynk dev` reads each `wrangler dev`'s output a line at a time, and rewrites a
stack frame that names generated TypeScript to the `.bynk` line it came from,
through the source map the compiler writes beside the module (`<module>.ts.map`).
A handler that throws prints

```text
Error: boom
    at http_GET (/work/shop/src/shop.bynk:12:3)
```

in place of a position in `.bynk/dev/workers/shop/handlers.ts`, and a terminal
or editor that links `path:line:col` opens the `.bynk` source. A line that is
not a frame, a module without a map, and a position the map does not cover are
left as wrangler printed them. The path is absolute, so it links from anywhere.

On a terminal, wrangler's output stays attached to it, untouched, so its colour
and interactive hotkeys keep working; pass `--rewrite-frames` to rewrite there
too. Everywhere else (an editor task, CI, a redirect, either stream not a
terminal) and under `--log-events`, the output passes through `bynk`, which
wrangler sees as a pipe and so turns its colour and hotkeys off. `bynk dev` asks
for colour back with `FORCE_COLOR=1` when it would colour its own stderr (see
[Colour](#colour)).

With `--format json --log-events`, each line is also a `log` event (see
[Lifecycle events](#lifecycle-events)), classified by wrangler's own tags: a
line with `[ERROR]`, `✘`, `Uncaught` or an `…Error:` headline is `error`,
`[WARNING]` or `▲` is `warn`, and the rest `info`. A frame takes the level of
the line it continues. The VS Code extension reads these for its
[Bynk Logs](/reference/tooling/vscode-bynk/) view.

### Request traces

`--trace-events` builds the workers with per-request recording (`bynk compile`
never records, and `bynk deploy` only [where an environment asks](#request-traces-on-a-deployed-worker)) and writes one `request`
event for each request a worker serves, so an editor can show what a request
did. Draw it over the handler's sequence diagram with the `span` of each step.

```json
{"event":"request","context":"shop-orders","worker":"shop-orders","member_context":"shop.orders","id":"5d5e…","parent":null,"route":"POST /orders","status":201,"duration_ms":12.4,"steps":[{"kind":"call","target":"shop.payment.authorise","span":{"file":"src/shop/orders.bynk","line":23,"col":14},"start_ms":1.0,"ms":3.1,"outcome":"ok","request":"9a41…"},{"kind":"agent","target":"Ledger.tally","span":{"file":"src/shop/orders.bynk","line":27,"col":22},"start_ms":1.2,"ms":1.2,"outcome":"ok"}],"truncated":false,"fault":null}
```

| Field | Meaning |
|---|---|
| `context` | The worker directory that served the request, as in `serving`. Kept as it is; new readers should use `worker` and `member_context`. |
| `worker` | The worker directory that served the request (the same value as `context`), as `bynk tail`'s `log` and `exception` events name it. |
| `member_context` | The dotted context of the member that served the request (`shop.orders`), taken from the trace line the Worker printed. For a Worker group it says which member, which the directory name cannot. A trace from an older runtime has none: it is then the worker directory with `-` as `.`. |
| `id` | This request's id. |
| `parent` | `null` for a request from outside. For a cross-context call from another worker, the `id` of the calling request: the caller's `call` step carries this request's `id` as its `request`, so a client can join the two events into one call tree. |
| `route` | `<METHOD> <path>`, the path as requested. |
| `status` | The response status. A fault answers `500`. |
| `duration_ms` | From the request arriving to the response being ready. |
| `steps` | What the request did, in the order the calls began (below). |
| `truncated` | `true` when more steps happened than are listed. At most 200 steps are kept. |
| `fault` | `null`, or `{ "message", "frames" }`: the error's first line, and its stack frames, with frames into generated code at their `.bynk` location. |

A step is `{ "kind", "target", "span", "start_ms", "ms", "outcome" }`:

- `kind` is `capability` (an op on a capability in `given`), `call` (a call to
  another context) or `agent` (a method call on an agent).
- `target` is what was called: `Db.query`, `shop.payment.authorise`,
  `Ledger.tally`.
- `span` is the `.bynk` call site, `{ "file", "line", "col" }` (project-relative
  path, 1-based line and column), or `null`.
- `start_ms` is when the call began, in milliseconds after the request began: the
  same clock as `duration_ms`, so `[start_ms, start_ms + ms)` is the step's place on
  the request's timeline. Two steps whose intervals overlap ran concurrently (a
  `foldEff`, calls made in parallel); the gap between one step's end and the next's
  start is the handler's own time. A client can draw a true timing diagram from it,
  with the critical path. The steps are listed in the order they began, so
  `start_ms` never decreases down the list, and a step that settles last still lists
  where it began. A trace from a runtime built before this field has no `start_ms`;
  draw those steps by duration alone.
- `ms` is how long the call took.
- `request` (on a `call` step only) is the `id` of the callee's own `request`
  event.
- `outcome` is `ok`, `fault` (it threw or was rejected), or `pending` (it had not
  settled when the response was ready).

Timings are what the runtime measured. Where the platform coarsens its timers (the
Workers runtime advances its clock at I/O, not while code runs), steps can share a
`start_ms` and a step can report `ms` of `0`; the trace does not invent precision, so
read equal offsets as "no measurable difference" and keep the list order. A callee's
steps are measured from the callee's own start, not the caller's: the clocks of two
Workers cannot be compared, so a client places the callee's timeline at the
`start_ms` of the caller's `call` step that names it.

A step carries **no argument values**: only kinds, targets, spans, timings and
outcomes. The record closes when the response is ready, so work that continues
afterwards (`waitUntil`, a streamed body) is not in it. A call to another
context is one step here; the callee's own request is a separate `request`
event, from its own worker, whose `parent` is the caller's `id`. Run every
context under `bynk dev --trace-events` to see both sides: a callee served
without it prints no event, and the caller's step still names the `request` it
sent.

`bynk dev` takes a worker's output line as a trace when it carries the
`__bynk_trace:` prefix followed by valid trace JSON, so a line of your own that
happens to do so is read as one.

The recorder finds the request's record through `AsyncLocalStorage`, so a traced
build adds the `nodejs_als` compatibility flag to each worker's `wrangler.toml`.
It does not add it when `[workers] compatibility_flags` already lists
`nodejs_als` or `nodejs_compat`. Recording only observes: a call returns and
throws what it would have.

### Request traces on a deployed Worker

A `bynk deploy` build records requests only where the environment asks, with
[`[deploy.environments.<env>] trace_sample`](/reference/tooling/manifest/#tracing-a-sample-of-requests).
Without it the Worker is built exactly as it was. With it, the Worker is built
with the recorder (and the `nodejs_als` compatibility flag, as above) and draws
each request that comes from outside against the rate at the entry Worker: a
request that is not drawn is served as before, and one that is prints the
`__bynk_trace:` line described above. A call between two Workers never draws for
itself: it is recorded only when its caller recorded its own request (the call
carries the caller's `id` as its parent), so the rate holds at the entry and a
sampled request is whole, the callee's own `request` having the caller's `id` as
`parent`. The `/_bynk/call/` paths are reachable from outside, so a deployed
Worker prints an internal call's record only once the call gate has verified its
signature: an unsigned sender, or a request no handler of the Worker takes, prints
nothing, cannot choose an id and cannot claim a parent. A request from outside to
any other path draws like any other, and a `parent` or id header on it is ignored.

`bynk tail --format json` reads the line from the Worker's logs and writes it as a
`request` event, in exactly the shape `bynk dev --trace-events` writes, with these
differences for a deployed Worker:

- `context` is the Worker's directory name, as in `dev`, and stays so: the other
  events of `tail` name the worker and the context separately. Read `worker` (the
  directory) and `member_context` (the dotted context the trace line names, so a
  Worker group says which member served the request; absent from the line, the context
  the run resolved) instead. A later breaking release may make `context` the dotted
  name, as it is on `log` and `exception`.
- `route` is `<METHOD> <declared route>` (`POST /orders/:id`), never the raw
  path, so an id in a path is not reported; a path no `from http` route declares
  is `(unmatched)`, and a call from another Worker is `POST /_bynk/call/<service>`,
  naming the service it served. The Worker itself prints the path as requested, as the
  platform's own request log does.
- A fault's frames are mapped to `.bynk` locations from the current checkout, as
  for `exception` events.
- It carries `at`, the time of the log line that carried the trace (see Event time
  under [`bynk tail`](#bynk-tail)); a `bynk dev` request has no `at`.

The privacy rules are `dev`'s: steps carry kinds, targets, spans, timings and
outcomes, never argument values, and nothing of the request's headers or body is
recorded. At most 200 steps are kept.

**Cost.** An unsampled request pays a random draw and a branch: measured in a
Node harness (a handler making two traced calls), about 0.3 µs on top of a 1.4 µs
request. A sampled request pays for the record, the timing of each step and one
`console.log` of the line: about 4.5 µs more, plus the log line's size (a few hundred bytes for a
handler with a few steps), which counts against Workers Logs. Those timings are
the recorder's alone; measure a real Worker on `workerd` before choosing a rate
for a hot route.

### Readiness

`--ready-json FILE` is the readiness signal for a test runner or a CI script,
so neither has to loop on a warm-up request. Once every served context answers
a probe (a `HEAD /`; any HTTP status counts), `bynk dev` writes one JSON object
mapping each context's worker-directory name to its URL, and prints `ready` on
stderr:

```json
{
  "orders": "http://localhost:8787",
  "payment": "http://localhost:8788"
}
```

The file is written once, atomically (to a temporary file, then renamed), so a
reader that sees it can parse it. It is removed when `bynk dev` starts, so a file
from an earlier session is never read as ready, and again when the session
stops. If the file can't be written, `bynk dev` says so once and keeps
serving; the write isn't retried. Each context is probed until it first
answers. The probe is plain HTTP on `localhost`, so a context served over TLS
(`-- --local-protocol https`) or away from localhost (`-- --ip`) never answers
it: `bynk dev` warns at start when `--ready-json` is combined with either, and,
after 30 seconds without readiness, notes once which contexts haven't answered.
Readiness means each Worker answers a request. The dev-registry service
bindings between contexts connect shortly after start, so a cross-context call
in the first moments may still be refused.

### Inspecting agents

```text
bynk dev inspect agents [PATH] [--context NAME] [--class AGENT]
bynk dev inspect agent <CLASS> <KEY> [--path PATH] [--context NAME] [--field FIELD [--after CURSOR]] [--limit N]
```

While `bynk dev` runs, `bynk dev inspect` lists the agent instances the session
has seen and reads one's stored state. Both print JSON on stdout, and fail with
a message on stderr and a non-zero exit when there is no running session for
the project, or the instance is unknown.

A running session writes `.bynk/dev/session.json`, naming each served context
and its URL, and removes it when it stops; `inspect` reads it to find the
session. Each request is signed under the local call key as the caller
`bynk.dev`, as an internal call between contexts is, so a Worker answers only a
caller holding that key.

**Dev builds only.** `bynk dev` builds each Worker with the inspection in; a
build for `bynk deploy` has no registry and no `/_bynk/inspect/` route (it
answers `404`), and is byte-identical to a build without this feature. Nothing
is written by inspecting: the read does not migrate a record, run a handler or
commit.

**`inspect agents`** lists the instances. An instance is listed once a handler
has addressed it in this session; one that exists in local storage from an
earlier session appears when it is next addressed.

```json
{
  "agents": [
    { "context": "shop.orders", "class": "Cart", "key": "u1", "id": "29bacc06…" }
  ],
  "errors": []
}
```

- `key` is the key in its wire form: a string key as a string, any other key as
  its JSON. `inspect agent` matches a string key by its text and any other key by
  its JSON, so if one class holds both a string key `"7"` and a numeric key `7`,
  typing `7` reaches whichever is listed first.
- `id` is the Durable Object id.
- `errors` names a context that could not be reached, as
  `{ "context": …, "error": … }`; the others still answer.

**`inspect agent CLASS KEY`** reads one instance. A string key is given as it is,
any other key as JSON.

```json
{
  "context": "shop.orders",
  "class": "Cart",
  "key": "u1",
  "id": "29bacc06…",
  "exists": true,
  "readable": true,
  "version": 1,
  "current": 1,
  "layout": 2,
  "migrationPending": false,
  "cells": { "total": 4 },
  "collections": {
    "lines": {
      "kind": "map",
      "size": 2,
      "entries": [ { "key": "apple", "value": { "i": 0, "v": 2 } } ],
      "next": "m/lines/apple"
    }
  }
}
```

- `cells` holds the agent's `Cell` fields as stored, in wire form.
- `collections` has one entry per `Map`, `Set`, `Cache` and `Log` field.
  `entries` is one page (`--limit`, 50 by default and at most 500), in storage
  key order, and `next` is the cursor of the following page or `null`. `--field
  NAME --after CURSOR` reads that field's next page alone. A `Map` or `Cache`
  entry is `{ "key", "value" }` with the stored value (`i` is its insertion
  sequence; a `Cache` entry also carries its expiry), a `Set` element is
  `{ "key", "value" }`, and a `Log` entry is the stored `{ "t", "v" }`. `size`
  is the entry count, or `null` when none is recorded.
- `version` is the schema version of the stored record and `current` the build's
  (`null` when the project has no schema lock). `layout` is the storage layout.
  `migrationPending` is `true` when the record is behind the build and a
  migration step covers it: it is shown as stored, not migrated.
- `history` is the instance's recent transitions, oldest first, at most the last
  50, each `{ "handler", "old", "new", "at" }`: the handler that committed it, the
  state before and after, and the time in milliseconds. `old` and `new` hold the
  `cells` in wire form and each collection's `size` (`{ "cells": {…},
  "collections": { "lines": 2 } }`), not its entries; `old` is `null` for the
  instance's first recorded commit. A transition a handler or an invariant
  refuses is never committed, so it has no entry. A commit made by a migration
  has `handler: null`. The buffer also drops its oldest entries when it would pass
  about 96 KiB, so an instance with large cells keeps fewer than 50. `history` is `[]` for an
  instance nothing has committed to in this build.
- `exists` is `false`, and nothing else is returned, for an instance with no
  stored state yet.
- `readable` is `false` for a record this build cannot read, with `fault` naming
  the kind (`NewerLayout`, `NewerSchema` or `NoMigrationPath`) and no state.

---

## `bynk tail`

```text
bynk tail [PATH] [--context NAME[,NAME…] | --all] [--env NAME] [--format human|json] [--events KINDS] [--omit-text] [-- <wrangler args>]
```

Streams a deployed Worker's logs (`wrangler tail`) with stack frames rewritten
to `.bynk` locations, exactly as [`bynk dev`](#worker-logs) does for the local
server. The project is compiled into a directory of its own under `.bynk/tail/`
(`run-<pid>-<n>`) so the compiler's source maps are available and two `bynk tail`
runs never share a build; nothing is deployed, provisioned or written to the lock.
The directory is removed when the run ends, including after Ctrl-C. A run that
was killed outright leaves its directory behind, and the next `bynk tail` removes
it; a directory a live run holds is never touched.

| Argument | Default | Meaning |
|---|---|---|
| `--context NAME[,NAME…]` | the only context | Which contexts' Workers to tail. A comma-separated list tails several in one run (`--format json` only); a name may be the dotted context or its Worker directory. Required when the project has several contexts, unless `--all` is given. |
| `--all` | off | Tail every context's Worker in one run (`--format json` only). Not with `--context`. |
| `--env NAME` | `default` | Which `bynk deploy --env` environment's Worker to tail. |
| `--format human\|json` | `human` | `human` keeps Wrangler's readable output. `json` makes Wrangler emit JSON and converts each invocation into line-delimited `tail_started`, `invocation`, `log`, `exception`, `request`, `tail_info` and (when several Workers run) `tail_ended` events. |
| `--events KINDS` | all | `--format json` only. A comma-separated list of the event kinds to write: `invocation`, `log`, `exception`, `request`, `tail_info`. `tail_started` and `tail_ended` are always written. Trace lines arrive as log lines, so `bynk tail` still reads the logs to find them; `--events exception,request` just does not write `log` events. |
| `--omit-text` | off | `--format json` only. Writes no free text: a `log` without `text`, an `exception` without `message`, and a `request`'s `fault` without `message`, and a `tail_info` without `message`. Names, levels, outcomes, routes, statuses, `.bynk`-mapped frames and timings are kept. Only lines that are stack frames (`at …`) are kept as `frames`: a stack repeats a multi-line message before its first frame, and none of that is written. A `name` that is not an identifier (when Wrangler gave none, `bynk tail` takes the text before the first `: `) is `null`. |
| `-- <wrangler args>` | — | Forwarded to `wrangler tail` (e.g. `-- --status error`). `--format pretty` is added unless you pass `--format`, because wrangler prints JSON when its output is piped. |

Wrangler's pretty output may print an uncaught exception without its stack; the
frames that can be mapped are then those in a handler's own `console.*` output.
A frame that names the deployed bundle rather than a module, or a module the
build has no map for, is printed as wrangler gave it. The frames are mapped
through the current checkout, so tail a Worker deployed from the same sources.

A handler's own frame arrives from the runtime already at its `.bynk` line, named relative to
the directory the Worker was uploaded from (`../../../../src/faultprobe.bynk:15:3`). `bynk tail`
resolves that against the Worker's directory under `.bynk/deploy/workers/` and gives it
relative to the project root (`src/faultprobe.bynk:15:3`), in `exception` events and in a
`request` event's `fault.frames` alike. A path that does not resolve to a place inside the
project is not rewritten: the frame is printed as it was reported.

Under `--format json`, stdout contains only one JSON object per line. A
`tail_started` event names the tailed worker and context, reports
`sampling_rate`, `status` and `method` passthrough filters, and says what was
tailed: `environment` (the `--env` value), `script` (the deployed script name passed
to `wrangler tail`) and, only when it is known without reading a credential,
`account` (the `CLOUDFLARE_ACCOUNT_ID` environment variable; absent otherwise, as
Wrangler then resolves the account from its own login, which `bynk tail` does not
read). A `log` event
carries the worker, context, outcome, request method, route and status, level,
and text. An `exception` event carries the same request metadata plus the
exception name, message and `.bynk`-mapped frames. The message is the error's text without its
`Name: ` prefix, and the name is given separately (a `request` event's `fault.message` keeps the whole
first line, `Error: boom`, where the `exception` event has name `Error` and message `boom`). That
holds whether the stack opens with a `Name: message` header or, as the Workers tail often sends it,
with frames only: the name and message are then the exception's own `name` and `message` (its
`text` if it has no `message`, and no message if it has neither), and every stack line is a frame.
Each `log`, `exception` and
`request` event also carries `at`, the time it happened in epoch milliseconds
(below). A Worker built with
[sampled request traces](#request-traces-on-a-deployed-worker) also yields `request`
events, as `bynk dev --trace-events` does. Consumers should ignore
unknown events and fields. `bynk tail` reads Wrangler's output as a stream of JSON
values, whether each message is pretty-printed over many lines (as Wrangler writes
it) or compact, and output it cannot read is reported on stderr as a warning,
never dropped without a word.

**Several Workers in one run.** `--context a,b` and `--all` build the project once and run one
`wrangler tail` per Worker under the one process, all writing to the one stdout. Each Worker
writes its own `tail_started` (so a client sees one per Worker, where a run of one Worker has
exactly one) and its events say which Worker they are from: `invocation`, `log`, `exception` and `tail_info` by `worker`,
a `request` by `worker` and `member_context`. Each Worker's stderr lines are forwarded with `[worker] ` in front of them, so a `tail_ended` can be matched to the line that explains it. When one Worker's `wrangler tail` ends (its script
was never deployed, say) a `tail_ended` event, `{"event":"tail_ended","worker":"shop-orders","code":1}`,
says so with Wrangler's exit code, and the others keep streaming. `bynk tail` exits once every
one has ended, with the first non-zero code among them, else `0`; a stop signal stops them all.
Each `wrangler tail` holds one of Cloudflare's live-log slots, so it also ends when `bynk tail` does,
even if `bynk tail` is killed outright. On Linux the kernel sends the child a SIGTERM when `bynk tail`
dies; on Windows each `wrangler tail` and everything it starts is in a job object that ends with `bynk tail`
(a `TerminateProcess`, Task Manager's End task, `taskkill /F`). On macOS, which has neither, a SIGKILLed
`bynk tail` leaves its `wrangler tail` running until it is stopped by hand. A SIGTERM or Ctrl-C stops
them on every platform.
A run of one Worker writes no `tail_ended`: the process ending is its end. Several Workers need
`--format json`, since human output would interleave them. `bynk tail` does not reconnect a
Worker whose tail ended: that is for the client to do, by starting a run again. `--events`
never hides `tail_started` or `tail_ended`.

**Limiting what is written.** `--events` and `--omit-text` limit what reaches the consumer
of `bynk tail`'s stdout, before anything is written. They do not limit what Wrangler
receives from Cloudflare, and they do not change what is written to stderr: Wrangler's
own stderr, and `bynk tail`'s `unreadable wrangler tail output` warning, which may quote up
to 80 characters of the raw output. An omitted field is absent from the event
(not `null`), so a consumer reads `text` and `message` as optional. Both flags are an
error under `--format human`.

Nothing from the request's headers or body is read. The `route` is the
**declared route** the request's path matches (`/orders/:id`, `/files/*key`),
the most specific when several match, so an id in the path never appears; a
path no `from http` route declares is `(unmatched)`. A request that carries no
route (a queue batch or a scheduled run) has a `null` `method` and `route`, and
a response that never completed has a `null` `status`.

**Invocations.** `bynk tail` writes **one `invocation` event for every invocation Wrangler
reports** (a request, a queue batch, a cron firing), whether or not it logged or threw, so
counting requests, by `version` across a gradual deployment's two Workers for one, does not
depend on whether a handler logged. It has `worker`, `context`, `outcome`, `method`, `route`,
`status`, `at` and, when Wrangler reports one, `version`:
`{"event":"invocation","worker":"shop-orders","context":"shop.orders","outcome":"ok","method":"POST","route":"/orders/:id","status":201,"at":1788000009000,"version":"0a1b2c3d-…"}`.
Its `log` and `exception` events (and a sampled `request`) follow it and are unchanged. A
`tail_info` message is about the tail, not an invocation, and has none. `--format human` is
unchanged: Wrangler prints one line per invocation itself. `--omit-text` changes nothing here,
as an `invocation` carries no free text.

**Tail info.** When Cloudflare tells Wrangler about the tail itself, `bynk tail` writes
a `tail_info` event instead of dropping it: `{"event":"tail_info","type":"overload","message":"Tail is overloaded","at":1788000004000}`.
`worker` is the Worker whose tail sent it (an `overload` is about that Worker's counts only). `type` is passed through as Wrangler gives it: `overload` when Cloudflare starts dropping
messages under load (so events from then on are an undercount), `overload-stop` when it
stops, or any type a later Wrangler adds. `message` is Wrangler's text (absent when it gave none, and under `--omit-text`), and
`at` is the message's time (see below). A client can treat the span from `overload` to
`overload-stop`, or to the end of the watch, as incomplete. `--format human` is
unchanged: Wrangler prints the message itself.

**Deployed version.** An `invocation`, `log`, `exception` or `request` event carries `version`, the id of the
deployed Worker version that produced it, when Wrangler reports one in the message
(`scriptVersion.id`). The key is absent otherwise: Wrangler's own printing does not use
it, so do not rely on it being there. It names the version only; it does not say whether
your checkout matches it: `mapping` on `tail_started` does that.

**Does the mapping match the deploy?** Each `tail_started` carries `mapping`, one of
`same`, `differs` or `unknown`. `bynk tail` takes the build identity of the build it maps
frames through (a hash of the `.bynk` sources the Worker's source maps name, the shared
ones included, with the compiler's version) and compares it with the identity
[`bynk deploy` recorded](#bynk-deploy) in `bynk.deploy.lock` for this Worker in this
`--env`. `same` says the checkout is the one that last deploy was built from; `differs`
says it is not, or that another `bynk` version built it (the identity includes the compiler's
version, so upgrading `bynk` reads `differs` until the next deploy), so a frame may map to
the wrong line; `unknown` says there is nothing to
compare (a Worker last pushed by an older `bynk`, an environment or Worker the lock does
not record, a missing or unreadable lock, or a build with no source maps) and claims
nothing. This is a claim about the last deploy **recorded in the lock**, not about
what is live now: a deploy that did not update the committed lock, or one made from another
branch, is not seen, and a `bynk revert` restores the identity its restored version
carries. Nothing is read from the account, and no credential. `tail_started` also reports
`trace_sample`, the fraction of requests that recorded deploy was built to trace (`0.01`
is 1%), absent when it traces none or the lock does not say; the plan's `trace_sample`
is what the *next* deploy would use.

**Event time.** `at` is the time the event happened, as a number of milliseconds
since the Unix epoch, taken from Wrangler's output rather than from when `bynk tail`
read it, so a reconnect or several `bynk tail` processes can still be put in order.
For a `log` it is the line's own `timestamp`; for an `exception`, the exception's
own `timestamp`; for a `request`, the `timestamp` of the log line that carried the
trace. Each falls back to the message's `eventTimestamp` when the entry has none,
and is `null` when Wrangler gave neither. `bynk dev` events carry no `at`.

The `context` of an event is the context the Worker runs. A Worker that hosts
several contexts (a Worker group) has no single answer from Wrangler's output:
a log line that carries a request trace (the `__bynk_trace:` line a Worker built
with request tracing prints, see [Request traces](#request-traces)) names its
own member context, and any other event is named after the Worker
(`shop-orders` is `shop.orders`), which may not be the member that handled the
request. Pass `--context NAME` to name the member you are tailing.

## `bynk deploy`

Provision the Cloudflare resources each context declares — KV namespaces, queues,
and Durable Object migrations — set its secrets, and deploy every context's
Worker, in Service-Binding dependency order. See [Deploy to
Cloudflare](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/)
for the workflow, and [Deploy from
CI](/book/guides/projects-build-and-deployment/deploy-from-ci/) to run it from
GitHub Actions.

```text
bynk deploy [PATH] [--context NAME | --worker NAME] [--dry-run] [--no-install] [--strict-environments] [--format short|json] [--yes]
            [--percentage N | --promote] [--accept-schema-ahead BINDING]...
            [--secrets-file PATH] [--secret NAME]... [--force] [-- <wrangler args>]
```

`bynk deploy` deploys one project, so it refuses to run at a
[workspace root](/book/guides/projects-build-and-deployment/layout/#workspaces):
run it inside a member. Each member keeps its own deploy state.

| Argument | Default | Meaning |
|---|---|---|
| `PATH` | `.` | A directory inside the project. The root is found by walking up for `bynk.toml`. |
| `--context NAME` | every context | Deploy this context alone, assuming the contexts it consumes are already live. A dependency that has never been deployed is named and refused rather than pushed into — as is one that is live but no longer provides the contract this context was compiled against, and a build of this context that no longer provides what a live caller was compiled against (`bynk.deploy.contract_skew`; see [Contract skew](/book/guides/projects-build-and-deployment/contract-skew/)). Accepts the dotted name (`a.b`) or its worker-directory form (`a-b`). A subscriber deployed alone whose event pattern or `via schema` guard differs from the one its publishers were last deployed with warns, naming each publisher to deploy again: a publisher filters by the routing table it was built with. |
| `--worker NAME` | every Worker | Deploy one Worker by its directory name under `workers/`: a [`[deploy.workers.<key>]`](/reference/tooling/manifest/#worker-groups) group's key, or a context's worker-directory form (`a-b`). A group is one Worker, so it deploys as a unit; naming one of its members with `--context` is refused, with the Worker that holds it. Like `--context`, it assumes the Workers it binds to are already live. Not with `--context`. |
| `--dry-run`, `--plan` | off | Print the per-context plan and resolved order, then exit without changing Cloudflare or `bynk.deploy.lock`. With `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` set it reads the account to check what it would create (see below); without them it works offline. |
| `--no-install` | off | Do not install the build's npm packages; stop, naming the detected install command, when one is missing. Also `BYNK_NO_INSTALL=1`. See [Installing npm packages](#installing-npm-packages). |
| `--strict-environments` | off | Refuse a deploy to a named `--env` that shares a value with `default`: an `env(…)` constant taking a `[vars]` or default value instead of the environment's own, or a `Service @worker` or `Email @to` / `@allowedRecipients` equal to `default`'s. The plan always lists each `env(…)` constant with its value and where it came from, and each shared value as `shared with default: …` (`shared_with_default` in `--format json`); setting the variable under `[env.<name>.vars]` records the sharing as deliberate. If `default` cannot be built, so the comparison cannot be made, the plan says so and this flag refuses. |
| `--format FORMAT` | `short` | Plan output: line-oriented `short` or machine-readable `json`. |
| `--yes` | off | Skip the confirmation required before a resource is created or a Worker is published. Required for non-interactive calls. |
| `--prune-backlog` | off | With `--prune` (and `--force` for an event queue), delete an orphaned queue even when it may still hold messages. Without it, a queue that averaged any backlog in the last 30 minutes, or whose backlog could not be read, is kept and the run exits non-zero. Needs `--prune`. |
| `--secrets-file PATH` | — | Read secret **names and values** from a dotenv-style `NAME=value` file. Never committed, never persisted: values move to `wrangler secret put` and are dropped. |
| `--secret NAME` | — | Set this named secret, taking its **value** from the environment (or a prompt). Repeatable. Needed only for a `bynk.Secrets` name — an actor's declared `auth` secret needs no flag. |
| `--force` | off | Overwrite a secret that is already set. The default sets only the missing ones, so a re-deploy does not cut a fresh Cloudflare secret version for every secret every time. |
| `--accept-compatible-skew` | off | With `--context`: deploy a callee ahead of live callers still on an older contract, when every such change is compatible for them. The older contracts are recorded in `bynk.contracts.lock` (commit it) and the callee is rebuilt to answer them. A breaking change, and a caller ahead of its live callee, are refused as before. See [Contract skew](/book/guides/projects-build-and-deployment/contract-skew/#deploying-a-callee-ahead-of-its-callers). |
| `--accept-fresh-agent CONTEXT` | none | Let a context that hosts agents start with fresh state on a different Worker script than it was last deployed to: into or out of a [`[deploy.workers.<key>]`](/reference/tooling/manifest/#worker-groups) group, between groups, or after a group is renamed or re-keyed. An agent's state belongs to its script, so without this such a move is refused (`bynk.deploy.agent_move_refused`) before anything is pushed. With it the old state stays in the old script, the run warns and names that script, and the plan then reports it as holding agent data so no one deletes it as empty. Repeatable; each context is named, never a blanket. A move out of a group that stays, and a group renamed in place (`name =` changed, key kept), cannot be accepted. |
| `--move-agent CONTEXT` | none | Move a context that hosts agents to the Worker script `bynk.toml` now puts it on, **with** its agents' state: the new script takes over their Durable Object namespaces. The plan lists each move set with its phases (receive, commit, go live), and the run pushes them in order, confirming the commit on the account before the receiver goes live. Calls to the moving contexts fail for roughly 2–8 seconds, propagation included (measured). A run that stops part-way exits non-zero (`130` after a Ctrl-C) and the next `bynk deploy` resumes it. Repeatable; each context is named, and a name that matches no move is refused (`bynk.deploy.move_agent_unused`). See [Moving a context that hosts agents](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/#moving-a-context-that-hosts-agents). |
| `--cancel-move CONTEXT` | none | Cancel the agent move under way that moves this context, with its whole set, while no commit can have landed: each receiver is pushed forwarding with nothing expected, and the move's record is closed. Refused once a commit can have landed; a name that matches no move under way is `bynk.deploy.cancel_move_unused`. Works from the move's record in `bynk.deploy.lock` when `bynk.toml` no longer asks for the move (it says so; the file is not changed), and is refused if the context's agents changed since the move was recorded. Conflicts with `--move-agent`. |
| `--percentage N` | off | Start a [gradual deployment](#gradual-deployments): upload the new build as a candidate version and route `N` percent of the traffic to it, the rest staying on the version now live. A whole number from 1 to 99 (`--promote` is 100, `bynk revert` is 0). The same build with another number adjusts the split. Not with `--promote`. |
| `--promote` | off | Make the open candidate each split Worker's only version, at 100%, with no build, provisioning or migration, after the checks run again with the stable leaving. Not with `--percentage`. |
| `--accept-schema-ahead BINDING` | none | With `--percentage`: assert that this D1 binding's pending migrations are additive for the version now live, so the candidate may apply them. Repeatable; each binding is named, never a blanket. Needs `--percentage`. |
| `-- <wrangler args>` | — | Everything after `--` is forwarded to `wrangler deploy` verbatim, for every context deployed. |

**Behaviour** — the command pre-flights Node and Wrangler, compiles into
`.bynk/deploy/`, reads what each context declares from its generated
`wrangler.toml`, **topologically sorts the Service-Binding graph so every binding
target is uploaded before the Worker that binds to it**, prints a per-context
plan carrying that order, checks Wrangler authentication, and then provisions,
materialises, sets secrets, and deploys each context in turn. The order is a
correctness requirement, not a nicety: Cloudflare resolves a Service Binding at
upload and rejects a Worker whose target does not yet exist. A `consumes` cycle
cannot arise — the compiler rejects one before emit.

Each version's message on Cloudflare names the Git commit it was built from, such as
`bynk deploy commit 1f0c…`, ending in `-dirty` when a tracked file in the repository, or a new
file in the project, wasn't committed. The lock files that Bynk writes don't count. The Worker
logs it too, as `built from commit 1f0c…`, in a run that faults or answers `500`, where a [Tail
Worker](/reference/tail-workers/) reads it as `TraceEvent.commit`. A project outside Git
deploys without it, and so does a deploy given its own `-- --message`.

A Service Binding to a Worker **outside the project** (a [`Service`
instance](/book/guides/effects-and-capabilities/call-a-foreign-worker/)) is
planned as `service <BINDING> <worker> (foreign Worker; not provisioned)` (in
JSON, the context's `foreign_services`). It is never created, ordered against or
environment-suffixed. After authenticating and before confirming, `deploy` asks
the account whether each such Worker exists (`wrangler deployments list --name`)
and **warns, never refuses**, when one does not: Cloudflare then rejects the
upload itself. `--dry-run` does not ask.

**The JSON plan.** With `--format json`, `deploy` writes one JSON document to stdout, so a
client reads why a run stopped from a field and never from the stderr line. Two arrays are
always present beside `environment`: `refusals`, why the run cannot go ahead (the exit
status is then non-zero), and `warnings`, what it says about itself but goes ahead with (a
refused run has none). A run refused at a gate in the table below stops before its plan is
derived and prints `environment`, `refusals`, `warnings` and the upload `order`; a run that
gets as far as the plan prints the whole plan (`orphans`, `order`, `contexts`, …) with the
arrays beside it. The human `bynk: …` line is still written to stderr.
Each entry of `contexts` is one Worker and says what it holds and what makes it run, as the push will configure it. `"contexts"` lists the contexts the Worker holds: a `[deploy.workers.<key>]` group's members in the manifest's order, or the one context of a Worker that is its own. `"triggers"` is always present, with every list present and empty when there is none: `"crons"` (the emitted `[triggers] crons`, sorted), `"routes"` and `"custom_domains"` (the group's own `routes` and `custom_domains`, which the push attaches after the upload; both are empty with a named `--env`, which [claims neither](/reference/tooling/manifest/#routes-and-custom-domains)), and `"queue_consumers"` (the queues the Worker consumes, by their account names, so environment-qualified, sorted). `"workers_dev"` appears only when the generated config sets it (`[workers] workers_dev`, or `true` for a Worker with a route or custom domain); left out, Wrangler's default applies. Each `queues` entry also carries `"role"`: `"consume"` when the Worker has a queue handler for it, `"produce"` when it only sends to it (a queue it both consumes and sends to is `"consume"`). These fields are additive: nothing a client read before has changed. The human plan prints the same facts as `contexts …` (for a group), `trigger cron …`, `trigger route …`, `trigger custom domain …`, `trigger workers.dev on|off` and `trigger queue consumer …` lines before the Worker's `deploy` line.

A context that serves static assets (an `asset` declaration) also carries `"assets": { "directory", "files", "bytes", "action"? }` for its Worker, and a Worker with none has no `assets` key. `directory` is relative to the build output (`workers/<worker>/assets`), the folder `bynk build --target workers` stages the Worker's `asset` files into, from the project's `assets/` folder (the one folder an `asset` declaration may name a file in), and the emitted `wrangler.toml` points at; `files` and `bytes` count the files Cloudflare serves from it, which leaves out the generated `_headers` (Cloudflare parses it and does not serve it). `action` is `"create"` for a Worker the ledger does not yet record as deployed in this environment, since every file uploads; for one that is deployed it is absent, because `bynk.deploy.lock` records no asset hashes and Cloudflare decides per file at upload which are new, so a plan cannot tell an update from no change and never says either. Contexts grouped into one Worker share its entry. It is a local read of the built output: no account, no credentials and no Wrangler.

A `--plan --format json` run also bundles each Worker with `wrangler deploy --dry-run` (no account, no credentials, nothing uploaded; only an installed Wrangler is used, never a package-manager runner) and each context in the plan carries `"size": { "raw_bytes", "gzip_bytes", "largest_modules" }` for its Worker, so contexts grouped into one Worker share its size. `raw_bytes` is the uncompressed size: every file Wrangler writes to its output directory except source maps (`.map` files) and its metafile. That is Wrangler's own `Total Upload` plus the small `README.md` Wrangler writes beside the bundle (about 100 bytes). `gzip_bytes` is for reference: one gzip stream over those same files, joined in name order, so it lands within a few hundred bytes of the `gzip` figure Wrangler prints; no limit is applied to it. `size` is absent when the Worker could not be measured (no installed Wrangler, or Wrangler failed); a warning on stderr says why, and a missing `size` is never a zero-byte bundle. A human-format plan and a real deploy bundle nothing for this.

**`limit_bytes`.** A `size` entry may carry `limit_bytes`, but no release sets it: it is always absent today, and the `--plan` and `bynk build` documents never print it. Read an absent `limit_bytes` as "no limit is claimed", not as "no limit applies". Cloudflare's published Worker size limit is 64 MiB on both the Free and Paid plans, measured on the **uncompressed** bundle; Cloudflare has no compressed size limit, and the `gzip` figure Wrangler prints is for reference. So a check against that limit compares `raw_bytes`, never `gzip_bytes`, and Bynk does not ship the number: it is Cloudflare's, and Cloudflare can change it. If a release sets `limit_bytes`, it is a limit in bytes on `raw_bytes`, and that release's notes say where the value comes from and when it is present.

**A refusal that is not in the table yet leaves no entry** (the account checks and confirmations of a run that applies, which `--plan` never reaches, still fall here): the run exits non-zero and writes
its reason to stderr alone, and stdout can be empty, or hold a plan whose `refusals` is `[]`
(a refusal made after the plan is printed). A client treats a non-zero exit with no entry in
`refusals` as a refusal it cannot explain, and reads stderr.

Each entry is `{"code", "message", …}`: a stable `code`, the readable `message`, the facts
of its subject beside them, and `override`, the flag that overrides a refusal, where one
does. A client matches on `code` and treats a code it does not know as an unexplained
refusal or warning, never as a pass.

| Code | In | Subject fields |
|---|---|---|
| `bynk.deploy.agent_move_refused` | `refusals` | `reason`, `context`, `agents`, `from` and `to` (the scripts). For a move no flag names, `reason` is `not_accepted` and `override` is `--move-agent <context>` (or `--accept-fresh-agent <context>` to start it fresh); `renamed_in_place` and `old_script_stays` cannot be accepted. For a move `--move-agent` names, `reason` says why it cannot move with its state: `chained`, `partial_selection`, `order`, `routes`, `tombstones`, `renamed_in_place`, `named_environment_stub` or `both` from the plan, and `receiver_has_class`, `no_namespace`, `repeated_class` or `secrets_file` once the account is read. |
| `bynk.deploy.move_agent_unused` | `refusals` | `name`: a `--move-agent` name that matches no move with agent state in this run. |
| `bynk.deploy.cancel_move_unused` | `refusals` | `name`: a `--cancel-move` name that matches no context of an agent move under way. |
| `bynk.deploy.move_interleaved` | `refusals` | `worker`, `script`, and `move` (the move whose version it is): before a new move, with `--dry-run` too, a Worker of the move set is live on a receive or commit version of a move this `bynk.deploy.lock` neither has under way nor remembers closing. (A run stopped mid-move by the same code prints it as an error, with `recorded` and `deployment`.) |
| `bynk.deploy.move_open` | `refusals` | `move`, `step`, `context`, `from`, `to`: an agent move under way in this environment that this run cannot finish (the manifest no longer puts `context` on its receiver, or a new `--move-agent` move shares one of its scripts). |
| `bynk.deploy.agent_move_window` | `warnings` | `contexts`: the contexts of a move set, whose calls fail from the commit until the receiver goes live (roughly 2–8 seconds, propagation included; measured); `commit` and `go_live`: the Workers pushed at those steps. The plan's `moves` array lists each set: `moves` (each `context`, `agents`, `from`, `to`), and the Workers pushed at each step, `receive`, `rebind`, `commit` and `go_live`. |
| `bynk.deploy.accept_fresh_agent_unused` | `refusals` | `name`: an `--accept-fresh-agent` name that matches no move of this run. |
| `bynk.deploy.agent_starts_fresh` | `warnings` | `context`, `agents`, `from`, `to`: an accepted move, whose old script keeps the data. |
| `bynk.deploy.env_passthrough_conflict` | `refusals` | `environment`, `flag`: a second `--env` or `--environment` after `--`. |
| `bynk.deploy.project_undeployable` | `refusals` | none: the `[deploy.workers]` table does not read, or the build profile checks contracts. |
| `bynk.deploy.preflight_failed` | `refusals` | `capabilities`: the doctor's own JSON, each capability with its `rows` (`label`, `level`, `detail`, `remedy`). |
| `bynk.deploy.context_not_found` | `refusals` | `requested`: the `--context` or `--worker` name no build produced. |
| `bynk.deploy.no_workers_built` | `refusals` | none: the build produced no Workers (the project defines no contexts). |
| `bynk.deploy.workers_unreadable` | `refusals` | none: a built Worker's declarations could not be read. |
| `bynk.deploy.email_claim_refused` | `refusals` | `environment`: `[deploy.email]` could not be applied. |
| `bynk.deploy.secrets_source_unreadable` | `refusals` | none: `--secrets-file` did not read. |
| `bynk.deploy.ledger_unreadable` | `refusals` | `path`: `bynk.deploy.lock` did not read. |
| `bynk.deploy.dependency_not_deployed` | `refusals` | `worker`, `dependencies`: a `--context` Worker binds to Workers never deployed. |
| `bynk.deploy.event_publisher_pre_cutover` | `refusals` | `worker`, `publishers`: a `--context` subscriber would be deployed while a publisher of its events, outside the run, still delivers through the pre-queue fan-out. |
| `bynk.deploy.event_subscriber_not_ready` | `refusals` | `worker`, `subscribers`: a `--context` publisher sends events by queue to Workers with no recorded event consumer. |
| `bynk.deploy.contracts_manifest_unreadable` | `refusals` | `worker`: its contracts manifest did not read. |
| `bynk.deploy.contracts_lock_unwritable` | `refusals` | `path`: the older contracts `--accept-compatible-skew` records could not be written. |
| `bynk.deploy.rebuild_failed` | `refusals` | `path`: the rebuild after recording them failed. |
| `bynk.deploy.upload_order_cycle` | `refusals` | `cycle`: the Workers that bind to each other in a cycle. |
| `bynk.deploy.contract_skew` | `refusals` | `side` (`caller`, `callee` or `orphaned_caller`), `worker`, and `skews`: each a `dependency`, `service`, `expected` and `live` hash for a `caller`, or a `caller`, `dependency`, `service`, `expected` and `provided` hash for the other sides. |
| `bynk.deploy.foreign_contract_skew` | `refusals` | `pins`: each a `context`, `service`, `actor`, the `pinned` hash and what was `built` (`hash`, `not_callable`, `undeclared` or `no_context`) with its `built_hash`. |
| `bynk.deploy.pins_unreadable` | `refusals` | `path`: `bynk.foreign.toml`, the foreign callers' contract pins, did not read. |
| `bynk.deploy.account_name_conflict` | `refusals` | none: two instances would take the same name on the account. |
| `bynk.deploy.secrets_file_passthrough` | `refusals` | none: a passthrough `--secrets-file` on a first deploy. |
| `bynk.deploy.strict_environments_shared` | `refusals` | `environment`, `shared`: the names it shares with `default`. |
| `bynk.deploy.strict_environments_unchecked` | `refusals` | `environment`: `default` could not be built, so nothing was compared. |
| `bynk.deploy.hyperdrive_settings_unreadable` | `refusals` | none: `[deploy.hyperdrive]` did not read. |
| `bynk.deploy.hyperdrive_unresolved` | `refusals` | none: a Hyperdrive binding did not resolve. |
| `bynk.deploy.adoption_unreadable` | `refusals` | `table` (`vectorize` or `containers`): its `bynk.toml` entries did not read. |
| `bynk.deploy.adoption_unmatched` | `refusals` | `table`, `capability`: an adoption entry that names no capability of the project. |
| `bynk.deploy.adoption_partial` | `warnings` | `table`, `capability`, `environment`: the entry adopts nothing for this environment, so the deploy creates or builds one. |
| `bynk.deploy.account_note` | `warnings` | none: what checking the plan against the account found, as the message says it. |
| `bynk.deploy.email_forward_destination` | `warnings` | none: a `Forward` destination Cloudflare may refuse or that could not be checked. |
| `bynk.deploy.recreate_needs_yes` | `refusals` | none: a changed `@jurisdiction` would make a new R2 bucket, which `--yes` accepts. |

**Secrets** — `deploy` sets three kinds, and the plan marks which is which:

- **`declared`** — an `actor`'s `auth` secret (`Bearer(secret = "…")`,
  `Signature(secret = "…")`). Supply only its value; you never name it. A
  declared secret with no value is a **hard error**, because deploying without it
  would answer every request `401`.
- **`read`** — a literal `bynk.Secrets` name (`Secrets.get("X")`). The compiler
  sees it, but `get` returns `Option`, so a missing value is a **warning**, not
  an error: the program already handles `None`.
- **`supplied`** — anything you name with `--secrets-file` or `--secret` that the
  compiler did not find itself.

A `Secrets.get` call with a **computed** name cannot be planned. The compiler
warns (`bynk.secrets.computed_name`), and the plan says so rather than
under-reporting. Neither can a read inside an adapter's TypeScript binding: a
Worker that composes an adapter provider `given Secrets` is marked incomplete
too. Literal names in `provides` bodies (including providers reached through
`given`), in the context's own functions, and in the commons functions they call
are collected like those in handlers. Either way the plan says so —
`secrets incomplete <worker>`, or `secrets_complete: false` on the context in
`--format json`. **A short `read` list with `secrets_complete:
false` is not a census** — see [the deploy
guide](/book/guides/projects-build-and-deployment/deploy-to-cloudflare/).

Values are read from `--secrets-file` first, then the environment, then a prompt
when a terminal is attached; without one, a missing value is an error naming the
secret rather than a silent blank. The environment supplies **values only** — it
is never scanned for names. A secret value never reaches `bynk.deploy.lock`,
generated config, or the plan, in any format.

Per context, the plan carries one line per resource it declares:

| Plan line | Meaning |
|---|---|
| `kv create\|reuse <namespace>` | A KV namespace is created, or its recorded id reused. A derived instance's line ends with its binding (`kv create shop-cart-sessions (KV_SESSIONS)`). In `--format json` the context's `"kv"` is a list of `{"binding", "action", "namespace"}`, empty for a context with no KV. |
| `orphan kv <worker> [<binding>]` | A recorded KV namespace the build no longer declares: a removed context's, or a derived instance its context dropped or renamed. Deleted only by `--prune`, behind its own confirmation. In `--format json`, `"orphans": {"kv": [{"worker", "binding"?}]}`, with no `binding` for the bare namespace. |
| `queue create\|reuse <name>` | A queue is provisioned before the push, which `wrangler deploy` will not do for you. `reuse` forecasts that it already exists; existence is checked against Cloudflare at provision time regardless, so a queue deleted out-of-band is restored. An orphaned queue (`orphan queue <name>`) is deleted by `--prune` only when its backlog over the last 30 minutes was read and found empty, as an event queue's is (below); `--prune-backlog` deletes it regardless. |
| `event queue create\|reuse <name> (event delivery\|event dead letters)` | A subscribing service's compiler-owned event queue (`bynk-ev-…`) or its dead-letter queue (`bynk-dl-…`), made before the push with a 14-day message retention if the account lacks it, or with 1 day where Workers Free refuses 14 (the deploy then notes that Workers Free keeps undelivered events for 1 day at most). These are always Bynk's: one already on the account is adopted. In a named environment the name keeps its hash and cuts its slug to fit, so it is not always the default name with `-<environment>` added. In `--format json`, `"event_queues": [{"action", "queue", "role"}]`, present only for a context with subscribers. An orphaned one (`orphan event queue <name>`, `"orphans": {"event_queues": […]}`) is deleted only by `--prune --force`, since it may still hold undelivered events, and only when its backlog was read and found empty: before deleting, Bynk asks Cloudflare's GraphQL Analytics API (`queueBacklogAdaptiveGroups`, an average per minute that lags, so approximate) for the last 30 minutes. A queue with any backlog is kept, with the size and a note that it is approximate, and so is one whose backlog could not be read (a token without "Account Analytics: Read", an error, an unexpected answer); each fails the run once the rest are pruned. `--prune-backlog` deletes them anyway, and Cloudflare then drops the queued messages for good. |
| `durable object <Class> (<storage>; advisory — Cloudflare reconciles it)` | One line per Durable Object class (each agent) the push declares in the config's `exports` map. **Advisory**: Cloudflare compares the declared classes with the Worker's namespaces on every deploy and creates what's missing, and `bynk` keeps no record of them, so this states what the push will declare, never which namespaces already exist. In `--format json` it is `"durable_objects": [{"class": …, "storage": "sqlite", "reconciled_by": "Cloudflare"}]`. |
| `request traces sampled at <rate> of requests` | The environment's `[deploy.environments.<env>] trace_sample`: its deployed Workers record that fraction of requests, read with `bynk tail --format json`. Absent when the environment records none. In `--format json`, `"trace_sample": 0.01`, present only then. |
| `deploy\|redeploy <worker>` | The Worker is pushed; `redeploy` when the ledger has pushed it before. |

**What a push records about how it was built.** Each Worker pushed is recorded, in its
`bynk.deploy.lock` record and in the deploy facts its version carries, with `build` and
`trace_sample`. `build` is a 16-character identity of the `.bynk` sources the Worker's
source maps name (their text, with the compiler's version): the same sources give the
same `build` on any machine (a source outside the project, such as a sibling path dependency, counts by its path from the project root), and it does not change with tracing or the environment; maps that tools leave in dot-directories such as `.wrangler` are not read.
`trace_sample` is the sampling rate the Worker's build used (the plan's), in parts per million
(`10000` is 1%), and is absent when it records no requests. Both are optional: a Worker
last pushed by an older `bynk` has neither, and an older `bynk` reading a lock that has
them ignores them. They describe the last deploy recorded in the lock, not whatever is
live now.

**Checked against the account.** The plan's `create` comes from
`bynk.deploy.lock`. When the plan would create something and
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` are set, `deploy` (and
`--dry-run`) also lists what the account already holds of those kinds. An R2
bucket, D1 database, Vectorize index or queue of the same name is planned as
`reuse`, since the deploy uses it rather than making another. A queue the
context only sends to becomes `create` or `reuse` instead of `create or reuse`.
A KV namespace of the same title is a warning: Cloudflare refuses a second
namespace of one title, so the deploy cannot create it. The token needs read
access to the kinds listed. Without the variables, the plan stays the ledger's
and a note says so. A listing that fails is a warning, never a failure.

**Credentials for account resources.** The push runs through wrangler, so
`wrangler login` is enough for it. Creating or deleting a KV namespace, creating
an R2 bucket or a D1 database, and every Vectorize and queue call, go through Cloudflare's
API, as Hyperdrive and the linked kinds already do. That needs
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, the token with "Workers KV
Storage: Edit", "Workers R2 Storage: Edit", "D1: Edit", "Vectorize: Edit" or
"Queues: Edit" for the kinds it touches. A project with a `Vectorize` or a queue
needs them on every deploy, because each deploy checks its indexes and queues. When a step needs them,
`deploy` checks for both after the plan and before the confirmation, and
refuses, with nothing created, naming the missing variable and the permission.
A run that needs nothing asks nothing: a redeploy of a project with no Vectorize
index and no queue, whose namespaces, buckets and databases are all recorded,
works with `wrangler login` alone. D1 migrations
still run through wrangler.
In that case the check that a recorded namespace still exists on the account is
skipped, and the plan notes it.

Each context's Cloudflare ids and its deployed state are recorded in the
committed, secret-free `bynk.deploy.lock` at the project root, written as each
resource lands. A recorded id is reused on later deploys. CI refuses to create an
unrecorded namespace, the bare one or any derived instance's; provision it
locally and commit the lock file first. That
refusal covers KV alone — a queue is addressed by the name in your source, so CI
creating one strands nothing.

A run is **resumable, not transactional**: a failure stops the run, keeps and
records what already landed (there is no rollback), and names what did not. A
re-run re-pushes in the same order — it does not skip contexts already live, so
a changed context always ships; the plan reports those as `redeploy`.

### Gradual deployments

`--percentage N` and `--promote` roll a release out to a share of the traffic first, using
Cloudflare's own gradual deployments. The guide, [Roll out a release
gradually](/book/guides/projects-build-and-deployment/gradual-deployments/), is the workflow; this is the reference.

A **split** is two versions of one Worker serving at once: the **stable**, which was live, and the
**candidate**, the new build. `--percentage N` uploads the candidate and routes `N` percent of the
traffic to it. Running it again for the same build with another number only changes the share (an
**adjust**), and a run cut short is finished by running it again (a **resume**). `--promote` makes the
candidate the only version, at 100%, without building, provisioning or running a migration. They apply to every
Worker of the project, or to the Workers `--context` or `--worker` selects, and each Worker is
judged on its own.

`--percentage` and `--promote` do not go with each other, or with the flags that change something a
split cannot carry: `--move-agent`, `--accept-fresh-agent`, `--cancel-move`, `--prune`,
`--secrets-file`, `--secret`, `--force`, `--confirm-delete` and `--confirm-jurisdiction`. `--accept-schema-ahead`
goes with `--percentage` alone. A value outside 1 to 99 is refused when the arguments are read.

A Worker that cannot be split safely is refused, naming the construct and with a
[`bynk.split.*`](/reference/diagnostics/) code, before anything is uploaded; `--dry-run` refuses it too, and
`--yes` never overrides a refusal. The set of constructs that may be split is closed: one that
has not been audited is refused.

**What can split across a service binding.** Every pair of versions that can meet across a service
binding (a caller's candidate against a callee's stable, a stable caller against a callee's
candidate, and the reverse) is checked. A callee accepts a caller's contract only when it is a
hash that callee version provides, or one `bynk.contracts.lock` records it as accepting. A split of
a callee builds its **candidate** accepting the contracts its stable callers were compiled against,
when the change is compatible: they are added to `bynk.contracts.lock` (a file you commit; the run
says `bynk.contracts.lock changed: <n> accepted contract(s) added for <worker>; commit it`, and the
plan's JSON carries `lock_changed`), and the ledger's split entry records exactly which it added. A
promote leaves the lock alone (it says so, and the plan's JSON carries `lock_missing`, if the lock on disk lacks them; an unreadable lock is `bynk.split.lock_unreadable`). A split that stopped before it uploaded anything is settled by `bynk revert`, which changes nothing on the account, and `bynk revert` removes
exactly what the split added (and deletes the file when that leaves it with nothing in it). So `--percentage` of a callee alone (`--worker` or `--context`) goes
ahead when its contract changed compatibly. A project-wide `--percentage` also splits the caller, whose
**candidate is pinned** to the callee's candidate: it is uploaded with a `BYNK_SPLIT_PINS` variable
(callee script → candidate version id), the emitted runtime sets `Cloudflare-Workers-Version-Overrides`
on its calls, and the ledger records the pins; only an edge whose contract changed is pinned. The
candidate callee then serves about `N(2 − N/100)` percent of the project's own calls (19% at 10%), not `N`. A pair nothing
covers is refused: a candidate caller whose callee is not split as `bynk.split.contract_callee_fixed`,
one built against a contract the callee's candidate does not accept as
`bynk.split.contract_not_accepted`, a pin that no longer names the callee's candidate as
`bynk.split.pin_stale`, pins too large for a variable (5,120 bytes) as `bynk.split.pins_too_large`, a
breaking change as `bynk.split.contract_breaking`, and one whose shapes are not on record as
`bynk.split.contract_unknown`; foreign callers are held to the same rule. A pair that already meets
at the same two hashes as the stable versions do (a callee deployed ahead of a lagging caller) is not
a new mismatch and is allowed. A promote does not re-upload, so a promoted caller keeps its pins (the
ledger records them on the Worker): a later split of the callee warns, `bynk.split.pin_baked`, when
a pin names the version the callee serves, and says to redeploy the caller. `bynk revert --worker` of
a callee a split candidate caller is pinned to is refused, `bynk.revert.split_pinned`, naming the
caller. A candidate callee built before a stable caller expected a contract is refused for that
caller, `bynk.split.contract_not_accepted`. A different Worker deployed with `--context` while a split
is open is held to both versions of the callee and is reported as `bynk.deploy.contract_skew`, not as
`contract_not_accepted`. The plan's JSON carries `effective_share` (`(100 − M)·N/100 + M` for the callee
routed `N`% and its pinned caller `M`%, which is `N(2 − N/100)` when equal, all in percent; labelled `calculated`) on a
pinned callee's entry. A split reads the account even for `--dry-run`, so it needs
`CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` (`bynk.split.credentials_missing`).

**A plain deploy while a Worker is split.** A deploy without `--percentage` or `--promote` would
replace the split with 100% of the new build, which is the sudden rollout a split exists to
avoid, and would end it in the account without anyone choosing to. A real run is refused for each
split Worker, with `bynk.split.open`, and the refusal names the three ways out: `--promote` it, `bynk revert`
it, or `--percentage` again for the same build. A `--dry-run` or `--plan` is not refused: it
carries the same text as a warning (in the JSON `warnings`, and on stderr in the short format) so that
the plan predicts what the real run does. Workers that are not split deploy as usual, and a `--context` deploy of a
Worker that only binds to a split one is not refused when the pair checks pass. Those checks hold the
deploy to both versions of the split Worker: a callee is judged against the candidate's `expects` as
well as the stable's.

**The JSON plan's `splits`.** With `--format json`, the plan carries a `splits` array, one entry per Worker
that is split or would be, and the key is absent when there is none:

| Field | Meaning |
|---|---|
| `worker` | The Worker by its deployed name, as `order` names it. |
| `contexts` | The contexts the Worker hosts (several for a group); empty when the project no longer declares it. |
| `state` | `open`, `would_start`, `would_adjust`, `would_promote` or `would_revert`: see below. |
| `stable` | The Cloudflare version id serving `100 - percentage` of the traffic. |
| `candidate` | The version id serving `percentage`. Absent for a `would_start` that would upload the candidate; present for a `would_start` that resumes a candidate already uploaded (recorded at 0%). |
| `percentage` | 0 to 99; 0 is "uploaded, not routed". For `would_start`, the share the run asks for. For `would_adjust`, the share now; the one asked for is `requested`. |
| `source` | `ledger` (what `bynk.deploy.lock` records) or `account` (what the account was read to say). |
| `requested` | `would_adjust` only: the percentage the run asks for. |
| `ledger_agrees` | `would_revert` only: whether `bynk.deploy.lock` records this very split. Omitted otherwise. |

| `state` | Meaning |
|---|---|
| `open` | The Worker is split. From the ledger when the run reads no account (a plain plan), from the account when it does. |
| `would_start` | `--percentage` would upload a candidate and route to it. |
| `would_adjust` | The same candidate is split already, and the run would change its share. |
| `would_promote` | `--promote` would make the candidate the Worker's only version. |
| `would_revert` | [`bynk revert`](#bynk-revert) would put the Worker back to its stable. Only in a revert's plan. |

A refusal is an entry of `refusals` with its `bynk.split.*` `code` and the Worker it is for, as for every other
refusal; `--dry-run` and the real run give the same ones.

**The ledger's `splits` table.** An open split is recorded in `bynk.deploy.lock`, beside the Worker's own
record, under its environment and Worker key:

```toml
[environments.default.splits.shop-orders]
stable = "9b1c…"
candidate = "4e7a…"
percentage = 10
```

| Field | Meaning |
|---|---|
| `stable` | The version id serving `100 - percentage` of the traffic. |
| `candidate` | The version id serving `percentage` of the traffic. |
| `percentage` | An integer from 0 to 99; a lock with any other value is refused when it is read. 0 means **uploaded, not routed**: the candidate exists and no traffic reaches it, never a live 0% deployment. |
| `deployment` | The id of the deployment that made the split. |
| `contracts`, `expects`, `foreign`, `contract_owners` | What the candidate provides, expects, allows foreign callers to call, and which context owns each contract: the candidate's counterparts of the Worker's own record, which a promotion moves into it, so the next push compares against what serves. |
| `build`, `trace_sample` | The candidate's build identity and its trace sampling rate in parts per million. |

Every field after `percentage` is omitted when empty. Writing a split does not change the lock's `version`, and a lock with no split is written exactly as before. An older `bynk` still reads a lock with a split and may write it back without the record; the split then stays open in the account unrecorded, which a current `bynk` detects and refuses to act past. **The account is the truth, the ledger is the
record**: a run reads the account before it acts and the two are reconciled, never trusted blindly. A split the
ledger records and the account no longer has (it was promoted or put back outside bynk) is
cleared by [`bynk lock forget-split`](#bynk-lock-forget-split), which changes no code; a `bynk revert` also removes the record, but only as part of
rolling the Worker back to its previous deployment. A split the account has and the ledger lost is read from the account's history
by `bynk revert`.

**Exit code** — `0` on a successful plan or deploy, and on a clean Ctrl-C stop.
A Wrangler failure exits with **Wrangler's own exit code** — the first one to
fail, since the run stops there — so a CI job reads the same code it would from
`wrangler deploy` directly. The driver's own failures exit `1`: missing tools or
authentication, declined confirmation, compilation failures, an unrecorded CI
resource, a `--context` whose dependency was never deployed, and a `--context`
whose live dependency has drifted from the contract it was compiled against
(`bynk.deploy.contract_skew`) — deploying that would ship a caller its callee
rejects on every call — or whose new build no longer provides what a live
caller was compiled against (the same code, from the callee's side), and a build that breaks a declared foreign caller's pin
in `bynk.foreign.toml` (`bynk.deploy.foreign_contract_skew`; see
[TypeScript client](/reference/typescript-client/#pins)).

---

## `bynk check`

Type-check a `.bynk` file or project without writing compiled output. Runs the
compiler pipeline **in-process**.

A project with dependencies is resolved first, as for every command that
compiles one. The first `bynk check` creates `bynk.lock` (at the workspace root
for a workspace member) and prints `bynk: wrote bynk.lock` on stderr; a later
one writes it again only when the dependency graph changed, and otherwise
leaves the project tree as it was. A git dependency missing from the store is
fetched into it. With `--locked` it fails instead of writing the lock, as
`cargo check --locked` does for `Cargo.lock`, and with `--offline` it fails
instead of fetching.

```text
bynk check [INPUT] [--format rich|short|json|ndjson] [--fix[=CODE,…]] [--emit] [--each] [--int-overflow] [--env NAME] [--locked] [--offline]
```

| Argument | Default | Meaning |
|---|---|---|
| `INPUT` | `.` | A `.bynk` file, or a project root directory (a `bynk.toml` or `src/` subdir selects project mode; otherwise the directory is itself the source tree). A directory with no `bynk.toml` or `src/` of its own, inside a project's `[paths] include` trees, is checked as that project, so `bynk check src` reads the project's manifest, as `bynk check` does; a `rich` run notes which project it checked. A directory outside those trees is checked as itself. `--fix` edits only the directory named. |
| `--format` | `rich` | `rich` is the source-context rendering; `short` emits one terse `path:line:col: severity[category]: message` line per diagnostic, for the VS Code problem-matcher, CI, and scripts. `json` and `ndjson` write the diagnostics as data on stdout: see [Machine-readable diagnostics](#machine-readable-diagnostics). In `rich` and `short`, `path` is the file as you'd type it from the working directory (the input you passed, joined with the file's place in it), the same path `fmt` reports. `rich` is coloured as [`--color`](#colour) says: by default only when stderr is a terminal and `NO_COLOR` is unset or empty; `FORCE_COLOR` or `CLICOLOR_FORCE` set to anything but empty or `0` colours it without a terminal (for `less -R` or a CI log); `0` doesn't turn colour off on a terminal, `NO_COLOR` does, and it wins over both. `rich` cuts a source line longer than 400 bytes to a window around its labels, marked `…`. |

| `--fix[=CODE,…]` | off | Apply the machine-applicable fix suggestions to the sources, in place, before checking. With `=CODE` (comma-separated, or repeated), only those diagnostic codes' fixes. See [Applying fixes](#applying-fixes). |
| `--emit` | off | After a passing check, generate the Workers TypeScript into a temporary directory and type-check it with `tsc`. See [Type-checking the generated code](#type-checking-the-generated-code). Needs a project directory, and `tsc` (with Node.js). |
| `--each` | off | Check each project directly inside a directory that has no `bynk.toml`. See [A directory of projects](#a-directory-of-projects). |
| `--int-overflow` | off | Also list the multiplications that can leave the `Int` range. See [Finding multiplications that can overflow](#finding-multiplications-that-can-overflow). Needs a project directory. |
| `--env NAME` | `default` | The environment whose `[env.<name>.vars]` values the project's [`env(…)` constants](/reference/constants/#values-that-differ-per-environment) take: its own table, then `[vars]`, then each constant's default. |

**Exit code** — `0` when the input type-checks (warnings are surfaced but do not
fail the build, per the [diagnostics rule](#exit-codes-and-diagnostics));
non-zero on any error-severity diagnostic.

**At a workspace root** — `INPUT` naming a
[workspace root](/book/guides/projects-build-and-deployment/layout/#workspaces)
checks every member, in path order. `rich` heads each member's report with a
`── packages/money ──` line; `short` adds no headers, and its paths are relative
to the working directory, so they stay unambiguous across members. Every member
is checked even when an earlier one fails, and the exit code is non-zero if any
member fails.

### Machine-readable diagnostics

`--format json` writes one JSON document to **stdout**, and `--format ndjson`
writes the same diagnostics one per line, followed by a summary line. Stderr
stays empty unless something other than a diagnostic went wrong, and the exit
status is the one `rich` and `short` give: non-zero on any error, `0` on warnings
and hints alone.

```json
{
  "version": 1,
  "diagnostics": [
    {
      "code": "bynk.given.undeclared_capability",
      "severity": "error",
      "file": "src/relay.bynk",
      "start": { "line": 19, "column": 5, "byteOffset": 231 },
      "end": { "line": 19, "column": 9, "byteOffset": 235 },
      "message": "capability `Beta` is used but not listed in the handler's `given` clause",
      "labels": [],
      "notes": ["add `Beta` to the handler's `given` clause so the dependency surface is visible at the declaration site"],
      "fixes": [
        {
          "message": "add `Beta` to the `given` clause",
          "applicability": "machine",
          "edits": [
            {
              "file": "src/relay.bynk",
              "start": { "line": 18, "column": 32, "byteOffset": 224 },
              "end": { "line": 18, "column": 32, "byteOffset": 224 },
              "replacement": " given Beta"
            }
          ]
        }
      ]
    }
  ],
  "summary": { "errors": 1, "warnings": 0, "hints": 0 }
}
```

| Field | Meaning |
|---|---|
| `version` | The schema version, `1`. A change that removes or reshapes a field bumps it; an added field does not, so read the fields you need and ignore the rest. |
| `diagnostics` | Every diagnostic, **hints included** (a terminal hides them), in file order and then position order. A project-level problem with no file sorts last. |
| `code` | The stable [diagnostic code](/reference/diagnostics/), such as `bynk.types.type_mismatch`. |
| `severity` | `error`, `warning` or `hint`. |
| `file` | The file as you'd type it from the working directory, with `/` on every platform, the same path `short` and `fmt` report. `null` for a diagnostic with no file. |
| `start`, `end` | Where the diagnostic points, or `null` with no file. `line` and `column` are 1-based; `column` counts **UTF-16 code units**, the unit the Language Server Protocol and JavaScript string indices use, so an astral character such as `🦀` is two. `byteOffset` is the 0-based byte position in the file, for a consumer that slices the bytes. |
| `message`, `notes` | The primary message and the further notes the `rich` rendering prints. |
| `labels` | Secondary spans, each with `message` and its own `file`, `start` and `end`: a label can lie in another file of the same unit (a duplicate's "previously declared here"). A label into a built-in unit names it by its bare identity path (such as `bynk.bynk`), which is not a file on disk. They are `null` when that file's text isn't available. |
| `fixes` | Suggested changes. Each has a `message`, an `applicability` and `edits`, each edit replacing the span `start`–`end` of its `file` with `replacement` (empty deletes; an empty span inserts). `machine` means the fix is exactly right in itself; `suggested` means a person should read it first, because it holds placeholder text or changes what the program means. `applicability` is the suggestion's own, not a promise that [`--fix`](#applying-fixes) takes it: `--fix` also skips a hint unless you name its code, and leaves alone a diagnostic that offers more than one candidate fix, where two alternatives would conflict. A tool that applies fixes itself should apply one per diagnostic. |
| `summary` | The count of `errors`, `warnings` and `hints`, which add up to the length of `diagnostics`. |

In `ndjson` each diagnostic line is the same object with `"type": "diagnostic"`
and `"version": 1` ahead of its fields, and the last line is
`{"type":"summary","version":1,"errors":…,"warnings":…,"hints":…}`. Every line is
meaningful on its own, so a consumer can stream.

At a [workspace root](/book/guides/projects-build-and-deployment/layout/#workspaces)
the members' diagnostics come as one document, with paths relative to the
working directory and no member headers. `--emit` has no machine format (its
findings are `tsc`'s), so `--emit` with `json` or `ndjson` is refused. A run that
cannot start on an input (a `bynk.toml` that doesn't read, a file that doesn't
exist) writes its reason to stderr and **nothing** to stdout, so "nothing was
checked" is never mistaken for "nothing was found". `--fix` runs first, as it
does for every format, and the document reports what remains.

#### Read diagnostics in CI

Gate on the exit status, and read the document for the detail. With
[`jq`](https://jqlang.org/), list only the errors as `file:line:column: code`:

```sh
bynk check --format json > diagnostics.json || status=$?
jq -r '.diagnostics[] | select(.severity == "error")
       | "\(.file):\(.start.line):\(.start.column): \(.code)"' diagnostics.json
exit "${status:-0}"
```

Count the warnings a pull request leaves, without failing on them, with
`jq '.summary.warnings' diagnostics.json`; list each diagnostic that offers a
`machine` fix once with
`select(any(.fixes[]; .applicability == "machine"))`. An `ndjson` stream pipes
straight into `jq -c 'select(.type == "diagnostic")'`.

### A directory of projects

A directory with no `bynk.toml` at or above it, but projects below it (a
repository of independent examples, say), is not a project, so `bynk check`
refuses it and names them. `--each` runs the check over each project directly
inside it instead, exactly as at a workspace root whose `members` is `["*"]`:
a `── alpha ──` header per project, every project checked, and a non-zero exit
if any fails. It is opt-in, so a command typed in the wrong directory never
quietly runs a dozen projects.

- **Which projects.** The immediate subdirectories that hold a `bynk.toml`, in
  name order. A project inside a project is that project's own business, and
  `out`, `node_modules` and hidden directories are never projects. A
  subdirectory with `.bynk` files but no `bynk.toml` is skipped, with a note
  naming it; one with none is skipped quietly. If projects exist only deeper,
  `--each` names them and asks for the directory that holds them.
- **Where it applies.** Only to such a directory. At a workspace root it changes
  nothing, since the root already runs each member. At a project, inside one, or
  on a single file it is an error, so the flag never silently does nothing, and
  `.bynk` files directly in the directory are refused, as at a workspace root.
- **Each project stands alone.** It resolves its own `bynk.toml`, lock and
  dependencies, as when run by itself. Path dependencies *between* projects work
  as they do when each is run alone, but a dependency's own path dependencies
  are honoured only inside a real workspace: add the root manifest for that.
- **`--fix` and `--emit`** work across the projects, as across workspace members.

`bynk test --each` does the same for [`bynk test`](#bynk-test), and `bynk fmt`
needs no flag, since it already formats a directory of projects. `build`,
`compile`, `deploy` and the other commands that act on one project do not take
`--each`.

### Type-checking the generated code

A program that passes `bynk check` should always produce TypeScript that `tsc`
accepts. When it does not, that is a bug in the compiler, and `bynk check --emit`
finds it without running any tests: it generates the Workers output into a
temporary directory (nothing is written to your project), runs `tsc --noEmit`
over it, and reports a failure as `bynk.codegen.tsc_failed` at the Bynk source
line the failing generated line came from, with the TypeScript error and the
generated line attached. The exit code is non-zero.

```sh
bynk check --emit
```

It is off by default because it is far slower than a check and needs `tsc` (with
Node.js) on your path; without `tsc` it fails with install guidance rather than
passing silently. The editor's checks never run it. `bynk test` reports the same
diagnostic when its own `tsc` step fails. Please
[report](https://github.com/bynk-lang/bynk/issues) any `bynk.codegen.tsc_failed`
with its output.

### Finding multiplications that can overflow

A `*` on `Int` or `Duration` whose result is past ±(2^53 − 1)
[faults](/reference/operators/#int-overflow). `bynk check --int-overflow` lists
the ones whose operands' types do not rule that out, the project's own first and
then each dependency's:

```sh
bynk check --int-overflow
```

```text
1 multiplication whose operands' types allow a result past ±(2^53 − 1), which faults

this project
  src/reports.bynk:12:15: days * 86400000

Refine an operand (`Int where InRange(0, 1000)`) to bound a product and take it off this list.
Sums are not listed: check any that add up a very large number of large values.
```

A product is left out when literals, constants, refinements (`InRange`,
`Positive`, `NonNegative`, `AtLeast`, `AtMost`), `length()`, or `/` or `.mod(n)` by a
positive number keep it in range, directly or through a local `let`. An entry is a place to look, not a problem:
many are bounded by data the compiler cannot see. So the listing does not change
the exit code, and an ordinary `bynk check` says nothing about them. Leave a product
that real data can't take past the range as it is. There is nothing to mark, and it
stays on the list the next time you ask.

This one is in range and still listed, because the listing does not follow a list's
elements into a lambda. It can be written so that it does:

| Listed | Not listed |
|---|---|
| `[7, 30, 90].map((days) => days * 86_400_000)` | the same over a `List` of a bounded type, such as `Int where InRange(1, 365)` |

The listing goes to stdout and the check's own warnings and errors to stderr, so in a
project with many warnings `bynk check --int-overflow > products.txt` keeps the two
apart. A check that fails prints no listing in any format, and exits non-zero: it has not
looked at the whole project, so a listing could be short or empty when it should not be.

`--format short` prints one `path:line:col: int-overflow: source` line for each,
and `--format json` one document, whose `int_overflow` array holds an object with
`package` (`null` for the project's own), `file`, `line`, `column` and `source`.
The option does not combine with `--format ndjson`, `--fix`, `--emit`, `--each`
or `--unsafe-html`.

### Applying fixes

`--fix` writes the compiler's own fix suggestions back to your files, then
reports what is left as an ordinary `check` does. It is the command-line form of
the editor's [fix all](/reference/tooling/bynk-lsp/#on-save) (`source.fixAll.bynk`),
and takes exactly the fixes that action takes: a fix from a diagnostic that
offers exactly one machine-applicable fix, never a choice between candidates and
never one with placeholders for you to fill in.

```sh
bynk check --fix
bynk check --fix --format short
bynk check --fix src/shop.bynk
bynk check --fix=bynk.given.unused_capability
```

- **`--fix=<code>` takes one migration at a time.** `--fix=bynk.types.inverted_range`
  takes only the fixes of that code, and `--fix=<a>,<b>` (or `--fix=<a> --fix=<b>`)
  of several; the value needs the `=`. Use it where an upgrade note names a code.
  Naming a code asks for its fixes, so a hint `check` hides (such as
  `bynk.parse.let_else_staircase`) is fixed when you name it, and plain `--fix`
  still leaves hints alone. An editor-only quick fix, one that changes meaning
  you must choose, is never taken. A code that is not a real diagnostic code is
  refused before anything is read, naming the nearest real one; a real code with
  nothing to fix writes nothing. The rest of the rules below apply unchanged.
- **It repeats until nothing more applies.** A fix can expose another fixable
  diagnostic (adding a capability to an agent handler's `given` makes a provider
  that calls it short of the same capability), so each round re-checks the
  edited text and takes what is now fixable, up to ten rounds.
- **It writes nothing unless the whole run is sound.** Every round runs in
  memory and the files are written once it settles. If a round would introduce an
  *error* that has no single machine-applicable fix, or the fixes are still
  being applied after ten rounds (two fixes undoing each other), the run names
  the problem, writes nothing, and exits non-zero. A warning or a hint never
  stops a run, including one the fix reveals (a file that did not parse had its
  later lints held back until a fix made it parse): it is reported as `check`
  reports it. The report of the diagnostics that remain follows as usual.
- **It writes only files that change, in place, and does not format.** A file
  with nothing to fix keeps its modification time. Run [`bynk fmt`](#bynk-fmt)
  afterwards if you want both. One line per file written precedes the report:
  `fixed: src/shop.bynk: bynk.given.unused_capability ×3`, naming each code
  and how many of its diagnostics were fixed.
- **A directory you cannot write to** is only noticed when its file is written, so a
  failure there can come after earlier files were written.
- **There is no dry run.** Review with `git diff` and undo with `git checkout`.
- **At a workspace root** every member is planned first, in path order, and
  files are written only if every member's plan is accepted. One refused member
  writes nothing anywhere and fails the run. Members are planned independently,
  so they do not see each other's fixes: if a fix in one member changes
  something another depends on, the second member can be left with a new problem
  that `check` then reports, and `git checkout` undoes the run.

The exit code is that of the check that follows: success only if no error
remains.

---

## `bynk build`

Build a project into its output directory, taking its settings from
[`[build]`](/reference/tooling/manifest/#build) in `bynk.toml`. `bynk build` on its own
equals `bynk compile . -o out` for a project with no `[build]` table.

```text
bynk build [INPUT] [--out DIR] [--target bundle|workers] [--platform cloudflare|node|browser] [--emit ts|js] [--profile dev|release] [--env NAME] [--format short|json] [--locked] [--offline]
```

| Argument | Default | Meaning |
|---|---|---|
| `INPUT` | `.` | A project directory. A single `.bynk` file is `bynk compile`'s. |
| `--out`, `-o` | `[build] out`, else `out` | The output directory. |
| `--target` | `[build] target`, else `bundle` | `bundle` builds one deployment unit; `workers` builds one Worker per context. |
| `--platform` | `[build] platform`, else `cloudflare` | The surface binding. |
| `--emit` | `[build] emit`, else `ts` | `ts` or `js`. |
| `--profile` | `release` | `release` builds without contract checks, the same bytes `compile` writes; `dev` builds with them. [`[profile.<name>]`](/reference/tooling/manifest/#profilename) overrides a profile's `contracts`. |
| `--env NAME` | `default` | The environment whose `[env.<name>.vars]` values the project's [`env(…)` constants](/reference/constants/#values-that-differ-per-environment) take: its own table, then `[vars]`, then each constant's default. |
| `--format` | `short` | `short` prints the normal success line; `json` prints one document (`target`, `out`, `workers`) whose `workers` entries, present for `--target workers`, carry each Worker bundle's `size`, with `raw_bytes`, `gzip_bytes`, up to five `largest_modules`, and a `limit_bytes` that no release sets yet (see [`bynk deploy --plan`](#bynk-deploy)). A `size` is left out, with a warning on stderr, when no installed Wrangler could bundle that Worker. A single `bundle` build has no `workers` entries. |

Each setting is the flag, else the `[build]` key, else the default. On success
`build` prints one line, `bynk: built <target> -> <out>` (a build that is not the plain release one adds its profile: `built bundle (dev profile, contracts on) -> out`); warnings print as
`compile` prints them.

`build` infers from the project; [`compile`](#bynk-compile) is told. `compile`
never reads `[build]`, which keeps the editor's *Show Compiled Output* view from
changing with the manifest. `bynk dev`, `bynk deploy` and `bynk test` read only
`package_manager` from it. `bynk test` reads `[profile.dev]` and `bynk deploy` checks `[profile.release]`
(see [`[profile.<name>]`](/reference/tooling/manifest/#profilename)). See [build progress](#build-progress) for the
per-context lines `build` prints on a terminal.

---

## `bynk compile`

Compile a project to TypeScript in a directory, **in-process**. It also serves the editor's **Show
Compiled Output** view; for a build you deploy, use [`bynk dev`](#bynk-dev) or
[`bynk deploy`](#bynk-deploy).

```text
bynk compile [INPUT] --output DIR [--target bundle|workers] [--platform cloudflare|node|browser] [--emit ts|js] [--sources-stdin] [--env NAME] [--locked] [--offline]
```

| Argument | Default | Meaning |
|---|---|---|
| `INPUT` | `.` | A project root directory, or one `.bynk` file. |
| `--output`, `-o` | | The output root (the output file, for a single-file input). Each module is written under it with its source map beside it (`greet.ts` and `greet.ts.map`). |
| `--target` | `bundle` | `bundle` builds one deployment unit; `workers` builds one Worker per context. |
| `--platform` | `cloudflare` | The surface binding: `cloudflare`, `node`, or `browser` (`bundle` only). |
| `--emit` | `ts` | `ts` writes typed TypeScript; `js` writes the same modules with types stripped. |
| `--sources-stdin` | off | Compile unsaved buffers: read a JSON object `{ "<absolute path>": "<text>" }` from stdin and layer it over the project's sources, so the overlay wins over the files on disk. A `.bynk` path inside the project that the build did not read is added, as an unsaved new file; a path outside the project, or one that is not a `.bynk` file, is an error and nothing is built. |
| `--env NAME` | `default` | The environment whose `[env.<name>.vars]` values the project's [`env(…)` constants](/reference/constants/#values-that-differ-per-environment) take: its own table, then `[vars]`, then each constant's default. |

`--sources-stdin` makes the run a **preview build**: `bynk.schema.lock` is
neither read nor written, so nothing changes outside `--output`. Only `.bynk`
sources can be overlaid; a `bynk.toml` edit is read from disk.

---

## `bynk client`

Write a typed TypeScript client for the project's `from http` services, as one
module a front end imports (experimental): one function per route, the
boundary types as TypeScript types (an optional value is `T | null`), the server's
refinement checks on the way out and on the way in, and a union of each route's own
responses keyed by `status`. The module inlines a small browser-safe runtime. The
surface is in the [HTTP client reference](/reference/http-client/), and a
recipe in [Generate a typed client for your front end](/reference/tooling/bynk-client/).

```text
bynk client [INPUT] [--service NAME]... [--out PATH] [--layout file|dir] [--check] [--locked] [--offline]
```

| Argument | Default | Meaning |
|---|---|---|
| `INPUT` | `.` | A project directory, or any path inside one. |
| `--service` | every service | Generate only this `from http` service, as `Name` or `unit.Name`. May be given more than once. |
| `--out`, `-o` | stdout | Write the client to this path instead of stdout: a file, or with `--layout dir` a directory. |
| `--layout` | `file` | `file` writes one module; `dir` writes `index.ts`, `types.ts`, `codecs.ts` and `runtime.ts` into `--out`. |
| `--check` | off | Write nothing. Compare the client at `--out` with the one the project generates, and exit non-zero, naming the first differing line, when it is stale or missing. The CI drift gate. |

A flag left out takes its value from [`[build.client]`](/reference/tooling/manifest/#buildclient)
in `bynk.toml`, when the project has one, so `bynk client --check` needs no
arguments there. `bynk build` writes the client that table names.

The project must check clean; otherwise the command lists the errors and writes
nothing. It exits non-zero when the project has no `from http` service, when
`--service` names none, when `--check` or `--layout dir` has no path to work on,
when two routes of a service would share a function name,
and when every selected route is one this version cannot represent. A route it
cannot represent (a `@raw` body, a raw `query` or `cookies` view, a raw or streamed
response, a request-signature route, an `Option` inside a `Map`, `Set` or `Result`) is
named on stderr and left out.

---

## `bynk openapi`

Write an [OpenAPI 3.1](https://spec.openapis.org/oas/v3.1.0) document for the
project's `from http` services: paths and methods from the routes, path
parameters and the request body from the handler's params, and responses keyed
by the status codes the handler can return. Schemas come from the same boundary
derivation the emitted codecs use, so a refinement becomes the JSON Schema
constraint it re-validates. The mapping and a recipe are in
[Publish your service's OpenAPI](/reference/tooling/bynk-openapi/).

```text
bynk openapi [INPUT] [--service NAME] [--out FILE] [--format json|yaml] [--locked] [--offline]
```

| Argument | Default | Meaning |
|---|---|---|
| `INPUT` | `.` | A project directory, or any path inside one. |
| `--service` | every service | Document only this `from http` service, as `Name` or `unit.Name`. |
| `--out`, `-o` | stdout | Write the document to this file instead of stdout. |
| `--format` | `json` | `json` or `yaml`. Defaults to `yaml` when `--out` ends in `.yaml` or `.yml`. |

The project must check clean; otherwise the command lists the errors and writes
nothing. It exits non-zero when the project has no `from http` service, when
`--service` names none, and when two selected services answer the same method and
path.

---

## `bynk faults`

List the faults of the project's deployed Workers, each at its `.bynk` line. They come
from the project's copy of [Bynk Faults](https://github.com/bynk-lang/faults), a Worker
that collects them in your own Cloudflare account. The command is **experimental**: it
and its output may change in any release.

```text
bynk faults [ID] [--project PATH] [--url URL] [--worker NAME] [--all] [--message] [--format text|json]
```

| Argument | Default | Meaning |
|---|---|---|
| `ID` | the list | The number of one fault, to see its `.bynk` lines and its latest sightings. |
| `--project` | `.` | A project directory, or any path inside one. |
| `--url` | [`[faults] url`](/reference/tooling/manifest/#faults) | Read this copy of Bynk Faults instead, such as production's. |
| `--worker` | every Worker | List only this Worker's faults. |
| `--all` | off | List faults marked as fixed or ignored too. |
| `--message` | off | With `ID`, show the fault's message, which can hold your users' data. |
| `--format` | `text` | `text` or `json`. `json` is Bynk Faults' own answer, with nothing taken out of its text. |

Set the address once, in `bynk.toml`, and the read key in the environment:

```toml
[faults]
url = "https://faults.example.com"
```

```sh
export BYNK_FAULTS_KEY=…   # from `./deploy.sh <folder> --new-read-key`
bynk faults
bynk faults 12
```

The copy needs the read-only API, which came after Bynk Faults 0.1.0. The key goes only
to the address you set, and never through a redirect, so the command can't read a copy
that is behind a sign-in page such as Cloudflare Access.

The list says which Workers have been heard from, and whether Bynk Faults itself had
trouble, so that an empty one can be trusted. The command only reads: mark a fault as
fixed on its page. It exits zero whether or not there are faults, and non-zero when it
couldn't read them.

---

## `bynk forecast`

Forecast what the project will cost on Cloudflare in a month. It reads the routes,
schedules and calls from the code, and the numbers the code can't give from
`forecast.toml` beside `bynk.toml`. The file and the figures are explained in
[Forecast your Cloudflare costs](/reference/tooling/bynk-forecast/).

```text
bynk forecast [INPUT] [--scenario NAME] [--all] [--format text|json] [--prices FILE] [--locked] [--offline]
bynk forecast [INPUT] --init [--locked] [--offline]
```

| Argument | Default | Meaning |
|---|---|---|
| `INPUT` | `.` | A project directory, or any path inside one. |
| `--scenario` | the file as written | Apply this scenario of `forecast.toml`. |
| `--init` | off | Write a `forecast.toml` with a place for each value the project needs, and stop. An existing file is left alone. |
| `--all` | off | List every route, schedule and missing value, not only the first ten. |
| `--format` | `text` | `text` or `json`. `json` adds the cost model, the values and the prices. |
| `--prices` | the shipped table | Use this price table instead. |

It makes no request to Cloudflare. The project must check clean. A value that is
missing is listed and left out of the total, and the command still exits zero.

---

## `bynk token`

Mint a credential for a `Bearer` actor your project declares, to call a guarded
route by hand — `curl` under [`bynk dev`](#bynk-dev), or a smoke test against a
deployment. The actor declares everything a minter needs (HS256, the secret's
name, `sub` as the identity), so you never write a signing script of your own and
the token cannot disagree with the actor's seam.

```text
bynk token [ACTOR] [--sub ID] [--lifetime DURATION] [--expired] [--not-before DURATION] [--claim NAME[=VALUE]]... [--input PATH] [--locked] [--offline]
```

| Argument | Default | Meaning |
|---|---|---|
| `ACTOR` | — | The actor to mint for, as `Name` or `unit.Name`. Omit it to list the project's `Bearer` actors and the secret each reads. |
| `--sub` | required | The identity the token names (its `sub` claim). It is checked against the actor's identity type, refinements included, before anything is signed. |
| `--lifetime` | `1h` | How long the token is valid: a whole number and a unit (`s`, `m`, `h`, `d`), at most `365d`. |
| `--expired` | off | Mint a token that expired an hour ago, to test that the seam refuses it. Not with `--lifetime` or `--not-before`. |
| `--not-before` | — | Make the token valid only from this far in the future (`10m`), to test that the seam refuses it as not yet valid. The lifetime counts from that moment. |
| `--claim` | — | Add a claim: `name` signs `true`, `name=value` signs the string. Repeatable; works for any actor. Not `sub`, `iat`, `exp`, `nbf`, `iss` or `aud`, which `bynk token` signs itself. On a refinement actor it replaces the claim the predicate would have set. |
| `--input` | `.` | A project directory, or any path inside one. |

```console
$ API_TOKEN_SECRET=… bynk token Reader --sub me
eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.…
$ curl -H "Authorization: Bearer $(bynk token Reader --sub me)" http://localhost:8787/me
```

Only the token goes to stdout, on one line, so it composes in `$(…)`. Errors go
to stderr and the exit status is non-zero.

**Not `bynk org token mint`.** That mints a registry *publish* token for
[`bynk publish`](#bynk-publish), from your account. `bynk token` mints a JWT for
an `actor` *this project* declares, and talks to no registry.

**The secret** comes from the environment, under the name the actor declares —
`auth = Bearer(secret = "API_TOKEN_SECRET")` reads `$API_TOKEN_SECRET`. There is
no flag for it: an argument would show in a process listing and in shell
history. A variable that is unset or empty is an error that names it. The secret
is never printed.

**Which actors.** `Bearer` only. A `Signature` actor authenticates a request by
an HMAC over that request's body, so there is no standalone credential to mint;
an `Oidc` actor's tokens are minted by the identity provider, which holds the
private key. Both are refused with that explanation.

**Refinement actors.** `bynk token Moderator --sub ann`, for
`actor Moderator = Reader where claims.getBool("mod") == Some(true)`, signs with the base actor's
secret and carries the claims the predicate needs — the same ones the
[`system` test harness](/reference/testing/) signs for
`by Moderator("ann")`. The predicate may be any of these ordinary
expressions (`claims.get("n") == Some("v")`,
`claims.getBool("n") == Some(true)`, a non-empty string or list test,
`claims.has("n")`, joined by `&&`, `||` and `!`): a boolean claim is signed as a
boolean, a string as a string and a list as an array. A predicate no claims can
satisfy (`claims.has("a") && !claims.has("a")`) is refused. So is a predicate outside
those forms (one over `identity`, say): the error says `bynk token` cannot tell
which claims satisfy it, and asks you to mint with the base actor and pass the
claims with `--claim`. To see the seam answer `403`, mint with the base actor, or
override the claim: `bynk token Moderator --sub ann --claim mod=`.

**The token** is an HS256 JWT with the claims `sub`, `exp`, under
`--not-before` `nbf`, and any `--claim`s — the same header, claims and unpadded base64url the
emitted verifier reads. The project must check clean.

---

## `bynk fmt`

Format `.bynk` source files in place, **in-process**.

```text
bynk fmt [INPUTS]... [--check] [--indent tab|spaces] [--indent-width N] [--max-line-width COLUMNS] [--trailing-comma|--no-trailing-comma] [--no-config]
```

| Argument | Default | Meaning |
|---|---|---|
| `INPUTS` | the enclosing project | Files or directories to format. With none, `bynk fmt` formats the project that holds the working directory: the same files [`bynk check`](#bynk-check) reads for it, so a project's `[paths] include` trees minus `exclude` (a workspace root formats every member), however deep in the project you run it. Outside a project there is nothing to default to, so it stops with `no input files`. A directory formats the `.bynk` files [`bynk check`](#bynk-check) reads for it: a project root's `[paths] include` trees minus `exclude`, or any other directory walked recursively (hidden directories skipped). Pass `-` to read from stdin and write the formatted result to stdout. |
| `--check` | off | Report files that are not already canonically formatted **without writing changes**. Exits non-zero if any file would change. For CI. |
| `--indent` | `[fmt] indent`, else `tab` | Indent with tabs or spaces. Tabs are the default so each reader sets their own width in their editor. |
| `--indent-width N` | `[fmt] indent_width`, else `2` | Spaces per nesting level. Rejected when the run resolves to tabs, where it would have no effect. |
| `--max-line-width COLUMNS` | `[fmt] max_line_width`, else `100` | Soft target line width. A construct wider than this wraps across lines where the grammar allows; one with no break point in it (a long string literal) is left long. |
| `--no-trailing-comma` | off | Omit the trailing comma in multi-line records, sums, list literals and `exports` clauses. `--trailing-comma` is its opposite (and overrides a project's `trailing_comma = false`); the later of the two wins. |
| `--no-config` | off | Ignore the project's `bynk.toml` `[fmt]` section and format to the canonical style plus whatever flags this run passes. |

**Behaviour** — `bynk fmt` and `bynk fmt --check` with no paths cover exactly what `bynk check` compiles, so a CI gate needs no path list to keep up with `[paths]`. Explicit paths, and `-` for stdin, behave as they always did and never fall back to the project. Standard input is read only with `-`: piped text and no paths formats the project and leaves the pipe unread. The project is the nearest `bynk.toml` above the working directory, so inside a workspace member that means the member alone; run `bynk fmt` at the workspace root to format every member. Each file is formatted and rewritten only when it changes; a file
already canonical is left untouched. A file that does not parse is reported and
skipped; the other inputs are still processed. A file named more than once,
directly or through a directory, is formatted once; a directory holding no
`.bynk` file is an error, so a mistyped path cannot pass `--check`. A
[workspace root](/book/guides/projects-build-and-deployment/layout/#workspaces)
formats every member's files, named relative to the working directory.

Line endings aren't a formatting difference. A file with CRLF line endings (a
Windows checkout with `core.autocrlf=true`) whose LF form is canonical passes
`--check` and is left as it is; a file that does need formatting is written
with LF line endings throughout. [`bynk new`](#bynk-new)'s `.gitattributes`
keeps `.bynk` files LF on every platform.

The formatter never deletes your text. When a comment or a `---` documentation
block has nowhere to go in the formatted output, the file is left unchanged and
reported with `bynk.fmt.comment_loss`. A `---` block attaches to nothing when a
blank line separates it from the next declaration, or when what follows carries
no doc (a `uses` or other clause, a service policy, or anything inside a
policy): `bynk check` warns `bynk.parse.orphan_doc_block`, and the formatter
keeps the block where it is, so formatting never attaches it. Remove the blank
line to attach it, or make it a `//` comment. A `//` comment on the same line as
an opening `{` moves onto its own line under the brace, and one on the `=` line
of a sum type moves onto its own line above the first variant. A comment
between `private` and the keyword it modifies (`private // why` above `fn`) has
nowhere to go, so the file is refused; put the comment above `private` instead.

**Where the style comes from** — three layers, each overriding the one before:
the canonical defaults, then the project's `[fmt]` section in
[`bynk.toml`](/reference/tooling/manifest/), then the flags this run passes. The manifest is
found by walking up from each file, so one command may format files from two
projects and give each its own style. `--check` judges files against those
resolved options, so a project on a non-default style has a CI gate that can
pass. `--no-config` skips the manifest layer for a run that wants the canonical
style whatever project it is pointed at; nothing here ever writes to
`bynk.toml`.

Format-on-save in the editor reads the same `[fmt]` section through the same
reader, so the two agree by construction.

**Exit code** — `0` when every input was formatted (or, under `--check`, already
canonical). Non-zero if a file could not be read/written, failed to parse, or
(under `--check`) was not canonical.

---

## `bynk test`

Discover and run a project's test declarations, **in-process**. It still starts the external `tsc` and
`node` for the runner (and `bynk dev` for `--against dev`). Requires `tsc` (with
Node.js) or `tsx` on `PATH`.

```text
bynk test [INPUT] [--each] [--env NAME] [-o OUTPUT] [--no-run] [--require-tests] [--format rich|json|ndjson] [--inspect] [--seed HEX] [--case NAME]... [--suite NAME]... [--coverage] [--against TARGET [--skip-unsupported] [--settle DURATION]] [--smoke [--print] [--smoke-unsafe]] [--no-install] [--update-snapshots] [--mutate [--only DECL] [--max-mutants N] [--mutate-timeout SECONDS] [--mutate-all-suites] [--mutate-fail-under PERCENT] [--changed GIT_REF] [--mutate-jobs N] [--mutate-fast]]
```

| Argument | Default | Meaning |
|---|---|---|
| `INPUT` | `.` | Project root directory. |
| `-o, --output OUTPUT` | `<input>/out` | Where to write the compiled TypeScript test-runner modules. |
| `--no-run` | off | Skip the runner. With `--format rich`, emit the generated test files; with `--format json`, emit a discovery document listing every suite and case without running them. |
| `--each` | off | Test each project directly inside a directory that has no `bynk.toml`. See [A directory of projects](#a-directory-of-projects). |
| `--env NAME` | `default` | The environment whose `[env.<name>.vars]` values the project's [`env(…)` constants](/reference/constants/#values-that-differ-per-environment) take, as for `bynk build`. A suite's `env { … }` is run-time and unaffected. Refused with `--mutate` and `--against`, which would ignore it. |
| `--require-tests` | off | Fail when the project declares no tests. Without it, `bynk test` prints `warning: no tests found in <dir>` on stderr and exits 0; with it that is an `error:` and exit 1 (`error.kind == "no_tests"` under `--format json`). Applies with `--no-run`. At a workspace root, each member must declare a test. |
| `--format` | `rich` | `rich` is the grouped ✓ / ✗ human output; `json` is a single pinned JSON document of results, for tooling; `ndjson` is the same results as a stream of one JSON event per line, written as each suite finishes (see [Streaming results](#streaming-results)). `ndjson` is refused with `--coverage` and `--no-run`, and across a workspace. |
| `--logs` | off | Print every case's console output under its result, passing cases included. In a local run that has a `system` suite, `bynk test` keeps each case's console lines (a Worker's `Logger.*` and `console.*`) until the case finishes and prints them, indented under `logs:`, only for a case that fails; passing cases print none. See [Logs](/reference/testing/#case-logs). A run with no `system` suite, and a remote run (`--against`), capture none. |
| `--inspect` | off | Launch the runner under Node's inspector (`node --inspect-brk`) and print the inspector URL. Requires Node ≥ 22.18 (or ≥ 23.6 unflagged). Does not run `tsc`. |
| `--seed HEX` | random | Root seed for generative `property` tests (e.g. `0x5f3a`). A failing property prints the seed it used; re-running with `--seed <hex>` reproduces the run byte-for-byte. |
| `--case NAME` | — | Run only the test cases named `NAME`, across suites — the filter behind the editor's per-case *▷ Run Test* lens. Repeat the flag to run several cases in one process. See [Selecting tests](#selecting-tests). No effect with `--no-run`. |
| `--suite NAME` | — | Run only the cases of the suite `NAME`, as the JSON document reports it (an integration suite without its prefix). Repeat the flag to select several suites. See [Selecting tests](#selecting-tests). No effect with `--no-run`. |
| `--coverage` | off | After the run, report statement/line coverage attributed to `.bynk` source (rich table, or a `coverage` block under `--format json`). Lines reached only through a `system` case's Workers are not counted; a run that includes `system` cases says so in a note (and `coverage.unmeasured` in JSON). Requires the `tsc → node` path — incompatible with `--inspect` and `--no-run`. |
| `--against TARGET` | — | Run the `system` suites against a real runtime instead of in process: `dev`, a local `bynk dev` the runner starts itself, or a target named under [`[test.targets]`](/reference/tooling/manifest/#test) in `bynk.toml`. See [Running against a deployment](#running-against-a-deployment). Incompatible with `--inspect` and `--coverage`. |
| `--skip-unsupported` | off | With `--against`, skip each `system` case a real runtime can't honour, naming it and why, instead of refusing the run. |
| `--settle DURATION` | `5s` | With `--against`, how long a failing `expect` is retried before it fails, replaying the reads before it (see [Waiting for a real system](#waiting-for-a-real-system)). `500ms`, `5s`, `2m`, or `0` for no retry. |
| `--deployed ENVIRONMENT` | — | With `--against <target>`, take an answer only from the build last deployed to `ENVIRONMENT`, as `bynk.deploy.lock` records it. For checking a deploy you have just made: see [Right after a deploy](#right-after-a-deploy). Refused with `--against dev`, and when the lock records no build to ask for on any of the target's Workers. |
| `--smoke` | off | Run a smoke test of every `from http` route instead of the project's own suites. See [Smoke-testing every route](#smoke-testing-every-route). Combine with `--against` to smoke a running system. |
| `--print` | off | With `--smoke`, print the synthesised suites as `.bynk` source and run nothing. |
| `--no-install` | off | Do not install the build's npm packages; stop, naming the detected install command and `out`, when one is missing. Also `BYNK_NO_INSTALL=1`. See [Installing npm packages](#installing-npm-packages). |
| `--smoke-unsafe` | off | With `--smoke --against <target>`, also call the routes that write (`POST`, `PUT`, `PATCH`, `DELETE`). |
| `--update-snapshots` | off | Record snapshots instead of comparing: write each `expect … matches snapshot` that has no stored snapshot, refresh the ones whose value changed, and delete the obsolete ones, in `snapshots/<suite file>.snap.json`. Without it a missing snapshot fails the case, a changed one fails with a diff, and an obsolete one is only reported. See [Snapshots](/reference/testing/#snapshots). Incompatible with `--against`, `--smoke`, `--coverage`, `--inspect` and `--no-run`. |
| `--mutate` | off | Check that the suites would notice a small change to the code: apply one typed mutation at a time to `src/`, run the suites that exercise the mutated unit, and report the mutants no suite failed on. See [Mutation testing](#mutation-testing). Incompatible with `--inspect`, `--no-run`, `--coverage`, `--against`, `--smoke`, `--update-snapshots`, `--case`, `--env` and `--format ndjson`. |
| `--only DECL` | — | With `--mutate`, mutate only `unit.decl` (`orders.refund`), or every declaration of `unit`. |
| `--max-mutants N` | — | With `--mutate`, stop after `N` mutants, in source order. |
| `--mutate-timeout SECONDS` | 3× the unmutated run, at least 10 | With `--mutate`, kill a mutant's run after this long; it counts as killed. A run not seen to finish by the limit is a timeout, so `0` times every mutant out. |
| `--mutate-all-suites` | off | With `--mutate`, run every suite against every mutant, not only the suites that reach the mutated unit. |
| `--mutate-fail-under PERCENT` | — | With `--mutate`, exit non-zero when fewer than `PERCENT` of the mutants that ran were killed, or when no mutant reached a suite. |
| `--changed GIT_REF` | — | With `--mutate`, mutate only declarations in `.bynk` files that differ from `GIT_REF` (a ref, not an option; what `git diff GIT_REF` names, plus files git doesn't track yet). An unknown ref is an error. When nothing changed, `--mutate-fail-under` passes. |
| `--mutate-jobs N` | 1 | With `--mutate`, run `N` mutants at once (1–256), each in its own scratch output directory. The report doesn't depend on it. |
| `--mutate-fast` | off | **Experimental.** With `--mutate`, run each mutant without `tsc`, which is most of what a mutant costs, and check again with `tsc` what that could have got wrong. Faster, and the report differs from a default run in one stated case: [Fast mode](#fast-mode---mutate-fast). |

**Exit code** — follows the runner's own process status: `0` when every case
passed, non-zero on a failing case, a `--case` or `--suite` value that selected
nothing, a compile error, or a missing runner.

**At a workspace root** — `INPUT` naming a
[workspace root](/book/guides/projects-build-and-deployment/layout/#workspaces)
tests every member in path order, printing a `── packages/money ──` line before
each member's output. Every member runs, and the exit code is non-zero if any
fails. `--format json`, `--output` and `--against` each belong to one project,
so they are refused at a root: run them inside a member.

**A directory of projects** — `--each` runs the same loop over each project
directly inside a directory that has no `bynk.toml` (see
[A directory of projects](#a-directory-of-projects)): a header per project,
every project run, non-zero if any fails, and the same flags refused as at a
workspace root. `--suite` and `--case` are judged across all the projects.

### Selecting tests

`--case` and `--suite` choose which tests one run executes, and each may be
repeated:

```text
bynk test --case "accepts positive" --case "rejects zero"   # those cases, in any suite
bynk test --suite commerce.money                             # every case in that suite
bynk test --suite commerce.money --case "accepts positive"   # that case, only in that suite
```

- Values of the same flag combine as **or**; the two flags combine as **and**. A
  case runs when its suite is among the `--suite` values (if any are given) and
  its name is among the `--case` values (if any are given). A pair of flags
  cannot name an arbitrary set of `suite`/`case` pairs: `--suite A --suite B
  --case x --case y` includes `A`'s `y` and `B`'s `x`.
- A case name is matched exactly and may contain commas, so the flag is repeated
  rather than comma-separated. An empty value is ignored, as is a repeated one.
- The whole selection runs in **one process**: one seed, one coverage report. A
  suite stays one record in the output, holding its selected cases in the order
  the flags named them. A suite that `--suite` leaves out is omitted entirely.
- **A value that selects nothing fails the run.** Each value is judged on its
  own, so `--case a --case typo` fails although `a` matches. The run prints its
  usual output first, then names each unmatched value on stderr
  (`bynk test: error: no case matched --case "typo"`,
  `bynk test: error: no suite named --suite "x"`; each is labelled `error:` and
  coloured as one) and exits non-zero. Before this, a filter that matched nothing passed with
  `0 passed, 0 failed`.
- `--inspect`, `--coverage` and `--against` (`--against dev` included) honour the
  selection. `--no-run` discovery lists every case regardless. Under
  `--against … --skip-unsupported`, naming a skipped case is not an error; it
  stays listed as skipped, and a skipped case the selection leaves out is not
  listed.
- At a [workspace root](/book/guides/projects-build-and-deployment/layout/#workspaces)
  a value may live in one member only: each value is judged against every member's
  suites together, and a member that holds none of the selected tests runs nothing.

### Mutation testing

Passing suites show the code does what they ask, not that they would notice if it
stopped. `bynk test --mutate` checks that: it changes the code in `src/` one small
way at a time, runs the suites against each change, and reports the changes no
suite failed on.

```text
bynk test --mutate                        # every mutant in src/
bynk test --mutate --only orders.refund   # one declaration
bynk test --mutate --format json          # the run's document, plus a `mutation` block
```

```text
mutation: 3 mutants, 1 killed, 1 survived, 1 not covered by any suite, 0 invalid (score 50%)
  SURVIVED  src/demo/limits.bynk:4:5  demo.limits.within  `<` → `<=`
  NO SUITE  src/demo/lonely.bynk:4:5  demo.lonely.same  `==` → `!=`
```

- **The mutations.** A comparison operator swapped for its neighbour (`<`↔`<=`,
  `>`↔`>=`, `==`↔`!=`) and a boolean connective exchanged (`&&`↔`||`), in every
  declaration of the project's non-suite files. Operators in comments and string
  literals are left alone. An `if` condition, and a `match` arm's `if` guard, is
  replaced by `true` and by `false` (a mutant is skipped when the condition
  already is that literal), and a binary `+` becomes `-` and `-` becomes `+`
  (negation is left alone). A mutant that changes the types, such as `+` on
  strings, doesn't compile and is `invalid`.
  Inside the SQL of a `D1` call (the argument of `all`, `first`, `run`,
  `select` or `firstAs`, an inline `batch` statement, or a `String` `const`
  bound to one, whatever its case), `<`↔`<=` and `>`↔`>=`, `max(`↔`min(`, and
  dropping one `AND` conjunct of a `WHERE` with two or more (a `WHERE`
  containing an `OR` is left alone, `BETWEEN … AND …` is one conjunct, and so
  is a `CASE … END`). Any other string, however much it looks like SQL, is left
  alone. A SQL mutant the checker's SQL check refuses is `invalid`.
- **Rule clauses.** The same swaps are made inside a `requires`, `ensures`,
  `invariant` or `transition`, with one exception: a swap that only **weakens** an
  `ensures`, `invariant` or `transition` is not made. A weaker rule holds wherever
  the original did, so no case can fail it and the mutant could only ever survive.
  Which swap weakens depends on where the operator sits in the clause: at a positive
  position (a conjunct, an `implies` consequent) `>`→`>=`, `<`→`<=` and `&&`→`||`
  weaken, and at a negative one (under `!`, in an `implies` antecedent) `>=`→`>`,
  `<=`→`<` and `||`→`&&` do. The strengthening swaps, which a case can kill, are
  kept. So are `==`↔`!=` and `+`↔`-` (neither widens nor narrows), the `if` condition
  mutants, anything at a position the compiler cannot place (an operand of a
  comparison, a call's arguments, an `is` pattern), and every mutant of a
  **`requires`**: a stronger one rejects calls a case makes, and a weaker one lets in
  inputs the always-on [contract attack](/reference/testing/#contracts) draws. The
  declaration's body is mutated as before. A clause's mutants can be left out by name
  in [`[test.mutate] exclude`](/reference/tooling/manifest/#testmutate).
- **Nothing is written.** A mutant exists only in memory and the output goes to a
  scratch directory, so the working tree and `out/` are untouched. A mutant that
  doesn't compile, or whose run fails before any case runs (it throws as the
  module loads), is `invalid` and isn't scored.
- **The unmutated project runs first and must pass.** Otherwise every mutant would
  be "killed" by the failure that was already there. The run uses one seed
  throughout (yours with `--seed`, else a fixed one), so a `property` test draws the
  same inputs for every mutant.
- **Which suites run.** The suites that target the mutated unit, a unit that
  `uses` it, or that `use` it themselves. A mutant no suite reaches is `NO SUITE`:
  reported, not run and not scored. `--mutate-all-suites` runs every suite against
  every mutant instead.
- **A survivor is a gap, not a bug.** Some survivors change nothing observable (an
  *equivalent* mutant); the span and the exact change are there so you can judge.
  Leave code out with [`[test.mutate] exclude`](/reference/tooling/manifest/#testmutate).
- **Exit code.** `0` when mutants survive, so a report can run in CI without
  failing it; non-zero if the unmutated project fails or won't build, and with
  `--mutate-fail-under PERCENT`, when the score is below it or nothing was scored. The score is the share
  of mutants that ran which were killed.
- **Cost.** Every mutant is a compile, `tsc` and `node` run, so use `--only` and
  `--max-mutants` to keep it bounded, `--changed GIT_REF` to mutate only what a
  change touched, and `--mutate-jobs N` to run mutants in parallel. The report is
  the same whatever `N` is: the same mutants, in the same order, with the same ids,
  and each mutant's timeout applies to its own run. The default timeout is derived
  from the unmutated run, so on a loaded machine with many jobs raise it with
  `--mutate-timeout`. A mutant is reached by a suite by its target and `uses` only:
  per-mutant coverage narrowing isn't offered, since coverage is a whole-run
  report, not per suite or case. At a workspace root `--mutate` is refused: run
  it inside a member.

With `--format json` the document is the unmutated run's, plus a `mutation` object:
`total`, `killed`, `timeout`, `survived`, `no_suite`, `invalid`, `score` and
`mutants[]`, each with `id`, `file`, `line`, `column`, `end_line`, `end_column`,
`unit`, `decl`, `from`, `to`, `status` and `suites`. With `--changed`, the object
also holds `changed`: `{ "ref": …, "files": [...] }`, the files the run was
limited to.

The object ends with `timing`, the run's wall-clock by phase, in milliseconds to a
tenth, so a project's own figures can be taken from any `--mutate --format json` run:

```json
"timing": {
  "baseline": { "compile_ms": 12.3, "tsc_ms": 138.1, "node_ms": 36.0, "total_ms": 228.0 },
  "mutants": {
    "ran": 149,
    "compile_ms": 4768.5, "tsc_ms": 31590.2, "node_ms": 11034.7, "total_ms": 60120.4,
    "median_ms": 402.3,
    "per_mutant_ms": [408.1, 399.7, null]
  }
}
```

- `baseline` is the unmutated run that opens every `--mutate`: `compile_ms` is the project compiled
  to TypeScript and written out (a run that never reaches `tsc`, because the compile was refused,
  ends it there), and counting any dependency provisioning (`npm install`) before `tsc`; `tsc_ms` is `tsc` over the emitted program, `node_ms` is the test
  entry under `node`, and `total_ms` is the whole run (a little more than the three, for what lies
  between them).
- `mutants` sums the same four over the mutants that ran a suite (`ran` of them; one no suite
  reaches runs nothing). With `--mutate-jobs` above 1 the sums exceed the report's wall-clock, since
  the runs overlap. `median_ms` is the median whole run of one mutant; `per_mutant_ms` is each
  mutant's whole run in the order of `mutants[]`, `null` for one that ran nothing.
- The figures differ on every run. No comparison of two reports includes `timing`: the
  `--mutate-jobs 4` report is the `--mutate-jobs 1` report in everything but it.

#### Fast mode: `--mutate-fast`

**Experimental: not covered by the 1.0 stability promise; how it reports results may change.**
In fast mode, mutants that fail the type check can show as `killed` (or `timeout`) rather than
`invalid`; "What can differ" below says exactly when.

`tsc` is the largest part of a mutant's cost and, for a mutant Bynk's own checker accepts, the
arbiter of whether it is `invalid`: some mutants type-check in Bynk and not in the TypeScript it
emits (a `match` guard `n == 1 || n == 2` with its `||` made `&&` compares a number already known to
be 1 with 2, and `tsc` refuses it). With `--mutate-fast` each mutant is compiled, its TypeScript has its types
stripped in process (the emitter's output is strip-only), and it is run with `node`, with no `tsc`.
A default run is unchanged.

A run without `tsc` can only be wrong about a mutant `tsc` would have rejected, so the mutants
whose result it could change are run again as a normal run, and that run's status is the one
reported:

- **`survived`**: every survivor. A survivor is always a mutant `tsc` accepts.
- **A crash at run time** that is not a compile error (a compile error is final).
- **`killed` by a native error**: a case whose failure names a `TypeError` or a `ReferenceError`,
  which is how a call or a name `tsc` would have refused shows at run time. A case that failed an
  assertion, a contract or a property is a kill Bynk's own checks made, and is kept.

**What can differ from a default run.** Two cases, both a mutant `tsc` rejects:

- one that a case then fails by an assertion or a contract is `killed` in a fast run where a default
  run reports `invalid`. It was run and a case did fail it, but it is not valid TypeScript. That
  counts toward `killed` and the score, and the mutant is not left out of it as an `invalid` one
  is, so a fast score can be higher than a default one;
- one that also loops when run is a `timeout` in a fast run (it waits out the deadline), where a
  default run reports `invalid` at once. A `timeout` is kept as it was, not run again under
  `tsc`, and it counts toward `killed` and the score too.

Every other status is the one a default run reports. If the unmutated project does not run the same
way without `tsc` (a file the stripper cannot parse, or a project the stripped run cannot load),
`bynk` warns with the first line of what failed and runs every mutant as a default run does; with
`--format json` that fallback shows only as a report with no `mutation.fast` entry.

`--format json` marks a fast run with `mutation.fast`, `{ "reverified": N, "changed": M }`: how
many mutants were run again with `tsc`, and how many of those reported a different status for it
(the survivors that `tsc` rejects, which are `invalid`). A default report has no `fast` entry. The
rich report ends with the same two numbers. In a fast run `compile_ms` of `mutation.timing`
includes the stripping of types and `tsc_ms` is the re-verification only.

### Snapshots

A case can compare a whole value with a stored snapshot (`expect v matches
snapshot "name"`; see [Snapshots](/reference/testing/#snapshots)). The files
live in `snapshots/<suite file>.snap.json` and are reviewed like code.

```text
bynk test                      # fails with a diff if a value changed, or has no snapshot
bynk test --update-snapshots   # writes new snapshots, refreshes changed ones, deletes obsolete ones
```

- A missing snapshot **fails** without the flag, so CI cannot pass a snapshot nobody
  reviewed. A snapshot no case takes any more is **obsolete**: the run reports it
  and passes, and `--update-snapshots` deletes it.
- Every format reports what the run did. `rich` ends with a line such as `snapshots:
  2 written, 1 updated, 3 obsolete (remove with --update-snapshots)`, and nothing
  when there is nothing to say. The `--format json` document has a last field
  `"snapshots": { "written": 2, "updated": 1, "obsolete": 3 }`, and the NDJSON
  `run-end` carries the same object. Both are absent for a project that takes no
  snapshot. Under the flag, `obsolete` counts the snapshots deleted.
- The files are written once the run has finished, from the runner's report, and
  only by the driver. With `--case` or `--suite`, only the snapshots of the cases
  that ran change.
- `--update-snapshots` is refused with `--against`, `--smoke`, `--coverage`,
  `--inspect` and `--no-run`. At a workspace root each member updates its own
  `snapshots/`.

### Streaming results

`--format ndjson` writes one JSON event per line as the run produces them, so a
consumer sees each suite when it finishes instead of everything at the end. It
carries the same information as `--format json`, which stays the single document
and the right choice for CI that wants one result.

| Event | Fields, in order |
|---|---|
| `run-begin` | `type`, `suites` |
| `suite-begin` | `type`, `name`, `kind`, `tests` |
| `case` | `type`, `suite`, then the document's case object: `name`, `outcome`, `message`, `location`, `retries`, `tier`, `kind`, `seed`, `counterexample`, `violation`, `refusals`, `origin`, `warnings`, `actual`, `cases`, `ran`, `reached`, `logs`, each omitted when absent, then `durationMs` (omitted for a skipped case) |
| `suite-end` | `type`, `name`, then `unattributed_logs` (omitted when empty; see [Logs](/reference/testing/#case-logs)) |
| `run-end` | `type`, `passed`, `failed`, `skipped` and `transport` (a remote run only), then `snapshots` (`{ written, updated, obsolete }`, for a project that takes [snapshots](/reference/testing/#snapshots)) |
| `error` | `type`, then the document's `error` object: `kind` (`compile` or `runtime`), `message`, `diagnostics`, `stderr` |

- A case's `logs` and a suite's `unattributed_logs` reach the stream first as runner events (`logs`, ahead of the case's own event; `suite-logs`, ahead of `suite-end`) that the driver folds into the events above; a consumer of the stream never sees them.
- The stream ends with **exactly one** of `run-end` or `error`. A project that does
  not compile is a single `error` with `kind: "compile"`; a runner that dies before
  `run-end` ends the stream with an `error` with `kind: "runtime"` and its stderr;
  a failing case is not an error, and the exit code is non-zero for it as before.
  A stream that ends with an `error` also exits non-zero, even if the runner process itself
  exited 0, and so does a `--format json` document that carries an `error`: an incomplete report
  (a suite missing its `cases`) never passes as a clean run.
- `suite-begin.tests` is the number of cases the suite will report, and it is sent
  before the first of them runs: the runner counts what the filter selects. A case a remote
  run skipped (`--against … --skip-unsupported`) is a `case` with outcome `skipped`
  after the last `suite-end`, before `run-end`.
- Field order is part of the contract. A consumer ignores event types and fields it
  does not know, so the set can grow. A line of the runner's that is not an event is
  not forwarded.
- Events are flushed as they are written, and a `case` is written when that case
  finishes, so a consumer sees a result before the next case runs. `durationMs` is
  how long the case ran in milliseconds, measured by the host's own clock around the
  case (not the test harness's `Clock`), to a hundredth of a millisecond. It is the
  stream's alone: the `--format json` document carries no timing, so it stays the
  same from run to run. Under `--against dev`, which runs one process per
  environment group, the stream is written when the groups have finished.
- A driver older than the stream rejects the value; the VS Code extension then falls
  back to `--format json` for the session.

### Waiting for a real system

In process, every send and event a call starts has finished before the next
line of the case runs. A real system is not so tidy: a write may become
visible a moment later. So under `--against`, a failing `expect` is retried
until it holds or `--settle` expires (default `5s`; `0` turns it off).

The retry is a fixed rule, not a guess. Before each retry, the runner re-runs
the addresses made since the last **unsafe** one: an address whose HTTP method
isn't safe per RFC 9110 (anything but `GET`, `HEAD` or `OPTIONS`), or a
`schedule` or `message` address. The rule fails closed: any other effectful
line that isn't itself a safe address counts as unsafe too, such as a `<-` on
an `if` or `match` around an address, a `do e.detach()`, or a store write. Only
a plain `let` and an `expect` are replayed with the reads. An unsafe address is never repeated, so a
retry can't place a second order. An `expect` with no safe address before it
in that stretch isn't retried at all.

- **The deadline is per stretch, not per case.** Each retried stretch gets its
  own `--settle` window, so a case with two stretches can wait up to twice as
  long before it fails.
- **An `expect` after a `let … else` is never retried.** The rest of the block
  after a `let … else` becomes the body of its pattern match, outside the
  top-level lines the rule sees. A stretch before the `let … else` is still
  retried as usual.

```bynk,fragment
case "a placed order shows in the list" {
  let o <- api.POST("/orders", Order { sku: "w" }) by User("ada")  // unsafe: runs once
  expect o is Created(_)
  let list <- api.GET("/orders") by User("ada")                     // safe: replayed
  expect list is Ok(_)                                              // retried until it holds
}
```

Each case's retries are counted (`"retries": N` on the case under
`--format json`), so an ordering bug shows up as a retry count instead of
hiding behind a pass. In process nothing is retried: the in-process run stays
the gate.

### Running against `bynk dev`

`--against dev` runs the `system` suites against a local [`bynk dev`](#bynk-dev)
that the runner starts, waits for, and stops itself. Nothing reaches
Cloudflare: it is local `wrangler dev` only, and `-- --remote` is never passed.

- **One `bynk dev` per distinct `env`.** The runner applies each case's `env`
  to the Workers (as `-- --var NAME:VALUE`), so cases whose `env` maps differ
  run against separate `bynk dev` sessions, in turn. Each declared secret a
  case's `env` doesn't set gets a fixed test value, given to the Workers and
  used to sign, as in process.
- **Readiness and ports.** Each session gets free ports and a
  [`--ready-json`](#readiness) file; the runner waits for it (up to three
  minutes) and accepts only loopback URLs from it. A session that doesn't come
  up is reported with the path of its log, under the `--output` directory.
- **Clean stop.** Each session is stopped by its own pid when its cases finish
  (it stops its wranglers and their `workerd`s). Its process group is then
  killed as well, after up to 30 seconds, so nothing it started is left
  running.
- **Its own data.** Each session starts with no stored data, and your own
  `bynk dev` data is neither read nor changed.
- **What it can't honour.** As against a deployment, a case that moves the
  clock, addresses an `on call` service, delivers a queue message, runs a cron
  handler, or fetches an asset is refused (or skipped under
  `--skip-unsupported`). A cron handler is reachable on `bynk dev` only through
  wrangler's `/__scheduled`, which returns no result to check, so it stays
  refused.
- **Started for you.** `bynk test --against dev` starts `bynk dev` itself, runs
  the groups against it and stops it afterwards.

Under `--format json` the groups are reported as one document, with
`"transport": "remote:dev"`.

### Running against a deployment

`--against <name>` runs the same `system` cases, unchanged, against Workers
already running somewhere: a preview deployment, or anything else that serves
them. Each driver's request goes to the Worker's URL from
[`[test.targets.<name>]`](/reference/tooling/manifest/#test) instead of the in-process
harness, and each response is decoded exactly as in process.

- **Only named targets.** `--against` takes a name, never a URL, and a target
  marked `production = true` is refused.
- **Secrets from the environment.** The runner signs each credential with the
  secrets the target lists, read from the environment by name. A name that isn't
  set refuses the run before any request.
- **The target is printed first.** Before the first request, the runner prints
  the target's name and each Worker's URL on stderr.
- **Only the `system` suites run.** Unit and `integration` suites stay in
  process.
- **What a real runtime can't honour is refused.** A deployment answers only on
  its public `http` routes, so a `system` case that moves the clock
  (`advance Clock`), addresses an `on call` service, delivers a queue message
  or an event, runs a cron handler, or fetches an asset is refused with a
  `bynk.test.remote_unsupported_*` diagnostic. `--skip-unsupported` skips such
  cases instead, naming each one and why; under `--format json` each is an
  `outcome: "skipped"` case, counted in `skipped`. Without it, a suite can't
  silently shrink to nothing.
- **A case's `env` must match the target.** A deployment already runs with its
  own variables, so the runner can't apply a suite's `env`. A case runs only
  if its `env` and the target's `vars` agree on every name either one
  mentions; one that sets a secret, sets a name the target doesn't declare,
  sets a different value, or leaves a declared name unset is refused
  (`bynk.test.remote_unsupported_env`). This keeps a suite written for a fake
  payment processor from running against a deployment wired to the real one.
- **State isn't fresh.** A real deployment keeps its state between runs, so a
  case that relies on starting empty may not hold the second time. Key what a
  case creates by [`run.id`](/reference/testing/#run-id), which is fresh
  for each `--against` run, so a second run doesn't meet the first run's data.
- **The clock is the Workers' own.** In process the harness clock starts at the
  epoch; a real runtime's Workers read wall-clock time, and the runner can't
  move it. A `system` case whose `expect` compares an `Instant` built from a
  constant (`Instant.fromEpochMillis(0)`) gets a
  `bynk.test.remote_clock_dependent` warning: it can pass in process and fail
  against a real runtime, and no `--settle` retry fixes that.

Under `--format json` the document gains `"transport": "remote:<name>"`, and
a case that `--settle` retried carries `"retries"`.

### Right after a deploy

For the first seconds after `bynk deploy`, some requests still reach the version
before it, and an ordinary answer doesn't say which version gave it. A run
straight after a deploy can therefore pass on the old version while the new one
is broken. `--deployed <environment>` closes that gap:

```sh
bynk deploy --env staging
bynk test --smoke --against preview --deployed staging
```

`bynk deploy` gives each build an id and records it both on the Worker version
and in `bynk.deploy.lock`. With `--deployed`, each request names the id recorded
for its Worker in an `X-Bynk-Build` header:

- the build of that id serves the request and repeats the header on its answer;
- any other build answers `412` with `X-Bynk-Build-Refused: 1` before a handler
  runs, without saying which build it is;
- a version deployed by a `bynk` older than this check, or a Worker that isn't
  reachable yet, gives an answer without the header.

The runner sends a request again until the right build answers. It waits up to
two minutes in all for each Worker, then fails the case and names the build it
waited for. The answer it accepts is judged as usual, so a broken release fails
its smoke test at once.

A write (anything but `GET`, `HEAD` or `OPTIONS`) is sent again only when no
handler ran: after a `412`, or after Cloudflare's own error page for an
address whose Worker it can't find yet (1042 or 1104). Before each write the runner sends `HEAD` to the
same path until the build answers. If the write itself is then answered without
the header, the case fails rather than writing twice.

What it can't tell you:

- **The id counts the project's `.bynk` sources and the `bynk` version.** Two
  deploys that differ only in a secret, a variable or a TypeScript binding have
  the same id, so an answer may still come from the one before.
- **A Worker last deployed by an older `bynk`** can't say which build it is. It
  isn't the deploy you have just made, so any answer from it is taken, and the
  lines printed before the first request say so. With no Worker to check, the run
  is refused.
- **Only the target's own Workers are checked**, not a Worker one of them calls
  through a service binding.

A request without the header is served as if none of this existed.

### Smoke-testing every route

`--smoke` derives a `system` suite from each context's `from http` services
and runs it in place of the project's own suites, so every declared route is
called without a test written for it. Each route gets up to three cases:

| Case | Sent | Passes when |
|---|---|---|
| `smoke: <METHOD> <path> answers` | every argument fabricated by [`Val`](/reference/testing/#val), as the route's actor | the answer is not a 5xx, and its JSON body decodes as the route's declared type |
| `smoke: <METHOD> <path> rejects a malformed body` | the same, with `{not json` as the body (routes with a JSON `body`) | the boundary refuses it, or the service's [`on rejected`](/reference/http/#rendering-rejections) renders a `400` |
| `smoke: <METHOD> <path> refuses no credential` | the same, `by Nobody` (routes behind an actor) | the auth seam refuses it with `401` |

A case acts as `Visitor` when the route admits it, and otherwise as the route's
first actor with a fabricated identity (`by User(Val[UserId])`). A context with
more than one `from http` service puts the service's name before the method.

- **What is skipped.** A route whose arguments or principal `Val` can't
  fabricate, such as a `String where Matches(…)` path parameter with no
  [`@example`](/reference/testing/#val-example), is skipped and
  named with the checker's reason (`[bynk.val.needs_pin]`). Under
  `--format json` it is an `outcome: "skipped"` case, counted in `skipped`.
  The run reports `smoke: <n> cases from <m> routes, <k> skipped`, and fails if
  no case could be built.
- **Only the smoke runs.** The project's own suites and doc examples are left
  out of a smoke run, so one of them a real runtime can't honour doesn't refuse
  it.
- **Writes stay local.** In process and against `dev` every route is called.
  Against a named target only `GET` routes are, since fabricated writes would
  land on a shared deployment; pass `--smoke-unsafe` to call the others too.
- **Decoding is strict.** A smoke case fails on a status no `HttpResult`
  carries, or a JSON body that doesn't decode as the route's declared type,
  where an author's own case receives the raw value to judge. That catches a
  deployment built from different source than the run.
- **An answer a route does not declare is a warning.** A `answers` case that gets a
  non-5xx status outside the ones the route'"'"'s handler can return (the set
  `bynk openapi` documents, which includes the boundary'"'"'s own `400`, `401`,
  `413` and `415`) passes, and warns with `bynk.test.smoke_undeclared_status`,
  naming the route, the status and the declared statuses:

  ```text
  bynk test: warning[bynk.test.smoke_undeclared_status]: `GET /clash` (shop.api, service `api`) answered 409 Conflict, which it does not declare; it declares 200
  ```

  The warning is on stderr in every format. Under `--format json` it is on the
  case, as `"warnings": [{ "code", "route", "status", "declared", "message" }]`,
  after `"origin"`; under `--format ndjson` the `case` event carries the same
  array, before `"durationMs"`. It never fails the run: the set is walked from the
  handler'"'"'s body, so a status that comes from a helper'"'"'s result is outside it, and
  treating the set as exhaustive would fail on the false positives the warning
  exists to surface.
- **`--print`.** Prints the synthesised suites, each headed by the path it would
  have beside its context file, and the skipped cases as comments. Copy one
  into `tests/` to extend it. A smoke run writes nothing into the project: a
  failure's location names the synthesised file, which `--print` shows.

A smoke proves that every route answers as declared. It says nothing about
behaviour across requests, which the project's own suites cover.

Every `--format json` document, in a run or in `--no-run` discovery, gives a case
its effective tier as `"tier"` (`unit`, `integration` or `system`: its own `as`
clause, else its suite's, else `unit`). It is absent for a case with no tier, such as a
property, so an editor can select the `system` cases without guessing from the
file name.

A failed `property` or history property also carries `"kind"` (`property` or
`history`), `"seed"` (the run's root seed as `0x…` hex, which `--seed` takes
back) and, when shrinking produced one, `"counterexample"` (the shrunk inputs, or
the shrunk sequence of a history, as the runner rendered them). They follow
`"tier"` in that order and are absent from a passing case.

Every `property` (passing or failing) also carries `"cases"` (how many cases it asked for) and
`"ran"` (how many drew a tuple its `where` accepted), after `"actual"`. A property whose `where`
rejected every draw has `"ran": 0` and fails; a `"ran"` below `"cases"` on a passing property
means the filter was strict. Neither appears on a case that is not a property.

A passing [history property](/reference/testing/#history-reached) also carries `"reached"`, after
`"ran"`: an array with one object per handler of the agent, in declaration order, each
`{ "handler", "steps", "changed" }`: how many calls of that handler were generated across every run, and how many
of them changed the agent's state. A `"changed"` of 0 beside a non-zero `"steps"` is a handler the
property said nothing about (the human report names it under the `✓` line, unless the handler cannot
write state). It is absent from every other case.

A failed case that an invariant or transition violation caused also carries
`"violation"`, after `"counterexample"`: an object with `"kind"` (`invariant` or
`transition`, which the name alone cannot say), `"agent"`, `"name"` (the declaration's
name) and `"location"` (its `{ "path", "line", "col" }`, where the name is declared).
It is absent from a case that failed any other way.

A failed history can also carry `"refusals"`, after `"violation"`: the steps of its
shrunk sequence that an agent refused, which a history records as data rather than
as a failure. Each is an object with `"index"` (the step's position in the reported
sequence, from 0), `"call"` (the handler it called) and the refusing declaration's
`"kind"`, `"agent"`, `"name"` and `"location"`, as `"violation"` gives them. It says
what was refused, not that the refusal failed the case. It is absent when no step
was refused.

A case from a [doc-comment example](/reference/testing/#doc-examples-run)
marked `bynk test` also carries `"origin": "doc"`, after `"refusals"`. It is absent
from every other case, so a missing `"origin"` is an ordinary `case`, and a
document with no doc examples is unchanged.

A property that threw
something other than a failed `expect` carries `"kind"` and `"seed"` only, since
its draws depend on the seed just the same. `--case <name> --seed <seed>` runs
just that case from the reported seed and draws the same stream, so long as the
property tests declared before it in its suite are unchanged. In `--no-run`
discovery, every generative case carries `"kind"`, so a tool can tell which cases
a seed's meaning depends on.

A `violation` is not reported for a case in a `system` suite or a remote run: the agent
runs behind the context's services, so its fault is converted at the call boundary and never
reaches the case, which sees a `CalleeFaulted` or a response that is not `Ok`. An absent
`violation` therefore does not mean that no declaration refused the case.

---

## `bynk eval`

Evaluate a snippet in a unit's scope against the project, and print the value it
ends in as JSON. It is what an editor notebook runs for a cell, and the
guide [Try an expression against your project](/book/guides/testing/try-an-expression/)
walks through it.

```text
bynk eval [INPUT] --unit UNIT [--expr SNIPPET] [--sources-stdin] [--suite UNIT] [--tier unit|system] [--timeout SECONDS] [--locked] [--offline]
```

| Argument | Default | Meaning |
|---|---|---|
| `INPUT` | `.` | Project root directory. |
| `--unit UNIT` | required | The `commons` or `context`, by dotted name, whose scope the snippet is evaluated in. |
| `--expr SNIPPET` | stdin | The snippet. Without it, the snippet is read from standard input. |
| `--sources-stdin` | off | Evaluate against unsaved buffers: a JSON object `{ "<absolute path>": "<text>" }` on stdin wins over the files on disk, as for [`bynk compile`](#bynk-compile). Stdin then holds the buffers, so the snippet must be `--expr`; asking for both is an error. |
| `--suite UNIT` | — | Build `--unit`'s own suite into the evaluation and put the snippet inside it, so the suite's `stub`s, `fn`s and fixtures apply. `UNIT` must be the unit named by `--unit`; any other is refused. A suite that does not compile is reported. It is an error when the unit has no suite of the evaluated tier (`--tier`): a suite of another tier cannot hold a snippet. |
| `--tier unit\|system` | `unit` | The test tier the snippet runs at. `system` runs it as a `system` case over the project's workers (the runtime `bynk test` uses for that tier), where `Wire(…)` and the HTTP boundary are available; see [the system tier](#bynk-eval-system). With `--suite`, the suite that holds the snippet is the unit's suite of that tier. |
| `--timeout SECONDS` | `60` | Kill the evaluation after this many seconds and report it as timed out. |

**How it runs.** The snippet becomes the body of one `case` in a synthetic `suite`
for `--unit`, and is built and run by the build and runner `bynk test` uses
(`tsc` with Node.js, or `tsx`, on `PATH`). The `case`'s last expression is
encoded as the wire shape `Json.encode` gives it and reported with its type.
Each evaluation is **independent**: an earlier cell's `let`s are sent again
ahead of the snippet. The snippet sees the unit's declarations and what a suite
for that unit sees. Its leading `consumes` and `stub` lines (with the blank and
`//` lines among them) belong to the suite, and the rest is the case, so it
`consumes` what it uses from other units, as a suite file does.

**No real I/O.** A capability that reaches outside the process (`Fetch`, a
database, a secret store) is refused unless it has a `stub`, in the snippet or in
a suite named with `--suite`; `Clock`, `Random` and `Logger` are the in-memory
doubles every test has. By default the project's own suites are left out of the
build, so a suite that does not compile cannot stop an evaluation.

This is an explicit, local run of code the user wrote in their own workspace, at
the trust level of `bynk test`. It does not change how the refined-type explorer
evaluates a hover.

**Result.** One document on stdout, in this order (when the project's dependencies cannot be prepared, the reason goes to stderr as for the other commands, and the document is a `setup` error):

```json
{"value": <wire shape>, "type": "Result[Percent, ValidationError]", "diagnostics": []}
```

| Field | Meaning |
|---|---|
| `value` | The wire shape of the snippet's last expression; `null` when the snippet did not check (see `diagnostics`). Absent when `error` is present. |
| `type` | That expression's type; `null` when the snippet did not check. Absent when `error` is present. |
| `diagnostics` | When the snippet or the project does not check: one entry each of `line`, `col` (1-based, in the snippet), `severity`, `code` and `message`. An entry in another file adds its `file`, with that file's own line and column. Empty otherwise. |
| `expectations` | Present when the snippet ran an `expect` statement: one entry for each, in the order they ran, passed or failed. Each has `line` and `col` (1-based, in the snippet; the column is the `e` of `expect`), `text` (the statement as written) and `passed`. A failed comparison adds `expected` (the operands as written) and `actual` (their values, with the operator): `{"line":2,"col":1,"text":"expect a == 1","passed":false,"expected":"a == 1","actual":"1500 == 1"}`. Another failed `expect`, an `is`, adds `message`, its own report (`o was None`). Left out when the snippet has no `expect`. |
| `error` | Present only when the snippet checked, or could not be set up, and produced no value: `kind` is `runtime` (a fault: an unstubbed capability, a value with no wire shape such as a bare effect), `timeout`, or `setup` (no such unit, a bad flag combination, no suite to build the snippet into), and `message` says why. With an `error`, `value` and `type` are left out: `{"diagnostics": [], "error": {"kind": "runtime", "message": "…"}}`. |

**A handler's answer and a capability's trace.** A snippet that drives a handler at the unit
tier (`let r <- api.POST("/todos", "x") by Visitor`) can end in the answer. An `HttpResult`
is reported as `{ "variant", "status", … }` with the fields its variant carries, and a
`QueueResult` as `{ "variant", … }`:

| Answer | Reported as |
|---|---|
| `Ok(x)`, `Created(x)`, `Accepted(x)` | `{"variant":"Created","status":201,"payload":<x, in its wire shape>}` |
| A message variant (`BadRequest("no mail")`, `Conflict`, `ServerError`, …) | `{"variant":"BadRequest","status":400,"message":"no mail"}` |
| A redirect (`Found("/next")`, …) | `{"variant":"Found","status":302,"location":"/next"}` |
| `Raw(body, contentType)` and the other raw answers | `{"variant":"Raw","status":200,"body":"text","contentType":"…"}`, or `"bodyBase64"` for bytes that are not UTF-8 |
| `Streaming(…)`, `RawStreamed` | `{"variant":"Streaming","status":200,"stream":true}`: a stream is never read (`RawStreamed` adds `contentType`) |
| `PartialContent(body, contentType, range)` | `{"variant":"PartialContent","status":206,"stream":true,"contentType":"…","range":{"start":3,"end":8,"total":12}}`, with `total` left out when it is not known |
| `RawError(status, body, contentType)` | as `Raw`, under the status the handler chose: `{"variant":"RawError","status":409,"body":"…","contentType":"…"}` |
| `Page(html)`, `PageError(status, html)` | `{"variant":"Page","status":200,"html":"…"}`, and `PageError` under its own status |
| `NoContent`, `NotFound`, `Unauthorized`, … | `{"variant":"NoContent","status":204}` |
| `Ack` | `{"variant":"Ack"}` |
| `Retry(reason)`, `RetryAfter(reason, delay)` | `{"variant":"Retry","reason":"…"}`, and with `"delay"` in milliseconds |

The variants and their statuses are the compiler's own table, so a variant added to `HttpResult`
is reported with no change to a client. `type` is the answer's type, `HttpResult[String]`. The
shape is for `bynk eval` only: it is not a deployed service's wire format.

`trace(Cap.op)` is a list of the calls a capability's operation received, each a record of the
operation's parameters: `[{"to":"bob"}]`, or `[]` when it was not called. `type` names its element
`__Mailer_send_Call`.

<a id="bynk-eval-system"></a>**The system tier.** At the unit tier a route's refined inputs are
enforced by the HTTP boundary, which a unit-tier case does not pass through: a bad value written as a
literal is a compile error (`bynk.refine.literal_violates`), and `Wire(…)` is refused
(`bynk.test.wire_needs_system`). `--tier system` runs the snippet as a synthetic `system`
case, so it can send the route a raw body and see the boundary answer:

```sh
bynk eval --unit demo --tier system --expr $'let r <- api.POST("/discounts", Wire("{\\"name\\":\\"a\\",\\"pct\\":101}")) by Visitor\nr'
```

```json
{"value":{"variant":"Rejected","status":400,"rejection":"RefinementViolation","detail":"$.pct: must be in range [0, 100]"},"type":"HttpOutcome[String]","diagnostics":[]}
```

A call carrying `Wire(…)` has the type `HttpOutcome[T]`. The router's refusal is reported as
`{"variant":"Rejected","status":…,"rejection":…,"detail":…}`, where `rejection` is the kind
(`RefinementViolation`, `MalformedJson`, `StructuralMismatch`, `Unauthorized`, `MethodNotAllowed`,
`PayloadTooLarge`, `UnsupportedMediaType`, `MalformedForm`, `MalformedPath`, `RateLimited`) and `status`
the status it is answered with. When the handler ran, the answer is the `HttpResult` shape above. A call
without `Wire(…)` has the type `HttpResult[T]` and is reported as it is at the unit tier. The result
document is otherwise the same, `expectations` included. A system evaluation builds and runs the
project's workers, so it is slower than a unit one. A snippet with `--suite` at this tier is built into
the unit's `system` suite, so its `stub`s and `fn`s apply; a unit with no such suite is an error.

**`expect` in a snippet.** An `expect` statement does not end the run: it records its
outcome and the snippet goes on, so one run reports the value and every `expect`.
In `bynk test`, a case stops at its first failed `expect`. A fault that is not an `expect` (an unstubbed capability, say) still ends
the run, reported as an `error` with the `expectations` recorded before it, and so does a failed `expect … is P(x)` that binds names (`x` would be read off a value that did not match). An `expect`
written as an expression, a `match` arm's `expect false`, is not recorded: it still ends
the run at its first failure.

**Exit code** — `0` when there is a value and every `expect` held (a refused
refined-type construction, `{"kind":"Err",…}`, is a value), `1` otherwise.

**Timing.** An evaluation is a build and a run of the project, in process, so its
cost is that of a one-case `bynk test`. It is not incremental: each evaluation
compiles the whole project again, and what is reused between runs is the `out`
directory and the installed npm packages. Measured with a release build on a
4-core Linux machine with Node 22 and a global `tsc`, for a project of one unit
and one of six units:

| | Time |
|---|---|
| First evaluation, empty `out` | 0.8 – 0.9 s |
| Later evaluations | 0.7 – 0.9 s |
| `bynk test` on the six-unit project, for comparison | 0.9 s |

A project that needs npm packages (a first-party adapter, say) pays their
installation once, on the first evaluation, as `bynk test` does.

## Dependencies: `bynk.lock`, `--locked` and `--offline`

Before `bynk check`, `bynk test`, `bynk eval`, `bynk dev` and `bynk deploy`
compile, they resolve the project's [`[dependencies]`](/reference/tooling/manifest/#dependencies) (and
`[dev-dependencies]`) against [`bynk.lock`](/reference/tooling/manifest/#bynklock), fetch any
git dependency missing from the store, re-check every fetched dependency
against its locked checksum, and rewrite the lock if the dependencies changed.
In a workspace, the members share one lock at the workspace root.

| Flag | Meaning |
|---|---|
| `--locked` | Fail (`bynk.package.lock_out_of_date`) instead of changing `bynk.lock`: build exactly what was committed. |
| `--offline` | Fail (`bynk.package.not_fetched`) instead of fetching: every git dependency must already be in the store. |

Both flags are accepted by `check`, `test`, `dev`, `deploy` and `fetch`. CI
typically runs `bynk fetch` (or restores a cached store) and then
`bynk check --locked --offline`. A dependency missing from the store under `--offline` is one
`bynk.package.not_fetched` diagnostic.

**The store** holds each fetched commit's files, named by their checksum, under
`$BYNK_HOME/store/sha256/` (`BYNK_HOME` defaults to `$XDG_CACHE_HOME/bynk`, or
`~/.cache/bynk`). Its files are read-only. If one is changed,
`bynk.package.checksum_mismatch` fails the build: delete that entry and run
`bynk fetch`.

**Git** is your own `git`, run without hooks or submodules, over `https` or
`ssh` only (a `file://` URL is allowed in your own manifests). Bynk passes no
credentials: a private repository works through your git setup — an ssh agent
or a credential helper — exactly as `git clone` would.

## `bynk fetch`

```text
bynk fetch [PATH] [--locked] [--offline] [--format short|json]
```

Resolve, fetch and lock, and nothing else: warm the store before an
`--offline` step, or update `bynk.lock` after editing `[dependencies]`. Prints
each package it fetched and whether it wrote the lock. **Exit code** — `0` on
success; non-zero on any resolution, fetch or checksum failure, and when
`bynk.toml`, or a path dependency's, is missing or invalid. No command changes
`bynk.lock` while one of those manifests can't be read.

When the lock it writes has npm packages awaiting approval, `fetch` (like
`add` and `update`) asks about each on a terminal, and otherwise lists them
with the command to run; it succeeds either way.

With `--format json` the outcome is one document on stdout (the notices stay on
stderr), for editors and scripts:

```json
{ "wrote_lock": true, "fetched": ["acme/money@3f2a…"], "warnings": [],
  "pending_npm": [{ "package": "jose", "range": "^5", "required_by": ["acme/ledger:auth"] }] }
```

## `bynk approve`

```text
bynk approve [NPM-PACKAGE] [--all] [--list [--format short|json]] [--path PATH]
```

Approve the npm packages that git and registry dependencies' adapters bring
into the build, recording each as `approved = true` on its `[[npm]]` row in
`bynk.lock`. A build that reaches an adapter whose npm package isn't approved
fails with `bynk.requires.unapproved`. For each pending package it shows the
range, the chain of dependencies that requires it, and its npm page.

| Form | What it does |
|---|---|
| `bynk approve` | Asks `[y/N]` about each pending package; on a non-terminal it refuses and names the other forms. |
| `bynk approve <package>` | Approves that npm package's pending ranges. |
| `bynk approve --all` | Approves everything pending without asking — for adopting an existing lock. |
| `bynk approve --list` | Lists each row as `pending`, `approved` or `own` (required only by path dependencies); changes nothing. |
| `bynk approve --list --format json` | The same listing as one JSON document, for tooling (the editor's review reads it). |

The JSON document is `{ "pending": N, "requirements": [ … ] }`. Each row has
`package`, `range`, `state` (`pending`, `approved` or `own`), `required_by`
(`org/package:adapter`), `chains` (for each requirer, the path from `this
project`), `url`, and, for a pending row, `change`: `new`, or `range_changed`
when another range of the package is approved (`approved_ranges`). `--format`
needs `--list`.

It rewrites only `approved` fields and never resolves or fetches. See
[Approve a dependency's npm packages](/book/guides/projects-build-and-deployment/share-code-between-projects/#approve-a-dependencys-npm-packages).

## `bynk update`

```text
bynk update [DEPENDENCY…] [--path PATH]
```

Re-resolve git dependencies' revisions and rewrite `bynk.lock`. A dependency
locked to a branch keeps its locked commit until it is updated, even when the
branch moves upstream; `update` moves it. Name aliases or `org/package` names to
update only those; with none, every git dependency is re-resolved. Changing a
dependency's `rev` in `bynk.toml` re-resolves it on the next command, without
`update`.

---

## `bynk revert`

Makes the previous deployment live again, without rebuilding. It drives
Cloudflare's own version rollback, after checking what a platform rollback
cannot: migrations, agent schema versions, contracts, ids and secrets. See
[Roll back a deployment](/book/guides/projects-build-and-deployment/roll-back-a-deployment/)
for what each check means and how to read a refusal.

```
bynk revert [PATH] [--context NAME | --worker NAME | --all] [--env NAME] [--to VERSION] [--dry-run]
            [--format short|json] [--yes]
            [--accept-schema-ahead BINDING]... [--accept-secret-changes]
```

| Flag | Default | Meaning |
|---|---|---|
| `--all` | off | Revert every recorded Worker even when a gradual deployment is open. Without it, a revert with a split open touches only the Workers that have one, and says which it skipped. A split Worker goes back to its stable (by `versions deploy` of the stable at 100%), the others to their previous deployment. Not with `--context`, `--worker` or `--to`. |
| `--context NAME` | every recorded Worker (only the split ones while a gradual deployment is open) | Revert this context alone (dotted name or Worker directory). A member of a [`[deploy.workers.<key>]`](/reference/tooling/manifest/#worker-groups) group is refused, naming the Worker that holds it. |
| `--worker NAME` | every recorded Worker (only the split ones while a gradual deployment is open) | Revert this Worker alone, by its directory name: a group's key, or a context's worker-directory form. A group is one script, so every member goes back together, atomically. Not with `--context`. |
| `--env NAME` | `default` | The environment to revert. |
| `--to VERSION` | what was live before the live release | A Cloudflare Worker version id to go back to; needs `--context` or `--worker`, since a version id belongs to one Worker. A git tag is not accepted: it names source, which means a rebuild. |
| `--dry-run`, `--plan` | off | Print each check's verdict and stop. Unlike `deploy --dry-run` it reads Cloudflare, so it needs credentials. |
| `--format short\|json` | `short` | Plan format. `json` is for CI. |
| `--yes` | off | Skip the confirmation. Never overrides a refusal. |
| `--accept-schema-ahead BINDING` | none | Assert that the D1 migrations applied after the target was built are additive, for this binding. Repeatable. |
| `--accept-secret-changes` | off | Accept secret changes made after the target was live. This restores the old values of any rotated secret; a `bynk migrate sweep` makes two harmless changes. |

It needs `CLOUDFLARE_API_TOKEN` (with Workers Scripts and D1 read access) and
`CLOUDFLARE_ACCOUNT_ID`. A version can be reverted only if the `bynk` that
deployed it recorded its deploy facts; for any earlier version, redeploy its
tag. A refusal exits non-zero and changes nothing.

**A split the ledger and the account disagree about.** A revert of a split Worker reads the split from
the account's history and refuses, changing nothing, when the ledger records a different pair of
versions or names another stable than the history shows. The refusal names
[`bynk lock forget-split`](#bynk-lock-forget-split), which removes that Worker's record so that the
revert reads the split from the history. A split whose stable the history cannot place, with no
ledger record, is refused too and still needs a manual `wrangler versions deploy` (with a record,
`bynk deploy --promote` finishes it); `--to` does not get past any of these.

**The JSON plan.** With `--format json`, `revert` writes the plan as one JSON document to
stdout, before it asks to confirm (and instead of the confirmation with `--dry-run`):

```json
{
  "version": 1,
  "environment": "default",
  "workers": [
    {
      "worker": "shop", "script": "shop",
      "live_version": "v2", "target_version": "v1",
      "checks": [
        { "check": "contracts", "subject": "shop", "verdict": "ok",
          "detail": "no skew against the other live Workers" }
      ],
      "ok": true,
      "lock_changes": true
    }
  ],
  "ok": true,
  "notes": []
}
```

`workers` is in the order they would be reverted. A worker's `ok` is `true` when none of its
`checks` refused, and the top-level `ok` is `true` when every worker's is. The run exits non-zero
when `ok` is `false`. `lock_changes` says whether the revert changes the Worker's entry in
`bynk.deploy.lock`, and `notes` are lines to read before confirming. Each check is
`{"check", "subject", "verdict", "detail"}`, and a refusal adds `code`, the registered
`bynk.revert.*` code, so a script matches on it. `verdict` is one of two words:

| `verdict` | Meaning |
|---|---|
| `ok` | The check found nothing that makes the rollback unsafe. It has no `code`. |
| `refused` | The check found something, `detail` says what, and `code` names it. The worker's `ok` is `false`. |

| `check` | What it looks at | Refusal `code` |
|---|---|---|
| `facts` | The deploy facts recorded on the live version and the target. | [`bynk.revert.facts_missing`](/reference/diagnostics/bynk.revert.facts_missing/) |
| `history` | Placing the live version and the target in the Worker's deployment history. | [`bynk.revert.history_unplaceable`](/reference/diagnostics/bynk.revert.history_unplaceable/) |
| `members` | A `[deploy.workers.<key>]` group holding the same contexts in both versions. | [`bynk.revert.membership_changed`](/reference/diagnostics/bynk.revert.membership_changed/) |
| `move` | An agent move: the Worker being a source or receiver of one under way, and the live version or the target being from the middle of one (a receive, commit or cancel phase). No `--accept-*` flag clears it. | [`bynk.revert.move_open`](/reference/diagnostics/bynk.revert.move_open/), [`bynk.revert.move_version`](/reference/diagnostics/bynk.revert.move_version/) |
| `contracts` | Contract hashes against the other live Workers, as if every selected Worker were reverted. | [`bynk.revert.contract_skew`](/reference/diagnostics/bynk.revert.contract_skew/) |
| `ids` | Each bound resource being the one `bynk.deploy.lock` records. | [`bynk.revert.id_unrecorded`](/reference/diagnostics/bynk.revert.id_unrecorded/) |
| `secrets` | A secret changed since the target was live. | [`bynk.revert.secret_changed`](/reference/diagnostics/bynk.revert.secret_changed/) |
| `d1` | D1 migrations applied after the target was built. | [`bynk.revert.database_schema_ahead`](/reference/diagnostics/bynk.revert.database_schema_ahead/) |
| `agent` | The agent schema version the target writes against stored instances. | [`bynk.revert.agent_schema_older`](/reference/diagnostics/bynk.revert.agent_schema_older/) |
| `layout` | The agent storage layout the target writes. | [`bynk.revert.layout_older`](/reference/diagnostics/bynk.revert.layout_older/) |
| `classes` | The Durable Object classes of the live version and the target. | [`bynk.revert.class_changed`](/reference/diagnostics/bynk.revert.class_changed/) |
| `container` | A container class the rollback restores. | none: it only passes, with a `warning:` in `detail` that running instances keep the image they started with. |
| `split` | A revert of a split that already landed (the stable is the only version), of which only the ledger's record is left. | none: it only passes. |

A check can appear for each binding or class it looks at, so a worker can have several of the
same `check`; match on `code`, not on position.

**A split Worker.** `bynk revert` puts a [split](#gradual-deployments) Worker back to its **stable**,
the version that served alone before the split, by deploying it at 100% (`versions deploy <stable>@100%`, message
`bynk revert`) instead of rolling back, so the candidate is never live again. The stable is read from the
Worker's history in the account, with secret changes and adjustments walked past; the ledger is the record
and is checked against it, and a disagreement is refused, naming both, with
[`bynk lock forget-split`](#bynk-lock-forget-split) as the remedy. Without `--all`, a revert while any
Worker is split reverts only the split Workers and says which others it skipped. Whether a split
Worker would be reverted is read from the account: in the JSON plan each is an entry of a `splits`
array (omitted when empty) of the same shape as the [deploy plan's](#gradual-deployments), with `state: "would_revert"`,
`source: "account"` and `ledger_agrees`, whether `bynk.deploy.lock` records that very pair at that share. A revert
whose own landing was not recorded finds the stable alone and removes the record. A record the account
no longer has (promoted or put back outside bynk) is an ordinary revert, rolling the Worker back to its previous deployment, with the record removed and a note
saying so; to clear such a record without rolling back, use `bynk lock forget-split`.

**Missing credentials.** A revert reads the account, so it stops when `CLOUDFLARE_API_TOKEN` or
`CLOUDFLARE_ACCOUNT_ID` is unset, once it has checked its own arguments and read `bynk.deploy.lock`.
With `--format json` it writes this to stdout, beside the `bynk: error:` line on stderr, and exits
non-zero:

```json
{
  "error": {
    "code": "bynk.cloudflare.credentials_missing",
    "missing": ["CLOUDFLARE_API_TOKEN", "CLOUDFLARE_ACCOUNT_ID"],
    "message": "set CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID to revert: …"
  }
}
```

`missing` names only the variables that are unset, and the `message` says what the token needs.
An `error` document replaces the plan, so a client reads `error` first. **Only this failure is a
structured document.** Every other failure of a revert (`--to` without `--context`, a
`bynk.deploy.lock` that does not read or records no deployed Worker, a `--context` or `--worker`
that is not recorded) is the `bynk: error:` line on stderr, a non-zero exit and an empty stdout, and
the other commands that read the account say the same on stderr.

---

## `bynk lock`

Changes to the lock files that are a person's decision: to `bynk.schema.lock` (`accept-order`, `accept-analytics`) and to `bynk.deploy.lock` (`forget-split`).

### `bynk lock accept-order`

```text
bynk lock accept-order <TYPE> [--path PATH]
bynk lock accept-order --all [--path PATH]
```

Accepts the new order of a `derives Ord` type: rewrites its entry under
`[orders]` to the field or variant order now declared. A reorder changes how
every value of the type sorts, so a build refuses it
([`bynk.types.ord_order_changed`](/reference/diagnostics/bynk.types.ord_order_changed/))
until it is accepted. Commit the rewritten lock with the reorder.

`TYPE` is the type's name, or `<unit>.<Type>` when two types share a name. `--all`
accepts every type whose order differs from the lock and prints each one.
`--path` is the project directory (default `.`). It reads the source without
checking it, and refuses a project that does not parse. **Exit code:** `0`, or
non-zero when the type is not found or the lock cannot be written. Accepting an
order that is already recorded says so and writes nothing.

### `bynk lock accept-analytics`

```text
bynk lock accept-analytics <INSTANCE> [--path PATH]
bynk lock accept-analytics --all [--path PATH]
```

Accepts the new column mapping of an `Analytics` instance written with `writeValue`:
rewrites its entry under `[analytics]` to the mapping written. Points already
written keep their old column positions, so a build refuses a reorder, a retyped field or a removed
field of the written record
([`bynk.analytics.mapping_changed`](/reference/diagnostics/bynk.analytics.mapping_changed/))
until it is accepted. Commit the rewritten lock with the change.

`INSTANCE` is the instance's name, or `<unit>.<Instance>` when two instances share a name. `--all`
accepts every instance whose mapping differs from the lock and prints each one. `--path` is the
project directory (default `.`). Unlike `accept-order` it checks the project, because the mapping is
read from the checked units, and refuses one that does not check. **Exit code:** `0`, or non-zero
when the instance is not found, the project does not check, or the lock cannot be written. Accepting
a mapping that is already recorded says so and writes nothing.

### `bynk lock forget-split`

```text
bynk lock forget-split (--worker NAME | --context NAME) [--env NAME] [--path PATH]
                       [--dry-run] [--format short|json] [--yes]
```

Removes one Worker's recorded gradual deployment, its `splits` entry, from `bynk.deploy.lock`. It is
the remedy for the two refusals `bynk revert` gives on a split Worker when the ledger and the account
disagree: the account is split between other versions than the ledger records, or the history shows
another stable than the ledger names. The refusal names the exact command. With the record gone, the
next `bynk revert` reads the split from the account's history, as it does for a split the ledger lost.

| Argument | Default | Meaning |
|---|---|---|
| `--worker NAME` | none | The Worker, by its directory name: a `[deploy.workers.<key>]` group's key, or a context's dashed name. One of `--worker` and `--context` is required; there is no `--all`. |
| `--context NAME` | none | The Worker holding this context (dotted name). Not with `--worker`. |
| `--env NAME` | `default` | The environment whose record to forget. |
| `--path PATH` | `.` | The project directory. |
| `--dry-run`, `--plan` | off | Print the plan and stop. Still reads Cloudflare. |
| `--format short\|json` | `short` | `json` writes the plan as one JSON document: `ok` (`true`), `environment`, `worker`, `case`, `ledger` (`stable`, `candidate`, `percentage`), `account` (the newest deployment's versions and shares), `history_stable` and `revert_would` (`deploy` and `over`) when the account is still split, `note` and `dry_run`. A refusal or a failed read is a document too: `ok: false`, `environment`, `worker`, `dry_run` and `refusal`, beside the `bynk: error:` line on stderr. Missing credentials are `revert`'s structured `bynk.cloudflare.credentials_missing` error. |
| `--yes` | off | Skip the confirmation, which a non-interactive run needs. It never overrides a refusal. |

It reads the Worker's deployments from Cloudflare (`CLOUDFLARE_API_TOKEN` with "Workers Scripts: Read",
and `CLOUDFLARE_ACCOUNT_ID`) and **never writes to Cloudflare**; the only file it changes is
`bynk.deploy.lock`. The plan shows the ledger's record, the account's, and what forgetting means:

- `case` `disagreement`: the account is still split, and the ledger names another pair or another
  stable. The plan gives the stable the history shows and what a following `bynk revert` would do
  (`revert_would`: the version it would put back at 100%). Forgetting drops the candidate's recorded
  contracts, expects and build identity, which the ledger held only for a promotion.
- `case` `promoted_outside_bynk`, `rolled_back_outside_bynk` or `not_split`: the account serves one
  version while the ledger still records a split, because the split was ended outside bynk (for
  example `wrangler versions deploy <candidate>@100%`). Forgetting changes no code. An ordinary
  `bynk revert` would roll the Worker back to its previous deployment just to clear the record,
  which is why this command is the way to clear it. After a split promoted outside bynk the Worker's
  own record still describes the stable, and the next `bynk deploy` records the build it pushes.

It refuses, changing nothing, when forgetting is not the remedy:

- the Worker has no `splits` entry in that environment, or an agent move is under way for it (finish
  the move with `bynk deploy` first, as `bynk revert` says);
- the ledger agrees with the account about the split: `bynk revert` takes it back to its stable, and
  `bynk deploy --promote` finishes it, and the record is what a promotion needs;
- the history cannot place the stable (it was pruned or edited outside bynk): `bynk deploy --promote`
  finishes a recorded split, and without a record **no bynk command settles it**: check the account and
  put the stable back with `wrangler versions deploy`.

**Exit code:** `0` after forgetting the record, or after a `--dry-run`; non-zero on a refusal, a
declined confirmation, or when the ledger or the account cannot be read. Commit the changed lock.

---

## `bynk migrate`

An agent's stored record migrates lazily, when it is next loaded. `bynk migrate`
shows where each agent class stands, and wakes every stored instance so the
class's **floor** can rise and the `migrate` steps below it can be deleted. See
[Retire old migration steps](/book/guides/agents-and-state/stateful-agent/#retire-old-migration-steps).

### `bynk migrate status`

```text
bynk migrate status [PATH] [--format short|json] [--locked] [--offline]
```

Offline. For each class `bynk.schema.lock` records, prints:

- its version and floor;
- each valid `migrate from N` step and the versions it covers;
- the versions that read forward without a step;
- any version with no path forward;
- the environments `bynk.deploy.lock` records its Worker in.

It checks the source against the lock, read-only, as `bynk check` does. A class
whose stored state changed in a way deployed data cannot be read through
(`bynk.agent.non_additive_state_change`) is listed with a `PENDING` line: the
version the lock records, what was removed, retyped or changed storage kind, any
rename hint, and whether a `migrate from N` step exists. The source's other
errors are listed after the classes, under `errors:`, rather than refusing the
project.

**Exit code:** `0` when the source has no error. `1` when it has any compile
error, a pending state change included (it still blocks `bynk build` and
`bynk deploy`), or when the project cannot be read (an unreadable lock, a bad
`bynk.toml`). The report prints in full whenever the project is readable.

`--format json` prints one document, `{ "classes": [...], "errors": [...] }`.
Each class has `class`, `version`, `floor`, `oldest_readable`, `steps` (`from`,
`covers_from`), `without_path`, `deployed_to` and `pending`: `null`, or
`locked_version`, `removed`, `retyped`, `rekinded`, `rename_hints`,
`rename_ambiguous` and `step_exists` (any declared step for the locked version clears the
pending error, so it is `false` today). Entries inside use snake_case keys too. Each entry of `errors` has `code`,
`message` and, when the error has a source file, `location` (`path:line:col`).
VS Code's State Migrations view reads it.

### `bynk migrate sweep`

```text
bynk migrate sweep [PATH] [--context NAME] [--env NAME]… [--batch N]
                   [--url WORKER=URL]… [--account ENV=ID]… [--yes]
```

Wakes every stored instance of the selected agent classes in the deployed
Workers. Each instance loads, runs any `migrate` step, and commits at its class's
current version. An instance already current is read and not written.

| Option | Meaning |
|---|---|
| `--context NAME` | Sweep one context's classes. |
| `--env NAME` | Sweep this environment (repeatable). Default: every environment `bynk.deploy.lock` records. |
| `--batch N` | Instances woken per request to a Worker (default 40, within the Free plan's 50 subrequests). |
| `--url WORKER=URL` | Where a Worker that doesn't serve on `workers.dev` is reached, by its deployed name. Repeatable. |
| `--account ENV=ID` | The Cloudflare account an environment is on, when `bynk.deploy.lock` doesn't record it. Repeatable. |
| `--yes` | Skip the confirmation. Required when not interactive. |

- **Credentials.** The instances are listed through Cloudflare's API, so the sweep
  needs both `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`. The token needs
  **Workers Scripts: Edit**: `wrangler` uses it too, to set and delete the run's key.
- **Accounts.** Each environment is swept on its own Cloudflare account: the one
  `bynk deploy` recorded in `bynk.deploy.lock`, or the one `--account` names. A run
  over several accounts needs a token that reaches all of them. An environment with
  neither is swept on `CLOUDFLARE_ACCOUNT_ID`, and raises no floor, because a Worker
  of the same name there might not be the one the environment runs. If an account has
  no Worker of the expected name, the sweep stops before it changes anything. An
  `--account` that contradicts the ledger is refused.
- **The run's key.** Each Worker gets a temporary secret, `BYNK_MIGRATE_KEY`, set
  before its first wake and deleted after its last. That includes when the sweep
  fails or you press Ctrl-C. Setting and deleting it each create a Worker version.
  Without the secret, the wake route answers `404`. A new secret takes a moment to reach
  every copy of the Worker, so the sweep waits up to 30 seconds for it, before a class's
  first wake and again if a later batch meets a copy without it.
- **Faults.** An instance that can't load is listed with the kind of its fault, such as
  `MigrationFailed`. `Fault` is an error of no known kind: the line names the error's class,
  and the Worker's log ([`bynk tail`](#bynk-tail)) has the error itself.
- **The floor.** A class's floor rises only when one run completed every
  environment the ledger records its Worker in. It rises to the oldest version
  any of them holds or writes. The account of each environment must be known
  (see **Accounts**). A narrower run (`--env`, `--context` aside) migrates
  but raises no floor, and the output says why.
- **After a deploy.** The floor also waits until each swept Worker's code was
  deployed at least 30 minutes earlier, because Cloudflare's listing can take about
  10 minutes to show a new instance. A run inside the window migrates, and says how
  many minutes remain. The deploy time comes from Cloudflare's deployments API.
  Changes to the sweep's own key are secret changes, not deploys, so they don't count.
- **The lock.** A raised floor rewrites `bynk.schema.lock`; commit it.
- **Duplicates under `@unique`.** A [`@unique(by: k)`](/reference/agents/#unique) added to a `Map`
  that already holds data is enforced only on new commits, so a value two keys already hold stays
  until a commit touches it. The wake reads each `@unique` index and the sweep reports what it
  finds under the class's line, for example
  ``@unique(by: email) on `people`: 3 values are held by more than one key: 2, 2 and 4 holders (in 2 instances)``.
  The report is the map, the field, how many values are shared and how many keys hold each. It
  never names a stored value, a hash of one or the keys that hold it. It is information: it
  neither fails the sweep nor holds a class's floor.

**Exit code:** `0` when every selected instance woke; non-zero otherwise.

## `bynk add`

```text
bynk add <ORG/PACKAGE>[@RANGE] [--as ALIAS] [--path PATH] [--format short|json]
```

Add a registry dependency: the highest release the package's registry offers
that this `bynk` can use (or the highest version matching `RANGE`), written to `[dependencies]` as
`<alias> = { package = "…", version = "^<version>" }` without reformatting the
rest of `bynk.toml`, then resolved and locked like `bynk fetch`. The alias
defaults to the package segment; an alias already in `[dependencies]` is
refused. Without a `RANGE`, a pre-release is taken only when the package has no
release; to take one otherwise, name it, as in `acme/money@^2.0.0-beta.1`. With `--format json` it prints the entry it wrote on stdout:
`{ "added": { "alias": "money", "package": "acme/money", "version": "^1.4", "gates": [] } }`.

When the package's own `bynk.toml` lists [experimental features](/reference/tooling/manifest/#unstable)
that your project doesn't allow yet, `bynk add` names them, and `gates` holds them. It doesn't edit
your `[unstable]` table, because opting in is your choice, and you may not need them all: `bynk check`
says which ones your build uses.

## `bynk search`

```text
bynk search <ORG/PACKAGE> [--path PATH] [--format short|json]
```

Look a package up on the registry its organisation routes to (in the project at
`PATH`), through the same verifying client a build uses: every version its
signed index lists, and the newest one that is neither yanked nor withdrawn.
It is an **exact** lookup: a registry's index is a file per package, with no
listing or free-text search to query. To browse or search the first-party
registry, use [packages.bynk-lang.dev](https://packages.bynk-lang.dev). A name the registry doesn't hold, an
organisation that routes nowhere and a registry that can't be reached all print
the reason on stderr and exit non-zero, with nothing on stdout.

```json
{ "package": "acme/money", "registry": "acme-internal", "latest": "1.4.0",
  "versions": [{ "version": "1.3.0", "checksum": "sha256-…", "yanked": false, "withdrawn": null }] }
```

`latest` is `null` when every version is yanked or withdrawn. This is what
[vscode-bynk](/reference/tooling/vscode-bynk/) asks for **Add Dependency…** and its
upgrade lenses; the editor never queries a registry itself.

## `bynk deps`

```text
bynk deps [--path DIR] [--format short|json]
```

List `[dependencies]` and `[dev-dependencies]` with what `bynk.lock` resolved
each to. Offline: it reads `bynk.toml` and `bynk.lock` only. Each entry has its
`alias`, `package`, `dev`, `kind` (`registry`, `git` or `path`), `requested`
(the version range, git revision or path), `source` (the registry name, git URL
or path) and `locked` (the version `bynk.lock` pins, or `null`).

## `bynk publish`

```text
bynk publish [--path DIR] [--dry-run] [--expect-checksum CHECKSUM] [--format short|json]
```

Publish the package at `DIR` (default: the project holding the current
directory) to the registry its organisation routes to in `[registries]`. It
resolves and checks the package first — a package that doesn't check isn't
published — refuses one without a `version` or with a `path`/`git` dependency,
packs it, and uploads it to the registry's [publish API](/reference/tooling/registry-protocol/#publish-api).
The registry signs it. `bynk publish` then reads the new index line back,
verifying its signature and that its checksum is the tree it sent.

The token is the first of these:

1. `BYNK_REGISTRY_<NAME>_TOKEN`, which overrides every saved token;
2. the organisation's own slot, `[registries.<name>.organisations.<org>] token`
   in `~/.config/bynk/credentials.toml`, where
   [`bynk org token mint --save`](#bynk-org) puts one;
3. the registry-wide `[registries.<name>] token`, for any organisation without
   its own slot.

A first-party publish token acts for one organisation, so someone who publishes
for two keeps one slot for each. Resolving and fetching dependencies use only
the variable and the registry-wide slot. A `401` or `403` says which of these
the refused token came from. With
`--dry-run` it checks and packs, prints what it would publish, and uploads
nothing. With `--format json` it prints `package`, `version`, `checksum`,
`registry`, `dry_run`, `gates` and the `files` it packs (each with its `path` and
`bytes`) on stdout, for a `--dry-run` as for the real thing. `gates` are the
[experimental features](/reference/tooling/manifest/#unstable) the package lists, which it also
prints: the projects that depend on it may need to allow them. With
`--expect-checksum`, it refuses before uploading anything unless the package
packs to that checksum, so what a `--dry-run` reported is what gets published
or nothing is. The editor's
**Publish…** shows that plan and publishes only after a confirmation. A refusal is
`bynk.registry.publish_refused`, with the registry's
reason; a registry without an API points you to `bynk registry add`.

A registry read through a mirror (a `[registries.<m>]` with
`mirror-of = "<name>"`) is refused, `--dry-run` included, before anything is
fetched: the mirror's `config.json` names the publish API, and a mirror's word
isn't the registry's. Publish from a project without the mirror.

## `bynk yank`

```text
bynk yank <ORG/PACKAGE> <VERSION> [--undo] [--path DIR]
```

Yank a published version through its registry's API (`--undo` clears it), then
confirm it by reading the index back. A yanked version is kept for locked
builds and never newly chosen. The registry is the one the package's
organisation routes to in the project at `DIR`; like `bynk publish`, it is
refused when a mirror serves that registry, and it finds its token the same
way, preferring the organisation's own slot.

## `bynk login`

```text
bynk login [--registry NAME] [--path DIR]
```

Sign in to a registry's accounts, which the hosted first-party registry serves
beside its publish API. `bynk login` runs GitHub's device flow: it prints a
URL and a code, and you approve the code in your browser. Never enter a code you
didn't request. It then polls the registry at the interval the registry gives,
and less often whenever the registry asks it to slow down, until you approve,
decline, or the code expires.

The registry is `--registry`, by its `[registries]` name in the project at
`DIR`, and the first-party registry by default. Its account API sits beside the
`api` in its verified `config.json`; a registry with no `api`, or one served by
`bynk registry serve`, has no accounts. A registry read through a mirror is
refused, so the account token reaches only the registry itself.

The **account token** (`bynka_…`, valid for 30 days) is kept in the credentials
file, apart from publish tokens:

```toml
# ~/.config/bynk/credentials.toml ($XDG_CONFIG_HOME/bynk/credentials.toml), mode 0600
[registries.bynk]
token = "bynk_…"            # a publish token for any organisation without its own

[registries.bynk.organisations.acme]
token = "bynk_…"            # acme's publish token: bynk publish, bynk yank

[accounts.bynk]
token = "bynka_…"           # the account token: bynk login, bynk org
login = "ann"
expires-at = 1795392000000
```

`BYNK_ACCOUNT_<NAME>_TOKEN` overrides the saved session; an operator's token
with `operate` works there too, for `bynk org claim --owner`. An account token
can't publish, and a publish token can't manage an organisation. A refusal is
`bynk.registry.account_refused`, with the registry's reason.

## `bynk logout`

```text
bynk logout [--registry NAME] [--path DIR]
```

End the session on the registry and remove `[accounts.<name>]` from the
credentials file. It can't unset `BYNK_ACCOUNT_<NAME>_TOKEN`, and says so.

## `bynk org`

```text
bynk org claim <ORG> [--block] [--owner LOGIN]
bynk org show <ORG> [--format short|json]
bynk org block <ORG>
bynk org unblock <ORG>
bynk org member add <ORG> <LOGIN>
bynk org member remove <ORG> <LOGIN|ID>
bynk org token mint <ORG> [--can publish,yank] [--days N] [--note TEXT] [--save [--force]]
bynk org token revoke <ORG> <ID>
```

Each takes `--registry NAME` and `--path DIR` too. Without `--registry`, the
organisation picks the registry, as for `bynk publish`: the `[registries]` entry
whose `organisations` lists it, else the first-party registry. Sign in first
with `bynk login`.

| Subcommand | What it does |
|---|---|
| `claim` | Claims a free name: you become its owner and first member. The registry decides who may claim which name; the first-party one takes [your GitHub login or an organisation you own](/book/guides/projects-build-and-deployment/publish-a-package/#claim-your-organisation). `--block` holds the name without publishing. A reserved name is refused; an operator claims it for someone with `--owner`. |
| `show` | Prints the owner, the members (GitHub login and id), whether the organisation is blocked, and its publish tokens: id, capabilities, expiry, who minted it and its note. Never the tokens themselves. `--format json` prints the registry's answer. |
| `block`, `unblock` | Blocks or unblocks the organisation (the owner only). A blocked organisation refuses every publish. |
| `member add` | Adds a GitHub user as a member (the owner only); they may mint publish tokens. |
| `member remove` | Removes a member by login or GitHub id (the owner only), which ends every token they minted. |
| `token mint` | Mints a publish token for the organisation that can `publish`, `yank` or both (the default), for 1 to 365 days (default 90). It's shown once: alone on stdout, so it can be piped into a CI secret. With `--save` it's written to the organisation's own slot, `[registries.<name>.organisations.<org>] token`, instead, where `bynk publish` and `bynk yank` read it; if that slot holds a different token, `--save` refuses (and mints nothing) unless `--force`. The registry-wide slot and other organisations' slots are left alone. |
| `token revoke` | Revokes a token by the id `show` prints, or a unique prefix of it (the owner, or the member who minted it). |

From nothing to a first publish:

```bash
bynk login --registry bynk
bynk org claim acme
bynk org token mint acme --save
bynk publish
```

## `bynk registry`

Build a registry in a directory — see
[Run a private registry](/book/guides/projects-build-and-deployment/run-a-private-registry/)
and the [Registry protocol](/reference/tooling/registry-protocol/).

```text
bynk registry init <DIR> --id <ID> [--key-out <FILE>]
bynk registry add <DIR> <PACKAGE-DIR> --key <FILE>
bynk registry yank <DIR> <ORG/PACKAGE> <VERSION> [--undo]
bynk registry withdraw <DIR> <ORG/PACKAGE> <VERSION> --reason <TEXT>
bynk registry serve <DIR> --key <FILE> --tokens <FILE> [--listen ADDR]
bynk registry token <TOKENS-FILE> --org <ORG>... [--can publish,yank]
bynk registry conformance <INDEX-URL> --org <ORG> [--name NAME] [--key KEY] [--narrow-token-env VAR] [--max-upload BYTES] [--format short|json]
bynk registry conformance <INDEX-URL> --read-only [--package ORG/PACKAGE]
bynk registry rotate <DIR> --key <CHAIN-KEY> --key-out <FILE>
bynk registry delegate <DIR> --key <CHAIN-KEY> --delegate-out <FILE>
bynk registry revoke <DIR> <ed25519:KEY> --key <CHAIN-KEY> [--force]
bynk registry resign <DIR> --key <SIGNING-KEY>
```

| Subcommand | What it does |
|---|---|
| `init` | Writes `<DIR>/config.json` and a new ed25519 signing key (default `./<ID>.key`, refused inside `<DIR>`), and prints the `key = "…"` line consumers pin. The id follows `[a-z][a-z0-9-]*` and is not a `[registries]` name, so `bynk`, the first-party registry's own id, is accepted here even though a project's `[registries.bynk]` is refused. |
| `add` | Signs with the newest chain key or a valid, unrevoked delegate. Packs the package (its sources; never `out/`, `node_modules/` or hidden files), signs its index line with the registry's current key, and appends it. A version already present with a different tree, or a `path`/`git` dependency, is refused; the identical tree again changes nothing. |
| `yank` | Marks a version yanked (`--undo` clears it): kept for locked builds, never newly chosen. Nothing is deleted or re-signed. `--undo` refuses a withdrawn version. |
| `withdraw` | [Withdraws](/reference/tooling/registry-protocol/#withdrawals) a version — a takedown: yanks its line, records `--reason` (one line, at most 500 characters) as its `withdrawn`, and deletes its archive, unless another version names the same tree (kept, with a warning). Nothing is re-signed. Re-run after a failure, it finishes deleting the archive. Final: it otherwise refuses a version already withdrawn, and `add`, the publish API and `yank --undo` then refuse that version too. |
| `serve` | Serves `<DIR>` over HTTP with the [publish API](/reference/tooling/registry-protocol/#publish-api) at `/api` (recorded as `"api"` in `config.json`), signing uploads with `--key` and authorising them with `--tokens`. It binds `127.0.0.1:8730` by default and handles one request at a time, so writes never interleave. It speaks plain HTTP: to serve beyond the machine, put a TLS-terminating proxy in front. The key and tokens files must be outside `<DIR>`. |
| `rotate` | Appends a link to the [key chain](/reference/tooling/registry-protocol/#trust): a new key (written to `--key-out`, refused inside `<DIR>`), signed by the current chain key. Clients pinned to an older key follow the chain, and every valid delegation and revocation is re-signed with the new key, so a client pinned to it accepts them too. |
| `delegate` | Creates a key that may sign index lines and nothing else, delegated by the newest chain key (so every client, whichever link it trusts, accepts it); use it as `serve`'s or `add`'s `--key` and keep the chain key offline. Makes the config protocol 2. |
| `revoke` | Revokes a delegate, signed by the newest chain key. Refuses when a line would be left with no valid signer — `resign` first — unless `--force`. |
| `resign` | Re-signs every index line with the given key (the newest chain key or a valid delegate); only each line's `sig` changes. A line no key the registry knows signed (chain, delegate, or revoked delegate) is refused, never laundered. Don't run it while a server is publishing to the same directory: a line appended mid-run would be lost. |
| `conformance` | Checks a registry against the [protocol](/reference/tooling/registry-protocol/#conformance): each check passes, fails or is skipped, and any failure is `bynk.registry.nonconformant` (exit 1). A full run publishes one throwaway package under `--org`, using the token for `--name` (default `conformance`, so `BYNK_REGISTRY_CONFORMANCE_TOKEN`), and leaves it yanked; `--read-only` publishes nothing. |
| `token` | Mints a publish token for the organisations named by `--org` that can `publish`, `yank` or both (the default), appends its sha256 to the tokens file (created private), and prints the token once. Restart `serve` to pick it up. |

---

## `bynk explain`

Explain a diagnostic code — the longer-form answer behind a `bynk.*` error, the
analogue of `rustc --explain`. When you hit an error like
`bynk.resolve.unknown_type`, `bynk explain bynk.resolve.unknown_type` prints
what the rule is, *why* it exists, a minimal before/after example, and a link to
the relevant [Book](/book/) concept page. Runs entirely in-process — it shells
nothing and reads no network, so the blurb is the complete, offline answer.

```text
bynk explain <CODE>
```

| Argument | Meaning |
|---|---|
| `CODE` | The diagnostic code to explain, e.g. `bynk.resolve.unknown_type`. |

The explanations are curated highest-traffic-first, so coverage grows over time:
a recognised code that is not yet curated prints its one-line summary and a
pointer to the [diagnostic index](/reference/diagnostics/) rather than a
full explanation. The same compiler-owned mapping powers the editor's clickable
diagnostic-code links (`codeDescription`) and the language server's
`bynk/explain` request, behind VS Code's **Explain** quick fix, so the CLI and
the editor never disagree.

**Exit code** — `0` for any code the compiler recognises (explained or not);
non-zero for an unrecognised code. A misspelt code that is close to a real one
also gets a `did you mean` line, found by the same search as
`bynk check --fix=<code>`, so the two commands suggest the same code:

```text
$ bynk explain bynk.types.not_orderabel
error: `bynk.types.not_orderabel` is not a diagnostic code the compiler emits.
did you mean `bynk.types.not_orderable`?
Diagnostic codes look like `bynk.resolve.unknown_type`; see … for the full list.
```

A code far from any real one gets the message without the suggestion.

---

## `bynk book`

Print or search the [Book](/book/) — every tutorial, guide, reference page and the
specification, in reading order, then [Bynk by Example](/by-example/). The text is
embedded in the `bynk` binary when it is built, so it is the Book **for this
toolchain**: it describes what this version compiles, and it needs no network. The
editor's `bynk_search_book` [language-model tool](/reference/tooling/vscode-bynk/)
calls it.

```text
bynk book [WORDS… | --search QUERY [--detail full|titles] [--releases] | --section ID]
          [--format text|json]
```

| Argument | Default | Meaning |
|---|---|---|
| *(none)* | | Print the whole Book as plain text. The first line names the version (`Bynk Book v<version>`). |
| `WORDS…` | | Bare words are a search: `bynk book Clock` is `bynk book --search Clock`, and `bynk book Log since` searches `Log since`. They take the same `--detail`, `--releases` and `--format`, and are not combined with `--search` or `--section`. |
| `--search QUERY` | | Print the five sections that best match the words in `QUERY` instead, each with its page link and the version it came from. A word in a heading counts for more than one in the body, and a section holding every word beats one holding some. A section's page also weighs on its score: recipes (pages under `/by-example/recipes/`, when the Book has them) rank a little higher, the specification and the diagnostic index a little lower, and release notes are left out (see `--releases`). |
| `--detail` | `full` | With a search: `full` prints an excerpt of each of the best five sections; `titles` prints one line for each of the best ten, ``n. Page › Heading — `<section id>` — first sentence``, so you can choose before reading. |
| `--releases` | off | With a search: also search the release notes, which a search leaves out so that plain words do not land on one. Use it for "when did this change?". |
| `--section ID` | | Print one section, and the headings under it, by the id a titles search printed. An unknown id is an error. Not with `--search`. |
| `--format` | `text` | With `--search` or `--section`: `text` is Markdown; `json` is one document with `version`, `results` (each with `trail`, `id`, `url` and `text`, or `summary` at `--detail titles`) and, for a search, `query` and `detail`. |

**Section ids.** A section is a heading and the text under it, and its id is the
page path and the heading's anchor: `reference/agents#erase` is the section
anchored `erase` on the page `/reference/agents/`. The anchor is the one the site
uses: an explicit `{#anchor}` on the heading if it has one, otherwise the heading
text lower-cased, with punctuation dropped and spaces turned into hyphens. A
heading repeated on a page gets `-1`, `-2` on its later copies. Ids follow the
Book's headings, so a retitled heading changes its id.

A `bynk` built from source without the bundle (a plain `cargo build`; the release
binaries and `cargo install bynk` always carry it) has no Book: it prints "no Book bundled in this build"
on stderr and the hosted copy at `bynk-lang.org/llms-full.txt` is the fallback.

**Exit code** — `0` when it printed the Book, search results (including a search
with no match) or a section; `1` when this build carries no Book or `--section`
names no section; `2` for arguments that do not go together.

---

## `bynk upgrade-notes`

Print the [Upgrading](/reference/upgrading/) entries between the version you are on and
the `bynk` you run, so a long jump across many releases is
one command rather than a page to scroll. The page is embedded in the binary when it is
built from the same file the site publishes, so the entries are those of this toolchain
and need no network.

```text
bynk upgrade-notes --from VERSION
```

| Argument | Meaning |
|---|---|
| `--from VERSION` | The version you are upgrading from, with or without the leading `v` (`X.Y.Z`, `vX.Y.Z`, `X.Y.Z-rc.N`). The entries printed are those after it, up to and including the running toolchain, oldest first. |

Versions are ordered by [semver](https://semver.org/), so a pre-release sorts before the
release it leads to: `X.Y.Z-rc.1` < `X.Y.Z-rc.2` < `X.Y.Z`. A `--from` that is not a
version, is newer than this toolchain, or is not a version any release carried is an
error rather than an empty answer. When no entry falls in the range it says so: nothing
in that span is recorded as breaking. A `bynk` built from `main` also prints the entries
under **Unreleased**, since it has those changes.

Every install route carries the Upgrading page: the release binaries and installers, and
`cargo install bynk` (the crate package ships the same files, staged at publish time). Only a
build from a source checkout that has no `site/` directory has none, as with
[`bynk book`](#bynk-book): it says "no Upgrading page bundled in this build" and the hosted
[Upgrading](/reference/upgrading/) page is the fallback.

**Exit code** — `0` when it printed entries or found none in range; `1` for a `--from` it
refuses, or when this build carries no Upgrading page.

---

## `bynk mcp`

Serve the toolchain's read-only answers to an AI agent over the [Model Context
Protocol](https://modelcontextprotocol.io/), on stdin and stdout. A client
launches it as a subprocess; it exists so an agent can ask the installed
toolchain about Bynk rather than rely on remembered syntax. Per-client set-up is
in [`bynk mcp`](/reference/tooling/bynk-mcp/).

```text
bynk mcp [PATH]
```

| Argument | Default | Meaning |
|---|---|---|
| `PATH` | `.` | The workspace the tools may read. A tool's `file` argument must be inside it. |

Eight tools: `bynk_get_diagnostics`, `bynk_check`, `bynk_explain_diagnostic`,
`bynk_describe_symbol`, `bynk_get_documentation`, `bynk_get_architecture`,
`bynk_get_wire_contract` and `bynk_search_book` (the same search as
[`bynk book --search`](#bynk-book)) — the same names and inputs as the VS Code
extension's language-model tools. All are read-only: nothing is written, emitted
or fetched.
Each call analyses the project from the files on disk, in-process, and answers
in compact Markdown with `path:line:column` locations.

Standard output carries protocol messages only; diagnostics about the server
itself go to standard error. The server runs until its input closes.

**Exit code** — `0` when the client closes the connection; non-zero if `PATH` is
not a readable directory.

---

## `bynkc` (removed)

There is no `bynkc` executable, and no `bynkc-<target>` release asset. Use `bynk`: `bynk check`,
`bynk fmt`, `bynk compile` and `bynk test`. `BYNK_BYNKC`, `BYNK_ALLOW_SKEW` and a
`--allow-skew` flag do not exist either: there is no separate compiler to pin or to drift from, so
passing `--allow-skew` is an unknown-flag error. (`--accept-compatible-skew` on `bynk deploy` is
unrelated: it concerns the contracts between deployed services.)

---

## `bynk doctor`

Survey the toolchain — grouped by capability — and print the exact remedy for
anything missing. Documented in full in the guide [Check your environment with
`bynk doctor`](/reference/tooling/editor-and-tooling/doctor/).

```text
bynk doctor [PATH] [--only CAPABILITY] [--strict] [--format human|short|json]
```

| Argument | Default | Meaning |
|---|---|---|
| `PATH` | `.` | Project directory, for project-local `node_modules/.bin` resolution. |
| `--only CAPABILITY` | — | Scope the check — and the exit code — to one of `compile`, `test`, `deploy`, `editor`, `build`. |
| `--strict` | — | Treat every warning (optional gaps, `npx` provisionability, minor skew) as a failure. For CI. |
| `--format` | `human` | `human` is a grouped table; `short` and `json` are the stable scriptable surface. |

**Exit code** — Bare `bynk doctor` is informational: it exits `0` unless the
compiler itself is unusable. `--only <capability>` gates on that capability; `--strict`
fails on any warning.

In a project that declares account resources (KV, R2, D1, queues, Vectorize,
Hyperdrive, an event subscriber or a linked kind), the `deploy` block carries a
`cloudflare api` row: whether `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`
are set. It never reads their values. It is a warning at most, never a failure,
so neither `bynk dev` nor `--only deploy` stops on it.

A project with an event subscriber (`from Events(…)`) also gets an
`event delivery` row, a warning that says what Workers Free allows: about 3,300
deliveries a day under the Queues allowance, that events may be lost past it,
and that Free keeps undelivered events for 1 day at most (14 days on paid
plans). `bynk` doesn't read the account's plan, so the row appears for every such
project, and like the row above it never fails a run.
