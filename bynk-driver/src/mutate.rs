//! `bynk test --mutate` (#3069): check that the suites would notice a small
//! change to the code.
//!
//! The run applies one mutation at a time to a project's own sources, runs the
//! suites that exercise the mutated unit, and reports the mutants no suite
//! failed on, each with its source span. A surviving mutant is a gap in the
//! suites, not a bug in the code.
//!
//! **How a mutant is made.** Sites are found in the lexed source of every
//! non-suite file, inside the declaration items the parser delimits, so each
//! site knows its unit and declaration. The mutant is the file's text with one
//! operator token replaced, handed to an ordinary in-process `bynk test` run as
//! an in-memory source overlay ([`TestArgs::mutant_overlay`]); nothing is
//! written under the project, and the emitted output goes to a scratch
//! directory. A mutant that does not compile is `invalid` and left out of the
//! score, so a mutant is only ever "killed" by a suite that built and failed.
//!
//! **Which suites run.** The suites that target the mutated unit, or a unit
//! that (transitively) `uses` it, or that themselves `uses` it. A mutant no
//! suite reaches is `no suite`: reported, never run, and not scored.
//!
//! The first slice mutates comparison operators (`<`↔`<=`, `>`↔`>=`,
//! `==`↔`!=`) and boolean connectives (`&&`↔`||`).
//!
//! **Rule clauses (#5269).** A site inside an `ensures`, `invariant` or `transition` is not mutated in the
//! direction that WEAKENS the clause: a weaker rule holds wherever the original did, so no case can fail it
//! and the mutant could only survive. Which direction is which comes from the operator's polarity on the
//! predicate's boolean spine (`polarity_at`); a site of unknown polarity is kept, and so is every mutant
//! of a `requires`. `[test.mutate] exclude` can name a clause (`unit.decl.clause` or `unit.decl.ensures`).

use crate::emsg;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crate::mutate_scope::IsBindings;
use bynk_syntax::ast::{BinOp, CommonsItem, Expr, ExprKind, SourceUnit, UnaryOp};
use bynk_syntax::lexer::{TokenKind, tokenize_in};
use bynk_syntax::parser::parse_unit;
use bynk_syntax::span::FileId;
use serde_json::{Value, json};

use crate::test_json::{MutationTiming, PhaseTimes, TestRun};
use crate::test_runner::{TestArgs, TestFormat, run_test};

/// The seed every run of a `--mutate` session uses unless `--seed` names one:
/// a property test then draws the same inputs for the baseline and every
/// mutant, so a mutant is not killed or spared by luck.
const DEFAULT_SEED: &str = "6d75746174";

/// What `bynk test --mutate` was asked to do.
pub struct MutateArgs {
    pub input: PathBuf,
    pub json: bool,
    pub seed: Option<String>,
    /// The user's `--suite` values: they limit which suites may run at all.
    pub suite: Vec<String>,
    pub only: Option<String>,
    pub max_mutants: Option<usize>,
    pub timeout: Option<Duration>,
    pub all_suites: bool,
    pub fail_under: Option<u32>,
    /// `--changed`: only mutate declarations in files that differ from this ref.
    pub changed: Option<String>,
    /// `--mutate-jobs`: how many mutants run at once (at least 1).
    pub jobs: usize,
    /// `--mutate-fast`: run each mutant without `tsc`, re-verifying with it what that could
    /// have got wrong (#5302).
    pub fast: bool,
}

/// The project-relative, forward-slashed `.bynk` paths that differ from `rev`
/// (#3134): what `git diff <rev>` names under `root`, plus files git does not
/// track yet. A file deleted since `rev` is not listed by the caller's sites
/// anyway, since it no longer exists.
fn changed_files(root: &Path, rev: &str) -> Result<BTreeSet<String>, String> {
    // A leading `-` would be read by git as an option, not a revision.
    if rev.starts_with('-') {
        return Err(format!(
            "`--changed {rev}`: a git ref cannot start with `-`"
        ));
    }
    let git = |args: &[&str]| -> Result<String, String> {
        let out = crate::tools::git_command()
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .map_err(|e| format!("`--changed` needs `git`, which could not run: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "`--changed {rev}`: git could not compare against it: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    // `--relative` makes the paths relative to `root` (and drops files outside
    // it); `-z` keeps unusual file names intact.
    let diff = git(&["diff", "--name-only", "--relative", "-z", rev, "--"])?;
    let new = git(&[
        "ls-files",
        "--others",
        "--exclude-standard",
        "-z",
        "--full-name",
        "--",
        ".",
    ]);
    let prefix = git(&["rev-parse", "--show-prefix"])?;
    let prefix = prefix.trim_end();
    let mut files: BTreeSet<String> = diff.split('\0').map(str::to_string).collect();
    // `ls-files --full-name` is repository-relative: strip `root`'s prefix.
    for f in new?.split('\0') {
        if let Some(rel) = f.strip_prefix(prefix) {
            files.insert(rel.to_string());
        }
    }
    files.retain(|f| f.ends_with(".bynk"));
    Ok(files)
}

/// The replacements a token kind takes, as `(source text, replacement text)`.
fn replacement(kind: &TokenKind) -> Option<(&'static str, &'static str)> {
    const FLIPS: [(TokenKind, &str, &str); 8] = [
        (TokenKind::Lt, "<", "<="),
        (TokenKind::LtEq, "<=", "<"),
        (TokenKind::Gt, ">", ">="),
        (TokenKind::GtEq, ">=", ">"),
        (TokenKind::EqEq, "==", "!="),
        (TokenKind::BangEq, "!=", "=="),
        (TokenKind::AmpAmp, "&&", "||"),
        (TokenKind::PipePipe, "||", "&&"),
    ];
    FLIPS
        .iter()
        .find(|(from, _, _)| from == kind)
        .map(|&(_, from, to)| (from, to))
}

/// What one lexical piece of a SQL string is, for [`sql_mutations`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum SqlTok {
    Word,
    Open,
    Close,
    Cmp,
}

/// For each byte of a string literal's decoded value, the source bytes it came
/// from. `None` when the literal can't be aligned with its source, in which case
/// it is left alone.
fn decode_with_map(lit: &str) -> Option<(String, Vec<(usize, usize)>)> {
    let decoded =
        bynk_syntax::lexer::decode_string_literal(lit, bynk_syntax::span::Span::new(0, lit.len()))
            .ok()?;
    let raw = lit.starts_with('r');
    let hashes = lit[usize::from(raw)..]
        .bytes()
        .take_while(|&b| b == b'#')
        .count();
    let (open, close) = if raw {
        (1 + hashes + 1, 1 + hashes)
    } else if lit.starts_with("\"\"\"") {
        (3, 3)
    } else {
        (1, 1)
    };
    let end = lit.len().checked_sub(close)?;
    let mut map = Vec::with_capacity(decoded.len());
    let mut chars = decoded.chars().peekable();
    let mut i = open;
    while i < end {
        let sc = lit[i..].chars().next()?;
        if !raw && sc == '\\' {
            // An escape decodes to exactly one char.
            let len = if lit[i + 1..].starts_with('u') {
                lit[i..].find('}')? + 1
            } else {
                1 + lit[i + 1..].chars().next()?.len_utf8()
            };
            let dc = chars.next()?;
            map.extend(std::iter::repeat_n((i, i + len), dc.len_utf8()));
            i += len;
            continue;
        }
        // A source char the value lacks (a multi-line literal's indentation)
        // is skipped.
        if chars.peek() == Some(&sc) {
            chars.next();
            map.extend(std::iter::repeat_n((i, i + sc.len_utf8()), sc.len_utf8()));
        }
        i += sc.len_utf8();
    }
    (chars.next().is_none() && map.len() == decoded.len()).then_some((decoded, map))
}

/// The mutations inside one string literal's source text (quotes included),
/// as `(start, end, from, to)` offsets into it. The caller has established
/// that the literal is SQL (the checker ties it to a D1 call: see `build_model`); the
/// scan runs on the literal's *decoded* text, so an escape such as `\n` is the
/// newline it stands for, and is mapped back to the source span it came from.
/// Three kinds: a comparison `<`↔`<=`, `>`↔`>=`; `max(`↔`min(`; and, in a
/// `WHERE` of two or more `AND` conjuncts, dropping one conjunct (`to` is
/// empty). A `CASE … END` is one unit, never split. The result is only text: a
/// mutant the checker's SQL check refuses is `invalid`.
pub fn sql_mutations(src: &str) -> Vec<(usize, usize, String, String)> {
    let Some((decoded, map)) = decode_with_map(src) else {
        return Vec::new();
    };
    let lit: &str = &decoded;
    let out = scan_sql(lit);
    out.into_iter()
        .filter(|(a, b, ..)| a < b && *b <= map.len())
        .map(|(a, b, from, to)| (map[a].0, map[b - 1].1, from, to))
        .collect()
}

/// The mutations in SQL text, as offsets into it.
fn scan_sql(lit: &str) -> Vec<(usize, usize, String, String)> {
    let bytes = lit.as_bytes();
    let mut toks: Vec<(SqlTok, usize, usize)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b'\'' => {
                // A SQL string: skip to its close (`''` escapes a quote).
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\'' {
                        if bytes.get(i + 1) == Some(&b'\'') {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'(' => {
                toks.push((SqlTok::Open, i, i + 1));
                i += 1;
            }
            b')' => {
                toks.push((SqlTok::Close, i, i + 1));
                i += 1;
            }
            b'<' | b'>' => {
                let prev = if i > 0 { bytes[i - 1] } else { b' ' };
                let next = bytes.get(i + 1).copied().unwrap_or(b' ');
                if next == b'=' {
                    toks.push((SqlTok::Cmp, i, i + 2));
                    i += 2;
                } else if next == b'>'
                    || next == b'<'
                    || prev == b'-'
                    || prev == b'<'
                    || prev == b'>'
                {
                    // `<>`, `<<`, `>>`, `->`: not an ordering comparison.
                    i += 1;
                } else {
                    toks.push((SqlTok::Cmp, i, i + 1));
                    i += 1;
                }
            }
            c if c.is_ascii_alphanumeric() || c == b'_' => {
                let s = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                toks.push((SqlTok::Word, s, i));
            }
            _ => i += 1,
        }
    }
    let word = |t: &(SqlTok, usize, usize)| lit[t.1..t.2].to_ascii_uppercase();
    let mut out = Vec::new();
    for (k, t) in toks.iter().enumerate() {
        match t.0 {
            SqlTok::Cmp => {
                let op = &lit[t.1..t.2];
                let to = match op {
                    "<" => "<=",
                    "<=" => "<",
                    ">" => ">=",
                    _ => ">",
                };
                out.push((t.1, t.2, op.to_string(), to.to_string()));
            }
            SqlTok::Word => {
                let w = word(t);
                if (w == "MAX" || w == "MIN")
                    && toks.get(k + 1).is_some_and(|n| n.0 == SqlTok::Open)
                {
                    let from = &lit[t.1..t.2];
                    let upper = from.chars().all(|c| c.is_ascii_uppercase());
                    let to = match (w == "MAX", upper) {
                        (true, true) => "MIN",
                        (true, false) => "min",
                        (false, true) => "MAX",
                        (false, false) => "max",
                    };
                    out.push((t.1, t.2, from.to_string(), to.to_string()));
                }
            }
            SqlTok::Open | SqlTok::Close => {}
        }
    }
    // WHERE clauses: split the conjuncts at depth zero and drop one at a time.
    for (k, t) in toks.iter().enumerate() {
        if t.0 != SqlTok::Word || word(t) != "WHERE" {
            continue;
        }
        let mut depth = 0usize;
        let mut ands: Vec<(usize, usize)> = Vec::new();
        let mut end = lit.trim_end_matches([' ', '\t', '\r', '\n', ';']).len();
        let mut has_or = false;
        let mut between = false;
        let mut case_depth = 0usize;
        for n in &toks[k + 1..] {
            match n.0 {
                SqlTok::Open => depth += 1,
                SqlTok::Close => {
                    if depth == 0 {
                        end = lit[..n.1].trim_end().len();
                        break;
                    }
                    depth -= 1;
                }
                SqlTok::Word if depth == 0 => match word(n).as_str() {
                    // A `CASE … END` is one unit: its `AND`s and `OR`s are its own.
                    "CASE" => case_depth += 1,
                    "END" => case_depth = case_depth.saturating_sub(1),
                    _ if case_depth > 0 => {}
                    "ORDER" | "GROUP" | "LIMIT" | "HAVING" | "RETURNING" | "UNION" => {
                        end = lit[..n.1].trim_end().len();
                        break;
                    }
                    "OR" => has_or = true,
                    "BETWEEN" => between = true,
                    "AND" if between => between = false,
                    "AND" => ands.push((n.1, n.2)),
                    _ => {}
                },
                SqlTok::Word | SqlTok::Cmp => {}
            }
        }
        if has_or || ands.is_empty() {
            continue;
        }
        let start = t.2 + lit[t.2..].len() - lit[t.2..].trim_start().len();
        // Conjunct i runs from its start to the next AND (or the clause end).
        let mut starts = vec![start];
        let mut stops = Vec::new();
        for &(a, b) in &ands {
            stops.push(lit[..a].trim_end().len());
            starts.push(b + lit[b..].len() - lit[b..].trim_start().len());
        }
        stops.push(end);
        for i in 0..starts.len() {
            let (a, b) = if i == 0 {
                (starts[0], starts[1])
            } else {
                (ands[i - 1].0, stops[i])
            };
            if b <= a {
                continue;
            }
            let from = lit[a..b].split_whitespace().collect::<Vec<_>>().join(" ");
            out.push((a, b, from, String::new()));
        }
    }
    out
}

/// The kind of rule clause a site sits in (#5269).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ClauseKind {
    Requires,
    Ensures,
    Invariant,
    Transition,
}

impl ClauseKind {
    /// The word an `exclude` entry names all of a declaration's clauses of this kind with.
    fn word(self) -> &'static str {
        match self {
            ClauseKind::Requires => "requires",
            ClauseKind::Ensures => "ensures",
            ClauseKind::Invariant => "invariant",
            ClauseKind::Transition => "transition",
        }
    }
}

/// A named rule clause a mutation site is inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clause {
    pub kind: ClauseKind,
    pub name: String,
}

