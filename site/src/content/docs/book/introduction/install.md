---
title: Install
---
On macOS and Linux:

```sh
curl -fsSL https://bynk-lang.org/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://bynk-lang.org/install.ps1 | iex
```

This installs the latest release of `bynk` and its language server, `bynk-lsp`, without needing
Rust. It checks the download against the release's `SHA256SUMS` and puts both in
`~/.local/bin`, telling you if that directory isn't on your `PATH`. On Windows it puts them in
`%LOCALAPPDATA%\Programs\bynk\bin` and adds that to your user `PATH`; set
`BYNK_NO_MODIFY_PATH=1` first to leave your `PATH` alone.

Both addresses redirect to the latest release on GitHub. To go there directly, use
`https://github.com/bynk-lang/bynk/releases/latest/download/install.sh`, or `install.ps1` on
Windows, in the same command.

Then make a project and run it:

```sh
bynk new hello
cd hello
bynk dev          # serving on http://localhost:8787
```

[Get started](/book/introduction/get-started/) goes on from there, and builds a small service step by
step.

`bynk dev` needs Node **22 or newer**. If anything is missing,
[`bynk doctor`](#check-your-environment-with-bynk-doctor) says what, and how to fix it.

The rest of this page covers the other ways to install: [by hand](#download-a-release-binary),
[from source](#build-from-source), or in a container with the
[Dev Container feature](#dev-containers--codespaces).

## Download a release binary

Every [GitHub Release](https://github.com/bynk-lang/bynk/releases) has one archive per platform, holding the compiler and driver `bynk` and the language server `bynk-lsp`, from
the same build:

| Platform              | Archive                                         |
|-----------------------|-------------------------------------------------|
| Linux x86_64          | `bynk-<tag>-x86_64-unknown-linux-gnu.tar.gz`    |
| Linux arm64           | `bynk-<tag>-aarch64-unknown-linux-gnu.tar.gz`   |
| macOS Intel           | `bynk-<tag>-x86_64-apple-darwin.tar.gz`         |
| macOS Apple silicon   | `bynk-<tag>-aarch64-apple-darwin.tar.gz`        |
| Windows x86_64        | `bynk-<tag>-x86_64-pc-windows-msvc.zip`         |

`<tag>` is the release tag: `vX.Y.Z`, or `vX.Y.Z-rc.N` for a release
candidate. A candidate has the same archives at the same kind of URL. GitHub's "latest"
release is always the last full release, so to install a candidate, name its tag. The Linux binaries are built on
Ubuntu 24.04 and need a glibc at least that new. Each release also has a
`SHA256SUMS` file covering every archive. Check the archive against it before
you unpack it. On Linux, for example:

```sh
tag=vX.Y.Z
target=x86_64-unknown-linux-gnu
base=https://github.com/bynk-lang/bynk/releases/download/$tag
curl -fLO "$base/bynk-$tag-$target.tar.gz"
curl -fLO "$base/SHA256SUMS"
sha256sum --check --ignore-missing SHA256SUMS   # must print "OK"
tar -xzf "bynk-$tag-$target.tar.gz"
```

On macOS use `shasum -a 256 --check --ignore-missing SHA256SUMS`. On Windows,
compare `(Get-FileHash bynk-<tag>-x86_64-pc-windows-msvc.zip).Hash` with the
archive's line in `SHA256SUMS`, then extract the `.zip`. Releases also carry
signed build provenance, which `gh attestation verify <archive> --repo
bynk-lang/bynk` checks.

Put the two binaries on your `PATH`. On Linux and macOS, for example:

```sh
install -m 0755 "bynk-$tag-$target"/bynk "bynk-$tag-$target"/bynk-lsp \
  ~/.local/bin/
bynk --version
```

Any directory on your `PATH` works; the example assumes `~/.local/bin` is on
it. On Windows, move `bynk.exe` and `bynk-lsp.exe` into a folder
and add that folder to `Path`.

## Pin a version

To have everyone on a project, and its CI, use the same Bynk, commit the release tag in a file
named `BYNK_VERSION`:

```text
v1.0.0
```

Then have the install step read it. In a GitHub Actions workflow on Linux, for example:

```yaml
- name: Install Bynk
  run: |
    tag=$(cat BYNK_VERSION)
    curl -fsSL "https://github.com/bynk-lang/bynk/releases/download/$tag/install.sh" \
      | BYNK_VERSION="$tag" sh
    echo "$HOME/.local/bin" >> "$GITHUB_PATH"
```

The installer checks the archive against the release's `SHA256SUMS` before it installs
anything. To deploy from CI with the same file, see
[Deploy from CI](/book/guides/projects-build-and-deployment/deploy-from-ci/).

To move to another version, read [Upgrading](/reference/upgrading/) for what changed between
the two, then change the tag in the file.

## Prerequisites for testing and deploying

`bynk` compiles on its own. To type-check or run the emitted TypeScript you
also need Node **22 or newer** and TypeScript (`tsc`), plus `wrangler` to
deploy to Cloudflare Workers. You don't have to work out which you're missing:
`bynk doctor`, below, checks them and prints the command that fixes each gap.

## Check your environment with `bynk doctor`

Rather than hunting down `node`, `tsc`, and `wrangler` one broken command at a
time, let the **`bynk` driver** tell you exactly what your machine is ready
for:

```sh
bynk doctor
```

`bynk doctor` groups its checks by capability — compile/check/fmt, `bynk test`,
`dev`/deploy, editor support — and prints the exact remedy for anything missing.
It is the recommended first step: the prerequisites above are *checked*, not just
listed. See [Check your environment with `bynk
doctor`](/reference/tooling/editor-and-tooling/doctor/) for the capability groups, exit
codes, and `--format` outputs.

`bynk` compiles, checks, formats and tests with these commands:

| Command          | Purpose                                            |
|------------------|----------------------------------------------------|
| `bynk compile`  | Compile Bynk source to TypeScript.                 |
| `bynk build`    | Build a project with the settings in `bynk.toml`.  |
| `bynk check`    | Type-check without emitting.                        |
| `bynk fmt`      | Format Bynk source.                                |
| `bynk test`     | Compile and run `suite` blocks.                     |

See the [CLI reference](/reference/tooling/bynk-cli/) for every flag and exit code.

## Editor support

> The language server's command is `bynk-lsp`. There is no `bynkc-lsp` binary:
> if your editor config names `bynkc-lsp`, change the command to `bynk-lsp`.


`bynk-lsp`, the language server, is in the release archive. Most users run it
through the VS Code extension rather than directly. Install it from the
[Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=bynk-lang.bynk-vscode) (`bynk-lang.bynk-vscode`). It uses the
`bynk-lsp` on your `PATH`, or downloads the matching release if there isn't
one. It does the same for `bynk`, so with the extension you need no
separate install or `cargo`: the downloaded tools go on the `PATH` of its
integrated terminals. See [Set up editor support](/reference/tooling/editor-and-tooling/editor-support/).

## Build from source

To build instead, you need **Rust** (stable, 2024 edition, via
[rustup](https://rustup.rs/)) and **Git**. Clone the repository and install the
compiler and driver, and the language server with `cargo`:

```sh
git clone https://github.com/bynk-lang/bynk.git
cd bynk
cargo install --path bynk
cargo install --path bynk-lsp
```

This puts the binaries on your `PATH` (under `~/.cargo/bin` by default). Then
run `bynk doctor` as above. A build from `main` includes unreleased changes;
[Unreleased](/reference/releases/unreleased/) lists what has changed since
the latest release.

## Dev Containers / Codespaces

In a [Dev Container](https://containers.dev/) or GitHub Codespace, a feature
installs the toolchain for you. Add it, with the official Node feature, to your
`devcontainer.json`:

```jsonc
{
  "image": "mcr.microsoft.com/devcontainers/base:ubuntu-24.04",
  "features": {
    "ghcr.io/devcontainers/features/node:1": { "version": "22" },
    "ghcr.io/bynk-lang/features/bynk:1": {}
  }
}
```

The feature installs `bynk` and `bynk-lsp` from one GitHub Release
(checked against that release's `SHA256SUMS`), then `wrangler@4.177.0` and
TypeScript 7 with npm. In the finished container `bynk doctor --strict` is all
green. The feature also lists the VS Code extension (`bynk-lang.bynk-vscode`),
so VS Code installs it from the Marketplace into the container. It uses the
`bynk-lsp` on `PATH` instead of downloading one.

The feature's options:

| Option       | Default  | Meaning                                                                         |
|--------------|----------|---------------------------------------------------------------------------------|
| `version`    | `latest` | The release to install, such as `vX.Y.Z`. Pin it for a reproducible image.      |
| `wrangler`   | `true`   | Install `wrangler@4.177.0` globally, for `bynk dev` and deploys. Needs Node.          |
| `typescript` | `true`   | Install TypeScript globally, the `tsc` that `bynk test` type-checks with. Needs Node. |

The feature does not install Node itself. It installs after the Node feature,
and fails with a pointer to it if `npm` is missing while `wrangler` or
`typescript` is on. Releases cover Linux on x86_64 and arm64, built on Ubuntu
24.04, so use a base image at least that new.

This repository's own `.devcontainer/` uses the same install script, plus Rust,
for working on Bynk itself.

## Next steps

- [Get started](/book/introduction/get-started/): build a small service, one idea at a time.
- [Start a new project](/book/guides/projects-build-and-deployment/start-a-project/)
  with `bynk new`.
- [Compile your first program](/book/tutorials/first-program/) — what a single
  Bynk file compiles to, by hand.
