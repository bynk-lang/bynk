//! `bynk upgrade-notes --from <version>` — the Upgrading entries between a version and this
//! toolchain (#5367), and on a build of `main` the Unreleased ones too: that build has those
//! changes, though no release carries them yet.
//!
//! The entries are the `## vX.Y.Z` sections of the Upgrading page
//! (`site/src/content/docs/reference/upgrading.md`), embedded at build time by `build.rs`
//! together with the list of every released version (from the release pages). The page is what
//! the stamp and the release cut edit, so the embedded copy is never a second
//! source. Versions are ordered by semver, so `1.0.0-rc.2` sits before `1.0.0` and after
//! `1.0.0-rc.1`.

use bynk_driver::emsg;
use semver::Version;
use std::process::ExitCode;

/// The Upgrading page; empty when the build had no `site/`.
const PAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/upgrading.md"));

/// Every released version, one per line; empty when the build had no `site/`.
const RELEASES: &str = include_str!(concat!(env!("OUT_DIR"), "/release-versions.txt"));

/// One `## vX.Y.Z` section of the page.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub version: Version,
    pub body: String,
}

/// Why `--from` was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum FromError {
    /// Not a version (`vX.Y.Z`, with or without the `v`, pre-release allowed).
    Malformed(String),
    /// Newer than the running toolchain: there is nothing to upgrade to.
    Newer(Version),
    /// A well-formed version no release carried.
    Unknown(Version),
}

/// Parse `1.2.3`, `v1.2.3` or `v1.0.0-rc.1`.
pub fn parse_version(text: &str) -> Option<Version> {
    Version::parse(text.trim().strip_prefix('v').unwrap_or(text.trim())).ok()
}

/// The entries of `page`, in the page's order (newest first). Anything before the first
/// `## v<semver>` heading is prose and is skipped, as is a `## ` heading that is not a version.
pub fn parse_entries(page: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut current: Option<(Version, Vec<&str>)> = None;
    let mut flush = |current: &mut Option<(Version, Vec<&str>)>| {
        if let Some((version, lines)) = current.take() {
            entries.push(Entry {
                version,
                body: lines.join("\n").trim().to_string(),
            });
        }
    };
    for line in page.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            flush(&mut current);
            current = parse_version(heading)
                .filter(|_| heading.trim().starts_with('v'))
                .map(|v| (v, Vec::new()));
        } else if let Some((_, lines)) = current.as_mut() {
            lines.push(line);
        }
    }
    flush(&mut current);
    entries
}

/// The notes under `## Unreleased`, which only a page between releases has.
pub fn unreleased(page: &str) -> Option<&str> {
    let (_, rest) = page.split_once("\n## Unreleased\n")?;
    let body = rest.split("\n## ").next().unwrap_or(rest).trim();
    (!body.is_empty()).then_some(body)
}

/// Check `from` against the running version and the known releases.
pub fn check_from(
    from: &str,
    running: &Version,
    releases: &str,
    entries: &[Entry],
) -> Result<Version, FromError> {
    let version = parse_version(from).ok_or_else(|| FromError::Malformed(from.to_string()))?;
    if version > *running {
        return Err(FromError::Newer(version));
    }
    let known = version == *running
        || releases
            .lines()
            .filter_map(parse_version)
            .any(|v| v == version)
        || entries.iter().any(|e| e.version == version);
    if known {
        Ok(version)
    } else {
        Err(FromError::Unknown(version))
    }
}

/// The entries after `from` up to and including `running`, oldest first (the order to apply them).
pub fn between<'a>(entries: &'a [Entry], from: &Version, running: &Version) -> Vec<&'a Entry> {
    let mut chosen: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.version > *from && e.version <= *running)
        .collect();
    chosen.sort_by(|a, b| a.version.cmp(&b.version));
    chosen
}

/// The text `bynk upgrade-notes` prints.
pub fn render(
    from: &Version,
    running: &Version,
    chosen: &[&Entry],
    unreleased: Option<&str>,
) -> String {
    let mut out = format!("# Upgrading from v{from} to v{running}\n\n");
    if chosen.is_empty() && unreleased.is_none() {
        out.push_str("No breaking changes are recorded between these versions.\n");
        return out;
    }
    let count = chosen.len() + usize::from(unreleased.is_some());
    out.push_str(&format!(
        "{count} {} to read, oldest first.\n",
        if count == 1 { "entry" } else { "entries" }
    ));
    for entry in chosen {
        out.push_str(&format!("\n## v{}\n\n{}\n", entry.version, entry.body));
    }
    if let Some(body) = unreleased {
        out.push_str(&format!("\n## Unreleased\n\n{body}\n"));
    }
    out
}

