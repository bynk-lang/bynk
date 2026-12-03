#!/usr/bin/env bash
# The CI metrics collector (CI/CD redesign D11, slice S0.1, #4826).
# See design/tracks/ci-cd-redesign.md, D11, and .github/workflows/ci-metrics.yml.
#
#   ci-metrics.sh row <run-id>        print one CI run's row (JSON) on stdout; read-only
#   ci-metrics.sh publish <row.json>  add runs/<run-id>.json to the orphan `ci-metrics` branch
#   ci-metrics.sh replay [N]          rows of the last N completed CI runs (default 20); read-only
#   ci-metrics.sh audit               recompute the run-level figures of the 1 December audit; read-only
#   ci-metrics.sh digest [DAYS]       a Markdown digest of the rows of the last DAYS days (default 7), from
#                                     the checkout of the ci-metrics branch in METRICS_DIR; read-only
#   ci-metrics.sh flaky-over [DAYS] [N]
#                                     how many tests retried more than N times in the last DAYS days
#                                     (defaults 7 and 3), from the same rows
#   ci-metrics.sh flaky-check <run-id>
#                                     compare a run's FLAKY tests in its recorded row (METRICS_DIR, else one
#                                     built now) with `grep FLAKY` of its test jobs' logs; exits 1 when they
#                                     differ; read-only
#
# Environment: GH_REPO (owner/name) always; GH_TOKEN for `gh`; for `publish` also GITHUB_SERVER_URL.
# AUDIT_FROM / AUDIT_TO (dates) and AUDIT_ROWS (a file that caches the fetched rows) tune `audit`.
# METRICS_DIR (a checkout of the ci-metrics branch) and NOW (epoch seconds, for tests) are for `digest`.
# METRICS_BRANCH (default ci-metrics) and METRICS_REMOTE (a git URL, for tests) override the target.
#
# What a row holds. Run level: id, attempt, event, conclusion, branch, SHA, the three timestamps and
# `duration_s` (run_started_at to updated_at, as the audit measures it). Job level: each job's
# conclusion, OS, `queue_s` (created_at to started_at, as the audit measures it) and `duration_s`,
# with the runner seconds summed by OS. Merge queue: the pull request of a queue run, and for a failed
# run the failing jobs (an ejection). Push to main: the merged pull request's opened/ready/merged times
# and `time_to_merge_s` (ready_for_review, else opened, to merged). Tests: the nextest JUnit artifacts
# the test jobs upload, counted for `<flakyFailure>` (FLAKY: a test that failed and then passed on its
# retry) and for failed tests, where the artifacts are still kept.
#
# Trust. A workflow_run job holds a write token and the triggering run may be a fork's, so everything
# read from the API or from an artifact is DATA: it reaches jq through `--arg`/`--argjson` or stdin and
# is never interpolated into a shell command, and nothing from the triggering run is checked out or
# executed. The XML is scanned with grep, never parsed, and capped in size; a fork's artifacts are not
# downloaded at all.
set -euo pipefail
# Command substitutions (merge_of, pr_of, junit_of) must fail on an API error too, not carry on with
# partial data: a red job is better than a row that is quietly wrong. `inherit_errexit` (bash 4.4 and
# later) gives a substitution's shell the errexit option. macOS ships bash 3.2, which has no such option
# (`shopt: inherit_errexit: invalid shell option name` stopped every run there), so it is only asked for
# where it exists, and the substitutions that run several commands go through `strict`, which turns
# errexit on inside them whichever bash this is.
shopt -s inherit_errexit 2>/dev/null || true
strict() { set -e; "$@"; }

# Day arithmetic for `audit`: GNU date takes -d, BSD date (macOS) takes -j -f (a day at 00:00:00 UTC; the input format is spelled out, as BSD strptime may not take %F or %T).
if date -u -d 1970-01-02 +%s >/dev/null 2>&1; then
  day_epoch() { date -u -d "$1" +%s; }
  day_after() { date -u -d "$1 + 1 day" +%F; }
