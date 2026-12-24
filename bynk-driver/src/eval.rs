//! `bynk eval` (#3585): evaluate a snippet in a project's context and report
//! the value it ends in.
//!
//! The snippet becomes the body of one `case` in a synthetic `suite` that
//! targets a unit of the project, exactly as a doc example marked `bynk test`
//! does ([`crate::doc_examples`]), so it sees what a suite for that unit sees:
//! the unit's declarations, its own `consumes`, and the `stub`s it declares. It
//! is built and run by [`crate::test_runner::run_test`] under the test runtime,
//! so no real capability is ever reached (a capability the snippet calls needs a
//! `stub`). The case's last expression is not discarded, as an ordinary case's
//! is: it is encoded as the wire shape `Json.encode` gives it and reported
//! beside its type (`lower_test_case_body_reporting` in `bynk-emit`).
//!
//! **Stateless.** Each evaluation is independent. A client that wants an
//! earlier cell's `let`s in scope sends them again ahead of the snippet.
//!
//! **Header.** A suite's `consumes` and `stub` clauses belong to the suite, not
//! to a case, so the snippet's leading `consumes` and `stub` lines (with the
//! blank and `//` comment lines among them) are the suite's, and the rest is
//! the case's body. A snippet uses what it needs from another unit by
//! `consumes`ing it, as a suite file does.
//!
//! **Line-preserving.** The synthetic suite has the snippet's lines, each on
//! the line it has in the snippet; only the first line is longer, by the
//! generated `suite … {` opening.
//!
//! This is an explicit, local run of code the user wrote in their own workspace,
//! at the trust level of `bynk test`. It does not overturn ADR 0638, which kept
//! the refined-type explorer off the build-and-run path because a hover is an
//! implicit request.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use bynk_syntax::ast::SourceUnit;
use bynk_syntax::lexer::tokenize;
use bynk_syntax::parser::parse_unit_with_recovery;
use serde_json::Value;

use crate::test_runner::{TestArgs, TestFormat, run_test};

// 1B.2a (#4028): defined beside the test-harness generation that lowers it.
pub use bynk_emit::testgen::EVAL_CASE;

/// How long an evaluation may run before it is killed, when the caller sets no
/// limit of its own.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// The test tier a snippet runs at (#3798).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EvalTier {
    /// A synthetic unit-tier case: the unit's own declarations and doubles.
    #[default]
    Unit,
    /// A synthetic `system` case: the project's workers, with `Wire(…)` and the HTTP boundary a
    /// route's own refusals come from. A slower evaluation.
    System,
}

impl EvalTier {
    /// The suite opening's tier clause: none at the unit tier.
    fn clause(self) -> &'static str {
        match self {
            EvalTier::Unit => "",
            EvalTier::System => "as system ",
        }
    }

    /// Whether a suite of `tier` (none written means unit) is of this tier.
    fn holds(self, tier: Option<bynk_syntax::ast::TestTier>) -> bool {
        match self {
            EvalTier::Unit => tier.is_none_or(|t| t == bynk_syntax::ast::TestTier::Unit),
            EvalTier::System => tier == Some(bynk_syntax::ast::TestTier::System),
        }
    }

    fn name(self) -> &'static str {
        match self {
            EvalTier::Unit => "unit",
            EvalTier::System => "system",
        }
    }
}

/// What to evaluate, and where.
#[derive(Debug, Clone)]
pub struct EvalRequest {
    /// The project root.
    pub input: PathBuf,
    /// The dotted name of the unit (a `commons` or a `context`) whose scope the
    /// snippet is evaluated in.
    pub unit: String,
    /// The snippet: optional leading `consumes`/`stub` lines, then statements
    /// ending in the expression whose value is wanted.
    pub snippet: String,
    /// Unsaved buffers, layered over the project's files (ADR 0626): an
    /// absolute path to the file's text.
    pub buffers: HashMap<PathBuf, String>,
    /// The project's own suites to build in, by target unit: the suites whose
    /// `stub`s the snippet wants. Every other suite of the project is left out
    /// of the build, so an unrelated suite that does not compile cannot block an
    /// evaluation; a suite named here is built, and its errors are reported.
    pub suites: Vec<String>,
    /// The time limit. The evaluation is killed, and reported as timed out,
    /// after this long.
    pub timeout: Duration,
    /// The tier the snippet runs at (#3798).
    pub tier: EvalTier,
}

/// One diagnostic of a snippet that does not check.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct EvalDiagnostic {
    /// The file it is in, as the project names it; absent for the snippet
    /// itself, whose `line` and `col` are then the snippet's own (1-based).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub line: u32,
    pub col: u32,
    /// `"error"`, `"warning"` or `"hint"`.
    pub severity: String,
    /// The diagnostic's code, `bynk.types.let_annotation_mismatch`.
    pub code: String,
    pub message: String,
}

/// One `expect` the snippet ran (#3776), at its place in the snippet.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct EvalExpectation {
    /// The line of the `expect`, in the snippet as sent (1-based).
    pub line: u32,
    /// Its column: the `e` of `expect`.
    pub col: u32,
    /// The statement as written, `expect a == 1`.
    pub text: String,
    pub passed: bool,
    /// What a failed comparison expected, as written: the operands' source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// What it found: the operands' values, joined by the operator.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<String>,
    /// A failed expectation's own report, after the first line (`x was None`), when it has more
    /// than a comparison's `expected` and `actual`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The result document `bynk eval` prints: `{"value", "type", "diagnostics"}`,
/// `expectations` when the snippet ran any `expect`, and an `error` when the
/// snippet ran to no value.
#[derive(Debug, Clone, PartialEq)]
pub struct EvalReport {
    /// The wire shape of the snippet's last expression; `null` when there is
    /// none (and when the expression is the unit value, which `type` tells).
    /// Absent from the document when `error` is present.
    pub value: Option<Value>,
    /// That expression's type, or `null` with no value. Absent from the
    /// document when `error` is present.
    pub ty: Option<String>,
    /// Why the snippet did not check, one entry each; empty otherwise.
    pub diagnostics: Vec<EvalDiagnostic>,
    /// Absent when there is a value or `diagnostics` says why not.
    pub error: Option<EvalError>,
    /// The outcome of each `expect` the snippet ran, in order: all of them, not the first failure
    /// (#3776). Left out of the document when there are none, and reported with the value, or with
    /// the fault that ended the run after them.
    pub expectations: Vec<EvalExpectation>,
}

impl serde::Serialize for EvalReport {
    /// `value` and `type` come first, and are left out when `error` says why
    /// there is no value.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        let mut map = serializer.serialize_map(None)?;
        if self.error.is_none() {
            map.serialize_entry("value", &self.value)?;
            map.serialize_entry("type", &self.ty)?;
        }
        map.serialize_entry("diagnostics", &self.diagnostics)?;
        if !self.expectations.is_empty() {
            map.serialize_entry("expectations", &self.expectations)?;
        }
        if let Some(error) = &self.error {
            map.serialize_entry("error", error)?;
        }
        map.end()
    }
}

/// A snippet that checked but ran to no value.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct EvalError {
    /// `"runtime"` (a refusal, a failed `expect`, an unstubbed capability),
    /// `"timeout"`, or `"setup"` (no such unit, no runner).
    pub kind: &'static str,
    pub message: String,
}

impl EvalReport {
    /// Whether the snippet produced a value.
    pub fn succeeded(&self) -> bool {
        self.ty.is_some()
    }

    /// Whether the snippet produced a value and every `expect` it ran held: what the exit status
    /// of `bynk eval` says.
    pub fn passed(&self) -> bool {
        self.succeeded() && self.expectations.iter().all(|e| e.passed)
    }

    /// The report of `outcome`, with the outcome of each `expect` the snippet ran.
    pub fn with_expectations(outcome: EvalOutcome, expectations: Vec<EvalExpectation>) -> Self {
        EvalReport {
            expectations,
            ..EvalReport::from(outcome)
        }
    }
}

impl From<EvalOutcome> for EvalReport {
    fn from(outcome: EvalOutcome) -> Self {
        let none = |diagnostics, error| EvalReport {
            value: None,
            ty: None,
            diagnostics,
            error,
            expectations: Vec::new(),
        };
        let error = |kind, message| none(Vec::new(), Some(EvalError { kind, message }));
        match outcome {
            EvalOutcome::Value { value, ty } => EvalReport {
                value: Some(value),
                ty: Some(ty),
                diagnostics: Vec::new(),
                error: None,
                expectations: Vec::new(),
            },
            EvalOutcome::Diagnostics(diagnostics) => none(diagnostics, None),
            EvalOutcome::Failed(message) => error("runtime", message),
            EvalOutcome::TimedOut(message) => error("timeout", message),
            EvalOutcome::Error(message) => error("setup", message),
        }
    }
}

/// Where the snippet sits in the file it was built into, to put a diagnostic
/// back at the snippet's own line and column.
struct Placement {
    /// The file's key in the project's sources.
    file: PathBuf,
    /// The lines of the file ahead of the snippet's first.
    line_offset: u32,
    /// The snippet's lines.
    lines: u32,
    /// The characters generated ahead of the snippet on its first line.
    prefix: usize,
}

impl Placement {
    /// Whether `path`, as the run printed it (as typed from the working
    /// directory, so possibly relative), is the file the snippet was built into.
    /// The file may not exist on disk (a synthetic suite), so its directory is
    /// compared canonically, and its name.
    fn holds(&self, path: &Path) -> bool {
        let canonical = |dir: Option<&Path>| {
            let dir = dir
                .filter(|d| !d.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf())
        };
        path.file_name() == self.file.file_name()
            && canonical(path.parent()) == canonical(self.file.parent())
    }

    /// The snippet's own line and column of `line:col` in `path`, when that is in the snippet.
    fn locate(&self, path: &Path, line: u32, col: u32) -> Option<(u32, u32)> {
        self.holds(path).then(|| self.place(line, col)).flatten()
    }

    /// The same for a path the runner names from the project's root (`src/demo.eval.bynk`): the
    /// location a failed `expect` carries.
    fn locate_in_project(&self, path: &Path, line: u32, col: u32) -> Option<(u32, u32)> {
        self.file
            .ends_with(path)
            .then(|| self.place(line, col))
            .flatten()
    }

