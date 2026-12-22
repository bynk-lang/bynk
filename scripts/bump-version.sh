#!/usr/bin/env bash
# Set the single repo version across every versioned manifest.
#
# The repo carries one version while everything lives together (see
# design/README.md "Versioning & release"). The sites that must agree:
#
#   - Cargo.toml  [workspace.package] version
#   - Cargo.toml  in-workspace dependency requirements (path + version)
#   - tree-sitter-bynk/package.json   version
#   - the lockfiles (Cargo.lock, package-lock.json)
#   - the Bynk Book's current-version banners (the Book, MAJOR.MINOR) —
#     guarded by xtask/tests/docs_consistency/doc_version.rs (Workstream 0)
#
# The release workflow's verify job refuses a tag that doesn't match all of
# them. Run this twice for a release: in the pull request that cuts it, with the
# version `cargo xtask release-version` names (or the release
# that ends a candidate series, which is named by hand), and in the one after the tag, with the
# development version `cargo xtask release-version --dev` names. Merging an
# increment does not move the version.
#
# A release candidate is `X.Y.Z-rc.N` (#5346). It is written as it stands into the manifests and
# lockfiles (the release workflow compares the WHOLE tag with the manifest version), while the
# Book's banners keep MAJOR.MINOR and add ", release candidate", e.g. "currently v1.0, release
# candidate". The version rules live in scripts/ci/release-version.sh, which a test runs.
#
# A development version is `X.Y.Z-dev`, or `X.Y.Z-rc.N.dev` after a candidate. It goes into the
# manifests and lockfiles only. The Book's banners and the crate READMEs keep naming the last
# release: the site is deployed from main, and a development crate is never published.
#
# Usage: scripts/bump-version.sh X.Y.Z | X.Y.Z-rc.N | X.Y.Z-dev | X.Y.Z-rc.N.dev
set -euo pipefail

ver="${1:?usage: scripts/bump-version.sh X.Y.Z | X.Y.Z-rc.N | either as a development version}"

cd "$(dirname "$0")/.."

rv=scripts/ci/release-version.sh
if ! "$rv" valid-or-dev "$ver"; then
	echo "error: '$ver' is not X.Y.Z, X.Y.Z-rc.N, X.Y.Z-dev or X.Y.Z-rc.N.dev" >&2
	exit 1
fi

# Cargo workspace: [workspace.package] version + the in-workspace dependency
# requirements ({ path = "...", version = "..." }).
sed -i.bak -E \
	-e 's/^version = "[^"]+"/version = "'"$ver"'"/' \
	-e 's/(path = "[^"]+", version = )"[^"]+"/\1"'"$ver"'"/' \
	Cargo.toml
rm Cargo.toml.bak
cargo update --workspace --quiet

# npm manifests. Targeted sed (not `npm version`/JSON rewrite) so the bump
# never reformats the files. (The VS Code extension has its own repository and
# version line; it is not bumped here.)
sed -i.bak -E 's/^(  "version": )"[^"]+"/\1"'"$ver"'"/' tree-sitter-bynk/package.json
rm tree-sitter-bynk/package.json.bak

# Sync the npm lockfiles to the new manifest versions. These calls exist to
# *rewrite* the lockfiles after the version bump, so they cannot use the
# reproducible `npm ci` form (which consumes the very lockfile they produce);
# `--package-lock-only` touches no node_modules and `--ignore-scripts` runs no
# install scripts. Scorecard Pinned-Dependencies flags these as unpinned npm
# invocations, but there is no hash/lockfile pin for a lockfile-generating call.
# Accepted risk, #828.
(cd tree-sitter-bynk && npm install --package-lock-only --ignore-scripts >/dev/null)

if ! "$rv" valid "$ver"; then
	echo "bumped to $ver, a development version; the banners and READMEs keep the last release"
	exit 0
fi

# The book's current-version banners track MAJOR.MINOR (patches are
# non-language). Only these "current version" banners move — never the
# historical "introduced in vX" feature markers. `xtask/tests/docs_consistency/doc_version.rs`
# fails CI if any banner drifts from the released version.
mm="$("$rv" major-minor "$ver")"
banner="$("$rv" banner "$ver")" # MAJOR.MINOR, plus ", release candidate" for a candidate
cand='(, release candidate)?' # a banner this script wrote for a candidate, to be replaced
book="site/src/content/docs/book"
# The Reference (language, tooling, specification, releases) is its own tree
# since web presence slice 5; the Tooling index carries a "currently v…" banner.
ref="site/src/content/docs/reference"
# The Project pages (contributing, versioning and roadmap) since slice 13.
proj="site/src/content/docs/project"
sed -i.bak -E "s/currently v[0-9]+\.[0-9]+$cand/currently v$banner/" \
	"$book/index.md" "$ref/tooling/index.mdx"
sed -i.bak -E "s/written against v[0-9]+\.[0-9]+$cand/written against v$banner/" \
	"$proj/versioning-and-roadmap.md"
sed -i.bak -E "s/written against \*\*v[0-9]+\.[0-9]+$cand\*\*/written against **v$banner**/" \
	"$ref/releases/index.md"
sed -i.bak -E "s/current version, v[0-9]+\.[0-9]+$cand/current version, v$banner/" \
	"$ref/spec/scope.md" "$ref/spec/index.md"
find "$book" "$ref" "$proj" -name '*.bak' -delete

# The LLM primer states the current version too (#2464), so an agent reading it
# knows which toolchain its syntax matches. `doc_version.rs` pins it as well.
sed -i.bak -E "s/currently v[0-9]+\.[0-9]+$cand/currently v$banner/" site/public/llms.txt
rm -f site/public/llms.txt.bak

# The crate READMEs show a `[dependencies]` example pinned to the current
# MAJOR.MINOR (e.g. `bynk-syntax = "0.66"`); keep those in step with the release
# so they don't drift. Only the in-workspace `bynk-*` dep lines are rewritten. A candidate writes its
# whole version (`bynk-syntax = "1.0.0-rc.1"`): Cargo reads that as `^1.0.0-rc.1`, which resolves to
# that candidate, later ones and `1.0.0` once it ships, whereas `"1.0"` selects no pre-release and
# would not resolve until then. (A line this wrote for an earlier candidate is rewritten too.)
if [ "$ver" = "${ver%%-*}" ]; then dep="$mm"; else dep="$ver"; fi
sed -i.bak -E "s/^([[:space:]]*bynk[a-z-]* = )\"[0-9]+\.[0-9]+(\.[0-9]+-rc\.[0-9]+)?\"/\1\"$dep\"/" \
	bynk*/README.md
find . -maxdepth 2 -name 'README.md.bak' -delete

# Note: site/public/llms-full.txt is no longer regenerated here — it is a build
# artifact, produced by the site's `prebuild` npm hook on every `npm run build`
# (CI + deploy), never committed.

echo "bumped to $ver:"
grep -m1 '^version' Cargo.toml
node -p '"tree-sitter-bynk   " + require("./tree-sitter-bynk/package.json").version'
echo "docs banners      v$banner"
