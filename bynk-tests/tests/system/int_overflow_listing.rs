//! #5572: `bynk check --int-overflow` lists every multiplication whose operands' types allow a
//! result past the `Int` range, and leaves out one that a literal, a constant, a refinement,
//! `length()` or `mod` keeps in range. Drives the real CLI over a project written per test.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Each function's body is one product. The names say whether it is listed.
const SOURCE: &str = "commons demo.products

type Percent = Int where InRange(0, 100)
type Count = Int where NonNegative
type Shift = Duration where InRange(0.seconds, 12.hours)

const DAY_MS: Int = 86400000

fn listedPlain(a: Int, b: Int) -> Int {
	a * b
}

fn listedOneSide(a: Count, b: Percent) -> Int {
	a * b
}

fn listedDuration(d: Duration, n: Int) -> Duration {
	d * n
}

fn listedShadow(DAY: Int) -> Int {
	DAY * DAY_MS
}

fn listedNegativeModulus(a: Int, n: Int) -> Int {
	a.mod(n) * 3
}

fn listedSplit(a: Int, b: Int) -> Int {
	a
		* (b + 1)
}

fn boundedRefined(a: Percent, b: Percent) -> Int {
	a * b
}

fn boundedConstant(a: Percent) -> Int {
	a * DAY_MS
}

fn boundedNested(a: Percent, b: Percent) -> Int {
	(a - b) * -(a + 1) * 1000
}

fn boundedMod(a: Int) -> Int {
	a.mod(7) * DAY_MS
}

fn boundedLength(xs: List[Int]) -> Int {
	xs.length() * 1000
}

fn boundedDuration(s: Shift, n: Percent) -> Duration {
	s * n
}

fn boundedIdentity(a: Int) -> Int {
	a * 1
}

fn notAnInt(a: Float, b: Float) -> Float {
	a * b
}

fn notAProduct(a: Int, b: Int) -> Int {
	a + b - 1
}
";

const LISTED: [&str; 6] = [
    "a * b",
    "a * b",
    "d * n",
    "DAY * DAY_MS",
    "a.mod(n) * 3",
    "a * (b + 1)",
];

struct Project(PathBuf);

impl Project {
    fn new(name: &str, source: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("bynk-int-overflow-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/demo")).unwrap();
        std::fs::write(
            dir.join("bynk.toml"),
            "[project]\nname = \"products\"\nversion = \"0.0.0\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("src/demo/products.bynk"), source).unwrap();
        Project(dir)
    }

