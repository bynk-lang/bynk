#!/bin/sh
# Dev Container feature: the Bynk toolchain (#2103).
#
# Installs `bynk` and `bynk-lsp` from ONE GitHub Release of
# bynk-lang/bynk, so the compiler and language server never skew,
# verifying the archive against that release's SHA256SUMS before anything is
# unpacked. Then, optionally, `wrangler@4.169.1` and `typescript@7` with npm.
#
# Node is not installed here: the feature declares `installsAfter` the official
# Node feature (DECISION B), and `bynk doctor` is what checks the result.
#
# Options arrive as upper-cased environment variables: VERSION, WRANGLER,
# TYPESCRIPT. Runs as root during the image build.
set -eu

REPO="bynk-lang/bynk"
VERSION="${VERSION:-latest}"
WRANGLER="${WRANGLER:-true}"
TYPESCRIPT="${TYPESCRIPT:-true}"
BIN_DIR="/usr/local/bin"

# The npm versions bynk is verified against, pinned exactly. WRANGLER_SPEC is
# the pin in bynk-tests/tests/wrangler/package.json and TYPESCRIPT_SPEC the one in
# bynk-emit/runtime/package.json, both copied here by `cargo xtask sync` (#4578,
# #4890, #4945), which also bumps devcontainer-feature.json's version and records
# it in features/bynk.lock: don't edit them by hand. TypeScript follows its manifest
# within bynk_emit::TYPESCRIPT_MAJOR_TESTED; a new major is raised there, deliberately.
WRANGLER_SPEC="wrangler@4.169.1"
TYPESCRIPT_SPEC="typescript@7.0.2"

die() {
    echo "bynk feature: error: $*" >&2
    exit 1
}

log() {
    echo "bynk feature: $*"
}

if [ "$(id -u)" -ne 0 ]; then
    die "this script must run as root (it installs into $BIN_DIR)"
fi

# The release matrix ships Linux binaries for these two targets only.
case "$(uname -m)" in
    x86_64 | amd64) TARGET="x86_64-unknown-linux-gnu" ;;
    aarch64 | arm64) TARGET="aarch64-unknown-linux-gnu" ;;
    *) die "unsupported architecture $(uname -m); Bynk releases cover linux x86_64 and aarch64" ;;
esac

# curl, ca-certificates and tar are on the devcontainers base images. Install
# them on a bare Debian/Ubuntu image; anything else must provide them.
missing_tools() {
    for tool in curl tar sha256sum; do
        command -v "$tool" >/dev/null 2>&1 || return 0
    done
    return 1
}
if missing_tools; then
    if command -v apt-get >/dev/null 2>&1; then
        log "installing curl, ca-certificates and tar"
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -y
        apt-get install -y --no-install-recommends curl ca-certificates tar coreutils
        rm -rf /var/lib/apt/lists/*
    else
        die "curl, tar and sha256sum are required"
    fi
fi

# A local release cache, for this repo's CI only. The published feature never
# contains this directory: it is gitignored, and the publish job packages a
# fresh checkout. CI fills it beforehand with authenticated, digest-checked
# downloads (scripts/ci/devcontainer-feature-prefetch.sh), because the
# anonymous github.com release route below answers 504s under load. Layout:
# `latest` holds a tag; `<tag>/` holds SHA256SUMS and the archives. Once the
# directory exists it is the only source: anything missing is an error, never a
# fall back to the network.
HERE=$(cd "$(dirname "$0")" && pwd)
CACHE="$HERE/ci-release-cache"
[ -d "$CACHE" ] || CACHE=""

# Resolve the release tag. `latest` follows the github.com redirect rather than
# the REST API, so an image build is not subject to the unauthenticated API
# rate limit.
if [ "$VERSION" = "latest" ] && [ -n "$CACHE" ]; then
    [ -f "$CACHE/latest" ] || die "the local release cache $CACHE has no latest tag"
    TAG=$(cat "$CACHE/latest")
    case "$TAG" in
        v[0-9]*) ;;
        *) die "the local release cache $CACHE has a bad latest tag ($TAG)" ;;
    esac
elif [ "$VERSION" = "latest" ]; then
    url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest") ||
        die "could not resolve the latest release of $REPO"
    TAG="${url##*/tag/}"
    case "$TAG" in
        v[0-9]*) ;;
        *) die "could not resolve the latest release of $REPO (got $url)" ;;
    esac