    /// The snippet's line and column of the file's, when that is in the snippet. The first line
    /// carries any generated opening, which the column leaves out.
    fn place(&self, line: u32, col: u32) -> Option<(u32, u32)> {
        if line <= self.line_offset || line > self.line_offset + self.lines {
            return None;
        }
        let line = line - self.line_offset;
        let col = if line == 1 {
            col.saturating_sub(self.prefix as u32).max(1)
        } else {
            col
        };
        Some((line, col))
    }
}

/// The `--format short` line `line` as a diagnostic. A line with no location
/// (`error[code]: message`) has line and column 0.
fn parse_diagnostic(line: &str, at: &Placement) -> Option<EvalDiagnostic> {
    let (location, rest) = [": error[", ": warning[", ": hint["]
        .iter()
        .find_map(|marker| {
            line.find(marker)
                .map(|at| (Some(&line[..at]), &line[at + 2..]))
        })
        .or_else(|| {
            ["error[", "warning[", "hint["]
                .iter()
                .any(|m| line.starts_with(m))
                .then_some((None, line))
        })?;
    let (severity, rest) = rest.split_once('[')?;
    let (code, message) = rest.split_once("]: ")?;
    let (mut file, mut line_no, mut col) = (None, 0u32, 0u32);
    if let Some(location) = location {
        let mut parts = location.rsplitn(3, ':');
        col = parts.next()?.parse().ok()?;
        line_no = parts.next()?.parse().ok()?;
        let path = parts.next()?;
        match at.locate(Path::new(path), line_no, col) {
            Some((l, c)) => (line_no, col) = (l, c),
            None => file = Some(path.to_string()),
        }
    }
    Some(EvalDiagnostic {
        file,
        line: line_no,
        col,
        severity: severity.to_string(),
        code: code.to_string(),
        message: message.to_string(),
    })
}

/// What an evaluation produced.
#[derive(Debug, Clone, PartialEq)]
pub enum EvalOutcome {
    /// The snippet ran. `value` is the wire shape of its last expression and
    /// `ty` that expression's type.
    Value { value: Value, ty: String },
    /// The project or the snippet did not compile: the diagnostics.
    Diagnostics(Vec<EvalDiagnostic>),
    /// The snippet compiled and ran, but a failure stopped it (a refused
    /// refined-type construction, an `expect` that did not hold, a capability
    /// with no stub).
    Failed(String),
    /// The snippet ran past its time limit and was killed.
    TimedOut(String),
    /// The evaluation could not be set up or run (no such unit, no runner).
    Error(String),
}

/// The unit `text` declares, when it parses without an error. A warning the
/// parser reports (a lint) does not stop a unit being found.
fn parse_clean(text: &str) -> Option<SourceUnit> {
    let tokens = tokenize(text).ok()?;
    let (unit, errors) = parse_unit_with_recovery(&tokens, text);
    errors
        .iter()
        .all(|e| bynk_syntax::Severity::for_error(e) != bynk_syntax::Severity::Error)
        .then_some(unit)
        .flatten()
}

/// The first non-blank, non-comment line of `text`, where a unit header must sit.
fn first_header_line(text: &str) -> Option<&str> {
    let mut in_doc = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if in_doc {
            if trimmed.starts_with("---") {
                in_doc = false;
            }
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("--|") {
            continue;
        }
        if trimmed.starts_with("---") {
            in_doc = true;
            continue;
        }
        return Some(trimmed);
    }
    None
}

/// The name of the `commons` or `context` declared by `text`, tolerating parse
/// errors so a file with a syntax error is still located and handed to the
/// compiler to report its diagnostics (#5058).
fn declared_unit_name(text: &str) -> Option<String> {
    if let Ok(tokens) = tokenize(text) {
        let (unit, _) = parse_unit_with_recovery(&tokens, text);
        match unit {
            Some(SourceUnit::Commons(c)) => return Some(c.name.joined()),
            Some(SourceUnit::Context(c)) => return Some(c.name.joined()),
            Some(_) => return None,
            None => {}
        }
    }
    // Fall back to the first non-comment line when lexing or header recovery failed.
    let line = first_header_line(text)?;
    let rest = line
        .strip_prefix("commons ")
        .or_else(|| line.strip_prefix("context "))?;
    let end = rest.find(|c: char| c.is_whitespace() || c == '{');
    let name = &rest[..end.unwrap_or(rest.len())];
    (!name.is_empty()).then(|| name.to_string())
}

/// The key, in `sources`, of the file that declares the unit `unit`.
fn unit_file(sources: &HashMap<PathBuf, String>, unit: &str) -> Option<PathBuf> {
    let mut keys: Vec<&PathBuf> = sources.keys().collect();
    keys.sort();
    keys.into_iter()
        .find(|key| declared_unit_name(&sources[*key]).as_deref() == Some(unit))
        .cloned()
}

/// Lex and parse diagnostics across project files whose header could not be
/// read, used when no file matches `--unit` so a syntax error in the header is
/// reported instead of being hidden behind "no `commons` or `context` named …"
/// without masking a mistyped `--unit` behind an unrelated file's error (#5058).
fn parse_diagnostics_in_sources(
    sources: &HashMap<PathBuf, String>,
    left_out: &HashMap<PathBuf, String>,
    display_root: &Path,
) -> Vec<EvalDiagnostic> {
    let mut keys: Vec<&PathBuf> = sources.keys().collect();
    keys.sort();
    let mut errors = Vec::new();
    let mut snapshots = Vec::new();
    for key in keys {
        if left_out.contains_key(key) {
            continue;
        }
        let text = &sources[key];
        // A file whose header clearly names another unit cannot be the missing
        // `--unit`; skip it so a mistyped `--unit` still reports missing unit.
        if declared_unit_name(text).is_some() {
            continue;
        }
        match tokenize(text) {
            Err(err) => {
                snapshots.push((key.clone(), text.clone()));
                errors.push(bynk_project::AttributedError::new(Some(key.clone()), err));
            }
            Ok(tokens) => {
                let (_, parse_errors) = parse_unit_with_recovery(&tokens, text);
                let mut added = false;
                for err in parse_errors {
                    if bynk_syntax::Severity::for_error(&err) == bynk_syntax::Severity::Error {
                        errors.push(bynk_project::AttributedError::new(Some(key.clone()), err));
                        added = true;
                    }
                }
                if added {
                    snapshots.push((key.clone(), text.clone()));
                }
            }
        }
    }
    if errors.is_empty() {
        return Vec::new();
    }
    let failure = crate::project::ProjectFailure {
        errors,
        snapshots,
        display_root: display_root.to_path_buf(),
    };
    let no_snippet = Placement {
        file: PathBuf::new(),
        line_offset: 0,
        lines: 0,
        prefix: 0,
    };
    crate::project_failure_short_lines(&failure)
        .iter()
        .filter_map(|line| parse_diagnostic(line, &no_snippet))
        .collect()
}

/// What stands in for a suite file left out of the build: a suite of one case
/// that is never selected. (A suite with no case emits a module that does not
/// type-check.) Each file gets a distinct `index` so two test files targeting
/// the same unit do not collide on `bynk.suite.duplicate_case_name` (#5056).
fn left_out(target: &str, index: usize) -> String {
    format!(
        "// left out of this `bynk eval` build\nsuite {target} {{ case \"left out {index}\" {{ expect 1 == 1 }} }}\n"
    )
}

/// A stand-in for every suite of `sources` that is not among `keep` (by target
/// unit), to lay over them: a snippet needs only its target unit's own
/// declarations, and the project's suites are built only when asked for.
fn left_out_suites(
    sources: &HashMap<PathBuf, String>,
    keep: &[String],
) -> HashMap<PathBuf, String> {
    let mut keys: Vec<&PathBuf> = sources.keys().collect();
    keys.sort();
    let mut out = HashMap::new();
    for (index, key) in keys.into_iter().enumerate() {
        let text = &sources[key];
        let target = match parse_clean(text) {
            Some(SourceUnit::Suite(suite)) => Some(suite.target.joined()),
            Some(_) => None,
            // A suite that does not parse is still left out, as the target its
            // own `suite <name>` line names.
            None => text.lines().find_map(|l| {
                let name = l.strip_prefix("suite ")?;
                let end = name.find(|c: char| c.is_whitespace() || c == '{');
                Some(name[..end.unwrap_or(name.len())].to_string())
            }),
        };
        if let Some(target) = target.filter(|t| !keep.contains(t)) {
            out.insert(key.clone(), left_out(&target, index));
        }
    }
    out
}

/// How many leading lines of `snippet` are the suite's own: `consumes` and
/// `stub` clauses (each running to its closing bracket if it opens one), and
/// the blank and `//` lines among them. Zero when the snippet opens with
/// anything else.
fn header_lines(snippet: &str) -> usize {
    let mut end = 0;
    let mut depth: i32 = 0;
    for (i, line) in snippet.lines().enumerate() {
        let trimmed = line.trim();
        if depth > 0 {
            // The continuation of a clause with an open bracket.
        } else if trimmed.starts_with("consumes ") || trimmed.starts_with("stub ") {
            end = i + 1;
        } else if !(trimmed.is_empty() || trimmed.starts_with("//")) {
            break;
        }
        if depth > 0 || trimmed.starts_with("consumes ") || trimmed.starts_with("stub ") {
            depth += bracket_delta(trimmed);
            if depth <= 0 {
                depth = 0;
                end = i + 1;
            }
        }
    }
    end
}

