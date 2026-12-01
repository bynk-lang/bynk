---
level: patch
changelog: The Dev Container feature now installs the same exact Wrangler (4.169.1) as the CLI, so a container's `bynk dev` and the tests run one tested version (the feature publishes as 1.1.2 with the next release)
---

## ADR: the-dev-container-feature-installs-the-cli-s-wrangler
title: The Dev Container feature's Wrangler is held to the one pin
summary: `install.sh`, the feature's description and the install page are copied from `wrangler/package.json` by the pin guard and bless, like the CLI, the workflows and the goldens

**Context.** The CLI, `bynk dev`, the tests and CI run one exact Wrangler (#4798). The Dev Container feature kept its own exact pin, `wrangler@4.162.0`, edited by hand, so a container could run a different Wrangler from the one the release was tested on, and a bump had one more place to forget.

**Decision.** `features/src/bynk/install.sh`, the feature's JSON description and `install.md` are in the guard's list of files that print the pin, so the guard fails when they differ and `BYNK_BLESS=1 cargo test -p bynk-tests --test it the_wrangler_pin` copies a bump to them. The feature's version moves from 1.1.1 to 1.1.2.

**Consequences.** A Wrangler bump is still `package.json` and one command. The feature reaches users only when a release publishes version 1.1.2 (`devcontainer-feature-publish.yml` publishes the version in `devcontainer-feature.json`); nothing is published by this change. A future bump changes the feature's installed contents, so its version must move with it: bumping the feature version is a manual step the guard does not take.
