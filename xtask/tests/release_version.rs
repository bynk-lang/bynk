//! #5346: the release tooling copes with a release candidate (`1.0.0-rc.N`).
//!
//! The shell logic lives in `scripts/ci/release-version.sh` and the `run:` blocks of
//! `.github/workflows/release.yml`; nothing here deploys, tags or publishes. The workflow's own
//! `run:` blocks are cut out of the YAML and run against scratch trees (with `npm` stubbed), so what
//! is tested is the text the runner would execute:
//!
//! - the script's parsing, page stem, npm dist-tag and pre-release flag, and that its page stem is
//!   `xtask::release_pages::release_stem`;
//! - `verify` compares the WHOLE tag with the manifest version, and wants a candidate's own page;
//! - `publish-npm` adds `--tag next` for a pre-release and only then;
//! - the GitHub release is marked a pre-release for a tagged candidate;
//! - `scripts/bump-version.sh` takes `X.Y.Z-rc.N`, writes it into the manifests, keeps the Book's
//!   banners at MAJOR.MINOR with ", release candidate", and refuses anything else.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use xtask::release_pages::release_stem;
use xtask::stamp::Version;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(rel: &str) -> String {
    fs::read_to_string(repo().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

fn have_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    assert!(ok || !cfg!(target_os = "linux"), "node is required");
    ok
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        // A counter as well as the pid: the tests run in parallel and one tag is used many times.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "bynk-release-version-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
    }
    /// An executable stub on a `bin` directory of its own.
    fn stub(&self, name: &str, body: &str) {
        let path = self.0.join("bin").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    /// The real helper, at the path the workflow calls it by.
    fn with_helper(&self) {
        let src = repo().join("scripts/ci/release-version.sh");
        self.write(
            "scripts/ci/release-version.sh",
            &fs::read_to_string(src).unwrap(),
        );
        fs::set_permissions(
            self.0.join("scripts/ci/release-version.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `release-version.sh <args>`: `(succeeded, stdout, stderr)`.
fn helper(args: &[&str]) -> (bool, String, String) {
    let o = Command::new("bash")
        .arg(repo().join("scripts/ci/release-version.sh"))
        .args(args)
        .output()
        .unwrap();
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stdout).trim().to_string(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn out(args: &[&str]) -> String {
    let (ok, stdout, stderr) = helper(args);
    assert!(ok, "{args:?} failed: {stderr}");
    stdout
}

#[test]
fn the_helper_accepts_a_release_and_a_candidate_and_nothing_else() {
    for good in ["0.923.1", "1.0.0", "1.0.0-rc.1", "1.0.0-rc.12"] {
        assert!(helper(&["valid", good]).0, "{good}");
    }
    for bad in [
        "1.0",
        "v1.0.0",
        "1.0.0-rc",
        "1.0.0-rc1",
        "1.0.0-rc.0",
        "1.0.0-rc.01",
        "1.0.0-beta.1",
        "1.0.0-rc.1+build",
        "1.0.0-rc.1-x",
        "",
    ] {
        assert!(!helper(&["valid", bad]).0, "{bad:?} should be refused");
    }
    assert!(!helper(&["page-stem", "1.0.0-rc1"]).0);
    assert!(!helper(&["bogus"]).0);
}

/// A development version is for `bump-version.sh` alone: nothing that releases takes one, and a tag
/// that names one is refused even though the manifest agrees with it.
#[test]
fn the_helper_never_lets_a_development_version_be_released() {
    for dev in ["1.1.0-dev", "1.0.0-rc.27.dev"] {
        assert!(helper(&["valid-or-dev", dev]).0, "{dev}");
        assert!(!helper(&["valid", dev]).0, "{dev}");
        assert!(!helper(&["check-tag", &format!("v{dev}"), dev]).0, "{dev}");
        for command in ["banner", "page-stem", "npm-tag-args", "prerelease-flag"] {
            assert!(!helper(&[command, dev]).0, "{command} {dev}");
        }
    }
    for release in ["1.0.0", "1.0.0-rc.27"] {
        assert!(helper(&["valid-or-dev", release]).0, "{release}");
    }
    for bad in [
        "1.1-dev",
        "1.0.0-dev.1",
        "1.0.0-rc.dev",
        "1.0.0-rc.0.dev",
        "dev",
        "",
    ] {
        assert!(!helper(&["valid-or-dev", bad]).0, "{bad:?}");
    }
}

#[test]
fn the_helper_derives_the_pre_release_facts_the_workflow_needs() {
    assert_eq!(out(&["major-minor", "1.0.0-rc.3"]), "1.0");
    assert_eq!(out(&["major-minor", "0.936.2"]), "0.936");
    assert_eq!(out(&["banner", "1.0.0-rc.3"]), "1.0, release candidate");
    assert_eq!(out(&["banner", "1.0.0"]), "1.0");
    assert_eq!(out(&["npm-tag-args", "1.0.0-rc.1"]), "--tag next");
    assert_eq!(out(&["npm-tag-args", "1.0.0"]), "");
    assert_eq!(out(&["prerelease-flag", "1.0.0-rc.1"]), "true");
    assert_eq!(out(&["prerelease-flag", "0.923.1"]), "false");
    assert!(helper(&["is-prerelease", "v1.0.0-rc.1"]).0);
    assert!(!helper(&["is-prerelease", "v1.0.0"]).0);
}

#[test]
fn the_tag_must_equal_the_manifest_version_suffix_and_all() {
    for (tag, ver, ok) in [
        ("v0.923.1", "0.923.1", true),
        ("v1.0.0", "1.0.0", true),
        ("v1.0.0-rc.1", "1.0.0-rc.1", true),
        ("v1.0.0-rc.1", "1.0.0", false),
        ("v1.0.0", "1.0.0-rc.1", false),
        ("v1.0.0-rc.2", "1.0.0-rc.1", false),
        ("v1.0.0-rc1", "1.0.0", false),
        ("1.0.0", "1.0.0", false),
    ] {
        assert_eq!(helper(&["check-tag", tag, ver]).0, ok, "{tag} vs {ver}");
    }
}

/// The page stem is derived twice, in Rust for the cut and in shell for the workflow; they agree.
#[test]
fn the_workflows_page_stem_is_release_stem() {
    for ver in [
        "0.1.0",
        "0.639.1",
        "0.936.2",
        "1.0.0-rc.1",
        "1.0.0-rc.12",
        "1.0.0",
        "1.2.3-rc.4",
    ] {
        let stem = release_stem(Version::parse(ver).unwrap());
        assert_eq!(out(&["page-stem", ver]), stem, "{ver}");
    }
    assert_eq!(out(&["page-stem", "1.0.0-rc.1"]), "v1-0-0-rc-1");
    assert_eq!(out(&["page-stem", "1.0.0"]), "v1-0-0");
}

/// The text of a step's `run: |` block in `release.yml`, found by the step's name (`- name: …`).
fn run_block(step: &str) -> String {
    let yaml = read(".github/workflows/release.yml");
    let lines: Vec<&str> = yaml.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.trim_start().strip_prefix("- name: ") == Some(step))
        .unwrap_or_else(|| panic!("no step named {step:?}"));
    let run = lines[at..]
        .iter()
        .position(|l| l.trim() == "run: |")
        .unwrap_or_else(|| panic!("step {step:?} has no `run: |`"))
        + at;
    let indent = lines[run].len() - lines[run].trim_start().len();
    let mut body = Vec::new();
    for line in &lines[run + 1..] {
        let lead = line.len() - line.trim_start().len();
        if !line.trim().is_empty() && lead <= indent {
            break;
        }
        body.push(line.get(indent + 2..).unwrap_or(""));
    }
    body.join("\n") + "\n"
}

fn bash(root: &Path, script: &str, env: &[(&str, &str)], bin: Option<&Path>) -> Output {
    let mut cmd = Command::new("bash");
    cmd.arg("-c").arg(script).current_dir(root);
    for (k, v) in env {
        cmd.env(k, v);
    }
    if let Some(bin) = bin {
        let path = std::env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{}:{path}", bin.display()));
    }
    cmd.output().unwrap()
}

fn verify_tree(ver: &str) -> Scratch {
    let s = Scratch::new("verify");
    s.with_helper();
    s.write(
        "Cargo.toml",
        &format!("[workspace.package]\nversion = \"{ver}\"\n"),
    );
    s.write(
        "tree-sitter-bynk/package.json",
        &format!("{{ \"name\": \"tree-sitter-bynk\", \"version\": \"{ver}\" }}\n"),
    );
    s
}

fn verify(manifest: &str, ref_type: &str, ref_name: &str) -> Output {
    let s = verify_tree(manifest);
    bash(
        &s.0,
        &run_block("Check tag/version match"),
        &[("GITHUB_REF_TYPE", ref_type), ("GITHUB_REF_NAME", ref_name)],
        None,
    )
}

#[test]
fn verify_compares_the_whole_tag_with_the_manifest() {
    if !have_node() {
        return;
    }
    for (tag, manifest, ok) in [
        ("v0.923.1", "0.923.1", true),
        ("v1.0.0", "1.0.0", true),
        ("v1.0.0-rc.1", "1.0.0-rc.1", true),
        ("v1.0.0-rc.2", "1.0.0-rc.2", true),
        // The old check dropped the suffix, so each of these used to pass.
        ("v1.0.0-rc.1", "1.0.0", false),
        ("v1.0.0", "1.0.0-rc.1", false),
        ("v1.0.0-rc.2", "1.0.0-rc.1", false),
        ("v1.0.0-rc1", "1.0.0", false),
        ("v0.923.2", "0.923.1", false),
    ] {
        let o = verify(manifest, "tag", tag);
        assert_eq!(
            o.status.success(),
            ok,
            "tag {tag}, manifest {manifest}: {}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
    }
    // A manifest that is neither a release nor a candidate is refused, tag or not.
    assert!(
        !verify("1.0.0-beta.1", "tag", "v1.0.0-beta.1")
            .status
            .success()
    );
    // A manual dispatch has no tag to compare, and still publishes the manifest version.
    assert!(verify("1.0.0-rc.1", "branch", "main").status.success());
}

#[test]
fn verify_wants_the_candidates_own_page() {
    let step = "The release has its page in the Book";
    let run = |ver: &str, pages: &[&str]| {
        let s = verify_tree(ver);
        for page in pages {
            s.write(
                &format!("site/src/content/docs/reference/releases/{page}.md"),
                "x",
            );
        }
        bash(&s.0, &run_block(step), &[], None)
    };
    assert!(run("1.0.0-rc.1", &["v1-0-0-rc-1"]).status.success());
    assert!(run("1.0.0", &["v1-0-0"]).status.success());
    assert!(run("0.923.1", &["v0-923-1"]).status.success());
    // The release's page is not the candidate's, and the candidate's is not the release's.
    assert!(!run("1.0.0-rc.1", &["v1-0-0"]).status.success());
    assert!(!run("1.0.0", &["v1-0-0-rc-1"]).status.success());
    assert!(!run("1.0.0-rc.2", &["v1-0-0-rc-1"]).status.success());
    // Missing page: the message names the file to cut.
    let o = run("1.0.0-rc.1", &[]);
    assert!(String::from_utf8_lossy(&o.stdout).contains("v1-0-0-rc-1.md is missing"));
}

#[test]
fn npm_publishes_a_pre_release_under_next_and_a_release_under_the_default_tag() {
    for (ver, args) in [
        ("1.0.0-rc.1", Some("--tag next")),
        ("1.0.0", None),
        ("0.923.1", None),
    ] {
        let s = Scratch::new("npm");
        s.with_helper();
        s.write(
            "tree-sitter-bynk/package.json",
            &format!("{{ \"name\": \"tree-sitter-bynk\", \"version\": \"{ver}\" }}\n"),
        );
        // `npm view` fails (not yet on npm); `npm publish` records its arguments and publishes nothing.
        let log = s.0.join("npm.log");
        s.stub(
            "npm",
            &format!(
                "[ \"$1\" = view ] && exit 1\necho \"$*\" >> {}",
                log.display()
            ),
        );
        if !have_node() {
            return;
        }
        let o = bash(
            &s.0.join("tree-sitter-bynk"),
            &run_block("Publish (OIDC; skip if already published)"),
            &[],
            Some(&s.0.join("bin")),
        );
        assert!(
            o.status.success(),
            "{ver}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let logged = fs::read_to_string(&log).unwrap();
        assert_eq!(logged.lines().count(), 1, "{ver}: {logged}");
        assert!(
            logged.starts_with("publish --access public --provenance"),
            "{logged}"
        );
        assert_eq!(
            logged.contains("--tag next"),
            args.is_some(),
            "{ver}: {logged}"
        );
        if args.is_some() {
            assert!(logged.trim_end().ends_with("--tag next"), "{logged}");
        }
    }
}

#[test]
fn the_github_release_is_a_pre_release_when_its_tag_has_a_suffix() {
    let yaml = read(".github/workflows/release.yml");
    let at = yaml
        .find("uses: softprops/action-gh-release@")
        .expect("the GitHub release step");
    let step = &yaml[at..yaml[at..]
        .find("\n  canary:")
        .map_or(yaml.len(), |n| at + n)];
    assert!(
        step.contains("prerelease: ${{ contains(github.ref_name, '-') }}"),
        "the release step must set `prerelease` from the tag:\n{step}"
    );
    // The expression is the helper's rule: a `-` anywhere makes it a pre-release.
    for tag in ["v1.0.0-rc.1", "v1.0.0"] {
        assert_eq!(
            helper(&["is-prerelease", tag]).0,
            tag.contains('-'),
            "{tag}"
        );
    }
}

#[test]
fn the_workflow_no_longer_strips_a_suffix_before_comparing() {
    let yaml = read(".github/workflows/release.yml");
    assert!(
        !yaml.contains("base=\"${tag%%-*}\""),
        "the suffix is no longer dropped"
    );
    assert!(yaml.contains("release-version.sh check-tag"));
    assert!(yaml.contains("release-version.sh page-stem"));
    assert!(yaml.contains("release-version.sh npm-tag-args"));
    // The helper's answer is assigned before it is used, so its failure stops the step under `-e`
    // instead of publishing with no tag; the bootstrap workflow checks the version first.
    assert!(
        yaml.contains("tag_args=\"$(../scripts/ci/release-version.sh npm-tag-args \"$ver\")\"")
    );
    assert!(!yaml.contains("--provenance $(../scripts"));
    let boot = read(".github/workflows/release-bootstrap.yml");
    assert!(boot.contains("release-version.sh valid \"$ver\""));
    assert!(
        boot.contains("tag_args=\"$(../scripts/ci/release-version.sh npm-tag-args \"$ver\")\"")
    );
    // The generated "What's Changed" list is based on the same tag as the Upgrading section.
    assert!(yaml.contains("release-notes --previous \"$TAG\""));
    assert!(yaml.contains("previous_tag_name=\"$PREVIOUS\""));
}

/// A scratch repository with every file `bump-version.sh` edits, with `cargo` and `npm` stubbed.
fn bump_tree() -> Scratch {
    let s = Scratch::new("bump");
    s.write("scripts/bump-version.sh", &read("scripts/bump-version.sh"));
    s.with_helper();
    s.write(
        "Cargo.toml",
        "[workspace.package]\nversion = \"0.936.0\"\n\n[workspace.dependencies]\nbynk-syntax = { path = \"bynk-syntax\", version = \"0.936.0\" }\n",
    );
    s.write(
        "tree-sitter-bynk/package.json",
        "{\n  \"name\": \"tree-sitter-bynk\",\n  \"version\": \"0.936.0\"\n}\n",
    );
    let docs = "site/src/content/docs";
    s.write(
        &format!("{docs}/book/index.md"),
        "> **Bynk is pre-1.0 (currently v0.936) and under active development.**\n",
    );
    s.write(
        &format!("{docs}/reference/tooling/index.mdx"),
        "for version (currently v0.936).\n",
    );
    s.write(
        &format!("{docs}/project/versioning-and-roadmap.md"),
        "(the book is written against v0.936) rather\n",
    );
    s.write(
        &format!("{docs}/reference/releases/index.md"),
        "written against **v0.936**, the development line\n",
    );
    for page in ["scope", "index"] {
        s.write(
            &format!("{docs}/reference/spec/{page}.md"),
            "at the **current version, v0.936**. It is\n",
        );
    }
    s.write("site/public/llms.txt", "(currently v0.936).\n");
    s.write(
        &format!("{docs}/reference/releases/unreleased.md"),
        "---\ntitle: Unreleased\n---\n\n| Change | Highlights |\n|---|---|\n| **v0.936.0** | An increment. |\n",
    );
    s.write(
        "bynk-syntax/README.md",
        "```toml\n[dependencies]\nbynk-syntax = \"0.936\"\n```\n",
    );
    s.stub("cargo", "exit 0");
    s.stub("npm", "exit 0");
    s
}

fn bump(s: &Scratch, ver: &str) -> Output {
    bash(
        &s.0,
        &format!("bash scripts/bump-version.sh {ver}"),
        &[],
        Some(&s.0.join("bin")),
    )
}

#[test]
fn bump_version_takes_a_candidate_and_keeps_the_banners_at_major_minor() {
    if !have_node() {
        return;
    }
    let s = bump_tree();
    let docs = "site/src/content/docs";

    let o = bump(&s, "1.0.0-rc.1");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // The manifests carry the whole candidate version.
    let cargo = s.read("Cargo.toml");
    assert!(cargo.contains("version = \"1.0.0-rc.1\"\n"), "{cargo}");
    assert!(
        cargo.contains("{ path = \"bynk-syntax\", version = \"1.0.0-rc.1\" }"),
        "{cargo}"
    );
    assert!(
        s.read("tree-sitter-bynk/package.json")
            .contains("\"version\": \"1.0.0-rc.1\"")
    );
    // The Book's banners say MAJOR.MINOR and that this is a candidate.
    let rc = "1.0, release candidate";
    assert!(
        s.read(&format!("{docs}/book/index.md"))
            .contains(&format!("currently v{rc})"))
    );
    assert!(
        s.read(&format!("{docs}/reference/tooling/index.mdx"))
            .contains(&format!("currently v{rc})"))
    );
    assert!(
        s.read(&format!("{docs}/project/versioning-and-roadmap.md"))
            .contains(&format!("written against v{rc})"))
    );
    assert!(
        s.read(&format!("{docs}/reference/releases/index.md"))
            .contains(&format!("written against **v{rc}**"))
    );
    for page in ["scope", "index"] {
        assert!(
            s.read(&format!("{docs}/reference/spec/{page}.md"))
                .contains(&format!("current version, v{rc}**"))
        );
    }
    assert!(
        s.read("site/public/llms.txt")
            .contains(&format!("currently v{rc})"))
    );
    // A crate README's dependency example names the whole candidate: `"1.0"` would select no
    // pre-release, and `^1.0.0-rc.1` resolves to this candidate, later ones and 1.0.0.
    assert!(
        s.read("bynk-syntax/README.md")
            .contains("bynk-syntax = \"1.0.0-rc.1\"")
    );

    // Unreleased is the stamp's: a bump is not an increment.
    let unreleased = s.read(&format!("{docs}/reference/releases/unreleased.md"));
    assert!(!unreleased.contains("1.0.0-rc.1"), "{unreleased}");

    // The development version after it moves the manifests and nothing a reader sees.
    let shown = |s: &Scratch| {
        [
            format!("{docs}/book/index.md"),
            format!("{docs}/reference/releases/index.md"),
            "site/public/llms.txt".to_string(),
            "bynk-syntax/README.md".to_string(),
        ]
        .map(|rel| s.read(&rel))
    };
    let released = shown(&s);
    let o = bump(&s, "1.0.0-rc.1.dev");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        s.read("Cargo.toml")
            .contains("{ path = \"bynk-syntax\", version = \"1.0.0-rc.1.dev\" }")
    );
    assert!(
        s.read("tree-sitter-bynk/package.json")
            .contains("\"version\": \"1.0.0-rc.1.dev\"")
    );
    assert_eq!(shown(&s), released);

    // The next candidate rewrites the candidate banners instead of stacking another suffix.
    let o = bump(&s, "1.0.0-rc.2");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let book = s.read(&format!("{docs}/book/index.md"));
    assert!(book.contains(&format!("currently v{rc})")), "{book}");
    assert_eq!(book.matches("release candidate").count(), 1, "{book}");
    assert!(s.read("Cargo.toml").contains("version = \"1.0.0-rc.2\"\n"));
    // The README example follows the candidate, replacing the earlier candidate's line.
    let readme = s.read("bynk-syntax/README.md");
    assert!(readme.contains("bynk-syntax = \"1.0.0-rc.2\""), "{readme}");
    assert!(!readme.contains("rc.1"), "{readme}");

    // The release drops the suffix everywhere.
    let o = bump(&s, "1.0.0");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let book = s.read(&format!("{docs}/book/index.md"));
    assert!(book.contains("(currently v1.0)"), "{book}");
    assert!(!book.contains("release candidate"), "{book}");
    assert!(
        s.read(&format!("{docs}/reference/releases/index.md"))
            .contains("written against **v1.0**,")
    );
    assert!(s.read("Cargo.toml").contains("version = \"1.0.0\"\n"));
    // A stable cut writes MAJOR.MINOR, as `1.0` selects 1.0.x releases only.
    let readme = s.read("bynk-syntax/README.md");
    assert!(readme.contains("bynk-syntax = \"1.0\"\n"), "{readme}");
    assert!(!readme.contains("rc"), "{readme}");
}

#[test]
fn bump_version_refuses_what_is_not_a_release_or_a_candidate() {
    let s = bump_tree();
    let before = s.read("Cargo.toml");
    for bad in [
        "1.0.0-rc1",
        "1.0.0-rc.0",
        "1.0.0-beta.1",
        "1.0",
        "v1.0.0",
        "1.0-dev",
        "1.0.0-dev.1",
        "1.0.0-rc.0.dev",
    ] {
        let o = bump(&s, bad);
        assert!(!o.status.success(), "{bad} should be refused");
        assert!(
            String::from_utf8_lossy(&o.stderr).contains("is not X.Y.Z"),
            "{bad}"
        );
        assert_eq!(s.read("Cargo.toml"), before, "{bad} must change nothing");
    }
}

/// The banner text the Book guard expects is the text `bump-version.sh` writes.
#[test]
fn the_banner_rule_is_the_helpers() {
    assert_eq!(out(&["banner", "1.0.0-rc.1"]), "1.0, release candidate");
}

/// The site's prebuild reads the workspace version too (`build-llms-full.mjs`), with its own
/// pattern: it failed the docs build at `1.0.0-rc.1` ("could not read workspace version"). Run it
/// on the real tree and check it writes the banner text `bump-version.sh` writes for this version.
#[test]
fn the_site_prebuild_reads_a_candidates_version() {
    if !have_node() {
        return;
    }
    let s = Scratch::new("llms");
    let out = s.0.join("llms-full.txt");
    let o = Command::new("node")
        .args(["site/scripts/build-llms-full.mjs", "--out"])
        .arg(&out)
        .current_dir(repo())
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    // Between releases the workspace carries a development version, and the Book names the newest
    // release on the Releases page.
    let workspace = env!("CARGO_PKG_VERSION");
    let index = read("site/src/content/docs/reference/releases/index.md");
    let newest = index
        .lines()
        .find_map(|l| l.strip_prefix("| [v")?.split(']').next());
    let documented = match workspace.ends_with("dev") {
        true => newest.expect("the Releases page lists a release"),
        false => workspace,
    };
    let expected = helper(&["banner", documented]).1;
    let text = fs::read_to_string(&out).unwrap();
    assert!(
        text.contains(&format!("stable across 1.x (currently v{expected}).")),
        "llms-full.txt does not carry `currently v{expected}`"
    );
}

/// #5439: the GitHub release is created as a draft, every asset is uploaded while it is one, and a
/// later step publishes it. The repository has immutable releases, and the release action publishes a
/// pre-release before it uploads, so `v1.0.0-rc.1` was published with no assets.
#[test]
fn the_release_is_a_draft_until_every_asset_is_uploaded() {
    let yaml = read(".github/workflows/release.yml");
    let at = |needle: &str| {
        yaml.find(needle)
            .unwrap_or_else(|| panic!("release.yml has no `{needle}`"))
    };
    let upload = at("uses: softprops/action-gh-release@");
    let check = at("- name: Check the draft holds every asset");
    let publish = at("- name: Publish the release");
    let canary = at("\n  canary:\n");
    assert!(
        upload < check && check < publish,
        "upload, then check, then publish"
    );
    assert!(publish < canary, "the canary hears of a published release");
    // The action step makes a draft, and is still pinned by SHA.
    let step = &yaml[upload..check];
    assert!(
        step.contains("draft: true"),
        "the action must create a draft:\n{step}"
    );
    assert!(step.contains("prerelease: ${{ contains(github.ref_name, '-') }}"));
    let line = yaml[..upload].lines().last().unwrap();
    assert!(line.trim_start().starts_with("- "), "{line}");
    // Pinned by a full commit SHA, whichever one: Dependabot moves the pin with each release, and
    // what matters is that the action is never referenced by a tag or a branch.
    let uses = yaml[upload..].lines().next().unwrap();
    let pin = uses
        .split("softprops/action-gh-release@")
        .nth(1)
        .unwrap_or_else(|| panic!("the release step uses the release action: {uses}"));
    let sha = pin.split_whitespace().next().unwrap_or("");
    assert!(
        sha.len() == 40
            && sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "the release action stays pinned by a full commit SHA, not a tag or a branch: {uses}"
    );
    // Nothing else in the workflows reacts to a release being published, so nothing depends on it
    // existing before the publish step: every workflow file is read, not a chosen few.
    let mut read_any = 0;
    for entry in fs::read_dir(repo().join(".github/workflows")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "yml") {
            continue;
        }
        read_any += 1;
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("types: [published") && !text.contains("release:\n    types"),
            "{} triggers on a release event",
            path.display()
        );
    }
    assert!(read_any > 10, "the workflows directory was not read");
    // The two steps act on the action's release by its id, not by tag.
    assert!(
        yaml[upload..check].contains("\n        id: release\n"),
        "the action step needs `id: release`"
    );
    assert!(yaml.contains("RELEASE_ID: ${{ steps.release.outputs.id }}"));
    assert!(!yaml.contains("gh release edit") && !yaml.contains("gh release view"));
}

fn gh_stub(s: &Scratch, log: &Path) {
    // `gh api repos/R/releases/ID --jq .draft` answers $DRAFT; `gh api --paginate …/assets` the lines
    // of $ASSETS; `gh api --method PATCH …` is recorded, with the id it names.
    s.stub(
        "gh",
        &format!(
            "case \"$*\" in\n\
             *'--method PATCH'*) echo \"$*\" >> {} ; echo 'published: draft=false prerelease=?' ;;\n\
             *'/assets'*) cat \"$ASSETS\" ;;\n\
             *'--jq .draft'*) echo \"$DRAFT\" ;;\n\
             esac",
            log.display()
        ),
    );
}

#[test]
fn the_draft_is_published_as_a_pre_release_or_as_latest() {
    for (tag, prerelease, latest) in [
        ("v1.0.0-rc.2", "true", "false"),
        ("v1.0.0", "false", "true"),
    ] {
        let s = Scratch::new("publish");
        let log = s.0.join("gh.log");
        gh_stub(&s, &log);
        let o = bash(
            &s.0,
            &run_block("Publish the release"),
            &[("TAG", tag), ("GH_REPO", "o/r"), ("RELEASE_ID", "4242")],
            Some(&s.0.join("bin")),
        );
        assert!(
            o.status.success(),
            "{tag}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        // The release the action made, by id, not by tag; a candidate is never "latest".
        assert_eq!(
            fs::read_to_string(&log).unwrap().trim(),
            format!(
                "api --method PATCH repos/o/r/releases/4242 -F draft=false -F prerelease={prerelease} -f make_latest={latest} --jq \"published: draft=\\(.draft) prerelease=\\(.prerelease)\""
            ),
            "{tag}"
        );
        // Without an id (the action returned none) it refuses rather than guessing a release.
        let o = bash(
            &s.0,
            &run_block("Publish the release"),
            &[("TAG", tag), ("GH_REPO", "o/r"), ("RELEASE_ID", "")],
            Some(&s.0.join("bin")),
        );
        assert!(!o.status.success(), "{tag}: published with no release id");
    }
}

#[test]
fn the_draft_is_checked_for_every_asset_before_it_is_published() {
    // dist/<artifact>/<file>, the checksums and the stamped installers, as the job lays them out.
    let tree = |s: &Scratch| {
        s.write("dist/linux/bynk-linux.tar.gz", "x");
        s.write("dist/web/bynk-web.zip", "x");
        s.write("dist/SHA256SUMS", "x");
        s.write("tmp/installers/install.sh", "x");
        s.write("tmp/installers/install.ps1", "x");
    };
    let all = "SHA256SUMS\nbynk-linux.tar.gz\nbynk-web.zip\ninstall.ps1\ninstall.sh\n";
    let run = |draft: &str, uploaded: &str| {
        let s = Scratch::new("check");
        tree(&s);
        s.write("assets.txt", uploaded);
        gh_stub(&s, &s.0.join("gh.log"));
        let (assets, tmp) = (s.0.join("assets.txt"), s.0.join("tmp"));
        let o = bash(
            &s.0,
            &run_block("Check the draft holds every asset"),
            &[
                ("TAG", "v1.0.0-rc.1"),
                ("GH_REPO", "o/r"),
                ("RELEASE_ID", "4242"),
                ("DRAFT", draft),
                ("ASSETS", assets.to_str().unwrap()),
                ("RUNNER_TEMP", tmp.to_str().unwrap()),
            ],
            Some(&s.0.join("bin")),
        );
        (
            o.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    };
    assert!(run("true", all).0, "a complete draft passes");
    // The release v1.0.0-rc.1 was exactly this: published, with no assets.
    let (ok, out) = run("false", "");
    assert!(!ok && out.contains("not a draft"), "{out}");
    let (ok, out) = run("true", "");
    assert!(
        !ok && out.contains("bynk-linux.tar.gz") && out.contains("install.sh"),
        "{out}"
    );
    let (ok, out) = run(
        "true",
        "SHA256SUMS\nbynk-linux.tar.gz\ninstall.ps1\ninstall.sh\n",
    );
    assert!(
        !ok && out.contains("bynk-web.zip") && !out.contains("install.sh\n"),
        "{out}"
    );
}
