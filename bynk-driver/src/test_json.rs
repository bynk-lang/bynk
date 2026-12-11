//! v0.59: the `bynk test --format json` result model, plus the parser that
//! folds the runner's NDJSON event stream into it.
//!
//! The generated `tests/main.ts` runner emits one JSON event per line when
//! `BYNK_TEST_FORMAT=ndjson` (an **internal** protocol — proposal v0.59,
//! Decision 2); `run_test` captures that stream and renders the single pinned
//! **document** below. The document is built from `#[derive(Serialize)]` structs
//! in **declaration order** — field order *is* the contract (the discipline
//! `bynk/src/report.rs` calls out); we never use `serde_json::json!`, so a
//! `preserve_order` feature enabled elsewhere in a build can't reorder it.
//!
//! There are three terminal states, distinguished by the consumer on the
//! presence/`kind` of `error`:
//! - **normal** — `suites` present, no `error` (may have `failed > 0`);
//! - **compile** — the project never compiled: no `suites`, `error.kind ==
//!   "compile"` carrying the `bynk` diagnostic lines;
//! - **runtime** — the runner started then died before `run-end`: the observed
//!   `suites` prefix *and* `error.kind == "runtime"` with the captured stderr.
//!
//! `bynk test --mutate --format json` adds a `mutation` block to the document (built in
//! `mutate.rs`); its `timing` entry (#5302) is the typed [`MutationTiming`] below, additive and
//! wall-clock, so every comparison of two reports leaves it out.
//!
//! Two more `error.kind`s are additive: `"timeout"` (a `--mutate` run killed at
//! its deadline) and `"no_tests"` (`--require-tests` on a project with none).

use crate::emsg;
use serde::Serialize;

/// The pinned `bynk test --format json` document.
#[derive(Debug, PartialEq, Serialize)]
pub struct TestRun {
    pub passed: u32,
    pub failed: u32,
    /// #2138: the cases a remote run skipped (`--skip-unsupported`). Absent
    /// when zero, so every other document's layout is unchanged.
    #[serde(skip_serializing_if = "is_zero")]
    pub skipped: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suites: Option<Vec<Suite>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<TestError>,
    /// #854: the optional coverage block, present only for a `--coverage` run
    /// that produced attributable lines. Last field, so every existing
    /// document's byte layout is unchanged when it is absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coverage: Option<Coverage>,
    /// #2138: where the `system` suites ran — `"remote:<target>"` under
    /// `--against`. Absent for an in-process run. Last field, so every
    /// existing document's layout is unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    /// #2842: what the run did to the project's snapshots — written, updated and
    /// obsolete counts. Absent for a project with no snapshot. Last field, so
    /// every existing document's byte layout is unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshots: Option<crate::snapshots::Counts>,
    /// #3585: the value a `bynk eval` snippet ended in. Absent for every run
    /// that is not an evaluation. Last field, so every existing document's byte
    /// layout is unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eval: Option<EvalValue>,
    /// #3776: the outcome of each `expect` a `bynk eval` snippet ran, in order, with its position
    /// in the file the snippet was built into. Absent when there are none. Last field.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub expectations: Vec<EvalExpectation>,
}

/// #3776: one `expect` a `bynk eval` snippet ran (an `eval-expect` event of the runner's stream).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EvalExpectation {
    /// `path:line:col` of the statement, in the file the snippet was built into.
    pub location: String,
    /// `expect <predicate>`, as written.
    pub text: String,
    pub passed: bool,
    /// The failure's message, with its position line; absent when it passed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// #3585: what a `bynk eval` snippet evaluated to: the wire shape of its final
/// expression (what `Json.encode` gives it) and that expression's type.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EvalValue {
    /// Absent when the value has no wire shape to report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
    #[serde(rename = "type")]
    pub ty: String,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The `coverage` block: whole-run totals plus one entry per measured `.bynk`
/// file, keyed by project-relative path. Attributed to `.bynk` source lines, not
/// emitted `.ts`/`.js` (issue #854); generated glue with no source origin is
/// out-of-scope, never counted.
#[derive(Debug, PartialEq, Serialize)]
pub struct Coverage {
    /// Covered executable lines across every measured file.
    pub covered: u32,
    /// Total executable lines across every measured file.
    pub lines: u32,
    /// Whole-run percentage (0–100), rounded.
    pub percent: u32,
    pub files: Vec<FileCoverage>,
    /// #5281: present when the run included `system` cases, whose Workers' lines are not
    /// counted. Additive and last; absent otherwise, so every other document keeps its layout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unmeasured: Option<Unmeasured>,
}

/// #5281: what the coverage figures leave out.
#[derive(Debug, PartialEq, Serialize)]
pub struct Unmeasured {
    /// How many `system` cases the run included.
    pub system_cases: u32,
    /// The sentence the text report prints.
    pub note: String,
}

/// One measured `.bynk` file's line coverage.
#[derive(Debug, PartialEq, Serialize)]
pub struct FileCoverage {
    pub path: String,
    pub covered: u32,
    pub lines: u32,
    pub percent: u32,
    /// Uncovered executable lines, 1-based and ascending.
    pub uncovered: Vec<u32>,
    /// #2104: covered executable lines, 1-based and ascending. With
    /// `uncovered`, every executable line, so an editor can mark both. Named
    /// `covered_lines` because `covered` is already the count. Additive and
    /// last, so a consumer that predates it is unaffected.
    pub covered_lines: Vec<u32>,
}