else
    case "$VERSION" in
        v*) TAG="$VERSION" ;;
        *) TAG="v$VERSION" ;;
    esac
fi
log "installing Bynk $TAG for $TARGET"

ASSET="bynk-$TAG-$TARGET.tar.gz"
BASE="https://github.com/$REPO/releases/download/$TAG"

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

if [ -n "$CACHE" ]; then
    log "using the local release cache $CACHE/$TAG (no download)"
    for f in SHA256SUMS "$ASSET"; do
        [ -f "$CACHE/$TAG/$f" ] || die "the local release cache has no $TAG/$f"
        cp "$CACHE/$TAG/$f" "$WORK/$f"
    done
else
    curl -fsSL --retry 3 -o "$WORK/SHA256SUMS" "$BASE/SHA256SUMS" ||
        die "could not download $BASE/SHA256SUMS (is $TAG a published release?)"
    curl -fsSL --retry 3 -o "$WORK/$ASSET" "$BASE/$ASSET" ||
        die "could not download $BASE/$ASSET"
fi

# Verify before unpacking. SHA256SUMS lines are `<hex>  <basename>`.
expected=$(awk -v f="$ASSET" '$2 == f { print $1 }' "$WORK/SHA256SUMS")
[ -n "$expected" ] || die "$ASSET is not listed in $TAG's SHA256SUMS"
actual=$(sha256sum "$WORK/$ASSET" | awk '{ print $1 }')
[ "$expected" = "$actual" ] ||
    die "checksum mismatch for $ASSET: expected $expected, got $actual"
log "checksum verified ($ASSET)"

tar -xzf "$WORK/$ASSET" -C "$WORK"
STAGE="$WORK/bynk-$TAG-$TARGET"
for bin in bynk bynkc bynk-lsp bynkc-lsp; do
    # A release before the rename ships only bynkc-lsp, and a current one only
    # bynk-lsp (a pinned older release is still installable): either server name
    # may be absent, but not both.
    if [ ! -f "$STAGE/$bin" ]; then
        case "$bin" in
            bynkc) continue ;; # absent from a current release; present in an older pin
            bynk-lsp | bynkc-lsp)
                [ -f "$STAGE/bynk-lsp" ] || [ -f "$STAGE/bynkc-lsp" ] || die "$ASSET has no language server"
                continue ;;
        esac
        die "$ASSET has no $bin"
    fi
    install -m 0755 "$STAGE/$bin" "$BIN_DIR/$bin"
done

# The binaries are built on the release runner (Ubuntu 24.04) against its
# glibc, so an image with an older glibc may not run them. Fail here, with a
# clearer message than at first use.
"$BIN_DIR/bynk" --version >/dev/null 2>&1 ||
    die "the installed bynk does not run on this image; Bynk releases are built on Ubuntu 24.04, so use a base image with a glibc at least as new"
log "installed $("$BIN_DIR/bynk" --version)"

# npm tools. Node comes from the Node feature, whose PATH is in effect here
# because this feature installs after it.
npm_specs=""
[ "$WRANGLER" = "true" ] && npm_specs="$npm_specs $WRANGLER_SPEC"
[ "$TYPESCRIPT" = "true" ] && npm_specs="$npm_specs $TYPESCRIPT_SPEC"
if [ -n "$npm_specs" ]; then
    command -v npm >/dev/null 2>&1 ||
        die "npm not found. Add \"ghcr.io/devcontainers/features/node:1\": { \"version\": \"22\" } to your devcontainer.json features, or set \"wrangler\": false and \"typescript\": false"
    log "npm install -g$npm_specs"
    # shellcheck disable=SC2086 # the specs are deliberately word-split
    npm install -g --no-fund --no-audit $npm_specs
fi

log "done. Run \`bynk doctor\` to check the environment."
