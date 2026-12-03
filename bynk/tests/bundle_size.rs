//! Worker bundle sizes in `bynk build --format json` and `bynk deploy --plan --format json`,
//! measured through a stand-in `wrangler` that bundles nothing and talks to no account.

#![cfg(unix)]

#[path = "support/stand_in.rs"]
mod stand_in;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("bundle_size")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

/// A `wrangler` that answers `--version` and, for `deploy --dry-run --outdir D --metafile M`,
/// writes a 3000-byte `index.js`, a 500-byte `data.wasm` and a 2000-byte source map to `D` and a metafile naming six
/// inputs to `M`, recording each call in `calls`. With `fail` it exits 1 saying why instead.
fn stub_wrangler(root: &Path, fail: bool) -> PathBuf {
    let bin = root.join("stubbin");
    std::fs::create_dir_all(&bin).unwrap();
    let calls = bin.join("calls");
    let body = if fail {
        "echo 'bundling failed: no entry point' >&2; exit 1".to_string()
    } else {
        r#"head -c 3000 /dev/zero | tr '\0' 'a' > "$outdir/index.js"
head -c 500 /dev/zero | tr '\0' 'b' > "$outdir/data.wasm"
head -c 2000 /dev/zero | tr '\0' 'm' > "$outdir/index.js.map"
cat > "$meta" <<'META'
{"outputs":{"index.js":{"inputs":{"src/a.js":{"bytesInOutput":900},"src/b.js":{"bytesInOutput":800},"src/c.js":{"bytesInOutput":700},"src/d.js":{"bytesInOutput":600},"src/e.js":{"bytesInOutput":500},"src/f.js":{"bytesInOutput":10}}}}}
META"#
            .to_string()
    };
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "4.0.0"; exit 0; fi
echo "$@" >> "{calls}"
outdir=""; meta=""
while [ $# -gt 0 ]; do
  case "$1" in
    --outdir) outdir="$2"; shift ;;
    --metafile) meta="$2"; shift ;;
  esac
  shift
done
{body}
"#,
        calls = calls.display()
    );
    stand_in::write_executable(&bin.join("wrangler"), &script);
    bin
}

fn calls(bin: &Path) -> String {
    std::fs::read_to_string(bin.join("calls")).unwrap_or_default()
}

fn project(name: &str, group: bool) -> PathBuf {
    let dir = scratch(name);
    let groups = if group {
        "\n[deploy.workers.core]\ncontexts = [\"shop.orders\", \"shop.pricing\"]\n"
    } else {
        ""
    };
    write(
        &dir.join("bynk.toml"),
        &format!(
            "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n{groups}"
        ),
    );
    for ctx in ["orders", "pricing"] {
        write(
            &dir.join(format!("src/shop/{ctx}.bynk")),
            &format!(
                "context shop.{ctx}\n\nservice ping_{ctx} {{\n\ton call() -> Effect[Int] by Caller {{\n\t\t1\n\t}}\n}}\n"
            ),
        );
    }
    dir
}

fn bynk(dir: &Path, bin: &Path, args: &[&str]) -> Output {
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    Command::new(env!("CARGO_BIN_EXE_bynk"))
        .args(args)
        .arg(dir)
        .env("PATH", path)
        .env("BYNK_NO_INSTALL", "1")
        .env_remove("CLOUDFLARE_API_TOKEN")
        .env_remove("CLOUDFLARE_ACCOUNT_ID")
        .output()
        .expect("runs bynk")
}

fn json(o: &Output) -> Value {
    let text = String::from_utf8_lossy(&o.stdout);
    serde_json::from_str(&text).unwrap_or_else(|e| {
        panic!(
            "stdout is not one JSON document ({e}):\n{text}\n--- stderr ---\n{}",
            String::from_utf8_lossy(&o.stderr)
        )
    })
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn expect_size(size: &Value) {
    assert_eq!(size["raw_bytes"], 3500, "{size}");
    let gzip = size["gzip_bytes"].as_u64().expect("gzip_bytes");
    assert!(
        gzip > 18 && gzip < 3500,
        "repetitive bytes compress, and the framing is counted: {gzip}"
    );
    let modules = size["largest_modules"].as_array().expect("modules");
    let names: Vec<_> = modules
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["src/a.js", "src/b.js", "src/c.js", "src/d.js", "src/e.js"]
    );
    assert_eq!(modules[0]["bytes"], 900);
    assert!(
        size.get("limit_bytes").is_none(),
        "no limit is claimed: {size}"
    );
}

