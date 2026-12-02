#!/usr/bin/env bash
# S3.1 (#4862, design/tracks/ci-cd-redesign.md D2): derive the `Suite record (full)` check
# run from the post-merge run's own jobs.
#
#   suite-record.sh   # env: NEEDS QUEUE_PASSED TEST_LINUX TEST_OTHER [RUN_ID RUN_ATTEMPT SHA]
#                     # prints one JSON object: {conclusion, title, summary}
#
# NEEDS is `toJSON(needs)` of the `suite-record` job (result per job). The record is GREEN
# (`success`) only if `CI green` succeeded AND every leg of the full suite either succeeded
# in this run or was skipped because the merge queue already passed it on this very commit
# (`queue_passed`, or an empty OS list for `test` and `test-os`). Everything else is red:
# a failed, cancelled or abandoned leg, a leg missing from NEEDS, and a leg skipped
# without queue cover (on a push to `main` every job is planned, so that cannot be a path
# filter and means something did not run). The summary says which legs ran and how.
#
# The record is derived here, from job results, and never from text: a consumer re-derives
# "green" from the run's jobs and trusts the record only on the post-merge `ci.yml` run of
# the SHA (D2), latest attempt.
set -euo pipefail

: "${NEEDS:?NEEDS (toJSON(needs)) is required}"
QUEUE_PASSED="${QUEUE_PASSED:-[]}"
TEST_LINUX="${TEST_LINUX:-[]}"
TEST_OTHER="${TEST_OTHER:-[]}"

jq -n -c \
  --argjson needs "$NEEDS" \
  --argjson queue "$QUEUE_PASSED" \
  --argjson linux "$TEST_LINUX" \
  --argjson other "$TEST_OTHER" \
  --arg run "${RUN_ID:-}" \
  --arg attempt "${RUN_ATTEMPT:-}" \
  --arg sha "${SHA:-}" '
  # One row per leg: key in `needs`, label, and whether the queue covered a skip.
  def legs: [
    {key: "test",        label: "Test suite (ubuntu-latest)",                       covered: ($linux | length == 0)},
    {key: "test-os",     label: "Test suite (windows/macos)",                       covered: ($other | length == 0)},
    {key: "test-system", label: "System tests (Linux)",                             covered: ($queue | index("System tests (Linux)") != null)},
    {key: "node-floor",  label: "Node floor (oldest supported Node)",               covered: ($queue | index("Node floor (oldest supported Node)") != null)},
    {key: "msrv",        label: "MSRV (cargo check on declared rust-version)",      covered: ($queue | index("MSRV (cargo check on declared rust-version)") != null)}
  ];
  def state($leg):
    ($needs[$leg.key].result // "missing") as $r
    | if $r == "success" then "passed"
      elif $r == "skipped" and $leg.covered then "queue"
      elif $r == "skipped" then "not run"
      else $r end;
  [legs[] | . + {state: state(.)}] as $rows
  | ($needs["ci-green"].result // "missing") as $green
  | ([$rows[] | select(.state != "passed" and .state != "queue")] | length) as $bad
  | (if $bad == 0 and $green == "success" then "success" else "failure" end) as $c
  | {
      conclusion: $c,
      title: (if $c == "success" then "Full suite passed" else "Full suite did not pass" end),
      summary: (
        "Profile: full. Commit " + $sha + ", run " + $run + ", attempt " + $attempt + ".\n\n"
        + "| Leg | State |\n|---|---|\n"
        + ([$rows[] | "| \(.label) | \(.state) |"] | join("\n"))
        + "\n| CI green | \($green) |\n\n"
        + "OS legs planned for this run: Linux " + ($linux | tostring) + ", other " + ($other | tostring) + " (an empty list means the merge queue passed that leg on this commit).\n"
        + "`queue` = skipped here because the merge queue passed it on this commit."
      )
    }'
