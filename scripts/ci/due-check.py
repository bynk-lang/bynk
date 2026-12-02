#!/usr/bin/env python3
"""S0.3 (#4881; D9 and D10 of design/tracks/ci-cd-redesign.md): the dead-man's switch for scheduled workflows.

    due-check.py     # env: GH_REPO GH_TOKEN [GH] [NOW]; writes `overdue` and `recovered` to $GITHUB_OUTPUT
                     # (and prints the same JSON to stdout)

For every gate in `.github/gates.toml` that is `daily` or `weekly` and whose workflow still has a
`schedule:` trigger, this looks up the workflow's last COMPLETED run started by the scheduler
(`event=schedule`) and compares its age with twice the gate's cadence. A gate whose scheduled run
is older, or that has none, is `overdue`: the caller reports it as failing through the CI-health sink
(`ci-health.yml`, #4875). The check is event-driven (see due.yml), so a silent scheduler cannot
silence it.

It reads the one open "CI health" issue so that it is idempotent and owns only its own reports:

  - an overdue gate whose comment already says it is quiet (carries QUIET_TAG) is not reported again;
  - a gate whose comment says it is quiet and that has a recent scheduled run again is `recovered`;
  - a failing comment WITHOUT the tag (the gate's own job failed) is never touched, and comments by
    anyone but `github-actions[bot]` are ignored (a marker is text anyone can type).

Nothing here dispatches a workflow or moves anything off cron: that is a later slice (D9).
"""
import json
import os
import re
import subprocess
import sys
import time
import tomllib
from datetime import datetime, timezone

QUIET_TAG = "Quiet scheduler (due.yml)"
SCAN_TAG = "Scan failed (due.yml)"
LABEL = "ci-health"
TRUSTED = "github-actions[bot]"
CADENCE_HOURS = {"daily": 24, "weekly": 24 * 7}
MARKER = re.compile(r"<!-- ci-health gate=(\S+) state=(failing|passing) -->")


ATTEMPTS = 3


def gh(args):
    """`gh api`, retried: the API fails now and then with an empty or truncated answer, and a scan
    that dies on one hiccup would report itself failing for nothing."""
    program = os.environ.get("GH", "gh")
    delay = float(os.environ.get("DUE_RETRY_SLEEP", "3"))
    for attempt in range(1, ATTEMPTS + 1):
        out = subprocess.run([program, "api", *args], capture_output=True, text=True)
        if out.returncode == 0:
            try:
                return json.loads(out.stdout or "null")
            except json.JSONDecodeError as e:
                problem = f"unreadable answer: {e}"
        else:
            problem = out.stderr.strip()
        if attempt == ATTEMPTS:
            raise RuntimeError(f"gh api {' '.join(args)} failed after {ATTEMPTS} attempts: {problem}")
        time.sleep(delay * attempt)


def gh_all(url):
    """Every page of a list endpoint, flattened (`--paginate --slurp` gives a list of pages)."""
    pages = gh([url, "--paginate", "--slurp"]) or []
    flat = []
    for page in pages:
        flat.extend(page if isinstance(page, list) else [page])
    return flat


