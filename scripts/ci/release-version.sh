#!/usr/bin/env bash
# Version arithmetic shared by scripts/bump-version.sh and .github/workflows/release.yml (#5346).
#
# A release version is `X.Y.Z`, or `X.Y.Z-rc.N` for a release candidate (N >= 1, no leading zero).
# The workflow used to strip any `-suffix` from the tag before comparing it with the manifest, so a
# candidate could never be told from its release. Everything that depends on the suffix lives here,
# in one place a test can run (xtask/tests/release_version.rs):
#
#   valid <ver>              exit 0 when <ver> is X.Y.Z or X.Y.Z-rc.N
#   valid-or-dev <ver>       the same, or a development version: X.Y.Z-dev or X.Y.Z-rc.N.dev, which
#                            `main` reads between releases. Only scripts/bump-version.sh takes one:
#                            every other command here refuses it, so it cannot be released
#   is-prerelease <ver|tag>  exit 0 when it carries a pre-release suffix (a `-`)
#   check-tag <tag> <ver>    exit 0 when <tag> is exactly v<ver> (the WHOLE string, suffix included)
#                            and <ver> is valid
#   major-minor <ver>        MAJOR.MINOR of the version, e.g. 1.0
#   banner <ver>             what the Book's banners show: `1.0`, or `1.0, release candidate`
#   page-stem <ver>          the release page's file stem: v1-0-0, or v1-0-0-rc-1 for a candidate
#                            (mirrors xtask::release_pages::release_stem; a test pins the two)
#   npm-tag-args <ver>       `--tag next` for a pre-release, nothing otherwise, so a candidate never
#                            takes the `latest` dist-tag
#   prerelease-flag <ver>    `true` or `false`, for the GitHub release's `prerelease:` input
set -euo pipefail

RE='^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[1-9][0-9]*)?$'

die() {
	echo "error: $*" >&2
	exit 1
}

valid() {
	printf '%s' "$1" | grep -Eq "$RE"
}

# X.Y.Z-dev, or a candidate followed by .dev.
valid_dev() {
	case "$1" in
	*-rc.*.dev) valid "${1%.dev}" ;;
	*-rc.*) return 1 ;;
	*-dev) valid "${1%-dev}" ;;
	*) return 1 ;;
	esac
}

need_valid() {
	valid "$1" || die "'$1' is not X.Y.Z or X.Y.Z-rc.N"
}

cmd="${1:?usage: release-version.sh <command> <args>}"
shift
case "$cmd" in
valid)
	valid "${1:?version}"
	;;
valid-or-dev)
	valid "${1:?version}" || valid_dev "$1"
	;;
is-prerelease)
	case "${1:?version}" in *-*) exit 0 ;; *) exit 1 ;; esac
	;;
check-tag)
	tag="${1:?tag}"
	ver="${2:?version}"
	need_valid "$ver"
	[ "$tag" = "v$ver" ] || die "tag $tag does not match the manifest version $ver (expected v$ver)"
	;;
major-minor)
	need_valid "${1:?version}"
	core="${1%%-*}"
	echo "${core%.*}"
	;;
banner)
	need_valid "${1:?version}"
	core="${1%%-*}"
	if [ "$core" = "$1" ]; then
		echo "${core%.*}"
	else
		echo "${core%.*}, release candidate"
	fi
	;;
page-stem)
	need_valid "${1:?version}"
	ver="$1"
	echo "v${ver//[.-]/-}"
	;;
npm-tag-args)
	need_valid "${1:?version}"
	case "$1" in *-*) echo "--tag next" ;; *) ;; esac
	;;
prerelease-flag)
	need_valid "${1:?version}"
	case "$1" in *-*) echo true ;; *) echo false ;; esac
	;;
*)
	die "unknown command '$cmd'"
	;;
esac