/// One place a mutation applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    /// The key the file is held under in the project's source map.
    pub key: PathBuf,
    /// The project-relative, forward-slashed path shown to the user.
    pub path: String,
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    /// The unit (`orders`) and declaration (`refund`) the site is in.
    pub unit: String,
    pub decl: String,
    /// The rule clause (`ensures`, `requires`, `invariant`, `transition`) the site is in, if any.
    pub clause: Option<Clause>,
    pub from: String,
    pub to: String,
}

impl Site {
    fn qualified(&self) -> String {
        format!("{}.{}", self.unit, self.decl)
    }

    fn id(&self) -> String {
        format!("{}:{}:{}:{}", self.path, self.line, self.column, self.to)
    }
}

/// What the project's files say about how units relate.
#[derive(Debug, Default)]
pub struct Model {
    pub sites: Vec<Site>,
    /// Every declaration's rule clauses, as `(unit, decl, kind, name)`, whether or not any of them has a
    /// mutation site: what an `exclude` clause reference is validated against (#5269).
    clauses: Vec<(String, String, ClauseKind, String)>,
    /// Every `(unit, decl)` the project declares.
    decls: BTreeSet<(String, String)>,
    /// Unit → the units it `uses`.
    uses: BTreeMap<String, BTreeSet<String>>,
    /// Each suite: its target and the units it `uses`.
    suites: Vec<(String, BTreeSet<String>)>,
}

impl Model {
    /// Every unit `unit` depends on, itself included.
    fn closure(&self, units: impl IntoIterator<Item = String>) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut work: Vec<String> = units.into_iter().collect();
        while let Some(u) = work.pop() {
            if !seen.insert(u.clone()) {
                continue;
            }
            if let Some(next) = self.uses.get(&u) {
                work.extend(next.iter().cloned());
            }
        }
        seen
    }

    /// The suite targets (their names as the runner reports them) that reach
    /// `unit`: they target it, or a unit that depends on it, or `use` it.
    pub fn suites_reaching(&self, unit: &str) -> BTreeSet<String> {
        self.suites
            .iter()
            .filter(|(target, uses)| {
                self.closure(std::iter::once(target.clone()).chain(uses.iter().cloned()))
                    .contains(unit)
            })
            .map(|(target, _)| target.clone())
            .collect()
    }
}

/// Lex and parse every file in `sources`, collecting the unit graph and the
/// mutation sites of the non-suite files. A file that does not parse
/// contributes nothing (the baseline run fails first on it).
pub fn build_model(
    root: &Path,
    sources: &HashMap<PathBuf, String>,
    d1: &[crate::project::D1SqlRef],
) -> Model {
    let mut keys: Vec<&PathBuf> = sources
        .keys()
        .filter(|k| k.extension().is_some_and(|e| e == "bynk"))
        .collect();
    keys.sort();
    let mut model = Model::default();
    // Pass one: parse every file and collect the unit graph and each unit's
    // constants, so a D1 call's `const` argument can be found in any file.
    // (unit, name, file, the literal's span or the name it is bound to)
    type ConstInit = (String, String, PathBuf, Result<(usize, usize), String>);
    struct Parsed {
        key: PathBuf,
        tokens: Vec<bynk_syntax::lexer::Token>,
        unit: SourceUnit,
        name: String,
    }
    let mut parsed: Vec<Parsed> = Vec::new();
    let mut consts: Vec<ConstInit> = Vec::new();
    for (index, key) in keys.into_iter().enumerate() {
        let text = &sources[key];
        let file = FileId(index as u32);
        let Ok(tokens) = tokenize_in(text, file) else {
            continue;
        };
        let Ok(unit) = parse_unit(&tokens, text) else {
            continue;
        };
        let (name, uses, items) = match &unit {
            SourceUnit::Commons(c) => (c.name.joined(), &c.uses, &c.items),
            SourceUnit::Context(c) => (c.name.joined(), &c.uses, &c.items),
            SourceUnit::Suite(s) => {
                let used = s.uses.iter().map(|u| u.target.joined()).collect();
                model.suites.push((s.target.joined(), used));
                continue;
            }
            SourceUnit::Adapter(_) => continue,
        };
        model
            .uses
            .entry(name.clone())
            .or_default()
            .extend(uses.iter().map(|u| u.target.joined()));
        for item in items {
            if let bynk_syntax::ast::CommonsItem::Const(c) = item {
                let init = if let bynk_syntax::ast::ExprKind::StrLit(..) = &c.init.kind {
                    Ok((c.init.span.start, c.init.span.end))
                } else if let bynk_syntax::ast::ExprKind::Ident(id) = &c.init.kind {
                    Err(id.name.clone())
                } else {
                    continue;
                };
                consts.push((name.clone(), c.name.name.clone(), key.clone(), init));
            }
        }
        parsed.push(Parsed {
            key: key.clone(),
            tokens,
            unit,
            name,
        });
    }
    // The D1 arguments: literals directly, and the constants they name, which
    // resolve in the calling unit or a unit it `uses`; a constant bound to
    // another constant extends the set the same way.
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let direct: BTreeSet<(PathBuf, usize, usize)> = d1
        .iter()
        .filter(|r| r.konst.is_none())
        .map(|r| (canon(&r.path), r.start, r.end))
        .collect();
    let mut wanted: BTreeSet<(String, String)> = d1
        .iter()
        .filter_map(|r| Some((r.unit.clone(), r.konst.clone()?)))
        .collect();
    let mut sql_consts: BTreeSet<(PathBuf, usize, usize)> = BTreeSet::new();
    loop {
        let before = (wanted.len(), sql_consts.len());
        for (unit, name, file, init) in &consts {
            let reached = wanted.iter().any(|(u, n)| {
                n == name && (u == unit || model.uses.get(u).is_some_and(|us| us.contains(unit)))
            });
            if !reached {
                continue;
            }
            match init {
                Ok((a, b)) => {
                    sql_consts.insert((file.clone(), *a, *b));
                }
                Err(next) => {
                    wanted.insert((unit.clone(), next.clone()));
                }
            }
        }
        if (wanted.len(), sql_consts.len()) == before {
            break;
        }
    }
    for Parsed {
        key,
        tokens,
        unit,
        name,
    } in parsed
    {
        let text = &sources[&key];
        let key = &key;
        let items = match &unit {
            SourceUnit::Commons(c) => &c.items,
            SourceUnit::Context(c) => &c.items,
            SourceUnit::Suite(_) | SourceUnit::Adapter(_) => continue,
        };
        let canon_key = canon(key);
        let path = display(root, key);
        let positions = LineIndex::new(text);
        let sig: Vec<&bynk_syntax::lexer::Token> = tokens
            .iter()
            .filter(|t| t.kind != TokenKind::Comment)
            .collect();
        let mut found: Vec<(usize, usize, String, String)> = Vec::new();
        for (i, token) in sig.iter().enumerate() {
            let (start, end) = (token.span.start, token.span.end);
            if let Some((from, to)) = replacement(&token.kind) {
                if text.get(start..end) == Some(from) {
                    found.push((start, end, from.to_string(), to.to_string()));
                }
            } else if matches!(token.kind, TokenKind::Plus | TokenKind::Minus) {
                // Only a binary `+`/`-`: after an operand, not after an
                // operator, `(` or keyword (where `-` is negation).
                // A newline between them starts a new line (`-1 => …` after
                // an arm), where `-` is negation.
                let same_line = i > 0
                    && text
                        .get(sig[i - 1].span.end..start)
                        .is_some_and(|gap| !gap.contains('\n'));
                let after_operand = same_line
                    && matches!(
                        sig[i - 1].kind,
                        TokenKind::Ident
                            | TokenKind::IntLit
                            | TokenKind::FloatLit
                            | TokenKind::DecimalLit
                            | TokenKind::Duration
                            | TokenKind::RParen
                            | TokenKind::RBracket
                    );
                let (from, to) = if token.kind == TokenKind::Plus {
                    ("+", "-")
                } else {
                    ("-", "+")
                };
                if after_operand && text.get(start..end) == Some(from) {
                    found.push((start, end, from.to_string(), to.to_string()));
                }
            } else if token.kind == TokenKind::StrLit {
                let is_sql = direct.contains(&(canon_key.clone(), start, end))
                    || sql_consts.contains(&(key.clone(), start, end));
                if let Some(lit) = text.get(start..end).filter(|_| is_sql) {
                    for (a, b, from, to) in sql_mutations(lit) {
                        found.push((start + a, start + b, from, to));
                    }
                }
            } else if token.kind == TokenKind::If {
                // An `if` condition (or a match arm's `if` guard) runs from
                // after the keyword to the `{` that opens the branch or the
                // `=>` that ends the guard, at bracket depth zero. A
                // condition that spans a `{` mis-cuts here and becomes an
                // `invalid` mutant, which is dropped.
                let mut depth = 0usize;
                let mut close = None;
                for (j, t) in sig.iter().enumerate().skip(i + 1) {
                    if let TokenKind::LParen | TokenKind::LBracket = t.kind {
                        depth += 1
                    } else if let TokenKind::RParen | TokenKind::RBracket = t.kind {
                        depth = depth.saturating_sub(1)
                    } else if let TokenKind::LBrace | TokenKind::FatArrow = t.kind
                        && depth == 0
                    {
                        close = Some(j);
                        break;
                    }
                }
                let Some(j) = close else { continue };
                if j == i + 1 {
                    continue;
                }
                let (cs, ce) = (sig[i + 1].span.start, sig[j - 1].span.end);
                let Some(cond) = text.get(cs..ce) else {
                    continue;
                };
                for to in ["true", "false"] {
                    if cond.trim() != to {
                        found.push((
                            cs,
                            ce,
                            cond.split_whitespace().collect::<Vec<_>>().join(" "),
                            to.to_string(),
                        ));
                    }
                }
            }
        }
        for item in items {
            let Some(decl) = item.name() else { continue };
            model.decls.insert((name.clone(), decl.name.clone()));
            for (kind, clause, _) in item_clauses(item) {
                model
                    .clauses
                    .push((name.clone(), decl.name.clone(), kind, clause.to_string()));
            }
        }
        // #5746: what each item's `is` tests bind, for the mutants that would leave a use unbound.
        let bindings: Vec<IsBindings> = items
            .iter()
            .map(|item| {
                let own = item.span();
                // Every name an item declares outside its bodies is written `name: Type`.
                let outer = |name: &str, bodies: &[bynk_syntax::span::Span]| {
                    sig.windows(2).any(|w| {
                        w[1].kind == TokenKind::Colon
                            && own.start <= w[0].span.start
                            && w[0].span.end <= own.end
                            && !bodies
                                .iter()
                                .any(|b| b.start <= w[0].span.start && w[0].span.end <= b.end)
                            && text.get(w[0].span.start..w[0].span.end) == Some(name)
                    })
                };
                IsBindings::of(item, &outer)
            })
            .collect();
        for (start, end, from, to) in found {
            if bindings.iter().any(|b| b.loses_a_name(start, end)) {
                continue;
            }
            let Some(item) = items
                .iter()
                .find(|i| i.span().start <= start && end <= i.span().end)
            else {
                continue;
            };
            let Some(decl) = item.name() else { continue };
            // #5269: the rule clause the site is in. A mutation that only weakens an `ensures`, `invariant`
            // or `transition` is not made: the weaker rule holds wherever the original did, so no case can
            // kill it. A `requires` keeps both directions (a weaker one lets in callers the contract attack
            // draws, a stronger one rejects calls a case makes), and an unknown polarity is kept.
            let in_clause = item_clauses(item).into_iter().find(|(_, _, predicate)| {
                predicate.span.start <= start && end <= predicate.span.end
            });
            if let Some((kind, _, predicate)) = &in_clause
                && *kind != ClauseKind::Requires
                && weakens(
                    &from,
                    &to,
                    polarity_at(predicate, start, end, Polarity::Positive),
                )
            {
                continue;
            }
            let clause = in_clause.map(|(kind, clause, _)| Clause {
                kind,
                name: clause.to_string(),
            });
            let (line, column) = positions.at(start);
            let (end_line, end_column) = positions.at(end);
            model.sites.push(Site {
                key: key.clone(),
                path: path.clone(),
                start,
                end,
                line,
                column,
                end_line,
                end_column,
                unit: name.clone(),
                decl: decl.name.clone(),
                clause,
                from,
                to,
            });
        }
    }
    model
        .sites
        .sort_by(|a, b| (&a.path, a.start).cmp(&(&b.path, b.start)));
    model
}

