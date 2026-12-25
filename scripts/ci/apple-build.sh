#!/usr/bin/env bash
# Build bynk and bynk-lsp for an Apple target on Linux, and check what came out.
#
#   apple-build.sh <aarch64-apple-darwin|x86_64-apple-darwin>
#
# GitHub's macOS runners are scarce (#4263, #5555), so the release compiles nothing on one: zig is
# the C compiler and the linker (install-zigbuild.sh), and apple-link-stubs/ stands in for the two
# frameworks bynk links. Apple's SDK is not used. The Mac only runs the result (apple-check.sh).
set -euo pipefail

target="${1:?usage: apple-build.sh <target>}"
here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=scripts/ci/apple-env.sh
. "$here/apple-env.sh"
apple_env "$target"

cargo zigbuild --release --locked --target "$target" -p bynk -p bynk-lsp
for b in bynk bynk-lsp; do
  python3 "$here/apple-macho.py" "$target" "$MACOSX_DEPLOYMENT_TARGET" "target/$target/release/$b"
done
