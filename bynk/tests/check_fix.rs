//! #2642: `bynk check --fix` over the real binary.
//!
//! Pinned here:
//!  - a fix that exposes a further fixable diagnostic converges in more than
//!    one pass, ends clean, and reports each written file with its edit count;
//!  - a fix that would introduce a diagnostic needing a human writes nothing
//!    anywhere and exits non-zero;
//!  - untouched files are not rewritten (mtime preserved);
//!  - a workspace root fixes every member.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

fn bynk() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bynk"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("check-fix")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// Set `path`'s modification time well in the past, so a later rewrite is
/// visible however coarse the filesystem's clock is.
fn age(path: &Path) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000))
        .unwrap();
}

fn mtime(path: &Path) -> SystemTime {
    std::fs::metadata(path).unwrap().modified().unwrap()
}

/// Run `bin <args>` in `cwd`, capturing (code, stderr).
fn run(bin: &Path, cwd: &Path, args: &[&str], env: &[(&str, &Path)]) -> (i32, String) {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("spawn");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The relay context. The agent handler uses `Beta` and, until fixed, does
/// not list it; the provider that calls the handler lists only `Alpha`.
/// Fixing the handler makes the provider short of `Beta`, which is a fixable
/// diagnostic of its own, so the run needs two passes.
fn relay(agent_given: &str, provider_given: &str) -> String {
    format!(
        "\
context app.relay

capability Alpha {{
  fn ping() -> Effect[Int]
}}

capability Beta {{
  fn ping() -> Effect[Int]
}}

capability Relay {{
  fn ping() -> Effect[Int]
}}

provides Alpha = AlphaImpl {{
  fn ping() -> Effect[Int] {{
    1
  }}
}}

provides Beta = BetaImpl {{
  fn ping() -> Effect[Int] {{
    2
  }}
}}

agent Counter {{
  key name: String

  store hits: Cell[Int]

  on call ping() -> Effect[Int]{agent_given} {{
    Beta.ping()
  }}
}}

provides Relay = AgentRelay{provider_given} {{
  fn ping() -> Effect[Int] {{
    let a <- Alpha.ping()
    let c <- Counter(\"x\").ping()
    Effect.pure(a + c)
  }}
}}
"
    )
}

const TIME: &str = "\
context platform.time

exports capability { Clock }

capability Clock {
  fn now() -> Effect[Int]
}

provides Clock = SystemClock {
  fn now() -> Effect[Int] {
    0
  }
}
";

/// Like [`relay`], but the capability the handler is short of lives in another
/// context, so fixing the handler leaves the provider short of something no
/// machine-applicable fix adds. The run must be refused.
fn cross(agent_given: &str) -> String {
    format!(
        "\
context app.cross

consumes platform.time as Time

capability Alpha {{
  fn ping() -> Effect[Int]
}}

provides Alpha = AlphaImpl {{
  fn ping() -> Effect[Int] {{
    1
  }}
}}

capability Relay {{
  fn ping() -> Effect[Int]
}}

agent Stamp {{
  key name: String

  store hits: Cell[Int]

  on call ping() -> Effect[Int]{agent_given} {{
    let t <- Time.Clock.now()
    t
  }}
}}

provides Relay = StampRelay given Alpha {{
  fn ping() -> Effect[Int] {{
    let a <- Alpha.ping()
    let s <- Stamp(\"x\").ping()
    Effect.pure(a + s)
  }}
}}
"
    )
}

/// A file with a lone fixable problem and nothing else: `Alpha` is listed
/// but never used.
const UNUSED: &str = "\
context app.unused

capability Alpha {
  fn ping() -> Effect[Int]
}

provides Alpha = AlphaImpl {
  fn ping() -> Effect[Int] {
    1
  }
}

service one {
  on call(x: Int) -> Effect[Int] by Caller given Alpha {
    42
  }
}
";

const UNUSED_FIXED: &str = "\
context app.unused

capability Alpha {
  fn ping() -> Effect[Int]
}

provides Alpha = AlphaImpl {
  fn ping() -> Effect[Int] {
    1
  }
}

service one {
  on call(x: Int) -> Effect[Int] by Caller {
    42
  }
}
";

const CLEAN: &str = "\
context app.clean

capability Alpha {
  fn ping() -> Effect[Int]
}
";

fn cascade_project(name: &str) -> PathBuf {
    let root = scratch(name);
    write(&root.join("src/app/relay.bynk"), &relay("", " given Alpha"));
    write(&root.join("src/app/clean.bynk"), CLEAN);
    root
}

#[test]
fn a_cascade_converges_and_ends_clean() {
    let root = cascade_project("cascade");
    age(&root.join("src/app/clean.bynk"));
    let clean_before = mtime(&root.join("src/app/clean.bynk"));
    // The chain takes two passes: the provider is only found short of `Beta`
    // once the handler lists it, so the editor's fix all, which takes one pass
    // at a time, would need pressing twice.
    let plan = bynk_driver::fix::plan_project(&root)
        .expect("set up")
        .expect("accepted");
    assert_eq!(plan.passes, 2);
    assert_eq!(plan.files.len(), 1);
    assert_eq!(plan.files[0].first_pass.len(), 1);
    assert_eq!(plan.files[0].edits, 2);
    let (code, err) = run(&bynk(), &root, &["check", "--fix"], &[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        read(&root.join("src/app/relay.bynk")),
        relay(" given Beta", " given Alpha, Beta")
    );
    // Two edits, one per pass, in the one file; the untouched file is not
    // listed and not rewritten.
    assert!(err.contains("fixed: src/app/relay.bynk: bynk.given.undeclared_capability ×1, bynk.provider.agent_call_undeclared_capability ×1"), "{err}");
    assert!(!err.contains("clean.bynk"), "{err}");
    assert_eq!(mtime(&root.join("src/app/clean.bynk")), clean_before);
    // The tree is clean afterwards, with nothing more to fix.
    let (code, err) = run(&bynk(), &root, &["check", "--fix"], &[]);
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("fixed:"), "{err}");
    assert!(!err.contains("bynk."), "no diagnostic remains: {err}");
}

#[test]
fn a_refused_run_leaves_every_file_byte_identical() {
    let root = scratch("refused");
    // `unused.bynk` has a fixable problem of its own: a refusal must not
    // write it either.
    write(&root.join("src/platform/time.bynk"), TIME);
    write(&root.join("src/app/cross.bynk"), &cross(""));
    write(&root.join("src/app/unused.bynk"), UNUSED);
    let files = [
        "src/platform/time.bynk",
        "src/app/cross.bynk",
        "src/app/unused.bynk",
    ];
    for f in files {
        age(&root.join(f));
    }
    let before: Vec<(String, SystemTime)> = files
        .iter()
        .map(|f| (read(&root.join(f)), mtime(&root.join(f))))
        .collect();
    let (code, err) = run(&bynk(), &root, &["check", "--fix"], &[]);
    assert_ne!(code, 0, "{err}");
    assert!(err.contains("nothing was written"), "{err}");
    assert!(
        err.contains("bynk.provider.agent_call_undeclared_capability"),
        "{err}"
    );
    assert!(!err.contains("fixed:"), "{err}");
    for (file, (text, time)) in files.iter().zip(&before) {
        assert_eq!(&read(&root.join(file)), text, "{file}");
        assert_eq!(&mtime(&root.join(file)), time, "{file}");
    }
}

#[test]
fn fixing_a_single_file() {
    let root = scratch("file");
    write(
        &root.join("age.bynk"),
        "commons app.age\n\ntype Age = Int where InRange(120, 0)\n",
    );
    let (code, err) = run(&bynk(), &root, &["check", "--fix", "age.bynk"], &[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        read(&root.join("age.bynk")),
        "commons app.age\n\ntype Age = Int where InRange(0, 120)\n"
    );
    assert!(
        err.contains("fixed: age.bynk: bynk.types.inverted_range ×1"),
        "{err}"
    );
}

#[test]
fn a_workspace_root_fixes_every_member() {
    let root = scratch("workspace");
    write(
        &root.join("bynk.toml"),
        "[workspace]\nmembers = [\"packages/*\"]\n",
    );
    for name in ["a", "b"] {
        write(
            &root.join(format!("packages/{name}/bynk.toml")),
            &format!("[package]\nname = \"acme/{name}\"\n"),
        );
        write(
            &root.join(format!("packages/{name}/src/app/unused.bynk")),
            UNUSED,
        );
    }
    let (code, err) = run(&bynk(), &root, &["check", "--fix"], &[]);
    assert_eq!(code, 0, "{err}");
    for name in ["a", "b"] {
        assert_eq!(
            read(&root.join(format!("packages/{name}/src/app/unused.bynk"))),
            UNUSED_FIXED
        );
        assert!(
            err.contains(&format!(
                "fixed: packages/{name}/src/app/unused.bynk: bynk.given.unused_capability ×1"
            )),
            "{err}"
        );
    }
}

/// #3274: `--each` over a manifest-less directory of projects fixes each one,
/// as a workspace root does.
#[test]
fn each_fixes_every_project_of_a_directory() {
    let root = scratch("each");
    for name in ["a", "b"] {
        write(
            &root.join(format!("{name}/bynk.toml")),
            &format!("[project]\nname = \"{name}\"\n"),
        );
        write(&root.join(format!("{name}/src/app/unused.bynk")), UNUSED);
    }
    let (code, err) = run(&bynk(), &root, &["check", "--each", "--fix"], &[]);
    assert_eq!(code, 0, "{err}");
    for name in ["a", "b"] {
        assert_eq!(
            read(&root.join(format!("{name}/src/app/unused.bynk"))),
            UNUSED_FIXED
        );
        assert!(
            err.contains(&format!(
                "fixed: {name}/src/app/unused.bynk: bynk.given.unused_capability ×1"
            )),
            "{err}"
        );
    }
}

#[test]
fn without_fix_nothing_is_written() {
    let root = scratch("no-flag");
    write(&root.join("src/app/unused.bynk"), UNUSED);
    let (code, err) = run(&bynk(), &root, &["check", "."], &[]);
    assert_eq!(code, 0, "an unused capability is a warning: {err}");
    assert!(err.contains("bynk.given.unused_capability"), "{err}");
    assert_eq!(read(&root.join("src/app/unused.bynk")), UNUSED);
}

#[test]
fn a_refusal_in_one_member_writes_nothing_in_any() {
    let root = scratch("workspace-refused");
    write(
        &root.join("bynk.toml"),
        "[workspace]\nmembers = [\"packages/*\"]\n",
    );
    for name in ["a", "b"] {
        write(
            &root.join(format!("packages/{name}/bynk.toml")),
            &format!("[package]\nname = \"acme/{name}\"\n"),
        );
    }
    // `a` is fixable and is checked first; `b` is refused.
    let fixable = root.join("packages/a/src/app/unused.bynk");
    write(&fixable, UNUSED);
    write(&root.join("packages/b/src/platform/time.bynk"), TIME);
    write(&root.join("packages/b/src/app/cross.bynk"), &cross(""));
    age(&fixable);
    let before = mtime(&fixable);
    let (code, err) = run(&bynk(), &root, &["check", "--fix"], &[]);
    assert_ne!(code, 0, "{err}");
    assert!(err.contains("nothing was written"), "{err}");
    assert!(!err.contains("fixed:"), "{err}");
    assert_eq!(read(&fixable), UNUSED);
    assert_eq!(mtime(&fixable), before);
}

// ---- #3537: `--fix` applies only what `check` shows ----

/// Two legacy `--` comments (`bynk.lex.legacy_comment`, machine-applicable), and a
/// nested `match` staircase that `check` only offers as an editor hint.
const SENDS_AND_STAIRCASE: &str = "\
commons app.sends

-- first
fn one() -> Int { 1 }  -- second

fn read(a: Option[Int], b: Option[Int]) -> Result[Int, String] {
  match a {
    None => Err(\"a\"),
    Some(x) => match b {
      None => Err(\"b\"),
      Some(y) => Ok(x + y),
    },
  }
}
";

/// A one-armed `if` of an effect as a bare statement (#5309): the checker knows it is an effect, so
/// the fix is `do `, machine-applicable.
const ONE_ARMED_IF: &str = "\
commons app.guard

fn greet(name: String) -> Effect[()] {
  if name == \"world\" { Effect.pure(()) }
  Effect.pure(())
}
";

/// A bare `if` of a pure value: rejected, and not for `--fix` to bind (the `let _ =` is only a guess).
const PURE_BARE_IF: &str = "\
commons app.guard

fn pick(n: Int) -> Int {
  if n > 0 { 1 } else { 2 }
  3
}
";

#[test]
fn fix_touches_only_what_check_reports() {
    let root = scratch("scope");
    let sends = root.join("src/app/sends.bynk");
    let guard = root.join("src/app/guard.bynk");
    write(&sends, SENDS_AND_STAIRCASE);
    write(&guard, PURE_BARE_IF);
    let (_, shown) = run(&bynk(), &root, &["check", "."], &[]);
    assert!(shown.contains("bynk.lex.legacy_comment"), "{shown}");
    assert!(
        !shown.contains("let_else_staircase"),
        "a hint is not shown: {shown}"
    );
    let (code, err) = run(&bynk(), &root, &["check", "--fix"], &[]);
    assert_ne!(code, 0, "guard.bynk is still an error: {err}");
    assert!(
        err.contains("fixed: src/app/sends.bynk: bynk.lex.legacy_comment ×2"),
        "{err}"
    );
    assert!(
        !err.contains("guard.bynk (") && !err.contains("fixed: src/app/guard"),
        "{err}"
    );
    // Only the legacy comments changed.
    let expected = SENDS_AND_STAIRCASE
        .replace("-- first", "// first")
        .replace("-- second", "// second");
    assert_eq!(read(&sends), expected);
    assert!(read(&sends).contains("match a {"));
    assert_eq!(read(&guard), PURE_BARE_IF);
}

/// A bare `if` of an effect that returns a `Result`: `let _ <-` would discard the `Result`, and with it any
/// `Err`, which `do_discards_result` leaves to the author, so `--fix` does not apply it (#5309).
const RESULT_BARE_IF: &str = "\
commons app.guard

fn charge(n: Int) -> Effect[Result[(), String]] { Effect.pure(Ok(())) }

fn pay(go: Bool) -> Effect[()] {
  if go { charge(1) } else { charge(2) }
  Effect.pure(())
}
";

/// #5309: `--fix` leaves a bare effect that returns a `Result` alone, since the only fix discards it.
#[test]
fn fix_leaves_a_bare_effect_that_returns_a_result_alone() {
    let root = scratch("bare-result-effect");
    let guard = root.join("src/app/guard.bynk");
    write(&guard, RESULT_BARE_IF);
    let (_, shown) = run(&bynk(), &root, &["check", "."], &[]);
    assert!(shown.contains("bynk.effect.unbound_effect"), "{shown}");
    let (code, err) = run(&bynk(), &root, &["check", "--fix"], &[]);
    assert_ne!(code, 0, "the error is still there: {err}");
    assert!(!err.contains("fixed: src/app/guard"), "{err}");
    assert_eq!(read(&guard), RESULT_BARE_IF);
}

/// #5309: a bare `if` that holds an effect is bound with `do`, which `--fix` applies: the checker has
/// the type, and the fix runs the effect the author wrote, as the parser's `let _ =` guess did not.
#[test]
fn fix_runs_a_bare_effect_with_do() {
    let root = scratch("bare-effect");
    let guard = root.join("src/app/guard.bynk");
    write(&guard, ONE_ARMED_IF);
    let (code, err) = run(&bynk(), &root, &["check", "--fix"], &[]);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("fixed: src/app/guard.bynk"), "{err}");
    assert_eq!(
        read(&guard),
        ONE_ARMED_IF.replace("  if name", "  do if name")
    );
}

// ---- #3537: `--fix=<code>` ----

const AGE: &str = "commons app.age\n\ntype Age = Int where InRange(120, 0)\n";
const AGE_FIXED: &str = "commons app.age\n\ntype Age = Int where InRange(0, 120)\n";

const STAIRCASE: &str = "\
commons app.stairs

fn read(a: Option[Int], b: Option[Int]) -> Result[Int, String] {
  match a {
    None => Err(\"a\"),
    Some(x) => match b {
      None => Err(\"b\"),
      Some(y) => Ok(x + y),
    },
  }
}
";

/// Three files, each with a different fix: an inverted range and an unused
/// capability (both shown by `check`), and a staircase (a hint it hides).
fn scoped_project(name: &str) -> PathBuf {
    let root = scratch(name);
    write(&root.join("src/app/age.bynk"), AGE);
    write(&root.join("src/app/unused.bynk"), UNUSED);
    write(&root.join("src/app/stairs.bynk"), STAIRCASE);
    root
}

#[test]
fn a_named_code_takes_only_its_fixes() {
    let root = scoped_project("named");
    let (code, err) = run(
        &bynk(),
        &root,
        &["check", "--fix=bynk.types.inverted_range"],
        &[],
    );
    assert_eq!(code, 0, "{err}");
    assert!(
        err.contains("fixed: src/app/age.bynk: bynk.types.inverted_range ×1"),
        "{err}"
    );
    assert_eq!(read(&root.join("src/app/age.bynk")), AGE_FIXED);
    // The other shown fix and the hint are left alone.
    assert_eq!(read(&root.join("src/app/unused.bynk")), UNUSED);
    assert_eq!(read(&root.join("src/app/stairs.bynk")), STAIRCASE);
}

#[test]
fn several_codes_may_be_listed_or_repeated() {
    for args in [
        &[
            "check",
            "--fix=bynk.types.inverted_range,bynk.given.unused_capability",
        ][..],
        &[
            "check",
            "--fix=bynk.types.inverted_range",
            "--fix=bynk.given.unused_capability",
        ][..],
    ] {
        let root = scoped_project("several");
        let (code, err) = run(&bynk(), &root, args, &[]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(read(&root.join("src/app/age.bynk")), AGE_FIXED);
        assert_eq!(read(&root.join("src/app/unused.bynk")), UNUSED_FIXED);
        assert_eq!(read(&root.join("src/app/stairs.bynk")), STAIRCASE);
    }
}

#[test]
fn a_hint_is_fixed_only_when_its_code_is_named() {
    let root = scoped_project("hint");
    let (_, err) = run(&bynk(), &root, &["check", "--fix"], &[]);
    assert!(
        !err.contains("stairs.bynk"),
        "plain --fix leaves a hint: {err}"
    );
    assert_eq!(read(&root.join("src/app/stairs.bynk")), STAIRCASE);
    let (code, err) = run(
        &bynk(),
        &root,
        &["check", "--fix=bynk.parse.let_else_staircase"],
        &[],
    );
    assert_eq!(code, 0, "{err}");
    assert!(
        err.contains("fixed: src/app/stairs.bynk: bynk.parse.let_else_staircase ×1"),
        "{err}"
    );
    assert!(read(&root.join("src/app/stairs.bynk")).contains("let Some(x) = a else"));
}

#[test]
fn an_unknown_code_is_refused_with_the_nearest_real_one() {
    let root = scoped_project("unknown");
    let (code, err) = run(
        &bynk(),
        &root,
        &["check", "--fix=bynk.types.inverted_rang"],
        &[],
    );
    assert_ne!(code, 0, "{err}");
    assert!(
        err.contains("unknown diagnostic code `bynk.types.inverted_rang`")
            && err.contains("did you mean `bynk.types.inverted_range`?"),
        "{err}"
    );
    // Refused before any work: nothing written.
    assert_eq!(read(&root.join("src/app/age.bynk")), AGE);
    assert_eq!(read(&root.join("src/app/unused.bynk")), UNUSED);
}

#[test]
fn a_code_with_nothing_to_fix_writes_nothing() {
    let root = scoped_project("nothing");
    let (code, err) = run(&bynk(), &root, &["check", "--fix=bynk.fault.todo"], &[]);
    // The inverted range is still an error, so the check that follows fails.
    assert_ne!(code, 0, "{err}");
    assert!(!err.contains("fixed:"), "{err}");
    assert_eq!(read(&root.join("src/app/age.bynk")), AGE);
}

#[test]
fn an_unknown_code_with_no_near_match_points_at_the_diagnostics_index() {
    let root = scoped_project("far");
    let (code, err) = run(&bynk(), &root, &["check", "--fix=nope"], &[]);
    assert_ne!(code, 0, "{err}");
    assert!(
        err.contains("unknown diagnostic code `nope`")
            && err.contains("https://bynk-lang.org/d/")
            && !err.contains("bynk explain"),
        "{err}"
    );
    assert_eq!(read(&root.join("src/app/age.bynk")), AGE);
}

/// An empty value (a script with an empty `$CODE`) must never widen to a full
/// `--fix`.
#[test]
fn an_empty_code_is_refused_not_widened_to_every_fix() {
    for arg in ["--fix=", "--fix=,", "--fix=bynk.types.inverted_range,"] {
        let root = scoped_project("empty");
        let (code, err) = run(&bynk(), &root, &["check", arg], &[]);
        assert_ne!(code, 0, "{arg}: {err}");
        assert!(err.contains("unknown diagnostic code ``"), "{arg}: {err}");
        assert_eq!(read(&root.join("src/app/age.bynk")), AGE, "{arg}");
        assert_eq!(read(&root.join("src/app/unused.bynk")), UNUSED, "{arg}");
    }
}

#[test]
fn a_named_code_at_a_workspace_root_applies_to_every_member() {
    let root = scratch("named-workspace");
    write(
        &root.join("bynk.toml"),
        "[workspace]\nmembers = [\"packages/*\"]\n",
    );
    for name in ["a", "b"] {
        write(
            &root.join(format!("packages/{name}/bynk.toml")),
            &format!("[package]\nname = \"acme/{name}\"\n"),
        );
        write(
            &root.join(format!("packages/{name}/src/app/unused.bynk")),
            UNUSED,
        );
        write(&root.join(format!("packages/{name}/src/app/age.bynk")), AGE);
    }
    let (_, err) = run(
        &bynk(),
        &root,
        &["check", "--fix=bynk.given.unused_capability"],
        &[],
    );
    for name in ["a", "b"] {
        assert_eq!(
            read(&root.join(format!("packages/{name}/src/app/unused.bynk"))),
            UNUSED_FIXED
        );
        assert_eq!(
            read(&root.join(format!("packages/{name}/src/app/age.bynk"))),
            AGE
        );
    }
    assert!(!err.contains("inverted_range ×"), "{err}");
}

/// #3972: on an `Int`, a refined pattern (`InRange`, `Positive`, `NonNegative`) warns
/// and its range rewrite is a quick fix that `--fix` does not apply, because the
/// rewrite can make a later arm unreachable. A match that is exhaustive by ranges
/// needs no `_` arm.
#[test]
fn a_refined_pattern_on_an_int_warns_and_fix_leaves_it() {
    let root = scratch("refined-pattern");
    write(
        &root.join("net.bynk"),
        "\
commons net

fn class(status: Int) -> String {
  match status {
    _ where InRange(200, 299) => \"success\"
    _ where Positive && InRange(-5, 10) => \"small\"
    _ where NonNegative => \"zero\"
    _ => \"other\"
  }
}

fn long(s: String) -> String {
  match s {
    _ where MinLength(3) => \"long\"
    _ => \"short\"
  }
}
",
    );
    let before = read(&root.join("net.bynk"));
    let (code, err) = run(&bynk(), &root, &["check", "--fix", "net.bynk"], &[]);
    assert_eq!(code, 0, "{err}");
    // The rewrite is a quick fix, not a `--fix` edit: a range arm counts for
    // reachability and a refined arm does not, so applying it mechanically can
    // make a later arm unreachable (`_ where NonNegative` then `_ where Positive`).
    assert_eq!(read(&root.join("net.bynk")), before, "--fix leaves it");
    assert!(
        err.contains("bynk.match.refined_pattern_is_range"),
        "the warning stays: {err}"
    );
    // The shapes where applying the rewrite would leave a later arm unreachable
    // (refined arms never cover, range arms do) are left alone by `--fix` too.
    let shapes = "commons net\n\nfn sign(n: Int) -> String {\n  match n {\n    _ where Positive => \"pos\"\n    _ where Positive => \"again\"\n    _ where NonNegative => \"zero\"\n    _ => \"neg\"\n  }\n}\n";
    write(&root.join("net.bynk"), shapes);
    let (code, err) = run(&bynk(), &root, &["check", "--fix", "net.bynk"], &[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(read(&root.join("net.bynk")), shapes, "--fix leaves it");
    assert!(!err.contains("unreachable_arm"), "{err}");
    // Ranges count towards exhaustiveness: no `_` arm is needed once they cover.
    write(
        &root.join("net.bynk"),
        "commons net\n\nfn class(n: Int) -> String {\n  match n {\n    ..199 => \"low\"\n    200..299 => \"success\"\n    300.. => \"high\"\n  }\n}\n",
    );
    let (code, err) = run(&bynk(), &root, &["check", "net.bynk"], &[]);
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("refined_pattern_is_range"), "{err}");
}

/// #3888: an email handler with no `by` is fixed by inserting `by Sender` after the return type,
/// before a `given` clause.
#[test]
fn an_email_handler_without_by_gets_by_sender_before_its_given() {
    let root = scratch("email-by");
    let source = "\
context app.mail

consumes bynk.cloudflare { InboundEmail, EmailVerdict }

capability Audit {
  fn note() -> Effect[Int]
}

provides Audit = AuditImpl {
  fn note() -> Effect[Int] {
    1
  }
}

service support from email(\"support@shop.example\") {
  on message(mail: InboundEmail) -> Effect[EmailVerdict] given Audit {
    Accept
  }
}
";
    write(
        &root.join("bynk.toml"),
        "[project]\nname = \"mail\"\n\n[unstable]\nallow = [\"bynk.email\"]\n",
    );
    write(&root.join("src/app/mail.bynk"), source);
    let (code, err) = run(
        &bynk(),
        &root,
        &["check", "--fix=bynk.actor.missing_by_on_email"],
        &[],
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        read(&root.join("src/app/mail.bynk")),
        source.replace(
            "Effect[EmailVerdict] given Audit",
            "Effect[EmailVerdict] by Sender given Audit"
        )
    );
}