impl From<&crate::coverage::CoverageReport> for Coverage {
    fn from(r: &crate::coverage::CoverageReport) -> Self {
        Coverage {
            covered: r.total_covered(),
            lines: r.total_lines(),
            percent: r.total_percent(),
            files: r
                .files
                .iter()
                .map(|f| FileCoverage {
                    path: f.path.clone(),
                    covered: f.covered,
                    lines: f.total,
                    percent: crate::coverage::percent(f.covered, f.total),
                    uncovered: f.uncovered.clone(),
                    covered_lines: f.covered_lines.clone(),
                })
                .collect(),
            unmeasured: crate::coverage::system_cases_note(r.system_cases).map(|note| Unmeasured {
                system_cases: r.system_cases,
                note,
            }),
        }
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Suite {
    pub name: String,
    pub kind: String,
    pub cases: Vec<Case>,
    /// #5214: the contracted functions the runner does not attack, each with why — listed,
    /// not cases and not counted. Absent when there are none, so every document that has
    /// none keeps its layout. Attached from the compile's table, like a case's tier.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guard_only: Vec<GuardOnlyEntry>,
    /// #5219: lines written while no case of the suite was open, which no case can claim (a
    /// Worker's detached work that outlived its case). Appended last; absent when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unattributed_logs: Vec<LogLine>,
}

/// #5219: one console line a case wrote: the `console` method it used (`debug`, `info`, `log`,
/// `warn`, `error`) and its text, an object rendered as one line of JSON.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogLine {
    pub level: String,
    pub text: String,
    /// On an unattributed line, the case that caused it, when the runner could tell (a line
    /// from an earlier, already-reported case's own async work).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub case: Option<String>,
}

/// #5219: the `logs` array of a runner event, or `None` when it is absent or empty.
pub(crate) fn log_lines(value: &serde_json::Value) -> Option<Vec<LogLine>> {
    let lines: Vec<LogLine> = value
        .as_array()?
        .iter()
        .map(|l| LogLine {
            level: str_field(l, "level"),
            text: str_field(l, "text"),
            case: l.get("case").and_then(|c| c.as_str()).map(str::to_string),
        })
        .collect();
    (!lines.is_empty()).then_some(lines)
}

/// #5214: the compile's guard-only functions, as a document lists them.
pub(crate) fn guard_only_entries(list: &[crate::project::GuardOnly]) -> Vec<GuardOnlyEntry> {
    list.iter()
        .map(|g| GuardOnlyEntry {
            name: format!("contract {}", g.function),
            reason: g.reason.clone(),
        })
        .collect()
}

/// #5214: one contracted function the runner does not attack.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GuardOnlyEntry {
    /// The line's name for it, as a case's would be: `contract total`.
    pub name: String,
    /// Why, as `a record parameter` or `an effectful return`.
    pub reason: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Case {
    pub name: String,
    /// `"pass"` / `"fail"` from a run, `"skipped"` for a case a remote run
    /// skipped (#2138), or `"discovered"` in a `--no-run`
    /// discovery document (the case was listed, not executed).
    pub outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
    /// #2138 (track §3.6): how often `--settle` retried the case's `expect`s
    /// in a remote run. Absent when it wasn't retried.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
    /// #3437: how many failures a detached effect (`e.detach()`) reported while the
    /// case ran, each a fault or an `Err`. A report does not fail the case, as on
    /// Workers (ADR 0478), so the count is how a noisy detach shows up. Absent when
    /// none was reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detached_failures: Option<u32>,
    /// The case's effective tier, `"unit"`, `"integration"` or `"system"`
    /// (ADR 0153), attached from the compile's case table: the suite `kind`
    /// follows the module name and cannot say it. Appended last and omitted when
    /// absent (a property has none), so a document without it keeps its layout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    /// A failed generative case: `"property"` or `"history"`. Set with `seed`,
    /// whatever the failure was, because a draw depends on the seed even when the
    /// body threw something that is not an assertion. Follows `tier`; see the ADR
    /// for appending optional `Case` fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The run's root seed, as the `0x…` text `--seed` accepts. With `--case`, it
    /// reproduces the failed case's stream.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<String>,
    /// The shrunk counterexample as the runner rendered it (`p = 73`, or the
    /// shrunk sequence of a history), when shrinking produced one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<String>,
    /// #2272: the invariant or transition a violated case named, when a violation
    /// failed it. Appended after `counterexample`; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub violation: Option<Violation>,
    /// #2272: the steps of a failed history that an agent refused, each with the
    /// declaration that refused it. A refusal is data on the step, not a failure of
    /// its own, so `violation` does not say it. Appended after `violation`; absent
    /// when no step was refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusals: Option<Vec<Refusal>>,
    /// #2461: where the case came from, `"doc"` for a doc-comment example marked
    /// `bynk test`. Appended after `refusals` and absent for every other case, so a
    /// document without doc examples keeps its layout; a reader treats a missing
    /// `origin` as an ordinary `case`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// #2685: the warnings a smoke case raised, which do not fail it. Appended
    /// after `origin` (and so before the stream's `durationMs`) and absent when
    /// the case raised none, so every other document keeps its layout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<Warning>>,
    /// #3980: the whole value a failed `expect <subject> is …` (or `expect false` in a
    /// `match` arm) tested, as `Json.encode` writes it. The message carries it too,
    /// cut at 2,000 characters. Appended after `warnings` and absent otherwise, so a
    /// document without one keeps its layout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<String>,
    /// #5217: the leaves of a failed `&&`, `||` or `implies` that failed (their source, in
    /// order), when the case's `expect` was such a predicate. The message carries the full
    /// report. Appended after `actual` and absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<Vec<String>>,
    /// #5217: the operand places of the failed leaves, with their values as the message shows
    /// them. Appended after `failed` and absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operands: Option<Vec<Operand>>,
    /// #5225: how many cases a generative property asked for, and how many ran (a `where`
    /// that rejects draws can leave `ran` short of `cases`). Appended after `actual`; absent
    /// for every case that is not a property.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cases: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ran: Option<u32>,
    /// #5262: what a passing history property's generated steps reached, per handler: how many
    /// steps of it were generated and how many changed the agent's state. Appended after `ran`;
    /// absent for every case that is not a history property.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reached: Option<Vec<Reached>>,
    /// #5219: what the case wrote to the console (the Worker's `Logger.*` and `console.*`), in
    /// the order it wrote it. Appended after `actual`, `cases` and `ran`; absent when the case wrote nothing, so a
    /// document without logs keeps its layout. The human report shows them under a failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logs: Option<Vec<LogLine>>,
    /// How long the case ran, in milliseconds, as its module measured it (#2267
    /// stage 2). Never part of the JSON document, which stays deterministic; the
    /// `ndjson` stream's `case` event carries it, last.
    #[serde(skip)]
    pub duration_ms: Option<f64>,
}

/// #5217: a place a failed compound `expect` read, and the value it held.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Operand {
    pub expr: String,
    pub value: String,
}

/// #5262: one handler of a passing history property: the steps of it that were generated, and
/// how many of those changed the agent's state.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reached {
    pub handler: String,
    pub steps: u32,
    pub changed: u32,
}

/// #5262: the `reached` handlers of a history property, as the emitted document carries them.
pub fn reached_from_json(value: &serde_json::Value) -> Option<Vec<Reached>> {
    let items = value.get("reached")?.as_array()?;
    Some(
        items
            .iter()
            .map(|r| Reached {
                handler: str_field(r, "handler"),
                steps: u32_opt(r, "steps").unwrap_or(0),
                changed: u32_opt(r, "changed").unwrap_or(0),
            })
            .collect(),
    )
}

/// #5217: the `failed` leaves of a case, as the emitted document carries them.
pub fn failed_from_json(value: &serde_json::Value) -> Option<Vec<String>> {
    let items = value.get("failed")?.as_array()?;
    Some(
        items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
    )
}

/// #5217: the `operands` of a case, as the emitted document carries them.
pub fn operands_from_json(value: &serde_json::Value) -> Option<Vec<Operand>> {
    let items = value.get("operands")?.as_array()?;
    Some(
        items
            .iter()
            .map(|o| Operand {
                expr: str_field(o, "expr"),
                value: str_field(o, "value"),
            })
            .collect(),
    )
}

/// #2685: a warning a case raised without failing: a smoke case's answer
/// (`bynk.test.smoke_undeclared_status`) outside the statuses its route's handler
/// can return.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Warning {
    pub code: String,
    /// The route, as `METHOD /path`.
    pub route: String,
    /// The status the route answered.
    pub status: u16,
    /// The statuses its handler declares, ascending.
    pub declared: Vec<u16>,
    /// The warning as a sentence, as it is written to stderr.
    pub message: String,
}

