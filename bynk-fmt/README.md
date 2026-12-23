# bynk-fmt

[![crates.io](https://img.shields.io/crates/v/bynk-fmt.svg)](https://crates.io/crates/bynk-fmt)
[![docs.rs](https://img.shields.io/docsrs/bynk-fmt)](https://docs.rs/bynk-fmt)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

The **formatter for the [Bynk](https://github.com/bynk-lang/bynk) language**.
Given Bynk source, it produces the one canonical formatting — comments and
layout-significant trivia preserved.

Formatting is fundamentally an AST walk, so this crate depends on the
[`bynk-syntax`](https://crates.io/crates/bynk-syntax) leaf **only** — not the
type checker or emitter. That keeps it small: downstream consumers (the
[`bynk-lsp`](https://crates.io/crates/bynk-lsp) language server and third-party
tools) get the formatter without pulling in the whole compiler. The
[`bynk`](https://crates.io/crates/bynk) CLI's `bynk fmt` command
reaches it via `bynk-driver`.

Most users format Bynk through the CLI (`bynk fmt`) or format-on-save in the
editor, rather than depending on this crate directly. See
[Format your code with `bynk-fmt`](https://bynk-lang.org/reference/tooling/editor-and-tooling/format/).

## Where it sits

`bynk-fmt` sits directly on the `bynk-syntax` leaf, alongside the other
first-layer libraries:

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

[`bynk-driver`](https://crates.io/crates/bynk-driver) (behind `bynk fmt` /
`bynk fmt`) and [`bynk-lsp`](https://crates.io/crates/bynk-lsp) format through
it; [`bynk-ide`](https://crates.io/crates/bynk-ide) uses its expression and
annotation printers to render types and signatures for hover.

## Use

```toml
[dependencies]
bynk-fmt = "1.0.0-rc.28"
```

```rust
use bynk_fmt::{FormatError, FormatOptions, format_source};

fn pretty(source: &str) -> Result<String, FormatError> {
    format_source(source, &FormatOptions::default())
}

assert_eq!(pretty("commons demo{type Id=Int}").unwrap(), "commons demo {\n\ttype Id = Int\n}\n");
```

The public API is small:

- `format_source(source, options) -> Result<String, FormatError>`
- `FormatOptions` / `IndentStyle` — formatting configuration.
- `FormatError` — a parse error in the input (you cannot format what does not
  parse).
- `FmtConfig` / `find_manifest` / `ConfigError` — a project's `[fmt]` section in
  `bynk.toml`, applied over a base `FormatOptions`.

`FormatOptions`'s three fields are reachable from a project's `bynk.toml` and
from the command line — `bynk fmt` take `--indent tab|spaces`,
`--indent-width N`, `--max-line-width COLUMNS`, and `--trailing-comma` /
`--no-trailing-comma`, overriding the project's `[fmt]` section for one run
(`--no-config` ignores that section entirely).

See the [API docs](https://docs.rs/bynk-fmt) for details.

## License

Licensed under either of [Apache-2.0](https://github.com/bynk-lang/bynk/blob/main/LICENSE-APACHE) or
[MIT](https://github.com/bynk-lang/bynk/blob/main/LICENSE-MIT) at your option.
