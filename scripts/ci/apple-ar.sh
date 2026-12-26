#!/usr/bin/env bash
# `zig ar`, for the C dependencies apple-test-archive.sh compiles.
exec cargo-zigbuild zig ar -- "$@"
