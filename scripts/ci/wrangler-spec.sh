#!/usr/bin/env bash
# Prints the pinned Wrangler as an npx spec, `wrangler@<version>`, read from the one manifest
# Dependabot bumps. The workflows' pre-warm steps run `npx -y "$(scripts/ci/wrangler-spec.sh)"
# --version`, so they hold no copy of the version (CI/CD redesign S4.1, D4). Run from the
# repository root, as every workflow step is.
set -euo pipefail
node -p "'wrangler@' + require('./bynk-tests/tests/wrangler/package.json').devDependencies.wrangler"
