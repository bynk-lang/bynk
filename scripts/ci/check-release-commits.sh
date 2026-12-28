#!/usr/bin/env bash
# release-cut.yml's last look at what it is about to push (S5.2): the branches `release-cut` and
# `release-dev` are one commit each on top of BASE_SHA, and change only what they are meant to.
#
#   env: BASE_SHA VERSION [XTASK=target/debug/xtask]
#
# XTASK is built from the base, so the allowlist is the one on `main`, not the release commit's.
set -euo pipefail
: "${BASE_SHA:?}" "${VERSION:?}"
xtask="${XTASK:-target/debug/xtask}"

refuse() {
  echo "::error::Not pushing: $1"
  exit 1
}
version_at() { git show "$1:Cargo.toml" | grep -m1 '^version' | sed 's/.*"\(.*\)".*/\1/'; }

bash scripts/ci/release-version.sh valid "$VERSION" || refuse "'$VERSION' is not a release version."
[ "$(git rev-list --parents -n1 release-cut)" = "$(git rev-parse release-cut) $(git rev-parse "$BASE_SHA")" ] \
  || refuse "the release commit is not one commit on top of $BASE_SHA."
[ "$(git rev-list --parents -n1 release-dev)" = "$(git rev-parse release-dev release-cut | paste -sd' ')" ] \
  || refuse "the development commit is not one commit on top of the release."
[ "$(version_at release-cut)" = "$VERSION" ] || refuse "the release commit does not read $VERSION."
dev="$(version_at release-dev)"
if bash scripts/ci/release-version.sh valid "$dev" || ! bash scripts/ci/release-version.sh valid-or-dev "$dev"; then
  refuse "main would read '$dev', which is not a development version."
fi
if git rev-parse -q --verify "refs/tags/v$VERSION" > /dev/null; then refuse "v$VERSION is already tagged."; fi

git switch -q --detach release-cut
"$xtask" release-diff --base "$BASE_SHA" || refuse "the release commit changes a file outside the allowlist."
[ -z "$(find design/pending -maxdepth 1 -name '*.md' ! -name README.md)" ] \
  || refuse "the release commit leaves an increment pending."
other="$(git diff --name-only release-cut release-dev | grep -vxE 'Cargo\.(toml|lock)|tree-sitter-bynk/package(-lock)?\.json' || true)"
[ -z "$other" ] || refuse "the development commit changes more than the version: $other"
echo "v$VERSION, then $dev: both commits change only what a release writes."