/// How a subexpression of a rule clause's predicate counts towards the clause being satisfied: `Positive`
/// when making it truer makes the clause truer (a conjunct, a consequent), `Negative` when it works the
/// other way (under `!`, in an `implies` antecedent), `Unknown` for anything off the boolean spine (an
/// operand of a comparison, a call, an `is` pattern, an `if`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Polarity {
    Positive,
    Negative,
    Unknown,
}

impl Polarity {
    fn flip(self) -> Polarity {
        match self {
            Polarity::Positive => Polarity::Negative,
            Polarity::Negative => Polarity::Positive,
            Polarity::Unknown => Polarity::Unknown,
        }
    }
}

/// The polarity of the operator token at `start..end` inside `e`, walking only the boolean spine: `&&` and
/// `||` pass their polarity to both sides, `!` flips it, `a implies c` makes `a` negative and `c` positive,
/// and a comparison is a leaf whose own operator takes the polarity it sits at. A token anywhere else (an
/// operand's arithmetic, a call's arguments) is `Unknown`.
fn polarity_at(e: &Expr, start: usize, end: usize, at: Polarity) -> Polarity {
    let contains = |x: &Expr| x.span.start <= start && end <= x.span.end;
    match &e.kind {
        ExprKind::Paren(inner) => polarity_at(inner, start, end, at),
        ExprKind::UnaryOp(UnaryOp::Not, inner) if contains(inner) => {
            polarity_at(inner, start, end, at.flip())
        }
        ExprKind::BinOp(op, l, r) => {
            let between = l.span.end <= start && end <= r.span.start;
            match op {
                BinOp::And | BinOp::Or => {
                    if between {
                        at
                    } else if contains(l) {
                        polarity_at(l, start, end, at)
                    } else if contains(r) {
                        polarity_at(r, start, end, at)
                    } else {
                        Polarity::Unknown
                    }
                }
                BinOp::Implies => {
                    if contains(l) {
                        polarity_at(l, start, end, at.flip())
                    } else if contains(r) {
                        polarity_at(r, start, end, at)
                    } else {
                        Polarity::Unknown
                    }
                }
                BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq | BinOp::Eq | BinOp::NotEq => {
                    if between {
                        at
                    } else {
                        Polarity::Unknown
                    }
                }
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => Polarity::Unknown,
            }
        }
        ExprKind::IntLit { .. }
        | ExprKind::FloatLit { .. }
        | ExprKind::DecimalLit { .. }
        | ExprKind::DurationLit { .. }
        | ExprKind::StrLit(..)
        | ExprKind::InterpStr(_)
        | ExprKind::HtmlLit(_)
        | ExprKind::SqlLit(_)
        | ExprKind::BoolLit(_)
        | ExprKind::Ident(_)
        | ExprKind::Call { .. }
        | ExprKind::Lambda(_)
        | ExprKind::UnaryOp(..)
        | ExprKind::Block(_)
        | ExprKind::If { .. }
        | ExprKind::Ok(_)
        | ExprKind::Err(_)
        | ExprKind::Question(_)
        | ExprKind::RecordConstruction { .. }
        | ExprKind::FieldAccess { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::Match { .. }
        | ExprKind::Is { .. }
        | ExprKind::Some(_)
        | ExprKind::None
        | ExprKind::UnitLit
        | ExprKind::AnonRecord { .. }
        | ExprKind::RecordSpread { .. }
        | ExprKind::EffectPure(_)
        | ExprKind::Expect(_)
        | ExprKind::Val { .. }
        | ExprKind::Wire(_)
        | ExprKind::ListLit(..)
        | ExprKind::Observation(_)
        | ExprKind::Faults(_)
        | ExprKind::Trace { .. } => Polarity::Unknown,
    }
}

/// Whether replacing `from` with `to` at `polarity` makes a clause accept more than it did, so that nothing
/// the original rejected can fail it and no case can kill the mutant (#5269). Only the operator swaps whose
/// direction is known: `>` to `>=`, `<` to `<=` and `&&` to `||` widen what holds, and `>=` to `>`, `<=` to
/// `<` and `||` to `&&` narrow it; at a negative polarity each reads the other way. `==` and `!=`, the
/// arithmetic swaps and the `if` condition mutants have no direction, and a site of unknown polarity is
/// kept.
fn weakens(from: &str, to: &str, polarity: Polarity) -> bool {
    let widens = matches!((from, to), (">", ">=") | ("<", "<=") | ("&&", "||"));
    let narrows = matches!((from, to), (">=", ">") | ("<=", "<") | ("||", "&&"));
    match polarity {
        Polarity::Positive => widens,
        Polarity::Negative => narrows,
        Polarity::Unknown => false,
    }
}

/// The rule clauses an item declares: a function's `requires` and `ensures`, an agent's `invariant`s and
/// `transition`s.
fn item_clauses(item: &CommonsItem) -> Vec<(ClauseKind, &str, &Expr)> {
    let mut out = Vec::new();
    match item {
        CommonsItem::Fn(f) => {
            out.extend(
                f.requires
                    .iter()
                    .map(|c| (ClauseKind::Requires, c.name.name.as_str(), &c.predicate)),
            );
            out.extend(
                f.ensures
                    .iter()
                    .map(|c| (ClauseKind::Ensures, c.name.name.as_str(), &c.predicate)),
            );
        }
        CommonsItem::Agent(a) => {
            out.extend(
                a.invariants
                    .iter()
                    .map(|c| (ClauseKind::Invariant, c.name.name.as_str(), &c.predicate)),
            );
            out.extend(
                a.transitions
                    .iter()
                    .map(|c| (ClauseKind::Transition, c.name.name.as_str(), &c.predicate)),
            );
        }
        CommonsItem::Type(_)
        | CommonsItem::Capability(_)
        | CommonsItem::Provider(_)
        | CommonsItem::Service(_)
        | CommonsItem::Actor(_)
        | CommonsItem::Messages(_)
        | CommonsItem::Event(_)
        | CommonsItem::Asset(_)
        | CommonsItem::Embed(_)
        | CommonsItem::Const(_) => {}
    }
    out
}

fn display(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.to_string_lossy().replace('\\', "/")
}

/// Byte offset → 1-based (line, column in characters).
struct LineIndex<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    fn new(text: &'a str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        LineIndex { text, starts }
    }

    fn at(&self, offset: usize) -> (usize, usize) {
        let line = self.starts.partition_point(|&s| s <= offset) - 1;
        let column = self.text[self.starts[line]..offset].chars().count() + 1;
        (line + 1, column)
    }
}

