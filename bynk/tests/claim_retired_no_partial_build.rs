//! The envelope-refinement track (S4): a project that still calls a retired claim-catalogue name
//! (`hasClaim`, `claimEquals`) must stop `bynk build`, `bynk test` and `bynk deploy --dry-run`
//! **before any output is written**.
//!
//! A refinement the checker refused must never become a Worker. Each command is run on a project
//! whose only fault is a retired call, and must exit non-zero, name `bynk.actor.claim_predicate_retired`,
//! and leave the project directory exactly as it was and the requested output directory uncreated.
//! The same project with the replacement spelling builds, so the refusal is the retired call and
//! not the setup.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const RETIRED: &str = "claimEquals(\"role\", \"admin\")";
const REPLACEMENT: &str = "claims.get(\"role\") == Some(\"admin\")";

fn bynk() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bynk"))
}

/// A throwaway project, with a suite so `bynk test` has something to run, whose `Admin` actor's
/// predicate is `predicate`.
fn project(name: &str, predicate: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "bynk-claim-retired-{name}-{}-{}",
        std::process::id(),
        predicate.len()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(
        root.join("bynk.toml"),
        "[project]\nname = \"retired\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\", \"tests\"]\n",
    )
    .unwrap();
    fs::write(
        root.join("src/api.bynk"),
        format!(
            "context api\n\ntype UserId = String where NonEmpty\n\nactor User {{ auth = Bearer(secret = \"AUTH_JWT_SECRET\"), identity = UserId }}\n\nactor Admin = User where {predicate}\n\nservice api from http {{\n  on GET(\"/admin\") () -> Effect[HttpResult[String]] by a: Admin {{ Ok(a.identity) }}\n}}\n"
        ),
    )
    .unwrap();
    fs::write(
        root.join("tests/system.bynk"),
        "suite api as system {\n  case \"an admin is answered\" {\n    let r <- api.GET(\"/admin\") by Admin(\"root\")\n    expect r == Ok(\"root\")\n  }\n}\n",
    )
    .unwrap();
    root
}

/// Every file under `dir`, with its bytes, so "left exactly as it was" is a comparison.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                out.insert(
                    p.strip_prefix(base).unwrap().to_path_buf(),
                    fs::read(&p).unwrap_or_default(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

struct Run {
    ok: bool,
    text: String,
}

fn run(args: &[&str], cwd: &Path) -> Run {
    let out = Command::new(bynk())
        .args(args)
        .current_dir(cwd)
        // Nothing here may reach Cloudflare: a refusal happens before any credential is read.
        .env_remove("CLOUDFLARE_API_TOKEN")
        .env_remove("CLOUDFLARE_ACCOUNT_ID")
        .output()
        .expect("run bynk");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Run {
        ok: out.status.success(),
        text,
    }
}

/// `args` on the retired project: refused, named, and nothing written.
fn refused(name: &str, args: &[&str], out_dir: &str) {
    let root = project(name, RETIRED);
    let before = snapshot(&root);
    let r = run(args, &root);
    assert!(
        !r.ok,
        "`bynk {}` must fail on a retired call:\n{}",
        args[0], r.text
    );
    assert!(
        r.text.contains("bynk.actor.claim_predicate_retired"),
        "`bynk {}` must name the retired error:\n{}",
        args[0],
        r.text
    );
    assert!(
        !root.join(out_dir).exists(),
        "`bynk {}` wrote `{out_dir}` before refusing",
        args[0]
    );
    assert!(
        !root.join("workers").exists() && !root.join("bynk.deploy.lock").exists(),
        "`bynk {}` wrote deploy output before refusing",
        args[0]
    );
    assert_eq!(
        snapshot(&root),
        before,
        "`bynk {}` changed the project before refusing",
        args[0]
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn build_refuses_a_retired_call_before_writing_anything() {
    refused("build", &["build", ".", "--out", "out"], "out");
}

#[test]
fn test_refuses_a_retired_call_before_writing_anything() {
    refused("test", &["test", ".", "--output", "out"], "out");
}

#[test]
fn deploy_dry_run_refuses_a_retired_call_before_writing_anything() {
    refused("deploy", &["deploy", ".", "--dry-run"], "out");
}

/// The control: the same project with the replacement spelling is not refused for the retired code,
/// so the three refusals above are the retired call and not the project's setup.
#[test]
fn the_replacement_spelling_is_not_refused() {
    let root = project("control", REPLACEMENT);
    let r = run(&["build", ".", "--out", "out"], &root);
    assert!(
        !r.text.contains("bynk.actor.claim_predicate_retired"),
        "the replacement is not retired:\n{}",
        r.text
    );
    assert!(r.ok, "the replacement spelling builds:\n{}", r.text);
    let _ = fs::remove_dir_all(&root);
}
