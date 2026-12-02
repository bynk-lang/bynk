---
level: patch
changelog: Build tooling only: `cargo xtask sync` copies the Wrangler version in `bynk-tests/tests/wrangler/package.json` to `pins.rs`, the doctor goldens, the editor contract, the docs pages and the Dev Container feature (bumping the feature's version with its script), `--check` fails on a copy that differs, and the workflows' pre-warm steps read the version from the manifest instead of repeating it, so a Dependabot bump needs one `sync` and no other hand step (#4890); the Dev Container feature publishes as 1.1.3 with the next release
---
