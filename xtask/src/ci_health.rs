//! The alert sink: the one "CI health" issue, edited in place (#4827, CI/CD S0.2; D8).
//!
//! Every gate in `.github/gates.toml` that does not block a pull request reports here, and nowhere
//! else. There is **one** tracking issue, found by its label (and made on the first alert if there is
//! none, so nobody creates it by hand). Each gate has **one comment** on it, found by a hidden marker
//! and edited each time the gate reports: a failure writes it, and a recovery strikes it through. The
//! issue's own body is a table of every gate, its owner and its state, rewritten on each report from
//! what the comments say. The issue is assigned to the owners of the gates now failing.
//!
//! The GitHub calls are behind [`Github`], so the logic is tested against an in-memory fake; [`GhCli`]
//! is the real one, over the `gh` CLI, which every runner has and which reads `GH_TOKEN`.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::process::{Command, Stdio};

use crate::gates::Gate;

/// The label that finds the issue.
pub const LABEL: &str = "ci-health";

/// The issue's title.
pub const TITLE: &str = "CI health";

/// Whether a gate is failing or has recovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Failing,
    Passing,
}

impl State {
    pub fn parse(word: &str) -> Option<State> {
        match word {
            "failing" => Some(State::Failing),
            "passing" => Some(State::Passing),
            _ => None,
        }
    }

    fn word(self) -> &'static str {
        match self {
            State::Failing => "failing",
            State::Passing => "passing",
        }
    }
}

/// One report from a gate.
#[derive(Debug, Clone)]
pub struct Alert<'a> {
    pub gate: &'a str,
    pub state: State,
    /// The run (or other page) that shows it.
    pub url: Option<&'a str>,
    pub note: Option<&'a str>,
    /// When, as an ISO 8601 UTC time.
    pub at: &'a str,
}

/// A comment on the issue.
#[derive(Debug, Clone)]
pub struct Comment {
    pub id: u64,
    /// The login that wrote it.
    pub author: String,
    pub body: String,
}

/// What the sink needs of GitHub.
pub trait Github {
    /// The open issue labelled [`LABEL`], if there is one: the lowest-numbered, so two reports that
    /// each made one in the same moment agree on which stays.
    fn find_issue(&mut self) -> Result<Option<u64>, String>;
    /// Close an issue the sink made that lost such a race.
    fn close_issue(&mut self, number: u64) -> Result<(), String>;
    /// A new issue titled [`TITLE`] with the label, and the label made first if it is missing.
    fn create_issue(&mut self, body: &str, assignees: &[String]) -> Result<u64, String>;
    fn update_issue(&mut self, number: u64, body: &str, assignees: &[String])
    -> Result<(), String>;
    fn comments(&mut self, issue: u64) -> Result<Vec<Comment>, String>;
    fn create_comment(&mut self, issue: u64, body: &str) -> Result<(), String>;
    fn update_comment(&mut self, id: u64, body: &str) -> Result<(), String>;
}

/// The hidden marker that says which gate a comment is for and what it last reported.
fn marker(gate: &str, state: State) -> String {
    format!("<!-- ci-health gate={gate} state={} -->", state.word())
}

/// The gate and state a comment's marker names.
fn read_marker(body: &str) -> Option<(String, State)> {
    let rest = body.split("<!-- ci-health gate=").nth(1)?;
    let (gate, rest) = rest.split_once(" state=")?;
    let (state, _) = rest.split_once(" -->")?;
    Some((gate.to_string(), State::parse(state)?))
}

/// A gate's comment: a failure in full, a recovery with the failure struck through. A passing report
/// is a *recovery* only when the gate's comment said it was failing (`was_failing`): a gate that
/// reports `passing` every healthy run (the flaky-test digest does) is not "passing again".
pub fn render_comment(alert: &Alert<'_>, was_failing: bool) -> String {
    let gate = alert.gate;
    let link = alert
        .url
        .map(|u| format!("\n\nRun: {u}"))
        .unwrap_or_default();
    let note = alert
        .note
        .filter(|n| !n.trim().is_empty())
        .map(|n| format!("\n\n{n}"))
        .unwrap_or_default();
    let head = match alert.state {
        State::Failing => format!("**`{gate}` is failing** (reported {}).", alert.at),
        State::Passing if was_failing => format!(
            "~~`{gate}` was failing~~\n\n**Passing again** (reported {}).",
            alert.at
        ),
        State::Passing => format!("**`{gate}` is passing** (reported {}).", alert.at),
    };
    format!("{}\n{head}{link}{note}", marker(gate, alert.state))
}