/// `text` with the site's operator replaced.
pub fn apply(text: &str, site: &Site) -> String {
    let mut out = String::with_capacity(text.len() + 1);
    out.push_str(&text[..site.start]);
    out.push_str(&site.to);
    out.push_str(&text[site.end..]);
    out
}

/// A tiny glob: `*` matches within a path segment, `**` across segments.
fn glob_matches(pattern: &str, path: &str) -> bool {
    fn go(p: &[u8], s: &[u8]) -> bool {
        match p.split_first() {
            None => s.is_empty(),
            Some((b'*', rest)) => {
                if let Some(rest) = rest.strip_prefix(b"*") {
                    // `**`: any run of characters, `/` included.
                    let rest = rest.strip_prefix(b"/").unwrap_or(rest);
                    // Only at a segment boundary: `src/**/x.bynk` is not
                    // `src/ax.bynk`.
                    (0..=s.len())
                        .filter(|&i| i == 0 || i == s.len() || s[i - 1] == b'/')
                        .any(|i| go(rest, &s[i..]))
                } else {
                    let limit = s.iter().position(|&c| c == b'/').unwrap_or(s.len());
                    (0..=limit).any(|i| go(rest, &s[i..]))
                }
            }
            Some((c, rest)) => s.split_first().is_some_and(|(d, t)| c == d && go(rest, t)),
        }
    }
    go(pattern.as_bytes(), path.as_bytes())
}

/// Does `entry` (a `bynk.toml` `exclude` item or `--only` value) name `site`?
/// A name is `unit`, or `unit.decl`; anything with a `/` or `*` is a path glob.
fn names(entry: &str, site: &Site) -> bool {
    if entry.contains('/') || entry.contains('*') {
        glob_matches(entry, &site.path)
    } else if entry == site.unit || entry == site.qualified() {
        true
    } else if let Some(clause) = &site.clause {
        // #5269: a clause, by name (`unit.decl.line_is_fixed_once_opened`) or every clause of its kind
        // on the declaration (`unit.decl.ensures`).
        let qualified = site.qualified();
        entry
            .strip_prefix(qualified.as_str())
            .and_then(|rest| rest.strip_prefix('.'))
            .is_some_and(|last| last == clause.name || last == clause.kind.word())
    } else {
        false
    }
}

/// An `exclude` entry that names a clause of a declaration the project has, but no clause that exists
/// there, is an error (#5269): `payments.fakeCharge.ensuers`, or `payments.fakeCharge.invariant` on a
/// function. A name that matches nothing at all is left alone, as it always was: it may be stale.
fn check_clause_entries(model: &Model, entries: &[String]) -> Result<(), String> {
    for entry in entries {
        if entry.contains('/') || entry.contains('*') {
            continue;
        }
        // A unit, or a `unit.decl`: not a clause reference.
        if model
            .decls
            .iter()
            .any(|(u, d)| entry == u || *entry == format!("{u}.{d}"))
        {
            continue;
        }
        // `unit.decl.<last>`, where `unit.decl` exists.
        let Some((parent, last)) = entry.rsplit_once('.') else {
            continue;
        };
        let Some((unit, decl)) = model
            .decls
            .iter()
            .find(|(u, d)| format!("{u}.{d}") == parent)
        else {
            continue;
        };
        let has: Vec<&(String, String, ClauseKind, String)> = model
            .clauses
            .iter()
            .filter(|(u, d, _, _)| u == unit && d == decl)
            .collect();
        let known = has
            .iter()
            .any(|(_, _, kind, name)| name == last || kind.word() == last);
        if !known {
            let list = if has.is_empty() {
                "it has none".to_string()
            } else {
                let names: Vec<String> = has
                    .iter()
                    .map(|(_, _, kind, name)| format!("{name} ({})", kind.word()))
                    .collect();
                format!("it has {}", names.join(", "))
            };
            return Err(format!(
                "`[test.mutate] exclude` entry `{entry}` names no clause of `{parent}`: {list}. Name one as `{parent}.<clause>`, or all of a kind as `{parent}.ensures`, `.requires`, `.invariant` or `.transition`"
            ));
        }
    }
    Ok(())
}

/// One mutant's result, filled in by whichever job ran it.
type Slot = std::sync::Mutex<Option<(Status, Vec<String>, Option<PhaseTimes>)>>;

/// How a mutant's run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Killed,
    Timeout,
    Survived,
    Invalid,
    NoSuite,
}

impl Status {
    fn word(self) -> &'static str {
        match self {
            Status::Killed => "killed",
            Status::Timeout => "timeout",
            Status::Survived => "survived",
            Status::Invalid => "invalid",
            Status::NoSuite => "no_suite",
        }
    }

    /// Its colour: a killed or timed-out mutant is a success, a survivor a
    /// failure, one no suite reaches a warning, and one that didn't compile
    /// only information.
    fn style(self) -> crate::colour::Style {
        use crate::colour::Style;
        match self {
            Status::Killed | Status::Timeout => Style::Green,
            Status::Survived => Style::Red,
            Status::NoSuite => Style::Amber,
            Status::Invalid => Style::Blue,
        }
    }
}

/// A mutation run's counts, for its human report.
struct Tally {
    total: usize,
    /// Killed or timed out.
    killed: usize,
    survived: usize,
    no_suite: usize,
    invalid: usize,
    score: u32,
}

/// The human report of a mutation run: the tally, then each mutant that
/// survived or that no suite reached. With `colour`, the counts and labels take
/// their statuses' colours, a count of zero staying plain, and the score is red,
/// amber or green as a coverage percentage is.
fn human_report(t: &Tally, results: &[(Site, Status, Vec<String>)], colour: bool) -> String {
    use crate::colour::{Style, coverage_style, paint};
    let count = |n: usize, what: &str, status: Status| {
        let text = format!("{n} {what}");
        if n == 0 {
            text
        } else {
            paint(colour, status.style(), &text)
        }
    };
    let mut out = format!(
        "{} {} mutants, {}, {}, {}, {} (score {})\n",
        paint(colour, Style::Bold, "mutation:"),
        t.total,
        count(t.killed, "killed", Status::Killed),
        count(t.survived, "survived", Status::Survived),
        count(t.no_suite, "not covered by any suite", Status::NoSuite),
        count(t.invalid, "invalid", Status::Invalid),
        paint(colour, coverage_style(t.score), &format!("{}%", t.score)),
    );
    for (site, status, _) in results {
        let label = match status {
            Status::Survived => "SURVIVED",
            Status::NoSuite => "NO SUITE",
            Status::Killed | Status::Timeout | Status::Invalid => continue,
        };
        out.push_str(&format!(
            "  {} {}:{}:{}  {}  `{}` → `{}`\n",
            paint(colour, status.style(), &format!("{label:<9}")),
            site.path,
            site.line,
            site.column,
            site.qualified(),
            site.from,
            site.to
        ));
    }
    out
}

/// Classify the document one mutant's run printed.
fn classify(doc: &Value) -> Status {
    if let Some(error) = doc.get("error") {
        // A run that crashes before any case runs (a mutant that throws as the
        // module loads) is `invalid` with the rest: the suites were not what
        // told it from the original.
        return if error.get("kind").and_then(Value::as_str) == Some("timeout") {
            Status::Timeout
        } else {
            Status::Invalid
        };
    }
    match doc.get("failed").and_then(Value::as_u64) {
        Some(0) => Status::Survived,
        Some(_) => Status::Killed,
        None => Status::Invalid,
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fail(program: &str, json: bool, message: String) -> ExitCode {
    if json {
        crate::test_stream::print_run(false, &TestRun::runtime_error(message, None));
    } else {
        emsg!("{program} test: error: {message}");
    }
    ExitCode::FAILURE
}

/// Run one in-process `bynk test` and parse the JSON document it prints.
fn run_once(args: TestArgs) -> (bool, String, Option<Value>, PhaseTimes) {
    // #5302: what the run spent in each phase, for `mutation.timing`.
    let started = Instant::now();
    crate::phase_timing::begin();
    let (code, text) = crate::test_stream::capture(|| run_test("bynk", args));
    let phases = crate::phase_timing::take().unwrap_or_default();
    let timing = PhaseTimes::new(phases, started.elapsed());
    let doc = serde_json::from_str(&text).ok();
    (code == ExitCode::SUCCESS, text, doc, timing)
}

/// What a failed unmutated run said, for a reader of the rich output.
fn describe_failure(doc: Option<&Value>, raw: &str) -> String {
    let Some(doc) = doc else {
        return raw.trim_end().to_string();
    };
    let mut lines = Vec::new();
    if let Some(error) = doc.get("error") {
        if let Some(message) = error.get("message").and_then(Value::as_str) {
            lines.push(message.to_string());
        }
        for key in ["diagnostics", "stderr"] {
            match error.get(key) {
                Some(Value::Array(items)) => {
                    lines.extend(items.iter().filter_map(Value::as_str).map(str::to_string))
                }
                Some(Value::String(text)) => lines.push(text.trim_end().to_string()),
                _ => {}
            }
        }
    }
    for suite in doc
        .get("suites")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = suite.get("name").and_then(Value::as_str).unwrap_or("?");
        for case in suite
            .get("cases")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|c| c.get("outcome").and_then(Value::as_str) == Some("fail"))
        {
            let case_name = case.get("name").and_then(Value::as_str).unwrap_or("?");
            lines.push(format!("✗ {name}: {case_name}"));
            if let Some(message) = case.get("message").and_then(Value::as_str) {
                lines.push(format!("    {}", message.replace('\n', "\n    ")));
            }
        }
    }
    if lines.is_empty() {
        raw.trim_end().to_string()
    } else {
        lines.join("\n")
    }
}

/// The `mutation.mutants` array: one object per site, in report order.
fn mutants_json(results: &[(Site, Status, Vec<String>)]) -> Vec<Value> {
    results
        .iter()
        .map(|(s, st, suites)| {
            json!({
                "id": s.id(),
                "file": s.path,
                "line": s.line,
                "column": s.column,
                "end_line": s.end_line,
                "end_column": s.end_column,
                "unit": s.unit,
                "decl": s.decl,
                "from": s.from,
                "to": s.to,
                "status": st.word(),
                "suites": suites,
            })
        })
        .collect()
}

/// What one mutant's run came to.
struct MutantRun {
    /// The status the report carries.
    status: Status,
    phases: PhaseTimes,
    /// `--mutate-fast` only: the status the run without `tsc` gave, when the mutant was then
    /// re-verified with it (so `status` is the verified one).
    reverified_from: Option<Status>,
}

