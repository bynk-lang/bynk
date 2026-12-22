---
level: minor
surface: tooling
changelog: Only a release has a version now. A `bynk` built from `main` reports a development version such as `1.0.0-rc.27.dev`, [`bynk upgrade-notes`](/reference/tooling/bynk-cli/#bynk-upgrade-notes) on one includes the Unreleased entries, and a package's minimum `toolchain` treats it as the release it leads to
---

## ADR: versions-are-assigned-at-releases
title: Versions are assigned at releases, not at merges
summary: The stamp no longer moves the version; `main` reads a development version, and `cargo xtask release-version` picks the next release's number

**Context.** Every merged increment moved the workspace version (ADR 0206), so
most version numbers were never released, and a number said nothing about what a
release promises. From 1.0.0 it has to: a patch release adds nothing a program
can depend on, and a minor one may.

**Decision.** Only a release has a version.

- `main` reads a development version between releases: `1.0.0-rc.27.dev` after
  that candidate, and `1.1.0-dev` after `1.0.0`. It is the next *minor*, so that
  a build of `main` is newer than any patch release cut meanwhile.
- The stamp still assigns ADR numbers in merge order and writes the changelog
  rows, the Upgrading notes and the ledger. It names an increment by its pull
  request, including in an ADR's status line, and nothing rewrites that later.
  It refuses to run while the workspace version is one that has been cut.
- `cargo xtask release-version` names the next release from the lines
  `design/stamped.txt` has gained since the previous tag. During a candidate
  series that is the next candidate. Otherwise any `minor` increment makes it
  the next minor, and none makes it the next patch. A minor that holds a change to
  `foundations`, `stable-core`, `stable-platform` or `state` starts with a
  candidate, `1.1.0-rc.1`. Ending a series is a decision, so it is named by hand.
- `scripts/bump-version.sh` sets a development version in the manifests only.
  The Book's banners and the crate READMEs keep naming the last release, because
  the site is deployed from `main`. The release checks refuse a development
  version, so one can't be tagged or published.

A development build counts as the version it leads to when a package's minimum
`toolchain` is checked: `1.1.0-dev` meets `1.1.0`, and `1.0.0-rc.27.dev` meets
`1.0.0-rc.28`. Semver alone would refuse both, and a package written against
`main` could not be built with it.

**Alternatives.** *Keep a version for each merge and tag only some*: the number
would go on moving for changes that no release promise covers. *A `-dev` patch
(`1.0.1-dev`)*: it would sort below a `1.0.2` cut from the same line.
*Rewrite the ADRs and the ledger with the release's number at each cut*: every
release would then edit dozens of files to repeat what the tag already says.

**Consequences.** A release takes two pull requests, one that cuts it and one
that moves `main` on. Candidate numbers no longer skip. This amends ADR 0206,
which gave each increment a version and an ADR number: the ADR number stays.
