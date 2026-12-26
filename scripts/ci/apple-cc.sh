#!/usr/bin/env bash
# `zig cc` for the target apple-env.sh chose: the C compiler and the linker of apple-test-archive.sh.
# (`cargo zigbuild` makes a wrapper like this for itself; `cargo nextest archive` has none.)
exec cargo-zigbuild zig cc -- -fno-sanitize=all -target "${ZIG_TARGET:?set by apple-env.sh}" "$@"