/// The issue's body: every gate that reports here, its owner, cadence and state.
pub fn render_body(gates: &BTreeMap<String, Gate>, states: &BTreeMap<String, State>) -> String {
    let mut out = String::from(
        "The one tracking issue for every CI gate that does not block a pull request. The alert sink \
         (`cargo xtask gates --alert`, run by `ci-health.yml`) keeps it: each gate has one comment, \
         edited in place when it reports, and this table is rewritten from them. The issue is assigned \
         to the owners of the gates that are failing. Do not edit it by hand; the gates and their \
         owners are in `.github/gates.toml`.\n\n| Gate | Owner | Cadence | State |\n|---|---|---|---|\n",
    );
    for (id, gate) in gates.iter().filter(|(_, g)| g.alerts == "ci-health") {
        let state = match states.get(id) {
            Some(State::Failing) => "**failing**",
            Some(State::Passing) => "passing",
            None => "no report yet",
        };
        out.push_str(&format!(
            "| `{id}` | @{} | {} | {state} |\n",
            gate.owner, gate.cadence
        ));
    }
    out
}

/// The owners of the gates that are failing, once each, in gate order.
fn failing_owners(gates: &BTreeMap<String, Gate>, states: &BTreeMap<String, State>) -> Vec<String> {
    let mut owners: Vec<String> = Vec::new();
    for (id, gate) in gates {
        if states.get(id) == Some(&State::Failing) && !owners.contains(&gate.owner) {
            owners.push(gate.owner.clone());
        }
    }
    owners
}

/// The gate and state each of the sink's own comments names, first comment per gate. A comment by
/// anyone else is ignored: in a public repository anyone can write a marker, and it must neither
/// set a gate's state nor be edited as the gate's comment.
fn own_reports<'a>(comments: &'a [Comment], trusted: &str) -> Vec<(&'a Comment, String, State)> {
    let mut seen = std::collections::BTreeSet::new();
    comments
        .iter()
        .filter(|c| c.author == trusted)
        .filter_map(|c| read_marker(&c.body).map(|(gate, state)| (c, gate, state)))
        .filter(|(_, gate, _)| seen.insert(gate.clone()))
        .collect()
}

fn states_of(comments: &[Comment], trusted: &str) -> BTreeMap<String, State> {
    own_reports(comments, trusted)
        .into_iter()
        .map(|(_, gate, state)| (gate, state))
        .collect()
}

/// The one issue: found, or made. Two first reports at the same moment can each make one, so after
/// making it the lowest-numbered issue is looked for again, and the loser closes its own.
fn the_issue(gh: &mut dyn Github, gates: &BTreeMap<String, Gate>) -> Result<u64, String> {
    if let Some(n) = gh.find_issue()? {
        return Ok(n);
    }
    let mine = gh.create_issue(&render_body(gates, &BTreeMap::new()), &[])?;
    match gh.find_issue()? {
        Some(first) if first != mine => {
            gh.close_issue(mine)?;
            Ok(first)
        }
        _ => Ok(mine),
    }
}

/// The most times the body is rewritten for a report that landed while it was being written.
const SETTLE_ROUNDS: usize = 3;

/// Record `alert` on the one CI-health issue and return its number: find or make the issue, write or
/// edit the gate's comment, then rewrite the body and assignees from the comments `trusted` wrote.
///
/// Reports from different gates run at the same time, so nothing here assumes it is alone: the body
/// is built from the comments as they are after this report's own, and rebuilt (up to
/// `SETTLE_ROUNDS` times) while a report that landed in the meantime changes them, so the last
/// writer's body holds every gate's state.
pub fn record(
    gh: &mut dyn Github,
    gates: &BTreeMap<String, Gate>,
    alert: &Alert<'_>,
    trusted: &str,
) -> Result<u64, String> {
    let Some(gate) = gates.get(alert.gate) else {
        return Err(format!(
            "no gate `{}` in {}",
            alert.gate,
            crate::gates::REGISTRY
        ));
    };
    if gate.alerts != "ci-health" {
        return Err(format!(
            "gate `{}` alerts on `{}`, not on the CI-health issue",
            alert.gate, gate.alerts
        ));
    }
    let issue = the_issue(gh, gates)?;
    let comments = gh.comments(issue)?;
    let previous = own_reports(&comments, trusted)
        .into_iter()
        .find(|(_, g, _)| g == alert.gate);
    let was_failing = matches!(previous, Some((_, _, State::Failing)));
    let body = render_comment(alert, was_failing);
    match previous {
        Some((existing, _, _)) => gh.update_comment(existing.id, &body)?,
        None => gh.create_comment(issue, &body)?,
    }
    for _ in 0..SETTLE_ROUNDS {
        let states = states_of(&gh.comments(issue)?, trusted);
        gh.update_issue(
            issue,
            &render_body(gates, &states),
            &failing_owners(gates, &states),
        )?;
        if states_of(&gh.comments(issue)?, trusted) == states {
            break;
        }
    }
    Ok(issue)
}