/// Run one mutant. With `fast`, first without `tsc`; the result stands unless that run could have
/// got the mutant wrong, when it is run again as a normal run and that run's status is the one
/// reported (see [`needs_tsc`]).
fn run_mutant(fast: bool, args: impl Fn(bool) -> TestArgs) -> MutantRun {
    let (_, _, doc, phases) = run_once(args(fast));
    let status = doc.as_ref().map_or(Status::Invalid, classify);
    if !fast || !needs_tsc(status, doc.as_ref()) {
        return MutantRun {
            status,
            phases,
            reverified_from: None,
        };
    }
    let (_, _, again, more) = run_once(args(false));
    MutantRun {
        status: again.as_ref().map_or(Status::Invalid, classify),
        phases: phases.plus(more),
        reverified_from: Some(status),
    }
}

/// Whether a `--mutate-fast` result must be checked by `tsc` before it is reported.
///
/// `tsc` is what makes a mutant `invalid` when Bynk's own checker accepted it, so a run without it
/// can only be wrong about mutants `tsc` would have rejected. Those run, and then:
/// - **survive** (a run no case fails): a false survivor, so every survivor is re-verified;
/// - **crash** at run time (not a compile error, which is final): re-verified;
/// - are **killed** by a native error (a case that threw a `TypeError` or `ReferenceError`, which
///   is how a call or name `tsc` would have refused shows at run time): re-verified. A case that
///   failed an assertion, a contract or a property is a kill Bynk's own checks made, and is kept.
///
/// A timeout is kept: it is not re-run, since a second run would wait out the same deadline. (So a
/// mutant `tsc` rejects that also loops is reported `timeout`, not `invalid`: a stated difference.)
fn needs_tsc(status: Status, doc: Option<&Value>) -> bool {
    match status {
        Status::Survived => true,
        Status::Invalid => {
            doc.and_then(|d| d.get("error"))
                .and_then(|e| e.get("kind"))
                .and_then(Value::as_str)
                != Some("compile")
        }
        Status::Killed => doc.is_some_and(failed_by_native_error),
        Status::Timeout | Status::NoSuite => false,
    }
}

