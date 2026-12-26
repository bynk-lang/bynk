#!/usr/bin/env bash
# Compile the workspace's tests for macOS on Linux, as one archive that nextest runs on a Mac.
#
#   apple-test-archive.sh <target> <archive.tar.zst>
#
# The tests have absolute paths compiled into them (`env!("CARGO_MANIFEST_DIR")` and
# `env!("CARGO_BIN_EXE_…")`), so the source must be at the same path on both machines. macOS cannot
# have GitHub's Linux path, but Linux can have the Mac's: this compiles in a copy of the checkout at
# /Users/runner/work/<repo>/<repo>, where actions/checkout puts it on a macOS runner.
set -euo pipefail

target="${1:?usage: apple-test-archive.sh <target> <archive>}"
archive="${2:?usage: apple-test-archive.sh <target> <archive>}"
case "$archive" in /*) ;; *) archive="$PWD/$archive" ;; esac
repo="${GITHUB_REPOSITORY:?}"; repo="${repo#*/}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
mac="/Users/runner/work/$repo/$repo"

sudo mkdir -p "$(dirname "$mac")"
sudo chown -R "$(id -u):$(id -g)" /Users
cp -a "$root" "$mac"
cd "$mac"
# shellcheck source=scripts/ci/apple-env.sh
. scripts/ci/apple-env.sh
apple_env "$target"
var="$(printf '%s' "$target" | tr 'a-z-' 'A-Z_')"
export "CARGO_TARGET_${var}_LINKER=$mac/scripts/ci/apple-cc.sh"
export "CC_${target//-/_}=$mac/scripts/ci/apple-cc.sh"
export "AR_${target//-/_}=$mac/scripts/ci/apple-ar.sh"

cargo nextest archive --workspace --locked --profile ci --target "$target" --archive-file "$archive"
ls -l "$archive"
