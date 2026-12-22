#!/usr/bin/env bash
# #5555: re-run a `CI` run on `main` that failed only because GitHub never gave a job a runner.
#
#   rerun-unallocated.sh check   # prints `yes` (a re-run is due) or `no`
#   rerun-unallocated.sh rerun   # the same decision, and re-runs the failed jobs on a `yes`
#
#   env: GH_TOKEN GH_REPO RUN_ID RUN_ATTEMPT RUN_EVENT; the reason goes to stderr
#
# GitHub drops a hosted job it cannot place within 15 minutes ("The job was not acquired by Runner
# of type hosted even after multiple attempts"), and arm64 macOS runners run short for minutes at a
# time. The job ends `cancelled` or `abandoned` with no step run and no runner, `CI green` goes red,
# and the release plan (release-test-plan.sh) then repeats an hour of macOS tests that a second try
# would have cleared. So the second try is made here.
#
# It never hides a failure: a job that ran a single step and did not pass makes the answer `no`,
# as does anything that cannot be read. Two jobs are not counted, because they follow from the others or
# gate nothing: `CI green` and the report-only coverage. A run is tried MAX_ATTEMPTS times in all.
#
# A push run is left alone once `main` has a newer one. The newer run covers this commit's code, and
# the two share a concurrency group that keeps one pending run, so a re-run could cancel it.
set -uo pipefail

mode="${1:?usage: rerun-unallocated.sh check|rerun}"
case "$mode" in check | rerun) ;; *) echo "unknown mode: $mode" >&2; exit 2 ;; esac
: "${GH_REPO:?}" "${RUN_ID:?}" "${RUN_ATTEMPT:?}" "${RUN_EVENT:?}"
[[ "$RUN_ID" =~ ^[0-9]+$ && "$RUN_ATTEMPT" =~ ^[0-9]+$ ]] || { echo "RUN_ID and RUN_ATTEMPT must be numbers" >&2; exit 2; }
max="${MAX_ATTEMPTS:-4}"

no() {
  echo "no re-run: $1" >&2
  echo no
  exit 0
}

case "$RUN_EVENT" in push | schedule) ;; *) no "a $RUN_EVENT run is its author's to re-run" ;; esac
[ "$RUN_ATTEMPT" -lt "$max" ] || no "attempt $RUN_ATTEMPT of $max was the last"

# A job still running has a null conclusion (`nightly-report` asks from inside the run).
verdict="$(gh api "repos/$GH_REPO/actions/runs/$RUN_ID/jobs?per_page=100" --jq '
  [.jobs[]
    | select(.conclusion != null and .conclusion != "success" and .conclusion != "skipped" and .conclusion != "neutral")
    | select(.name != "CI green" and .name != "Coverage (report-only)")
    | {name, dropped: ((.conclusion == "cancelled" or .conclusion == "abandoned")
        and ((.steps // []) | length) == 0 and ((.runner_id // 0) == 0))}]
  | if length == 0 then "none"
    elif all(.dropped) then "dropped: " + (map(.name) | join(", "))
    else "failed: " + (map(select(.dropped | not) | .name) | join(", ")) end')" \
  || no "the run's jobs could not be read"
case "$verdict" in
  "dropped: "*) ;;
  none) no "no job failed" ;;
  *) no "$verdict" ;;
esac

if [ "$RUN_EVENT" = push ]; then
  newest="$(gh api "repos/$GH_REPO/actions/workflows/ci.yml/runs?branch=main&event=push&per_page=1" \
    --jq '.workflow_runs[0].id // empty')" || no "main's newest run could not be read"
  [ "$newest" = "$RUN_ID" ] || no "main has a newer run ($newest), which covers this commit"
fi

echo "re-run due after attempt $RUN_ATTEMPT of $max; never given a runner: ${verdict#dropped: }" >&2
if [ "$mode" = rerun ]; then
  gh api --method POST "repos/$GH_REPO/actions/runs/$RUN_ID/rerun-failed-jobs" > /dev/null || exit 1
fi
echo yes
