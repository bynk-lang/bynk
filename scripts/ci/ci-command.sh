#!/usr/bin/env bash
# The `/ci` command (S3.3, #4944; D9 of design/tracks/ci-cd-redesign.md): a repository writer comments `/ci`
# on a pull request whose CI event GitHub dropped, and `ci.yml` is started on its head with
# `workflow_dispatch` (the one start a GITHUB_TOKEN can make that still starts a run). Never an empty
# commit, never a close and reopen, never a draft/ready toggle.
#
#   ci-command.sh check      # decides; prints `ok=true|false`, `pr`, `sha`, `ref` to $GITHUB_OUTPUT
#   ci-command.sh dispatch   # starts ci.yml for the pull request `check` approved, and says so
#
# The workflow runs with a token that can write, on the default branch's copy of this script, and checks
# NOTHING of the pull request out. So everything here is data:
#
#   * every event value arrives through the environment; none is interpolated into a command;
#   * the comment is RE-READ from the API, not trusted from the payload: the body must be exactly `/ci`
#     once trimmed, from a human (`User`, not a bot), the commenter the event named, on THIS pull request,
#     and never edited (created_at == updated_at), so a comment edited after a check cannot become a command;
#   * the commenter must hold the `admin`, `maintain` or `write` role on the repository, read from the
#     collaborator permission API, not from `author_association`. A lookup that errors, a role that is
#     anything else (a custom role included) and a user the API does not know all DENY. A denied commenter
#     gets NO reply: a drive-by comment is not an invitation to talk, and the permission is not leaked;
#   * the pull request must be open and from this repository (a fork's head is not a ref here: the writer
#     is told so), the head branch name is validated before it is used as a ref, and a head that already
#     has a `ci.yml` run is not started again (the writer is pointed at "Re-run jobs"); a repeated `/ci`
#     cannot stack runs;
#   * any API error fails CLOSED: the script exits non-zero and nothing is started.
#
# Kept out of the workflow so xtask/tests/ci_command_auth.rs can run it against a
# stub `gh`. Needs `gh`, `jq` and: GH_TOKEN, REPO, MODE (the first argument), COMMENT_ID, ACTOR, ISSUE_NUMBER,
# GITHUB_OUTPUT, and for `dispatch`: PR, SHA, REF (the outputs of `check`).
set -euo pipefail

mode=${1:-}
: "${REPO:?}" "${GITHUB_OUTPUT:?}"

say() { echo "$*"; }
deny() {
  say "Not started: $1"
  echo "ok=false" >>"$GITHUB_OUTPUT"
  exit 0
}
reply() {
  gh_get "reply on the pull request" api "repos/$REPO/issues/$ISSUE_NUMBER/comments" -f body="$1
$FOOTER" >/dev/null
}
FOOTER="<sub>Started by \`/ci\` (scripts/ci/ci-command.sh). Only repository writers can use it.</sub>"

# Every GitHub call names itself when it fails, so a refused token (HTTP 403) says WHICH call it was, in the
# job log and as an annotation, instead of one anonymous error. gh's own message goes to stderr as before; the
# call still fails CLOSED: nothing is started.
#   gh_get STEP gh-args...   prints the call's output, or fails the job
gh_get() {
  local step=$1 out
  shift
  out=$(gh "$@") || {
    echo "::error::ci-command: $step failed" >&2 # stderr: stdout is the caller's `$(...)`
    exit 1
  }
  printf '%s' "$out"
}