    fn check(&self, extra: &[&str]) -> (bool, String, String) {
        check(&self.0, extra)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn check(dir: &Path, extra: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(dir)
        .args(extra)
        .output()
        .expect("run bynk check");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The line `needle` starts at in [`SOURCE`], 1-based.
fn body_line(function: &str) -> usize {
    let at = SOURCE
        .lines()
        .position(|l| l.starts_with(&format!("fn {function}(")))
        .unwrap_or_else(|| panic!("no {function}"));
    at + 2
}

#[test]
fn the_short_form_lists_the_products_that_can_overflow_and_no_others() {
    let (ok, stdout, stderr) =
        Project::new("short", SOURCE).check(&["--int-overflow", "--format", "short"]);
    assert!(ok, "an entry does not fail the check:\n{stderr}");
    let listed: Vec<&str> = stdout
        .lines()
        .map(|l| l.split_once("int-overflow: ").expect("a listed product").1)
        .collect();
    assert_eq!(listed, LISTED, "{stdout}");
    for function in [
        "listedPlain",
        "listedOneSide",
        "listedDuration",
        "listedShadow",
        "listedNegativeModulus",
        "listedSplit",
    ] {
        let place = format!("products.bynk:{}:2: ", body_line(function));
        assert!(stdout.contains(&place), "{function} at {place}\n{stdout}");
    }
}

/// #5596: a pure `let` and a division by a positive number carry what they can hold. Each function
/// holds one product.
#[test]
fn a_let_and_a_division_by_a_positive_number_are_followed() {
    let source = "commons demo.products

const DAY_MS: Int = 86400000

fn boundedLet() -> Int {
	let dayMs = 86400000
	365 * dayMs
}

fn boundedChain(n: Int) -> Int {
	let left = n.mod(7)
	let twice = left + left
	twice * DAY_MS
}

fn boundedDuration() -> Duration {
	let shift = 8.hours
	shift * 5
}

fn boundedDivision(at: Instant) -> Int {
	at.toEpochMillis() / DAY_MS * DAY_MS
}

fn boundedLetDivision(a: Int) -> Int {
	let part = a / 1000
	part * -1000
}

fn boundedLambda(xs: List[Int]) -> List[Int] {
	let unit = 60
	xs.map((x) => x.mod(24) * unit)
}

fn listedTooLarge() -> Int {
	let big = 9007199254740991
	big * 2
}

fn listedParameter(dayMs: Int) -> Int {
	dayMs * 3
}

fn listedLambdaShadow(xs: List[Int]) -> List[Int] {
	let unit = 60
	xs.map((unit) => unit * 4)
}

fn listedInnerShadow(a: Int, big: Bool) -> Int {
	let unit = 60
	if big {
		let unit = a
		unit * 5
	} else {
		unit
	}
}

fn listedDivisor(a: Int, n: Int) -> Int {
	a / n * 6
}

fn listedNegativeDivisor(a: Int) -> Int {
	a / -10 * 7
}

fn listedZeroDivisor(a: Int) -> Int {
	a / 0 * 8
}

fn listedNegativeDividend(a: Int) -> Int {
	let part = a / 2
	part * 9
}
";
    let (ok, stdout, stderr) =
        Project::new("lets", source).check(&["--int-overflow", "--format", "short"]);
    assert!(ok, "{stderr}");
    let listed: Vec<&str> = stdout
        .lines()
        .map(|l| l.split_once("int-overflow: ").expect("a listed product").1)
        .collect();
    assert_eq!(
        listed,
        [
            "big * 2",
            "dayMs * 3",
            "unit * 4",
            "unit * 5",
            "a / n * 6",
            "a / -10 * 7",
            "a / 0 * 8",
            "part * 9",
        ],
        "{stdout}"
    );
}

#[test]
fn the_text_form_counts_them_and_says_how_to_bound_one() {
    let (ok, stdout, stderr) = Project::new("text", SOURCE).check(&["--int-overflow"]);
    assert!(ok, "{stderr}");
    assert!(
        stdout.starts_with("6 multiplications whose operands' types allow a result past "),
        "{stdout}"
    );
    assert!(stdout.contains("\nthis project\n"), "{stdout}");
    assert!(stdout.contains("InRange(0, 1000)"), "{stdout}");
}

#[test]
fn a_project_with_none_says_so() {
    let source = "commons demo.products\n\nfn next(n: Int) -> Int {\n\tn + 1\n}\n";
    let (ok, stdout, stderr) = Project::new("none", source).check(&["--int-overflow"]);
    assert!(ok, "{stderr}");
    assert!(stdout.starts_with("no multiplication"), "{stdout}");
}

#[test]
fn the_json_form_is_one_document() {
    let (ok, stdout, stderr) =
        Project::new("json", SOURCE).check(&["--int-overflow", "--format", "json"]);
    assert!(ok, "{stderr}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).expect("one JSON document");
    let rows = doc["int_overflow"].as_array().expect("a list");
    let sources: Vec<&str> = rows.iter().filter_map(|r| r["source"].as_str()).collect();
    assert_eq!(sources, LISTED, "{stdout}");
    assert_eq!(rows[0]["line"], body_line("listedPlain"), "{stdout}");
    assert_eq!(rows[0]["column"], 2, "{stdout}");
    assert!(rows[0]["package"].is_null(), "{stdout}");
}

/// Two listings, a rewrite and a listing, or a stream of diagnostics and a listing: refused.
#[test]
fn the_listing_conflicts_with_the_other_outputs_of_check() {
    let project = Project::new("conflicts", SOURCE);
    for flag in ["--fix", "--emit", "--each", "--unsafe-html"] {
        let (ok, _, stderr) = project.check(&["--int-overflow", flag]);
        assert!(!ok, "{flag} with --int-overflow is refused");
        assert!(stderr.contains("cannot be used with"), "{flag}: {stderr}");
    }
    let (ok, _, stderr) = project.check(&["--int-overflow", "--format", "ndjson"]);
    assert!(!ok, "ndjson is refused");
    assert!(stderr.contains("--int-overflow"), "{stderr}");
}

#[test]
fn a_plain_check_prints_no_listing() {
    let (ok, stdout, stderr) = Project::new("plain", SOURCE).check(&[]);
    assert!(ok, "{stderr}");
    assert!(!stdout.contains("a * b"), "{stdout}");
    assert!(!stderr.contains("a * b"), "{stderr}");
}

/// #5595: a failing check has not looked at every expression, so it prints no listing in any form:
/// an empty one would read as a clean answer.
#[test]
fn a_failing_check_prints_no_listing() {
    let project = Project::new(
        "failing",
        &format!("{SOURCE}\nfn bad() -> Int {{\n\t\"x\"\n}}\n"),
    );
    for flag in ["--int-overflow", "--unsafe-html"] {
        for form in ["rich", "short", "json"] {
            let (ok, stdout, stderr) = project.check(&[flag, "--format", form]);
            assert!(!ok, "{flag} {form}: the check fails");
            assert_eq!(stdout, "", "{flag} {form}");
            assert!(
                stderr.contains("mismatch") && stderr.contains(&format!("`{flag}` has no listing")),
                "{flag} {form}: {stderr}"
            );
        }
    }
}