/// How many more brackets `line` opens than it closes, leaving out those in a
/// string literal and in a `//` comment.
fn bracket_delta(line: &str) -> i32 {
    let mut delta = 0;
    let mut in_string = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if in_string => {
                chars.next();
            }
            '"' => in_string = !in_string,
            '/' if !in_string && chars.peek() == Some(&'/') => break,
            '{' | '(' | '[' if !in_string => delta += 1,
            '}' | ')' | ']' if !in_string => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// The snippet's lines, with the case opened on the last header line (or the
/// first, with no header) and no closer, and how many characters that opening
/// adds to the first line.
fn case_lines(snippet: &str) -> (Vec<String>, usize) {
    let header = header_lines(snippet);
    let mut lines: Vec<String> = snippet.lines().map(str::to_string).collect();
    if lines.is_empty() {
        lines.push(String::new());
    }
    let open = format!("case \"{EVAL_CASE}\" {{");
    if header == 0 {
        lines[0] = format!("{open} {}", lines[0]);
        (lines, open.len() + 1)
    } else {
        lines[header - 1].push_str(&format!(" {open}"));
        (lines, 0)
    }
}

/// The synthetic suite for `snippet`, targeting `unit`: the snippet's own
/// lines, with the suite and case openings added to the first and last header
/// lines and the closers after the last line. Also how many characters the
/// generated opening adds to the first line.
pub fn suite_text(unit: &str, snippet: &str, tier: EvalTier) -> (String, usize) {
    let (mut lines, case_prefix) = case_lines(snippet);
    let suite_prefix = format!("suite {unit} {}{{ ", tier.clause());
    lines[0] = format!("{suite_prefix}{}", lines[0]);
    let mut text = lines.join("\n");
    text.push_str("\n} }\n");
    (text, suite_prefix.len() + case_prefix)
}

/// `existing`, a suite file, with the snippet's case added at its end (before
/// its closing brace, in brace form, whose offset is `close`): the snippet then
/// sees the suite's own `consumes`, `stub`s, `fn`s and fixtures. Also the lines
/// ahead of the snippet's first and the characters generated on it.
fn merged_suite_text(existing: &str, close: Option<usize>, snippet: &str) -> (String, u32, usize) {
    let (lines, prefix) = case_lines(snippet);
    let head = &existing[..close.unwrap_or(existing.len())];
    let mut text = format!("{head}\n{}\n", lines.join("\n"));
    let offset = text[..head.len() + 1].matches('\n').count() as u32;
    text.push_str("}\n");
    if let Some(close) = close {
        text.push_str(&existing[close..]);
    }
    (text, offset, prefix)
}

/// The suite file of `sources` for the target `unit` that a snippet is merged
/// into when the caller names that suite: its key and the offset of its closing
/// brace. An error says why the unit's suites cannot host a snippet.
fn host_suite(
    sources: &HashMap<PathBuf, String>,
    unit: &str,
    tier: EvalTier,
) -> Result<(PathBuf, Option<usize>), String> {
    let mut keys: Vec<&PathBuf> = sources.keys().collect();
    keys.sort();
    let mut other_tier = false;
    for key in keys {
        let text = &sources[key];
        let Some(SourceUnit::Suite(suite)) = parse_clean(text) else {
            continue;
        };
        if suite.target.joined() != unit {
            continue;
        }
        // A suite of another tier cannot host a snippet; one of the snippet's tier can.
        if !tier.holds(suite.tier) {
            other_tier = true;
            continue;
        }
        let close = match suite.form {
            bynk_syntax::ast::CommonsForm::Fragment => None,
            bynk_syntax::ast::CommonsForm::Brace => match text[..suite.span.end].rfind('}') {
                Some(at) => Some(at),
                None => continue,
            },
        };
        return Ok((key.clone(), close));
    }
    Err(if other_tier {
        format!(
            "`{unit}` has no {name} suite for a snippet to be built into: its suites are of another tier, and this snippet is evaluated at the {name} tier (pass `--tier {other}` to use one of them)",
            name = tier.name(),
            other = if tier == EvalTier::System {
                "unit"
            } else {
                "system"
            }
        )
    } else {
        format!("there is no suite for `{unit}` to build the snippet into")
    })
}

/// Run `request`: the snippet's value, or why there is none.
pub fn evaluate(request: &EvalRequest) -> EvalOutcome {
    evaluate_with(request, &mut Vec::new())
}

/// Run `request` and report it whole: the value or why there is none, and the outcome of each
/// `expect` the snippet ran (#3776). The document `bynk eval` prints.
pub fn evaluate_report(request: &EvalRequest) -> EvalReport {
    let mut expectations = Vec::new();
    let outcome = evaluate_with(request, &mut expectations);
    EvalReport::with_expectations(outcome, expectations)
}

fn evaluate_with(request: &EvalRequest, expectations: &mut Vec<EvalExpectation>) -> EvalOutcome {
    // Absolute, so the synthetic file's key is inside the root an overlay is
    // judged against, however the project was named.
    // (Not `canonicalize`, which gives a `\\?\` path on Windows that `tsc` refuses.)
    let input = std::path::absolute(&request.input).unwrap_or_else(|_| request.input.clone());
    let options = match crate::try_project_options(&input) {
        Ok(o) => o,
        Err(e) => return EvalOutcome::Error(e.to_string()),
    };
    // The project's sources, with the buffers laid over them, to find the unit.
    // A buffer is matched to a project file by canonical path, as the overlay
    // is, however either was spelled.
    let buffers: HashMap<PathBuf, String> = request
        .buffers
        .iter()
        .map(|(path, text)| {
            (
                path.canonicalize().unwrap_or_else(|_| path.clone()),
                text.clone(),
            )
        })
        .collect();
    let mut sources = options.sources.clone().unwrap_or_default();
    sources.retain(|k, _| !buffers.contains_key(&k.canonicalize().unwrap_or_else(|_| k.clone())));
    sources.extend(buffers.clone());
    let left_out = left_out_suites(&sources, &request.suites);
    let Some(key) = unit_file(&sources, &request.unit) else {
        let diagnostics = parse_diagnostics_in_sources(&sources, &left_out, &input);
        if !diagnostics.is_empty() {
            return EvalOutcome::Diagnostics(diagnostics);
        }
        return EvalOutcome::Error(format!(
            "no `commons` or `context` named `{}` in the project",
            request.unit
        ));
    };
    // The suite sits beside the unit's file. A file the project really has is
    // never overwritten.
    let stem = key.file_stem().unwrap_or_default().to_string_lossy();
    let mut synthetic = key.with_file_name(format!("{stem}.eval.bynk"));
    let mut n = 0;
    while sources.contains_key(&synthetic) {
        n += 1;
        synthetic = key.with_file_name(format!("{stem}.eval{n}.bynk"));
    }
    // The overlay judges a new file against the project's canonical root, so the
    // suite is keyed by the canonical form of its folder (which exists).
    let synthetic = match (
        synthetic.parent().map(std::path::Path::canonicalize),
        synthetic.file_name(),
    ) {
        (Some(Ok(dir)), Some(name)) => dir.join(name),
        _ => synthetic,
    };
    let mut overlay = buffers;
    overlay.extend(left_out);
    // Only the unit's own suite can host the snippet: it is the one whose
    // `stub`s and `fn`s apply to a case of that unit.
    if let Some(other) = request.suites.iter().find(|s| **s != request.unit) {
        return EvalOutcome::Error(format!(
            "`--suite {other}` is not the unit being evaluated (`{}`): only that unit's suite can hold the snippet",
            request.unit
        ));
    }
    let placement = if request.suites.is_empty() {
        let (text, prefix) = suite_text(&request.unit, &request.snippet, request.tier);
        let lines = text.lines().count() as u32;
        let placement = Placement {
            file: synthetic.clone(),
            line_offset: 0,
            lines,
            prefix,
        };
        overlay.insert(synthetic, text);
        placement
    } else {
        let (key, close) = match host_suite(&sources, &request.unit, request.tier) {
            Ok(host) => host,
            Err(message) => return EvalOutcome::Error(message),
        };
        let (text, line_offset, prefix) =
            merged_suite_text(&sources[&key], close, &request.snippet);
        let lines = request.snippet.lines().count().max(1) as u32;
        overlay.insert(key.clone(), text);
        Placement {
            file: key,
            line_offset,
            lines,
            prefix,
        }
    };
    let args = TestArgs {
        no_run: false,
        format: TestFormat::Json,
        suite: vec![request.unit.clone()],
        case: vec![EVAL_CASE.to_string()],
        run_timeout: Some(request.timeout),
        overlay: Some(overlay),
        ..TestArgs::discovery(input)
    };
    let (code, text) = crate::test_stream::capture(|| run_test("bynk", args));
    interpret(code, &text, &placement, expectations)
}

/// The `expect` the run's record `e` describes, at its place in the snippet: `location` is the
/// file the snippet was built into, and a failed comparison's message is split into what it
/// expected and what it found (the runner writes them as `  expected: …` and `  actual:   …`).
fn expectation(e: &Value, at: &Placement) -> Option<EvalExpectation> {
    let mut parts = e["location"].as_str()?.rsplitn(3, ':');
    let col = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    let path = parts.next()?;
    let (line, col) = at
        .locate_in_project(Path::new(path), line, col)
        .unwrap_or((line, col));
    let (mut expected, mut actual, mut rest) = (None, None, Vec::new());
    if let Some(message) = e["message"].as_str() {
        let mut lines: Vec<&str> = message.lines().collect();
        // The runner ends a failure's message with its own position, which is the synthetic
        // file's: the record's `line` and `col` say it in the snippet's.
        if lines.last().is_some_and(|l| l.starts_with("  at ")) {
            lines.pop();
        }
        for line in lines.into_iter().skip(1) {
            if let Some(text) = line.strip_prefix("  expected: ") {
                expected = Some(text.to_string());
            } else if let Some(text) = line.strip_prefix("  actual:   ") {
                actual = Some(text.to_string());
            } else {
                rest.push(line.strip_prefix("  ").unwrap_or(line));
            }
        }
    }
    Some(EvalExpectation {
        line,
        col,
        text: e["text"].as_str()?.to_string(),
        passed: e["passed"].as_bool() == Some(true),
        expected,
        actual,
        message: (!rest.is_empty()).then(|| rest.join("\n")),
    })
}

/// Format raw `tsc` output into the concise lines attached to a
/// `bynk.codegen.tsc_failed` diagnostic (#5057).
fn tsc_detail(stderr: &str) -> String {
    let parsed = crate::tsc_report::parse_tsc_output(stderr);
    if parsed.is_empty() {
        return stderr.trim().to_string();
    }
    parsed
        .iter()
        .map(|t| {
            format!(
                "tsc: {} at {}({},{}): {}",
                t.code, t.file, t.line, t.col, t.message
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the `bynk test --format json` document `text` says about the snippet.
fn interpret(
    code: ExitCode,
    text: &str,
    at: &Placement,
    expectations: &mut Vec<EvalExpectation>,
) -> EvalOutcome {
    let Ok(doc) = serde_json::from_str::<Value>(text) else {
        return EvalOutcome::Error(format!("the test run said: {}", text.trim()));
    };
    *expectations = doc["expectations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| expectation(e, at))
        .collect();
    let lines = |key: &str| -> Vec<String> {
        doc["error"][key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l.as_str().map(str::to_string))
            .collect()
    };
    let message = doc["error"]["message"].as_str().map(str::to_string);
    match doc["error"]["kind"].as_str() {
        Some("compile") => {
            let tsc = doc["error"]["stderr"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(tsc_detail);
            let mut diagnostics: Vec<EvalDiagnostic> = lines("diagnostics")
                .iter()
                .filter_map(|l| parse_diagnostic(l, at))
                .collect();
            if let Some(detail) = tsc
                && let Some(d) = diagnostics
                    .iter_mut()
                    .find(|d| d.code == crate::tsc_report::CODE)
            {
                d.message = format!("{}\n{detail}", d.message);
            }
            return EvalOutcome::Diagnostics(diagnostics);
        }
        Some("timeout") => {
            return EvalOutcome::TimedOut(message.unwrap_or_else(|| "timed out".to_string()));
        }
        Some(_) => {
            let mut parts: Vec<String> = message.into_iter().collect();
            parts.extend(doc["error"]["stderr"].as_str().map(str::to_string));
            return EvalOutcome::Error(parts.join("\n"));
        }
        None => {}
    }
    if let Some(eval) = doc.get("eval") {
        let ty = eval["type"].as_str().unwrap_or_default().to_string();
        return match eval.get("value") {
            Some(value) => EvalOutcome::Value {
                value: value.clone(),
                ty,
            },
            None => EvalOutcome::Failed(format!(
                "the snippet ran, but its value, of type `{ty}`, has no wire shape to report"
            )),
        };
    }
    let failure = doc["suites"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|s| s["cases"].as_array().into_iter().flatten())
        .find(|c| c["outcome"] == "fail")
        .map(|c| c["message"].as_str().unwrap_or("the snippet failed"));
    match failure {
        Some(message) => EvalOutcome::Failed(message.to_string()),
        None if code == ExitCode::SUCCESS => {
            EvalOutcome::Error("the snippet ran but reported no value".to_string())
        }
        None => EvalOutcome::Error(format!("the test run failed: {}", text.trim())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snippet_without_a_header_is_all_case_body() {
        assert_eq!(header_lines("let x = 1\nx + 1"), 0);
        assert_eq!(
            suite_text("demo.calc", "double(21)", EvalTier::Unit),
            (
                "suite demo.calc { case \"bynk eval\" { double(21)\n} }\n".to_string(),
                "suite demo.calc { case \"bynk eval\" { ".len()
            )
        );
    }

    #[test]
    fn leading_consumes_and_stub_lines_are_the_suites() {
        let snippet =
            "consumes shop.order { Placed }\n// a stub\nstub Clock.now() returns 0\nlet x = 1\nx";
        assert_eq!(header_lines(snippet), 3);
        assert_eq!(
            suite_text("demo.calc", snippet, EvalTier::Unit).0,
            "suite demo.calc { consumes shop.order { Placed }\n// a stub\nstub Clock.now() returns 0 case \"bynk eval\" {\nlet x = 1\nx\n} }\n"
        );
    }

    #[test]
    fn a_clause_with_an_open_bracket_runs_to_its_close() {
        let snippet = "consumes shop.order {\n  Placed,\n  Shipped,\n}\nlet n = 1\nn";
        assert_eq!(header_lines(snippet), 4);
    }

    #[test]
    fn a_clause_after_a_statement_is_the_bodys() {
        // It is a parse error there, and the compiler says so at its line.
        assert_eq!(header_lines("let x = 1\nconsumes a.b\nx"), 0);
    }

    const UNIT: &str = "\
context demo

consumes bynk { Fetch, Request, Method, Response }

type Percent = Int where InRange(0, 100)

fn double(n: Int) -> Int {
  n * 2
}

fn spin(n: Int) -> Int {
  spin(n + 1)
}

service relay {
  on call(url: String) -> Effect[Int] by Caller given Fetch {
    let res <- Fetch.send(Request {
      method: Get,
      url: url,
      contentType: None,
      authorization: None,
      headers: Map.empty(),
      body: None,
    })
    match res {
      Ok(r) => Effect.pure(r.status)
      Err(_) => Effect.pure(-1)
    }
  }
}
";

    const FETCH: &str = "\
consumes bynk { Fetch, Request, Method, Response }
let res <- Fetch.send(Request { method: Get, url: \"https://example.com\", contentType: None, authorization: None, headers: Map.empty(), body: None })
";

    /// A scratch project, removed when dropped.
    struct Project(PathBuf);

    impl std::ops::Deref for Project {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn project(tag: &str) -> Project {
        project_with(tag, UNIT)
    }

    fn project_with(tag: &str, unit: &str) -> Project {
        let root = std::env::temp_dir().join(format!("bynk_eval_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("bynk.toml"), "[project]\nname = \"p\"\n").unwrap();
        std::fs::write(root.join("src/demo.bynk"), unit).unwrap();
        // Not `canonicalize`, which gives a `\\?\` path on Windows that `tsc` refuses.
        Project(std::path::absolute(&root).unwrap())
    }

    fn eval_with(root: &Path, snippet: &str, timeout: Duration) -> EvalOutcome {
        evaluate(&EvalRequest {
            input: root.to_path_buf(),
            unit: "demo".to_string(),
            snippet: snippet.to_string(),
            buffers: HashMap::new(),
            suites: Vec::new(),
            timeout,
            tier: EvalTier::Unit,
        })
    }

    fn eval(root: &Path, snippet: &str) -> EvalOutcome {
        eval_with(root, snippet, Duration::from_secs(120))
    }

    fn value(outcome: EvalOutcome) -> (Value, String) {
        match outcome {
            EvalOutcome::Value { value, ty } => (value, ty),
            other @ (EvalOutcome::Diagnostics(_)
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected a value, got {other:?}"),
        }
    }

    /// One project, several evaluations: each is a real build and run.
    #[test]
    fn evaluates_in_a_units_scope() {
        let root = project("scope");

        let (v, ty) = value(eval(&root, "double(21)"));
        assert_eq!((v, ty.as_str()), (serde_json::json!(42), "Int"));

        // Earlier cells arrive as a preamble of `let`s.
        let (v, _) = value(eval(&root, "let x = 4\ndouble(x)"));
        assert_eq!(v, serde_json::json!(8));

        let (v, ty) = value(eval(&root, "[1, 2, 3]"));
        assert_eq!(
            (v, ty.as_str()),
            (serde_json::json!([1, 2, 3]), "List[Int]")
        );

        // A refined-type construction that succeeds, and one that fails.
        let (v, ty) = value(eval(&root, "Percent.of(50)"));
        assert_eq!(v, serde_json::json!({"kind": "Ok", "value": 50}));
        assert_eq!(ty, "Result[Percent, ValidationError]");
        let (v, _) = value(eval(&root, "Percent.of(500)"));
        assert_eq!(v["kind"], "Err");
        assert_eq!(v["error"]["message"], "must be in range [0, 100]");
    }

    #[test]
    fn a_capability_needs_a_stub() {
        let root = project("stub");
        // Unstubbed, the test runtime refuses: nothing reaches the network.
        match eval(&root, &format!("{FETCH}res")) {
            EvalOutcome::Failed(message) => {
                assert!(message.contains("`Fetch.send` is not stubbed"), "{message}");
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Diagnostics(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected a refusal, got {other:?}"),
        }
        // Stubbed in the preamble, it answers.
        let stubbed = format!(
            "stub Fetch.send(_) returns Ok(Response {{ status: 204, headers: Map.empty(), body: \"\" }})\n{FETCH}"
        );
        let (v, _) = value(eval(&root, &format!("{stubbed}res")));
        assert_eq!(v["kind"], "Ok");
        assert_eq!(v["value"]["status"], 204);
    }

    #[test]
    fn a_snippet_that_does_not_check_reports_diagnostics() {
        let root = project("diag");
        match eval(&root, "let x: Int = \"oops\"\nx") {
            EvalOutcome::Diagnostics(found) => {
                // In the snippet, on its line, at the column in the snippet.
                let d = found
                    .iter()
                    .find(|d| d.code == "bynk.types.let_annotation_mismatch")
                    .unwrap_or_else(|| panic!("{found:?}"));
                assert_eq!((d.file.as_deref(), d.line, d.col), (None, 1, 14));
                assert_eq!(d.severity, "error");
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected diagnostics, got {other:?}"),
        }
    }

    #[test]
    fn a_snippet_that_does_not_end_is_killed() {
        let root = project("timeout");
        let outcome = eval_with(&root, "spin(0)", Duration::from_secs(5));
        assert!(matches!(outcome, EvalOutcome::TimedOut(_)), "{outcome:?}");
    }

    #[test]
    fn an_unsaved_buffer_is_what_is_evaluated() {
        let root = project("buffer");
        let file = root.join("src/demo.bynk");
        let edited = UNIT.replace("n * 2", "n * 3");
        let outcome = evaluate(&EvalRequest {
            input: root.to_path_buf(),
            unit: "demo".to_string(),
            snippet: "double(2)".to_string(),
            buffers: HashMap::from([(file, edited)]),
            suites: Vec::new(),
            timeout: Duration::from_secs(120),
            tier: EvalTier::Unit,
        });
        assert_eq!(value(outcome).0, serde_json::json!(6));
    }

    #[test]
    fn an_unknown_unit_is_an_error() {
        let root = project("unknown");
        let outcome = evaluate(&EvalRequest {
            input: root.to_path_buf(),
            unit: "nope".to_string(),
            snippet: "1".to_string(),
            buffers: HashMap::new(),
            suites: Vec::new(),
            timeout: Duration::from_secs(5),
            tier: EvalTier::Unit,
        });
        assert!(matches!(outcome, EvalOutcome::Error(_)), "{outcome:?}");
    }

    #[test]
    fn a_short_line_is_a_diagnostic() {
        let at = |file: &str, line_offset, lines| Placement {
            file: PathBuf::from(file),
            line_offset,
            lines,
            prefix: 10,
        };
        let synthetic = at("/p/src/demo.eval.bynk", 0, 3);
        let d = parse_diagnostic(
            "/p/src/demo.eval.bynk:2:5: error[bynk.resolve.unknown_name]: unknown name `x`",
            &synthetic,
        )
        .unwrap();
        assert_eq!((d.file, d.line, d.col), (None, 2, 5));
        let d = parse_diagnostic(
            "/p/src/demo.bynk:7:1: warning[a.b]: odd: really",
            &synthetic,
        )
        .unwrap();
        assert_eq!(d.file.as_deref(), Some("/p/src/demo.bynk"));
        assert_eq!(d.message, "odd: really");
        let d = parse_diagnostic("error[a.b]: no place", &synthetic).unwrap();
        assert_eq!((d.line, d.col), (0, 0));
        // Built into a suite file, the lines ahead of the snippet and after it
        // are the suite's own, and so is a file of the same name elsewhere.
        let hosted = at("/p/tests/demo.bynk", 8, 2);
        let line = |path: &str, n: u32| format!("{path}:{n}:3: error[a.b]: here");
        let found = parse_diagnostic(&line("/p/tests/demo.bynk", 9), &hosted).unwrap();
        assert_eq!((found.file, found.line), (None, 1));
        for (path, n) in [
            ("/p/tests/demo.bynk", 4),
            ("/p/tests/demo.bynk", 11),
            ("/p/src/demo.bynk", 9),
        ] {
            let d = parse_diagnostic(&line(path, n), &hosted).unwrap();
            assert_eq!((d.file.as_deref(), d.line), (Some(path), n));
        }
    }

    #[test]
    fn brackets_in_strings_and_comments_do_not_extend_a_clause() {
        let snippet = "stub Fetch.send(_) returns Ok(Response { status: 200, headers: Map.empty(), body: \"(\" })\nconsumes a.b // (old)\nlet x = 1\nx";
        assert_eq!(header_lines(snippet), 2);
    }

    #[test]
    fn a_value_with_no_wire_shape_says_so() {
        let root = project("shapeless");
        match eval(&root, "Effect.pure(1)") {
            EvalOutcome::Failed(message) => {
                assert!(message.contains("no wire shape"), "{message}");
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Diagnostics(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected a report of no wire shape, got {other:?}"),
        }
    }

    const MAILER_UNIT: &str = "\
context demo

capability Mailer {
  fn send(to: String) -> Effect[Bool]
}

service api from http {
  on POST(\"/todos\") (body: String) -> Effect[HttpResult[String]] by v: Visitor given Mailer {
    let sent <- Mailer.send(\"bob\")
    if sent { Created(body) } else { BadRequest(\"no mail\") }
  }
}
";

    /// #3699: a `trace(Cap.op)` list, and one of its call records, have the
    /// wire shape of a record of the operation's parameters. The module's codec
    /// closure once held the list's codec but not the record's, so the
    /// generated TypeScript did not type-check.
    #[test]
    fn a_trace_of_call_records_reports_its_value() {
        let root = project_with("trace_records", MAILER_UNIT);
        let run =
            "stub Mailer.send(_) returns true\nlet r <- api.POST(\"/todos\", \"x\") by Visitor\n";
        let (v, ty) = value(eval(&root, &format!("{run}trace(Mailer.send)")));
        assert_eq!(
            (v, ty.as_str()),
            (
                serde_json::json!([{"to": "bob"}]),
                "List[__Mailer_send_Call]"
            )
        );
        let (v, _) = value(eval(&root, &format!("{run}trace(Mailer.send).get(0)")));
        assert_eq!(
            v,
            serde_json::json!({"kind": "Some", "value": {"to": "bob"}})
        );
        let (v, _) = value(eval(
            &root,
            &format!(
                "{run}match trace(Mailer.send).get(0) {{ Some(c) => Json.encode(c), None => \"\" }}"
            ),
        ));
        assert_eq!(v, serde_json::json!("{\"to\":\"bob\"}"));
    }

    const STUBBING_SUITE: &str = "\
suite demo {
  consumes bynk { Fetch, Request, Method, Response }
  stub Fetch.send(_) returns Ok(Response { status: 204, headers: Map.empty(), body: \"\" })

  case \"x\" {
    expect double(1) == 2
  }
}
";

    fn with_suite(root: &Path, text: &str) {
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(root.join("tests/demo.bynk"), text).unwrap();
    }

    #[test]
    fn a_suite_that_does_not_compile_does_not_block_an_evaluation() {
        let root = project("broken_suite");
        with_suite(
            &root,
            "suite demo {\n  case \"broken\" {\n    let x: Int = \"no\"\n    expect x == 1\n  }\n}\n",
        );
        // Another unit's suite, left out as well, still builds a module that
        // type-checks beside the evaluation's.
        std::fs::write(
            root.join("src/other.bynk"),
            "commons other\n\nfn one() -> Int {\n  1\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("tests/other.bynk"),
            "suite other {\n  case \"one\" {\n    expect one() == 1\n  }\n}\n",
        )
        .unwrap();
        assert_eq!(value(eval(&root, "double(2)")).0, serde_json::json!(4));
    }

    #[test]
    fn a_named_suite_is_built_in_and_its_stubs_apply() {
        let root = project("named_suite");
        with_suite(&root, STUBBING_SUITE);
        let send = FETCH.to_string() + "res";
        // Left out, the suite's stub is not there to answer.
        assert!(matches!(eval(&root, &send), EvalOutcome::Failed(_)));
        // Named, it is, and the snippet needs no stub of its own.
        let request = |suites: Vec<String>| EvalRequest {
            input: root.to_path_buf(),
            unit: "demo".to_string(),
            snippet: FETCH.to_string() + "res",
            buffers: HashMap::new(),
            suites,
            timeout: Duration::from_secs(120),
            tier: EvalTier::Unit,
        };
        let (v, _) = value(evaluate(&request(vec!["demo".to_string()])));
        assert_eq!(v["value"]["status"], 204);
        // And a named suite that does not compile is reported.
        with_suite(
            &root,
            "suite demo {\n  case \"x\" {\n    let n: Int = \"no\"\n  }\n}\n",
        );
        match evaluate(&request(vec!["demo".to_string()])) {
            EvalOutcome::Diagnostics(d) => {
                let d = &d[0];
                assert_eq!(d.line, 3, "{d:?}");
                assert!(
                    d.file.as_deref().is_some_and(|f| f.ends_with("demo.bynk")),
                    "{d:?}"
                );
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected the suite's diagnostics, got {other:?}"),
        }
    }

    fn request(root: &Path, snippet: &str, suites: &[&str]) -> EvalRequest {
        EvalRequest {
            input: root.to_path_buf(),
            unit: "demo".to_string(),
            snippet: snippet.to_string(),
            buffers: HashMap::new(),
            suites: suites.iter().map(|s| s.to_string()).collect(),
            timeout: Duration::from_secs(120),
            tier: EvalTier::Unit,
        }
    }

    fn report(root: &Path, snippet: &str, suites: &[&str]) -> Value {
        serde_json::to_value(evaluate_report(&request(root, snippet, suites))).unwrap()
    }

    /// (line, col, passed) of each of a report's expectations.
    fn places(report: &Value) -> Vec<(u64, u64, bool)> {
        report["expectations"]
            .as_array()
            .map(|all| {
                all.iter()
                    .map(|e| {
                        (
                            e["line"].as_u64().unwrap(),
                            e["col"].as_u64().unwrap(),
                            e["passed"].as_bool().unwrap(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// #3776: the value and every `expect`'s outcome, in one run, at the snippet's own positions:
    /// the issue's example, passing and failing and `is` and duplicate expectations together,
    /// with and without a suite (whose own lines shift the synthetic file's).
    #[test]
    fn every_expectation_is_reported_beside_the_value() {
        let root = project("expectations");
        let snippet = "let a = double(750)\nexpect a == 1\nexpect a > 99999\nexpect a == 1500\nlet o: Option[Int] = None\nexpect o is Some(_)\nexpect a == 1\na";
        for suites in [&[][..], &["demo"][..]] {
            if !suites.is_empty() {
                with_suite(
                    &root,
                    "suite demo {\n  case \"one\" {\n    expect 1 == 1\n  }\n}\n",
                );
            }
            let report = report(&root, snippet, suites);
            assert_eq!(report["value"], 1500, "{suites:?}: {report}");
            assert_eq!(report["type"], "Int");
            assert_eq!(
                places(&report),
                vec![
                    (2, 1, false),
                    (3, 1, false),
                    (4, 1, true),
                    (6, 1, false),
                    (7, 1, false),
                ],
                "{suites:?}: {report}"
            );
            let all = report["expectations"].as_array().unwrap();
            // A failed comparison says what it expected and what it found.
            assert_eq!(all[0]["text"], "expect a == 1");
            assert_eq!(all[0]["expected"], "a == 1");
            assert_eq!(all[0]["actual"], "1500 == 1");
            assert_eq!(all[1]["expected"], "a > 99999");
            assert_eq!(all[1]["actual"], "1500 > 99999");
            // A passing one says nothing more.
            assert!(all[2].get("expected").is_none() && all[2].get("message").is_none());
            // An `is` has no expected and actual, and its own report is kept.
            assert_eq!(all[3]["text"], "expect o is Some(_)");
            assert!(all[3].get("expected").is_none() && all[3].get("actual").is_none());
            assert!(
                all[3]["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("None")),
                "{}",
                all[3]
            );
            // The same `expect` on another line is its own outcome, at its own line.
            assert_eq!(all[4]["text"], all[0]["text"]);
            // The failed expectations are the document's, not an error.
            assert!(report.get("error").is_none(), "{report}");
        }
    }

    /// Every expectation holding, and a snippet with none, report as they did: the document has
    /// `expectations` only when the snippet ran an `expect`.
    #[test]
    fn a_passing_snippet_lists_its_expectations_and_a_plain_one_has_none() {
        let root = project("expect_pass");
        let report = report(
            &root,
            "expect double(2) == 4\nexpect double(3) == 6\ndouble(4)",
            &[],
        );
        assert_eq!(report["value"], 8, "{report}");
        assert_eq!(
            places(&report),
            vec![(1, 1, true), (2, 1, true)],
            "{report}"
        );
        let plain = report_of(&root, "double(4)");
        assert!(plain.get("expectations").is_none(), "{plain}");
    }

    fn report_of(root: &Path, snippet: &str) -> Value {
        report(root, snippet, &[])
    }

    /// A fault after a failed expectation ends the run as a fault does, with the expectations
    /// recorded so far.
    #[test]
    fn a_fault_after_a_failed_expectation_keeps_the_expectations_so_far() {
        let root = project("expect_fault");
        let (consumes, send) = FETCH.split_once('\n').unwrap();
        let snippet = format!("{consumes}\nexpect double(1) == 3\n{send}res");
        let report = report(&root, &snippet, &[]);
        assert_eq!(report["error"]["kind"], "runtime", "{report}");
        assert!(report.get("value").is_none(), "{report}");
        assert_eq!(places(&report), vec![(2, 1, false)], "{report}");
    }

    /// A failed `expect … is P(x)` that binds ends the run: `x` would be read off a value that
    /// did not match. The failure is recorded, then reported as the run's error.
    #[test]
    fn a_failed_is_that_binds_ends_the_run() {
        let root = project("expect_binds");
        let report = report(
            &root,
            "let o: Option[Int] = None\nexpect o is Some(x)\nx + 1",
            &[],
        );
        assert_eq!(report["error"]["kind"], "runtime", "{report}");
        assert!(report.get("value").is_none(), "{report}");
        assert_eq!(places(&report), vec![(2, 1, false)], "{report}");
        // And one that holds binds, and the snippet goes on.
        let held = report_of(
            &root,
            "let o: Option[Int] = Some(4)\nexpect o is Some(x)\nx + 1",
        );
        assert_eq!(held["value"], 5, "{held}");
        assert_eq!(places(&held), vec![(2, 1, true)], "{held}");
    }

    /// The other forms that throw are recorded as the comparison is: a snapshot with nothing to
    /// match, and an `expect` nested in a block.
    #[test]
    fn a_snapshot_and_a_nested_expect_are_recorded() {
        let root = project("expect_forms");
        let snippet = "let a = double(2)\nexpect a matches snapshot \"none\"\nlet n = if a > 0 {\n  expect a == 3\n  1\n} else {\n  0\n}\na";
        let report = report(&root, snippet, &[]);
        assert_eq!(report["value"], 4, "{report}");
        assert_eq!(
            places(&report),
            vec![(2, 1, false), (4, 3, false)],
            "{report}"
        );
        assert_eq!(
            report["expectations"][0]["text"],
            "expect a matches snapshot \"none\""
        );
    }

    /// A `violates` claim throws from a runtime helper, inside the check: each way it fails is
    /// recorded, and the one that holds passes.
    #[test]
    fn a_violates_claim_is_recorded_each_way_it_fails() {
        let unit = "context demo\n\nagent Account {\n  key id: String\n\n  store balance: Cell[Int] = 0\n  store entries: Cell[Int] = 0\n\n  invariant non_negative:\n    balance >= 0\n\n  invariant few_entries:\n    entries <= 3\n\n  on call withdraw(n: Int) -> Effect[()] {\n    balance.update((b) => b - n)\n  }\n\n  on call noop() -> Effect[()] {\n    Effect.pure(())\n  }\n}\n";
        let root = project_with("expect_violates", unit);
        let snippet = "expect Account(\"a\").withdraw(5) violates non_negative\nexpect Account(\"b\").noop() violates non_negative\nexpect Account(\"c\").withdraw(5) violates few_entries\n7";
        let report = report(&root, snippet, &[]);
        assert_eq!(report["value"], 7, "{report}");
        assert_eq!(
            places(&report),
            vec![(1, 1, true), (2, 1, false), (3, 1, false)],
            "{report}"
        );
        let all = report["expectations"].as_array().unwrap();
        assert!(
            all[1]["message"]
                .as_str()
                .is_some_and(|m| m.contains("without faulting")),
            "{}",
            all[1]
        );
        assert!(
            all[2]["message"]
                .as_str()
                .is_some_and(|m| m.contains("not few_entries")),
            "{}",
            all[2]
        );
    }

    const ANSWERS_UNIT: &str = "\
context demo

consumes bynk { ContentRange }

capability Mailer {
  fn send(to: String) -> Effect[Bool]
  fn notify(to: String, count: Int, urgent: Bool) -> Effect[()]
}

type Job = { id: String }

service api from http {
  on POST(\"/todos\") (body: String) -> Effect[HttpResult[String]] by v: Visitor given Mailer {
    let sent <- Mailer.send(\"bob\")
    if sent { Created(body) } else { BadRequest(\"no mail\") }
  }

  on GET(\"/ok\") () -> Effect[HttpResult[String]] by v: Visitor {
    Ok(\"fine\")
  }

  on GET(\"/none\") () -> Effect[HttpResult[String]] by v: Visitor {
    NoContent
  }

  on GET(\"/moved\") () -> Effect[HttpResult[String]] by v: Visitor {
    Found(\"/elsewhere\")
  }

  on GET(\"/text\") () -> Effect[HttpResult[String]] by v: Visitor {
    Raw(Bytes.fromUtf8(\"hi\\n\"), \"text/plain\")
  }

  on GET(\"/binary\") () -> Effect[HttpResult[String]] by v: Visitor {
    match Bytes.fromHex(\"ff00\") {
      Some(b) => Raw(b, \"application/octet-stream\")
      None => NoContent
    }
  }

  on GET(\"/stream\") () -> Effect[HttpResult[String]] by v: Visitor {
    Streaming(Stream.of([\"a\", \"b\"]))
  }

  on GET(\"/partial\") () -> Effect[HttpResult[String]] by v: Visitor {
    PartialContent(
      Stream.of([Bytes.fromUtf8(\"lo\")]),
      \"text/plain\",
      ContentRange { start: 3, end: 8, total: Some(12) }
    )
  }

  on GET(\"/open\") () -> Effect[HttpResult[String]] by v: Visitor {
    PartialContent(
      Stream.of([Bytes.fromUtf8(\"hello\")]),
      \"text/plain\",
      ContentRange { start: 0, end: 4 }
    )
  }

  on GET(\"/problem\") () -> Effect[HttpResult[String]] by v: Visitor {
    RawError(Conflict, Bytes.fromUtf8(\"nope\"), \"text/plain\")
  }

  on GET(\"/teapot\") () -> Effect[HttpResult[String]] by v: Visitor given Mailer {
    let _ <- Mailer.notify(\"amy\", 3, true)
    TooManyRequests(\"slow down\")
  }
}

service q from queue(\"jobs\") {
  on message(job: Job) -> Effect[QueueResult] by Producer {
    match job.id {
      \"a\" => Ack
      \"b\" => Retry(\"slow\")
      _ => RetryAfter(\"later\", 5.seconds)
    }
  }
}
";

    /// #3700: what a handler answers is reported as a value: `{variant, status, …}` with the
    /// fields the variant carries, for each family of `HttpResult`, and for `QueueResult`.
    #[test]
    fn a_handlers_answer_is_reported_as_a_value() {
        let root = project_with("answers", ANSWERS_UNIT);
        let stubs = "stub Mailer.send(_) returns true\nstub Mailer.notify(_, _, _) returns ()\n";
        let answer = |call: &str| {
            let (v, ty) = value(eval(&root, &format!("{stubs}let r <- {call}\nr")));
            (v, ty)
        };
        // A value: the payload is in its own wire shape.
        let (v, ty) = answer("api.POST(\"/todos\", \"x\") by Visitor");
        assert_eq!(
            (v, ty.as_str()),
            (
                serde_json::json!({"variant": "Created", "status": 201, "payload": "x"}),
                "HttpResult[String]"
            )
        );
        assert_eq!(
            answer("api.GET(\"/ok\") by Visitor").0,
            serde_json::json!({"variant": "Ok", "status": 200, "payload": "fine"})
        );
        // No body at all.
        assert_eq!(
            answer("api.GET(\"/none\") by Visitor").0,
            serde_json::json!({"variant": "NoContent", "status": 204})
        );
        // A message.
        assert_eq!(
            answer("api.GET(\"/teapot\") by Visitor").0,
            serde_json::json!({"variant": "TooManyRequests", "status": 429, "message": "slow down"})
        );
        // A redirect carries where it goes.
        assert_eq!(
            answer("api.GET(\"/moved\") by Visitor").0,
            serde_json::json!({"variant": "Found", "status": 302, "location": "/elsewhere"})
        );
        // A raw body is its text, or its bytes in base64 when they are not UTF-8.
        assert_eq!(
            answer("api.GET(\"/text\") by Visitor").0,
            serde_json::json!({"variant": "Raw", "status": 200, "body": "hi\n", "contentType": "text/plain"})
        );
        assert_eq!(
            answer("api.GET(\"/binary\") by Visitor").0,
            serde_json::json!({"variant": "Raw", "status": 200, "bodyBase64": "/wA=", "contentType": "application/octet-stream"})
        );
        // A stream is never drained.
        assert_eq!(
            answer("api.GET(\"/stream\") by Visitor").0,
            serde_json::json!({"variant": "Streaming", "status": 200, "stream": true})
        );
        // A part of a representation names its range, with the total when it is known.
        assert_eq!(
            answer("api.GET(\"/partial\") by Visitor").0,
            serde_json::json!({"variant": "PartialContent", "status": 206, "stream": true, "contentType": "text/plain", "range": {"start": 3, "end": 8, "total": 12}})
        );
        assert_eq!(
            answer("api.GET(\"/open\") by Visitor").0["range"],
            serde_json::json!({"start": 0, "end": 4})
        );
        // An error under a status the author chose carries that status.
        assert_eq!(
            answer("api.GET(\"/problem\") by Visitor").0,
            serde_json::json!({"variant": "RawError", "status": 409, "body": "nope", "contentType": "text/plain"})
        );
        // And a queue handler's verdict.
        let verdict = |id: &str| {
            value(eval(
                &root,
                &format!("let r <- q.message(Job {{ id: \"{id}\" }})\nr"),
            ))
            .0
        };
        assert_eq!(verdict("a"), serde_json::json!({"variant": "Ack"}));
        assert_eq!(
            verdict("b"),
            serde_json::json!({"variant": "Retry", "reason": "slow"})
        );
        assert_eq!(
            verdict("c"),
            serde_json::json!({"variant": "RetryAfter", "reason": "later", "delay": 5000})
        );
    }

    /// #3700: a page, and a page under an error status the author chose, carry their markup.
    #[test]
    fn a_page_is_reported_with_its_markup() {
        let unit = "context demo\n\nuses bynk.html\n\nservice api from http {\n  on GET(\"/page\") () -> Effect[HttpResult[()]] by v: Visitor {\n    Page(html\"<p>hi</p>\")\n  }\n\n  on GET(\"/gone\") () -> Effect[HttpResult[()]] by v: Visitor {\n    PageError(NotFound, html\"<h1>Gone</h1>\")\n  }\n}\n";
        let root = project_with("pages", unit);
        std::fs::write(
            root.join("bynk.toml"),
            "[project]\nname = \"p\"\n\n[unstable]\nallow = [\"bynk.html.typed\"]\n",
        )
        .unwrap();
        let answer = |call: &str| value(eval(&root, &format!("let r <- {call}\nr"))).0;
        assert_eq!(
            answer("api.GET(\"/page\") by Visitor"),
            serde_json::json!({"variant": "Page", "status": 200, "html": "<p>hi</p>"})
        );
        assert_eq!(
            answer("api.GET(\"/gone\") by Visitor"),
            serde_json::json!({"variant": "PageError", "status": 404, "html": "<h1>Gone</h1>"})
        );
    }

    /// #3700: the same answers with `--suite`, whose stubs apply.
    #[test]
    fn a_handlers_answer_is_reported_with_a_suite() {
        let root = project_with("answers_suite", ANSWERS_UNIT);
        with_suite(
            &root,
            "suite demo {\n  stub Mailer.send(_) returns true\n\n  case \"one\" {\n    expect 1 == 1\n  }\n}\n",
        );
        let snippet = "let r <- api.POST(\"/todos\", \"x\") by Visitor\nr";
        let report = report(&root, snippet, &["demo"]);
        assert_eq!(
            report["value"],
            serde_json::json!({"variant": "Created", "status": 201, "payload": "x"}),
            "{report}"
        );
    }

    /// #3700: a trace of a capability's calls: none, several, and an operation with several
    /// parameters, each a record of the operation's parameters.
    #[test]
    fn a_trace_reports_each_call_with_its_parameters() {
        let root = project_with("trace_shapes", ANSWERS_UNIT);
        let stubs = "stub Mailer.send(_) returns true\nstub Mailer.notify(_, _, _) returns ()\n";
        let trace = |run: &str, tail: &str| value(eval(&root, &format!("{stubs}{run}{tail}"))).0;
        assert_eq!(trace("", "trace(Mailer.send)"), serde_json::json!([]));
        let twice = "let a <- api.POST(\"/todos\", \"x\") by Visitor\nlet b <- api.POST(\"/todos\", \"y\") by Visitor\n";
        assert_eq!(
            trace(twice, "trace(Mailer.send)"),
            serde_json::json!([{"to": "bob"}, {"to": "bob"}])
        );
        let notify = "let a <- api.GET(\"/teapot\") by Visitor\n";
        assert_eq!(
            trace(notify, "trace(Mailer.notify)"),
            serde_json::json!([{"to": "amy", "count": 3, "urgent": true}])
        );
    }

    const BOUNDARY_UNIT: &str = "\
context demo

type Percent = Int where InRange(0, 100)

type Discount = { name: String, pct: Percent }

service api from http {
  on POST(\"/discounts\") (body: Discount) -> Effect[HttpResult[String]] by v: Visitor {
    Created(body.name)
  }
}
";

    fn system_report(root: &Path, snippet: &str, suites: &[&str]) -> Value {
        let request = EvalRequest {
            tier: EvalTier::System,
            ..request(root, snippet, suites)
        };
        serde_json::to_value(evaluate_report(&request)).unwrap()
    }

    /// #3798: at the system tier a snippet sends a raw `Wire(…)` body through the route's own
    /// boundary: a refused value is the router's `400 RefinementViolation` before the handler
    /// runs, a valid one is the handler's answer, and a typed call is the answer as at any tier.
    #[test]
    fn a_system_tier_snippet_reaches_the_routes_boundary() {
        let root = project_with("system_tier", BOUNDARY_UNIT);
        let refused = system_report(
            &root,
            "let r <- api.POST(\"/discounts\", Wire(\"{\\\"name\\\":\\\"a\\\",\\\"pct\\\":101}\")) by Visitor\nr",
            &[],
        );
        assert_eq!(refused["type"], "HttpOutcome[String]", "{refused}");
        assert_eq!(refused["value"]["variant"], "Rejected", "{refused}");
        assert_eq!(refused["value"]["status"], 400, "{refused}");
        assert_eq!(
            refused["value"]["rejection"], "RefinementViolation",
            "{refused}"
        );
        assert!(
            refused["value"]["detail"]
                .as_str()
                .is_some_and(|d| d.contains("pct")),
            "{refused}"
        );
        let valid = system_report(
            &root,
            "let r <- api.POST(\"/discounts\", Wire(\"{\\\"name\\\":\\\"a\\\",\\\"pct\\\":5}\")) by Visitor\nr",
            &[],
        );
        assert_eq!(
            valid["value"],
            serde_json::json!({"variant": "Created", "status": 201, "payload": "a"}),
            "{valid}"
        );
        let typed = system_report(
            &root,
            "let r <- api.POST(\"/discounts\", Discount { name: \"b\", pct: 7 }) by Visitor\nr",
            &[],
        );
        assert_eq!(typed["type"], "HttpResult[String]", "{typed}");
        assert_eq!(typed["value"]["payload"], "b", "{typed}");
        // An `expect` at this tier records its outcome too, at the snippet's own line.
        let expecting = system_report(
            &root,
            "let r <- api.POST(\"/discounts\", Wire(\"{\\\"name\\\":\\\"a\\\",\\\"pct\\\":101}\")) by Visitor\nexpect r is Handled(_)\nr",
            &[],
        );
        assert_eq!(places(&expecting), vec![(2, 1, false)], "{expecting}");
        assert_eq!(expecting["value"]["variant"], "Rejected", "{expecting}");
    }

    /// #3798: `Wire(…)` is still the system tier's: the unit tier refuses it, as it did.
    #[test]
    fn the_unit_tier_still_refuses_wire() {
        let root = project_with("unit_wire", BOUNDARY_UNIT);
        match eval(
            &root,
            "let r <- api.POST(\"/discounts\", Wire(\"{}\")) by Visitor\nr",
        ) {
            EvalOutcome::Diagnostics(d) => {
                assert!(
                    d.iter().any(|d| d.code == "bynk.test.wire_needs_system"),
                    "{d:?}"
                );
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected the refusal, got {other:?}"),
        }
    }

    /// #3798: `--suite` at the system tier builds the unit's `system` suite in and puts the
    /// snippet inside it, and a unit with no such suite is said so.
    #[test]
    fn a_system_snippet_is_hosted_by_the_units_system_suite() {
        let root = project_with("system_suite", BOUNDARY_UNIT);
        let snippet = "let r <- api.POST(\"/discounts\", Wire(\"{\\\"name\\\":\\\"a\\\",\\\"pct\\\":101}\")) by Visitor\nr";
        // Only a unit suite: it cannot host a system snippet.
        with_suite(
            &root,
            "suite demo {\n  case \"one\" {\n    expect 1 == 1\n  }\n}\n",
        );
        match evaluate(&EvalRequest {
            tier: EvalTier::System,
            ..request(&root, snippet, &["demo"])
        }) {
            EvalOutcome::Error(m) => assert!(m.contains("no system suite"), "{m}"),
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Diagnostics(_)
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)) => panic!("expected the refusal, got {other:?}"),
        }
        std::fs::write(
            root.join("tests/demo.bynk"),
            "suite demo as system {\n  case \"one\" {\n    let r <- api.POST(\"/discounts\", Discount { name: \"z\", pct: 1 }) by Visitor\n    expect r is Created(_)\n  }\n}\n",
        )
        .unwrap();
        let report = system_report(&root, snippet, &["demo"]);
        assert_eq!(
            report["value"]["rejection"], "RefinementViolation",
            "{report}"
        );
        // And the snippet's own `expect` is at its line in the snippet, past the suite's.
        let report = system_report(
            &root,
            &format!(
                "{}\nexpect r is Handled(_)\nr",
                snippet.trim_end_matches("\nr")
            ),
            &["demo"],
        );
        assert_eq!(places(&report), vec![(2, 1, false)], "{report}");
    }

    /// The exit status says an expectation failed, though there is a value.
    #[test]
    fn a_failed_expectation_is_not_a_pass() {
        let root = project("expect_exit");
        let failed = evaluate_report(&request(&root, "let a = double(1)\nexpect a == 3\n7", &[]));
        assert!(failed.succeeded() && !failed.passed());
        let held = evaluate_report(&request(&root, "let a = double(1)\nexpect a == 2\n7", &[]));
        assert!(held.passed());
    }

    #[test]
    fn an_error_in_the_unit_is_the_units_even_when_a_suite_hosts_the_snippet() {
        let root = project("hosted_unit_error");
        with_suite(&root, STUBBING_SUITE);
        // The unit and its suite are both `demo.bynk`, in different folders; the
        // error is on a line past the suite's own.
        let file = root.join("src/demo.bynk");
        let broken = format!("{UNIT}\nfn bad() -> Int {{\n  \"no\"\n}}\n");
        let line = broken.lines().position(|l| l.contains("\"no\"")).unwrap() as u32 + 1;
        let mut r = request(&root, "1", &["demo"]);
        r.buffers = HashMap::from([(file, broken)]);
        match evaluate(&r) {
            EvalOutcome::Diagnostics(d) => {
                let d = d
                    .iter()
                    .find(|d| d.line == line)
                    .unwrap_or_else(|| panic!("{d:?}"));
                assert!(
                    d.file.as_deref().is_some_and(|f| f.ends_with("demo.bynk")),
                    "{d:?}"
                );
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected diagnostics, got {other:?}"),
        }
    }

    #[test]
    fn a_unit_suite_hosts_the_snippet_whatever_other_suites_the_unit_has() {
        let root = project("tiers");
        with_suite(&root, STUBBING_SUITE);
        // Sorts before `demo.bynk`, and is not a unit suite.
        std::fs::write(
            root.join("tests/a_integration.bynk"),
            "suite demo as integration {\n  case \"integrated\" {\n    expect 1 == 1\n  }\n}\n",
        )
        .unwrap();
        let (v, _) = value(evaluate(&request(
            &root,
            &(FETCH.to_string() + "res"),
            &["demo"],
        )));
        assert_eq!(v["value"]["status"], 204);
    }

    #[test]
    fn a_suite_that_cannot_host_is_said_so() {
        let root = project("no_host");
        // No suite at all.
        match evaluate(&request(&root, "1", &["demo"])) {
            EvalOutcome::Error(m) => assert!(m.contains("no suite for `demo`"), "{m}"),
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Diagnostics(_)
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)) => panic!("{other:?}"),
        }
        // Only another tier's.
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(
            root.join("tests/demo.bynk"),
            "suite demo as integration {\n  case \"x\" {\n    expect 1 == 1\n  }\n}\n",
        )
        .unwrap();
        match evaluate(&request(&root, "1", &["demo"])) {
            EvalOutcome::Error(m) => assert!(m.contains("another tier"), "{m}"),
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Diagnostics(_)
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)) => panic!("{other:?}"),
        }
        // A suite that is not the unit's.
        match evaluate(&request(&root, "1", &["other"])) {
            EvalOutcome::Error(m) => assert!(m.contains("not the unit being evaluated"), "{m}"),
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Diagnostics(_)
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)) => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_suite_that_does_not_parse_is_left_out_as_the_target_it_names() {
        let sources = HashMap::from([(
            PathBuf::from("/p/tests/other.bynk"),
            "suite other {\n  case \"x\" {{{\n".to_string(),
        )]);
        assert_eq!(left_out_suites(&sources, &[]).len(), 1);
        // Named, the broken suite is kept, so its errors are the evaluation's.
        assert!(left_out_suites(&sources, &["other".to_string()]).is_empty());
    }

    #[test]
    fn a_report_leaves_out_value_and_type_when_it_has_an_error() {
        let report = EvalReport::from(EvalOutcome::Failed("no".to_string()));
        assert_eq!(
            serde_json::to_string(&report).unwrap(),
            r#"{"diagnostics":[],"error":{"kind":"runtime","message":"no"}}"#
        );
        let report = EvalReport::from(EvalOutcome::Value {
            value: serde_json::json!(1),
            ty: "Int".to_string(),
        });
        assert_eq!(
            serde_json::to_string(&report).unwrap(),
            r#"{"value":1,"type":"Int","diagnostics":[]}"#
        );
    }

    #[test]
    fn a_unit_the_parser_only_warns_about_is_found() {
        // Three nested `match`es draw a lint from the parser, not an error.
        let unit = "\
context demo

fn sum(a: Option[Int], b: Option[Int], c: Option[Int]) -> Int {
  match a {
    Some(x) => match b {
      Some(y) => match c {
        Some(z) => x + y + z
        None => 0
      }
      None => 0
    }
    None => 0
  }
}
";
        let root = project_with("lint", unit);
        let (v, _) = value(eval(&root, "sum(Some(1), Some(2), Some(3))"));
        assert_eq!(v, serde_json::json!(6));
    }

    /// #5056: two test files targeting the same unit must get distinct left-out
    /// case names so `bynk eval` does not report `bynk.suite.duplicate_case_name`.
    #[test]
    fn two_test_files_targeting_the_same_unit_do_not_collide() {
        let root = project("two_suites");
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(
            root.join("tests/x.bynk"),
            "suite demo {\n  case \"one\" {\n    expect double(1) == 2\n  }\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("tests/y.bynk"),
            "suite demo {\n  case \"two\" {\n    expect double(2) == 4\n  }\n}\n",
        )
        .unwrap();
        let (v, ty) = value(eval(&root, "1 + 1"));
        assert_eq!(v, serde_json::json!(2));
        assert_eq!(ty, "Int");
    }

    /// #5057: an `HttpResult` with a typed payload (`Int`, `List[Int]`, a record,
    /// or a payload-less variant of `HttpResult[Int]`) type-checks and prints.
    #[test]
    fn eval_reports_http_result_with_non_string_payloads() {
        let unit = "\
context demo

type Item = { count: Int }

fn one() -> Int { 1 }
";
        let root = project_with("http_result_payloads", unit);

        let (v, ty) = value(eval(&root, "let r: HttpResult[Int] = Ok(1)\nr"));
        assert_eq!(ty, "HttpResult[Int]");
        assert_eq!(
            v,
            serde_json::json!({"variant": "Ok", "status": 200, "payload": 1})
        );

        let (v, ty) = value(eval(
            &root,
            "let r: HttpResult[List[Int]] = Created([1, 2])\nr",
        ));
        assert_eq!(ty, "HttpResult[List[Int]]");
        assert_eq!(
            v,
            serde_json::json!({"variant": "Created", "status": 201, "payload": [1, 2]})
        );

        let (v, ty) = value(eval(
            &root,
            "let r: HttpResult[Item] = Ok(Item { count: 7 })\nr",
        ));
        assert_eq!(ty, "HttpResult[Item]");
        assert_eq!(
            v,
            serde_json::json!({"variant": "Ok", "status": 200, "payload": {"count": 7}})
        );

        let (v, ty) = value(eval(&root, "let r: HttpResult[Int] = NotFound\nr"));
        assert_eq!(ty, "HttpResult[Int]");
        assert_eq!(v, serde_json::json!({"variant": "NotFound", "status": 404}));
    }

    /// #5057: at `--tier system`, `__bynkEvalOutcome<T>` infers a non-string
    /// payload type (`Int`) on `HttpOutcome[Int]` for both `Handled` and `Rejected`.
    #[test]
    fn eval_system_tier_reports_http_outcome_with_int_payload() {
        let unit = "\
context demo

actor Visitor { auth = None }

type Count = Int where InRange(1, 10)

type Body = { n: Count }

service api from http {
  on POST(\"/double\") (body: Body) -> Effect[HttpResult[Int]] by Visitor {
    Effect.pure(Ok(body.n * 2))
  }
}
";
        let root = project_with("http_outcome_int", unit);

        let handled = system_report(
            &root,
            "let r <- api.POST(\"/double\", Wire(\"{\\\"n\\\":4}\")) by Visitor\nr",
            &[],
        );
        assert_eq!(handled["type"], "HttpOutcome[Int]", "{handled}");
        assert_eq!(
            handled["value"],
            serde_json::json!({"variant": "Ok", "status": 200, "payload": 8}),
            "{handled}"
        );

        let rejected = system_report(
            &root,
            "let r <- api.POST(\"/double\", Wire(\"{\\\"n\\\":99}\")) by Visitor\nr",
            &[],
        );
        assert_eq!(rejected["type"], "HttpOutcome[Int]", "{rejected}");
        assert_eq!(rejected["value"]["variant"], "Rejected", "{rejected}");
        assert_eq!(rejected["value"]["status"], 400, "{rejected}");
    }

    /// #5057: a `bynk.codegen.tsc_failed` diagnostic from `bynk eval` carries
    /// the underlying `tsc` error message once (on the first `tsc_failed` entry).
    #[test]
    fn tsc_failed_diagnostic_carries_tsc_message() {
        let placement = Placement {
            file: PathBuf::from("/p/src/demo.eval.bynk"),
            line_offset: 0,
            lines: 2,
            prefix: 0,
        };
        let doc = serde_json::json!({
            "error": {
                "kind": "compile",
                "diagnostics": [
                    "/p/src/demo.eval.bynk:1:1: error[bynk.codegen.tsc_failed]: the generated TypeScript for this code does not type-check",
                    "/p/src/demo.eval.bynk:2:1: error[bynk.codegen.tsc_failed]: the generated TypeScript for this code does not type-check"
                ],
                "stderr": "out/tests/demo.test.ts(223,17): error TS2345: Argument of type 'unknown' is not assignable to parameter of type 'number'.\n"
            }
        });
        let mut expectations = Vec::new();
        match interpret(
            ExitCode::FAILURE,
            &doc.to_string(),
            &placement,
            &mut expectations,
        ) {
            EvalOutcome::Diagnostics(diags) => {
                assert_eq!(diags.len(), 2, "{diags:?}");
                assert_eq!(diags[0].code, crate::tsc_report::CODE);
                assert!(
                    diags[0].message.contains("TS2345")
                        && diags[0]
                            .message
                            .contains("Argument of type 'unknown' is not assignable"),
                    "{}",
                    diags[0].message
                );
                assert!(
                    !diags[1].message.contains("TS2345"),
                    "second diagnostic should not repeat the tsc block: {}",
                    diags[1].message
                );
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected diagnostics, got {other:?}"),
        }
    }

    /// #5058: when a unit file has a parse error (recoverable or unrecoverable),
    /// `bynk eval` reports the parse diagnostics instead of "no `commons` or
    /// `context` named …".
    #[test]
    fn parse_errors_in_project_are_reported_not_hidden_as_missing_unit() {
        // Recoverable parse error (`variant_name_case`) in the target unit.
        let unit = "\
context demo

type S = enum { open, cancelled }
";
        let root = project_with("parse_err_recoverable", unit);
        match eval(&root, "1") {
            EvalOutcome::Diagnostics(diags) => {
                assert!(
                    diags
                        .iter()
                        .any(|d| d.code == "bynk.parse.variant_name_case"),
                    "{diags:?}"
                );
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected parse diagnostics, got {other:?}"),
        }

        // Unrecoverable header typo so no unit header parses cleanly.
        let root_header = project_with("parse_err_header", "contxt demo\nfn one() -> Int { 1 }\n");
        match eval(&root_header, "1") {
            EvalOutcome::Diagnostics(diags) => {
                assert!(!diags.is_empty(), "{diags:?}");
                assert!(
                    diags
                        .iter()
                        .all(|d| d.file.as_deref().is_some_and(|f| f.ends_with("demo.bynk"))),
                    "{diags:?}"
                );
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected parse diagnostics, got {other:?}"),
        }

        // Lex error inside the target unit.
        let root_lex = project_with(
            "parse_err_lex",
            "context demo\nfn bad() -> String { \"unterminated }\n",
        );
        match eval(&root_lex, "1") {
            EvalOutcome::Diagnostics(diags) => {
                assert!(!diags.is_empty(), "{diags:?}");
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)
            | EvalOutcome::Error(_)) => panic!("expected lex diagnostics, got {other:?}"),
        }

        // Mistyped `--unit` still reports missing unit even if another unit has a parse error.
        let root_mistyped = project("parse_err_mistyped_unit");
        std::fs::write(
            root_mistyped.join("src/billing.bynk"),
            "context billing\n\ntype S = enum { open, closed }\n",
        )
        .unwrap();
        let req = EvalRequest {
            unit: "dmeo".to_string(),
            ..request(&root_mistyped, "1", &[])
        };
        match evaluate(&req) {
            EvalOutcome::Error(msg) => {
                assert!(
                    msg.contains("no `commons` or `context` named `dmeo`"),
                    "{msg}"
                );
            }
            other @ (EvalOutcome::Value { .. }
            | EvalOutcome::Diagnostics(_)
            | EvalOutcome::Failed(_)
            | EvalOutcome::TimedOut(_)) => {
                panic!("expected missing-unit error for mistyped --unit, got {other:?}")
            }
        }
    }
}
