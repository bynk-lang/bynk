#!/bin/sh
# Stamp a release's tag into the installer attached to it (#5024).
#
#   sh scripts/ci/stamp-install.sh <tag> <installer> <output>
#
# scripts/install.sh and scripts/install.ps1 default to the latest release. The copy the release
# workflow uploads must default to the release it is attached to, so
# `releases/download/vX/install.sh | sh` installs vX. Each installer has one marker line that says
# which release it installs by default (`bynk_default_version=latest` in the shell one,
# `$defaultVersion = 'latest'` in the PowerShell one); this writes <output> with that line naming
# <tag>, and leaves <installer> alone.
#
# It refuses, rather than quietly writing an unstamped copy, when the marker is not there exactly
# once (an edit removed it, so the stamp would do nothing), when the tag is not a release tag, and
# when the written copy does not carry the tag. The tag is checked against a short allowlist
# before it is used for anything.
set -eu

die() { printf 'stamp-install: %s\n' "$*" >&2; exit 1; }

[ "$#" -eq 3 ] || die "usage: stamp-install.sh <tag> <installer> <output>"
tag="$1"
src="$2"
out="$3"

case "$tag" in
  v[0-9]*) ;;
  *) die "'$tag' is not a release tag (expected vX.Y.Z)" ;;
esac
case "$tag" in
  *[!A-Za-z0-9.+-]*) die "'$tag' has characters a release tag does not" ;;
esac
[ -f "$src" ] || die "no such file: $src"

case "$src" in
  *.ps1)
    marker="\$defaultVersion = 'latest'"
    stamped="\$defaultVersion = '$tag'" ;;
  *.sh)
    marker="bynk_default_version=latest"
    stamped="bynk_default_version=$tag" ;;
  *) die "expected install.sh or install.ps1, got $src" ;;
esac

found="$(grep -cFx -- "$marker" "$src" || true)"
[ "$found" = 1 ] || die "$src has $found lines '$marker', expected exactly one; the stamp would not take"

# ENVIRON, not -v: no escape processing of either line.
MARKER="$marker" STAMPED="$stamped" awk '$0 == ENVIRON["MARKER"] { print ENVIRON["STAMPED"]; next } { print }' "$src" > "$out"

grep -qFx -- "$stamped" "$out" || die "the stamp did not take in $out"
if grep -qFx -- "$marker" "$out"; then die "$out still has '$marker'"; fi
