#!/usr/bin/env python3
"""#4938 (D8 and D10 of design/tracks/ci-cd-redesign.md): decide what the post-merge suite record says to the CI-health sink.

    suite-alert.py   # env: GH_REPO GH_TOKEN SHA REF RUN_ID CONCLUSION LEGS [DUE_ROOT]
                     # writes `gate`, `state`, `url`, `note` to $GITHUB_OUTPUT (all empty: nothing to report)

`ci.yml`'s `suite-alert` job runs this on the push run of `main`, after `suite-record` has derived the record's
conclusion (`scripts/ci/suite-record.sh`). A failing post-merge suite used to surface only as a red status on the
`main` commit (and at the next nightly): this reports it. The values come from the run's own jobs, and are treated as
data all the same (the legs are cut to a plain character set, the URL and the note are built here).

  failing   the record is not green (`failure`: `CI green` failed, or a leg failed, was CANCELLED or ABANDONED, or did
            not run), AND this run's commit is still the head of `main`. A cancelled or abandoned leg is not green: a
            newest head that lost a leg must alert, so that is pinned by a test and nobody can soften it.
  passing   the record is green (`success`) AND this commit is still the head, ONLY when the sink shows this gate failing
            with this alert's own tag: the first green makes no comment, and a failure the gate reported otherwise is
            never cleared. A `neutral` record (a stamp commit that Windows and macOS left to its parent) says nothing.
  nothing   a SUPERSEDED run: a newer push has made this commit no longer the head, so this run's legs may only have been
            cancelled by that very push (the newer run reports for itself, and its own green record clears an alert).
"""
import importlib.util
import os
import re
import sys

GATE = "ci-suite-record"
TAG = "Suite failed (ci-suite-record)"
SHA_RE = re.compile(r"^[0-9a-f]{40}$")
LEGS_RE = re.compile(r"[^A-Za-z0-9 ()/,._-]")


def load_due_check():
    """The sibling due-check.py (a hyphen cannot be imported by name; `python3 -I` drops the script's directory)."""
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "due-check.py")
    spec = importlib.util.spec_from_file_location("due_check", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def decide(env, head, reports):
    """(gate, state, url, note), or None when there is nothing to report. `reports` is {gate: (state, body)}."""
    sha, run_id = env.get("SHA", ""), env.get("RUN_ID", "")
    if env.get("REF") != "refs/heads/main" or not SHA_RE.match(sha) or not run_id.isdigit():
        return None
    # A superseded run says nothing: its legs may have been cancelled by the push that superseded it.
    if head != sha:
        return None
    url = f"https://github.com/{env['GH_REPO']}/actions/runs/{run_id}"
    conclusion = env.get("CONCLUSION", "")
    if conclusion == "failure":
        legs = LEGS_RE.sub("", env.get("LEGS", "")).strip()[:300]
        detail = f" Not green: {legs}." if legs else ""
        note = f"{TAG}: the full suite did not pass on `{sha[:10]}`, the head of `main`.{detail} The run linked above says why."
        return GATE, "failing", url, note
    if conclusion == "success":
        state, body = reports.get(GATE, (None, ""))
        if state == "failing" and TAG in body:
            return GATE, "passing", url, f"{TAG}: the full suite passed on `{sha[:10]}`."
    return None


def main():
    env = dict(os.environ)
    due = load_due_check()
    repo = env["GH_REPO"]
    # The head of main, as the API says it now: a run whose commit is no longer it is superseded.
    ref = due.gh([f"repos/{repo}/git/ref/heads/main"])
    head = ((ref or {}).get("object") or {}).get("sha", "")
    # Fail closed: an unreadable head must not read as "superseded" (that says nothing, and a red newest head
    # would go unreported). A failed job in the push run is the louder, honest answer.
    if not SHA_RE.match(head or ""):
        raise RuntimeError("cannot read the head of main")
    # The sink is read only for a green record, to know whether there is a failure of ours to clear. A failed
    # read fails the job as well (it raises): it must not skip the clear.
    reports = due.quiet_reports(repo) if env.get("CONCLUSION") == "success" else {}
    result = decide(env, head, reports)
    values = dict(zip(("gate", "state", "url", "note"), result or ("", "", "", "")))
    print(values)
    out = os.environ.get("GITHUB_OUTPUT")
    if out:
        with open(out, "a", encoding="utf-8") as f:
            for key, value in values.items():
                f.write(f"{key}={value}\n")


if __name__ == "__main__":
    try:
        main()
    except Exception as e:
        print(f"::error::suite-alert: {e}", file=sys.stderr)
        sys.exit(1)
