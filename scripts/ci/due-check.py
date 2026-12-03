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

It also has two modes for the periodic workflows listed in `.github/due.toml` (S3.2, #4902):

    due-check.py --dispatch   start each one whose last run, of any trigger and state, is older than its
                              cadence window (24 h daily, 7 d weekly, from its gate); at most once per window
    due-check.py --compare    per workflow, the runs since S3.2 began by what started them (cron, due.yml or a
                              person), with the comparison the two-week review records: how late each due.yml start
                              was, and three flags (see `analyse`). `--compare --markdown` prints that as Markdown.

A start made here carries `via=due`, which each workflow echoes into its run name ("... (due.yml)"), so the
trigger of a run is readable later. Nothing is removed from cron: S3.2 runs the two side by side.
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
DISPATCH_TAG = "Dispatch failed (due.yml)"
SWEEP_TAG = "Sweep failed (due.yml)"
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


def dispatched_workflows(root):
    """[(workflow file, window in hours)] for each workflow `.github/due.toml` lists, the window being the
    cadence of the workflow's gate in gates.toml. A listed workflow with no daily or weekly gate is an error."""
    with open(os.path.join(root, ".github/due.toml"), "rb") as f:
        listed = tomllib.load(f)["dispatch"]["workflows"]
    with open(os.path.join(root, ".github/gates.toml"), "rb") as f:
        gates = tomllib.load(f)["gate"]
    out = []
    for wf in listed:
        hours = [
            CADENCE_HOURS[g["cadence"]]
            for g in gates.values()
            if os.path.basename(g["workflow"]) == wf and g["cadence"] in CADENCE_HOURS
        ]
        if not hours:
            raise RuntimeError(f"{wf} is in due.toml but has no daily or weekly gate in gates.toml")
        out.append((wf, min(hours)))
    return out


def dispatch(repo, root, now):
    """Start each listed workflow that is due. Returns ([{workflow, reason}] started, [error]).

    Only runs on `main` count toward the window: crons run on the default branch and the start targets it, so a
    run of a feature branch (someone trying the workflow out) must not suppress the real one.

    One workflow's failed lookup or start must not stop the others from being started, so errors are
    collected, the rest go ahead, and the caller fails the job at the end (never reading as "nothing due")."""
    started, errors = [], []
    for wf, window in dispatched_workflows(root):
        try:
            data = gh([f"repos/{repo}/actions/workflows/{wf}/runs?branch=main&per_page=1"]) or {}
            runs = data.get("workflow_runs") or []
            if runs:
                age = (now - parse_time(runs[0]["created_at"])).total_seconds() / 3600
                if age < window:
                    continue  # run within the window, by whatever trigger and in whatever state
                reason = f"last run {age:.0f} h ago, window {window} h"
            else:
                reason = "no run yet"
            # The default branch's copy of the workflow runs, with the one input that records who started it.
            gh(["-X", "POST", f"repos/{repo}/actions/workflows/{wf}/dispatches",
                "-f", "ref=main", "-f", "inputs[via]=due"])
            started.append({"workflow": wf, "reason": reason})
        except RuntimeError as e:
            errors.append(f"{wf}: {e}")
    return started, errors


def trigger_of(run):
    """cron, due or manual: what started a run (`event` and the `(due.yml)` its run name carries)."""
    if run.get("event") == "schedule":
        return "cron"
    if run.get("event") == "workflow_dispatch":
        return "due" if str(run.get("display_title", "")).endswith("(due.yml)") else "manual"
    return run.get("event", "other")


RUNS_PER_PAGE = 100
RACE_H = 5 / 60  # a run created this soon before a due start slipped in between the dispatch's check and its POST


def compare_config(root):
    """(default start, {workflow: own start}) of the comparison, from `.github/due.toml`'s `[compare]`: the time S3.2
    began (#4903 merged), and a later one for a workflow added to the list afterwards."""
    with open(os.path.join(root, ".github/due.toml"), "rb") as f:
        doc = tomllib.load(f)
    section = doc.get("compare", {})
    default = parse_time(section["since"]) if section.get("since") else None
    own = {wf: parse_time(t) for wf, t in (section.get("workflow_since") or {}).items()}
    return default, own


def compare(repo, root):
    """{workflow: [{created_at, trigger, conclusion}]}, newest first, for the runs of each listed workflow on `main`."""
    out = {}
    for wf, _ in dispatched_workflows(root):
        try:
            data = gh([f"repos/{repo}/actions/workflows/{wf}/runs?branch=main&per_page={RUNS_PER_PAGE}"]) or {}
        except RuntimeError as e:
            # A summary only: a workflow not registered yet (just added) is shown as having no runs.
            print(f"::warning::due-check: {wf}: {e}", file=sys.stderr)
            data = {}
        out[wf] = [
            {"created_at": r["created_at"], "trigger": trigger_of(r), "conclusion": r.get("conclusion")}
            for r in data.get("workflow_runs") or []
        ]
    return out


def analyse(runs, window, since, now):
    """The comparison of one workflow's runs since `since` (`runs` newest first, `window` in hours).

    Counted by trigger (and how many of each failed), plus, in time order, for each run after `since`:

      - lag: for a `due` run, the hours between the workflow becoming due and the start, the lazy trigger firing on
        a merge so this is how long the repository went without one. Due is the previous run plus the window, but
        never before `since`: a workflow already overdue at go-live is not charged for the time before the trigger
        existed;
      - violation: a `due` run less than one window after the previous run. The dispatch must never do this. A run
        created within RACE_H before the start is a cron run that landed between the dispatch's check and its
        POST, a race and not a violation;
      - duplicate: a `cron` run less than one window after a `due` run. Expected while the crons stay (the cron
        does not look at what ran), and counted so S3.5 knows what removing it saves;
      - gap: more than two windows with no run, measured from the later of the previous run and `since`, between
        runs and from the last run (or `since`, when there has been none) to now: the dead-man's-switch case.
    """
    asc = sorted(runs, key=lambda r: r["created_at"])
    prev_t = None
    out = {"window_hours": window, "since": since.isoformat() if since else None, "runs": 0,
           "by_trigger": {k: {"runs": 0, "failed": 0} for k in ("cron", "due", "manual")},
           "lags_hours": [], "violations": [], "duplicates": [], "gaps": [],
           "truncated": len(runs) >= RUNS_PER_PAGE and (since is None or parse_time(asc[0]["created_at"]) > since)}
    prev = None

    def quiet_from():
        """When the quiet stretch before the next run began: the later of the previous run and `since`."""
        if prev_t is not None and since is not None:
            return max(prev_t, since)
        return prev_t if prev_t is not None else since

    for r in asc:
        t = parse_time(r["created_at"])
        if since is not None and t < since:
            prev, prev_t = r, t
            continue
        gap = (t - prev_t).total_seconds() / 3600 if prev_t is not None else None
        start = quiet_from()
        out["runs"] += 1
        kind = out["by_trigger"].setdefault(r["trigger"], {"runs": 0, "failed": 0})
        kind["runs"] += 1
        if r["conclusion"] == "failure":
            kind["failed"] += 1
        if r["trigger"] == "due":
            lags = [x for x in (gap - window if gap is not None else None,
                                (t - since).total_seconds() / 3600 if since is not None else None) if x is not None]
            if lags:
                out["lags_hours"].append(round(max(min(lags), 0), 1))
            if gap is not None and RACE_H <= gap < window:
                out["violations"].append({"at": r["created_at"], "hours_after_previous": round(gap, 1)})
        if r["trigger"] == "cron" and prev and prev["trigger"] == "due" and gap is not None and gap < window:
            out["duplicates"].append({"at": r["created_at"], "minutes_after_due": round(gap * 60)})
        if start is not None and (t - start).total_seconds() / 3600 > 2 * window:
            out["gaps"].append({"from": start.isoformat().replace("+00:00", "Z"), "to": r["created_at"],
                                "hours": round((t - start).total_seconds() / 3600)})
        prev, prev_t = r, t
    start = quiet_from()
    if start is not None and (now - start).total_seconds() / 3600 > 2 * window:
        out["gaps"].append({"from": start.isoformat().replace("+00:00", "Z"), "to": "now",
                            "hours": round((now - start).total_seconds() / 3600)})
    return out


def report(repo, root, now):
    """{workflow: analysis}, each from the comparison's start (its own, when it joined the list later)."""
    default, own = compare_config(root)
    windows = dict(dispatched_workflows(root))
    runs = compare(repo, root)
    return runs, {wf: analyse(r, windows[wf], own.get(wf, default), now) for wf, r in runs.items()}


def comparison_markdown(analysis):
    """The comparison as Markdown: a summary table, then every flagged item. Recorded in the S3.2 review."""
    rows = ["| Workflow | From | Window | cron (failed) | due.yml (failed) | manual | Late by (due starts, h) | Violations | Duplicates | Gaps |",
            "|---|---|---|---|---|---|---|---|---|---|"]
    notes = []
    for wf, a in analysis.items():
        b = a["by_trigger"]
        lags = a["lags_hours"]
        late = f"{min(lags)} to {max(lags)}" if lags else "none"
        cell = lambda k: f"{b[k]['runs']} ({b[k]['failed']})"
        rows.append(f"| `{wf}` | {(a['since'] or 'the start of the history')[:16].replace('T', ' ')} | {a['window_hours']} h | {cell('cron')} | {cell('due')} | {b['manual']['runs']} | {late} "
                    f"| {len(a['violations'])} | {len(a['duplicates'])} | {len(a['gaps'])} |")
        for v in a["violations"]:
            notes.append(f"- VIOLATION `{wf}`: a due.yml start at {v['at']}, {v['hours_after_previous']} h after the previous run (window {a['window_hours']} h)")
        for g in a["gaps"]:
            notes.append(f"- GAP `{wf}`: {g['hours']} h with no run, {g['from']} to {g['to']}")
        if a["duplicates"]:
            notes.append(f"- duplicates `{wf}`: the cron started again within the window, at "
                         + ", ".join(f"{d['at']} ({d['minutes_after_due']} min after a due.yml start)" for d in a["duplicates"]))
        if a["truncated"]:
            notes.append(f"- `{wf}`: {RUNS_PER_PAGE} runs fetched, the history may be cut short")
    head = "### Periodic workflows: cron-started vs due.yml-started runs (each from its own start, UTC)\n\n"
    return head + "\n".join(rows) + "\n" + ("\n" + "\n".join(notes) + "\n" if notes else "")


def main():
    root = os.environ.get("DUE_ROOT", ".")
    if "--sweep-recovered" in sys.argv:
        # A sweep that works again clears only its own earlier failure report (gate `due`, tagged), as
        # the dispatch does: a scan or dispatch failure on the same gate is theirs to clear.
        repo = os.environ["GH_REPO"]
        state, body = quiet_reports(repo).get("due", (None, ""))
        recovered = []
        if state == "failing" and SWEEP_TAG in body:
            recovered.append({"gate": "due", "url": "", "note": f"{SWEEP_TAG}: the sweep ran again without error."})
        print(json.dumps({"recovered": recovered}))
        if os.environ.get("GITHUB_OUTPUT"):
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as f:
                f.write(f"recovered={json.dumps(recovered)}\n")
        return
    if "--dispatch" in sys.argv or "--compare" in sys.argv:
        repo = os.environ["GH_REPO"]
        now = parse_time(os.environ["NOW"]) if os.environ.get("NOW") else datetime.now(timezone.utc)
        if "--dispatch" in sys.argv:
            started, errors = dispatch(repo, root, now)
            result = {"dispatched": started, "errors": errors, "recovered": []}
            # A dispatch that works again clears its own earlier failure report (gate `due`, tagged).
            if not errors:
                state, body = quiet_reports(repo).get("due", (None, ""))
                if state == "failing" and DISPATCH_TAG in body:
                    result["recovered"].append({
                        "gate": "due",
                        "url": "",
                        "note": f"{DISPATCH_TAG}: the dispatch ran again without error.",
                    })
            lines = [f"- `{d['workflow']}`: {d['reason']}" for d in result["dispatched"]] or ["- nothing is due"]
            summary = "### due.yml: periodic workflows started\n" + "\n".join(lines) + "\n"
        else:
            if "--markdown" in sys.argv:
                runs, analysis = report(repo, root, now)
                print(comparison_markdown(analysis))
                return
            # The step summary is only a record: it runs in the `dispatch` job, so a failure here must not fail the
            # job (that would report a working dispatch as failed), and a broken comparison says so as a warning.
            try:
                runs, analysis = report(repo, root, now)
                result = {"runs": runs, "report": analysis}
                summary = comparison_markdown(analysis)
            except Exception as e:  # noqa: BLE001
                print(f"::warning::due-check: the comparison could not be built: {e}", file=sys.stderr)
                result = {"runs": {}, "report": {}}
                summary = "### Periodic workflows: the comparison could not be built (see the step's warning)\n"
        print(json.dumps(result))
        step_summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if step_summary:
            with open(step_summary, "a", encoding="utf-8") as f:
                f.write(summary)
        if "--dispatch" in sys.argv and os.environ.get("GITHUB_OUTPUT"):
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as f:
                f.write(f"recovered={json.dumps(result['recovered'])}\n")
        if result.get("errors"):
            # After the others were started: a failed start is loud, not "nothing is due".
            raise RuntimeError("; ".join(result["errors"]))
        return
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
