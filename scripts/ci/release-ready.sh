#!/usr/bin/env bash
# Whether a release may be cut from SHA (S5.2, D1 of design/tracks/ci-cd-redesign.md):
#
#   - SHA is the tip of `main`;
#   - no stamp pull request is open: the release stamps the same files, so the pull request would
#     conflict, stay open and stop every later stamp;
#   - the newest `ci.yml` push run of SHA passed. A run still going is waited for, and so is one that
#     failed only because GitHub never gave a job a runner, which ci-rerun.yml starts again.
#
#   env: GH_TOKEN GH_REPO SHA [READY_MAX_POLLS=90] [READY_POLL_SECONDS=60]
#
# Exits 0 when it may, and 1 with the reason when it may not. Whatever cannot be read is a refusal.
set -euo pipefail
: "${GH_REPO:?}" "${SHA:?}"
polls="${READY_MAX_POLLS:-90}"
here="$(cd "$(dirname "$0")" && pwd)"

refuse() {
  echo "::error::Not releasing $SHA: $1"
  exit 1
}

while :; do
  tip="$(gh api "repos/$GH_REPO/git/ref/heads/main" --jq .object.sha)" || refuse "main's tip could not be read."
  [ "$tip" = "$SHA" ] || refuse "main has moved on to $tip. Dispatch the release again."

  stamps="$(gh api "repos/$GH_REPO/pulls?state=open&base=main&per_page=100" \
    --jq '[.[] | select(.head.ref | startswith("stamp/")) | "#\(.number)"] | join(", ")')" \
    || refuse "the open pull requests could not be read."
  [ -z "$stamps" ] || refuse "the stamp pull request $stamps is open. Let it merge, or close it, and dispatch the release again."

  run="$(gh api "repos/$GH_REPO/actions/workflows/ci.yml/runs?head_sha=$SHA&event=push&branch=main&per_page=1" \
    --jq '.workflow_runs[0] | select(. != null) | "\(.id) \(.run_attempt) \(.status) \(.conclusion)"')" \
    || refuse "main's CI run could not be read."
  read -r id attempt status conclusion <<< "$run" || true
  if [ -z "${id:-}" ]; then
    state="it has no CI run yet"
  elif [ "$status" != completed ]; then
    state="its CI run $id is $status"
  elif [ "$conclusion" = success ]; then
    echo "main's CI run $id passed on $SHA."
    exit 0
  elif [ "$(RUN_ID="$id" RUN_ATTEMPT="$attempt" RUN_EVENT=push bash "$here/rerun-unallocated.sh" check)" = yes ]; then
    state="a job of its CI run $id never got a runner, and is due another try"
  else
    refuse "its CI run $id ended '$conclusion': https://github.com/$GH_REPO/actions/runs/$id"
  fi

  [ "$polls" -gt 0 ] || refuse "$state. Dispatch the release again once it has passed."
  polls=$((polls - 1))
  echo "Waiting: $state ($polls checks left)."
  sleep "${READY_POLL_SECONDS:-60}"
done