/// Run `bynk upgrade-notes --from <from>`.
pub fn run(from: &str) -> ExitCode {
    if PAGE.trim().is_empty() {
        emsg!(
            "error: no Upgrading page bundled in this build of `bynk`. Read it at {}/reference/upgrading/.",
            bynk_syntax::diagnostics::BOOK_BASE_URL
        );
        return ExitCode::FAILURE;
    }
    let running = Version::parse(env!("CARGO_PKG_VERSION")).expect("the crate version is semver");
    let entries = parse_entries(PAGE);
    match check_from(from, &running, RELEASES, &entries) {
        Ok(version) => {
            print!(
                "{}",
                render(
                    &version,
                    &running,
                    &between(&entries, &version, &running),
                    // Nothing to do for a project already on this build.
                    unreleased(PAGE).filter(|_| version < running)
                )
            );
            ExitCode::SUCCESS
        }
        Err(FromError::Malformed(text)) => {
            emsg!("error: `{text}` is not a version; give one such as `0.639.1` or `1.0.0-rc.1`.");
            ExitCode::FAILURE
        }
        Err(FromError::Newer(version)) => {
            emsg!(
                "error: v{version} is newer than this toolchain (v{running}); there is nothing to upgrade to."
            );
            ExitCode::FAILURE
        }
        Err(FromError::Unknown(version)) => {
            emsg!(
                "error: v{version} is not a release this toolchain knows of; see {}/reference/releases/ for the versions.",
                bynk_syntax::diagnostics::BOOK_BASE_URL
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "---\ntitle: Upgrading\n---\nprose\n\n## Not a version\n\nx\n\n<!-- m -->\n\n## v1.0.0\n\nfinal\n\n## v1.0.0-rc.2\n\nsecond\n\n## v1.0.0-rc.1\n\nfirst\n\n## v0.9.0\n\nold\n";

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn parses_headings_and_bodies_skipping_prose() {
        let e = parse_entries(PAGE);
        let versions: Vec<_> = e.iter().map(|e| e.version.to_string()).collect();
        assert_eq!(versions, ["1.0.0", "1.0.0-rc.2", "1.0.0-rc.1", "0.9.0"]);
        assert_eq!(e[1].body, "second");
    }

    #[test]
    fn orders_prereleases_by_semver_oldest_first() {
        let e = parse_entries(PAGE);
        let chosen = between(&e, &v("0.9.0"), &v("1.0.0"));
        let got: Vec<_> = chosen.iter().map(|e| e.version.to_string()).collect();
        assert_eq!(got, ["1.0.0-rc.1", "1.0.0-rc.2", "1.0.0"]);
    }

    #[test]
    fn from_is_exclusive_and_running_is_inclusive() {
        let e = parse_entries(PAGE);
        let chosen = between(&e, &v("1.0.0-rc.1"), &v("1.0.0-rc.2"));
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].version, v("1.0.0-rc.2"));
    }

    #[test]
    fn a_version_with_no_entry_but_a_release_is_accepted() {
        let e = parse_entries(PAGE);
        let ok = check_from("v0.8.0", &v("1.0.0"), "0.8.0\n0.9.0", &e);
        assert_eq!(ok, Ok(v("0.8.0")));
    }

    #[test]
    fn unknown_malformed_and_newer_from_are_errors() {
        let e = parse_entries(PAGE);
        let run = v("1.0.0-rc.2");
        assert_eq!(
            check_from("nope", &run, "", &e),
            Err(FromError::Malformed("nope".into()))
        );
        assert_eq!(
            check_from("0.1.0", &run, "0.8.0", &e),
            Err(FromError::Unknown(v("0.1.0")))
        );
        assert_eq!(
            check_from("1.0.0", &run, "", &e),
            Err(FromError::Newer(v("1.0.0")))
        );
    }

    #[test]
    fn renders_empty_and_populated_ranges() {
        let e = parse_entries(PAGE);
        let none = render(
            &v("1.0.0"),
            &v("1.0.0"),
            &between(&e, &v("1.0.0"), &v("1.0.0")),
            None,
        );
        assert!(none.contains("No breaking changes"));
        let some = render(
            &v("0.9.0"),
            &v("1.0.0-rc.2"),
            &between(&e, &v("0.9.0"), &v("1.0.0-rc.2")),
            None,
        );
        assert!(some.contains("2 entries") && some.contains("## v1.0.0-rc.1\n\nfirst"));
    }

    #[test]
    fn a_development_build_prints_the_unreleased_notes_last() {
        assert_eq!(unreleased(PAGE), None);
        let page = PAGE.replace("<!-- m -->\n", "<!-- m -->\n\n## Unreleased\n\nnew (#7)\n");
        assert_eq!(unreleased(&page), Some("new (#7)"));
        let entries = parse_entries(&page);
        assert_eq!(entries, parse_entries(PAGE));
        let (from, running) = (v("1.0.0-rc.2"), v("1.0.0-rc.2.dev"));
        assert_eq!(
            check_from("1.0.0-rc.2", &running, "", &entries),
            Ok(from.clone())
        );
        let text = render(
            &from,
            &running,
            &between(&entries, &from, &running),
            unreleased(&page),
        );
        assert!(text.contains("1 entry to read"), "{text}");
        assert!(text.ends_with("\n## Unreleased\n\nnew (#7)\n"), "{text}");
    }
}
