#!/usr/bin/env bash
# S3.1 (#4862, design/tracks/ci-cd-redesign.md D2): derive the `Suite record (full)` check
# run from the post-merge run's own jobs.
#
#   suite-record.sh   # env: NEEDS QUEUE_PASSED TEST_LINUX TEST_OTHER [RUN_ID RUN_ATTEMPT SHA]
#                     # prints one JSON object: {conclusion, failing, title, summary}
#
# NEEDS is `toJSON(needs)` of the `suite-record` job (result per job). The record is GREEN
# (`success`) only if `CI green` succeeded AND every leg either succeeded in this run or was
# skipped because the merge queue already passed it on this very commit (the leg's name is in
# `queue_passed`). Everything else is not green: a failed, cancelled or abandoned leg, a leg
# missing from NEEDS, and a leg skipped without queue cover are `failure` (on a push to `main`
# every job is planned, so that cannot be a path filter and means something did not run).
#
# One case is `neutral`, never `success`: a stamp commit whose parent already passed macOS runs
# Linux only (`test-os` skipped with an empty `test_other`; the queue never runs Windows or
# macOS, so this is the parent's cover, not the queue's). The record then says `parent`, and the
# consumer applies D2's stamp-class rule and reads the parent's record instead.
#
# PROFILES. The legs do not all run the same profile: Linux runs `ci` (unit and integration, plus
# the system tier), Windows and macOS run `ci-os` on a push (the `ci` profile minus the
# corpus-wide tsc/node passes, which are OS-independent and run on Linux). Only the nightly runs
# full `ci` off Linux, so `release-test-plan.sh` also requires the latest nightly's leg on that
# OS to pass. A consumer replacing that script with this record (S5.3) must keep the nightly
# condition until the OS tier (D5/D6) makes the record carry full `ci` on every OS.
#
# The record is derived here, from job results, and never from text: a consumer re-derives
# "green" from the run's jobs and trusts the record only on the post-merge `ci.yml` run of
# the SHA (D2), latest attempt.
set -euo pipefail

: "${NEEDS:?NEEDS (toJSON(needs)) is required}"
QUEUE_PASSED="${QUEUE_PASSED:-[]}"
# An empty value (the `changes` job failed, so its outputs are empty strings) is unknown, not
# an empty list: it is never read as cover.
TEST_LINUX="${TEST_LINUX:-null}"
TEST_OTHER="${TEST_OTHER:-null}"

jq -n -c \
  --argjson needs "$NEEDS" \
  --argjson queue "$QUEUE_PASSED" \
  --argjson linux "$TEST_LINUX" \
  --argjson other "$TEST_OTHER" \
  --arg run "${RUN_ID:-}" \
  --arg attempt "${RUN_ATTEMPT:-}" \
  --arg sha "${SHA:-}" '
  # One row per leg: key in `needs`, label, profile, whether the queue covered a skip, and
  # whether a skip is the the parent run covering it (a stamp commit, Windows and macOS legs).
  def legs: [
    {key: "test",        label: "Test suite (ubuntu-latest)",                       profile: "ci",
     covered: ($queue | index("Test suite (ubuntu-latest)") != null)},
    {key: "test-os",     label: "Test suite (windows/macos)",                       profile: "ci-os",
     covered: false, parent: ($other != null and ($other | length) == 0)},
    {key: "test-system", label: "System tests (Linux)",                             profile: "ci",    covered: ($queue | index("System tests (Linux)") != null)},
    {key: "node-floor",  label: "Node floor (oldest supported Node)",               profile: "-",     covered: ($queue | index("Node floor (oldest supported Node)") != null)},
    {key: "msrv",        label: "MSRV (cargo check on declared rust-version)",      profile: "-",     covered: ($queue | index("MSRV (cargo check on declared rust-version)") != null)}
  ];
  def state($leg):
    ($needs[$leg.key].result // "missing") as $r
    | if $r == "success" then "passed"
      elif $r == "skipped" and $leg.covered then "queue"
      elif $r == "skipped" and ($leg.parent // false) then "parent"
      elif $r == "skipped" then "not run"
      else $r end;
  [legs[] | . + {state: state(.)}] as $rows
  | ($needs["ci-green"].result // "missing") as $green
  | ([$rows[] | select(.state != "passed" and .state != "queue" and .state != "parent")] | length) as $bad
  | ([$rows[] | select(.state == "parent")] | length) as $parent
  | (if $bad != 0 or $green != "success" then "failure"
     elif $parent > 0 then "neutral"
     else "success" end) as $c
  | ([$rows[] | select(.state != "passed" and .state != "queue" and .state != "parent") | "\(.label) \(.state)"]
     + (if $green != "success" then ["CI green \($green)"] else [] end) | join(", ")) as $failing
  | {
      conclusion: $c,
      failing: $failing,
      title: (if $c == "success" then "Full suite passed"
              elif $c == "neutral" then "Windows and macOS left to the parent commit"
              else "Full suite did not pass" end),
      summary: (
        "Commit " + $sha + ", run " + $run + ", attempt " + $attempt + ".\n\n"
        + "| Leg | Profile | State |\n|---|---|---|\n"
        + ([$rows[] | "| \(.label) | \(.profile) | \(.state) |"] | join("\n"))
        + "\n| CI green | - | \($green) |\n\n"
        + "OS legs planned for this run: Linux " + ($linux | tostring) + ", other " + ($other | tostring) + ".\n"
        + "`queue` = skipped here because the merge queue passed it on this commit. "
        + "`parent` = a stamp commit whose parent already passed macOS: Windows and macOS were not run here, so the record is neutral and the parent commit record applies (D2).\n"
        + "Profiles differ: Windows and macOS run `ci-os` on a push (the `ci` profile minus the corpus-wide tsc/node passes); only the nightly runs full `ci` off Linux."
      )
    }'
