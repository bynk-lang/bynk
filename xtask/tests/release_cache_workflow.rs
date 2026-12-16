//! #5470: the Apple release binaries compiled all ~290 dependencies cold on every release, because
//! `Swatinem/rust-cache` saves under the tag ref and the next tag cannot read it. `release-cache.yml`
//! builds the same targets on `main` and saves the dependency cache a tag run can restore.
//!
//! That only works while the two workflows compute the SAME cache key and compile the same things.
//! rust-cache's key is `v0-rust-<shared-key>-<runner os>-<arch>-<hash of the rust version, the
//! CARGO*/RUST*/CC*/CFLAGS*/CXX*/CMAKE* environment and the manifests, lockfile and toolchain files>`;
//! its restore key is the same without the lockfile hash, so a Dependabot bump still restores the
//! previous entry. Each guard below pins one input of that key (or of the build the cache serves), so
//! an edit to one workflow that the other does not follow fails here, not as a silent cold build at
//! the next tag.

use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(rel: &str) -> String {
    let path = root().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"))
}

fn release() -> String {
    read(".github/workflows/release.yml")
}

fn warm() -> String {
    read(".github/workflows/release-cache.yml")
}

/// The body of top-level job `name`: from its `  name:` line to the next job.
fn job<'a>(yaml: &'a str, name: &str) -> &'a str {
    let head = format!("\n  {name}:\n");
    let start = yaml
        .find(&head)
        .unwrap_or_else(|| panic!("no job `{name}`"))
        + 1;
    let rest = &yaml[start + head.len() - 1..];
    let end = rest
        .lines()
        .position(|l| {
            l.starts_with("  ")
                && !l.starts_with("   ")
                && l.trim_end().ends_with(':')
                && !l.trim_start().starts_with('#')
        })
        .map_or(rest.len(), |n| {
            rest.lines().take(n).map(|l| l.len() + 1).sum()
        });
    &rest[..end]
}

/// The first line of `body` that contains `needle`, trimmed.
fn line<'a>(body: &'a str, needle: &str) -> &'a str {
    let l = body
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line containing `{needle}`"))
        .trim();
    // A step's first key carries the list dash (`- uses:`), another's does not (`- id:` before it).
    l.strip_prefix("- ").unwrap_or(l)
}

/// The `with:` lines of the first step that uses `action` (up to the next step).
fn with_of<'a>(body: &'a str, action: &str) -> Vec<&'a str> {
    let start = body
        .lines()
        .position(|l| l.contains(&format!("uses: {action}@")))
        .unwrap_or_else(|| panic!("no step using {action}"));
    body.lines()
        .skip(start + 1)
        .take_while(|l| !l.trim_start().starts_with("- "))
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

const APPLE: [&str; 2] = ["x86_64-apple-darwin", "aarch64-apple-darwin"];

#[test]
fn both_workflows_name_the_cache_the_same_way() {
    // The key is `<prefix>-<shared-key>-<os>-<arch>-<env hash>-<lock hash>`. Without a `shared-key`
    // rust-cache adds the JOB ID (`binaries` here, `warm` there), and the two never meet.
    let release = release();
    let release_with = with_of(job(&release, "binaries"), "Swatinem/rust-cache");
    let warm = warm();
    let warm_with = with_of(job(&warm, "warm"), "Swatinem/rust-cache");
    let want = "shared-key: release-${{ matrix.target }}";
    assert!(
        release_with.contains(&want),
        "`binaries` must pass `{want}`: {release_with:?}"
    );
    assert!(
        warm_with.contains(&want),
        "`warm` must pass `{want}`: {warm_with:?}"
    );
    for (who, with) in [("binaries", &release_with), ("warm", &warm_with)] {
        assert!(
            !with.iter().any(|l| l.starts_with("key:")
                || l.starts_with("prefix-key:")
                || l.starts_with("env-vars:")
                || l.starts_with("workspaces:")
                || l.starts_with("add-job-id-key")
                || l.starts_with("cache-targets")
                || l.starts_with("cache-all-crates")),
            "`{who}` passes an input that changes the key or what is cached: {with:?}"
        );
    }
}

#[test]
fn a_tag_run_restores_the_cache_but_never_saves_one() {
    // A cache is readable only from its own ref and `main`, so one saved under a tag is never read
    // again, and ~1 GB each against the repository's 10 GB cap would push `main`'s caches out.
    let release = release();
    let with = with_of(job(&release, "binaries"), "Swatinem/rust-cache");
    assert!(
        with.contains(&"save-if: false"),
        "`binaries` must not save: {with:?}"
    );
}

#[test]
fn the_toolchain_the_node_setup_and_the_pinned_actions_are_the_releases() {
    // The rust version is in the key (`rustc -vV`), and the action SHAs are what the pin tests keep
    // in step; a different toolchain or action here would mean a different key or build.
    let release = release();
    let release = job(&release, "binaries");
    let warm = warm();
    let warm = job(&warm, "warm");
    for needle in [
        "uses: dtolnay/rust-toolchain@",
        "uses: Swatinem/rust-cache@",
        "uses: actions/setup-node@",
        "uses: actions/checkout@",
    ] {
        assert_eq!(
            line(release, needle),
            line(warm, needle),
            "`{needle}` must be the same pin in both workflows"
        );
    }
    assert_eq!(
        with_of(release, "dtolnay/rust-toolchain"),
        with_of(warm, "dtolnay/rust-toolchain"),
        "the toolchain step installs the same targets"
    );
    assert_eq!(
        with_of(release, "actions/setup-node"),
        with_of(warm, "actions/setup-node"),
        "the same Node"
    );
}

