//! Workstream 0 (docs-reorg proposal): the book's **current-version banners**
//! must agree with the released version — they drifted six ways (v0.20/v0.25/
//! v0.26/…) because `bump-version.sh` never touched `docs/`. This pins each
//! banner to the crate's major.minor (patches are non-language, so the banners
//! track `MAJOR.MINOR`; a release candidate's say `1.0, release candidate`). `bump-version.sh` now rewrites them; this test fails
//! CI if a future bump skips a page. Between releases the workspace carries a development version,
//! and the banners keep naming the last release.
//!
//! Only the "current version" banners are checked — *not* the historical
//! "introduced in vX" feature markers in `spec/*` and the roadmap, which are
//! correct as written and must not move.

use std::fs;
use std::path::PathBuf;

fn docs_src() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../site/src/content/docs")
}

/// What a banner shows for `version`: its `MAJOR.MINOR`, the granularity the book documents; and
/// for a release candidate (`1.0.0-rc.1`, #5346) `1.0, release candidate`, because the Book is not
/// yet documenting the release itself. `scripts/bump-version.sh` writes the same text
/// (`scripts/ci/release-version.sh banner`).
pub fn banner_for(version: &str) -> String {
    let (core, candidate) = match version.split_once('-') {
        Some((core, _)) => (core, true),
        None => (version, false),
    };
    let mut it = core.split('.');
    let mm = format!("{}.{}", it.next().unwrap(), it.next().unwrap());
    if candidate {
        format!("{mm}, release candidate")
    } else {
        mm
    }
}

/// The version the banners name: the workspace's, or the newest one on the Releases page while the
/// workspace carries a development version.
fn documented_version() -> String {
    let workspace = env!("CARGO_PKG_VERSION");
    if !workspace.ends_with("dev") {
        return workspace.to_string();
    }
    let index = fs::read_to_string(docs_src().join("reference/releases/index.md")).unwrap();
    let newest = index.lines().find_map(|l| l.strip_prefix("| [v"));
    newest
        .and_then(|row| row.split_once(']'))
        .expect("the Releases page lists a release")
        .0
        .to_string()
}

/// Whether `text` carries `phrase` as a banner for `version`. A bare `MAJOR.MINOR` phrase is a
/// prefix of its candidate form (`currently v1.0` of `currently v1.0, release candidate`), so for a
/// release the suffix must also be absent: a stale one left over from a candidate must not pass.
fn banner_reads(text: &str, phrase: &str, version: &str) -> bool {
    let candidate = version.contains('-');
    text.contains(phrase) && (candidate || !text.contains(&format!("{phrase}, release candidate")))
}

#[test]
fn a_stale_candidate_suffix_does_not_pass_at_the_release() {
    let stale = "Bynk is pre-1.0 (currently v1.0, release candidate) and under development.";
    // At the release, the bare phrase is a prefix of the stale text, and it is refused.
    assert!(!banner_reads(stale, "currently v1.0", "1.0.0"));
    assert!(banner_reads(
        "(currently v1.0) and",
        "currently v1.0",
        "1.0.0"
    ));
    // At a candidate the suffix is required, and present.
    assert!(banner_reads(
        stale,
        "currently v1.0, release candidate",
        "1.0.0-rc.1"
    ));
    assert!(!banner_reads(
        "(currently v1.0)",
        "currently v1.0, release candidate",
        "1.0.0-rc.1"
    ));
}

#[test]
fn a_release_candidates_banner_says_so_and_keeps_major_minor() {
    assert_eq!(banner_for("0.936.2"), "0.936");
    assert_eq!(banner_for("1.0.0"), "1.0");
    assert_eq!(banner_for("1.0.0-rc.1"), "1.0, release candidate");
    assert_eq!(banner_for("1.0.0-rc.12"), "1.0, release candidate");
}

#[test]
fn current_version_banners_agree_with_the_release() {
    let version = documented_version();
    let mm = banner_for(&version);
    // (page — relative to the content root, so surface-prefixed; the banner
    // phrase that must carry the current version)
    let banners = [
        ("book/index.md", format!("currently v{mm}")),
        ("reference/tooling/index.mdx", format!("currently v{mm}")),
        (
            "project/versioning-and-roadmap.md",
            format!("written against v{mm}"),
        ),
        ("reference/spec/scope.md", format!("current version, v{mm}")),
        ("reference/spec/index.md", format!("current version, v{mm}")),
        (
            "reference/releases/index.md",
            format!("written against **v{mm}**"),
        ),
        // The LLM primer (#2464) is served from `site/public/`, outside the
        // content root.
        ("../../../public/llms.txt", format!("currently v{mm}")),
    ];
    let mut stale = Vec::new();
    for (page, phrase) in &banners {
        let text = fs::read_to_string(docs_src().join(page))
            .unwrap_or_else(|e| panic!("read {page}: {e}"));
        if !banner_reads(&text, phrase, &version) {
            stale.push(format!("  {page} — expected `{phrase}`"));
        }
    }
    assert!(
        stale.is_empty(),
        "doc version banner(s) out of date with v{mm} — run `scripts/bump-version.sh {version}`:\n{}",
        stale.join("\n")
    );
}
