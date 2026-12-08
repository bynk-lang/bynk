//! #5210: `bynk lock forget-split`'s command line, over the real binary: the Worker is required,
//! a Worker with no recorded split is refused before the account is read, and missing credentials
//! are the structured `bynk.cloudflare.credentials_missing` error under `--format json`.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn project(name: &str, split: bool) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("forget_split_cli")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"plain\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
    )
    .unwrap();
    let mut lock = String::from(
        "version = 1\n\n[environments.default.workers.shop-orders]\ndeployed = true\ncontexts = [\"shop.orders\"]\nscript = \"shop-orders\"\n",
    );
    if split {
        lock.push_str(
            "\n[environments.default.splits.shop-orders]\nstable = \"v1\"\ncandidate = \"v2\"\npercentage = 10\n",
        );
    }
    std::fs::write(dir.join("bynk.deploy.lock"), lock).unwrap();
    dir
}

fn forget(dir: &PathBuf, token: bool, account: bool, extra: &[&str]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bynk"));
    cmd.args(["lock", "forget-split", "--path"])
        .arg(dir)
        .args(extra)
        .env_remove("CLOUDFLARE_API_TOKEN")
        .env_remove("CLOUDFLARE_ACCOUNT_ID");
    if token {
        cmd.env("CLOUDFLARE_API_TOKEN", "not-a-real-token");
    }
    if account {
        cmd.env("CLOUDFLARE_ACCOUNT_ID", "not-a-real-account");
    }
    cmd.output().expect("runs bynk")
}

#[test]
fn a_worker_must_be_named() {
    let dir = project("unnamed", true);
    let out = forget(&dir, false, false, &["--dry-run"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--worker"), "{stderr}");
}

#[test]
fn a_worker_with_no_recorded_split_is_refused_before_the_account_is_read() {
    let dir = project("none", false);
    let out = forget(
        &dir,
        false,
        false,
        &["--worker", "shop-orders", "--dry-run"],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("records no split for `shop-orders`"),
        "{stderr}"
    );
    assert!(
        !stderr.contains("CLOUDFLARE_API_TOKEN"),
        "no credentials asked: {stderr}"
    );
}

#[test]
fn a_worker_the_ledger_does_not_record_is_refused() {
    let dir = project("unknown", true);
    let out = forget(&dir, false, false, &["--worker", "shop-web", "--dry-run"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("`shop-web` is not recorded as deployed"),
        "{stderr}"
    );
}

#[test]
fn missing_credentials_are_a_structured_error_under_json_and_the_ledger_is_untouched() {
    let dir = project("credentials", true);
    let before = std::fs::read_to_string(dir.join("bynk.deploy.lock")).unwrap();
    let out = forget(
        &dir,
        false,
        false,
        &["--worker", "shop-orders", "--format", "json", "--yes"],
    );
    assert!(!out.status.success());
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not JSON ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    });
    assert_eq!(doc["error"]["code"], "bynk.cloudflare.credentials_missing");
    assert_eq!(
        doc["error"]["missing"],
        serde_json::json!(["CLOUDFLARE_API_TOKEN", "CLOUDFLARE_ACCOUNT_ID"])
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("bynk.deploy.lock")).unwrap(),
        before
    );
}

/// A refusal under `--format json` is a document on stdout with `ok: false` and the reason, so a
/// script that parses the output gets something to parse; the `bynk: error:` line stays on stderr.
#[test]
fn a_refusal_under_json_is_a_document_with_ok_false() {
    let dir = project("json_refusal", false);
    let out = forget(
        &dir,
        false,
        false,
        &["--worker", "shop-orders", "--format", "json", "--dry-run"],
    );
    assert!(!out.status.success());
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not JSON ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    });
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["environment"], "default");
    assert_eq!(doc["worker"], "shop-orders");
    assert_eq!(doc["dry_run"], true);
    assert!(
        doc["refusal"]
            .as_str()
            .unwrap()
            .contains("records no split for `shop-orders`"),
        "{doc}"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("bynk: error:"), "{stderr}");
}
