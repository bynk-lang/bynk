//! `dependabot-sync.yml` pushes to a Dependabot pull request's branch with a write token, from a
//! scheduled run on `main`: the riskiest shape a workflow here has. Its safety is three rules, and
//! this pins them, so an edit that breaks one fails here and not in review:
//!
//! 1. Nothing from the pull request is run. The tool is built from a checkout of `main`; the pull
//!    request's head is checked out as data, into `pr/`, and only `sync --root ../pr`, `git`, `gh`
//!    and `jq` ever touch it. The workflow has no pull request trigger, and does nothing when it is
//!    started from a branch other than `main`.
//! 2. The App token is minted after every step that handles the pull request's files, and only the
//!    push uses it.
//! 3. Permissions are minimal at the workflow, and at each job.
//!
//! The YAML is read by line, as `suite_harness.rs` reads workflows, because the file's layout is the
//! fixed one this repository writes: two-space jobs, six-space `- ` steps.

use std::path::PathBuf;

const WORKFLOW: &str = ".github/workflows/dependabot-sync.yml";

fn workflow_text() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(WORKFLOW);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"))
}

/// A line without a YAML comment (a `#` at the start of the line's text).
fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// The lines of a top-level key's block (`name:` at column 0), excluding the key line.
fn top_block<'a>(lines: &[&'a str], key: &str) -> Vec<&'a str> {
    let head = format!("{key}:");
    let Some(at) = lines.iter().position(|l| l.starts_with(&head)) else {
        return Vec::new();
    };
    lines[at + 1..]
        .iter()
        .take_while(|l| l.is_empty() || l.starts_with(' ') || l.starts_with('#'))
        .copied()
        .collect()
}

/// The lines of a job (`  name:` under `jobs:`), excluding its key line.
fn job_block<'a>(lines: &[&'a str], name: &str) -> Vec<&'a str> {
    let jobs = top_block(lines, "jobs");
    let head = format!("  {name}:");
    let Some(at) = jobs.iter().position(|l| *l == head) else {
        return Vec::new();
    };
    jobs[at + 1..]
        .iter()
        .take_while(|l| !(l.starts_with("  ") && !l.starts_with("   ") && !l.trim().is_empty()))
        .copied()
        .collect()
}

/// The steps of a job: each is the lines from a six-space `- ` to the next.
fn steps<'a>(job: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut out: Vec<Vec<&str>> = Vec::new();
    let mut in_steps = false;
    for line in job {
        if *line == "    steps:" {
            in_steps = true;
        } else if in_steps {
            if line.starts_with("      - ") {
                out.push(vec![line]);
            } else if let Some(step) = out.last_mut() {
                step.push(line);
            }
        }
    }
    out
}

fn text(step: &[&str]) -> String {
    step.iter()
        .filter(|l| !is_comment(l))
        .copied()
        .collect::<Vec<_>>()
        .join("\n")
}

/// The commands of a step's `run:` block, one per line, comments and blanks dropped.
fn run_lines<'a>(step: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut in_run = false;
    for line in step {
        let t = line.trim();
        if t.starts_with("run: |") {
            in_run = true;
        } else if let Some(inline) = t.strip_prefix("run: ") {
            out.push(inline);
        } else if in_run {
            // The block ends at the next key of the step (`name:`, `env:`, `if:` ...).
            let indent = line.len() - line.trim_start().len();
            if indent <= 8 && !t.is_empty() {
                in_run = false;
            } else if !t.is_empty() && !t.starts_with('#') {
                out.push(t);
            }
        }
    }
    out
}

fn name_of(step: &[&str]) -> String {
    step.iter()
        .map(|l| l.trim().trim_start_matches("- ").to_string())
        .find(|l| l.starts_with("name: "))
        .map(|l| l["name: ".len()..].to_string())
        .unwrap_or_else(|| step[0].trim().trim_start_matches("- ").to_string())
}

/// Commands that run code the pull request could have supplied, or hand off to something that does.
const INTERPRETERS: [&str; 15] = [
    "cargo", "rustc", "npm", "npx", "node", "python", "python3", "pip", "make", "bash", "sh",
    "ruby", "perl", "yarn", "pnpm",
];

/// The command words of a script line: the first word of each command, where a command starts at the
/// line's start or after `|`, `&&`, `||`, `;`, `(` or `$(`. Words in arguments are not commands.
fn command_words(line: &str) -> Vec<&str> {
    line.split(['|', '&', ';', '(', '`'])
        .filter_map(|seg| seg.split_whitespace().next())
        .map(|w| w.trim_start_matches('$'))
        .collect()
}

