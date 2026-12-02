---
level: patch
changelog: The CI tool pins live in `tools.toml` (nextest, binaryen and its digest, the docs deploy's Wrangler), read by the installers and the docs deploy, so bumping one is one edit; `wasm-bindgen-cli` follows `Cargo.lock`; `cargo xtask sync --check` catches a copy that has drifted (#4910)
---

## ADR: tool-pins-one-file
title: CI tool versions live in tools.toml, and wasm-bindgen-cli follows the lockfile
summary: One file for the pins no manifest holds; the one pin that already has a source keeps it

**Context.** The versions of the tools CI installs were repeated: `nextest@0.9` in four workflows, `wasm-bindgen-cli@0.2.127` in two (a copy of the lockfile's crate version, guarded by a test), binaryen's release and digest inside `install-binaryen.sh`, and the docs deploy's Wrangler in `deploy-site.yml`. A bump was a search across files, and a miss was found by a failing job or not at all. D4 of the CI/CD redesign asks for each shared fact to have one source, with the copies generated or read.

**Decision.** `tools.toml` at the repository root holds `nextest`, `binaryen` with the digest of its Linux asset, and `wrangler-deploy`, as flat `key = "value"` lines that a shell script can read with `sed`. `scripts/ci/read-pin.sh` reads it. `install-tool.sh` reads the nextest pin when a workflow names `nextest` with no version, `install-binaryen.sh` reads its release and digest, and the docs deploy reads its Wrangler in a step of its own, before the step that holds the Cloudflare credentials. `wasm-bindgen-cli` is not in the file: its version must equal the `wasm-bindgen` crate's in `Cargo.lock`, which Dependabot moves, so `read-pin.sh wasm-bindgen-cli` reads the lockfile and no second source can disagree with it. The Node floor stays where the product reads it (`bynk-emit`). `cargo xtask sync --check` fails a workflow or action that names a version for a tool the file owns, a missing, unknown or misshapen key, and a script that holds a copy again. No pinned value changes.

**Consequences.** Bumping nextest, binaryen or the deploy's Wrangler is one edit to `tools.toml`, and a lockfile bump moves the wasm-bindgen CLI with no workflow edit; a test shows each leaves nothing else to change. Adding a tool to the file is a change to `xtask/src/tools.rs` as well, so an unknown key cannot appear unnoticed. The `wasm_bindgen_pin` guard now requires that no workflow writes a version at all. The registry canary's floating `wrangler@4` stays, on purpose.
