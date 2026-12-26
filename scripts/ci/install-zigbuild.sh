#!/usr/bin/env bash
# Install zig and cargo-zigbuild, which compile and link for macOS on Linux, and put them on PATH
# for later steps (GITHUB_PATH).
#
#   install-zigbuild.sh
#
# Both come from PyPI at the versions in tools.toml, and pip checks each wheel against the sha256
# recorded there: to bump one, change its version and its digest together. Only the platform CI uses
# is recorded.
set -euo pipefail

pin="$(dirname "$0")/read-pin.sh"
die() { echo "::error::install-zigbuild: $*" >&2; exit 1; }
: "${GITHUB_PATH:?install-zigbuild adds to GITHUB_PATH}"
: "${RUNNER_TEMP:?install-zigbuild installs into RUNNER_TEMP}"
[[ "${RUNNER_OS:-}-${RUNNER_ARCH:-}" == Linux-X64 ]] \
  || die "no recorded digests for ${RUNNER_OS:-?}-${RUNNER_ARCH:-?}"

ZIGBUILD="$("$pin" cargo-zigbuild)"
ZIGBUILD_SHA256="$("$pin" cargo-zigbuild-sha256-linux-x64)"
ZIG="$("$pin" ziglang)"
ZIG_SHA256="$("$pin" ziglang-sha256-linux-x64)"

dest="$RUNNER_TEMP/zigbuild"
rm -rf "$dest"
python3 -m venv "$dest"
printf '%s\n' \
  "cargo-zigbuild==$ZIGBUILD --hash=sha256:$ZIGBUILD_SHA256" \
  "ziglang==$ZIG --hash=sha256:$ZIG_SHA256" > "$dest/requirements.txt"
"$dest/bin/pip" install --quiet --disable-pip-version-check --no-deps --only-binary :all: \
  --require-hashes -r "$dest/requirements.txt"

# cargo-zigbuild finds zig as the `ziglang` module of the first python3 on PATH, so that the whole
# environment goes on PATH and not the one binary.
got="$("$dest/bin/cargo-zigbuild" --version), zig $("$dest/bin/python3" -m ziglang version)"
[[ "$got" == "cargo-zigbuild $ZIGBUILD, zig $ZIG" ]] || die "installed '$got'"
echo "$dest/bin" >> "$GITHUB_PATH"
echo "installed $got -> $dest/bin"
