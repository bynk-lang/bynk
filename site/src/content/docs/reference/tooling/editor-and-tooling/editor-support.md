---
title: Set up editor support
---
**Goal:** get syntax highlighting, diagnostics, hover, and go-to-definition in
your editor.

## VS Code

The `vscode-bynk` extension provides syntax highlighting plus live language
features backed by the `bynk-lsp` language server.

Install it from the [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=bynk-lang.bynk-vscode), or from a terminal:

```sh
code --install-extension bynk-lang.bynk-vscode
```

It uses the `bynk-lsp` on your `PATH`, or downloads the matching release if
there isn't one.

To build both from source instead, for example to try unreleased changes:

**1. Build the language server** from the workspace root:

```sh
cargo build --release -p bynk-lsp
```

This produces `target/release/bynk-lsp`. Put it on your `PATH`, or point the
extension at it with the `bynk.executablePath` setting.

**2. Install the extension** from the
[Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=bynk-lang.bynk-vscode),
or build it from its [repository](https://github.com/bynk-lang/vscode-bynk):

```sh
git clone https://github.com/bynk-lang/vscode-bynk
cd vscode-bynk
npm install
npm run package
code --install-extension bynk-vscode-*.vsix
```

The extension activates on `.bynk` files and on any workspace containing a
`bynk.toml`. You then get syntax highlighting, live diagnostics, hover with type
signatures, go-to-definition, and format-on-save (honouring
`editor.formatOnSave`).

Go-to-definition also reaches the standard library: on `parse` after
`uses bynk.url`, or on `Ordering.then`, it opens that unit's Bynk source, a
read-only copy under the toolchain's cache directory (`$BYNK_HOME`, else
`~/.cache/bynk`). A `uses bynk.url` line links to it too, and a hover on a
standard-library function ends with a **View source** link. Any editor that
opens a `file://` location gets this; the
[language server reference](/reference/tooling/bynk-lsp/#first-party-sources)
says exactly where the files live and what the server does inside them.

Every diagnostic's code is a link to that code's page on this site, which says
what the code means and links the Book pages that explain it. When the code
has a curated explanation, the lightbulb also offers
**Explain `<code>`**. It opens the explanation in a panel beside the editor,
from the installed toolchain and without a network: the same text
`bynk explain <code>` prints. **Bynk: Explain Diagnostic Code…** looks up any
code, for example one from CI output.

Hovering a refined type shows its base type and predicates in words, with a
**Try values…** link. It opens a panel of example values and a box that checks
a value you type against the predicate, naming each clause that fails.

If you use an AI assistant in VS Code, its agent can ask the toolchain the same
questions: the extension registers tools for diagnostics, explanations,
symbols, documentation, architecture, wire contracts and `bynk check`. Bynk is
young, so these let an assistant work from your toolchain's answers rather than
from what it remembers of the language. The
[extension reference](/reference/tooling/vscode-bynk/) lists them.

Renaming or moving a `.bynk` file, or a folder of them, in the Explorer updates
the unit names it declares and every `uses`/`consumes` that refers to them. VS
Code shows the edit for review first. Moving units into a different project is
left for you to fix by hand.

The other direction works too: renaming a context or commons name in the source
(**Rename Symbol** on `shop.pay`) rewrites the name wherever it is written, in
every file. It does not move the files, so the editor warns where each one
should now live; move them, and the project checks clean again.

The editor's **fix all** applies a file's auto-fixable problems as one edit. The
same fixes are available without an editor as
[`bynk check --fix`](/reference/tooling/bynk-cli/#applying-fixes), which repeats them until
none remain across a project.

To serve the project while you edit, run **Bynk: Start Dev Server** from the
Command Palette. It runs `bynk dev` in a terminal, and a status-bar item shows
each context's URL. The [extension reference](/reference/tooling/vscode-bynk/) lists
every command. If something is missing from your toolchain, **Bynk: Doctor**
lists what and how to fix it.

For `bynk.toml`, install a TOML extension that reads JSON Schemas, such as
[Even Better TOML](https://marketplace.visualstudio.com/items?itemName=tamasfe.even-better-toml).
The Bynk extension associates the manifest's schema with every `bynk.toml`, so
you get completion, hover and validation for its tables and keys (see
[Editor support](/reference/tooling/manifest/#editor-support) in the manifest reference).

**3. Find your way around the project.** Open the **Bynk** view in the activity
bar for a tree of the project's contexts, commons, adapters, and tests. Expand a
unit to see what it consumes, what consumes it, and its declarations, and click
any node to jump to its source. A service handler's inline buttons open its
sequence diagram and wire contract, and an agent's `Show State` lens opens its
state machines — a diagram and a handler × state table generated from its
handlers. These views, the documentation page, and the architecture map stay
current as you save (see `bynk.views.refresh`).

### In the browser

The same extension runs in [vscode.dev](https://vscode.dev) and
[github.dev](https://github.dev) with nothing to install: press <kbd>.</kbd> on a
Bynk repository on GitHub. In the browser the language features come from the
Bynk compiler built to WebAssembly rather than from `bynk-lsp`: syntax
highlighting, diagnostics, hover and completion. A folder with a `bynk.toml` is
analysed as a whole project, and the status bar reads **Bynk (web)**. A file
outside any project is analysed on its own (**Bynk (web, single-file)**), and
errors about names from other units are hidden there. Tests, debugging, the dev
server, deploy, Doctor, tasks, scaffolding, the **Bynk** sidebar and the project views
are desktop-only.

## Settings

| Setting | Default | Purpose |
|---|---|---|
| `bynk.executablePath` | `bynk-lsp` | Path to the language-server binary. |
| `bynk.trace.server` | `off` | Trace LSP traffic (`off` / `messages` / `verbose`) in the "Bynk LSP" output channel. |
| `bynk.views.refresh` | `onSave` | When the project sidebar and open model views refresh: `onSave`, `onType`, or `manual`. |

## Other editors

> **Renamed from `bynkc-lsp`** — The server was called `bynkc-lsp` in earlier
> releases, which also shipped a `bynkc-lsp` copy next to `bynk-lsp` so old
> editor configs kept working. That copy is gone. If your editor config still
> names `bynkc-lsp`, change the command to `bynk-lsp` (for example
> `cmd = { "bynk-lsp" }` in Neovim).

Any editor with a generic LSP client can use `bynk-lsp`: run the `bynk-lsp`
command (it speaks stdio and takes no arguments) for `*.bynk` files, with
`bynk.toml` as the project root marker. [Set up Neovim, Helix or
Zed](/reference/tooling/editor-and-tooling/other-editors/) has a config for each of those
editors. Syntax highlighting is
also available through the [`tree-sitter-bynk`](/reference/tooling/tree-sitter-bynk/)
grammar. A TOML language server that reads JSON Schemas (taplo, in Zed, Helix
and others) checks `bynk.toml` once the file names the schema; see
[Editor support](/reference/tooling/manifest/#editor-support).

## Related

- [Format your code with `bynk-fmt`](/reference/tooling/editor-and-tooling/format/).
- Reference: [`bynk-lsp`](/reference/tooling/bynk-lsp/).
