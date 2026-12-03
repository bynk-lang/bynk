---
level: patch
changelog: Build tooling only: the Dev Container feature's version now moves with what ships, not only with a pin: `cargo xtask sync` records the feature's `version` and the sha256 of its install script and manifest in `features/bynk.lock` (not published), raises the patch when either changes, and follows TypeScript from `bynk-emit/runtime/package.json` within the major `bynk-emit` has tested; `sync --check` fails on an edit without a bump, a bump without an edit, a stale or missing lock, and a TypeScript major that was not raised deliberately (#4945); the Dev Container feature publishes as 1.1.4 with the next release
---
