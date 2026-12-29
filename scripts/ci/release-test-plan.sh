#!/usr/bin/env bash
# #3391: decide which OS legs of release.yml's `test` matrix still need to run.
#
#   release-test-plan.sh   # env: GH_TOKEN REPO SHA EVENT; writes `matrix` to
#                          # $GITHUB_OUTPUT and a note to $GITHUB_STEP_SUMMARY
#
# A release tag must point at a commit already on `main` (release.yml's
# `verify`), so ci.yml has normally run the suite on that exact commit. This
# looks those runs up and drops the legs they already passed. It FAILS CLOSED:
# a leg is dropped only on an explicit `success`; no run, a cancelled or failed
# job, a skipped one or a lookup error all leave the leg in the matrix. A
# manual dispatch always runs every leg.
#
# What counts as "the suite already passed on this OS" (see ci.yml's `test`,
# `test-os` and `test-system`):
#
#   - Linux: `Test suite (ubuntu-latest)` (unit + integration tiers) AND
#     `System tests (Linux)` (the system tier, with workerd required). Together
#     they are the whole `ci` profile the release runs.
#   - Windows and macOS: their own `Test suite (<os>)` leg AND the Linux pair.
#     Off Linux ci.yml runs `ci-os`, the `ci` profile minus the corpus-wide
#     tsc/node passes, which are OS-independent and run on Linux in the system
#     tier. So an OS leg only stands in for the release's leg if Linux passed
#     those too.
#
#     The release used to be (with the nightly) the one gate that ran those
#     tsc/node passes (tsc_verify, behaviour_fixtures, examples,
#     example_tests_behaviour) on Windows and macOS, so a non-Linux leg is
#     dropped only if the LATEST nightly (`schedule` run on main, the full `ci`
#     profile on every OS) also passed its own `Test suite (<os>)` leg. The
#     nightly is not for the tagged commit and may be up to a day old: it
#     guards the OS-specific behaviour of those passes, not this commit's code.
#     No nightly, a failed or in-progress one, or a lookup error keeps the leg.
#
# Which run answers, per job (for the commit's own legs): the commit's `push` run on main, then its
# `merge_group` run (the queue passes the Linux legs and the push run then
# skips them). The first run that has the job decides: a leg that ran and did
# not succeed on the push run is never overridden by the queue's earlier pass.
#
# A queue run is found by `head_sha` and `event=merge_group` alone. Its head
# branch is `gh-readonly-queue/main/pr-N-<sha>`, never `main`, so the `branch=main`
# filter that finds the push run would never match it (#4807).
#
# A job that has not finished (null conclusion: queued or running) is
# `pending`, not a failure. So is a job that is not in the run's job list YET
# while the run itself is still going (`waiting`): ci.yml creates `test-os`
# (the Windows and macOS legs) and `test-system` only once the fast gates have
# passed, and the matrix of `test-os` is not expanded before then, so a push run
# a few minutes old has none of them. A release is usually tagged within minutes
# of the merge, so both are waited for: all sources are asked again every
# PLAN_POLL_SECONDS (default 60), at most PLAN_MAX_POLLS times (default 30)
# across the whole script, so release.yml's `plan` job must allow that long.
#
#   - `pending` (the job is there and running) blocks the later sources: the
#     queue's earlier pass must not stand in for a result that may still fail.
#   - `waiting` (the job is not there yet) does not: the Linux pair, when the
#     queue passed it, is never in the push run at all, and the queue run
#     answers for it at once; only a job no other source has is waited for.
#
# Waiting beats falling through because only the push run has the Windows and
# macOS legs: dropping to the queue run would re-run all of them. If the budget
# runs out the job counts as absent (the next source answers, else the leg
# runs), never as a pass or a failure. A run that does not exist yet is `none`,
# not waited for: a commit whose push run was cancelled before it started
# (status `completed`) would otherwise wait for nothing. The cost of a job that
# never appears in a running run (a leg that run skips) is the whole budget
# before the leg runs, which it would have anyway.

set -uo pipefail

: "${REPO:?}" "${SHA:?}" "${EVENT:?}"
# `macos-latest` names the leg (it is ci.yml's job name, which is how a result is matched);
# release.yml runs it on the Intel runner, so a shortage of arm64 macOS runners cannot hold
# the gate (#4263).
all='["ubuntu-latest","macos-latest","windows-latest"]'

emit() {
  local matrix=$1 note=$2
  echo "Release test plan: $note (run: $matrix)"
  if [ -n "${GITHUB_OUTPUT:-}" ]; then echo "matrix=$matrix" >> "$GITHUB_OUTPUT"; fi
  if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
    printf '### Release test plan\n\n%s\n\nLegs run: `%s`\n' "$note" "$matrix" >> "$GITHUB_STEP_SUMMARY"
  fi
  exit 0
}

if [ "$EVENT" != "push" ]; then
  emit "$all" "not a tag push; every leg runs."
