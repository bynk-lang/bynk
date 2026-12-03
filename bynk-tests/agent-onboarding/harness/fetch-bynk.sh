#!/usr/bin/env bash
# Download a released `bynk` binary and verify it against the release's SHA256SUMS.
#
#   fetch-bynk.sh [VERSION] [DEST_DIR]
#
# VERSION defaults to 0.884.8 (the baseline), with or without a leading `v`.
# DEST_DIR defaults to a new temporary directory. It must be empty or not exist, so
# a benchmark run never reuses a binary it did not just verify. The verified binary
# is DEST_DIR/bynk. The last line printed is its path.
set -euo pipefail

version="${1:-0.884.8}"
version="${version#v}"
tag="v${version}"
dest="${2:-$(mktemp -d)}"
base="https://github.com/bynk-lang/bynk/releases/download/${tag}"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) target="x86_64-unknown-linux-gnu" ;;
  Linux-aarch64 | Linux-arm64) target="aarch64-unknown-linux-gnu" ;;
  Darwin-x86_64) target="x86_64-apple-darwin" ;;
  Darwin-arm64) target="aarch64-apple-darwin" ;;
  *) echo "fetch-bynk: no release binary for $(uname -s)-$(uname -m)" >&2; exit 2 ;;
esac

mkdir -p "$dest"
if [ -n "$(ls -A "$dest")" ]; then
  echo "fetch-bynk: $dest is not empty" >&2
  exit 2
fi

asset="bynk-${target}"
curl --fail --silent --show-error --location --output "$dest/SHA256SUMS" "$base/SHA256SUMS"
curl --fail --silent --show-error --location --output "$dest/$asset" "$base/$asset"

expected="$(awk -v a="$asset" '$2 == a { print $1 }' "$dest/SHA256SUMS")"
if [ -z "$expected" ]; then
  echo "fetch-bynk: SHA256SUMS has no line for $asset" >&2
  exit 1
fi
if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "$dest/$asset" | awk '{ print $1 }')"
else
  actual="$(shasum -a 256 "$dest/$asset" | awk '{ print $1 }')"
fi
if [ "$expected" != "$actual" ]; then
  echo "fetch-bynk: checksum mismatch for $asset" >&2
  echo "  expected $expected" >&2
  echo "  actual   $actual" >&2
  rm -f "$dest/$asset"
  exit 1
fi

mv "$dest/$asset" "$dest/bynk"
chmod +x "$dest/bynk"
reported="$("$dest/bynk" --version)"
if [ "$reported" != "bynk ${version}" ]; then
  echo "fetch-bynk: expected 'bynk ${version}', the binary says '${reported}'" >&2
  exit 1
fi
echo "fetch-bynk: ${reported}, sha256 ${actual} verified against SHA256SUMS" >&2
echo "$dest/bynk"
