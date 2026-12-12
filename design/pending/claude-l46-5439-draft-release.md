---
level: patch
changelog: The release workflow creates the GitHub release as a draft, uploads every asset to it, checks the draft holds them all, and only then publishes it (a pre-release stays a pre-release, a stable release becomes the latest), so a release candidate is no longer published with no assets under immutable releases (#5439)
---

## ADR: release-draft-then-publish
title: The GitHub release is a draft until every asset is on it
summary: What #5439 settles: why the release is created as a draft, how the draft is checked, and how it is published

- **Provenance:** #5439, found when `v1.0.0-rc.1` published to crates.io and npm but its GitHub Release job failed. Follows `release-candidate-tooling` (#5346).
- **Relates:** `bynk-release-discipline.md` Part 4.

**Decision.**

1. **A draft first.** The release action is given `draft: true`. The repository has immutable releases (a published release takes no more assets), and the action publishes a pre-release before it uploads its files, so the candidate was published with none. A stable release publishes after the upload and was not affected, which is why only the candidate showed it. As a draft, every asset goes on while uploads are still allowed, and a draft that fails is never published.
2. **A check before publishing.** A step compares the names of the files the job built (archives, `SHA256SUMS`, the stamped installers) with the draft's asset names, and refuses a release that is not a draft or that lacks any of them. Names, not a count, so a missing file is named.
3. **A separate publish, by id.** The check and the publish act on the release the action made, by the id it returns (`gh api repos/<repo>/releases/<id>`), not by tag: a second draft for the same tag, left by a manual attempt, cannot be mistaken for it. The publish is a PATCH with `draft=false`, and `prerelease=true, make_latest=false` for a tag containing `-` and `prerelease=false, make_latest=true` otherwise, so a candidate is never "latest" and a stable release is, as before.

**Consequences.**

- Nothing else reacts to a release being published (no `release` trigger in any workflow), and the canary job, which needs this one, still runs after the release is public.
- A failed upload leaves a draft for a re-run to complete; it is not visible to users.
- Job permissions are unchanged (`contents: write`, the attestation scopes), and no action is added.