else
  day_epoch() { date -u -j -f '%Y-%m-%d %H:%M:%S' "$1 00:00:00" +%s; }
  day_after() { date -u -j -v+1d -f '%Y-%m-%d %H:%M:%S' "$1 00:00:00" +%F; }
fi

repo=${GH_REPO:?GH_REPO (owner/name) is required}
branch=${METRICS_BRANCH:-ci-metrics}
MAX_XML_BYTES=${MAX_XML_BYTES:-52428800}
MAX_LISTED=100

# Shared by `row`, `replay` and `audit`, so the three cannot disagree about a duration.
JQ_LIB='
def secs($a; $b):
  if $a == null or $b == null then null
  else (($b | fromdateiso8601) - ($a | fromdateiso8601)) end;
def run_fields:
  { schema: 1,
    run_id: .id,
    run_attempt: .run_attempt,
    event: .event,
    conclusion: .conclusion,
    head_branch: .head_branch,
    head_sha: .head_sha,
    fork: ((.head_repository.full_name // "") != (.repository.full_name // "")),
    created_at: .created_at,
    run_started_at: .run_started_at,
    updated_at: .updated_at,
    duration_s: secs(.run_started_at; .updated_at) };
def os_of:
  ((.labels // []) | map(ascii_downcase)) as $l
  | if ($l | any(test("windows"))) then "windows"
    elif ($l | any(test("macos"))) then "macos"
    elif ($l | any(test("ubuntu|linux"))) then "linux"
    else "other" end;
def job_fields:
  { name: .name,
    conclusion: .conclusion,
    os: os_of,
    queue_s: secs(.created_at; .started_at),
    duration_s: secs(.started_at; .completed_at) };
'

# The OS tier beside the full suite on one OS leg (S2.3, #4899; D5 of the track): `$full` is the leg's
# `ci-os` JUnit counts, `$tier` the `ci-os-tier` run's. Which tests the full run failed that the tier
# does not even contain (`full_failed_outside_tier`) is what the two weeks of comparisons look for: a
# test the tier would have missed is a tagging gap, to be moved into it or tagged. `gap` is the
# sharp form: the full suite failed, only outside the tier, and the tier passed.
OS_TIER_LIB='
def os_tier_of($full; $tier; $cap):
  ($full.failed | map(select(. as $t | ($tier.names | index($t)) == null))) as $outside
  | ($full.failed | map(select(. as $t | ($tier.names | index($t)) != null and ($tier.failed | index($t)) == null))) as $inside_passed
  | { tier_tests: $tier.testcases,
      tier_failed: ($tier.failed | .[:$cap]),
      tier_failed_count: ($tier.failed | length),
      full_tests: $full.testcases,
      full_failed: ($full.failed | .[:$cap]),
      full_failed_count: ($full.failed | length),
      tier_passed: ($tier.failed | length == 0),
      full_passed: ($full.failed | length == 0),
      full_failed_outside_tier: ($outside | .[:$cap]),
      full_failed_outside_tier_count: ($outside | length),
      full_failed_in_tier_but_passed_there: ($inside_passed | .[:$cap]),
      full_failed_in_tier_but_passed_there_count: ($inside_passed | length),
      gap: (($tier.failed | length == 0) and ($outside | length > 0)) };
'

die() { echo "ci-metrics: $*" >&2; exit 1; }
check_id() { case $1 in '' | *[!0-9]*) die "not a run id: '$1'" ;; esac; }

# Count nextest JUnit events on stdin. Prints {testcases,names:[test],flaky:[{test,tries}],failed:[test]}.
junit_counts() {
  head -c "$MAX_XML_BYTES" \
    | grep -oE '<testcase [^>]*>|<flakyFailure|<flakyError|<failure|<error|</testcase>' \
    | awk '
        function attr(s, k,   t) {
          if (index(s, " " k "=\"") == 0) return ""
          t = s; sub(".* " k "=\"", "", t); sub("\".*", "", t); return t
        }
        /^<testcase / { c = attr($0, "classname"); n = attr($0, "name"); cur = (c == "" ? n : c " " n); print "T\t" cur; next }
        /^<\/testcase>/ { cur = ""; next }
        /^<flaky(Failure|Error)/ { if (cur != "") print "F\t" cur; next }
        /^<(failure|error)/ { if (cur != "") print "X\t" cur; next }
      ' \
    | jq -R -s '
        split("\n") | map(select(length > 0) | split("\t") | {k: .[0], t: .[1]}) as $e
        | { testcases: ($e | map(select(.k == "T")) | length),
            names: ($e | map(select(.k == "T") | .t) | unique),
            flaky: ($e | map(select(.k == "F")) | group_by(.t) | map({test: .[0].t, tries: length})),
            failed: ($e | map(select(.k == "X") | .t) | unique) }' \
    || true
}

# The pull request a run belongs to, by event. Prints a number or nothing.
pr_of() {
  local run=$1 event branch_name number
  event=$(jq -r '.event' <<<"$run")
  branch_name=$(jq -r '.head_branch // ""' <<<"$run")
  case $event in
    merge_group)
      if [[ $branch_name =~ ^gh-readonly-queue/[^/]+/pr-([0-9]+)- ]]; then
        printf '%s' "${BASH_REMATCH[1]}"
      fi
      ;;
    pull_request)
      number=$(jq -r '.pull_requests[0].number // empty' <<<"$run")
      if [ -z "$number" ]; then
        # The run's own list is empty once the head moved on; the commit still knows its pull request.
        number=$(gh api "repos/$repo/commits/$(jq -r '.head_sha' <<<"$run")/pulls" 2>/dev/null \
          | jq -r '.[0].number // empty' || true)
      fi
      case $number in '' | *[!0-9]*) ;; *) printf '%s' "$number" ;; esac
      ;;
  esac
}

