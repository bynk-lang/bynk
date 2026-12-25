# The compatibility corpus

Programs, and the agent state they stored, frozen at a release. Every later 1.x build must still
compile them, pass their tests and load their state. It is what checks the 1.0 promise
([`design/bynk-1.0-definition.md`](../../design/bynk-1.0-definition.md)) against what the code does,
where a pending file's `surface:` only checks what an author declares.

| Path | What it is |
|---|---|
| `<version>/` | A snapshot. Frozen once that version is released. |
| `known-changes.toml` | The outcomes a 1.x release was allowed to change. |
| `sources.toml` | What the next snapshot takes. |
| `state/` | The suites that write and read stored state, for the next snapshot. |
| `programs/` | Programs written for the corpus. |

## When it fails

`system::compat_corpus` runs it on every pull request, and `cargo xtask compat run` runs it with
`target/debug/bynk`. A failure names the project, the release it was frozen at and the expectation:
`check`, `test …` or `state …`.

- **The snapshot's version is not released yet.** The candidates may still break programs. Fix the
  source, then take the snapshot again (below) in the same pull request.
- **It is released.** Your change breaks a program that 1.x promised to keep. Change the change. The
  only ways past are a security fix, a platform change under the carve-out, and a soundness fix. Each
  is listed in `known-changes.toml`, and the entry needs the maintainer's approval on the pull
  request.

```toml
[[change]]
release = "1.0.0"
project = "orders"
expectation = "check"            # as the failure names it
now = "bynk.types.some_code"     # text the failure contains
reason = "soundness"             # or "security", or "carve-out"
pr = 1234
adr = "1234"
note = "What the release notes tell adopters."
```

An entry covers that one failure. If the failure stops happening, the entry has to go.

`cargo xtask compat check --base REV` refuses any change to a released `<version>/`, and CI runs it.

## Taking a snapshot

```sh
cargo build -p bynk
cargo xtask compat snapshot 1.0.0 --checkout bynk-lang/shop=../shop
```

This rewrites `1.0.0/` from the sources and the build. It refuses a tagged version. Without
`--checkout`, a project from another repository keeps the copy the snapshot already has.

Take it again just before a release is cut, so that what is frozen is what ships. A later release adds a
directory of its own only for surface that became stable in it.

When a feature leaves its gate, the same pull request adds a program that uses it to `sources.toml`,
with no `[unstable]` table, and names the gate: `stabilises = ["bynk.sql.typed"]`. `cargo xtask
check-pending --base` asks for it. `compat snapshot` still takes every source, so taking only what
became stable has to be built before the first promotion ships.

A project is refused if it has an `[unstable]` table, because an experimental surface carries no
promise, or if it depends on packages, because the corpus runs without a network. `bynk-lang/github-hooks`
is left out for the first reason.

## Stored state

A project with agents has suites under `state/<project>/`, laid out like its `tests/`. Each agent
class has two cases:

```bynk
case "write Book" {
	do Book("web").addLine(Line { id: "l1", orderId: "o1", sku: "tea", qty: 3 })
}

case "read Book" {
	let units <- Book("web").unitsFor("o1")
	expect units == 3
}
```

The snapshot runs the `write` cases and saves every storage key the agents wrote, as `records.json`.
From then on only the `read` cases run, against those records, through the agent's own load path. So a
change to the encoding passes when it ships the step that re-encodes old data, and fails when it
does not. A `read` case that passes with nothing stored is refused.

Where two cases use one agent class, give them different keys.