fi

# `ok` when the run's job passed, `ran` when it ran and did not pass, `pending`
# when it has not finished (and nothing yet says it failed), `waiting` when the
# run is still going and the job is not in its job list yet, `none` when the run
# or the job is absent or the lookup failed. A job skipped by the run's own
# gating counts as absent.
job_state() {
  local sha=$1 event=$2 name=$3 branch=""
  # The push run is on `main`; a queue run is on its own `gh-readonly-queue/...`
  # branch, so it is found by SHA and event alone.
  [ "$event" = "push" ] && branch="&branch=main"
  run_state "head_sha=$sha&event=$event$branch" "$name"
}

# As `job_state`, for the newest run matching the query string `$1`.
run_state() {
  local query=$1 name=$2 run run_id status state
  run="$(gh api "repos/$REPO/actions/workflows/ci.yml/runs?$query&per_page=1" \
    --jq '.workflow_runs[0] | select(. != null) | "\(.id) \(.status)"' 2>/dev/null || true)"
  read -r run_id status <<< "$run"
  [ -n "$run_id" ] || { echo none; return; }
  state="$(gh api "repos/$REPO/actions/runs/$run_id/jobs?per_page=100" \
    --jq "[.jobs[] | select(.name == \"$name\" and .conclusion != \"skipped\") | .conclusion]
          | if length == 0 then \"none\"
            elif all(. == \"success\") then \"ok\"
            elif any(. != null and . != \"success\") then \"ran\"
            else \"pending\" end" \
    2>/dev/null || echo none)"
  # A run that is still going has not created every job yet; a completed one
  # (including one cancelled before it started) never will.
  if [ "$state" = none ]; then
    case "$status" in queued | in_progress | waiting | requested | pending) state=waiting ;; esac
  fi
  echo "$state"
}

# A stamp commit changes no code, so its parent's runs may answer for it. The tag of a release that
# release-cut.yml cut is on such a commit, which has no run of its own, and its parent may be the
# stamp batch's: hence two steps back, and no more.
candidates=("$SHA")
last="$SHA" # not `${candidates[-1]}`: the tests run this under macOS's bash 3.2, which has no such index
for _ in 1 2; do
  commit="$(gh api "repos/$REPO/commits/$last" \
    --jq '[(.commit.message | split("\n")[0]), .commit.author.name, (.parents[0].sha // "")] | @tsv' 2>/dev/null || true)"
  IFS=$'\t' read -r subject author parent <<< "$commit" || true
  [[ "${subject:-}" == "chore(stamp):"* ]] && [ "${author:-}" = "bynk-stamp[bot]" ] && [ -n "${parent:-}" ] || break
  candidates+=("$parent")
  last="$parent"
done

polls_left="${PLAN_MAX_POLLS:-30}"
poll_seconds="${PLAN_POLL_SECONDS:-60}"

green() {
  local name=$1 sha event state waiting
  while :; do
    waiting=0
    for sha in "${candidates[@]}"; do
      for event in push merge_group; do
        state="$(job_state "$sha" "$event" "$name")"
        case "$state" in
          ok) return 0 ;;
          ran) return 1 ;;
          # The job is there and running: wait before any later source speaks.
          pending)
            waiting=1
            [ "$polls_left" -gt 0 ] && break 2
            ;;
          # Not there yet: a later source may still answer for it.
          waiting) waiting=1 ;;
        esac
      done
    done
    { [ "$waiting" = 1 ] && [ "$polls_left" -gt 0 ]; } || return 1
    polls_left=$((polls_left - 1))
    echo "release test plan: '$name' is still running on $SHA; waiting ($polls_left polls left)" >&2
    sleep "$poll_seconds"
  done
}

linux_ok=0
if green "Test suite (ubuntu-latest)" && green "System tests (Linux)"; then linux_ok=1; fi

run='[]'
for os in ubuntu-latest macos-latest windows-latest; do
  ok=0
  if [ "$linux_ok" = "1" ]; then
    if [ "$os" = "ubuntu-latest" ]; then
      ok=1
    # The nightly first: one cheap lookup that never waits, and a leg it does not
    # clear runs whatever the commit's own run says, so it is not worth waiting for.
    elif [ "$(run_state "event=schedule&branch=main" "Test suite ($os)")" = "ok" ] \
      && green "Test suite ($os)"; then
      ok=1
    fi
  fi
  if [ "$ok" = "0" ]; then run="$(jq -c --arg os "$os" '. + [$os]' <<< "$run")"; fi
done

if [ "$run" = "[]" ]; then
  emit "$run" "every leg already passed on $SHA in ci.yml; the suite is not re-run."
elif [ "$run" = "$all" ]; then
  emit "$run" "no complete green ci.yml run found for $SHA; every leg runs."
else
  emit "$run" "the other legs already passed on $SHA in ci.yml."
fi
