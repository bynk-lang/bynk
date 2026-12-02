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
# A value is exactly what is between the quotes. A carriage return (or any control character) inside
# it is never part of a version, and is refused rather than passed on or silently dropped.
check_value() {
  if [[ "$1" =~ [[:cntrl:]] ]]; then die "'$key' has a control character in its value"; fi
}

if [[ "$key" == wasm-bindgen-cli ]]; then
  lock="$root/Cargo.lock"
  [[ -f "$lock" ]] || die "no Cargo.lock at $lock"
  # CRLF-tolerant: a Windows checkout may have turned the lockfile's line endings.
  found="$(awk '
    { sub(/\r$/, "") }
    /^name = "wasm-bindgen"$/ { want = 1; next }
    want && /^version = "/ { gsub(/^version = "|"$/, ""); print; want = 0; next }
    /^\[\[package\]\]$/ { want = 0 }
  ' "$lock")"
  [[ -n "$found" ]] || die "Cargo.lock has no wasm-bindgen with a version"
  [[ "$(printf '%s\n' "$found" | wc -l | tr -d ' ')" == 1 ]] \
    || die "Cargo.lock has more than one wasm-bindgen: $(printf '%s' "$found" | tr '\n' ' ')"
  check_value "$found"
  printf '%s\n' "$found"
  exit 0
fi

file="$root/tools.toml"
[[ -f "$file" ]] || die "no tools.toml at $file"
# Only a plain key: no regex characters, so `a.b` cannot match `aXb`.
[[ "$key" =~ ^[A-Za-z0-9_-]+$ ]] || die "'$key' is not a key"
# Fail closed: a missing key, a key given twice, a value that is not a quoted string and an empty
# value each exit non-zero with a reason. An empty answer is never printed, because an installer
# would read it as "the newest release" or "no version" and carry on.
# CRLF-tolerant, and no more: a carriage return at the END of a line is a Windows line ending and is
# dropped; one anywhere else stays and is refused by check_value. (A file with only CR line endings
# is one long line, which no key matches, so it fails closed.) awk, not `tr -d`, which would delete
# every CR including one inside a value, and not `sed 's/\r$//'`, which BSD sed does not read.
content="$(awk '{ sub(/\r$/, ""); print }' "$file")"
lines="$(printf '%s\n' "$content" | grep -c "^$key = " || true)"
[[ "$lines" != 0 ]] || die "tools.toml has no '$key'"
[[ "$lines" == 1 ]] || die "tools.toml has '$key' $lines times"
found="$(printf '%s\n' "$content" | sed -n 's/^'"$key"' = "\([^"]*\)"[[:space:]]*\(#.*\)\{0,1\}$/\1/p')"
if [[ -z "$found" ]]; then
  if printf '%s\n' "$content" | grep -q "^$key = \"\""; then die "tools.toml has an empty value for '$key'"; fi
  die "tools.toml's '$key' is not a quoted string"
fi
check_value "$found"
printf '%s\n' "$found"
