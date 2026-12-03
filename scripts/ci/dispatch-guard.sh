#!/usr/bin/env bash
# The first check of a dispatched `ci.yml` run (S3.3, #4944; D9 of design/tracks/ci-cd-redesign.md), the
# run `/ci` starts when GitHub dropped a pull request's event.
#
#   dispatch-guard.sh   # env: GH_TOKEN, REPO, PR, WANTED_SHA, GITHUB_OUTPUT; the checkout is the cwd
#
# A dispatched run may only ever report checks for the commit it was asked for, so this refuses
# (exit 1, which fails `changes` and with it `CI green`) unless ALL of these hold:
#
#   * `PR` is a plain number and `WANTED_SHA` is a full lowercase 40-hex commit id;
#   * the commit checked out (`git rev-parse HEAD`) IS `WANTED_SHA`;
#   * pull request `PR` is open, its head is `WANTED_SHA`, and the head is in THIS repository
#     (a fork's head is not a ref here; `/ci` refuses forks, and so does this);
#   * the API answered. Any error in reading the pull request fails CLOSED.
#
# On success it writes the pull request's `draft` flag and `base` commit to $GITHUB_OUTPUT: a dispatch has no
# pull request payload, and the stage and the base-revision checks need both. Every value arrives through
# the environment; none is interpolated into anything. Kept out of the workflow so
# xtask/tests/ci_dispatch_guard.rs can run it against a stub `gh`.
set -euo pipefail

fail() {
  echo "::error::dispatch-guard: $1"
  exit 1
}

: "${REPO:?}" "${PR:?}" "${WANTED_SHA:?}" "${GITHUB_OUTPUT:?}"

[[ "$PR" =~ ^[1-9][0-9]*$ ]] || fail "the pull request number is not a plain number"
[[ "$WANTED_SHA" =~ ^[0-9a-f]{40}$ ]] || fail "the commit is not a full 40-character lowercase hex id"

head=$(git rev-parse HEAD) || fail "cannot read the checked-out commit"
[ "$head" = "$WANTED_SHA" ] || fail "this run is on commit $head, not the commit it was asked for ($WANTED_SHA)"

# Fetch first, then read it: a failed `gh api` must not read as an empty answer.
pr_json=$(gh api "repos/$REPO/pulls/$PR") || fail "cannot read pull request #$PR"
field() { jq -r "$1" <<<"$pr_json"; }
[ "$(field .state)" = "open" ] || fail "pull request #$PR is not open"
[ "$(field .head.sha)" = "$WANTED_SHA" ] || fail "pull request #$PR's head is $(field .head.sha), not $WANTED_SHA"
[ "$(field '.head.repo.full_name // ""')" = "$REPO" ] || fail "pull request #$PR is not from this repository"
pr_base=$(field .base.sha)
[[ "$pr_base" =~ ^[0-9a-f]{40}$ ]] || fail "pull request #$PR has no readable base commit"
# A `pull_request` run checks out the merge ref and compares it with the base. A dispatched run checks out
# the bare head, so the base it compares against is the commit the branch forked from, not the base's
# current tip: a branch behind `main` would otherwise be blamed for what `main` changed since the fork.
base=$(gh api "repos/$REPO/compare/$pr_base...$WANTED_SHA" --jq .merge_base_commit.sha) \
  || fail "cannot find where pull request #$PR forked from its base"
[[ "$base" =~ ^[0-9a-f]{40}$ ]] || fail "pull request #$PR has no readable merge base"

{
  echo "draft=$(field '.draft // false')"
  echo "base=$base"
} >>"$GITHUB_OUTPUT"
echo "Dispatched run for pull request #$PR at $WANTED_SHA (base $base)."