#[test]
fn the_warm_build_is_the_releases_build() {
    // The cached fingerprints are those of THIS cargo invocation: same profile, `--locked`, target
    // and `-p` set (feature unification follows the package set).
    let release = release();
    let release = job(&release, "binaries");
    let warm = warm();
    let warm = job(&warm, "warm");
    for needle in [
        "cargo build --release --locked --target ${{ matrix.target }} -p bynk -p bynk-lsp",
        "node site/scripts/build-diagnostics-index.mjs",
        "node site/scripts/build-llms-full.mjs",
    ] {
        assert_eq!(
            line(release, needle),
            line(warm, needle),
            "`{needle}` must be the same in both workflows"
        );
    }
    // The book bundle comes first: `bynk/build.rs` embeds it.
    let at = |s: &str, n: &str| s.find(n).unwrap();
    assert!(
        at(warm, "build-diagnostics-index") < at(warm, "build-llms-full")
            && at(warm, "build-llms-full") < at(warm, "cargo build --release"),
        "the generated inputs come before the build"
    );
}

#[test]
fn both_apple_targets_run_on_the_same_runner_the_release_uses() {
    let release = release();
    let release = job(&release, "binaries");
    let warm = warm();
    let warm = job(&warm, "warm");
    assert_eq!(line(warm, "runs-on:"), "runs-on: macos-15-intel");
    for target in APPLE {
        assert!(warm.contains(target), "`warm` builds {target}");
        // In the release the same target is built on the same runner.
        let at = release
            .find(&format!("target: {target}"))
            .unwrap_or_else(|| panic!("`binaries` builds {target}"));
        let os = release[..at].lines().rev().find(|l| l.contains("- os:"));
        assert_eq!(os.map(str::trim), Some("- os: macos-15-intel"), "{target}");
    }
}

#[test]
fn no_build_variable_that_rust_cache_hashes_is_set_in_either() {
    // rust-cache hashes every CARGO*/RUST*/CC*/CFLAGS*/CXX*/CMAKE* variable into the key, so one set
    // in only one of the two builds is a different key and a cold build.
    let release = release();
    let warm = warm();
    for (who, text) in [
        ("release.yml's `binaries`", job(&release, "binaries")),
        ("release-cache.yml", warm.as_str()),
    ] {
        for l in text.lines() {
            let t = l.trim();
            let Some((key, _)) = t.split_once(':') else {
                continue;
            };
            let is_variable = !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
            let hashed = ["CARGO", "RUST", "CC", "CFLAGS", "CXX", "CMAKE"]
                .iter()
                .any(|p| key.starts_with(p));
            assert!(
                !(is_variable && hashed),
                "{who} sets `{key}`, which rust-cache hashes into the key: {t}"
            );
        }
    }
}

#[test]
fn the_warm_job_publishes_nothing_and_holds_no_secret() {
    let warm = warm();
    assert!(
        warm.contains("\npermissions:\n  contents: read\n"),
        "read-only token, for every job"
    );
    for bad in [
        "secrets.",
        "id-token",
        "contents: write",
        "actions: write",
        "gh release",
        "gh api",
        "cargo publish",
        "npm publish",
        "upload-artifact",
        "git push",
        "git tag",
        "gh workflow",
    ] {
        assert!(
            !warm.contains(bad),
            "release-cache.yml must not contain `{bad}`"
        );
    }
    assert!(
        warm.contains("persist-credentials: false"),
        "the checkout keeps no credentials"
    );
}

#[test]
fn it_runs_when_the_key_inputs_change_and_when_the_periodic_trigger_starts_it() {
    let warm = warm();
    let on = warm
        .split("\non:\n")
        .nth(1)
        .unwrap()
        .split("\n\n")
        .next()
        .unwrap();
    assert!(
        on.contains("push:") && on.contains("branches: [main]"),
        "{on}"
    );
    for path in [
        "Cargo.lock",
        "rust-toolchain.toml",
        ".github/workflows/release-cache.yml",
    ] {
        assert!(on.contains(path), "a change to {path} must start it: {on}");
    }
    // due.yml starts it weekly, through `workflow_dispatch` with the `via` input.
    assert!(
        on.contains("workflow_dispatch:") && on.contains("via:"),
        "{on}"
    );
    assert!(
        warm.contains("run-name: release cache${{ inputs.via == 'due' && ' (due.yml)' || '' }}"),
        "the run name echoes `via`"
    );
    assert!(
        !on.contains("schedule:"),
        "the dispatcher is the clock, not a bare cron"
    );
    assert!(!on.contains("pull_request"), "no pull request starts it");
    let due = read(".github/due.toml");
    assert!(
        due.contains("\"release-cache.yml\""),
        "listed in .github/due.toml"
    );
    let gates = read(".github/gates.toml");
    let gate = gates
        .split("[gate.\"release-cache\"]")
        .nth(1)
        .expect("a gate for it in .github/gates.toml");
    let gate = gate.split("\n[gate.").next().unwrap();
    assert!(gate.contains("cadence = \"weekly\""), "{gate}");
    assert!(gate.contains("alerts = \"ci-health\""), "{gate}");
    assert!(
        gate.contains(".github/workflows/release-cache.yml"),
        "{gate}"
    );
}

#[test]
fn a_hit_on_the_exact_key_skips_the_build_that_would_save_nothing() {
    // rust-cache saves only when the key is new. An exact hit means the entry is already there (and
    // the restore renewed its 7 days), so rebuilding the workspace for ~15 minutes would add nothing.
    let warm = warm();
    let warm = job(&warm, "warm");
    assert!(
        warm.contains("id: cache") && warm.contains("steps.cache.outputs.cache-hit != 'true'"),
        "the build is skipped on an exact hit"
    );
}
