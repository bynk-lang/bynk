---
title: "Check your environment with `bynk doctor`"
---
**Goal:** find out whether your machine is ready to compile, test, and deploy
Bynk — before you hit a broken command.

Bynk has a Rust side (the `bynk` compiler) and a Node side (`tsc`/`tsx` to run
the emitted TypeScript, `wrangler` to deploy to Cloudflare). `bynk doctor`
checks both in one go and prints the exact remedy for anything missing.

> **Understand — the toolchain has two halves.** `bynk` compiles Bynk to
> TypeScript; that's pure and needs nothing but the compiler. *Running* the
> output (`bynk test`) needs Node and a TypeScript runner; *deploying* needs
> `wrangler`. `bynk doctor` groups its checks along exactly those lines, so you
> are never told you're "unhealthy" for lacking a tool you don't need.

## Run it

```sh
bynk doctor
```

You'll get a grouped report — one block per capability — showing each tool's
**presence, version, and provenance**, with a fix line under anything that
isn't ready:

```text
bynk doctor — environment report
driver: bynk 0.66.0
compiler: in-process

✓ compile [ok]
    compiler — in-process
✓ test [ok]
    node — v22.12.0 (path)
    tsc | tsx — tsc v7.0.2 (path)
! deploy [warn]
    node — v22.12.0 (path)
    wrangler — provisionable via npx (not installed)
      ↳ fix: npm install -g wrangler@4.171.0, or clear a stale npx cache (~/.npm/_npx)
· editor [note] (optional)
    bynk-lsp — missing
      ↳ fix: install bynk-lsp (or download from releases)
```

## The capability groups

| Capability | Needs | Missing means |
|---|---|---|
| **compile / check / fmt** | nothing — the compiler is built into `bynk` | always available |
| **`bynk test`** | Node ≥ 22.13 **and** `tsc` (TypeScript 7) or `tsx` | you can't run `test` blocks |
| **dev / deploy** | Node ≥ 22.13 **and** `wrangler` (4.162.0 or newer) | you can't deploy to Cloudflare |
| **editor** *(optional)* | `bynk-lsp` | a note — editor features only |
| **build-from-source** *(optional)* | a Rust toolchain | shown only inside the Bynk repo |