/// Every way the workflow breaks one of the three rules, one line each.
fn problems(yaml: &str) -> Vec<String> {
    let lines: Vec<&str> = yaml.lines().collect();
    let mut out = Vec::new();

    // ---- Trigger and permissions (rule 3).
    let on = top_block(&lines, "on");
    let on_text = on
        .iter()
        .filter(|l| !is_comment(l))
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    let events: Vec<&str> = on
        .iter()
        .filter(|l| l.starts_with("  ") && !l.starts_with("   ") && !is_comment(l))
        .map(|l| l.trim().trim_end_matches(':'))
        .collect();
    if events != ["schedule", "workflow_dispatch"] {
        out.push(format!(
            "the only triggers are `schedule` and `workflow_dispatch`, found {events:?}"
        ));
    }
    if on_text.contains("pull_request") || on_text.contains("workflow_run") {
        out.push("a trigger runs in the context of a pull request or another run".into());
    }
    let top_perms: Vec<&str> = lines
        .iter()
        .filter(|l| l.starts_with("permissions:"))
        .copied()
        .collect();
    if top_perms != ["permissions: {}"] {
        out.push(format!(
            "workflow-level permissions must be `permissions: {{}}`, found {top_perms:?}"
        ));
    }
    let perms_of = |job: &[&str]| -> Vec<String> {
        let at = job.iter().position(|l| *l == "    permissions:");
        at.map(|i| {
            job[i + 1..]
                .iter()
                .take_while(|l| l.starts_with("      "))
                .map(|l| l.trim().to_string())
                .collect()
        })
        .unwrap_or_default()
    };
    let find_job = job_block(&lines, "find");
    if perms_of(&find_job) != ["contents: read", "pull-requests: read"] {
        out.push(format!(
            "job `find` permissions must be contents: read and pull-requests: read, found {:?}",
            perms_of(&find_job)
        ));
    }
    if !text(&find_job).contains("if: github.ref == 'refs/heads/main'") {
        out.push("job `find` must run only from `main`".into());
    }
    let find_text = text(&find_job);
    if find_text.contains("uses:") || find_text.contains("secrets.") {
        out.push("job `find` reads the API only: no action, no secret".into());
    }
    for gate in [
        "select(.user.login == \"dependabot[bot]\"",
        ".head.repo.full_name == env.REPO",
        "[ \"$authors\" != \"dependabot[bot]\" ]",
        "\"modified bynk-tests/tests/wrangler/package.json\") kind=wrangler ;;",
        "grep -vxE 'typescript|mysql2'",
        "[ -n \"$other\" ] || [ -n \"$foreign\" ] || [ -z \"$names\" ]",
    ] {
        if !find_text.contains(gate) {
            out.push(format!("job `find` lost a gate: `{gate}`"));
        }
    }
    let sync_job = job_block(&lines, "sync");
    if perms_of(&sync_job) != ["contents: read", "pull-requests: read"] {
        out.push(format!(
            "job `sync` permissions must be contents: read and pull-requests: read, found {:?}",
            perms_of(&sync_job)
        ));
    }
    let report = job_block(&lines, "report-failure");
    if perms_of(&report) != ["contents: read", "issues: write"] {
        out.push(format!(
            "job `report-failure` permissions must be contents: read and issues: write, found {:?}",
            perms_of(&report)
        ));
    }
    let recovered = job_block(&lines, "report-recovered");
    if perms_of(&recovered) != ["contents: read", "issues: write"] {
        out.push(format!(
            "job `report-recovered` permissions must be contents: read and issues: write, found {:?}",
            perms_of(&recovered)
        ));
    }
    let job_text = text(&sync_job);
    if !job_text.contains("needs: find")
        || !job_text.contains("pr: ${{ fromJSON(needs.find.outputs.pulls) }}")
    {
        out.push("job `sync` must take its pull requests from the gated list `find` makes".into());
    }
    if yaml
        .lines()
        .any(|l| !is_comment(l) && l.contains("secrets: inherit"))
    {
        out.push("`secrets: inherit` hands every secret on".into());
    }

    let steps = steps(&sync_job);
    if steps.is_empty() {
        out.push("job `sync` has no steps".into());
        return out;
    }

    // ---- Rule 1: the pull request is data. Two checkouts, and only the tool one is built.
    let checkouts: Vec<usize> = (0..steps.len())
        .filter(|&i| text(&steps[i]).contains("uses: actions/checkout@"))
        .collect();
    if checkouts.len() != 2 {
        out.push(format!(
            "expected exactly two checkouts (the tool, the pull request), found {}",
            checkouts.len()
        ));
    }
    for &i in &checkouts {
        let t = text(&steps[i]);
        if !t.contains("persist-credentials: false") {
            out.push(format!(
                "checkout `{}` persists credentials",
                name_of(&steps[i])
            ));
        }
        let pr_head = t.contains("matrix.pr");
        let ok = if pr_head {
            t.contains("ref: ${{ matrix.pr.sha }}") && t.contains("path: pr\n")
                || t.ends_with("path: pr")
        } else {
            t.contains("ref: main") && (t.contains("path: tool\n") || t.ends_with("path: tool"))
        };
        if !ok {
            out.push(format!(
                "checkout `{}` must be `main` into `tool`, or the pull request's head SHA into `pr`",
                name_of(&steps[i])
            ));
        }
    }
    // The head is named in no other step (a branch name in `env` for the push is the one exception).
    for step in &steps {
        let t = text(step);
        let is_checkout = t.contains("uses: actions/checkout@");
        let is_push = t.contains("HEAD_REF: ${{ matrix.pr.ref }}");
        let mentions = t.contains("matrix.pr");
        let only_that = t
            .lines()
            .filter(|l| l.contains("matrix.pr"))
            .all(|l| l.contains("HEAD_REF: ${{ matrix.pr.ref }}"));
        if mentions && !is_checkout && !(is_push && only_that) {
            out.push(format!(
                "step `{}` uses the pull request's head outside its checkout",
                name_of(step)
            ));
        }
    }
    // What runs where. A step in `pr/` may run only git, gh and jq; the one cargo run is in `tool/`,
    // is exactly the sync, and names `../pr` only as data.
    let sync_cmd = "cargo run --quiet --locked --package xtask -- sync --root ../pr";
    let mut sync_runs = 0;
    for step in &steps {
        let t = text(step);
        let in_pr = t.contains("working-directory: pr");
        let in_tool = t.contains("working-directory: tool");
        let mut continuation = false;
        for cmd in run_lines(step) {
            let was_continuation = continuation;
            continuation = cmd.ends_with('\\');
            let continuation = was_continuation;
            if cmd.contains("${{") {
                out.push(format!(
                    "step `{}` puts an expression in a script: {cmd}",
                    name_of(step)
                ));
            }
            if cmd.contains(sync_cmd) {
                sync_runs += 1;
                if !in_tool || cmd.trim() != sync_cmd {
                    out.push(format!("the sync must be run exactly as `{sync_cmd}` from `tool`, found `{cmd}` in `{}`", name_of(step)));
                }
                continue;
            }
            let runs_interpreter =
                !continuation && command_words(cmd).iter().any(|w| INTERPRETERS.contains(w));
            let runs_path =
                cmd.contains("./") && !cmd.contains("../pr") && !cmd.contains("./bynk-tests");
            if (in_pr || cmd.contains("../pr"))
                && (runs_interpreter || runs_path || cmd.trim_start().starts_with("source "))
            {
                out.push(format!(
                    "step `{}` runs `{cmd}` over the pull request's files",
                    name_of(step)
                ));
            }
            if cmd.contains("../pr")
                && !(cmd.contains("git -C ../pr") || cmd.contains("--root ../pr"))
            {
                out.push(format!(
                    "step `{}` touches `../pr` other than through `git -C ../pr`: {cmd}",
                    name_of(step)
                ));
            }
            if in_tool && runs_interpreter && !cmd.contains("cargo run") {
                out.push(format!(
                    "step `{}` runs `{cmd}` in `tool`; only the sync builds there",
                    name_of(step)
                ));
            }
        }
    }
    if sync_runs != 1 {
        out.push(format!(
            "expected exactly one `{sync_cmd}`, found {sync_runs}"
        ));
    }
    // Restore only: this run must not write the cache `main`'s runs read.
    for step in &steps {
        let t = text(step);
        if t.contains("Swatinem/rust-cache@") && !t.contains("save-if: \"false\"") {
            out.push("the rust cache must be restore-only (`save-if: \"false\"`)".into());
        }
    }

    // A secret is named in two places only: the credentials check (its `env`) and the mint (its `with`).
    for step in &steps {
        let t = text(step);
        if t.contains("secrets.")
            && !t.contains("name: Check the App credentials")
            && !t.contains("actions/create-github-app-token@")
        {
            out.push(format!(
                "step `{}` names a secret; only the credentials check and the mint may",
                name_of(step)
            ));
        }
    }

    // ---- Rule 2: the token after every step that handles the pull request's files.
    let mint =
        (0..steps.len()).find(|&i| text(&steps[i]).contains("actions/create-github-app-token@"));
    let touches_pr = |step: &[&str]| {
        let t = text(step);
        t.contains("path: pr\n")
            || t.ends_with("path: pr")
            || t.contains("../pr")
            || t.contains("working-directory: pr")
    };
    let users: Vec<usize> = (0..steps.len())
        .filter(|&i| text(&steps[i]).contains("steps.app-token"))
        .collect();
    match mint {
        None => out.push("no step mints the App token".into()),
        Some(m) => {
            let m_text = text(&steps[m]);
            if m_text.contains("permission-") && !m_text.contains("permission-contents: write") {
                out.push("the App token asks for a permission other than contents: write".into());
            }
            if m_text.matches("permission-").count() != 1
                || !m_text.contains("permission-contents: write")
            {
                out.push(
                    "the App token must be limited to exactly `permission-contents: write`".into(),
                );
            }
            for (i, step) in steps.iter().enumerate() {
                if touches_pr(step) && i < m && users.contains(&i) {
                    out.push(format!(
                        "step `{}` uses the token before it is minted",
                        name_of(step)
                    ));
                }
            }
            // Every step that handles the pull request's files is before the mint, except the push.
            let push: Vec<usize> = users.iter().copied().filter(|&i| i != m).collect();
            if push.len() != 1 {
                out.push(format!(
                    "exactly one step (the push) may use the token, found {}",
                    push.len()
                ));
            }
            for (i, step) in steps.iter().enumerate() {
                if touches_pr(step) && i > m && !push.contains(&i) {
                    out.push(format!(
                        "step `{}` handles the pull request's files after the token is minted",
                        name_of(step)
                    ));
                }
            }
            for &i in &push {
                if i < m {
                    out.push("the push runs before the token is minted".into());
                }
                let t = text(&steps[i]);
                if t.contains("uses: actions/checkout@") {
                    out.push("the token is handed to a checkout".into());
                }
                let uses_token_in_run = run_lines(&steps[i])
                    .iter()
                    .any(|c| c.contains("steps.app-token"));
                if uses_token_in_run {
                    out.push(
                        "the token is interpolated into a script, not passed through `env`".into(),
                    );
                }
                if !run_lines(&steps[i]).iter().any(|c| {
                    c.contains("git push") && !c.contains("--force") && !c.contains(" -f ")
                }) {
                    out.push("the push must be a plain `git push`, not a force".into());
                }
            }
            // Mint is last but for the push: nothing else comes between that is not the push.
            let after: Vec<usize> = (m + 1..steps.len()).collect();
            if after.iter().any(|i| !push.contains(i)) {
                out.push("only the push may follow the token's mint".into());
            }
        }
    }
    out
}

