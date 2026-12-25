#!/usr/bin/env bash
# `zig cc` as the C compiler and linker for an Apple target, on Linux.
# ZIGCC_TARGET names the oldest macOS too: `aarch64-macos.11.0-none` or `x86_64-macos.10.12-none`
# (Rust's own minimums). Without it zig builds for macOS 15 and later.
exec cargo-zigbuild zig cc -- -fno-sanitize=all -target "$ZIGCC_TARGET" "$@"
