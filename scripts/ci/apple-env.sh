# Sourced by the scripts that compile for macOS on Linux: sets the environment for one target.
#
#   . scripts/ci/apple-env.sh; apple_env <aarch64-apple-darwin|x86_64-apple-darwin>
#
# The oldest macOS each binary runs on is Rust's own minimum for the target, and is the same as when
# the release was built on a Mac. It must be set: without it zig builds for the macOS its symbol
# list comes from, and the binary refuses to start on anything older. apple-macho.py checks it.
# shellcheck shell=bash

apple_env() {
  local here var
  here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  case "$1" in
    aarch64-apple-darwin) export MACOSX_DEPLOYMENT_TARGET=11.0 ZIG_TARGET=aarch64-macos.11.0-none ;;
    x86_64-apple-darwin) export MACOSX_DEPLOYMENT_TARGET=10.12 ZIG_TARGET=x86_64-macos.10.12-none ;;
    *) echo "::error::apple-env: '$1' is not an Apple target" >&2; return 1 ;;
  esac
  var="$(printf '%s' "$1" | tr 'a-z-' 'A-Z_')"
  export "CARGO_TARGET_${var}_RUSTFLAGS=-Clink-arg=-F$here/apple-link-stubs"
}
