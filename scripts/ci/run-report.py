#!/usr/bin/env python3
"""#4919 (D8 and D10 of design/tracks/ci-cd-redesign.md): decide what a finished periodic run says to the CI-health sink.

    run-report.py   # env: RUN_PATH RUN_CONCLUSION RUN_EVENT RUN_BRANCH RUN_REPO RUN_ID GH_REPO GH_TOKEN [DUE_ROOT]
                    # writes `gate`, `state`, `url`, `note` to $GITHUB_OUTPUT (all empty: nothing to report)

`ci-health-runs.yml` runs this for each completed run of a periodic workflow. `due.yml` alerts when a
scheduled workflow goes MISSING; this alerts when one RUNS AND FAILS (the typed-HTML fuzz target failed every
day for six days, #4914, and the CI-health issue said nothing).

EVERY value arrives through the environment from a `workflow_run` event, so it is DATA: the run's path must
look like a workflow file, the conclusion must be one of a short list, the run id must be a number, and
the URL and the note are built here from the repository, the run id and the gate id from `gates.toml`, never
copied from the event. The script acts only on a run of this repository, on `main`, started by the scheduler or
by a dispatch (so a start by `due.yml` counts), and only for a gate that is `daily` or `weekly`, alerts to
CI-health and is the only gate of its workflow (a workflow with several gates, `ci.yml`, has its own reports; a gate
marked `self_reported`, which one of the workflow's own jobs reports, does not count).

  failing   a run that concluded failure, timed_out or startup_failure
  passing   a run that concluded success, ONLY when the sink shows this gate failing with this reporter's own tag:
            the first success makes no comment, and a failure the gate reported itself (or `due.yml` did) is never cleared
  self      a step that fails is reported by `ci-health-runs.yml` (tag SELF_TAG); a later run that gets this far
            clears it (`self_clear`), but only a failure carrying that tag
  nothing   anything else (cancelled, skipped, a run of another branch or event)
"""
import importlib.util
import os
import re
import sys
import tomllib

# The hidden tags the clear check looks for in the sink's failing comment: an HTML comment, so the note a person
# reads says what happened and not how it is found. (The visible forms are the earlier tags: a comment raised
# before this still clears.)
RUN_TAG = "<!-- ci-health-runs: run failed -->"
SELF_GATE = "ci-health-runs"
SELF_TAG = "<!-- ci-health-runs: reporter failed -->"
LEGACY_RUN_TAG = "Run failed (ci-health-runs)"
LEGACY_SELF_TAG = "Reporter failed (ci-health-runs)"
FAILING = {"failure", "timed_out", "startup_failure"}
PATH_RE = re.compile(r"^\.github/workflows/[A-Za-z0-9._-]+\.ya?ml$")


def load_due_check():
    """The sibling due-check.py (a hyphen cannot be imported by name; `python3 -I` drops the script's directory)."""
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "due-check.py")
    spec = importlib.util.spec_from_file_location("due_check", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def gate_of(root, run_path):
    """The one periodic gate of a workflow file, or None."""
    with open(os.path.join(root, ".github/gates.toml"), "rb") as f:
        gates = tomllib.load(f)["gate"]
    # A gate that one of the workflow's own jobs reports (`self_reported = true`, as
    # `greenfield-unacknowledged` in stamp-batch.yml) is not the run's gate and does not count.
    mine = [
        (g, s)
        for g, s in gates.items()
        if s["workflow"] == run_path and not s.get("self_reported", False)
    ]
    if len(mine) != 1:
        return None
    gate, spec = mine[0]
    if spec["cadence"] not in ("daily", "weekly") or spec.get("alerts") != "ci-health":
        return None
    return gate


def decide(env, root, reports):
    """(gate, state, url, note), or None when there is nothing to report. `reports` is {gate: (state, body)}."""
    if env.get("RUN_REPO") != env.get("GH_REPO") or env.get("RUN_BRANCH") != "main":
        return None
    if env.get("RUN_EVENT") not in ("schedule", "workflow_dispatch"):
        return None
    path, run_id = env.get("RUN_PATH", ""), env.get("RUN_ID", "")
    if not PATH_RE.match(path) or not run_id.isdigit():
        return None
    gate = gate_of(root, path)
    if gate is None:
        return None
    conclusion = env.get("RUN_CONCLUSION", "")
    url = f"https://github.com/{env['GH_REPO']}/actions/runs/{run_id}"
    if conclusion in FAILING:
        return gate, "failing", url, f"The scheduled run of `{gate}` concluded {conclusion}; the run linked above says why. {RUN_TAG}"
    if conclusion == "success":
        state, body = reports.get(gate, (None, ""))
        if state == "failing" and (RUN_TAG in body or LEGACY_RUN_TAG in body):
            return gate, "passing", url, f"The run of `{gate}` passed."
    return None


def self_failing(reports):
    """True when the sink shows THIS reporter failing with its own tag (the one a successful run clears)."""
    state, body = reports.get(SELF_GATE, (None, ""))
    return state == "failing" and (SELF_TAG in body or LEGACY_SELF_TAG in body)


def main():
    root = os.environ.get("DUE_ROOT", ".")
    env = dict(os.environ)
    due = load_due_check()
    # The sink is read to know whether a failure of ours (a run's, or this reporter's own) is there to clear.
    reports = due.quiet_reports(env["GH_REPO"])
    result = decide(env, root, reports)
    out = os.environ.get("GITHUB_OUTPUT")
    values = dict(zip(("gate", "state", "url", "note"), result or ("", "", "", "")))
    values["self_clear"] = "true" if self_failing(reports) else ""
    print(values)
    if out:
        with open(out, "a", encoding="utf-8") as f:
            for key, value in values.items():
                f.write(f"{key}={value}\n")


if __name__ == "__main__":
    try:
        main()
    except Exception as e:
        print(f"::error::run-report: {e}", file=sys.stderr)
        sys.exit(1)