impl Warning {
    /// The warning a runner `warning` event describes; `None` for one missing a
    /// field.
    pub(crate) fn from_event(value: &serde_json::Value) -> Option<Warning> {
        Some(Warning {
            code: value.get("code")?.as_str()?.to_string(),
            route: value.get("route")?.as_str()?.to_string(),
            status: u16::try_from(value.get("status")?.as_u64()?).ok()?,
            declared: value
                .get("declared")?
                .as_array()?
                .iter()
                .filter_map(|n| u16::try_from(n.as_u64()?).ok())
                .collect(),
            message: value.get("message")?.as_str()?.to_string(),
        })
    }

    /// The line a run writes to stderr for this warning.
    pub fn line(&self, program: &str) -> String {
        format!("{program} test: warning[{}]: {}", self.code, self.message)
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Location {
    pub path: String,
    pub line: u32,
    pub col: u32,
}

/// #2272: the declaration a violated invariant or transition names. `kind` is the
/// declaration's own kind, `"invariant"` or `"transition"`, which the name alone
/// cannot say (an invariant and a transition may share one).
#[derive(Debug, PartialEq, Serialize)]
pub struct Violation {
    pub kind: String,
    pub agent: String,
    pub name: String,
    pub location: Option<Location>,
}

/// #2272: a step of a driven history that an agent refused. `index` is the step's
/// position in the shrunk sequence the case reports (from 0), `call` the handler it
/// called, and the rest names the declaration that refused it, as [`Violation`] does.
#[derive(Debug, PartialEq, Serialize)]
pub struct Refusal {
    pub index: u32,
    pub call: String,
    pub kind: String,
    pub agent: String,
    pub name: String,
    pub location: Option<Location>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct TestError {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// `bynk` diagnostic lines (`path:line:col: severity[category]: message`),
    /// for `kind == "compile"`. Empty (and omitted) otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<String>,
    /// Captured stderr from a crashed run, for `kind == "runtime"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
}

impl TestRun {
    /// A normal run with no suites (no tests, or `--no-run`).
    pub fn empty() -> Self {
        TestRun {
            passed: 0,
            failed: 0,
            skipped: 0,
            suites: Some(Vec::new()),
            error: None,
            coverage: None,
            transport: None,
            snapshots: None,
            eval: None,
            expectations: Vec::new(),
        }
    }

    /// Attach a coverage block (`--coverage`, issue #854). A report with no
    /// attributed line is dropped rather than serialising an empty block, so a
    /// coverage run over a project with nothing measurable reads like a normal
    /// run.
    pub fn with_coverage(mut self, report: &crate::coverage::CoverageReport) -> Self {
        // A report that measured nothing is still kept when `system` cases ran: the note says why.
        if !report.is_empty() || report.system_cases > 0 {
            self.coverage = Some(Coverage::from(report));
        }
        self
    }

    /// v0.67: a **discovery** document (`--no-run --format json`) — the suites and
    /// cases the compile retained, listed without running. `passed`/`failed` are
    /// 0 and each case carries `outcome: "discovered"` (see [`Case`]), so the
    /// "every case has an outcome" invariant holds and no consumer mistakes a
    /// listed case for a result. Reconciles against a later run document: same
    /// suite `name`/`kind`, same case `name`s.
    pub fn discovered(suites: Vec<Suite>) -> Self {
        TestRun {
            passed: 0,
            failed: 0,
            skipped: 0,
            suites: Some(suites),
            error: None,
            coverage: None,
            transport: None,
            snapshots: None,
            eval: None,
            expectations: Vec::new(),
        }
    }

    /// The document for a run that could not start or complete outside the
    /// compile step (the runner couldn't be launched, `tsc` rejected the
    /// emitted TS, or the runner died). No suites — use [`ParsedRun::into_document`]
    /// when a partial suite prefix was observed.
    pub fn runtime_error(message: impl Into<String>, stderr: Option<String>) -> Self {
        TestRun {
            passed: 0,
            failed: 0,
            skipped: 0,
            suites: None,
            error: Some(TestError {
                kind: "runtime".to_string(),
                message: Some(message.into()),
                diagnostics: Vec::new(),
                stderr: stderr.filter(|s| !s.trim().is_empty()),
            }),
            coverage: None,
            transport: None,
            snapshots: None,
            eval: None,
            expectations: Vec::new(),
        }
    }

    /// #3068: `tsc` rejected generated TypeScript. The Bynk diagnostics are
    /// `compile`-kind lines like any other; the raw `tsc` text rides in `stderr`.
    pub fn codegen_error(diagnostics: Vec<String>, tsc_output: String) -> Self {
        let mut run = Self::compile_error(diagnostics);
        if let Some(e) = run.error.as_mut() {
            e.stderr = Some(tsc_output).filter(|s| !s.trim().is_empty());
        }
        run
    }

    /// #3069: the document for a run killed after `--mutate`'s per-mutant
    /// timeout. Its own kind, so no consumer reads a timeout from a message.
    pub fn timeout_error(message: impl Into<String>) -> Self {
        let mut run = Self::runtime_error(message, None);
        if let Some(error) = run.error.as_mut() {
            error.kind = "timeout".to_string();
        }
        run
    }

    /// #3087: the document for `--require-tests` on a project with no tests.
    pub fn no_tests_error(message: impl Into<String>) -> Self {
        let mut run = Self::runtime_error(message, None);
        if let Some(error) = run.error.as_mut() {
            error.kind = "no_tests".to_string();
        }
        run
    }

    /// The document for a project that never compiled.
    pub fn compile_error(diagnostics: Vec<String>) -> Self {
        TestRun {
            passed: 0,
            failed: 0,
            skipped: 0,
            suites: None,
            error: Some(TestError {
                kind: "compile".to_string(),
                message: None,
                diagnostics,
                stderr: None,
            }),
            coverage: None,
            transport: None,
            snapshots: None,
            eval: None,
            expectations: Vec::new(),
        }
    }

    /// Attach each case's tier from the compile's case table, matched by suite
    /// and case name (the names the runner reports are the ones discovery lists).
    /// A case the table does not hold keeps whatever tier it has.
    /// #2842: the snapshot counts the document reports.
    pub fn with_snapshots(mut self, counts: Option<crate::snapshots::Counts>) -> Self {
        self.snapshots = counts;
        self
    }

    pub fn with_tiers(mut self, discovered: &[crate::project::DiscoveredSuite]) -> Self {
        for suite in self.suites.iter_mut().flatten() {
            let Some(known) = discovered.iter().find(|d| d.name == suite.name) else {
                continue;
            };
            suite.guard_only = guard_only_entries(&known.guard_only);
            for case in &mut suite.cases {
                let known_case = known.cases.iter().find(|c| c.name == case.name);
                if let Some(tier) = known_case.and_then(|c| c.tier) {
                    case.tier = Some(tier.to_string());
                }
                if known_case.is_some_and(|c| c.doc) {
                    case.origin = Some("doc".to_string());
                }
            }
        }
        self
    }

    /// #2138: fold a remote run into the document — its `transport`, and each
    /// skipped case as an `outcome: "skipped"` case whose `message` is why,
    /// in its suite (a new `integration` suite when none of that name ran).
    pub fn with_remote(mut self, transport: String, skipped: &[(String, String, String)]) -> Self {
        self.transport = Some(transport);
        self.with_skips(skipped)
    }

    /// Every warning the run's cases raised (#2685), in the order they ran.
    pub fn warnings(&self) -> impl Iterator<Item = &Warning> {
        self.suites
            .iter()
            .flatten()
            .flat_map(|s| &s.cases)
            .flat_map(|c| c.warnings.iter().flatten())
    }

    /// Each skipped case as an `outcome: "skipped"` case whose `message` is
    /// why, in its suite: a remote run's (#2138) or a smoke run's (#2658).
    pub fn with_skips(mut self, skipped: &[(String, String, String)]) -> Self {
        if skipped.is_empty() {
            return self;
        }
        self.skipped = u32::try_from(skipped.len()).unwrap_or(u32::MAX);
        let suites = self.suites.get_or_insert_with(Vec::new);
        for (suite, case, reason) in skipped {
            let case = Case {
                name: case.clone(),
                outcome: "skipped".to_string(),
                message: Some(reason.clone()),
                location: None,
                retries: None,
                detached_failures: None,
                // A remote or smoke run skips only `system` cases.
                tier: Some("system".to_string()),
                kind: None,
                seed: None,
                counterexample: None,
                violation: None,
                refusals: None,
                origin: None,
                warnings: None,
                actual: None,
                failed: None,
                operands: None,
                cases: None,
                ran: None,
                reached: None,
                logs: None,
                duration_ms: None,
            };
            match suites.iter_mut().find(|s| &s.name == suite) {
                Some(s) => s.cases.push(case),
                None => suites.push(Suite {
                    name: suite.clone(),
                    kind: "integration".to_string(),
                    cases: vec![case],
                    guard_only: Vec::new(),
                    unattributed_logs: Vec::new(),
                }),
            }
        }
        self
    }

    /// Render to a pretty JSON string (trailing newline). Serde emits struct
    /// fields in declaration order regardless of `preserve_order`.
    pub fn render(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("TestRun serialises");
        s.push('\n');
        s
    }
}

/// The `--suite` and `--case` values a run selected nothing for (#2273), as
/// `run-end` reports them: present only when a filter was given and a value
/// went unmatched. A filter that selects nothing is an error, not a vacuous pass.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Unmatched {
    pub suites: Vec<String>,
    pub cases: Vec<String>,
}

impl Unmatched {
    pub fn is_empty(&self) -> bool {
        self.suites.is_empty() && self.cases.is_empty()
    }

    /// One line per unmatched value, without the `<program> test:` prefix.
    pub fn messages(&self) -> Vec<String> {
        let suites = self
            .suites
            .iter()
            .map(|s| format!("no suite named --suite {s:?}"));
        let cases = self
            .cases
            .iter()
            .map(|c| format!("no case matched --case {c:?}"));
        suites.chain(cases).collect()
    }

    /// Print the error for each unmatched value to stderr, after the run's
    /// usual output, so a consumer still reads the document.
    pub fn report(&self, program: &str) {
        for message in self.messages() {
            emsg!("{program} test: error: {message}");
        }
    }
}

/// The outcome of parsing the runner's NDJSON stream: the suites observed, the
/// running tallies, and whether a `run-end` event was seen (a missing `run-end`
/// means the runner died mid-stream — a crashed/incomplete run).
#[derive(Debug, Default, PartialEq)]
pub struct ParsedRun {
    pub passed: u32,
    pub failed: u32,
    pub suites: Vec<Suite>,
    pub complete: bool,
    /// What a `--suite`/`--case` filter selected nothing for (#2273).
    pub unmatched: Unmatched,
    /// #2842: the runner's snapshot report, when its build takes snapshots.
    pub snapshots: Option<crate::snapshots::Report>,
    /// #3585: the value a `bynk eval` case reported.
    pub eval: Option<EvalValue>,
    /// #3776: the outcome of each `expect` a `bynk eval` case ran.
    pub expectations: Vec<EvalExpectation>,
}

impl ParsedRun {
    /// Fold this parsed stream into the final document. `node_ok` is whether the
    /// runner process exited zero; `stderr` is its captured stderr (used only
    /// for a crashed run). A stream with no `run-end` — or a non-zero exit with
    /// no completion — becomes a `runtime` error carrying the observed prefix.
    pub fn into_document(self, stderr: &str) -> TestRun {
        if self.complete {
            TestRun {
                passed: self.passed,
                failed: self.failed,
                skipped: 0,
                suites: Some(self.suites),
                error: None,
                coverage: None,
                transport: None,
                snapshots: None,
                eval: self.eval,
                expectations: self.expectations,
            }
        } else {
            let trimmed = stderr.trim();
            TestRun {
                passed: self.passed,
                failed: self.failed,
                skipped: 0,
                suites: Some(self.suites),
                error: Some(TestError {
                    kind: "runtime".to_string(),
                    message: Some("the test runner exited before completing".to_string()),
                    diagnostics: Vec::new(),
                    stderr: (!trimmed.is_empty()).then(|| trimmed.to_string()),
                }),
                coverage: None,
                transport: None,
                snapshots: None,
                eval: None,
                expectations: self.expectations,
            }
        }
    }
}

/// Parse the runner's NDJSON stdout into a [`ParsedRun`]. Unparseable or
/// unrecognised lines are skipped (the stream is an internal protocol; a
/// stray line should never abort the whole report).
pub fn parse_ndjson(stdout: &str) -> ParsedRun {
    let mut run = ParsedRun::default();
    // #2685: a `warning` event belongs to the `case` event that follows it. Warnings
    // attach by stream order, which relies on the runner running cases one at a
    // time: a warning raised while a case runs precedes that case's own event.
    let mut pending: Vec<Warning> = Vec::new();
    let mut pending_logs: Option<Vec<LogLine>> = None;
    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match value.get("type").and_then(|t| t.as_str()) {
            Some("suite-begin") => {
                run.suites.push(Suite {
                    name: str_field(&value, "name"),
                    kind: str_field(&value, "kind"),
                    cases: Vec::new(),
                    guard_only: Vec::new(),
                    unattributed_logs: Vec::new(),
                });
            }
            // #5219: a case's console lines precede its `case` event, as a warning does; the lines no
            // case of the suite claimed come before its `suite-end`.
            Some("logs") => pending_logs = value.get("logs").and_then(log_lines),
            Some("suite-logs") => {
                if let Some(suite) = run.suites.last_mut() {
                    suite.unattributed_logs =
                        value.get("logs").and_then(log_lines).unwrap_or_default();
                }
            }
            Some("warning") => pending.extend(Warning::from_event(&value)),
            Some("case") => {
                let mut case = case_from_event(&value);
                case.warnings = (!pending.is_empty()).then(|| std::mem::take(&mut pending));
                case.logs = pending_logs.take();
                if case.outcome == "pass" {
                    run.passed += 1;
                } else {
                    run.failed += 1;
                }
                if let Some(suite) = run.suites.last_mut() {
                    suite.cases.push(case);
                }
            }
            Some("eval-value") => {
                run.eval = Some(EvalValue {
                    value: value.get("value").cloned(),
                    ty: str_field(&value, "valueType"),
                });
            }
            Some("eval-expect") => run.expectations.push(EvalExpectation {
                location: str_field(&value, "location"),
                text: str_field(&value, "text"),
                passed: value.get("passed").and_then(|p| p.as_bool()) == Some(true),
                message: str_opt(&value, "message"),
            }),
            Some("snapshots") => {
                run.snapshots = value
                    .get("files")
                    .map(crate::snapshots::Report::from_files_value);
            }
            Some("run-end") => {
                run.complete = true;
                run.unmatched = unmatched_from_event(&value);
            }
            _ => {}
        }
    }
    run
}

/// The [`Case`] a runner `case` event describes, without its tier (which comes
/// from the compile's case table). Shared by the document parser and the stream.
pub(crate) fn case_from_event(value: &serde_json::Value) -> Case {
    let message = value
        .get("message")
        .and_then(|m| m.as_str())
        .map(str::to_string);
    let location = value
        .get("location")
        .and_then(|l| l.as_str())
        .and_then(parse_location);
    let retries = value
        .get("retries")
        .and_then(serde_json::Value::as_u64)
        .filter(|n| *n > 0)
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    let detached_failures = value
        .get("detached_failures")
        .and_then(serde_json::Value::as_u64)
        .filter(|n| *n > 0)
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    let violation = value.get("violation").map(violation_from_json);
    let refusals = refusals_from_json(value.get("refusals"));
    Case {
        name: str_field(value, "name"),
        outcome: str_field(value, "outcome"),
        message,
        location,
        retries,
        detached_failures,
        tier: None,
        kind: str_opt(value, "kind"),
        seed: str_opt(value, "seed"),
        counterexample: str_opt(value, "counterexample"),
        violation,
        refusals,
        origin: None,
        warnings: None,
        actual: str_opt(value, "actual"),
        failed: failed_from_json(value),
        operands: operands_from_json(value),
        cases: u32_opt(value, "cases"),
        ran: u32_opt(value, "ran"),
        reached: reached_from_json(value),
        logs: None,
        duration_ms: value.get("durationMs").and_then(serde_json::Value::as_f64),
    }
}

/// A location as the ndjson event carries it (`path:line:col`) or the JSON document
/// does (the driver serialises it from [`Location`], as an object).
fn location_from_json(value: &serde_json::Value) -> Option<Location> {
    value.get("location").and_then(|l| match l {
        serde_json::Value::String(s) => parse_location(s),
        serde_json::Value::Object(_) => Some(Location {
            path: str_field(l, "path"),
            line: l
                .get("line")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as u32,
            col: l
                .get("col")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as u32,
        }),
        _ => None,
    })
}

/// #2272: a runner `violation` object, as the case event and the document carry it.
pub(crate) fn violation_from_json(value: &serde_json::Value) -> Violation {
    Violation {
        kind: str_field(value, "kind"),
        agent: str_field(value, "agent"),
        name: str_field(value, "name"),
        location: location_from_json(value),
    }
}

/// #2685: a case's `warnings` array, as the document carries it. A malformed
/// entry is dropped, and an array left empty is absent.
pub(crate) fn warnings_from_json(value: Option<&serde_json::Value>) -> Option<Vec<Warning>> {
    let warnings: Vec<Warning> = value?
        .as_array()?
        .iter()
        .filter_map(Warning::from_event)
        .collect();
    (!warnings.is_empty()).then_some(warnings)
}

/// #2272: a runner `refusals` array, as the case event and the document carry it. A
/// malformed entry is dropped, and an array left empty is absent.
pub(crate) fn refusals_from_json(value: Option<&serde_json::Value>) -> Option<Vec<Refusal>> {
    let refusals: Vec<Refusal> = value?
        .as_array()?
        .iter()
        .filter_map(|r| {
            Some(Refusal {
                index: u32::try_from(r.get("index")?.as_u64()?).ok()?,
                call: r.get("call")?.as_str()?.to_string(),
                kind: r.get("kind")?.as_str()?.to_string(),
                agent: r.get("agent")?.as_str()?.to_string(),
                name: r.get("name")?.as_str()?.to_string(),
                location: location_from_json(r),
            })
        })
        .collect();
    (!refusals.is_empty()).then_some(refusals)
}

/// The values a runner `run-end` event reports as selecting nothing (#2273).
pub(crate) fn unmatched_from_event(value: &serde_json::Value) -> Unmatched {
    let Some(unmatched) = value.get("unmatched") else {
        return Unmatched::default();
    };
    let strings = |key: &str| -> Vec<String> {
        unmatched
            .get(key)
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    Unmatched {
        suites: strings("suites"),
        cases: strings("cases"),
    }
}

fn str_opt(value: &serde_json::Value, key: &str) -> Option<String> {
    value.get(key).and_then(|v| v.as_str()).map(str::to_string)
}

fn u32_opt(value: &serde_json::Value, key: &str) -> Option<u32> {
    value
        .get(key)
        .and_then(serde_json::Value::as_u64)
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}

fn str_field(value: &serde_json::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

/// Split a `path:line:col` location string into structured fields. Returns
/// `None` for anything that isn't that shape (e.g. the `"unknown"` fallback a
/// non-assertion throw carries), so such a failure keeps its message but offers
/// no click-through. Splits from the right, so a path containing `:` is safe.
fn parse_location(s: &str) -> Option<Location> {
    let (rest, col) = s.rsplit_once(':')?;
    let (path, line) = rest.rsplit_once(':')?;
    let line: u32 = line.parse().ok()?;
    let col: u32 = col.parse().ok()?;
    if path.is_empty() {
        return None;
    }
    Some(Location {
        path: path.to_string(),
        line,
        col,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warning_event_belongs_to_the_case_that_follows_it() {
        let stream = concat!(
            r#"{"type":"suite-begin","name":"s","kind":"integration","tests":2}"#,
            "\n",
            r#"{"type":"warning","code":"bynk.test.smoke_undeclared_status","route":"GET /a","status":409,"declared":[200,404],"message":"m"}"#,
            "\n",
            r#"{"type":"case","suite":"s","name":"one","outcome":"pass"}"#,
            "\n",
            r#"{"type":"case","suite":"s","name":"two","outcome":"pass"}"#,
            "\n",
            r#"{"type":"run-end","passed":2,"failed":0}"#,
            "\n",
        );
        let run = parse_ndjson(stream);
        // A warning does not fail the case it is on.
        assert_eq!((run.passed, run.failed), (2, 0));
        let cases = &run.suites[0].cases;
        let warning = &cases[0].warnings.as_ref().expect("the first case warns")[0];
        assert_eq!(warning.code, "bynk.test.smoke_undeclared_status");
        assert_eq!(warning.route, "GET /a");
        assert_eq!(warning.status, 409);
        assert_eq!(warning.declared, vec![200, 404]);
        assert_eq!(cases[1].warnings, None);
        let doc = run.into_document("").render();
        assert!(
            doc.contains(r#""warnings": ["#) && doc.matches("warnings").count() == 1,
            "{doc}"
        );
    }

    fn known(
        suite: &str,
        cases: &[(&str, Option<&'static str>)],
    ) -> crate::project::DiscoveredSuite {
        crate::project::DiscoveredSuite {
            name: suite.to_string(),
            kind: "unit",
            cases: cases
                .iter()
                .map(|(name, tier)| crate::project::DiscoveredCase {
                    name: (*name).to_string(),
                    location: None,
                    tier: *tier,
                    generative: None,
                    doc: false,
                })
                .collect(),
            skipped: Vec::new(),
            guard_only: Vec::new(),
            envs: Vec::new(),
        }
    }

    /// #5219: a case's `logs` and a suite's `unattributed_logs` are read from the runner's events and
    /// written to the document, `logs` after `actual` and the suite's last; an empty one is omitted.
    #[test]
    fn a_cases_logs_and_a_suites_unattributed_logs_are_carried() {
        let ndjson = concat!(
            r#"{"type":"suite-begin","name":"s","kind":"integration","tests":2}"#,
            "\n",
            r#"{"type":"logs","logs":[{"level":"log","text":"one"},{"level":"error","text":"two"}]}"#,
            "\n",
            r#"{"type":"case","suite":"s","name":"c","outcome":"pass"}"#,
            "\n",
            r#"{"type":"case","suite":"s","name":"quiet","outcome":"pass"}"#,
            "\n",
            r#"{"type":"suite-logs","logs":[{"level":"warn","text":"late","case":"c"}]}"#,
            "\n",
            r#"{"type":"suite-end","name":"s"}"#,
            "\n",
            r#"{"type":"run-end","passed":2,"failed":0}"#,
            "\n",
        );
        let parsed = parse_ndjson(ndjson);
        let suite = &parsed.suites[0];
        assert_eq!(
            suite.cases[0].logs,
            Some(vec![
                LogLine {
                    level: "log".into(),
                    text: "one".into(),
                    case: None
                },
                LogLine {
                    level: "error".into(),
                    text: "two".into(),
                    case: None
                },
            ])
        );
        assert_eq!(suite.cases[1].logs, None, "an empty `logs` is no logs");
        assert_eq!(
            suite.unattributed_logs,
            vec![LogLine {
                level: "warn".into(),
                text: "late".into(),
                case: Some("c".into())
            }]
        );
        let json = serde_json::to_string(suite).unwrap();
        assert!(
            json.contains(r#""logs":[{"level":"log","text":"one"}"#),
            "{json}"
        );
        assert!(
            json.ends_with(r#""unattributed_logs":[{"level":"warn","text":"late","case":"c"}]}"#),
            "{json}"
        );
        assert_eq!(json.matches("\"logs\"").count(), 1, "{json}");
    }

    /// A case's measured duration is read from the runner's event, and is not part of
    /// the document: the JSON document stays deterministic (#2267 stage 2).
    #[test]
    fn a_cases_duration_is_read_but_never_written_to_the_document() {
        let ndjson = concat!(
            r#"{"type":"suite-begin","name":"s","kind":"unit","tests":1}"#,
            "\n",
            r#"{"type":"case","suite":"s","name":"c","outcome":"pass","durationMs":1.5}"#,
            "\n",
            r#"{"type":"suite-end","name":"s"}"#,
            "\n",
            r#"{"type":"run-end","passed":1,"failed":0}"#,
            "\n",
        );
        let parsed = parse_ndjson(ndjson);
        assert_eq!(parsed.suites[0].cases[0].duration_ms, Some(1.5));
        let rendered = parsed.into_document("").render();
        assert!(!rendered.contains("durationMs"), "{rendered}");
    }

    /// #3437: the failures a detached effect reported while a case ran are a count on
    /// the case; zero and absent both leave it out.
    #[test]
    fn a_cases_detached_failures_are_kept_and_zero_is_dropped() {
        let ndjson = concat!(
            r#"{"type":"suite-begin","name":"s","kind":"unit","tests":2}"#,
            "\n",
            r#"{"type":"case","suite":"s","name":"a","outcome":"pass","detached_failures":2}"#,
            "\n",
            r#"{"type":"case","suite":"s","name":"b","outcome":"pass","detached_failures":0}"#,
            "\n",
            r#"{"type":"suite-end","name":"s"}"#,
            "\n",
            r#"{"type":"run-end","passed":2,"failed":0}"#,
            "\n",
        );
        let parsed = parse_ndjson(ndjson);
        assert_eq!(parsed.suites[0].cases[0].detached_failures, Some(2));
        assert_eq!(parsed.suites[0].cases[1].detached_failures, None);
        let rendered = parsed.into_document("").render();
        assert!(rendered.contains("\"detached_failures\": 2"), "{rendered}");
        assert_eq!(
            rendered.matches("detached_failures").count(),
            1,
            "{rendered}"
        );
    }

    /// `run-end` names the `--suite`/`--case` values that selected nothing, when
    /// the runner reports any (#2273); without the field there are none.
    #[test]
    fn run_end_reports_the_values_a_filter_selected_nothing_for() {
        let ended = parse_ndjson(concat!(
            r#"{"type":"run-begin","suites":0}"#,
            "\n",
            r#"{"type":"run-end","passed":0,"failed":0,"unmatched":{"suites":["nope"],"cases":["typo","other"]}}"#,
            "\n",
        ));
        assert!(ended.complete);
        assert_eq!(ended.unmatched.suites, vec!["nope".to_string()]);
        assert_eq!(
            ended.unmatched.cases,
            vec!["typo".to_string(), "other".to_string()]
        );
        assert_eq!(
            ended.unmatched.messages(),
            vec![
                "no suite named --suite \"nope\"".to_string(),
                "no case matched --case \"typo\"".to_string(),
                "no case matched --case \"other\"".to_string(),
            ]
        );

        let plain = parse_ndjson(r#"{"type":"run-end","passed":1,"failed":0}"#);
        assert!(plain.unmatched.is_empty());
    }

    /// A run document built from the runner's NDJSON takes each case's tier from
    /// the compile's case table, by suite and case name: the runner's names are
    /// discovery's, and a case the table does not hold (or holds without a tier)
    /// keeps none.
    #[test]
    fn a_run_takes_each_cases_tier_from_the_case_table() {
        let ndjson = concat!(
            r#"{"type":"suite-begin","name":"shop","kind":"unit"}"#,
            "\n",
            r#"{"type":"case","name":"wired","outcome":"pass"}"#,
            "\n",
            r#"{"type":"case","name":"plain","outcome":"fail","message":"no"}"#,
            "\n",
            r#"{"type":"case","name":"a property","outcome":"pass"}"#,
            "\n",
            r#"{"type":"case","name":"unlisted","outcome":"pass"}"#,
            "\n",
            r#"{"type":"suite-begin","name":"other","kind":"unit"}"#,
            "\n",
            r#"{"type":"case","name":"wired","outcome":"pass"}"#,
            "\n",
            r#"{"type":"run-end"}"#,
            "\n",
        );
        let table = [
            known(
                "shop",
                &[
                    ("wired", Some("system")),
                    ("plain", Some("unit")),
                    ("a property", None),
                ],
            ),
            known("other", &[("wired", Some("integration"))]),
        ];
        let doc = parse_ndjson(ndjson).into_document("").with_tiers(&table);
        let suites = doc.suites.unwrap();
        let tiers = |i: usize| -> Vec<Option<String>> {
            suites[i].cases.iter().map(|c| c.tier.clone()).collect()
        };
        assert_eq!(
            tiers(0),
            [Some("system".into()), Some("unit".into()), None, None]
        );
        assert_eq!(
            tiers(1),
            [Some("integration".into())],
            "the same name in another suite"
        );
    }

    /// #2104: a file's coverage carries both line lists, `covered_lines` last,
    /// so the block's existing field order (the contract) is unchanged.
    #[test]
    fn file_coverage_carries_covered_and_uncovered_lines() {
        let report = crate::coverage::CoverageReport {
            files: vec![crate::coverage::FileCoverage {
                path: "src/demo/m.bynk".into(),
                covered: 2,
                total: 5,
                uncovered: vec![7, 8, 9],
                covered_lines: vec![3, 4],
            }],
            system_cases: 0,
        };
        assert_eq!(
            serde_json::to_string(&Coverage::from(&report)).unwrap(),
            r#"{"covered":2,"lines":5,"percent":40,"files":[{"path":"src/demo/m.bynk","covered":2,"lines":5,"percent":40,"uncovered":[7,8,9],"covered_lines":[3,4]}]}"#
        );
    }

    /// #5281: a run that included `system` cases carries `unmeasured` last, with the count and the
    /// note; a run with none keeps the layout above. A report that measured no line is still kept
    /// when `system` cases ran, since the note is what explains it.
    #[test]
    fn coverage_says_when_system_cases_are_not_measured() {
        let report = crate::coverage::CoverageReport {
            files: vec![crate::coverage::FileCoverage {
                path: "src/demo/m.bynk".into(),
                covered: 2,
                total: 5,
                uncovered: vec![7, 8, 9],
                covered_lines: vec![3, 4],
            }],
            system_cases: 2,
        };
        let json = serde_json::to_value(Coverage::from(&report)).unwrap();
        assert_eq!(json["unmeasured"]["system_cases"], 2, "{json}");
        let note = json["unmeasured"]["note"].as_str().unwrap();
        assert!(
            note.starts_with("2 `system` cases ran: lines reached only through a `system` case's Workers are not counted"),
            "{note}"
        );
        // Last key, after `files`, so a consumer that predates it is unaffected.
        let keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys.last(), Some(&"unmeasured"), "{keys:?}");
        // Nothing measured, but `system` cases ran: the block is kept for the note.
        let empty = crate::coverage::CoverageReport {
            files: Vec::new(),
            system_cases: 1,
        };
        let doc = TestRun::empty().with_coverage(&empty);
        assert_eq!(
            doc.coverage.as_ref().map(|c| c.unmeasured.is_some()),
            Some(true)
        );
        // Nothing measured and no `system` case: dropped, as before.
        let none = crate::coverage::CoverageReport::default();
        assert!(TestRun::empty().with_coverage(&none).coverage.is_none());
    }

    #[test]
    fn refusals_read_in_either_shape_and_drop_what_is_malformed() {
        let refusal = |location: &str| {
            format!(
                r#"{{"index":1,"call":"Spend","kind":"transition","agent":"Wallet","name":"never_decreases","location":{location}}}"#
            )
        };
        let as_event = refusals_from_json(
            serde_json::from_str(&format!(
                r#"[{}]"#,
                refusal(r#""src/demo/wallet.bynk:18:14""#)
            ))
            .ok()
            .as_ref(),
        )
        .unwrap();
        let as_document = refusals_from_json(
            serde_json::from_str(&format!(
                r#"[{}]"#,
                refusal(r#"{"path":"src/demo/wallet.bynk","line":18,"col":14}"#)
            ))
            .ok()
            .as_ref(),
        )
        .unwrap();
        assert_eq!(as_event, as_document);
        assert_eq!(as_event[0].index, 1);
        assert_eq!(as_event[0].kind, "transition");
        assert_eq!(as_event[0].location.as_ref().unwrap().line, 18);

        // A refusal missing a field is dropped, and an array left empty is absent.
        let malformed: serde_json::Value =
            serde_json::from_str(r#"[{"index":0,"call":"Spend","kind":"invariant"}]"#).unwrap();
        assert_eq!(refusals_from_json(Some(&malformed)), None);
        assert_eq!(refusals_from_json(Some(&serde_json::json!([]))), None);
        assert_eq!(refusals_from_json(Some(&serde_json::json!("x"))), None);
        assert_eq!(refusals_from_json(None), None);
    }

    #[test]
    fn a_violation_reads_its_location_in_either_shape() {
        // The ndjson event carries `path:line:col`; the JSON document, which `merge`
        // reads back, carries the `Location` object. Both name the same place (#2272).
        let as_event = serde_json::json!({
            "kind": "transition", "agent": "Meter", "name": "same",
            "location": "src/demo/m.bynk:28:14"
        });
        let as_document = serde_json::json!({
            "kind": "transition", "agent": "Meter", "name": "same",
            "location": { "path": "src/demo/m.bynk", "line": 28, "col": 14 }
        });
        let expected = Some(Location {
            path: "src/demo/m.bynk".to_string(),
            line: 28,
            col: 14,
        });
        assert_eq!(violation_from_json(&as_event).location, expected);
        assert_eq!(violation_from_json(&as_document).location, expected);
    }

    #[test]
    fn a_doc_example_case_is_marked_and_no_other_is() {
        let table = vec![crate::project::DiscoveredSuite {
            name: "demo.m".to_string(),
            kind: "unit",
            cases: vec![
                crate::project::DiscoveredCase {
                    name: "doc example m.bynk:4".to_string(),
                    location: None,
                    tier: Some("unit"),
                    generative: None,
                    doc: true,
                },
                crate::project::DiscoveredCase {
                    name: "real".to_string(),
                    location: None,
                    tier: Some("unit"),
                    generative: None,
                    doc: false,
                },
            ],
            skipped: Vec::new(),
            guard_only: Vec::new(),
            envs: Vec::new(),
        }];
        let ndjson = concat!(
            r#"{"type":"suite-begin","name":"demo.m","kind":"unit","tests":2}"#,
            "\n",
            r#"{"type":"case","suite":"demo.m","name":"doc example m.bynk:4","outcome":"pass"}"#,
            "\n",
            r#"{"type":"case","suite":"demo.m","name":"real","outcome":"pass"}"#,
            "\n",
            r#"{"type":"suite-end","name":"demo.m"}"#,
            "\n",
            r#"{"type":"run-end","passed":2,"failed":0}"#,
            "\n",
        );
        let doc = parse_ndjson(ndjson).into_document("").with_tiers(&table);
        let rendered = doc.render();
        // Appended after the other optional fields, and only on the doc case.
        assert_eq!(rendered.matches("\"origin\"").count(), 1, "{rendered}");
        assert!(rendered.contains("\"origin\": \"doc\""), "{rendered}");
        let suites = doc.suites.as_ref().unwrap();
        assert_eq!(suites[0].cases[0].origin.as_deref(), Some("doc"));
        assert_eq!(suites[0].cases[1].origin, None);
    }
}

/// #5302: how long one in-process `bynk test` run spent in each phase, in milliseconds to a tenth.
/// `total_ms` is the whole run, so it exceeds the three phases by what happens between them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PhaseTimes {
    /// The project compiled to TypeScript and written out (everything before `tsc`).
    pub compile_ms: f64,
    /// `tsc` over the emitted program.
    pub tsc_ms: f64,
    /// The emitted test entry under `node`.
    pub node_ms: f64,
    pub total_ms: f64,
}

/// A duration as milliseconds to a tenth.
fn ms(d: std::time::Duration) -> f64 {
    (d.as_secs_f64() * 10_000.0).round() / 10.0
}

impl PhaseTimes {
    /// Two runs of one mutant as one: each figure summed.
    pub fn plus(self, other: PhaseTimes) -> PhaseTimes {
        PhaseTimes {
            compile_ms: self.compile_ms + other.compile_ms,
            tsc_ms: self.tsc_ms + other.tsc_ms,
            node_ms: self.node_ms + other.node_ms,
            total_ms: self.total_ms + other.total_ms,
        }
    }

    /// The phases a run recorded and the wall-clock of the whole run.
    pub fn new(phases: crate::phase_timing::Phases, total: std::time::Duration) -> Self {
        PhaseTimes {
            compile_ms: ms(phases.compile),
            tsc_ms: ms(phases.tsc),
            node_ms: ms(phases.node),
            total_ms: ms(total),
        }
    }
}

/// #5302: `mutation.timing`, the wall-clock of a `--mutate` run, enough to rebuild the proposal's
/// per-project table (`tsc`, `node` and compile as shares of a run) from any project. Additive, and
/// different on every run, so no comparison of two reports includes it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MutationTiming {
    /// The unmutated run that opens every `--mutate`.
    pub baseline: PhaseTimes,
    /// The mutants that ran a suite (one that no suite reaches runs nothing and is not counted).
    pub mutants: MutantTimes,
}

/// The mutants' runs, summed by phase.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MutantTimes {
    /// How many mutants ran.
    pub ran: usize,
    /// The phases summed over those mutants (with `--mutate-jobs` above 1 the sum exceeds the
    /// report's own wall-clock, as the runs overlap).
    pub compile_ms: f64,
    pub tsc_ms: f64,
    pub node_ms: f64,
    pub total_ms: f64,
    /// The median whole run of one mutant.
    pub median_ms: f64,
    /// Each mutant's whole run, in the order of `mutation.mutants`; `null` for one that ran nothing.
    pub per_mutant_ms: Vec<Option<f64>>,
}

impl MutationTiming {
    /// The timing of a run: the baseline, and each mutant's run (`None` for one that ran nothing),
    /// in report order.
    pub fn of(baseline: PhaseTimes, mutants: &[Option<PhaseTimes>]) -> Self {
        let ran: Vec<&PhaseTimes> = mutants.iter().flatten().collect();
        let sum = |f: fn(&PhaseTimes) -> f64| {
            (ran.iter().map(|p| f(p)).sum::<f64>() * 10.0).round() / 10.0
        };
        let mut totals: Vec<f64> = ran.iter().map(|p| p.total_ms).collect();
        totals.sort_by(f64::total_cmp);
        let median_ms = match totals.len() {
            0 => 0.0,
            n if n % 2 == 1 => totals[n / 2],
            n => (totals[n / 2 - 1] + totals[n / 2]) / 2.0,
        };
        MutationTiming {
            baseline,
            mutants: MutantTimes {
                ran: ran.len(),
                compile_ms: sum(|p| p.compile_ms),
                tsc_ms: sum(|p| p.tsc_ms),
                node_ms: sum(|p| p.node_ms),
                total_ms: sum(|p| p.total_ms),
                median_ms: (median_ms * 10.0).round() / 10.0,
                per_mutant_ms: mutants.iter().map(|m| m.map(|p| p.total_ms)).collect(),
            },
        }
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;
    use std::time::Duration;

    fn phases(compile: u64, tsc: u64, node: u64, total: u64) -> PhaseTimes {
        PhaseTimes::new(
            crate::phase_timing::Phases {
                compile: Duration::from_millis(compile),
                tsc: Duration::from_millis(tsc),
                node: Duration::from_millis(node),
            },
            Duration::from_millis(total),
        )
    }

    /// The report sums the mutants that ran by phase, takes the median whole run, and keeps one entry
    /// per mutant in report order, `null` for one that ran nothing.
    #[test]
    fn the_timing_sums_the_mutants_that_ran() {
        let timing = MutationTiming::of(
            phases(10, 100, 30, 150),
            &[
                Some(phases(10, 100, 30, 150)),
                None,
                Some(phases(12, 120, 40, 190)),
                Some(phases(11, 110, 35, 170)),
            ],
        );
        assert_eq!(timing.mutants.ran, 3);
        assert_eq!(timing.mutants.compile_ms, 33.0);
        assert_eq!(timing.mutants.tsc_ms, 330.0);
        assert_eq!(timing.mutants.node_ms, 105.0);
        assert_eq!(timing.mutants.total_ms, 510.0);
        assert_eq!(timing.mutants.median_ms, 170.0);
        assert_eq!(
            timing.mutants.per_mutant_ms,
            [Some(150.0), None, Some(190.0), Some(170.0)]
        );
    }

    /// An even number of runs takes the middle pair's mean; none is zero, not a division.
    #[test]
    fn the_median_of_an_even_count_and_of_none() {
        let even = MutationTiming::of(
            phases(0, 0, 0, 0),
            &[Some(phases(0, 0, 0, 100)), Some(phases(0, 0, 0, 300))],
        );
        assert_eq!(even.mutants.median_ms, 200.0);
        let none = MutationTiming::of(phases(0, 0, 0, 0), &[None, None]);
        assert_eq!(none.mutants.ran, 0);
        assert_eq!(none.mutants.median_ms, 0.0);
    }

    /// The pinned shape: field order is the contract, and a duration is milliseconds to a tenth.
    #[test]
    fn the_timing_document_is_pinned() {
        let timing = MutationTiming::of(
            PhaseTimes::new(
                crate::phase_timing::Phases {
                    compile: Duration::from_micros(12_340),
                    tsc: Duration::from_micros(138_050),
                    node: Duration::from_micros(35_960),
                },
                Duration::from_micros(228_000),
            ),
            &[Some(phases(12, 138, 36, 228)), None],
        );
        assert_eq!(
            serde_json::to_string(&timing).unwrap(),
            "{\"baseline\":{\"compile_ms\":12.3,\"tsc_ms\":138.1,\"node_ms\":36.0,\"total_ms\":228.0},\
\"mutants\":{\"ran\":1,\"compile_ms\":12.0,\"tsc_ms\":138.0,\"node_ms\":36.0,\"total_ms\":228.0,\
\"median_ms\":228.0,\"per_mutant_ms\":[228.0,null]}}"
        );
    }
}
