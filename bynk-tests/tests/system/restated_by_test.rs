//! #5213: `bynk.contract.restated_by_test` reaches a `property`, a clause that uses `is`, and an
//! `expect` that calls the function directly. The check is syntactic and conservative, so the
//! near-misses (a different argument, constant, pattern or field, a renamed or shadowing pattern
//! binding) must stay silent. Each `expect` is flagged at most once, and each restating `expect`
//! in a body is flagged.

use std::path::PathBuf;
use std::process::Command;

const CODE: &str = "bynk.contract.restated_by_test";

const COMMONS: &str = "commons demo.c

type Rec = { total: Int, tax: Int }

type Outcome =
  | Paid(amount: Int)
  | Declined(reason: String)

fn pay(cents: Int) -> Outcome
  ensures named: result is Paid(amount: p) implies p <= cents
{
  Paid(cents)
}

fn bind(cents: Int) -> Result[Int, String]
  ensures later: result is Ok(v) implies v <= cents
{
  Ok(cents)
}

fn lit(cents: Int) -> Result[Int, String]
  ensures zero: result is Ok(0) implies cents == 0
{
  Ok(0)
}

fn opt(cents: Int) -> Option[Int]
  ensures some: result is Some(_) implies cents > 0
  ensures none: result is None implies cents <= 0
{
  if cents > 0 { Some(cents) } else { None }
}

fn rec(cents: Int) -> Rec
  ensures field: result.total <= cents
{
  Rec { total: cents, tax: 0 }
}

fn shadow(v: Int) -> Result[Int, String]
  ensures sh: result is Ok(v) implies v <= 100
{
  Ok(v)
}
";

/// Each line of the suite carries a marker comment: `// fires` or `// silent`.
const SUITE: &str = "suite demo.c {
  case \"named payload\" {
    let r = pay(5)
    expect r is Paid(amount: p) implies p <= 5 // fires
  }
  case \"binding used later\" {
    let r = bind(5)
    expect r is Ok(v) implies v <= 5 // fires
  }
  case \"literal pattern\" {
    let r = lit(5)
    expect r is Ok(0) implies 5 == 0 // fires
  }
  case \"Some wildcard\" {
    let r = opt(5)
    expect r is Some(_) implies 5 > 0 // fires
  }
  case \"None\" {
    let r = opt(5)
    expect r is None implies 5 <= 0 // fires
  }
  case \"field access\" {
    let r = rec(5)
    expect r.total <= 5 // fires
  }
  case \"a binding that shadows a parameter\" {
    let r = shadow(5)
    expect r is Ok(v) implies v <= 100 // silent
  }
  case \"a renamed binding\" {
    let r = bind(5)
    expect r is Ok(w) implies w <= 5 // silent
  }
  case \"a different field\" {
    let r = rec(5)
    expect r.tax <= 5 // silent
  }
  case \"two restating expects\" {
    let r = rec(5)
    expect r.total <= 5 // fires
    expect r.total <= 5 // fires
  }
  case \"bound name and direct call in one expect\" {
    let r = rec(5)
    expect rec(5).total <= 5 // fires
  }
  property \"two restating expects in a property\" {
    for all cents: Int {
      let r = rec(cents)
      expect r.total <= cents // fires
      expect rec(cents).total <= cents // fires
    }
  }
}
";

fn project() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bynk-5213-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src/demo")).unwrap();
    std::fs::create_dir_all(dir.join("src/tests")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/demo/c.bynk"), COMMONS).unwrap();
    std::fs::write(dir.join("src/tests/c.test.bynk"), SUITE).unwrap();
    dir
}

#[test]
fn each_restating_expect_is_flagged_once_and_near_misses_are_silent() {
    let dir = project();
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(&dir)
        .args(["--format", "short"])
        .output()
        .expect("bynk check runs");
    let mut report = String::from_utf8_lossy(&out.stdout).into_owned();
    report.push_str(&String::from_utf8_lossy(&out.stderr));

    // The 1-based lines of the suite that must be flagged / must not be.
    let (mut fires, mut silent) = (Vec::new(), Vec::new());
    for (i, line) in SUITE.lines().enumerate() {
        if line.ends_with("// fires") {
            fires.push(i + 1);
        } else if line.ends_with("// silent") {
            silent.push(i + 1);
        }
    }
    let flagged: Vec<usize> = report
        .lines()
        .filter(|l| l.contains(CODE))
        .filter_map(|l| l.split("src/tests/c.test.bynk:").nth(1))
        .filter_map(|l| l.split(':').next()?.parse().ok())
        .collect();
    let mut expected = fires.clone();
    expected.sort();
    let mut got = flagged.clone();
    got.sort();
    assert_eq!(
        got, expected,
        "flagged lines differ (silent: {silent:?}):\n{report}"
    );
}