/// `epoch_secs` as `YYYY-MM-DDTHH:MM:SSZ`, so a report is timed without a date crate.
pub fn iso_utc(epoch_secs: u64) -> String {
    let (days, rem) = (epoch_secs / 86_400, epoch_secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

/// The real GitHub, over the `gh` CLI for `repo` (`owner/name`).
pub struct GhCli {
    pub repo: String,
    /// The `gh` program: `"gh"`, or a stand-in for a test.
    pub program: String,
}

impl GhCli {
    /// One `gh api` call; `body` is sent as JSON. Returns stdout.
    fn api(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<String, String> {
        let mut cmd = Command::new(&self.program);
        cmd.args(["api", "-X", method, path]);
        if body.is_some() {
            cmd.args(["--input", "-"]);
        }
        cmd.stdin(if body.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cannot run `gh api {method} {path}`: {e}"))?;
        if let (Some(body), Some(mut stdin)) = (body, child.stdin.take()) {
            stdin
                .write_all(body.to_string().as_bytes())
                .map_err(|e| format!("cannot send the request body: {e}"))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| format!("`gh api {method} {path}` failed: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(format!(
                "`gh api {method} {path}` failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }

    /// Parse concatenated JSON values (one per page or per result). An unparsable response is an
    /// error: reading it as "nothing there" would make a second issue or comment every run.
    fn values(text: &str) -> Result<Vec<serde_json::Value>, String> {
        serde_json::Deserializer::from_str(text)
            .into_iter::<serde_json::Value>()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("GitHub's response is not JSON ({e}): {}", text.trim()))
    }
}

impl Github for GhCli {
    fn find_issue(&mut self) -> Result<Option<u64>, String> {
        let path = format!(
            "repos/{}/issues?labels={LABEL}&state=open&sort=created&direction=asc&per_page=30",
            self.repo
        );
        let pages = Self::values(&self.api("GET", &path, None)?)?;
        // The issues endpoint lists pull requests too; a labelled one is not the issue.
        Ok(pages
            .iter()
            .filter_map(|p| p.as_array())
            .flatten()
            .find(|i| i.get("pull_request").is_none())
            .and_then(|i| i["number"].as_u64()))
    }

    fn close_issue(&mut self, number: u64) -> Result<(), String> {
        self.api(
            "PATCH",
            &format!("repos/{}/issues/{number}", self.repo),
            Some(&serde_json::json!({ "state": "closed", "state_reason": "not_planned" })),
        )
        .map(drop)
    }

    fn create_issue(&mut self, body: &str, assignees: &[String]) -> Result<u64, String> {
        // The label may already exist (a 422): that is the common case and not an error.
        let _ = self.api(
            "POST",
            &format!("repos/{}/labels", self.repo),
            Some(&serde_json::json!({
                "name": LABEL,
                "color": "d93f0b",
                "description": "The one tracking issue for CI gates that do not block a pull request",
            })),
        );
        let out = self.api(
            "POST",
            &format!("repos/{}/issues", self.repo),
            Some(&serde_json::json!({
                "title": TITLE, "body": body, "labels": [LABEL], "assignees": assignees,
            })),
        )?;
        Self::values(&out)?
            .first()
            .and_then(|v| v["number"].as_u64())
            .ok_or_else(|| "the new issue came back without a number".to_string())
    }

    fn update_issue(
        &mut self,
        number: u64,
        body: &str,
        assignees: &[String],
    ) -> Result<(), String> {
        self.api(
            "PATCH",
            &format!("repos/{}/issues/{number}", self.repo),
            Some(&serde_json::json!({ "body": body, "assignees": assignees })),
        )
        .map(drop)
    }

    fn comments(&mut self, issue: u64) -> Result<Vec<Comment>, String> {
        let path = format!("repos/{}/issues/{issue}/comments?per_page=100", self.repo);
        let out = Command::new(&self.program)
            .args(["api", "--paginate", &path])
            .output()
            .map_err(|e| format!("cannot run `gh api --paginate {path}`: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "`gh api --paginate {path}` failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(Self::values(&String::from_utf8_lossy(&out.stdout))?
            .iter()
            .filter_map(|p| p.as_array())
            .flatten()
            .filter_map(|c| {
                Some(Comment {
                    id: c["id"].as_u64()?,
                    author: c["user"]["login"].as_str()?.to_string(),
                    body: c["body"].as_str()?.to_string(),
                })
            })
            .collect())
    }

    fn create_comment(&mut self, issue: u64, body: &str) -> Result<(), String> {
        self.api(
            "POST",
            &format!("repos/{}/issues/{issue}/comments", self.repo),
            Some(&serde_json::json!({ "body": body })),
        )
        .map(drop)
    }

    fn update_comment(&mut self, id: u64, body: &str) -> Result<(), String> {
        self.api(
            "PATCH",
            &format!("repos/{}/issues/comments/{id}", self.repo),
            Some(&serde_json::json!({ "body": body })),
        )
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOT: &str = "github-actions[bot]";

    #[derive(Default)]
    struct Fake {
        issues: Vec<(u64, String, Vec<String>, bool)>,
        comments: Vec<(u64, u64, String, String)>,
        next: u64,
        /// An issue another report makes between this one's lookup and its own creation.
        racing_issue: bool,
        /// A comment another report writes right after this one's first body update.
        landing_comment: Option<String>,
    }

    impl Fake {
        fn open(&self) -> Vec<&(u64, String, Vec<String>, bool)> {
            self.issues.iter().filter(|i| i.3).collect()
        }
    }

    impl Github for Fake {
        fn find_issue(&mut self) -> Result<Option<u64>, String> {
            Ok(self.issues.iter().filter(|i| i.3).map(|i| i.0).min())
        }
        fn close_issue(&mut self, n: u64) -> Result<(), String> {
            self.issues.iter_mut().find(|i| i.0 == n).unwrap().3 = false;
            Ok(())
        }
        fn create_issue(&mut self, body: &str, assignees: &[String]) -> Result<u64, String> {
            if std::mem::take(&mut self.racing_issue) {
                self.next += 1;
                self.issues.push((self.next, String::new(), vec![], true));
            }
            self.next += 1;
            self.issues
                .push((self.next, body.into(), assignees.to_vec(), true));
            Ok(self.next)
        }
        fn update_issue(&mut self, n: u64, body: &str, a: &[String]) -> Result<(), String> {
            let i = self.issues.iter_mut().find(|i| i.0 == n).unwrap();
            (i.1, i.2) = (body.into(), a.to_vec());
            if let Some(late) = self.landing_comment.take() {
                self.next += 1;
                self.comments.push((n, self.next, BOT.into(), late));
            }
            Ok(())
        }
        fn comments(&mut self, issue: u64) -> Result<Vec<Comment>, String> {
            Ok(self
                .comments
                .iter()
                .filter(|c| c.0 == issue)
                .map(|c| Comment {
                    id: c.1,
                    author: c.2.clone(),
                    body: c.3.clone(),
                })
                .collect())
        }
        fn create_comment(&mut self, issue: u64, body: &str) -> Result<(), String> {
            self.next += 1;
            self.comments
                .push((issue, self.next, BOT.into(), body.into()));
            Ok(())
        }
        fn update_comment(&mut self, id: u64, body: &str) -> Result<(), String> {
            self.comments.iter_mut().find(|c| c.1 == id).unwrap().3 = body.into();
            Ok(())
        }
    }

    fn gates() -> BTreeMap<String, Gate> {
        let g = |owner: &str, alerts: &str| Gate {
            owner: owner.into(),
            cadence: "daily".into(),
            blocking: false,
            alerts: alerts.into(),
            workflow: "w.yml".into(),
            jobs: vec!["j".into()],
            self_reported: false,
        };
        BTreeMap::from([
            ("codeql".to_string(), g("ann", "ci-health")),
            ("fuzz".to_string(), g("bob", "ci-health")),
            ("ci-green".to_string(), g("ann", "pull-request")),
        ])
    }

    fn alert<'a>(gate: &'a str, state: State, at: &'a str) -> Alert<'a> {
        Alert {
            gate,
            state,
            url: Some("https://example/run/1"),
            note: None,
            at,
        }
    }

    #[test]
    fn the_first_alert_makes_the_issue_and_the_gates_comment() {
        let mut gh = Fake::default();
        let n = record(&mut gh, &gates(), &alert("fuzz", State::Failing, "t1"), BOT).unwrap();
        assert_eq!(gh.issues.len(), 1);
        assert_eq!(gh.comments.len(), 1);
        assert!(gh.comments[0].3.contains("`fuzz` is failing"));
        assert!(gh.comments[0].3.contains("https://example/run/1"));
        let (num, body, assignees, _) = &gh.issues[0];
        assert_eq!(*num, n);
        assert!(
            body.contains("| `fuzz` | @bob | daily | **failing** |"),
            "{body}"
        );
        assert!(
            body.contains("| `codeql` | @ann | daily | no report yet |"),
            "{body}"
        );
        assert_eq!(assignees, &["bob".to_string()]);
    }

    #[test]
    fn a_second_alert_for_the_same_gate_edits_in_place() {
        let mut gh = Fake::default();
        record(&mut gh, &gates(), &alert("fuzz", State::Failing, "t1"), BOT).unwrap();
        record(&mut gh, &gates(), &alert("fuzz", State::Failing, "t2"), BOT).unwrap();
        assert_eq!(gh.issues.len(), 1, "one issue");
        assert_eq!(gh.comments.len(), 1, "one comment per gate");
        assert!(gh.comments[0].3.contains("reported t2"));
    }

    #[test]
    fn each_gate_has_its_own_comment_on_the_same_issue() {
        let mut gh = Fake::default();
        let a = record(&mut gh, &gates(), &alert("fuzz", State::Failing, "t1"), BOT).unwrap();
        let b = record(
            &mut gh,
            &gates(),
            &alert("codeql", State::Failing, "t2"),
            BOT,
        )
        .unwrap();
        assert_eq!(a, b);
        assert_eq!(gh.comments.len(), 2);
        let (_, body, assignees, _) = &gh.issues[0];
        assert!(body.contains("`fuzz` | @bob | daily | **failing**"));
        assert!(body.contains("`codeql` | @ann | daily | **failing**"));
        assert_eq!(assignees, &["ann".to_string(), "bob".to_string()]);
    }

    #[test]
    fn a_recovery_strikes_the_comment_through_and_unassigns() {
        let mut gh = Fake::default();
        record(&mut gh, &gates(), &alert("fuzz", State::Failing, "t1"), BOT).unwrap();
        record(&mut gh, &gates(), &alert("fuzz", State::Passing, "t2"), BOT).unwrap();
        assert_eq!(gh.comments.len(), 1);
        assert!(gh.comments[0].3.contains("~~`fuzz` was failing~~"));
        assert!(gh.comments[0].3.contains("Passing again"));
        let (_, body, assignees, _) = &gh.issues[0];
        assert!(body.contains("`fuzz` | @bob | daily | passing"), "{body}");
        assert!(assignees.is_empty(), "{assignees:?}");
    }

    #[test]
    fn a_gate_that_was_never_failing_is_not_passing_again() {
        let mut gh = Fake::default();
        // A first report that is already passing, then another: neither is a recovery.
        for at in ["t1", "t2"] {
            record(&mut gh, &gates(), &alert("fuzz", State::Passing, at), BOT).unwrap();
            assert_eq!(gh.comments.len(), 1);
            let text = &gh.comments[0].3;
            assert!(text.contains("**`fuzz` is passing**"), "{text}");
            assert!(
                !text.contains("was failing") && !text.contains("Passing again"),
                "{text}"
            );
        }
        // After a failure the recovery is struck through as before, and a later passing report is plain.
        record(&mut gh, &gates(), &alert("fuzz", State::Failing, "t3"), BOT).unwrap();
        record(&mut gh, &gates(), &alert("fuzz", State::Passing, "t4"), BOT).unwrap();
        assert!(gh.comments[0].3.contains("~~`fuzz` was failing~~"));
        record(&mut gh, &gates(), &alert("fuzz", State::Passing, "t5"), BOT).unwrap();
        assert!(
            gh.comments[0].3.contains("**`fuzz` is passing**"),
            "{}",
            gh.comments[0].3
        );
    }

    #[test]
    fn an_unknown_gate_and_the_required_gate_are_refused() {
        let mut gh = Fake::default();
        let err = record(&mut gh, &gates(), &alert("nope", State::Failing, "t"), BOT).unwrap_err();
        assert!(err.contains("no gate `nope`"), "{err}");
        let err = record(
            &mut gh,
            &gates(),
            &alert("ci-green", State::Failing, "t"),
            BOT,
        )
        .unwrap_err();
        assert!(err.contains("not on the CI-health issue"), "{err}");
        assert!(gh.issues.is_empty(), "nothing is made for a refused alert");
    }

    /// A marker anyone can type must neither set a gate's state nor be edited as the gate's comment.
    #[test]
    fn a_marker_planted_by_someone_else_is_ignored() {
        let mut gh = Fake::default();
        record(&mut gh, &gates(), &alert("fuzz", State::Failing, "t1"), BOT).unwrap();
        // Before the gate's own comment, and for a gate that has not reported.
        gh.comments.insert(
            0,
            (1, 900, "mallory".into(), marker("fuzz", State::Passing)),
        );
        gh.comments
            .push((1, 901, "mallory".into(), marker("codeql", State::Failing)));
        record(&mut gh, &gates(), &alert("fuzz", State::Failing, "t2"), BOT).unwrap();
        let mallory: Vec<&str> = gh
            .comments
            .iter()
            .filter(|c| c.2 == "mallory")
            .map(|c| c.3.as_str())
            .collect();
        assert_eq!(
            mallory,
            [
                marker("fuzz", State::Passing),
                marker("codeql", State::Failing)
            ],
            "a stranger's comment is never edited"
        );
        let own: Vec<_> = gh.comments.iter().filter(|c| c.2 == BOT).collect();
        assert_eq!(
            own.len(),
            1,
            "the sink's own comment is the only one it keeps"
        );
        assert!(own[0].3.contains("reported t2"));
        let body = &gh.issues[0].1;
        assert!(
            body.contains("`fuzz` | @bob | daily | **failing**"),
            "{body}"
        );
        assert!(
            body.contains("`codeql` | @ann | daily | no report yet"),
            "{body}"
        );
    }

    /// Two first reports that each find no issue each make one; the lowest number stays.
    #[test]
    fn a_duplicate_issue_from_a_concurrent_first_report_is_closed() {
        let mut gh = Fake {
            racing_issue: true,
            ..Fake::default()
        };
        let n = record(&mut gh, &gates(), &alert("fuzz", State::Failing, "t1"), BOT).unwrap();
        assert_eq!(n, 1, "the lower-numbered issue is the one");
        assert_eq!(gh.open().len(), 1, "the other is closed");
        assert!(gh.comments.iter().all(|c| c.0 == 1));
        assert!(
            gh.issues[0]
                .1
                .contains("`fuzz` | @bob | daily | **failing**")
        );
    }

    /// A report that lands while this one rewrites the body is in the body when this call returns.
    #[test]
    fn a_report_that_lands_during_the_write_is_not_lost_from_the_body() {
        let late = render_comment(&alert("codeql", State::Failing, "t0"), false);
        let mut gh = Fake {
            landing_comment: Some(late),
            ..Fake::default()
        };
        record(&mut gh, &gates(), &alert("fuzz", State::Failing, "t1"), BOT).unwrap();
        let (_, body, assignees, _) = &gh.issues[0];
        assert!(
            body.contains("`fuzz` | @bob | daily | **failing**"),
            "{body}"
        );
        assert!(
            body.contains("`codeql` | @ann | daily | **failing**"),
            "{body}"
        );
        assert_eq!(assignees, &["ann".to_string(), "bob".to_string()]);
    }

    #[test]
    fn the_body_lists_only_the_gates_that_report_here() {
        let body = render_body(&gates(), &BTreeMap::new());
        assert!(body.contains("`codeql`") && body.contains("`fuzz`"));
        assert!(!body.contains("`ci-green`"), "{body}");
    }

    #[test]
    fn a_marker_round_trips_and_a_foreign_comment_has_none() {
        let m = marker("fuzz", State::Failing);
        assert_eq!(
            read_marker(&format!("{m}\nbody")),
            Some(("fuzz".into(), State::Failing))
        );
        assert_eq!(read_marker("a person's note"), None);
    }

    #[test]
    fn a_response_that_is_not_json_is_an_error_not_an_empty_answer() {
        assert!(GhCli::values("<html>502 Bad Gateway</html>").is_err());
        assert_eq!(
            GhCli::values("[1][2]").unwrap().len(),
            2,
            "pages are concatenated"
        );
        assert!(GhCli::values("").unwrap().is_empty());
    }

    #[test]
    fn epoch_seconds_become_an_iso_time() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(1_796_169_600), "2026-12-02T00:00:00Z");
        assert_eq!(iso_utc(951_782_400 + 86_399), "2000-02-29T23:59:59Z");
    }
}