case "$mode" in
check)
  : "${COMMENT_ID:?}" "${ACTOR:?}" "${ISSUE_NUMBER:?}"
  [[ "$COMMENT_ID" =~ ^[1-9][0-9]*$ ]] || deny "the comment id is not a number"
  [[ "$ISSUE_NUMBER" =~ ^[1-9][0-9]*$ ]] || deny "the pull request number is not a number"
  [[ "$ACTOR" =~ ^[A-Za-z0-9]([A-Za-z0-9-]{0,38})$ ]] || deny "the commenter's login is not a valid login"

  # The comment as it is NOW, not as the payload said. A failed read exits non-zero (fail closed).
  comment=$(gh_get "read the comment" api "repos/$REPO/issues/comments/$COMMENT_ID")
  body=$(jq -r '.body // ""' <<<"$comment")
  trimmed=$(printf '%s' "$body" | jq -Rrs 'gsub("\\r";"") | gsub("^\\s+|\\s+$";"")')
  [ "$trimmed" = "/ci" ] || deny "the comment is not exactly /ci"
  [ "$(jq -r '.user.login // ""' <<<"$comment")" = "$ACTOR" ] || deny "the commenter is not the one the event named"
  [ "$(jq -r '.user.type // ""' <<<"$comment")" = "User" ] || deny "the commenter is not a person"
  [ "$(jq -r '.created_at // "a"' <<<"$comment")" = "$(jq -r '.updated_at // "b"' <<<"$comment")" ] \
    || deny "the comment was edited after it was created"
  issue_url=$(jq -r '.issue_url // ""' <<<"$comment")
  [ "${issue_url##*/}" = "$ISSUE_NUMBER" ] || deny "the comment is not on this pull request"

  # Who may. Fail closed: an error from the API, a role that is not one of the three, and an unknown user
  # all deny. No reply: nothing is said to someone who may not.
  perm=$(gh_get "read the commenter's repository permission" api "repos/$REPO/collaborators/$ACTOR/permission")
  role=$(jq -r '.role_name // ""' <<<"$perm")
  case "$role" in
  admin | maintain | write) ;;
  *) deny "the commenter does not hold a write role (it holds '${role:-none}')" ;;
  esac

  pr=$(gh_get "read the pull request" api "repos/$REPO/pulls/$ISSUE_NUMBER")
  [ "$(jq -r .state <<<"$pr")" = "open" ] || { reply "\`/ci\`: this pull request is not open."; deny "the pull request is not open"; }
  if [ "$(jq -r '.head.repo.full_name // ""' <<<"$pr")" != "$REPO" ]; then
    reply "\`/ci\` works for pull requests from this repository only: a fork's head is not a branch here, so a run cannot be started on it. Push a commit to the fork's branch to start CI."
    deny "the pull request is from a fork"
  fi
  sha=$(jq -r .head.sha <<<"$pr")
  ref=$(jq -r .head.ref <<<"$pr")
  [[ "$sha" =~ ^[0-9a-f]{40}$ ]] || deny "the head commit is not a full commit id"
  # A branch name is a ref the dispatch is started on: plain characters only, never an option, never a
  # path that climbs.
  [[ "$ref" =~ ^[A-Za-z0-9._/-]+$ ]] && [[ "$ref" != -* ]] && [[ "$ref" != *..* ]] \
    || deny "the head branch name has characters a ref should not"

  # A dispatched run that FAILED or was cancelled does not count: it may be one the guard refused (the branch
  # moved between `check` and `dispatch`), and re-running it replays the old `sha` and fails again, which
  # would leave a pull request with no way out but the empty commit this command exists to avoid.
  runs=$(gh_get "list the head's ci.yml runs" api "repos/$REPO/actions/workflows/ci.yml/runs?head_sha=$sha&per_page=100" \
    --jq '[.workflow_runs[] | select(((.event == "workflow_dispatch") and (.conclusion == "failure" or .conclusion == "cancelled")) | not)] | length')
  [[ "$runs" =~ ^[0-9]+$ ]] || deny "cannot tell whether the head already has a run"
  if [ "$runs" != "0" ]; then
    reply "\`/ci\`: \`$sha\` already has a \`ci.yml\` run, so nothing was started. Use **Re-run jobs** on that run."
    deny "the head already has a ci.yml run"
  fi

  say "Approved: pull request #$ISSUE_NUMBER at $sha on $ref."
  {
    echo "ok=true"
    echo "pr=$ISSUE_NUMBER"
    echo "sha=$sha"
    echo "ref=$ref"
  } >>"$GITHUB_OUTPUT"
  ;;
dispatch)
  : "${PR:?}" "${SHA:?}" "${REF:?}" "${ISSUE_NUMBER:?}"
  [[ "$PR" =~ ^[1-9][0-9]*$ && "$PR" = "$ISSUE_NUMBER" ]] || { echo "::error::ci-command: bad pull request"; exit 1; }
  [[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "::error::ci-command: bad commit"; exit 1; }
  [[ "$REF" =~ ^[A-Za-z0-9._/-]+$ ]] && [[ "$REF" != -* ]] && [[ "$REF" != *..* ]] || { echo "::error::ci-command: bad ref"; exit 1; }
  # The dispatched run executes the BRANCH's ci.yml, not main's. A branch cut before `workflow_dispatch`
  # existed in ci.yml answers 422: say so on the pull request rather than failing where nobody looks.
  if ! gh workflow run ci.yml --repo "$REPO" --ref "$REF" -f "pr=$PR" -f "sha=$SHA"; then
    echo "::error::ci-command: start ci.yml failed"
    reply "\`/ci\`: could not start \`ci.yml\` on \`$REF\`. If the branch predates \`/ci\`, its \`ci.yml\` has no \`workflow_dispatch\` trigger: merge \`main\` into it or push a commit."
    echo "::error::ci-command: workflow dispatch failed"
    exit 1
  fi
  reply "\`/ci\`: started \`ci.yml\` on \`$SHA\`. It runs the pull request stage and refuses to go on if the branch has moved."
  say "Started ci.yml for #$PR at $SHA."
  ;;
*)
  echo "usage: ci-command.sh check|dispatch" >&2
  exit 2
  ;;
esac
