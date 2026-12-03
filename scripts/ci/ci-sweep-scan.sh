#!/usr/bin/env bash
# The scanning half of the CI sweep (#3143; S3.3, #4944, D9 of design/tracks/ci-cd-redesign.md).
#
#   ci-sweep-scan.sh   # prints one finding per line on stdout, each ending in `<!-- ci-sweep:SHA -->`
#
# GitHub sometimes drops the event that starts CI (#3119; #4928's push event on 2 December). A pull request
# with no `ci.yml` run never gets `CI green`, so it fails safe but sits unnoticed; a merge-queue group with no
# run blocks every entry behind it. This finds them: open same-repository PR heads, and CURRENT queue groups,
# older than a grace period that have no `ci.yml` run of any event or status. It only READS. The report half
# (ci-sweep-report.sh) writes the one tracking issue; nothing is re-run, pushed, toggled or dequeued here.
# For a pull request the finding points at `/ci` (ci-command.yml), which starts the run without an empty commit.
#
# Needs `gh`, `jq`, GH_REPO, PR_GRACE_MIN (longer than the delivery lag seen in #3119, a run created ~20 min
# late) and GROUP_GRACE_MIN (a queue group is created at enqueue time and never lags, so shorter). Kept out of
# the workflows so xtask/tests/ci_sweep_scan.rs can run it against a stub `gh`.
set -euo pipefail
: "${GH_REPO:?}" "${PR_GRACE_MIN:?}" "${GROUP_GRACE_MIN:?}"

now=${SWEEP_NOW:-$(date +%s)}
findings=""

# Seconds since the epoch of a GitHub timestamp (`2026-12-03T09:00:00Z`, fractional seconds allowed). jq, not
# `date -d`: that is GNU only, and the tests of this script also run on macOS, whose BSD `date` has no `-d`. A
# timestamp jq cannot read fails the scan (set -e), never a silent age of zero.
epoch() {
  jq -rn --arg t "$1" '$t | sub("\\.[0-9]+Z$"; "Z") | fromdateiso8601'
}

# Count of ci.yml runs on a SHA, any event and any status.
runs_on() {
  gh api "repos/$GH_REPO/actions/workflows/ci.yml/runs?head_sha=$1&per_page=1" --jq .total_count
}

# 1. Open PRs. Fork PRs are skipped: their runs wait for approval and also show no run, which is not a lost
# event (and `/ci` refuses a fork).
while IFS=$'\t' read -r number sha updated; do
  # Its own assignment, so `set -e` sees a failed read (inside `$(( ))` the failure only aborts the expression).
  t=$(epoch "$updated")
  age=$(((now - t) / 60))
  [ "$age" -ge "$PR_GRACE_MIN" ] || continue
  [ "$(runs_on "$sha")" = "0" ] || continue
  findings="$findings- PR #$number: head \`$sha\` has no \`ci.yml\` run (idle ${age} min). A repository writer can comment \`/ci\` on it to start one. <!-- ci-sweep:$sha -->"$'\n'
done < <(gh pr list --state open --limit 200 \
  --json number,headRefOid,updatedAt,isCrossRepository \
  --jq '.[] | select(.isCrossRepository | not) | [.number, .headRefOid, .updatedAt] | @tsv')

# 2. Merge-queue groups. Only a group that is its PR's CURRENT queue entry counts; leftover branches from
# merged or re-queued entries are skipped.
owner=${GH_REPO%/*}
repo=${GH_REPO#*/}
while IFS=$'\t' read -r ref sha; do
  name=${ref#refs/heads/gh-readonly-queue/main/}
  number=${name#pr-}
  number=${number%%-*}
  case "$number" in '' | *[!0-9]*) continue ;; esac
  created=$(gh api "repos/$GH_REPO/commits/$sha" --jq .commit.committer.date)
  t=$(epoch "$created")
  age=$(((now - t) / 60))
  [ "$age" -ge "$GROUP_GRACE_MIN" ] || continue
  current=$(gh api graphql -F owner="$owner" -F repo="$repo" -F number="$number" -f query='
    query($owner:String!,$repo:String!,$number:Int!){
      repository(owner:$owner,name:$repo){
        pullRequest(number:$number){ state mergeQueueEntry{ headCommit{ oid } } }
      }
    }' --jq '.data.repository.pullRequest | select(.state == "OPEN") | .mergeQueueEntry.headCommit.oid // empty')
  [ "$current" = "$sha" ] || continue
  [ "$(runs_on "$sha")" = "0" ] || continue
  findings="$findings- Merge queue: PR #$number's group \`$sha\` has no \`ci.yml\` run (queued ${age} min) and blocks every entry behind it. Take #$number out of the queue and add it back to rebuild the groups. <!-- ci-sweep:$sha -->"$'\n'
done < <(gh api "repos/$GH_REPO/git/matching-refs/heads/gh-readonly-queue/main/" \
  --jq '.[] | [.ref, .object.sha] | @tsv')

printf '%s' "$findings"
