#!/bin/sh
# Install the Bynk toolchain (bynk, bynk-lsp) from a GitHub Release,
# without needing Rust or cargo.
#
#   curl -fsSL https://github.com/bynk-lang/bynk/releases/latest/download/install.sh | sh
#   curl -fsSL https://github.com/bynk-lang/bynk/releases/download/vX.Y.Z/install.sh | sh
#
# The script attached to a release installs that release: the release workflow stamps its
# own tag into the copy it uploads (scripts/ci/stamp-install.sh), so the second URL installs
# vX.Y.Z (a placeholder for a release tag) and the first, which is the latest release's own
# copy, installs the latest. That holds for releases published with the stamp (#5024); an
# earlier release's attached script is unstamped and installs the latest whatever its URL, so
# to install an earlier release set BYNK_VERSION. This copy, in the repository, is unstamped
# and installs the latest release.
#
# Options (environment variables):
#   BYNK_VERSION      release tag to install (e.g. v0.16.0); overrides the release the
#                     script came from. Default: that release, or the latest if unstamped
#   BYNK_INSTALL_DIR  where to put the binaries; default: ~/.local/bin
#
# The archive is verified against the release's SHA256SUMS before anything is
# installed. The Linux binaries need a reasonably recent glibc (they are built on
# ubuntu-latest). POSIX sh; needs curl or wget, tar, and sha256sum or shasum.
set -eu

# The release this copy installs by default. `latest` here; the release workflow replaces
# this one line with the release's tag in the copy it attaches. Keep it on a line of its own.
bynk_default_version=latest

repo="bynk-lang/bynk"
base="https://github.com/$repo/releases"
dest="${BYNK_INSTALL_DIR:-$HOME/.local/bin}"

say() { printf '%s\n' "$*"; }
die() { printf 'bynk-install: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

if have curl; then
  fetch() { curl -fsSL "$1" -o "$2"; }
  # The final URL after redirects: /releases/latest -> /releases/tag/<tag>.
  resolve() { curl -fsSL -o /dev/null -w '%{url_effective}' "$1"; }
elif have wget; then
  fetch() { wget -q "$1" -O "$2"; }
  resolve() { wget -q --max-redirect=5 -S --spider "$1" 2>&1 | sed -n 's/^ *Location: //p' | tail -n 1; }
else
  die "need curl or wget"
fi

case "$(uname -s)" in
  Linux)
    case "$(ldd --version 2>&1 || true)" in
      *musl*) die "the prebuilt Linux binaries need glibc (this looks like musl); use 'cargo install bynk' instead" ;;
    esac
    os="unknown-linux-gnu" ;;
  Darwin) os="apple-darwin" ;;
  *) die "unsupported OS '$(uname -s)' (on Windows use install.ps1)" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch="x86_64" ;;
  aarch64 | arm64) arch="aarch64" ;;
  *) die "unsupported architecture '$(uname -m)'" ;;
esac
target="$arch-$os"
case "$target" in
  x86_64-unknown-linux-gnu | aarch64-unknown-linux-gnu | x86_64-apple-darwin | aarch64-apple-darwin) ;;
  *) die "no prebuilt binaries for $target; use 'cargo install bynk' instead" ;;
esac

tag="${BYNK_VERSION:-}"
if [ -z "$tag" ] && [ "$bynk_default_version" != latest ]; then
  tag="$bynk_default_version"
fi
if [ -z "$tag" ]; then
  tag="$(resolve "$base/latest")"
  case "$tag" in */tag/*) tag="${tag##*/}" ;; *) die "could not determine the latest release (is there a published release?)" ;; esac
fi
case "$tag" in v*) ;; *) tag="v$tag" ;; esac

stage="bynk-$tag-$target"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

say "Installing Bynk $tag ($target) to $dest"
fetch "$base/download/$tag/$stage.tar.gz" "$tmp/$stage.tar.gz" || die "could not download $stage.tar.gz (is $tag a release?)"
fetch "$base/download/$tag/SHA256SUMS" "$tmp/SHA256SUMS" || die "could not download SHA256SUMS"

want="$(awk -v f="$stage.tar.gz" '$2 == f { print $1 }' "$tmp/SHA256SUMS")"
[ -n "$want" ] || die "$stage.tar.gz is not listed in SHA256SUMS"
if have sha256sum; then
  got="$(sha256sum "$tmp/$stage.tar.gz" | awk '{ print $1 }')"
elif have shasum; then
  got="$(shasum -a 256 "$tmp/$stage.tar.gz" | awk '{ print $1 }')"
else
  die "need sha256sum or shasum to verify the download"
fi
[ "$want" = "$got" ] || die "checksum mismatch for $stage.tar.gz (expected $want, got $got)"

tar -xzf "$tmp/$stage.tar.gz" -C "$tmp"
mkdir -p "$dest"
for bin in bynk bynkc bynk-lsp bynkc-lsp; do # bynkc: only in releases before its removal
  # A release before the rename ships only bynkc-lsp, and a current one only
  # bynk-lsp (a pinned older release is still installable): either server name
  # may be absent, but not both.
  if [ ! -f "$tmp/$stage/$bin" ]; then
    case "$bin" in
      bynkc) continue ;; # absent from a current release; present in an older pin
      bynk-lsp | bynkc-lsp)
        [ -f "$tmp/$stage/bynk-lsp" ] || [ -f "$tmp/$stage/bynkc-lsp" ] || die "the archive has no language server"
        # An upgrade from the overlap release: its bynkc-lsp is skewed against
        # this release, so drop it rather than leave an editor starting it.
        if [ "$bin" = bynkc-lsp ] && [ -f "$tmp/$stage/bynk-lsp" ] && [ -f "$dest/bynkc-lsp" ]; then
          rm -f "$dest/bynkc-lsp"
          say "Removed the stale $dest/bynkc-lsp; point your editor at bynk-lsp."
        fi
        continue ;;
    esac
  fi
  # Install via a temp name + rename, so replacing a running binary is safe.
  cp "$tmp/$stage/$bin" "$dest/.$bin.new"
  chmod 755 "$dest/.$bin.new"
  mv -f "$dest/.$bin.new" "$dest/$bin"
done

# A release without bynkc, installed over one that shipped it: the leftover
# would keep running the old compiler beside the new bynk. (A pinned older
# release ships bynkc and gets it installed above.)
if [ ! -f "$tmp/$stage/bynkc" ] && [ -f "$dest/bynkc" ]; then
  rm -f "$dest/bynkc"
  say "Removed the old $dest/bynkc; use bynk."
fi

say "Installed bynk and bynk-lsp to $dest"
case ":$PATH:" in
  *":$dest:"*) say "Run 'bynk doctor' to check your setup." ;;
  *) say "Add it to your PATH, e.g.:  export PATH=\"$dest:\$PATH\""
     say "Then run 'bynk doctor' to check your setup." ;;
esac
