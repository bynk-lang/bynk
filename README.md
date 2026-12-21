# Bynk

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#licence)
[![Rust 2024 (MSRV 1.98)](https://img.shields.io/badge/rust-2024%20edition%20%C2%B7%20MSRV%201.98-orange.svg)](rust-toolchain.toml)

**Bynk** is a statically typed, *architecture-first* programming language for
building services. The shape of a program — its contexts, services, agents, and
the types that flow between them — is part of the language, not a convention
layered on top. Bynk compiles to **typed TypeScript** and targets **Cloudflare
Workers**.

> Bynk is **stable from 1.0**: a program that compiles on one 1.x release keeps
> compiling on the next ([what that covers](https://bynk-lang.org/reference/stability/)).
> The language grows in small, spec-first increments. The [Bynk Book](https://bynk-lang.org/book/) documents *what compiles
> today*; planned features are marked as planned.

## The idea in one example

```bynk
context greet

service api from http {
  on GET("/ping") () -> Effect[HttpResult[String]] by v: Visitor {
    Ok("pong")
  }
}
```

Compiling this with `bynk` produces TypeScript you can read, run, and deploy —
the router, boundary validation, and the Worker entry point are generated for
you.

## What makes Bynk distinct

- **Make illegal states unrepresentable.** *Refined types* (types carrying a
  predicate), *opaque types*, and errors-as-values (`Result`, `Ok`/`Some`/
  `None`) let whole classes of bug go unexpressed.
- **Architecture in the language.** Contexts, services, and stateful *agents*
  are first-class, and a `context` is the unit of deployment — it becomes one
  Cloudflare Worker.
- **Honest effects and capabilities.** Dependencies are declared in signatures
  (`given Logger`), supplied by the platform, and mockable in tests.
- **Compiles to TypeScript.** You get JavaScript-ecosystem interop and a natural
  fit for Cloudflare Workers, with a static type system in front of it.
- **Testing is built in.** `suite`/`case` blocks, `expect`, and `Val[T]` value
  fabrication ship with the language.

## Install

Prebuilt binaries (`bynk` and the `bynk-lsp` language server) are
published with every [release](https://github.com/bynk-lang/bynk/releases) for
Linux (x86_64, aarch64), macOS (Intel, Apple silicon) and Windows (x86_64). No
Rust toolchain is needed.

macOS and Linux:

```sh
curl -fsSL https://github.com/bynk-lang/bynk/releases/latest/download/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://github.com/bynk-lang/bynk/releases/latest/download/install.ps1 | iex
```

The installer verifies the download against the release's `SHA256SUMS`, puts the
binaries in `~/.local/bin` (Windows: `%LOCALAPPDATA%\Programs\bynk\bin`) and tells
you if that directory is not on your `PATH`. The installer attached to a release
installs that release, so a release's own URL pins it, for releases published with
this behaviour (`curl -fsSL https://github.com/bynk-lang/bynk/releases/download/vX.Y.Z/install.sh | sh`,
Windows `…/releases/download/vX.Y.Z/install.ps1`, with `vX.Y.Z` a release tag); the `latest`
URLs above install the latest release. An earlier release's attached installer is
older and installs the latest whatever its URL, so to pin one of those, or to override
any installer, set `BYNK_VERSION`
(`curl -fsSL …/install.sh | BYNK_VERSION=v0.434.0 sh`: the variable goes on `sh`, not
`curl`). Choose the directory with `BYNK_INSTALL_DIR`. The Linux binaries
need a recent glibc; on musl (Alpine) use cargo. Then run `bynk doctor`.

If you already have Rust (stable, 2024 edition — see [rustup](https://rustup.rs/)):

```sh
cargo binstall bynk bynk-lsp         # prebuilt, via cargo-binstall
cargo install bynk bynk-lsp          # or compile from crates.io
```

To build from source (`main` moves on with every merged increment; check out a
`vX.Y.Z` tag for a release):

```sh
git clone https://github.com/bynk-lang/bynk.git
cd bynk
cargo install --path bynk
cargo install --path bynk-lsp   # optional: the language server
```

A release is cut from `main` when it holds something worth shipping, and at
least every two weeks.

`bynk --help` lists the commands (`doctor`, `dev`, `deploy`, `new`, `check`,
`compile`, `fmt`, `test`, `explain`, `mcp`, and more).

To let an AI agent ask the toolchain about Bynk (diagnostics, symbols,
documentation, architecture, wire contracts), point its MCP client at
`bynk mcp`, for example `claude mcp add bynk -- bynk mcp`. Set-up for other
clients is in the [`bynk mcp` page](https://bynk-lang.org/reference/tooling/bynk-mcp/).

## Quick start

Scaffold a complete, runnable project and serve it — three commands from nothing
to a running service on `http://localhost:8787`:

```sh
bynk new hello       # scaffold bynk.toml + src/hello.bynk
cd hello
bynk dev             # compile and serve it locally
```

`bynk new` only writes files (no toolchain needed), and `bynk dev` serves what it
wrote unmodified. Prefer a worked example? The bundled
[`examples/hello-world`](examples/hello-world/) is a complete project you can also
`bynk check`, `bynk test .`, and deploy.

See [Start a new project](https://bynk-lang.org/book/guides/projects-build-and-deployment/start-a-project/)
or [Compile your first program](https://bynk-lang.org/book/tutorials/first-program/).

## Repository layout

This is a Cargo workspace. The two user-facing tools — `bynk` and
`bynk-lsp` — are front-ends over a layered set of library crates; every crate
except `bynk-wasm`, `bynk-testkit`, `bynk-tests`, `tree-sitter-bynk`'s Rust binding, `xtask`,
and `fuzz` is published to crates.io at each release. Each crate's README
says where it sits in the layering.

| Path | What it is | Published as |
| ---- | ---------- | ------------ |
| [`bynk/`](bynk/) | The `bynk` CLI — links the compiler in-process (`compile` / `check` / `fmt` / `test`) and orchestrates the Node toolchain (`doctor` / `new` / `dev` / `deploy`, plus `explain`). | [crates.io](https://crates.io/crates/bynk) |
| [`bynk-lsp/`](bynk-lsp/) | The `bynk-lsp` Language Server (diagnostics, hover, go-to-definition, …). | [crates.io](https://crates.io/crates/bynk-lsp) |
| [`bynk-syntax/`](bynk-syntax/), [`bynk-std/`](bynk-std/), [`bynk-project/`](bynk-project/), [`bynk-check/`](bynk-check/), [`bynk-model/`](bynk-model/), [`bynk-ts/`](bynk-ts/), [`bynk-emit/`](bynk-emit/), [`bynk-strip/`](bynk-strip/), [`bynk-fmt/`](bynk-fmt/), [`bynk-ide/`](bynk-ide/), [`bynk-driver/`](bynk-driver/) | The compiler's library crates: syntax, the standard library's first-party sources (as data), the project model, checking, the declaration IR, TypeScript emission and stripping, diagnostic rendering, formatting, editor analysis, and the command bodies the CLIs share. | crates.io |
| [`bynk-tests/`](bynk-tests/) | The integration-test corpus (`tests/`, one `it` binary) and the grammar-reference renderer. | — (unpublished) |
| [`bynk-wasm/`](bynk-wasm/) | The compiler as a wasm module, backing the [playground](https://github.com/bynk-lang/playground) and the VS Code web extension. | — |
| [`tree-sitter-bynk/`](tree-sitter-bynk/) | The tree-sitter grammar — the source of truth for syntax highlighting. | npm |
| [`site/`](site/) | The Bynk Book (Astro + Starlight): tutorials, how-to guides, reference, and the normative spec. Published at [bynk-lang.org](https://bynk-lang.org/book/). | — |
| [`design/`](design/) | Internal design notes and decision records (ADRs). | — |
| [`examples/`](examples/) | Example projects. | — |
| [`bynk-testkit/`](bynk-testkit/), [`xtask/`](xtask/), [`fuzz/`](fuzz/) | Internal: cross-crate test fixtures, repo automation (`cargo xtask`), and fuzz targets. | — |

The VS Code extension lives in its own repository, [bynk-lang/vscode-bynk](https://github.com/bynk-lang/vscode-bynk); the [playground](https://github.com/bynk-lang/playground) does too.

## Developing

Run the CI gates locally before you push — CI's critical path is the Windows
test leg at roughly seven minutes, so a formatting slip caught here saves a full
round trip:

```sh
cargo xtask ci          # formatting, clippy, strict rustdoc, and the test suite
cargo xtask ci --fast   # everything except the test suite
```

`--fast` is what the opt-in `pre-push` hook runs. Enable it once per clone:

```sh
git config core.hooksPath .githooks
```

Note that `--fast` is not compile-free: clippy skips codegen and linking, not
compilation. It is about three seconds on a warm cache, roughly a minute once
every crate's fingerprint has changed, and several minutes on a fresh clone —
so expect a wait the first time, and after a lockfile, toolchain or `[profile]`
change. `git push --no-verify` skips the hook when that is not a good moment.

The gates lint your working tree, not the commits being pushed, so a push of an
older branch or one made with dirty local edits checks something other than
what lands. CI remains the authority — `cargo xtask ci` front-runs it, it does
not replace it.

## Documentation

The **[Bynk Book](https://bynk-lang.org/book/)** is the canonical guide and
reference. It follows [Diátaxis](https://diataxis.fr/), grouped concern-first so
each topic keeps its explanation, recipes, and reference together:

- **[Tutorials](https://bynk-lang.org/book/tutorials/first-program/)** — learn Bynk by building.
- **[Guides](https://bynk-lang.org/book/guides/)** — task-focused recipes, each section
  opening with the *why* before the *how*.
- **[Reference](https://bynk-lang.org/reference/)** — exact behaviour, including the
  [normative spec](https://bynk-lang.org/reference/spec/) and [CLI reference](https://bynk-lang.org/reference/tooling/bynk-cli/).

The online Book's source lives in [`site/`](site/). Build it locally with
[Astro](https://astro.build/): `cd site && npm install && npm run dev`.

A separate, print-first narrative manuscript, *Architecture that compiles*, is
being developed in
[accuser/architecture-that-compiles](https://github.com/accuser/architecture-that-compiles).
It draws on the documentation as research but does not share its prose or replace
the online guide and reference. Its example programs are compile-tested against a
published Bynk release, so a diagnostic rename here can invalidate a listing
there — that repository's nightly gate is what reports it.

## Status

Bynk is at 1.x. [Stability and compatibility](https://bynk-lang.org/reference/stability/)
says what a 1.x release promises not to break. Two designed features, sagas and event replay, are **deferred, not
missing**: they are planned as additions. See
[Versioning & roadmap](https://bynk-lang.org/project/versioning-and-roadmap/).

## Licence

Bynk is licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT licence ([LICENSE-MIT](LICENSE-MIT))

at your option, so it can be used wherever one of the two would be
incompatible. That covers everything in this repository except the
documentation's own words and snippets:

- **The documentation's prose** (the pages in `site/src/content/`) is licensed
  under [CC BY 4.0](LICENSE-CC-BY-4.0.md): reuse it with attribution.
- **Code snippets in the documentation** (the code blocks in those pages, and
  `site/src/snippets/`) are licensed under the [MIT licence](LICENSE-MIT), so
  you can copy one into your own work.

These match the [blog](https://github.com/bynk-lang/blog)'s: its posts are
CC BY 4.0 and its snippets MIT.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
licence, shall be licensed as above, without any additional terms or
conditions: documentation prose under CC BY 4.0, documentation snippets under
MIT, and everything else under MIT or Apache-2.0, at your option.
