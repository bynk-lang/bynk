//! #5301 (agent onboarding S3, `design/tracks/agent-onboarding.md` §4.4): **every machine-applicable
//! fix compiles.** A diagnostic's fix is the compiler telling the author, or an agent, what to write.
//! One that leaves the code broken costs more than none, because it is followed. So each negative
//! fixture's fixes are applied with the rule `bynk check --fix` and the editor's `source.fixAll.bynk`
//! share (`bynk_syntax::fix::select`), the fixed project is checked again, and:
//!
//! - **a machine-applicable fix** (taken by `select`) must remove the diagnostic it targets, and no
//!   error may appear that was not there before: for every diagnostic code, the errors after are no
//!   more than the errors before less the fixes taken for it;
//! - **a fix a batch does not take** is applied alone and must introduce no error: for every code, no
//!   more errors after than before. That is a `MaybeIncorrect` fix (it changes what the code means) and a
//!   machine-applicable suggestion the batch leaves out (the diagnostic offers a choice of several, or the
//!   fix would delete a `//` comment), both of which the editor still offers.
//!
//! The gate rides the negative-fixture loop (`e2e::negative_fixtures`), which has already compiled
//! each fixture, so only a fixture with a fix is compiled a second time.
//!
//! A fixture a gate finds failing that is not worth fixing now is on [`ALLOWED`]: a named, counted
//! list that can only shrink (an entry that passes again fails the test until it is removed, and the
//! count is pinned in [`ALLOWED_COUNT`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bynk_syntax::error::{Applicability, CompileError, Severity, Suggestion};
use bynk_syntax::fix::{apply, lone_fix, select};
use bynk_syntax::span::Span;

/// The most passes that may take edits, as `bynk check --fix`: past it two fixes undo each other.
const PASS_CAP: usize = 10;

/// A file of a fixture: its identity path (relative to the fixture's source root) and its text.
pub(super) type File = (PathBuf, String);

/// An error and the file it is in (`None` for a project-level one).
type Attributed = (Option<PathBuf>, CompileError);

/// A diagnostic code that rose: the code, how many were allowed, how many there are, and a message.
type Rose = (String, usize, usize, Option<String>);

/// How many errors there are of each diagnostic code.
type Counts = BTreeMap<String, usize>;

/// What a gate found wrong with one fixture's fixes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Violation {
    /// `machine-applicable`, `maybe-incorrect`, or `machine-applicable-choice` (a machine-applicable
    /// suggestion a batch does not take, applied alone).
    pub(super) kind: &'static str,
    /// The diagnostic code the fix is for (for the batch, the codes whose fixes it took, joined by
    /// `+`).
    pub(super) code: String,
    /// What was wrong, naming the fix and the error it left or introduced.
    pub(super) detail: String,
}

/// One diagnostic of the fixture as it is: the file it is in (`None` for a project-level one) and
/// the error.
pub(super) struct Found<'a> {
    pub(super) file: Option<&'a Path>,
    pub(super) error: &'a CompileError,
}

fn counts<'a>(errors: impl IntoIterator<Item = &'a CompileError>) -> Counts {
    let mut out = Counts::new();
    for e in errors {
        if Severity::for_error(e) == Severity::Error {
            *out.entry(e.category.to_string()).or_default() += 1;
        }
    }
    out
}

/// The codes whose errors rose, with their messages, or `None` when none did. `allowed` is how many
/// errors of each code the fixes taken may have removed.
fn rose(before: &Counts, taken: &Counts, after: &[&CompileError]) -> Option<Vec<Rose>> {
    let after_counts = counts(after.iter().copied());
    let mut out = Vec::new();
    for (code, now) in &after_counts {
        let was = before.get(code).copied().unwrap_or(0);
        let removed = taken.get(code).copied().unwrap_or(0);
        let allowed = was.saturating_sub(removed);
        if *now > allowed {
            let message = after
                .iter()
                .find(|e| e.category == code.as_str())
                .map(|e| e.message.clone());
            out.push((code.clone(), allowed, *now, message));
        }
    }
    (!out.is_empty()).then_some(out)
}