/// Whether the message of some failed case names a `TypeError` or a `ReferenceError`: the runner
/// writes a thrown error as `String(e)`, so the class name leads, and a property's counterexample
/// report carries it too.
fn failed_by_native_error(doc: &Value) -> bool {
    doc.get("suites")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|s| {
            s.get("cases")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter(|c| c.get("outcome").and_then(Value::as_str) == Some("fail"))
        .filter_map(|c| c.get("message").and_then(Value::as_str))
        .any(|m| m.contains("TypeError") || m.contains("ReferenceError"))
}

/// `--mutate-fast` needs a baseline that passes the same way without `tsc`: a file the stripper
/// cannot parse, or a project the stripped run cannot load, would otherwise turn every mutant into
/// a crash. When it does not, the run continues as a normal one, and says so.
fn fast_baseline_passes(
    program: &str,
    json: bool,
    baseline: &Value,
    run: impl FnOnce() -> (bool, String, Option<Value>, PhaseTimes),
) -> bool {
    let (ok, text, doc, _) = run();
    let counts = |d: &Value| (d.get("passed").cloned(), d.get("failed").cloned());
    let same = ok && doc.as_ref().map(counts) == Some(counts(baseline));
    if !same && !json {
        let why = if ok {
            "it ran, but its cases passed and failed differently from the run with `tsc`"
                .to_string()
        } else {
            let detail = describe_failure(doc.as_ref(), &text);
            let first = detail.lines().next().unwrap_or("it did not run");
            format!("it did not pass: {first}")
        };
        emsg!(
            "{program} test: warning: the unmutated project does not run the same with its types stripped instead of checked by `tsc` ({why}); running every mutant with `tsc`, as without `--mutate-fast`"
        );
    }
    same
}

/// How many `--mutate-fast` mutants were re-verified with `tsc`, and how many of those reported a
/// different status for it.
#[derive(Default)]
struct Verified {
    reverified: std::sync::atomic::AtomicUsize,
    changed: std::sync::atomic::AtomicUsize,
}

impl Verified {
    fn record(&self, run: &MutantRun) {
        use std::sync::atomic::Ordering::SeqCst;
        if let Some(first) = run.reverified_from {
            self.reverified.fetch_add(1, SeqCst);
            if first != run.status {
                self.changed.fetch_add(1, SeqCst);
            }
        }
    }

    fn counts(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering::SeqCst;
        (self.reverified.load(SeqCst), self.changed.load(SeqCst))
    }

    /// `mutation.fast`: present only in a fast run.
    fn json(&self) -> Value {
        let (reverified, changed) = self.counts();
        json!({ "reverified": reverified, "changed": changed })
    }

    fn line(&self) -> String {
        let (reverified, changed) = self.counts();
        format!(
            "fast mode: {reverified} mutants re-verified with tsc ({changed} reported a different status for it)"
        )
    }
}

/// The names of the suites the unmutated run ran.
fn suite_names_of(baseline: &Value) -> Vec<String> {
    let suites = baseline.get("suites").and_then(Value::as_array);
    suites
        .into_iter()
        .flatten()
        .filter_map(|s| s.get("name").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// #5302: `mutation.timing`. Wall-clock, so different on every run: a comparison of two reports
/// leaves it out.
fn timing_json(baseline: PhaseTimes, mutants: &[Option<PhaseTimes>]) -> Value {
    serde_json::to_value(MutationTiming::of(baseline, mutants)).unwrap_or(Value::Null)
}

/// Run `bynk test --mutate`.
pub fn run(program: &str, args: MutateArgs) -> ExitCode {
    let MutateArgs {
        input,
        json,
        seed,
        suite,
        only,
        max_mutants,
        timeout,
        all_suites,
        fail_under,
        changed,
        jobs,
        fast,
    } = args;
    if !input.is_dir() {
        return fail(
            program,
            json,
            format!(
                "input `{}` must be a project directory containing `.bynk` files",
                input.display()
            ),
        );
    }
    let (sources, d1) = match crate::try_project_options(&input) {
        Ok(options) => {
            // #3142: which string literals are SQL is the checker's call: the
            // arguments of D1 calls, not a guess from the text.
            let d1 = crate::project::check_project(&options).d1_sql_sites;
            (options.sources.unwrap_or_default(), d1)
        }
        Err(e) => return fail(program, json, e.to_string()),
    };
    let exclude = match crate::project::try_read_mutate_exclude(&input) {
        Ok(list) => list,
        Err(e) => return fail(program, json, e),
    };
    let mut model = build_model(&input, &sources, &d1);
    if let Err(e) = check_clause_entries(&model, &exclude) {
        return fail(program, json, e);
    }
    model.sites.retain(|s| !exclude.iter().any(|e| names(e, s)));
    if let Some(only) = &only {
        // A clause reference that names no clause gets the same message `exclude` does (#5269).
        if let Err(e) = check_clause_entries(&model, std::slice::from_ref(only)) {
            return fail(
                program,
                json,
                e.replace("`[test.mutate] exclude` entry", "`--only`"),
            );
        }
        model.sites.retain(|s| names(only, s));
        if model.sites.is_empty() {
            return fail(
                program,
                json,
                format!(
                    "`--only {only}` names no declaration with anything to mutate (use `unit`, `unit.decl` or `unit.decl.clause`)"
                ),
            );
        }
    }
    let changed_set = match &changed {
        Some(rev) => match changed_files(&input, rev) {
            Ok(files) => Some(files),
            Err(e) => return fail(program, json, e),
        },
        None => None,
    };
    if let Some(files) = &changed_set {
        model.sites.retain(|s| files.contains(&s.path));
    }
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "bynk-mutate-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    )));
    let seed = Some(seed.unwrap_or_else(|| DEFAULT_SEED.to_string()));
    let base_args = |dir: &str, suites: Vec<String>| TestArgs {
        no_run: false,
        format: TestFormat::Json,
        output: Some(scratch.0.join(dir)),
        seed: seed.clone(),
        suite: suites,
        ..TestArgs::discovery(input.clone())
    };

    // The unmutated project must pass: otherwise every mutant "fails" and is
    // killed by the baseline's own failure.
    if !json {
        emsg!("{program} test: running the unmutated suites first");
    }
    let started = Instant::now();
    let (ok, text, doc, baseline_phases) = run_once(base_args("out", suite.clone()));
    let baseline_time = started.elapsed();
    let Some(mut baseline) = doc.clone().filter(|_| ok) else {
        if json {
            print!("{text}");
        } else {
            eprintln!("{}", describe_failure(doc.as_ref(), &text));
        }
        emsg!(
            "{program} test: error: the unmutated project does not pass, so there is nothing to mutate — fix it first"
        );
        return ExitCode::FAILURE;
    };
    let suite_names = suite_names_of(&baseline);
    let timeout = timeout.unwrap_or_else(|| (baseline_time * 3).max(Duration::from_secs(10)));
    let fast = fast
        && fast_baseline_passes(program, json, &baseline, || {
            run_once(TestArgs {
                mutant_fast: true,
                ..base_args("fast-out", suite.clone())
            })
        });

    if let Some(max) = max_mutants {
        model.sites.truncate(max);
    }
    let total = model.sites.len();
    // Each mutant is independent, so they run on `jobs` threads, each with its
    // own scratch output directory. A result lands in the slot of its site's
    // index, so the report reads the same whatever `jobs` was (#3134).
    let jobs = jobs.clamp(1, total.max(1));
    let slots: Vec<Slot> = (0..total).map(|_| std::sync::Mutex::new(None)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let finished = std::sync::atomic::AtomicUsize::new(0);
    let verified = Verified::default();
    let worker = |w: usize| {
        // `bynk test` puts its compiled JavaScript inside the output directory
        // (`<out>/out-js`), so each job needs an output directory of its own.
        let dir = if jobs == 1 {
            "out".to_string()
        } else {
            format!("job-{w}/out")
        };
        loop {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let Some(site) = model.sites.get(i) else {
                break;
            };
            let selected: Vec<String> = if all_suites {
                suite.clone()
            } else {
                let reaching = model.suites_reaching(&site.unit);
                suite_names
                    .iter()
                    .filter(|n| reaching.contains(*n))
                    .cloned()
                    .collect()
            };
            let (status, phases) = if !all_suites && selected.is_empty() {
                (Status::NoSuite, None)
            } else {
                let text = apply(&sources[&site.key], site);
                let args = |fast| TestArgs {
                    mutant_overlay: Some((site.key.clone(), text.clone())),
                    run_timeout: Some(timeout),
                    mutant_fast: fast,
                    ..base_args(&dir, selected.clone())
                };
                let run = run_mutant(fast, args);
                verified.record(&run);
                (run.status, Some(run.phases))
            };
            if !json {
                let n = finished.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                eprintln!(
                    "[{n}/{total}] {}:{}:{} `{}` → `{}`: {}",
                    site.path,
                    site.line,
                    site.column,
                    site.from,
                    site.to,
                    crate::colour::paint(
                        crate::colour::stderr(),
                        status.style(),
                        &status.word().replace('_', " ")
                    )
                );
            }
            let shown = if all_suites && status != Status::Invalid {
                suite_names.clone()
            } else {
                selected
            };
            *slots[i].lock().unwrap_or_else(|e| e.into_inner()) = Some((status, shown, phases));
        }
    };
    std::thread::scope(|scope| {
        for w in 1..jobs {
            let worker = &worker;
            scope.spawn(move || worker(w));
        }
        worker(0);
    });
    let mut mutant_phases: Vec<Option<PhaseTimes>> = Vec::with_capacity(total);
    let results: Vec<(Site, Status, Vec<String>)> = model
        .sites
        .iter()
        .cloned()
        .zip(slots)
        .map(|(site, slot)| {
            let slot = slot.into_inner().unwrap_or_else(|e| e.into_inner());
            let (status, shown, phases) = slot.unwrap_or((Status::Invalid, Vec::new(), None));
            mutant_phases.push(phases);
            (site, status, shown)
        })
        .collect();

    let count = |s: Status| results.iter().filter(|(_, st, _)| *st == s).count();
    let (killed, timed_out) = (count(Status::Killed), count(Status::Timeout));
    let (survived, invalid, no_suite) = (
        count(Status::Survived),
        count(Status::Invalid),
        count(Status::NoSuite),
    );
    let ran = killed + timed_out + survived;
    let score = crate::coverage::percent((killed + timed_out) as u32, ran as u32);

    if json {
        let mutants = mutants_json(&results);
        baseline["mutation"] = json!({
            "total": total,
            "killed": killed,
            "timeout": timed_out,
            "survived": survived,
            "no_suite": no_suite,
            "invalid": invalid,
            "score": score,
            "mutants": mutants,
            "timing": timing_json(baseline_phases, &mutant_phases),
        });
        if fast {
            baseline["mutation"]["fast"] = verified.json();
        }
        if let (Some(rev), Some(files)) = (&changed, &changed_set) {
            baseline["mutation"]["changed"] = json!({ "ref": rev, "files": files });
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&baseline).unwrap_or_default()
        );
    } else {
        let tally = Tally {
            total,
            killed: killed + timed_out,
            survived,
            no_suite,
            invalid,
            score,
        };
        print!(
            "{}",
            human_report(&tally, &results, crate::colour::stdout())
        );
        if ran == 0 && total > 0 {
            println!("no mutant reached a suite — nothing was scored");
        }
        if fast {
            println!("{}", verified.line());
        }
    }
    match fail_under {
        // Nothing changed is nothing to fail: a diff with no `.bynk`
        // declarations to mutate meets any threshold.
        Some(_) if total == 0 && changed.is_some() => {
            let rev = changed.as_deref().unwrap_or_default();
            if !json {
                println!("no declarations changed since {rev}, so nothing was mutated");
            }
            ExitCode::SUCCESS
        }
        Some(min) if ran == 0 => {
            emsg!(
                "{program} test: error: no mutant reached a suite, so --mutate-fail-under {min} cannot be met"
            );
            ExitCode::FAILURE
        }
        Some(min) if score < min => {
            emsg!(
                "{program} test: error: mutation score {score}% is below --mutate-fail-under {min}"
            );
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}

#[cfg(test)]
mod tests {
    /// The human report reads as it always has without colour, and with it
    /// each count and label takes its status's colour and the score its band.
    #[test]
    fn the_human_report_colours_by_status() {
        use super::{Site, Status, Tally, human_report};
        let site = |line, from: &str, to: &str| Site {
            key: "src/todos.bynk".into(),
            path: "src/todos.bynk".into(),
            start: 0,
            end: 1,
            line,
            column: 3,
            end_line: line,
            end_column: 4,
            unit: "todos".into(),
            decl: "add".into(),
            clause: None,
            from: from.into(),
            to: to.into(),
        };
        let results = vec![
            (site(1, "+", "-"), Status::Killed, Vec::new()),
            (site(2, "==", "!="), Status::Survived, Vec::new()),
            (site(3, "<", "<="), Status::NoSuite, Vec::new()),
        ];
        let tally = Tally {
            total: 3,
            killed: 1,
            survived: 1,
            no_suite: 1,
            invalid: 0,
            score: 50,
        };
        assert_eq!(
            human_report(&tally, &results, false),
            "mutation: 3 mutants, 1 killed, 1 survived, 1 not covered by any suite, 0 invalid (score 50%)\n\
             \x20 SURVIVED  src/todos.bynk:2:3  todos.add  `==` → `!=`\n\
             \x20 NO SUITE  src/todos.bynk:3:3  todos.add  `<` → `<=`\n"
        );
        let coloured = human_report(&tally, &results, true);
        for part in [
            "\x1b[1mmutation:\x1b[22m 3 mutants, ",
            "\x1b[32m1 killed\x1b[39m",
            "\x1b[31m1 survived\x1b[39m",
            "\x1b[33m1 not covered by any suite\x1b[39m",
            ", 0 invalid (score \x1b[33m50%\x1b[39m)",
            "  \x1b[31mSURVIVED \x1b[39m src/todos.bynk:2:3",
            "  \x1b[33mNO SUITE \x1b[39m src/todos.bynk:3:3",
        ] {
            assert!(coloured.contains(part), "{part:?} in:\n{coloured}");
        }
    }

    use super::*;

    fn sources(files: &[(&str, &str)]) -> HashMap<PathBuf, String> {
        files
            .iter()
            .map(|(p, t)| (PathBuf::from(format!("/proj/{p}")), t.to_string()))
            .collect()
    }

    const LIMITS: &str =
        "commons limits\n\nfn within(a: Int, b: Int) -> Bool {\n  a < b && b != 0\n}\n";

    #[test]
    fn finds_comparison_and_connective_sites_with_spans() {
        let model = build_model(
            Path::new("/proj"),
            &sources(&[("src/limits.bynk", LIMITS)]),
            &[],
        );
        let found: Vec<(String, &str, &str, usize, usize)> = model
            .sites
            .iter()
            .map(|s| {
                (
                    s.qualified(),
                    s.from.as_str(),
                    s.to.as_str(),
                    s.line,
                    s.column,
                )
            })
            .collect();
        assert_eq!(
            found,
            vec![
                ("limits.within".to_string(), "<", "<=", 4, 5),
                ("limits.within".to_string(), "&&", "||", 4, 9),
                ("limits.within".to_string(), "!=", "==", 4, 14),
            ]
        );
        assert_eq!(model.sites[0].path, "src/limits.bynk");
    }

    /// The `(decl, from, to)` of each site, and the clause it is in.
    fn clause_sites(text: &str) -> Vec<(String, String, String, Option<String>)> {
        let model = build_model(Path::new("/proj"), &sources(&[("src/c.bynk", text)]), &[]);
        model
            .sites
            .iter()
            .map(|s| {
                (
                    s.decl.clone(),
                    s.from.clone(),
                    s.to.clone(),
                    s.clause
                        .as_ref()
                        .map(|c| format!("{:?}:{}", c.kind, c.name)),
                )
            })
            .collect()
    }

    /// #5269: the operator swaps that weaken a clause are not made, and the ones that strengthen it, or
    /// whose direction is unknown, are.
    #[test]
    fn an_ensures_loses_the_mutants_that_weaken_it_and_keeps_the_rest() {
        let text = "commons c\n\nfn f(a: Int, b: Int) -> Int\n  ensures e: result > 0 && a <= 10\n{\n  a + b\n}\n";
        let found = clause_sites(text);
        let in_clause = |from: &str, to: &str| {
            found
                .iter()
                .any(|s| s.1 == from && s.2 == to && s.3.is_some())
        };
        // Weakening, at a positive polarity: `>` to `>=` and `&&` to `||` are gone.
        assert!(!in_clause(">", ">="), "{found:?}");
        assert!(!in_clause("&&", "||"), "{found:?}");
        // Strengthening: `<=` to `<` is kept.
        assert!(in_clause("<=", "<"), "{found:?}");
        // The body's arithmetic is not in a clause and is untouched.
        assert!(
            found.iter().any(|s| s.1 == "+" && s.3.is_none()),
            "{found:?}"
        );
    }

    #[test]
    fn polarity_flips_under_a_negation_and_an_implication_antecedent() {
        let kept = |text: &str, from: &str, to: &str| {
            clause_sites(text)
                .iter()
                .any(|s| s.1 == from && s.2 == to && s.3.is_some())
        };
        // `!(a > 1)`: the comparison is at negative polarity, so `>` to `>=` (which makes `a > 1` truer and
        // the clause falser) strengthens it and is kept, while `>=` to `>` weakens and is dropped.
        let neg = "commons c\n\nfn f(a: Int) -> Int\n  ensures e: !(a > 1)\n{\n  a\n}\n";
        assert!(kept(neg, ">", ">="));
        let neg_ge = "commons c\n\nfn f(a: Int) -> Int\n  ensures e: !(a >= 1)\n{\n  a\n}\n";
        assert!(!kept(neg_ge, ">=", ">"));
        // `p implies c`: `c` positive (`>` to `>=` weakens, dropped), `p` negative (it is kept).
        let imp = "commons c\n\nfn f(a: Int) -> Int\n  ensures e: a > 1 implies a > 0\n{\n  a\n}\n";
        let model = build_model(Path::new("/proj"), &sources(&[("src/c.bynk", imp)]), &[]);
        let survivors: Vec<usize> = model
            .sites
            .iter()
            .filter(|s| s.from == ">" && s.to == ">=" && s.clause.is_some())
            .map(|s| s.start)
            .collect();
        // Exactly one survives, and it is the antecedent's (before `implies`), not the consequent's.
        let implies_at = imp.find("implies").unwrap();
        assert_eq!(survivors.len(), 1, "{survivors:?}");
        assert!(
            survivors[0] < implies_at,
            "the antecedent's `>` survives: {survivors:?}"
        );
    }

    /// The issue's shapes: a `transition` whose consequent is `&&`, and an `ensures` over `implies`.
    #[test]
    fn the_issues_transition_and_ensures_shapes_lose_their_weakening_mutants() {
        let text = "context c\n\nagent Order {\n  key id: String\n\n  store line: Cell[Int] = 0\n  store owner: Cell[String] = \"\"\n\n  transition line_is_fixed_once_opened:\n    !(old.line == 0) implies (new.line == old.line && new.owner == old.owner)\n\n  on call touch() -> Effect[()] {\n    line := 1\n  }\n}\n";
        let found = clause_sites(text);
        // `&&` to `||` on the consequent weakens the transition: not generated.
        assert!(
            !found.iter().any(|s| s.1 == "&&" && s.2 == "||"),
            "{found:?}"
        );
        // The `==` swaps have no direction and are kept, each in the named clause.
        assert!(
            found
                .iter()
                .any(|s| s.1 == "=="
                    && s.3.as_deref() == Some("Transition:line_is_fixed_once_opened")),
            "{found:?}"
        );
        // A strengthening `||` to `&&` would be kept; there is none here, and the swaps above are.
        let ensures = "commons c\n\nfn charge(cents: Int) -> Result[Int, String]\n  ensures d: result is Err(_) implies cents > 100\n{\n  if cents > 100 { Err(\"x\") } else { Ok(cents) }\n}\n";
        let found = clause_sites(ensures);
        assert!(
            !found
                .iter()
                .any(|s| s.3.is_some() && s.1 == ">" && s.2 == ">="),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|s| s.3.is_none() && s.1 == ">" && s.2 == ">="),
            "the body's own `>` to `>=` is kept: {found:?}"
        );
    }

    #[test]
    fn a_requires_keeps_both_directions() {
        let found = clause_sites(
            "commons c\n\nfn f(a: Int) -> Int\n  requires r: a > 0 && a < 10\n{\n  a\n}\n",
        );
        let kept = |from: &str, to: &str| {
            found
                .iter()
                .any(|s| s.1 == from && s.2 == to && s.3.is_some())
        };
        for (from, to) in [(">", ">="), ("<", "<="), ("&&", "||")] {
            assert!(kept(from, to), "{from}->{to} in {found:?}");
        }
    }

    #[test]
    fn exclude_names_clauses_by_name_and_by_kind_and_refuses_an_unknown_one() {
        let text = "context c\n\nagent Order {\n  key id: String\n\n  store line: Cell[Int] = 0\n\n  invariant positive: line >= 0\n\n  transition steady:\n    old.line == new.line\n\n  on call touch() -> Effect[()] {\n    line := 1\n  }\n}\n";
        let model = build_model(Path::new("/proj"), &sources(&[("src/c.bynk", text)]), &[]);
        let entries = |e: &[&str]| e.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let site = |clause: &str| {
            model
                .sites
                .iter()
                .find(|s| s.clause.as_ref().is_some_and(|c| c.name == clause))
                .unwrap_or_else(|| panic!("a site in `{clause}`: {:?}", model.sites))
        };
        let steady = site("steady");
        assert!(names("c.Order.steady", steady));
        assert!(names("c.Order.transition", steady));
        assert!(!names("c.Order.invariant", steady));
        assert!(!names("c.Order.positive", steady));
        // Valid references pass; a clause that is not there, or a kind the declaration lacks, is refused.
        assert!(
            check_clause_entries(
                &model,
                &entries(&["c.Order.steady", "c.Order.invariant", "c.Order"])
            )
            .is_ok()
        );
        let err = check_clause_entries(&model, &entries(&["c.Order.stedy"])).unwrap_err();
        assert!(
            err.contains("c.Order.stedy")
                && err.contains("steady (transition)")
                && err.contains("positive (invariant)"),
            "{err}"
        );
        assert!(check_clause_entries(&model, &entries(&["c.Order.ensures"])).is_err());
        // A name that matches nothing at all is not an error, as before.
        assert!(
            check_clause_entries(
                &model,
                &entries(&["c.Gone", "gone.Thing.ensures", "src/**"])
            )
            .is_ok()
        );
    }

    #[test]
    fn finds_if_conditions_match_guards_and_binary_arithmetic() {
        let text = "commons c\n\nfn f(a: Int, b: Int) -> Int {\n  if a > 0 { a + b } else { -b - 1 }\n}\n\nfn g(o: Option[Int]) -> Int {\n  match o {\n    Some(n) if n > 1 => n\n    _ => 0\n  }\n}\n";
        let model = build_model(Path::new("/proj"), &sources(&[("src/c.bynk", text)]), &[]);
        let found: Vec<(&str, &str, &str)> = model
            .sites
            .iter()
            .map(|s| (s.decl.as_str(), s.from.as_str(), s.to.as_str()))
            .collect();
        for want in [
            ("f", "a > 0", "true"),
            ("f", "a > 0", "false"),
            ("f", "+", "-"),
            ("f", "-", "+"),
            ("g", "n > 1", "true"),
            ("g", "n > 1", "false"),
        ] {
            assert!(found.contains(&want), "missing {want:?} in {found:?}");
        }
        // The negation `-b` is not a site: exactly one `-`→`+`.
        assert_eq!(found.iter().filter(|f| f.1 == "-").count(), 1);
        let cond = model.sites.iter().find(|s| s.to == "true").unwrap();
        assert_eq!(
            apply(text, cond).lines().nth(3).unwrap(),
            "  if true { a + b } else { -b - 1 }"
        );
    }

    #[test]
    fn a_mutant_that_leaves_a_name_unbound_is_not_made() {
        let ops = |f: &str| -> Vec<(String, String)> {
            let text = format!("commons c\n\n{f}\n");
            build_model(
                Path::new("/proj"),
                &sources(&[("src/c.bynk", text.as_str())]),
                &[],
            )
            .sites
            .into_iter()
            .map(|s| (s.from, s.to))
            .collect()
        };
        let has = |f: &str, from: &str, to: &str| ops(f).iter().any(|(a, b)| a == from && b == to);
        // The right of the `&&` uses the name, so `||` leaves it unbound; the condition's constants do not.
        let right =
            "fn f(x: Option[Int]) -> Bool { if x is Some(n) && n > 1 { true } else { false } }";
        assert!(!has(right, "&&", "||"));
        assert!(has(right, "x is Some(n) && n > 1", "true"));
        // Only the branch uses it.
        let branch =
            "fn f(x: Option[Int], b: Bool) -> Int { if x is Some(n) && b { n } else { 0 } }";
        assert!(!has(branch, "&&", "||"));
        assert!(!has(branch, "x is Some(n) && b", "true"));
        assert!(!has(branch, "x is Some(n) && b", "false"));
        // The `else` of a negated test, where `||` is what proves it.
        let negated =
            "fn f(x: Option[Int], b: Bool) -> Int { if !(x is Some(n)) || b { 0 } else { n } }";
        assert!(!has(negated, "||", "&&"));
        // Nothing uses the name, or a parameter or an earlier `let` still binds it.
        let unused = "fn f(x: Option[Int], b: Bool) -> Bool { if x is Some(n) && b { true } else { false } }";
        assert!(has(unused, "&&", "||"));
        let param = "fn f(n: Int, x: Option[Int]) -> Bool { x is Some(n) && n > 1 }";
        assert!(has(param, "&&", "||"));
        let local = "fn f(x: Option[Int]) -> Bool {\n  let n = 1\n  x is Some(n) && n > 1\n}";
        assert!(has(local, "&&", "||"));
        // A binding of the name in another branch does not reach the use.
        let elsewhere = "fn f(x: Option[Int]) -> Bool {\n  if x is Some(n) && n > 1 { true } else {\n    let n: Int = 1\n    n > 2\n  }\n}";
        assert!(!has(elsewhere, "&&", "||"));
    }

    #[test]
    fn wrapped_conditions_display_on_one_line_and_ids_are_unique() {
        let text = "commons c\n\nfn f(a: Int, b: Int) -> Int {\n  if a > 0 &&\n    b > 0 { a } else { b }\n}\n\nfn g(a: Int) -> Int {\n  match a {\n    0 => a\n    -1 => 2\n    _ => 3\n  }\n}\n";
        let model = build_model(Path::new("/proj"), &sources(&[("src/c.bynk", text)]), &[]);
        let cond: Vec<&Site> = model
            .sites
            .iter()
            .filter(|s| s.to == "true" || s.to == "false")
            .collect();
        assert_eq!(cond.len(), 2);
        assert!(cond.iter().all(|s| s.from == "a > 0 && b > 0"));
        let mutant = apply(text, cond[0]);
        assert!(mutant.contains("if true { a }") && !mutant.contains("&&"));
        let ids: BTreeSet<String> = model.sites.iter().map(Site::id).collect();
        assert_eq!(ids.len(), model.sites.len(), "ids are unique");
        assert!(
            !model.sites.iter().any(|s| s.decl == "g" && s.from == "-"),
            "a `-` that starts a line is negation"
        );
    }

    fn froms(lit: &str) -> Vec<(String, String)> {
        sql_mutations(lit)
            .into_iter()
            .map(|(_, _, f, t)| (f, t))
            .collect()
    }

    #[test]
    fn sql_literals_yield_comparison_aggregate_and_conjunct_mutants() {
        let lit = r#""SELECT max(n) FROM t WHERE a > ?1 AND NOT EXISTS (SELECT 1 FROM u WHERE u.id = t.id AND u.k >= 2) AND b BETWEEN 1 AND 5 ORDER BY n""#;
        let found = froms(lit);
        for want in [
            ("max", "min"),
            (">", ">="),
            (">=", ">"),
            ("a > ?1 AND", ""),
            (
                "AND NOT EXISTS (SELECT 1 FROM u WHERE u.id = t.id AND u.k >= 2)",
                "",
            ),
            ("AND b BETWEEN 1 AND 5", ""),
            ("u.id = t.id AND", ""),
            ("AND u.k >= 2", ""),
        ] {
            assert!(
                found.iter().any(|(f, t)| (f.as_str(), t.as_str()) == want),
                "missing {want:?} in {found:?}"
            );
        }
        // `BETWEEN … AND …` is one conjunct, never split.
        assert!(!found.iter().any(|(f, _)| f == "AND 5"));
        // A raw literal is SQL too, and its closing `"#` is not part of a conjunct.
        let raw = sql_mutations("r#\"SELECT 1 FROM t WHERE a > 1 AND b = 2\"#");
        assert!(raw.iter().any(|m| m.2 == ">" && m.3 == ">="), "{raw:?}");
        assert!(
            raw.iter().any(|m| m.2 == "AND b = 2" && m.3.is_empty()),
            "{raw:?}"
        );
        // An `OR` in the clause leaves it alone; `<>` is not an ordering.
        let or = sql_mutations("\"SELECT 1 WHERE a <> 1 AND b = 2 OR c = 3\"");
        assert!(or.is_empty(), "{or:?}");
        // Lower-case SQL is scanned like any other.
        let lower = froms("\"select 1 from t where a > 1 and b = 2\"");
        assert!(
            lower.contains(&("a > 1 and".into(), String::new())),
            "{lower:?}"
        );
    }

    #[test]
    fn an_escaped_newline_is_whitespace_and_ends_a_comment() {
        // `\n` is a newline, not the start of the word `nWHERE`.
        let lit = r#""SELECT 1 FROM t\nWHERE a > 1 AND b = 2""#;
        let found = froms(lit);
        assert!(
            found.contains(&("a > 1 AND".into(), String::new())),
            "{found:?}"
        );
        assert!(
            found.contains(&("AND b = 2".into(), String::new())),
            "{found:?}"
        );
        // A `--` comment ends at the escaped newline, so the `WHERE` after it counts.
        let lit = r#""SELECT 1 FROM t -- all rows\nWHERE a > 1 AND b = 2""#;
        let found = froms(lit);
        assert!(found.contains(&(">".into(), ">=".into())), "{found:?}");
        assert!(
            found.contains(&("a > 1 AND".into(), String::new())),
            "{found:?}"
        );
        // The offsets are the source's: dropping a conjunct across an escape
        // leaves a literal that still reads as one.
        let m = sql_mutations(lit)
            .into_iter()
            .find(|m| m.2 == "AND b = 2")
            .unwrap();
        let mut mutant = lit.to_string();
        mutant.replace_range(m.0..m.1, &m.3);
        assert_eq!(mutant, r#""SELECT 1 FROM t -- all rows\nWHERE a > 1 ""#);
    }

    #[test]
    fn a_multi_line_literal_maps_back_through_its_indentation() {
        let lit = "\"\"\"\n    SELECT 1 FROM t\n    WHERE a > 1\n      AND b = 2\n    \"\"\"";
        let ms = sql_mutations(lit);
        let m = ms
            .iter()
            .find(|m| m.2 == "AND b = 2")
            .unwrap_or_else(|| panic!("{ms:?}"));
        let mut mutant = lit.to_string();
        mutant.replace_range(m.0..m.1, &m.3);
        assert!(
            mutant.contains("WHERE a > 1") && !mutant.contains("b = 2"),
            "{mutant}"
        );
        assert!(
            mutant.starts_with("\"\"\"") && mutant.ends_with("\"\"\""),
            "{mutant}"
        );
        let g = ms.iter().find(|m| m.2 == ">").unwrap();
        assert_eq!(&lit[g.0..g.1], ">");
    }

    #[test]
    fn a_case_expression_in_a_where_is_one_conjunct() {
        let lit =
            "\"SELECT 1 FROM t WHERE CASE WHEN a > 1 AND b > 2 THEN 1 ELSE 0 END = 1 AND c = 3\"";
        let found = froms(lit);
        // Two conjuncts: the whole `CASE … END = 1` and `c = 3`.
        assert!(
            found.contains(&(
                "CASE WHEN a > 1 AND b > 2 THEN 1 ELSE 0 END = 1 AND".into(),
                String::new()
            )),
            "{found:?}"
        );
        assert!(
            found.contains(&("AND c = 3".into(), String::new())),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|(f, _)| f.starts_with("AND b")),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|(f, _)| f == "CASE WHEN a > 1 AND"),
            "{found:?}"
        );
        // An `OR` inside the `CASE` does not stop the clause being split.
        let lit = "\"SELECT 1 FROM t WHERE CASE WHEN a OR b THEN 1 END = 1 AND c = 3\"";
        assert!(
            froms(lit)
                .iter()
                .any(|(f, t)| f == "AND c = 3" && t.is_empty())
        );
    }

    /// A project with a `D1` binding: the checker's D1 sites, then the model.
    fn d1_model(unit: &str) -> Model {
        let root = std::env::temp_dir().join(format!(
            "bynk-mutate-d1-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let write = |rel: &str, text: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        write("bynk.toml", "");
        write("demo.bynk", unit);
        write(
            "migrations/demo-orders/0001_create.sql",
            "CREATE TABLE orders (id TEXT PRIMARY KEY, total INTEGER NOT NULL);",
        );
        let options = crate::try_project_options(&root).expect("options");
        let check = crate::project::check_project(&options);
        assert!(
            !check.has_errors(),
            "{:?}",
            check
                .errors
                .iter()
                .map(|e| e.error.message.clone())
                .collect::<Vec<_>>()
        );
        let model = build_model(
            &root,
            &options.sources.unwrap_or_default(),
            &check.d1_sql_sites,
        );
        let _ = std::fs::remove_dir_all(&root);
        model
    }

    const D1_UNIT: &str = "context demo\n\nconsumes bynk.cloudflare { D1, SqlValue }\n\ncapability Orders = D1\n\n\
        const BIG: String = \"select id from orders where total > 1 and id = ?1\"\n\
        const ALIAS: String = BIG\n\
        const PROSE: String = \"DELETE <b>x</b> FROM here WHERE a > 1 AND b < 2\"\n\n\
        service probe {\n  on call(id: String) -> Effect[String] by Caller given Orders {\n    \
        let _ <- Orders.all(ALIAS, [Text(id)])\n    \
        let _ <- Orders.first(\"SELECT id FROM orders WHERE total >= 2\\n  AND id = ?1\", [Text(id)])\n    \
        let _ <- Orders.run(\"update orders set total = total + 1 where id = ?1\", [Text(id)])\n    \
        let note = \"Update failed: n > 3\"\n    \
        let _ = \"SELECT id FROM orders WHERE total > 5 AND id = ?1\"\n    \
        PROSE\n  }\n}\n";

    #[test]
    fn only_literals_the_checker_ties_to_a_d1_call_get_sql_mutants() {
        let model = d1_model(D1_UNIT);
        let mut ours: Vec<(&str, &str)> = model
            .sites
            .iter()
            .map(|s| (s.from.as_str(), s.to.as_str()))
            .collect();
        ours.sort();
        // Exactly: the const bound to a call through an alias (lower-case SQL),
        // and the literal argument with a `\n` before its `AND`. Nothing from
        // prose, from a SQL-looking literal no D1 call takes, or from a const
        // none does; `update … set total = total + 1` has no site.
        let mut want = vec![
            (">", ">="),
            ("total > 1 and", ""),
            ("and id = ?1", ""),
            (">=", ">"),
            ("total >= 2 AND", ""),
            ("AND id = ?1", ""),
        ];
        want.sort();
        assert_eq!(ours, want);
    }

    #[test]
    fn apply_replaces_exactly_the_operator() {
        let model = build_model(
            Path::new("/proj"),
            &sources(&[("src/limits.bynk", LIMITS)]),
            &[],
        );
        let mutant = apply(LIMITS, &model.sites[0]);
        assert_eq!(mutant, LIMITS.replacen("a < b", "a <= b", 1));
    }

    #[test]
    fn operators_in_comments_and_strings_are_not_sites() {
        let text = "commons c\n\n// a < b\nfn f() -> String {\n  \"a == b\"\n}\n";
        let model = build_model(Path::new("/proj"), &sources(&[("src/c.bynk", text)]), &[]);
        assert!(model.sites.is_empty(), "{:?}", model.sites);
    }

    #[test]
    fn a_suite_reaches_its_target_and_the_units_that_use_it() {
        let a = "commons a\n\nfn f(x: Int) -> Bool {\n  x > 1\n}\n";
        let b = "commons b\n\nuses a\n\nfn g(x: Int) -> Bool {\n  f(x)\n}\n";
        let c = "commons c\n\nfn h(x: Int) -> Bool {\n  x > 2\n}\n";
        let s = "suite b\n\ncase \"x\" {\n  expect g(2)\n}\n";
        let model = build_model(
            Path::new("/proj"),
            &sources(&[
                ("src/a.bynk", a),
                ("src/b.bynk", b),
                ("src/c.bynk", c),
                ("tests/b.bynk", s),
            ]),
            &[],
        );
        assert_eq!(
            model.suites_reaching("a"),
            BTreeSet::from(["b".to_string()])
        );
        assert_eq!(
            model.suites_reaching("b"),
            BTreeSet::from(["b".to_string()])
        );
        assert!(model.suites_reaching("c").is_empty());
    }

    #[test]
    fn globs_and_names() {
        assert!(glob_matches("src/generated/**", "src/generated/a/b.bynk"));
        assert!(glob_matches("src/*.bynk", "src/a.bynk"));
        assert!(glob_matches("src/**/x.bynk", "src/a/x.bynk"));
        assert!(glob_matches("src/**/x.bynk", "src/x.bynk"));
        assert!(!glob_matches("src/**/x.bynk", "src/ax.bynk"));
        assert!(glob_matches("**/lonely.bynk", "src/lonely.bynk"));
        assert!(!glob_matches("**/lonely.bynk", "src/notlonely.bynk"));
        assert!(!glob_matches("src/*.bynk", "src/a/b.bynk"));
        let model = build_model(
            Path::new("/proj"),
            &sources(&[("src/limits.bynk", LIMITS)]),
            &[],
        );
        let site = &model.sites[0];
        assert!(names("limits", site));
        assert!(names("limits.within", site));
        assert!(!names("limits.other", site));
        assert!(names("src/**", site));
    }

    #[test]
    fn classifies_run_documents() {
        assert_eq!(
            classify(&json!({"passed": 2, "failed": 0})),
            Status::Survived
        );
        assert_eq!(classify(&json!({"passed": 1, "failed": 1})), Status::Killed);
        assert_eq!(
            classify(&json!({"error": {"kind": "compile"}})),
            Status::Invalid
        );
        assert_eq!(
            classify(&json!({"error": {"kind": "timeout", "message": "timed out after 10s"}})),
            Status::Timeout
        );
    }
    fn doc_with(cases: Value, error: Option<Value>) -> Value {
        match error {
            Some(e) => json!({ "error": e }),
            None => json!({ "failed": 1, "suites": [{ "name": "s", "cases": cases }] }),
        }
    }

    /// #5302: which `--mutate-fast` results are run again under `tsc`: a survivor, a crash that
    /// is not a compile error, and a kill by a native `TypeError` or `ReferenceError`; not a kill by
    /// an assertion or a contract, a compile error, a timeout or a mutant no suite reaches.
    #[test]
    fn fast_results_are_rechecked_where_a_run_without_tsc_could_be_wrong() {
        use super::{Status, needs_tsc};
        let assertion = doc_with(
            json!([{ "name": "a", "outcome": "fail", "message": "expected 1, got 2", "location": "x" }]),
            None,
        );
        let contract = doc_with(
            json!([{ "name": "a", "outcome": "fail", "message": "BynkContractError: contract violated: ..." }]),
            None,
        );
        let thrown = doc_with(
            json!([
                { "name": "a", "outcome": "fail", "message": "expected 1, got 2", "location": "x" },
                { "name": "b", "outcome": "fail", "message": "TypeError: x is not a function" }
            ]),
            None,
        );
        let property = doc_with(
            json!([{ "name": "p", "outcome": "fail", "message": "property failed after 2 cases\n  ReferenceError: y is not defined" }]),
            None,
        );
        let compile = doc_with(json!([]), Some(json!({ "kind": "compile" })));
        let runtime = doc_with(json!([]), Some(json!({ "kind": "runtime" })));
        assert!(needs_tsc(Status::Survived, None));
        assert!(needs_tsc(Status::Invalid, Some(&runtime)));
        assert!(needs_tsc(Status::Invalid, None));
        assert!(needs_tsc(Status::Killed, Some(&thrown)));
        assert!(needs_tsc(Status::Killed, Some(&property)));
        assert!(!needs_tsc(Status::Killed, Some(&assertion)));
        assert!(!needs_tsc(Status::Killed, Some(&contract)));
        assert!(!needs_tsc(Status::Invalid, Some(&compile)));
        assert!(!needs_tsc(Status::Timeout, None));
        assert!(!needs_tsc(Status::NoSuite, None));
    }
}