#[test]
fn a_workers_build_reports_each_workers_size() {
    let root = scratch("build-workers");
    let bin = stub_wrangler(&root, false);
    let dir = project("build-workers-app", false);
    let out = bynk(
        &dir,
        &bin,
        &["build", "--target", "workers", "--format", "json"],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let doc = json(&out);
    assert_eq!(doc["target"], "workers");
    let workers = doc["workers"].as_array().expect("workers");
    assert_eq!(workers.len(), 2, "{doc}");
    for w in workers {
        expect_size(&w["size"]);
    }
    let calls = calls(&bin);
    assert!(
        calls.contains("deploy --dry-run") || calls.contains("--dry-run"),
        "{calls}"
    );
}

#[test]
fn a_bundle_build_reports_no_workers() {
    let root = scratch("build-bundle");
    let bin = stub_wrangler(&root, false);
    let dir = project("build-bundle-app", false);
    let out = bynk(&dir, &bin, &["build", "--format", "json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let doc = json(&out);
    assert_eq!(doc["target"], "bundle");
    assert_eq!(doc["workers"], serde_json::json!([]));
    assert_eq!(calls(&bin), "", "nothing is bundled for a single bundle");
}

#[test]
fn a_target_in_the_manifest_is_resolved_like_the_build_resolves_it() {
    let root = scratch("build-manifest-target");
    let bin = stub_wrangler(&root, false);
    let dir = project("build-manifest-target-app", false);
    let manifest = std::fs::read_to_string(dir.join("bynk.toml")).unwrap();
    // The report follows what the build resolved from `[build]`, not a second reading of it.
    write(
        &dir.join("bynk.toml"),
        &format!("{manifest}\n[build]\ntarget = \"workers\"\nout = \"dist\"\n"),
    );
    let out = bynk(&dir, &bin, &["build", "--format", "json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let doc = json(&out);
    assert_eq!(doc["target"], "workers", "{doc}");
    assert!(doc["out"].as_str().unwrap().ends_with("dist"), "{doc}");
    assert_eq!(doc["workers"].as_array().unwrap().len(), 2, "{doc}");
}

#[test]
fn a_bundle_wrangler_cannot_make_has_no_size_and_a_warning() {
    let root = scratch("build-failing");
    let bin = stub_wrangler(&root, true);
    let dir = project("build-failing-app", false);
    let out = bynk(
        &dir,
        &bin,
        &["build", "--target", "workers", "--format", "json"],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let doc = json(&out);
    for w in doc["workers"].as_array().unwrap() {
        assert!(w.get("size").is_none(), "no zero-byte measurement: {w}");
    }
    let err = stderr(&out);
    assert!(
        err.contains("no bundle size for Worker") && err.contains("bundling failed"),
        "{err}"
    );
}

#[test]
fn a_json_plan_carries_each_contexts_size() {
    let root = scratch("plan-json");
    let bin = stub_wrangler(&root, false);
    let dir = project("plan-json-app", false);
    let out = bynk(&dir, &bin, &["deploy", "--plan", "--format", "json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let doc = json(&out);
    let contexts = doc["contexts"].as_array().expect("contexts");
    assert_eq!(contexts.len(), 2, "{doc}");
    for c in contexts {
        expect_size(&c["size"]);
    }
}

#[test]
fn grouped_contexts_share_the_one_workers_size() {
    let root = scratch("plan-group");
    let bin = stub_wrangler(&root, false);
    let dir = project("plan-group-app", true);
    let out = bynk(&dir, &bin, &["deploy", "--plan", "--format", "json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let doc = json(&out);
    let contexts = doc["contexts"].as_array().expect("contexts");
    assert!(!contexts.is_empty(), "{doc}");
    for c in contexts {
        expect_size(&c["size"]);
    }
    assert_eq!(
        calls(&bin).lines().count(),
        1,
        "one Worker is bundled once: {}",
        calls(&bin)
    );
}

#[test]
fn a_human_plan_bundles_nothing() {
    let root = scratch("plan-human");
    let bin = stub_wrangler(&root, false);
    let dir = project("plan-human-app", false);
    let out = bynk(&dir, &bin, &["deploy", "--plan"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(calls(&bin), "", "only a JSON plan reports sizes");
}

#[test]
fn a_json_plan_omits_the_size_of_a_worker_that_would_not_bundle() {
    let root = scratch("plan-failing");
    let bin = stub_wrangler(&root, true);
    let dir = project("plan-failing-app", false);
    let out = bynk(&dir, &bin, &["deploy", "--plan", "--format", "json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let doc = json(&out);
    for c in doc["contexts"].as_array().unwrap() {
        assert!(c.get("size").is_none(), "{c}");
    }
    assert!(
        stderr(&out).contains("no bundle size for Worker"),
        "{}",
        stderr(&out)
    );
}

// ---- What `limit_bytes` means (#4966) ----------------------------------------------------------
//
// `limit_bytes` is reserved: nothing sets it, so no `size` carries one (`expect_size` checks the
// build and the plan documents). These tests pin what the reference says about the sizes beside it.

#[test]
fn raw_bytes_is_the_uncompressed_bundle_and_leaves_out_source_maps() {
    // The stand-in writes a 2000-byte `index.js.map` next to 3500 bytes of bundle. The reference says
    // `raw_bytes` leaves out source maps and the metafile, and is the uncompressed size, which
    // Cloudflare limits (it has no compressed limit); `gzip_bytes` is for reference only.
    let root = scratch("raw-bytes-meaning");
    let bin = stub_wrangler(&root, false);
    let dir = project("raw-bytes-meaning-app", false);
    let out = bynk(
        &dir,
        &bin,
        &["build", "--target", "workers", "--format", "json"],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let doc = json(&out);
    let size = &doc["workers"][0]["size"];
    assert_eq!(
        size["raw_bytes"], 3500,
        "source maps are not counted: {size}"
    );
    assert!(
        size["gzip_bytes"].as_u64().unwrap() < size["raw_bytes"].as_u64().unwrap(),
        "gzip_bytes is the smaller, compressed figure: {size}"
    );
}

#[test]
fn a_size_serialises_limit_bytes_only_when_one_is_set() {
    // The shape a consumer can rely on: an absent `limit_bytes` is "no limit claimed"; a set one is a
    // plain byte count beside `raw_bytes`.
    let mut size = bynk::bundle_size::BundleSize {
        raw_bytes: 3500,
        gzip_bytes: 400,
        ..Default::default()
    };
    let none = serde_json::to_value(&size).unwrap();
    assert!(none.get("limit_bytes").is_none(), "{none}");
    size.limit_bytes = Some(67_108_864);
    let some = serde_json::to_value(&size).unwrap();
    assert_eq!(some["limit_bytes"], 67_108_864, "{some}");
    assert_eq!(some["raw_bytes"], 3500, "{some}");
}

#[test]
fn the_reference_says_what_limit_bytes_measures() {
    // The CLI reference documents `limit_bytes` (#4966): never set today, absent is not "no limit
    // applies", Cloudflare's limit is on the uncompressed size so a check compares `raw_bytes`.
    let doc = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../site/src/content/docs/reference/tooling/bynk-cli.md"),
    )
    .expect("read bynk-cli.md");
    let start = doc
        .find("**`limit_bytes`.**")
        .expect("a `limit_bytes` paragraph");
    let para = doc[start..].split("\n\n").next().unwrap();
    for phrase in [
        "no release sets it",
        "\"no limit is claimed\"",
        "**uncompressed**",
        "compares `raw_bytes`, never `gzip_bytes`",
        "64 MiB",
    ] {
        assert!(
            para.contains(phrase),
            "the `limit_bytes` paragraph lost {phrase:?}:\n{para}"
        );
    }
}