# For a push to main: the merged pull request and its times. Prints a JSON object or null.
merge_of() {
  local run=$1 sha number pr events ready
  sha=$(jq -r '.head_sha' <<<"$run")
  number=$(gh api "repos/$repo/commits/$sha/pulls" 2>/dev/null \
    | jq -r '[.[] | select(.merged_at != null)][0].number // empty' || true)
  case $number in '' | *[!0-9]*) echo null; return ;; esac
  pr=$(gh api "repos/$repo/pulls/$number")
  events=$(gh api --paginate "repos/$repo/issues/$number/events?per_page=100" | jq -s '[.[][]]')
  jq -n --argjson pr "$pr" --argjson events "$events" "$JQ_LIB"'
    ([$events[] | select(.event == "ready_for_review") | .created_at] | sort | last) as $ready
    | { number: $pr.number,
        opened_at: $pr.created_at,
        ready_at: $ready,
        merged_at: $pr.merged_at,
        time_to_merge_s: secs($ready // $pr.created_at; $pr.merged_at) }'
}

# The nextest JUnit artifacts of a run, scanned. Prints a JSON object. A fork's run is not read.
junit_of() {
  local id=$1 fork=$2 listing names tmp name aid counts tier unreadable
  if [ "$fork" = true ]; then
    echo '{"available":false,"reason":"fork"}'
    return
  fi
  if ! listing=$(gh api "repos/$repo/actions/runs/$id/artifacts?per_page=100" 2>/dev/null); then
    echo '{"available":false,"reason":"listing failed"}'
    return
  fi
  names=$(jq -r '.artifacts[] | select((.name | startswith("nextest-junit-")) and (.expired | not)) | [.id, .name] | @tsv' <<<"$listing")
  if [ -z "$names" ]; then
    echo '{"available":false,"reason":"no artifacts"}'
    return
  fi
  tmp=$(mktemp -d)
  : >"$tmp/counts.jsonl"
  : >"$tmp/unreadable.txt"
  while IFS=$'\t' read -r aid name; do
    check_id "$aid"
    counts=""
    if gh api "repos/$repo/actions/artifacts/$aid/zip" >"$tmp/a.zip" 2>/dev/null; then
      # The `ci-os-tier` JUnit (S2.3) holds tests the full run's JUnit also holds, so it stays out of the
      # totals (it would count them twice) and is read on its own, for the comparison.
      counts=$(unzip -p "$tmp/a.zip" '*.xml' -x '*ci-os-tier*' 2>/dev/null | junit_counts \
        | jq -c --arg a "$name" 'select(.testcases > 0) | . + {artifact: $a}' || true)
      tier=$(unzip -p "$tmp/a.zip" '*ci-os-tier/junit.xml' 2>/dev/null | junit_counts \
        | jq -c 'select(.testcases > 0)' || true)
      if [ -n "$counts" ] && [ -n "$tier" ]; then
        counts=$(jq -c --argjson tier "$tier" --argjson cap "$MAX_LISTED" "$OS_TIER_LIB"'
          . + {os_tier: os_tier_of(.; $tier; $cap)}' <<<"$counts")
      fi
    fi
    # An artifact that could not be read is named, so a partial read cannot pass for a complete one.
    if [ -n "$counts" ]; then printf '%s\n' "$counts" >>"$tmp/counts.jsonl"; else printf '%s\n' "$name" >>"$tmp/unreadable.txt"; fi
  done <<<"$names"
  unreadable=$(jq -R -s -c 'split("\n") | map(select(length > 0))' "$tmp/unreadable.txt")
  if [ -s "$tmp/counts.jsonl" ]; then
    jq -s --argjson cap "$MAX_LISTED" --argjson unreadable "$unreadable" '
      { available: true,
        artifacts: map(.artifact),
        unreadable: $unreadable,
        testcases: (map(.testcases) | add),
        flaky_tests: (map(.flaky | length) | add),
        flaky: ([.[] | .artifact as $a | .flaky[] | {test, artifact: $a, tries}] | .[:$cap]),
        failed_tests: (map(.failed | length) | add),
        failed: ([.[] | .artifact as $a | .failed[] | {test: ., artifact: $a}] | .[:$cap]),
        os_tier: ([.[] | select(.os_tier) | {artifact} + .os_tier]) }' \
      "$tmp/counts.jsonl"
  else
    jq -n -c --argjson unreadable "$unreadable" '{available: false, reason: "unreadable", unreadable: $unreadable}'
  fi
  rm -rf "$tmp"
}

row() {
  local id=$1 run jobs pr_number pr merge junit fork
  check_id "$id"
  run=$(gh api "repos/$repo/actions/runs/$id")
  jobs=$(gh api --paginate "repos/$repo/actions/runs/$id/jobs?per_page=100" | jq -s '[.[].jobs[]]')
  fork=$(jq -r '((.head_repository.full_name // "") != (.repository.full_name // ""))' <<<"$run")
  pr_number=$(strict pr_of "$run")
  pr=null
  [ -n "$pr_number" ] && pr=$pr_number
  merge=null
  if [ "$(jq -r '.event + " " + (.head_branch // "")' <<<"$run")" = "push main" ] && [ "$fork" = false ]; then
    merge=$(strict merge_of "$run")
  fi
  junit=$(strict junit_of "$id" "$fork")
  jq -n --argjson run "$run" --argjson jobs "$jobs" --argjson pr "$pr" \
    --argjson merge "$merge" --argjson junit "$junit" "$JQ_LIB"'
    ($jobs | map(job_fields)) as $j
    | ($run | run_fields)
    + { pr: $pr,
        jobs: $j,
        failed_jobs: ($j | map(select(.conclusion == "failure" or .conclusion == "timed_out") | .name)),
        runner_s: ($j | map(select(.conclusion != "skipped" and .duration_s != null))
                   | group_by(.os) | map({key: .[0].os, value: (map([.duration_s, 0] | max) | add)}) | from_entries),
        ejection: ($run.event == "merge_group" and $run.conclusion == "failure"),
        merge: $merge,
        junit: $junit }'
}

publish() {
  local file=$1 id remote work attempt=0 conclusion event message
  [ -f "$file" ] || die "no such row file: $file"
  id=$(jq -er '.run_id | tostring' "$file")
  check_id "$id"
  event=$(jq -r '.event | gsub("[^a-z_]"; "")' "$file")
  conclusion=$(jq -r '(.conclusion // "none") | gsub("[^a-z_]"; "")' "$file")
  message="ci-metrics: run $id ($event, $conclusion)"
  if [ -n "${METRICS_REMOTE:-}" ]; then
    remote=$METRICS_REMOTE
  else
    : "${GH_TOKEN:?GH_TOKEN is required to publish}"
    : "${GITHUB_SERVER_URL:?GITHUB_SERVER_URL is required to publish}"
    # One-shot URL: the token is never written to .git/config.
    remote="https://x-access-token:${GH_TOKEN}@${GITHUB_SERVER_URL#https://}/${repo}.git"
  fi
  work=$(mktemp -d)
  trap 'rm -rf "$work"' RETURN

  # Several CI runs finish within seconds of each other, so a push can lose the race. Start from the
  # branch's current tip each time and try again; never force. A concurrency group would not do:
  # it drops all but one pending writer.
  while :; do
    attempt=$((attempt + 1))
    rm -rf "$work/w"
    git init -q "$work/w"
    # Bash ignores `set -e` in any command whose status is tested (an `&&`, an `if`), so every step of
    # this subshell is checked by hand: a failed commit must not fall through to a push of the old tip.
    (
      cd "$work/w" || exit 1
      git config user.name "github-actions[bot]" || exit 1
      git config user.email "41898282+github-actions[bot]@users.noreply.github.com" || exit 1
      rc=0
      git ls-remote --exit-code --heads "$remote" "refs/heads/$branch" >/dev/null 2>&1 || rc=$?
      case $rc in
        0)
          git fetch -q --depth 1 "$remote" "refs/heads/$branch" || exit 1
          git checkout -q -B "$branch" FETCH_HEAD || exit 1
          ;;
        2)
          # First run: the orphan branch is born here, with a README saying what it is.
          git checkout -q --orphan "$branch" || exit 1
          cat >README.md <<'README' || exit 1
# ci-metrics

Data branch written by `.github/workflows/ci-metrics.yml` (design/tracks/ci-cd-redesign.md, D11).
One file per completed `CI` run: `runs/<run-id>.json`. Do not edit by hand; a re-run of a run
replaces its file. This branch has no common history with `main` on purpose.
README
          git add README.md || exit 1
          ;;
        *) echo "ci-metrics: could not list $branch (git exited $rc)" >&2; exit 1 ;;
      esac
      mkdir -p runs && cp "$file" "runs/$id.json" && git add "runs/$id.json" || exit 1
      # Recording the same row again has nothing to commit and nothing to push.
      if git diff --cached --quiet; then exit 0; fi
      git commit -q -m "$message" || exit 1
      git push -q "$remote" "HEAD:refs/heads/$branch"
    ) && return 0
    [ "$attempt" -lt "${METRICS_ATTEMPTS:-8}" ] || die "could not push to $branch after $attempt attempts"
    sleep $(((RANDOM % 4) + attempt))
  done
}

