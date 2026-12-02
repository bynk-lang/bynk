#!/usr/bin/env bash
# Prints one tool pin (CI/CD redesign S4.2, #4910):
#
#   read-pin.sh <key>
#
# Keys are the `key = "value"` lines of tools.toml at the repository root, wherever this is run
# from. One more key is special: `wasm-bindgen-cli` is the version of the `wasm-bindgen` crate in
# Cargo.lock, because the CLI and the crate are a matched pair (#1677) and Dependabot moves the
# lockfile, so the answer is never a second copy that could disagree. Only sed and awk are used, so
# it runs in the bash of every runner.
set -euo pipefail

key="${1:?usage: read-pin.sh <key>}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
die() { echo "::error::read-pin: $*" >&2; exit 1; }

if [[ "$key" == wasm-bindgen-cli ]]; then
  lock="$root/Cargo.lock"
  [[ -f "$lock" ]] || die "no Cargo.lock at $lock"
  found="$(awk '
    /^name = "wasm-bindgen"$/ { want = 1; next }
    want && /^version = "/ { gsub(/^version = "|"$/, ""); print; want = 0; next }
    /^\[\[package\]\]$/ { want = 0 }
  ' "$lock")"
  [[ -n "$found" ]] || die "Cargo.lock has no wasm-bindgen"
  [[ "$(printf '%s\n' "$found" | wc -l | tr -d ' ')" == 1 ]] \
    || die "Cargo.lock has more than one wasm-bindgen: $(printf '%s' "$found" | tr '\n' ' ')"
  printf '%s\n' "$found"
  exit 0
fi

file="$root/tools.toml"
[[ -f "$file" ]] || die "no tools.toml at $file"
# Only a plain key: no regex characters, so `a.b` cannot match `aXb`.
[[ "$key" =~ ^[A-Za-z0-9_-]+$ ]] || die "'$key' is not a key"
found="$(sed -n 's/^'"$key"' = "\([^"]*\)"[[:space:]]*\(#.*\)\{0,1\}$/\1/p' "$file")"
[[ -n "$found" ]] || die "tools.toml has no '$key'"
[[ "$(printf '%s\n' "$found" | wc -l | tr -d ' ')" == 1 ]] || die "tools.toml has '$key' more than once"
printf '%s\n' "$found"
