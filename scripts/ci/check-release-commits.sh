#!/usr/bin/env bash
# release-cut.yml's last look at what it is about to push (S5.2): the branches `release-cut` and
# `release-dev` are one commit each on top of BASE_SHA, and change only what they are meant to.
#
#   env: BASE_SHA VERSION [XTASK=target/debug/xtask]
#
# XTASK is built from the base, so the allowlist is the one on `main`, not the release commit's. The
# allowlist says which files change and not what in them, so the files that decide what is built are
# compared here too: the manifests and lockfiles may differ from the base's in the version alone, and
# an .mdx page, which the site's build runs, in its version banner alone.
#
# It leaves the base checked out, so nothing after it runs the release commit's scripts.
set -euo pipefail
: "${BASE_SHA:?}" "${VERSION:?}"
xtask="${XTASK:-target/debug/xtask}"

refuse() {
  echo "::error::Not pushing: $1"
  exit 1
}
# The file $2 of commit $1, with the version $3 written as $4.
reading() {
  local from
  from="$(printf '%s' "$3" | sed 's/[.]/[.]/g')"
  git show "$1:$2" | sed "s/\"$from\"/\"$4\"/g"
}
version_at() { git show "$1:Cargo.toml" | grep -m1 '^version' | sed 's/.*"\(.*\)".*/\1/'; }

bash scripts/ci/release-version.sh valid "$VERSION" || refuse "'$VERSION' is not a release version."
[ "$(git rev-list --parents -n1 release-cut)" = "$(git rev-parse release-cut) $(git rev-parse "$BASE_SHA")" ] \
  || refuse "the release commit is not one commit on top of $BASE_SHA."
[ "$(git rev-list --parents -n1 release-dev)" = "$(git rev-parse release-dev) $(git rev-parse release-cut)" ] \
  || refuse "the development commit is not one commit on top of the release."
[ "$(version_at release-cut)" = "$VERSION" ] || refuse "the release commit does not read $VERSION."
dev="$(version_at release-dev)"
if bash scripts/ci/release-version.sh valid "$dev" || ! bash scripts/ci/release-version.sh valid-or-dev "$dev"; then
  refuse "main would read '$dev', which is not a development version."
fi
# A development version is no outside package's, so replacing it can't hide a changed dependency:
# hence from the base's to the release's, and from the development commit's back to the base's.
base="$(version_at "$BASE_SHA")"
if bash scripts/ci/release-version.sh valid "$base" || ! bash scripts/ci/release-version.sh valid-or-dev "$base"; then
  refuse "the base reads '$base', which is not a development version."
fi
for file in Cargo.toml Cargo.lock tree-sitter-bynk/package.json tree-sitter-bynk/package-lock.json; do
  [ "$(reading "$BASE_SHA" "$file" "$base" "$VERSION")" = "$(git show "release-cut:$file")" ] \
    || refuse "the release commit changes more in $file than the version."
  [ "$(reading release-dev "$file" "$dev" "$base")" = "$(git show "$BASE_SHA:$file")" ] \
    || refuse "the development commit changes more in $file than the version."
done
unbannered() { git show "$1:$2" | sed -E 's/currently v[0-9]+\.[0-9]+(, release candidate)?/currently v/'; }
while read -r page; do
  [ -z "$page" ] || [ "$(unbannered "$BASE_SHA" "$page")" = "$(unbannered release-cut "$page")" ] \
    || refuse "the release commit changes more in $page than its version banner."
done <<< "$(git diff --name-only "$BASE_SHA" release-cut -- '*.mdx')"
if git rev-parse -q --verify "refs/tags/v$VERSION" > /dev/null; then refuse "v$VERSION is already tagged."; fi

git switch -q --detach release-cut
"$xtask" release-diff --base "$BASE_SHA" || refuse "the release commit changes a file outside the allowlist."
git switch -q --detach "$BASE_SHA"
[ -z "$(git ls-tree --name-only release-cut design/pending/ | grep '\.md$' | grep -vx design/pending/README.md)" ] \
  || refuse "the release commit leaves an increment pending."
other="$(git diff --name-only release-cut release-dev | grep -vxE 'Cargo\.(toml|lock)|tree-sitter-bynk/package(-lock)?\.json' || true)"
[ -z "$other" ] || refuse "the development commit changes more than the version: $other"
echo "v$VERSION, then $dev: both commits change only what a release writes."