# Align tab-separated columns when `column` is there, else leave them tabbed.
align() { if command -v column >/dev/null 2>&1; then column -t -s $'\t'; else cat; fi; }

# A table of rows, one line each.
table() {
  jq -r -s '
    (["run", "event", "conclusion", "min", "jobs", "queue_max_s", "failed_jobs", "flaky", "pr", "ttm_min"] | @tsv),
    (.[] | [ .run_id, .event, .conclusion,
             ((.duration_s // 0) / 60 * 10 | round / 10),
             (.jobs | length),
             ([.jobs[].queue_s // 0] | max // 0),
             (.failed_jobs | length),
             (if .junit.available then .junit.flaky_tests else "n/a" end),
             (.pr // .merge.number // "-"),
             (if .merge.time_to_merge_s then (.merge.time_to_merge_s / 60 | round) else "-" end) ] | @tsv)' \
    | align
}

replay() {
  local n=${1:-20} ids id
  case $n in '' | *[!0-9]*) die "N must be a number" ;; esac
  ids=$(gh api "repos/$repo/actions/workflows/ci.yml/runs?status=completed&per_page=$n" | jq -r '.workflow_runs[].id')
  for id in $ids; do row "$id"; done | tee "${REPLAY_OUT:-/dev/null}" | table
}

# The audit's run-level figures (design/reviews/2026-12-01-ci-cd-audit.md, 3.1 and 3.2), by event and
# conclusion: runs, and the median of `duration_s` in minutes. `audit` fetches the audit's window
# the way the audit did (daily windows of created, split when a day passes the API's 1,000-result cap),
# builds every run's fields with the SAME `run_fields` the collector uses, and compares.
AUDIT_FROM=${AUDIT_FROM:-2026-11-10}
AUDIT_TO=${AUDIT_TO:-2026-12-01}
AUDIT_EXPECTED='
pull_request success 1650 22.2
pull_request failure 175 17.8
pull_request cancelled 1098 8.8
merge_group success 1255 9.7
merge_group failure 81 10.7
push success 804 24.8
push failure 46 25.9
push cancelled 580 3.2
schedule success 13 25.8
schedule failure 8 28.2
'

audit_window() {
  local from=$1 to=$2 total
  total=$(gh api "repos/$repo/actions/workflows/ci.yml/runs?created=$from..$to&per_page=1" | jq -r .total_count)
  if [ "$total" -gt 1000 ]; then
    [ "${#from}" -lt 12 ] || die "more than 1,000 runs in one 4-hour window"
    for h in 00 04 08 12 16 20; do
      audit_window "${from}T${h}:00:00Z" "${from}T$(printf '%02d' $((10#$h + 3))):59:59Z"
    done
    return
  fi
  gh api --paginate "repos/$repo/actions/workflows/ci.yml/runs?created=$from..$to&per_page=100" \
    | jq -c "$JQ_LIB"'.workflow_runs[] | run_fields'
}

audit() {
  local d out
  out=$(mktemp)
  if [ -n "${AUDIT_ROWS:-}" ] && [ -s "$AUDIT_ROWS" ]; then
    # A previous run's fetched rows (the fetch takes minutes): compare again without it.
    cp "$AUDIT_ROWS" "$out"
  else
    d=$AUDIT_FROM
    while [ "$(day_epoch "$d")" -le "$(day_epoch "$AUDIT_TO")" ]; do
      audit_window "$d" "$d" >>"$out"
      d=$(day_after "$d")
    done
    [ -z "${AUDIT_ROWS:-}" ] || cp "$out" "$AUDIT_ROWS"
  fi
  # BSD `wc -l` (macOS) pads the count with spaces, which `tr` removes.
  echo "CI runs created $AUDIT_FROM to $AUDIT_TO: $(wc -l <"$out" | tr -d ' ') (the audit counted 5,716)"
  jq -r -s --arg expected "$AUDIT_EXPECTED" '
    # The audit used the element at index floor(n / 2) of the sorted durations, so an even
    # count takes the upper of the two middle values (it reads 28.2, not 25.5, for the eight failed
    # scheduled runs).
    def median: sort | if length == 0 then null else .[length / 2 | floor] end;
    (reduce ($expected | split("\n")[] | select(length > 0) | split(" ")) as $e ({};
       .[$e[0] + " " + $e[1]] = {runs: ($e[2] | tonumber), median: ($e[3] | tonumber)})) as $exp
    | ([.[] | select(.duration_s != null)] | group_by(.event + " " + .conclusion)
       | map({key: (.[0].event + " " + .[0].conclusion), runs: length,
              median: ((map(.duration_s) | median) / 60 * 10 | round / 10)})) as $got
    | (["event conclusion", "runs", "audit", "diff", "median_min", "audit", "diff"] | @tsv),
      ($exp | to_entries[] | .key as $k | .value as $v
        | ($got | map(select(.key == $k))[0] // {runs: 0, median: null}) as $g
        | [$k, $g.runs, $v.runs, ($g.runs - $v.runs), ($g.median // "-"), $v.median,
           (if $g.median == null then "-" else (($g.median - $v.median) * 10 | round / 10) end)] | @tsv)' "$out" \
    | align
  rm -f "$out"
}

# ---- The digest (S0.5) ----------------------------------------------------------------------------

# The rows of the last $1 days (by the run's `created_at`), as one JSON array.
rows_since() {
  local days=$1 now=${NOW:-$(date -u +%s)}
  case $days in '' | *[!0-9]*) die "DAYS must be a number" ;; esac
  [ -d "${METRICS_DIR:-}/runs" ] || die "METRICS_DIR must be a checkout of the $branch branch (no runs/ in '${METRICS_DIR:-}')"
  find "$METRICS_DIR/runs" -name '*.json' -exec cat {} + \
    | jq -s --argjson since "$((now - days * 86400))" "$JQ_LIB"'
        [.[] | select(.created_at != null and (.created_at | fromdateiso8601) >= $since)]'
}

# FLAKY per test over rows on stdin (an array): the runs it retried in and its retries, most first.
# A row whose artifacts could not be read has no test results and counts for nothing here.
FLAKY_BY_TEST='
  [ .[] | select(.junit.available == true) | .run_id as $r
    | .junit.flaky[]? | {test, artifact, tries, run: $r} ]
  | group_by(.test)
  | map({ test: .[0].test,
          runs: (map(.run) | unique | length),
          retries: (map(.tries) | add),
          where: (map(.artifact) | unique | map(sub("^nextest-junit-"; "")) | join(", ")) })
  | sort_by(-.retries, .test)'

digest() {
  local days=${1:-7} rows
  rows=$(strict rows_since "$days")
  jq -r --argjson days "$days" "$JQ_LIB"'
    def median: sort | if length == 0 then null else .[length / 2 | floor] end;
    def min1: if . == null then "-" else ((. / 60 * 10 | round) / 10 | tostring) end;
    def pct($a; $b): if $b == 0 then "-" else ((100 * $a / $b * 10 | round) / 10 | tostring) + " %" end;
    . as $rows
    | ($rows | length) as $n
    | ($rows | map(select(.junit.available == true)) | length) as $with_tests
    | ($rows | map(select(.event == "merge_group")) ) as $queue
    | ($rows | map(select(.merge != null and .merge.time_to_merge_s != null) | .merge.time_to_merge_s)) as $ttm
    | ('"$FLAKY_BY_TEST"') as $flaky
    | "## CI metrics, last \($days) days\n",
      (if $n == 0 then "No `CI` run was recorded in this window." else
        "\($n) runs of `CI`, \($with_tests) with test results (the nextest JUnit artifacts), from `\($rows | map(.created_at) | min)` to `\($rows | map(.created_at) | max)`.\n",
        "| Event | Runs | Success | Failure | Cancelled | Median min |\n|---|---|---|---|---|---|",
        ($rows | group_by(.event) | map(
          . as $g | "| `\($g[0].event)` | \($g | length) | \($g | map(select(.conclusion == "success")) | length) | \($g | map(select(.conclusion == "failure")) | length) | \($g | map(select(.conclusion == "cancelled")) | length) | \($g | map(.duration_s | select(. != null)) | median | min1) |") | .[]),
        "",
        "**Queue ejections:** \($queue | map(select(.ejection)) | length) of \($queue | length) merge-queue runs (\(pct($queue | map(select(.ejection)) | length; $queue | length)))."
          + (if ($queue | map(select(.ejection)) | length) > 0 then " Failing jobs: " + ($queue | map(select(.ejection) | .failed_jobs[]) | group_by(.) | map("`\(.[0])` ×\(length)") | join(", ")) + "." else "" end),
        "",
        "**Time to merge** (ready or opened, to merged): " + (if ($ttm | length) == 0 then "no merged pull request in this window." else "median \($ttm | median | min1) min over \($ttm | length) pull requests, longest \($ttm | max | min1) min." end),
        "",
        "**Retried tests (FLAKY):** " + (if $with_tests == 0 then "no run with test results in this window." else "\($flaky | length) tests retried, \($flaky | map(.retries) | add // 0) retries in all, over \($with_tests) runs with results." end),
        (if ($flaky | length) > 0 then
          "", "| Test | Runs it retried in | Retries | Where |", "|---|---|---|---|",
          ($flaky[:20] | map("| `\(.test)` | \(.runs) | \(.retries) | \(.where) |") | .[]),
          (if ($flaky | length) > 20 then "\n…and \(($flaky | length) - 20) more." else empty end)
        else empty end),
        (($rows | map(select(.junit.available == false and .junit.reason == "unreadable")) | length) as $u
          | if $u > 0 then "\n\($u) run(s) had artifacts that could not be read; their tests are not counted above." else empty end)
      end)' <<<"$rows"
}

flaky_over() {
  local days=${1:-7} max=${2:-3}
  case $max in '' | *[!0-9]*) die "N must be a number" ;; esac
  rows_since "$days" | jq --argjson max "$max" '('"$FLAKY_BY_TEST"') | map(select(.retries > $max)) | length'
}

# A run's FLAKY count in its row against `grep FLAKY` of its test jobs' logs. The row counts a test once
# however many tries failed; the log prints one FLAKY line per flaky test per job, so the two are
# compared as sets of test names.
flaky_check() {
  local id=$1 rowjson jobs j logs=""
  check_id "$id"
  # The row the collector recorded, when there is a checkout of the branch (METRICS_DIR); else one built now.
  if [ -n "${METRICS_DIR:-}" ] && [ -f "$METRICS_DIR/runs/$id.json" ]; then
    rowjson=$(cat "$METRICS_DIR/runs/$id.json")
  else
    rowjson=$(strict row "$id")
  fi
  jobs=$(gh api --paginate "repos/$repo/actions/runs/$id/jobs?per_page=100" \
    | jq -r -s '.[].jobs[] | select((.name | test("^(Test suite|System tests)")) and (.conclusion == "success" or .conclusion == "failure")) | .id')
  for j in $jobs; do
    check_id "$j"
    logs+=$(gh api "repos/$repo/actions/jobs/$j/logs" | tr -d '\r' | sed "s/$(printf '\033')\[[0-9;]*m//g" | grep -E 'FLAKY +[0-9]+/[0-9]+ ' || true)
    logs+=$'\n'
  done
  # `FLAKY 2/2 [   0.5s] (  3/10) bynk job::tests::x` -> `bynk job::tests::x`
  local from_log from_row
  from_log=$(printf '%s' "$logs" | sed -E 's/^.*FLAKY +[0-9]+\/[0-9]+ +\[[^]]*\] +(\( *[0-9]+\/[0-9]+\) +)?//' | sed '/^$/d' | sort -u)
  from_row=$(jq -r '.junit.flaky[]?.test' <<<"$rowjson" | sort -u)
  local n_log n_row
  n_log=$(printf '%s\n' "$from_log" | sed '/^$/d' | wc -l | tr -d ' ')
  n_row=$(printf '%s\n' "$from_row" | sed '/^$/d' | wc -l | tr -d ' ')
  echo "run $id: row flaky_tests=$(jq '.junit.flaky_tests' <<<"$rowjson") (distinct $n_row), log FLAKY tests=$n_log"
  if [ "$from_log" = "$from_row" ]; then
    echo "match"
  else
    echo "DIFFER"
    diff <(printf '%s\n' "$from_log") <(printf '%s\n' "$from_row") || true
    return 1
  fi
}

cmd=${1:-}
shift || true
case $cmd in
  row) row "${1:?usage: ci-metrics.sh row <run-id>}" ;;
  publish) publish "${1:?usage: ci-metrics.sh publish <row.json>}" ;;
  replay) replay "${1:-20}" ;;
  audit) audit ;;
  digest) digest "${1:-7}" ;;
  flaky-over) flaky_over "${1:-7}" "${2:-3}" ;;
  flaky-check) flaky_check "${1:?usage: ci-metrics.sh flaky-check <run-id>}" ;;
  *) die "usage: ci-metrics.sh row <run-id> | publish <row.json> | replay [N] | audit | digest [DAYS] | flaky-over [DAYS] [N] | flaky-check <run-id>" ;;
esac