fn describe(rose: Vec<Rose>) -> String {
    rose.into_iter()
        .map(|(code, allowed, now, message)| {
            format!(
                "{code}: {now} after, at most {allowed} allowed ({})",
                message.unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Check the fixes of a fixture whose files are `files` and whose diagnostics are `found`.
/// `recheck` compiles the fixture with the files replaced by the given texts and returns the errors
/// it reports, each with the file it is in (every severity; the gate reads only the errors). Returns
/// every violation, none when the fixes are sound or there are none.
///
/// The machine-applicable fixes are applied as `bynk check --fix` applies them: a pass, a recheck,
/// and another pass for what the recheck shows, until a pass takes nothing (at most `PASS_CAP`, the
/// cap `check --fix` has). A cascade is allowed only as that command allows it, since a diagnostic
/// the first pass uncovers is fixed by the next. The state it ends in is what is judged.
pub(super) fn evaluate(
    files: &[File],
    found: &[Found<'_>],
    recheck: &dyn Fn(&[File]) -> Vec<Attributed>,
) -> Vec<Violation> {
    let before = counts(found.iter().map(|f| f.error));
    let text_of = |path: &Path| {
        files
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, t)| t.as_str())
    };
    let mut violations = Vec::new();

    // Machine-applicable: the batch `check --fix` would take, applied to a fixpoint.
    let mut changed: Vec<File> = files.to_vec();
    let mut taken = Counts::new();
    let mut state: Vec<Attributed> = found
        .iter()
        .map(|f| (f.file.map(Path::to_path_buf), f.error.clone()))
        .collect();
    let mut passes = 0;
    let mut settled = false;
    while passes < PASS_CAP {
        let mut any = false;
        let mut next = changed.clone();
        for (path, text) in &changed {
            let errors: Vec<&CompileError> = state
                .iter()
                .filter(|(file, _)| file.as_deref() == Some(path.as_path()))
                .map(|(_, e)| e)
                .collect();
            let selection = select(text, errors);
            if selection.edits.is_empty() {
                continue;
            }
            any = true;
            if passes == 0 {
                for category in &selection.categories {
                    *taken.entry((*category).to_string()).or_default() += 1;
                }
            }
            if let Some(slot) = next.iter_mut().find(|(p, _)| p == path) {
                slot.1 = apply(text, &selection.edits);
            }
        }
        if !any {
            settled = true;
            break;
        }
        changed = next;
        passes += 1;
        state = recheck(&changed);
    }
    if passes > 0 {
        let after: Vec<&CompileError> = state
            .iter()
            .map(|(_, e)| e)
            .filter(|e| Severity::for_error(e) == Severity::Error)
            .collect();
        let fixed: Vec<String> = taken.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        let codes: Vec<&str> = taken.keys().map(String::as_str).collect();
        if !settled {
            violations.push(Violation {
                kind: "machine-applicable",
                code: codes.join("+"),
                detail: format!(
                    "the fixes for {} had not settled after {PASS_CAP} passes; a fix keeps being offered after it is applied",
                    fixed.join(", ")
                ),
            });
        } else if let Some(rose) = rose(&before, &taken, &after) {
            violations.push(Violation {
                kind: "machine-applicable",
                code: codes.join("+"),
                detail: format!(
                    "after the fixes for {} the check reports more than it should: {}",
                    fixed.join(", "),
                    describe(rose)
                ),
            });
        }
    }

    // Applied alone, each with only "no new error" required: a `MaybeIncorrect` fix (it may change what
    // the code means, so a batch never takes it) and a machine-applicable suggestion a batch does not
    // take, because the diagnostic offers a choice of several or the fix would delete a comment (the
    // editor still offers both).
    for f in found {
        let Some(path) = f.file else {
            continue;
        };
        let Some(text) = text_of(path) else {
            continue;
        };
        if Severity::for_error(f.error) == Severity::Hint {
            continue;
        }
        for s in &f.error.suggestions {
            let kind = match s.applicability {
                Applicability::MaybeIncorrect => "maybe-incorrect",
                Applicability::MachineApplicable if left_to_the_editor(f.error, s, text) => {
                    "machine-applicable-choice"
                }
                _ => continue,
            };
            if !sound(text, &s.edits) {
                continue;
            }
            let mut changed: Vec<File> = files.to_vec();
            let mut edits = s.edits.clone();
            edits.sort_by_key(|(span, _)| (span.start, span.end));
            if let Some(slot) = changed.iter_mut().find(|(p, _)| p == path) {
                slot.1 = apply(text, &edits);
            }
            let after = recheck(&changed);
            let after: Vec<&CompileError> = after
                .iter()
                .map(|(_, e)| e)
                .filter(|e| Severity::for_error(e) == Severity::Error)
                .collect();
            if let Some(rose) = rose(&before, &Counts::new(), &after) {
                violations.push(Violation {
                    kind,
                    code: f.error.category.to_string(),
                    detail: format!(
                        "`{}` (for {}) adds an error: {}",
                        s.message,
                        f.error.category,
                        describe(rose)
                    ),
                });
            }
        }
    }
    violations
}

/// A machine-applicable suggestion that `select` does not take: its diagnostic offers more than one
/// (a choice), or applying it would delete a `//` comment unseen. The editor still offers it.
fn left_to_the_editor(error: &CompileError, suggestion: &Suggestion, text: &str) -> bool {
    if lone_fix(error).is_none() {
        return true;
    }
    suggestion.edits.iter().any(|(span, replacement)| {
        text.get(span.start..span.end)
            .is_some_and(|old| old.contains("//") && !replacement.contains("//"))
    })
}

/// The edits are in bounds, on char boundaries, not reversed and do not overlap one another.
fn sound(text: &str, edits: &[(Span, String)]) -> bool {
    let ok = |s: Span| {
        s.start <= s.end && text.is_char_boundary(s.start) && text.is_char_boundary(s.end)
    };
    if !edits.iter().all(|(s, _)| s.end <= text.len() && ok(*s)) {
        return false;
    }
    !edits.iter().enumerate().any(|(i, (a, _))| {
        edits[i + 1..].iter().any(|(b, _)| {
            a.start < b.end && b.start < a.end
                || (a.start == a.end && a.start == b.start && b.start == b.end)
        })
    })
}

/// Fixes the gate found unsound and that are not fixed yet: the fixture's directory name, the kind of
/// violation, the diagnostic code of the fix, and why. An entry exempts only a violation with that
/// fixture, kind and code, so another violation in the same fixture still fails. The list can only
/// shrink: an entry that no violation matches any more fails the test until it is removed, and
/// [`ALLOWED_COUNT`] pins its length, so adding an entry is a change a reviewer sees.
pub(super) const ALLOWED: &[(&str, &str, &str, &str)] = &[
    (
        "2387_embed_asset_commons_conflict",
        "maybe-incorrect",
        "bynk.uses.ambiguous_name",
        "by design: `ambiguous_name`'s alias and select fixes are a choice (`MaybeIncorrect`), and the choice that is not the one the code meant leaves a type error",
    ),
    (
        "3959_kind_needs_parameter",
        "maybe-incorrect",
        "bynk.given.kind_needs_parameter",
        "the fix binds `Store: Kv` in `given` but the body still names the kind (`Kv.delete`), so `undeclared_capability`; the use sites need renaming (follow-up A)",
    ),
    (
        "3959_kind_needs_parameter_test_only",
        "maybe-incorrect",
        "bynk.given.kind_needs_parameter",
        "as `3959_kind_needs_parameter`, in a suite helper (follow-up A)",
    ),
    (
        "3959_shared_as_parameter",
        "machine-applicable",
        "bynk.given.shared_as_parameter",
        "the machine-applicable fix drops the binding (`given L: Logger` to `given Logger`) but the body still names `L`, so `unknown_name`; `check --fix` refuses it (follow-up A)",
    ),
    (
        "3983_helper_given_service_seam",
        "machine-applicable",
        "bynk.given.unused_capability",
        "a suite helper's `given Pay` names a consumed context's service seam, not a capability (`unknown_capability`), and the body calls it, yet `unused_capability` also fires and its machine-applicable fix (removing the entry) leaves `fn_effectful` (follow-up D)",
    ),
    (
        "406_match_refined_no_wildcard_non_exhaustive",
        "maybe-incorrect",
        "bynk.match.refined_pattern_is_range",
        "by design: replacing a refined pattern with a range (`MaybeIncorrect`) changes which values the match covers, and the range chosen leaves another gap",
    ),
    (
        "4784_suite_selects_bynk_export_target_selects_consumed",
        "machine-applicable",
        "bynk.consumes.type_not_selected",
        "the machine-applicable `consumes registry.admission { Refusal }` clashes with a `Refusal` already in scope from `bynk` (`name_conflict`); `check --fix` refuses it (follow-up B)",
    ),
    (
        "4996_bare_if_effect",
        "maybe-incorrect",
        "bynk.parse.bare_expression_statement",
        "the parser cannot see types, so the `let _ =` fix (`MaybeIncorrect`) is offered for an effectful `if` too, where it leaves `unbound_effect` (follow-up C)",
    ),
    (
        "5008_bare_if_effect_pure",
        "maybe-incorrect",
        "bynk.parse.bare_expression_statement",
        "as `4996_bare_if_effect` (follow-up C)",
    ),
    (
        "5008_bare_if_logger",
        "maybe-incorrect",
        "bynk.parse.bare_expression_statement",
        "as `4996_bare_if_effect` (follow-up C)",
    ),
    (
        "5008_bare_match_effect_pure",
        "maybe-incorrect",
        "bynk.parse.bare_expression_statement",
        "as `4996_bare_if_effect`, for a `match` (follow-up C)",
    ),
];

/// How many entries [`ALLOWED`] has. Lower it when an entry is removed; it is never raised.
pub(super) const ALLOWED_COUNT: usize = 11;

/// The gate's state over a run of the negative fixtures.
#[derive(Default)]
pub(super) struct Gate {
    violations: BTreeMap<String, Vec<Violation>>,
    /// The code the notes and suggestion messages quote, once per diagnostic code and snippet, with
    /// the first fixture that showed it.
    snippets: BTreeMap<(String, String), String>,
    /// Fixtures with a fix of any kind, and how many fixes were rechecked.
    pub(super) with_fixes: usize,
    pub(super) rechecks: usize,
}

/// What kind of code a backticked snippet in a note or help is, and so whether the gate can test it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Snippet {
    /// A complete declaration (`capability Mail = Email`): tested, it must parse as an item.
    Declaration,
    /// An annotation (`@limit(100)`): tested, it must parse where an annotation goes.
    Annotation,
    /// A complete statement (`let x = 1`, `do Logger.info(…)` without a placeholder): tested, it must
    /// parse in a function body.
    Statement,
    /// Carries a placeholder (`…`, `<name>`): the author fills it in, so there is nothing to parse.
    Placeholder,
    /// A name, keyword, path, flag or command: no code structure to test.
    Word,
    /// Anything else (an expression, a pattern, a type, a fragment): not placed mechanically.
    Fragment,
}

/// A snippet that starts with one of these and goes on is a whole declaration. A bare header
/// (`suite shop.api`, `commons x for tests`, `exports capability`) is a fragment of one.
const DECLARATION_KEYWORDS: &[&str] = &[
    "capability",
    "type",
    "fn",
    "provides",
    "consumes",
    "service",
    "agent",
    "actor",
    "event",
];

/// `<name>`: an angle-bracketed word, which a reader replaces. (`<-` and comparisons are not.)
fn has_angle_placeholder(text: &str) -> bool {
    text.match_indices('<').any(|(i, _)| {
        let rest = &text[i + 1..];
        rest.find('>').is_some_and(|end| {
            let inner = &rest[..end];
            inner
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
                && inner
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ' | '.'))
        })
    })
}

/// Classify one backticked snippet.
pub(super) fn classify(snippet: &str) -> Snippet {
    let text = snippet.trim();
    if text.contains('…') || text.contains("...") || has_angle_placeholder(text) {
        return Snippet::Placeholder;
    }
    let mut words = text.split_whitespace();
    let first = words.next().unwrap_or("");
    let more = words.next().is_some();
    if !more && !(first.starts_with('@') && first.contains('(')) {
        return Snippet::Word;
    }
    if first.starts_with('@') && first.contains('(') {
        return Snippet::Annotation;
    }
    if more && DECLARATION_KEYWORDS.contains(&first) {
        return Snippet::Declaration;
    }
    if more && (first == "let" || first == "do") {
        return Snippet::Statement;
    }
    Snippet::Fragment
}

fn parses(source: &str) -> bool {
    let Ok(tokens) = bynk_syntax::lexer::tokenize(source) else {
        return false;
    };
    bynk_syntax::parser::parse_unit(&tokens, source).is_ok()
}

/// Whether `snippet`, of a tested class, parses in a place its class goes.
pub(super) fn snippet_parses(class: Snippet, snippet: &str) -> bool {
    match class {
        Snippet::Declaration => {
            parses(&format!("context x\n\n{snippet}\n"))
                || parses(&format!("commons x\n\n{snippet}\n"))
        }
        Snippet::Annotation => [
            format!("context x\n\ncapability Q = Queue {snippet}\n"),
            format!("context x\n\n{snippet}\nagent A {{\n  key id: String\n}}\n"),
            format!(
                "context x\n\nservice s from http {{\n  {snippet}\n  on GET(\"/\") () -> Effect[HttpResult[String]] by v: Visitor {{\n    Ok(\"x\")\n  }}\n}}\n"
            ),
        ]
        .iter()
        .any(|source| parses(source)),
        Snippet::Statement => parses(&format!(
            "commons x\n\nfn f() -> Effect[()] {{\n  {snippet}\n  Effect.pure(())\n}}\n"
        )),
        _ => true,
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
    for entry in std::fs::read_dir(from)
        .unwrap_or_else(|e| panic!("{}: {e}", from.display()))
        .flatten()
    {
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
        }
    }
}

fn name_of(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Gate {
    fn collect_snippets(&mut self, dir: &Path, found: &[Found<'_>]) {
        for f in found {
            let notes = f.error.notes.iter().map(String::as_str);
            let suggestions = f.error.suggestions.iter().map(|s| s.message.as_str());
            for text in notes.chain(suggestions) {
                for snippet in text.split('`').skip(1).step_by(2) {
                    self.snippets
                        .entry((f.error.category.to_string(), snippet.to_string()))
                        .or_insert_with(|| name_of(dir));
                }
            }
        }
    }

    /// How many snippets of each class the notes quote, and the tested ones that do not parse.
    fn snippet_report(&self) -> (BTreeMap<Snippet, usize>, Vec<String>) {
        let mut census: BTreeMap<Snippet, usize> = BTreeMap::new();
        let mut broken = Vec::new();
        for ((code, snippet), fixture) in &self.snippets {
            let class = classify(snippet);
            *census.entry(class).or_default() += 1;
            if !snippet_parses(class, snippet) {
                broken.push(format!(
                    "\n=== {fixture} ===\n{code}: a note quotes `{snippet}` ({class:?}), which does not parse"
                ));
            }
        }
        (census, broken)
    }

    fn record(&mut self, dir: &Path, found: &[Found<'_>], violations: Vec<Violation>) {
        self.collect_snippets(dir, found);
        if found.iter().any(|f| {
            !f.error.suggestions.is_empty() && Severity::for_error(f.error) != Severity::Hint
        }) {
            self.with_fixes += 1;
        }
        if !violations.is_empty() {
            self.violations.insert(name_of(dir), violations);
        }
    }

    /// A single-file fixture (`input.bynk`): its source, and the errors compiling it gave.
    pub(super) fn observe_single(&mut self, dir: &Path, source: &str, errors: &[CompileError]) {
        let id = PathBuf::from("input.bynk");
        let files = vec![(id.clone(), source.to_string())];
        let found: Vec<Found<'_>> = errors
            .iter()
            .map(|error| Found {
                file: Some(id.as_path()),
                error,
            })
            .collect();
        let rechecks = std::cell::Cell::new(0);
        let violations = evaluate(&files, &found, &|changed| {
            rechecks.set(rechecks.get() + 1);
            match bynk_emit::compile(&changed[0].1, &dir.join("input.bynk").display().to_string()) {
                Ok(_) => Vec::new(),
                Err(errors) => errors
                    .into_iter()
                    .map(|e| (Some(PathBuf::from("input.bynk")), e))
                    .collect(),
            }
        });
        self.rechecks += rechecks.get();
        self.record(dir, &found, violations);
    }

    /// A project fixture: the errors of its compile, attributed to files, and the sources they read.
    pub(super) fn observe_project(
        &mut self,
        dir: &Path,
        recheck_with: &dyn Fn(&Path) -> Vec<Attributed>,
        errors: &[(Option<PathBuf>, &CompileError)],
        snapshots: &[(PathBuf, String)],
    ) {
        let files: Vec<File> = snapshots.to_vec();
        let found: Vec<Found<'_>> = errors
            .iter()
            .map(|(file, error)| Found {
                file: file.as_deref(),
                error,
            })
            .collect();
        let rechecks = std::cell::Cell::new(0);
        let violations = evaluate(&files, &found, &|changed| {
            rechecks.set(rechecks.get() + 1);
            let tmp = std::env::temp_dir().join(format!(
                "bynk-fix-gate-{}-{}",
                std::process::id(),
                name_of(dir)
            ));
            let _ = std::fs::remove_dir_all(&tmp);
            copy_dir(dir, &tmp);
            let tmp_root = if tmp.join("bynk.toml").exists() {
                tmp.clone()
            } else {
                tmp.join("src")
            };
            for ((id, text), (_, original)) in changed.iter().zip(files.iter()) {
                if text != original {
                    std::fs::write(tmp_root.join(id), text)
                        .unwrap_or_else(|e| panic!("{}: {e}", id.display()));
                }
            }
            let errors = recheck_with(&tmp);
            let _ = std::fs::remove_dir_all(&tmp);
            errors
        });
        self.rechecks += rechecks.get();
        self.record(dir, &found, violations);
    }

    /// One line on what the gate covered, for the test's output.
    pub(super) fn summary(&self) -> String {
        let (census, _) = self.snippet_report();
        let by_class: Vec<String> = census.iter().map(|(c, n)| format!("{c:?} {n}")).collect();
        format!(
            "{} negative fixtures carry a fix, {} rechecks; {} distinct quoted snippets ({})",
            self.with_fixes,
            self.rechecks,
            self.snippets.len(),
            by_class.join(", ")
        )
    }

    /// The failures to report: a fixture that is not allowed and has a violation, an allowed one that
    /// has none, and an allow-list that is not the pinned length.
    pub(super) fn failures(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (name, violations) in &self.violations {
            for v in violations {
                let allowed = ALLOWED
                    .iter()
                    .any(|(n, kind, code, _)| n == name && *kind == v.kind && *code == v.code);
                if !allowed {
                    out.push(format!(
                        "\n=== {name} ===\n{} fix ({}): {}",
                        v.kind, v.code, v.detail
                    ));
                }
            }
        }
        for (name, kind, code, reason) in ALLOWED {
            let still = self
                .violations
                .get(*name)
                .is_some_and(|vs| vs.iter().any(|v| v.kind == *kind && v.code == *code));
            if !still {
                out.push(format!(
                    "\n=== {name} ===\nallowed ({kind}, {code}: {reason}) but that fix is sound now: remove it from `fix_gate::ALLOWED` and lower `ALLOWED_COUNT`"
                ));
            }
        }
        let (_, broken) = self.snippet_report();
        out.extend(broken);
        if ALLOWED.len() != ALLOWED_COUNT {
            out.push(format!(
                "\n`fix_gate::ALLOWED` has {} entries and `ALLOWED_COUNT` says {ALLOWED_COUNT}: the list only shrinks, so lower the count when an entry goes",
                ALLOWED.len()
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(
        code: &'static str,
        span: (usize, usize),
        fix: Option<(Applicability, &str)>,
    ) -> CompileError {
        let mut e = CompileError::new(code, Span::new(span.0, span.1), "a problem");
        if let Some((applicability, replacement)) = fix {
            e = e.with_suggestion(
                "fix it",
                vec![(Span::new(span.0, span.1), replacement.into())],
                applicability,
            );
        }
        e
    }

    fn run(fix: Option<(Applicability, &str)>, after: Vec<CompileError>) -> Vec<Violation> {
        let file = PathBuf::from("a.bynk");
        let files = vec![(file.clone(), "let x = 1".to_string())];
        let before = error("bynk.test.wrong", (4, 5), fix);
        let found = [Found {
            file: Some(file.as_path()),
            error: &before,
        }];
        evaluate(&files, &found, &|_| {
            after
                .iter()
                .cloned()
                .map(|e| (Some(PathBuf::from("a.bynk")), e))
                .collect()
        })
    }

    /// The gate passes a fix that leaves nothing wrong.
    #[test]
    fn a_sound_machine_applicable_fix_passes() {
        assert!(run(Some((Applicability::MachineApplicable, "y")), Vec::new()).is_empty());
    }

    /// The gate fails a fix that leaves its own diagnostic in place, and one that introduces another.
    #[test]
    fn a_broken_machine_applicable_fix_fails() {
        let still = run(
            Some((Applicability::MachineApplicable, "y")),
            vec![error("bynk.test.wrong", (4, 5), None)],
        );
        assert_eq!(still.len(), 1, "{still:?}");
        assert_eq!(still[0].kind, "machine-applicable");
        let new = run(
            Some((Applicability::MachineApplicable, "y")),
            vec![error("bynk.test.other", (4, 5), None)],
        );
        assert_eq!(new.len(), 1, "{new:?}");
        assert!(new[0].detail.contains("bynk.test.other"), "{new:?}");
    }

    /// A fix that is not machine-applicable is checked for new errors only: the diagnostic it targets
    /// may stay, and a new one fails it.
    #[test]
    fn a_maybe_incorrect_fix_may_not_add_an_error() {
        let stays = run(
            Some((Applicability::MaybeIncorrect, "y")),
            vec![error("bynk.test.wrong", (4, 5), None)],
        );
        assert!(stays.is_empty(), "{stays:?}");
        let adds = run(
            Some((Applicability::MaybeIncorrect, "y")),
            vec![error("bynk.test.other", (4, 5), None)],
        );
        assert_eq!(adds.len(), 1, "{adds:?}");
        assert_eq!(adds[0].kind, "maybe-incorrect");
    }

    /// A fix whose edits are not sound is skipped, not applied: out of bounds, reversed, ending in the
    /// middle of a character, or overlapping another edit of the same fix.
    #[test]
    fn an_unsound_edit_is_not_applied() {
        let text = "aé b";
        let edit = |start, end| (Span::new(start, end), "x".to_string());
        assert!(sound(text, &[edit(0, 1)]));
        assert!(!sound(text, &[edit(0, 99)]), "out of bounds");
        assert!(!sound(text, &[edit(2, 1)]), "reversed");
        assert!(!sound(text, &[edit(2, 3)]), "inside a multi-byte character");
        assert!(!sound(text, &[edit(0, 3), edit(2, 4)]), "overlapping");
        assert!(
            !sound(text, &[edit(1, 1), edit(1, 1)]),
            "two insertions at one point"
        );
    }

    /// A machine-applicable suggestion a batch does not take (a choice of several) is applied alone and
    /// may not add an error.
    #[test]
    fn a_choice_between_machine_applicable_fixes_is_checked_alone() {
        let file = PathBuf::from("a.bynk");
        let files = vec![(file.clone(), "let x = 1".to_string())];
        let mut before = error("bynk.test.wrong", (4, 5), None);
        for replacement in ["y", "z"] {
            before = before.with_suggestion(
                "pick one",
                vec![(Span::new(4, 5), replacement.into())],
                Applicability::MachineApplicable,
            );
        }
        let found = [Found {
            file: Some(file.as_path()),
            error: &before,
        }];
        let bad = evaluate(&files, &found, &|_| {
            vec![(
                Some(PathBuf::from("a.bynk")),
                error("bynk.test.other", (4, 5), None),
            )]
        });
        assert_eq!(bad.len(), 2, "each candidate is checked: {bad:?}");
        assert!(
            bad.iter()
                .all(|v| v.kind == "machine-applicable-choice" && v.code == "bynk.test.wrong")
        );
        assert!(evaluate(&files, &found, &|_| Vec::new()).is_empty());
    }

    /// A diagnostic with no fix is not the gate's business, and a fix with an invalid span is
    /// skipped, as `select` skips it.
    #[test]
    fn a_diagnostic_without_a_fix_passes_whatever_the_recheck_says() {
        assert!(run(None, vec![error("bynk.test.other", (0, 1), None)]).is_empty());
    }

    /// A cascade is allowed as `check --fix` allows one: a new diagnostic that itself has a
    /// machine-applicable fix is fixed by the next pass.
    #[test]
    fn a_cascade_fixed_by_the_next_pass_passes() {
        let file = PathBuf::from("a.bynk");
        let files = vec![(file.clone(), "aa bb".to_string())];
        let first = error(
            "bynk.test.first",
            (0, 2),
            Some((Applicability::MachineApplicable, "AA")),
        );
        let found = [Found {
            file: Some(file.as_path()),
            error: &first,
        }];
        let passes = std::cell::Cell::new(0);
        let violations = evaluate(&files, &found, &|changed| {
            passes.set(passes.get() + 1);
            // After the first pass a second diagnostic appears, with a fix; after the second, none.
            if passes.get() == 1 {
                assert_eq!(changed[0].1, "AA bb");
                vec![(
                    Some(PathBuf::from("a.bynk")),
                    error(
                        "bynk.test.second",
                        (3, 5),
                        Some((Applicability::MachineApplicable, "BB")),
                    ),
                )]
            } else {
                assert_eq!(changed[0].1, "AA BB");
                Vec::new()
            }
        });
        assert!(violations.is_empty(), "{violations:?}");
        assert_eq!(passes.get(), 2);
    }

    /// Two fixes that undo each other never settle, which the gate reports.
    #[test]
    fn fixes_that_never_settle_fail() {
        let file = PathBuf::from("a.bynk");
        let files = vec![(file.clone(), "aa".to_string())];
        let first = error(
            "bynk.test.first",
            (0, 2),
            Some((Applicability::MachineApplicable, "bb")),
        );
        let found = [Found {
            file: Some(file.as_path()),
            error: &first,
        }];
        let violations = evaluate(&files, &found, &|changed| {
            let next = if changed[0].1 == "bb" { "aa" } else { "bb" };
            vec![(
                Some(PathBuf::from("a.bynk")),
                error(
                    "bynk.test.first",
                    (0, 2),
                    Some((Applicability::MachineApplicable, next)),
                ),
            )]
        });
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(
            violations[0]
                .detail
                .contains("keeps being offered after it is applied"),
            "{violations:?}"
        );
    }
}