The `test` and `deploy` blocks end with a `package manager` row, naming the tool
`bynk test`, `bynk dev` and `bynk deploy` install a build's npm packages with and
the rule that chose it, for example `pnpm (pnpm-lock.yaml is at the project root)`.
It is informational: no package manager found is not a failure, since only a
project with npm dependencies needs one. See [Installing npm
packages](/reference/tooling/bynk-cli/#installing-npm-packages).

A `node` below the floor (Node **22.13**: 22 is the oldest major still in
support, and 22.13 its first release to load `node:sqlite` without a flag) is
reported as a warning, `v20.11.0 below floor (≥ 22.13)`, with the fix to install a
newer one. `bynk test --inspect` checks its own minor floor on top of that: Node
≥ 22.6 to run, ≥ 22.18 for source-mapped breakpoints.

An installed `wrangler` older than **4.162.0** is a warning too:

```text
    wrangler — v4.100.0 (path), below 4.162.0, the oldest this Bynk release supports: `bynk dev` may not serve compatibility date 2026-08-11, and agents can't deploy
      ↳ fix: npm install -g wrangler@4.171.0
```

Until v1.0.0 the minimum tracks the newest wrangler at each Bynk release. Every
generated `wrangler.toml` pins a `compatibility_date`, and an older wrangler's
runtime can refuse a newer date outright. It doesn't fall back, so `bynk dev`
would fail. `bynk dev` prints the same warning before it serves. A
wrangler that `doctor` would fetch with `npx` can't be versioned without running
it. If `bynk dev` then fails with "This Worker requires
compatibility date …", the npx cache holds an older wrangler: clear
`~/.npm/_npx`, or install one with `npm install -g wrangler@4.171.0`. (Under pnpm, bun
or Yarn, the fix is that tool's install command, such as `pnpm add -g
wrangler@4.171.0`.)

An older wrangler also can't deploy an agent. Every generated `wrangler.toml`
declares its Durable Object classes in an `exports` map, which wrangler reads
from 4.107.0, and the generated configuration is untested below the minimum, so
`bynk deploy` refuses to push a context with an agent on an older one, naming
the version and the fix. A project with no agent still
deploys, which is why `doctor` keeps this a warning rather than failing
`--only deploy`.

A project that declares an account resource gets a `cloudflare api` row in
the `deploy` block. That means a `capability … =` of `Kv`, `R2`, `D1`, `Queue`,
`Vectorize`, `Postgres`, `MySql`, `StoredSecret`, `AiSearch` or
`MtlsCertificate`, a `queue(…)` source, or a use of the bare `Kv`. The row says
whether `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` are set: `bynk deploy`
creates, checks and deletes those resources through Cloudflare's API, which a
`wrangler login` session does not reach.

```text
    cloudflare api — CLOUDFLARE_ACCOUNT_ID not set
      ↳ fix: set CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID: `bynk deploy` creates, checks and deletes this project's account resources through Cloudflare's API; `wrangler login` covers the push only
```

It is a warning at most, never a failure. `bynk dev` runs the same gate and
needs no token, and a redeploy whose resources are all recorded needs none
either. `bynk deploy` itself refuses, before its confirmation, exactly when a
step needs one. `--strict` escalates the warning, as it does every warning. The
row is offline: it reads only whether each variable is set, never its value,
and makes no call to check the token.

The emitted TypeScript is verified under **TypeScript 7** (what `npm install -g
typescript` installs), the only supported major. A
`tsc` below 7 is a warning, `below supported (≥ 7)`, with the fix
`npm install -g typescript@7`. A `tsc` newer than 7 is reported as
`untested (verified up to 7)` but stays `ok`: it says the emitted output hasn't
been checked under that major yet, not that anything is wrong. So
`bynk doctor --strict` doesn't fail the day a new TypeScript major ships. `tsx`
also satisfies the requirement, but it only runs the tests: it doesn't
type-check them.

**The native `tsc` executable.** TypeScript 7's `tsc` on `PATH` is a small Node launcher that
starts the platform's native compiler, which costs about 40 ms on every run. `bynk` starts the
native executable directly when it can find it, and runs the launcher otherwise (so a `tsc` before 7,
a shim script, or a package installed without its platform package behaves as before; nothing is
reported, and a native executable that will not start falls back to the launcher). This relies on
the layout of the `typescript` package, mirrored from its own `lib/getExePath.js`: the launcher is
`<package>/bin/tsc` in the package named `typescript`; the platform package is
`@typescript/typescript-<platform>-<arch>` (`process.platform` and `process.arch` as Node spells
them: `linux-x64`, `darwin-arm64`, `win32-x64`), found as Node resolves it from `<package>/lib` (the
nearest `node_modules` up the tree that holds it, so a hoisted or pnpm-linked one is found); and the
executable is that package's `lib/tsc` (`lib/tsc.exe` on Windows). A new TypeScript release that
moves any of these needs `bynk_driver::tools::ladder::native_tsc` taught the new layout; until then
it falls back to the launcher, which is the same compiler. The output and the exit status are
identical through either path, so `bynk.codegen.tsc_failed` reads the same.

### Provenance, and why a runner isn't "ok"

Each tool reports **where** it was found: on your global `PATH`, in a
project-local `node_modules/.bin`, or only **provisionable** through your package
manager's runner: `npx`, `pnpm dlx` or `bunx`. The row names the one it would use
("provisionable via `pnpm dlx`"), and its `--format json` provenance is `npx`,
`pnpm-dlx` or `bunx`. That last one is a warning, not a pass: the runner
*downloads* the package the first time you use it, so an environment that "works
via `npx`" still pauses to fetch on first real use. `doctor` tells you the
difference.

The runner and the fix lines follow the [package
manager bynk detects](/reference/tooling/bynk-cli/#installing-npm-packages) for the project (the `package
manager` row): `pnpm add -g wrangler@4.171.0` for a pnpm project, `bun add -g` for bun,
`yarn global add` for Yarn classic. Yarn classic has no runner, so `doctor` names
`npx` when it is on `PATH`. A project-local fix uses `pnpm add -D`, `bun add -d`
or `yarn add -D` the same way.

### The in-process compiler

`bynk` **links the compiler in-process**, so compiling needs no separate compiler
binary — `compile` is always available, and there is no version to drift. The
`compiler` row always reads `in-process`. (`bynkc`, which used to be a separate compiler binary, no longer exists; see [`bynkc` (removed)](/reference/tooling/bynk-cli/#bynkc-removed).)

## Exit codes — for scripts and CI

The exit code depends on **what you asked about**:

- **Bare `bynk doctor`** is informational. It surveys everything but only fails
  if the compile floor is broken — which, with the in-process compiler, cannot
  happen — so a compile-only user exits `0` even without Node or `wrangler`.
- **`bynk doctor --only <capability>`** gates on one capability. `bynk doctor
  --only deploy` exits non-zero on a machine that genuinely can't deploy.
- **`bynk doctor --strict`** turns *every* warning — optional gaps, `npx`
  provisionability — into a failure. Use it for an all-green CI gate.

## Machine-readable output

Two formats are a stable, scriptable contract:

```sh
bynk doctor --format short    # one `capability: level (remedy)` line per row
bynk doctor --format json     # structured, for CI
```

```text
compile: ok
test: ok
deploy: warn (npm install -g wrangler@4.171.0, or clear a stale npx cache (~/.npm/_npx))
editor: note (install bynk-lsp (or download from releases))
```

`doctor` only **reports** — it never installs anything. Copy the fix line it
prints and run it yourself.

## From VS Code

**Bynk: Doctor** in the [VS Code extension](/reference/tooling/vscode-bynk/) runs
`bynk doctor --format json` in your project and shows the report as a checklist,
grouped by capability. Each gap carries its remedy, with buttons to run its
command in a terminal (after you confirm it), open a link or the relevant
setting, or copy it. The extension doesn't run the doctor on its own. A test
run, debug session or dev server that fails on a missing tool offers **Run
Doctor**, scoped with `--only` to what failed. If `bynk` itself can't be found,
the doctor can't run either, so the extension says how to install it instead.

## Related

[`bynk dev`](/book/guides/projects-build-and-deployment/run-locally/) pre-flights the
same **deploy** capability (Node + `wrangler`) before it serves, so a green
`bynk doctor --only deploy` is exactly what `dev` needs to run.
