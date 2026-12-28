//! `bynk forecast` (#5683): what a project costs on Cloudflare in a month.
//!
//! Runs the command on the rate-limiter example, beside the `forecast.toml` the reference page
//! shows, with a price table of its own. The two reports are pinned as goldens
//! (`BYNK_BLESS=1 cargo test -p bynk --test forecast` re-blesses them). The calculation's own
//! cases are `bynk-ide`'s tests.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    manifest_dir().join("tests/fixtures/forecast").join(name)
}

/// The rate-limiter example, copied so the command can write beside it.
fn project(name: &str) -> PathBuf {
    let from = manifest_dir().join("../examples/rate-limiter");
    let to = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forecast-{name}"));
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(to.join("src")).unwrap();
    std::fs::copy(from.join("bynk.toml"), to.join("bynk.toml")).unwrap();
    for file in std::fs::read_dir(from.join("src")).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), to.join("src").join(file.file_name())).unwrap();
    }
    to
}

fn filled_in(name: &str) -> PathBuf {
    let project = project(name);
    std::fs::copy(fixture("forecast.toml"), project.join("forecast.toml")).unwrap();
    project
}

/// `bynk forecast <project> <args>`: (success, stdout, stderr).
fn forecast(project: &Path, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .arg("forecast")
        .arg(project)
        .args(args)
        .output()
        .expect("run bynk");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn priced<'a>(prices: &'a str, more: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["--prices", prices];
    args.extend_from_slice(more);
    args
}

fn golden(name: &str, actual: &str) {
    let path = manifest_dir().join("tests/golden").join(name);
    if std::env::var_os("BYNK_BLESS").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!("missing golden {name}; regenerate with BYNK_BLESS=1 cargo test -p bynk")
    });
    assert_eq!(expected.replace("\r\n", "\n"), actual, "golden {name}");
}

#[test]
fn the_report_and_a_scenarios_match_their_goldens() {
    let project = filled_in("report");
    let prices = fixture("prices.toml");
    let prices = prices.to_str().unwrap();
    for (args, name) in [
        (vec![], "forecast-rate-limiter.txt"),
        (
            vec!["--scenario", "launch"],
            "forecast-rate-limiter-launch.txt",
        ),
    ] {
        let (ok, stdout, stderr) = forecast(&project, &priced(prices, &args));
        assert!(ok, "{stderr}");
        golden(name, &stdout);
    }
    let (ok, _, stderr) = forecast(&project, &["--scenario", "lunch"]);
    assert!(!ok);
    assert!(
        stderr.contains("no scenario `lunch`: the file has launch"),
        "{stderr}"
    );
}

#[test]
fn json_holds_the_model_and_the_values_behind_the_result() {
    let project = filled_in("json");
    let prices = fixture("prices.toml");
    let args = priced(prices.to_str().unwrap(), &["--format", "json"]);
    let (ok, stdout, stderr) = forecast(&project, &args);
    assert!(ok, "{stderr}");
    let doc: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(doc["currency"], "USD");
    assert_eq!(doc["forecast"]["total"]["high"], 5.75);
    assert_eq!(doc["model"]["entries"][0]["key"], "GET /check/:client");
    assert_eq!(doc["assumptions"]["usage"]["clients"], 1000.0);
    assert_eq!(doc["prices"]["checked"], "2026-12-27");
}

#[test]
fn init_writes_a_file_to_fill_in_and_never_replaces_one() {
    let project = project("init");
    let (ok, _, stderr) = forecast(&project, &[]);
    assert!(!ok);
    assert!(stderr.contains("bynk forecast --init"), "{stderr}");

    let (ok, stdout, stderr) = forecast(&project, &["--init"]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("Fill in the values"), "{stdout}");
    let file = project.join("forecast.toml");
    let written = std::fs::read_to_string(&file).unwrap();
    assert!(
        written.contains("[routes.\"GET /check/:client\"]\n# per_month ="),
        "{written}"
    );

    // As written it runs, and names each value it still needs.
    let (ok, stdout, stderr) = forecast(&project, &[]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("a month: at least $5.00"), "{stdout}");
    assert!(
        stdout.contains("[routes.\"GET /check/:client\"] per_month"),
        "{stdout}"
    );

    std::fs::write(&file, "# mine\n").unwrap();
    let (ok, _, stderr) = forecast(&project, &["--init"]);
    assert!(!ok);
    assert!(stderr.contains("already there"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "# mine\n");
}

#[test]
fn a_mistake_in_the_file_or_an_old_price_table_is_reported() {
    let project = filled_in("mistakes");
    let file = project.join("forecast.toml");
    let prices = project.join("old.toml");
    let shown = std::fs::read_to_string(fixture("prices.toml")).unwrap();
    std::fs::write(&prices, shown.replace("2026-12-27", "2020-01-01")).unwrap();
    let old = priced(prices.to_str().unwrap(), &[]);
    let (ok, _, stderr) = forecast(&project, &old);
    assert!(ok, "{stderr}");
    assert!(stderr.contains("these prices were read"), "{stderr}");

    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str("\n[routes.\"GET /gone\"]\nper_month = 5\n");
    std::fs::write(&file, &text).unwrap();
    let (ok, _, stderr) = forecast(&project, &[]);
    assert!(ok, "{stderr}");
    assert!(stderr.contains("`routes.\"GET /gone\"`"), "{stderr}");

    std::fs::write(&file, text.replace("clients * 30", "client * 30")).unwrap();
    let (ok, stdout, stderr) = forecast(&project, &[]);
    assert!(!ok, "{stdout}");
    assert!(stderr.contains("`client`"), "{stderr}");
}

#[test]
fn the_report_says_which_routes_have_no_request_charge() {
    let project = filled_in("bound");
    let file = project.join("forecast.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let route = "[routes.\"GET /check/:client\"]";
    let own = text.replace(route, &format!("{route}\nservice_binding = true"));
    std::fs::write(&file, own).unwrap();
    let (ok, stdout, stderr) = forecast(&project, &[]);
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains("no request charge (service binding): GET /check/:client"),
        "{stdout}"
    );
    assert!(!stdout.contains("Worker requests"), "{stdout}");
}
