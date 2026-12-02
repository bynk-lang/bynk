---
level: patch
changelog: Build tooling only: a Dependabot bump of the Wrangler pin is now completed by `dependabot-sync.yml`, which runs `cargo xtask sync --root` (built from `main`, so nothing from the pull request runs) over the pull request and pushes the synced files to its branch as one commit; it needs a GitHub App token the maintainer sets up, as the pull request describes (#4890)
---