#[test]
fn the_workflow_keeps_the_pull_request_as_data_and_the_token_late_and_narrow() {
    let found = problems(&workflow_text());
    assert!(
        found.is_empty(),
        "{WORKFLOW} breaks its trust rules:\n  {}",
        found.join("\n  ")
    );
}

/// The check bites: each edit that breaks a rule is reported, so a green result above means something.
#[test]
fn an_edit_that_breaks_a_rule_is_caught() {
    let yaml = workflow_text();
    let edit = |from: &str, to: &str| {
        assert!(yaml.contains(from), "the workflow has no `{from}` to edit");
        yaml.replacen(from, to, 1)
    };
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "a run of the pull request's tooling",
            edit(
                "          git -C ../pr add --update",
                "          (cd ../pr && cargo build)\n          git -C ../pr add --update",
            ),
            "over the pull request's files",
        ),
        (
            "an interpreter in the push step",
            edit(
                "          uid=\"$(gh api",
                "          node -p 1\n          uid=\"$(gh api",
            ),
            "over the pull request's files",
        ),
        (
            "a force push",
            edit("git push \"https://", "git push --force \"https://"),
            "plain `git push`",
        ),
        (
            "a persisted checkout credential",
            edit(
                "path: tool\n          persist-credentials: false",
                "path: tool\n          persist-credentials: true",
            ),
            "persists credentials",
        ),
        (
            "the pull request checked out into the workspace root",
            edit("          path: pr\n", "          path: .\n"),
            "must be `main` into `tool`, or the pull request's head SHA into `pr`",
        ),
        (
            "a wider token",
            edit(
                "          permission-contents: write\n",
                "          permission-contents: write\n          permission-pull-requests: write\n",
            ),
            "exactly `permission-contents: write`",
        ),
        (
            "workflow-level write permissions",
            edit("permissions: {}", "permissions:\n  contents: write"),
            "workflow-level permissions",
        ),
        (
            "the sync job with more permissions",
            edit(
                "      pull-requests: read\n    steps:",
                "      pull-requests: read\n      actions: write\n    steps:",
            ),
            "job `sync` permissions",
        ),
        (
            "the find job with more permissions",
            edit(
                "      pull-requests: read\n    outputs:",
                "      pull-requests: write\n    outputs:",
            ),
            "job `find` permissions",
        ),
        (
            "a pull request trigger",
            edit(
                "  workflow_dispatch:\n",
                "  workflow_dispatch:\n  pull_request_target:\n",
            ),
            "the only triggers",
        ),
        (
            "a run started from another branch",
            edit("    if: github.ref == 'refs/heads/main'\n", ""),
            "must run only from `main`",
        ),
        (
            "a gate dropped from the list",
            edit(
                "if [ \"$authors\" != \"dependabot[bot]\" ]; then",
                "if false; then",
            ),
            "lost a gate",
        ),
        (
            "a runtime manifest gate that lets another dependency through",
            edit(
                "grep -vxE 'typescript|mysql2'",
                "grep -vxE 'typescript|mysql2|postgres'",
            ),
            "lost a gate",
        ),
        (
            "a runtime manifest gate that no longer reads the names",
            edit(
                "[ -n \"$other\" ] || [ -n \"$foreign\" ] || [ -z \"$names\" ]",
                "false",
            ),
            "lost a gate",
        ),
        (
            "a pull request list that is not the gated one",
            edit("fromJSON(needs.find.outputs.pulls)", "fromJSON('[]')"),
            "gated list",
        ),
        (
            "the tool checked out from the pull request",
            edit(
                "          ref: main\n",
                "          ref: ${{ matrix.pr.sha }}\n",
            ),
            "must be `main` into `tool`",
        ),
        (
            "an expression in a script",
            edit(
                "          set -euo pipefail\n          uid=",
                "          set -euo pipefail\n          echo ${{ matrix.pr.ref }}\n          uid=",
            ),
            "puts an expression in a script",
        ),
        (
            "a secret passed to the push step",
            edit(
                "          HEAD_REF: ${{ matrix.pr.ref }}",
                "          HEAD_REF: ${{ matrix.pr.ref }}\n          LEAK: ${{ secrets.SYNC_APP_KEY }}",
            ),
            "names a secret",
        ),
        (
            "a recovery job with more permissions",
            edit(
                "  report-recovered:\n    name: Report a sync that works again\n    needs: sync\n    if: needs.sync.result == 'success' && needs.sync.outputs.pushed == 'true'\n    permissions:\n      contents: read\n      issues: write",
                "  report-recovered:\n    name: Report a sync that works again\n    needs: sync\n    if: needs.sync.result == 'success' && needs.sync.outputs.pushed == 'true'\n    permissions:\n      contents: write\n      issues: write",
            ),
            "job `report-recovered` permissions",
        ),
        (
            "a cache that saves",
            edit("save-if: \"false\"", "save-if: \"true\""),
            "restore-only",
        ),
    ];
    for (what, yaml, expect) in cases {
        let found = problems(&yaml);
        assert!(
            found.iter().any(|p| p.contains(expect)),
            "{what} was not caught (wanted `{expect}`): {found:?}"
        );
    }
}

/// A step that handles the pull request's files after the token is minted is caught.
#[test]
fn the_token_is_minted_after_the_steps_that_handle_the_pull_requests_files() {
    let yaml = workflow_text();
    // Move the mint step in front of the sync step.
    let mint_at = yaml
        .find("      # Only now, after the last step")
        .expect("the mint step's comment");
    let mint_end = yaml
        .find("      - name: Push the sync to the pull request")
        .expect("the push step");
    let mint = &yaml[mint_at..mint_end];
    let without = format!("{}{}", &yaml[..mint_at], &yaml[mint_end..]);
    let sync_at = without
        .find("      - name: Sync the pull request's tree")
        .expect("the sync step");
    let moved = format!("{}{}{}", &without[..sync_at], mint, &without[sync_at..]);
    let found = problems(&moved);
    assert!(
        found
            .iter()
            .any(|p| p.contains("after the token is minted")
                || p.contains("only the push may follow")),
        "{found:?}"
    );
}
