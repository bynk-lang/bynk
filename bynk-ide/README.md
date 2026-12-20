# bynk-ide

[![crates.io](https://img.shields.io/crates/v/bynk-ide.svg)](https://crates.io/crates/bynk-ide)
[![docs.rs](https://img.shields.io/docsrs/bynk-ide)](https://docs.rs/bynk-ide)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

The **IDE/LSP analysis surface for the [Bynk](https://github.com/bynk-lang/bynk)
compiler** — the non-bailing diagnostics a language server consumes.

Where the CLI compile path *bails* on the first failure and emits, this layer
analyses a whole project (or a single file) **without bailing**, returning every
diagnostic plus the captured analysis tables for the editor to query:

- `diagnose` — best-effort single-file diagnostics (lex → parse-with-recovery →
  resolve → check), always returning a diagnostic list.
- `diagnose_project` — overlay-aware, file-attributed whole-project analysis: the
  per-file diagnostics, the binding index, inlay hints, expression types, scoped
  locals, and the unit→source map.
- `discover_files` / `AnalysisRoots` — the project's file set, resolved exactly
  as the compiler resolves it (overlay-aware).

Over those results sit the editor queries: `completion`, `signature_help`,
`symbols` (hover and go-to-definition lookups), `locals_nav`, and the
whole-project models behind the editor's views — `architecture`, `sequence`,
`agent_effects`, `documentation`, and `wire_contract`. The agent state model
lives in `bynk-check`, shared with the checker, and is re-exported here as
`agent_state`.

## Where it sits

`bynk-ide` sits *beside* the emitter, not above it: it depends on
[`bynk-syntax`](https://crates.io/crates/bynk-syntax),
[`bynk-check`](https://crates.io/crates/bynk-check),
[`bynk-project`](https://crates.io/crates/bynk-project),
[`bynk-fmt`](https://crates.io/crates/bynk-fmt), and the system model
([`bynk-model`](https://crates.io/crates/bynk-model), for handler kinds), and
never links `bynk-emit`:

```text
bynk-syntax                lexer, parser, AST, CompileError, diagnostic codes
├── bynk-project           project model: discovery, unit graph, paths
├── bynk-ts                the TypeScript tree and its printer
├── bynk-fmt               the formatter
└── bynk-check             name resolution and type checking   + project, std
    ├── bynk-model         the system model and its builder
    ├── bynk-emit          TS emission from a checked program + ts, model, project
    │   └── bynk-driver    shared CLI command bodies, build sequencing + fmt, project, ts, model, strip
    └── bynk-ide           non-bailing editor analysis         + project, fmt, model
bynk-std                   first-party sources and bindings, as data
bynk-strip                 TS → JS type-stripping (text level), on oxc alone
```

Each crate depends on its parent in the tree, plus any crates listed after
its `+`. The front-ends sit on top: the `bynk` CLI over
`bynk-driver`, the `bynk-lsp` language server (`bynk-lsp`) over `bynk-ide`, and
the unpublished `bynk-wasm` playground module over `bynk-driver`
and `bynk-ide`.

The [`bynk-lsp`](https://crates.io/crates/bynk-lsp) language server is built on
it, so the editor links the analysis libraries — not the emitter or a CLI. The
playground's `bynk-wasm` module uses it too, for completion.

## Use

```toml
[dependencies]
bynk-ide = "1.0.0-rc.22"
```

```rust,no_run
use std::collections::HashMap;
use std::path::Path;

// `no_run`: `diagnose_project` walks `root` on disk.
fn report(source: &str, root: &Path) {
    let single = bynk_ide::diagnose(source); // Vec<Diagnostic>
    println!("{} diagnostics in the buffer", single.len());
    let project = bynk_ide::diagnose_project(root, &HashMap::new());
    for file in &project.files {
        println!("{}: {} diagnostics", file.source_path.display(), file.diagnostics.len());
    }
}

report("commons demo { type Id = Int }", Path::new("src"));
```

Most users get these diagnostics through an editor (via
[`bynk-lsp`](https://crates.io/crates/bynk-lsp)) rather than depending on this
crate directly. See the [API docs](https://docs.rs/bynk-ide).

## License

Licensed under either of [Apache-2.0](https://github.com/bynk-lang/bynk/blob/main/LICENSE-APACHE) or
[MIT](https://github.com/bynk-lang/bynk/blob/main/LICENSE-MIT) at your option.
