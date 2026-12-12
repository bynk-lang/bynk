---
level: patch
changelog: The release tooling carries a release candidate (`1.0.0-rc.N`) as a pre-release in every channel. `scripts/bump-version.sh` takes `X.Y.Z-rc.N`, the stamp counts candidates, the release workflow compares the whole tag with the manifest version, publishes the grammar to npm under `next` and marks the GitHub release a pre-release, each candidate has its own release page, and the release notes cover since the previous candidate
---

## ADR: release-candidate-tooling
title: A release candidate is a version of its own: whole-tag checks, a page per candidate, and notes since the previous candidate
summary: What #5346 settles so that 1.0.0-rc.1 can be cut: the version type, how the stamp counts candidates, the page name, the pre-release flags, the notes bases and the banner wording

- **Provenance:** #5346, from Part 4 of `bynk-release-discipline.md` (#5338). The coordinator ruled the page name.
- **Relates:** `bynk-release-discipline.md` Part 4, `bynk-1.0-definition.md`.

**Decision.**

1. **A candidate is a version, not a suffix to strip.** `Version` carries an optional candidate number; `1.0.0-rc.N` (N from 1, no leading zero) is the only pre-release form accepted, everywhere: the parser, `scripts/ci/release-version.sh`, the tag check and `release-notes`. A candidate sorts below its release and in numeric order. The tag check compares the WHOLE tag with the manifest version, so `v1.0.0-rc.1` over a `1.0.0` manifest, or the reverse, fails before anything is built.
2. **The stamp counts candidates by increments.** While the workspace version is `1.0.0-rc.N`, each merged increment becomes `rc.N+1` whatever its `level:` (a `breaking:` note is still stamped, which the notes are built from); tags are cut at some `rc.K`, so numbers may be skipped. Cutting a candidate or the release is explicit and not an increment: `scripts/bump-version.sh <ver>` in a PR of its own with no pending file sets the version and adds the Unreleased row "Release cut: <ver>" that `release-page --apply` needs (the stamp never produces `rc.1` or `1.0.0`, so nothing else would write it); the stamp, with nothing pending, leaves both as they are.
3. **Each candidate has a page of its own**, `v1-0-0-rc-1.md` (route `/reference/releases/v1-0-0-rc-1/`); the release keeps `v1-0-0.md`. `release_stem`, `check-release-cut.mjs`, the sidebar generator and the workflow's page check derive the same stem, and a test holds the Rust and shell rules together. The sidebar lists a candidate between its release and the candidate before it, labelled `v1.0.0-rc.1`.
4. **Pre-release flags follow the version, in one place.** `npm publish` takes `--tag next` and the GitHub release `prerelease: true` when the tag has a `-` (the first-publish bootstrap workflow too). The crates need nothing: Cargo does not select a pre-release unless asked.
5. **Notes cover since the previous candidate.** `rc.1` and `1.0.0` cover since the last stable release; `rc.N` (N > 1) since the greatest earlier candidate tagged for the same `X.Y.Z`, or the last stable release when none was tagged.
6. **The Book's banners keep MAJOR.MINOR and say so.** For a candidate they read "v1.0, release candidate", because the Book is not yet documenting the release; crate README dependency examples keep `1.0`, which is what `1.0.0` will be depended on as.

**Consequences.**

- `bump-version.sh` writes that row once (the stamp's own run of it finds its row already there), and refuses `1.0.0-rc1`, `-rc.0`, other suffixes and a leading `v`, and changes nothing when it does.
- The canary dispatch already sends pre-release tags; it is untouched, and the org canary's handling of `1.0.0-rc.N` is its own repository's.
- The editor extension's server pin (its own repository) must still skip a pre-release, as Part 4 notes.