def parse_time(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00"))


def has_schedule(workflow_text):
    """True when the workflow has a cron entry. Looking for `cron:` rather than the `schedule:` key
    survives a comment after the key, flow-style `on: {schedule: ...}`, and a job named `schedule`."""
    return re.search(r"^\s*(-\s*)?cron:", workflow_text, re.MULTILINE) is not None


def last_scheduled_run(repo, workflow_file):
    """(created_at, html_url) of the last completed scheduler-started run, or None.

    `created_at`, not `updated_at`: re-running an old run by hand moves `updated_at` and would make a
    quiet scheduler look healthy. `created_at` is when the scheduler started the run."""
    name = os.path.basename(workflow_file)
    data = gh([f"repos/{repo}/actions/workflows/{name}/runs?event=schedule&status=completed&per_page=1"])
    runs = (data or {}).get("workflow_runs") or []
    if not runs:
        return None
    return runs[0]["created_at"], runs[0].get("html_url", "")


def workflow_registered(repo, workflow_file):
    """When the workflow was registered (its `created_at`): a gate with no scheduled run yet is measured
    from here, so a workflow merged a minute ago is not reported before its cron has had a chance."""
    name = os.path.basename(workflow_file)
    data = gh([f"repos/{repo}/actions/workflows/{name}"]) or {}
    return data.get("created_at")


def quiet_reports(repo):
    """{gate: (state, body)} for the sink's own first comment per gate.

    The issue is found as the sink finds it (`ci_health.rs`, `find_issue`): the lowest-numbered open
    issue with the label, skipping pull requests (the issues endpoint lists them too)."""
    issues = gh([f"repos/{repo}/issues?labels={LABEL}&state=open&sort=created&direction=asc&per_page=30"]) or []
    issues = [i for i in issues if "pull_request" not in i]
    if not issues:
        return {}
    comments = gh_all(f"repos/{repo}/issues/{issues[0]['number']}/comments?per_page=100")
    seen = {}
    for c in comments:
        if (c.get("user") or {}).get("login") != TRUSTED:
            continue
        m = MARKER.search(c.get("body", ""))
        if not m or m.group(1) in seen:
            continue
        # The first comment per gate is the sink's one comment for it.
        seen[m.group(1)] = (m.group(2), c.get("body", ""))
    return seen


def watched(gates, root):
    """The gates this check watches: daily or weekly, alerting to ci-health, workflow still on a cron."""
    out = []
    for gate, spec in sorted(gates.items()):
        if CADENCE_HOURS.get(spec["cadence"]) is None or spec.get("alerts") != "ci-health":
            continue
        with open(os.path.join(root, spec["workflow"]), encoding="utf-8") as f:
            if has_schedule(f.read()):
                out.append(gate)
    return out


def main():
    root = os.environ.get("DUE_ROOT", ".")
    if "--watched" in sys.argv:
        with open(os.path.join(root, ".github/gates.toml"), "rb") as f:
            print(json.dumps(watched(tomllib.load(f)["gate"], root)))
        return
    repo = os.environ["GH_REPO"]
    now = parse_time(os.environ["NOW"]) if os.environ.get("NOW") else datetime.now(timezone.utc)
    with open(os.path.join(root, ".github/gates.toml"), "rb") as f:
        gates = tomllib.load(f)["gate"]
    reports = quiet_reports(repo)

    overdue, recovered = [], []
    for gate, spec in sorted(gates.items()):
        hours = CADENCE_HOURS.get(spec["cadence"])
        if hours is None or spec.get("alerts") != "ci-health":
            continue
        path = os.path.join(root, spec["workflow"])
        with open(path, encoding="utf-8") as f:
            if not has_schedule(f.read()):
                continue
        limit = 2 * hours
        last = last_scheduled_run(repo, spec["workflow"])
        if last is not None:
            age = (now - parse_time(last[0])).total_seconds() / 3600
        else:
            registered = workflow_registered(repo, spec["workflow"])
            # No scheduled run at all: measured from when the workflow was registered.
            age = (now - parse_time(registered)).total_seconds() / 3600 if registered else float("inf")
        state, body = reports.get(gate, (None, ""))
        quiet = QUIET_TAG in body
        if age > limit:
            if state == "failing" and quiet:
                continue  # already reported; edit nothing
            if last is None:
                when = f"no scheduled run found in the {age:.0f} h since the workflow was registered"
            else:
                when = f"last scheduled run {age:.0f} h ago"
            overdue.append({
                "gate": gate,
                "url": last[1] if last else "",
                "note": f"{QUIET_TAG}: {when}; the limit is {limit} h (twice the {spec['cadence']} cadence). "
                        f"A schedule that never fires is the failure D10 watches for.",
            })
        elif state == "failing" and quiet:
            recovered.append({
                "gate": gate,
                "url": last[1],
                "note": f"{QUIET_TAG}: the scheduled run of {last[0]} is within the limit of {limit} h.",
            })

    # The check's own failure is reported by due.yml (gate `due`); a scan that works again clears it.
    state, body = reports.get("due", (None, ""))
    if state == "failing" and SCAN_TAG in body:
        recovered.append({
            "gate": "due",
            "url": "",
            "note": f"{SCAN_TAG}: the scan ran again without error.",
        })

    result = {"overdue": overdue, "recovered": recovered}
    print(json.dumps(result))
    out = os.environ.get("GITHUB_OUTPUT")
    if out:
        with open(out, "a", encoding="utf-8") as f:
            f.write(f"overdue={json.dumps(overdue)}\n")
            f.write(f"recovered={json.dumps(recovered)}\n")


if __name__ == "__main__":
    try:
        main()
    except Exception as e:  # a lookup error fails the job loudly rather than reading as "nothing overdue"
        print(f"::error::due-check: {e}", file=sys.stderr)
        sys.exit(1)
