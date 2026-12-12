//! The cumulative migration note (#3178).
//!
//! `design/bynk-release-discipline.md` promises each release an upgrade note:
//! what breaks, and how to move. It is assembled, not remembered. An increment
//! declares `breaking:` in its pending file; the stamp ([`crate::stamp`]) writes
//! it under the increment's version into the Book page [`UPGRADING_PAGE`]; and
//! [`release_section`] — behind `cargo xtask release-notes` — reads that page to
//! build the "Upgrading from vPREV" section of a release body, covering every
//! version after the previous release up to and including this one.
//!
//! The page is the canonical record; the release body is derived from it, so
//! the two cannot drift.

use crate::stamp::Version;

/// The Book's upgrading page, relative to the repo root.
pub const UPGRADING_PAGE: &str = "site/src/content/docs/reference/upgrading.md";

/// The marker the stamp inserts new entries after (newest first). It is an HTML
/// comment so it is invisible in the rendered page.
pub const ENTRIES_MARKER: &str = "<!-- stamp:breaking-entries -->";

/// One page entry: a `## vX.Y.Z` heading and the note.
pub fn upgrading_entry(version: Version, note: &str) -> String {
    format!("## v{version}\n\n{note}\n\n")
}

/// Insert `entries` (already newest-first) straight after [`ENTRIES_MARKER`].
pub fn insert_upgrading_entries(page: &str, entries: &[String]) -> Result<String, String> {
    let Some(at) = page.find(ENTRIES_MARKER) else {
        return Err(format!(
            "{UPGRADING_PAGE} has no `{ENTRIES_MARKER}` line to insert breaking-change \
             entries after"
        ));
    };
    let split = at + ENTRIES_MARKER.len();
    let (head, tail) = page.split_at(split);
    let tail = tail.trim_start_matches('\n');
    Ok(format!("{head}\n\n{}{tail}", entries.concat()))
}

/// Every `(version, note)` entry on the page, in page order (newest first).
pub fn parse_entries(page: &str) -> Vec<(Version, String)> {
    let Some(at) = page.find(ENTRIES_MARKER) else {
        return Vec::new();
    };
    let mut out: Vec<(Version, String)> = Vec::new();
    for line in page[at + ENTRIES_MARKER.len()..].lines() {
        if let Some(v) = line
            .strip_prefix("## v")
            .and_then(|rest| Version::parse(rest.trim()))
        {
            out.push((v, String::new()));
        } else if let Some((_, note)) = out.last_mut() {
            note.push_str(line);
            note.push('\n');
        }
    }
    for (_, note) in &mut out {
        *note = note.trim().to_string();
    }
    out
}

/// The version a release tag names: `vX.Y.Z`, or `vX.Y.Z-rc.N` for a release candidate (#5346). A
/// candidate keeps its suffix, so `v1.0.0-rc.1` and `v1.0.0` are different releases with different
/// notes. Any other suffix is not a release tag.
pub fn parse_release_tag(tag: &str) -> Option<Version> {
    Version::parse(tag.strip_prefix('v')?)
}

/// The release before `current` among `tags`, the base its notes cover since
/// (`design/bynk-release-discipline.md` Part 4):
///
/// - a stable release, and the first candidate (`rc.1`), cover everything since the last stable
///   release: the greatest plain `vX.Y.Z` tag below it, candidates ignored;
/// - a later candidate (`rc.N`, N > 1) covers since the previous candidate of the same
///   `X.Y.Z`: the greatest `vX.Y.Z-rc.M` tagged with M < N. When no earlier candidate was tagged
///   (candidates are counted by increments, so tags skip numbers) it falls back to the last
///   stable release.
///
/// Anything unparseable is ignored.
pub fn previous_tag(tags: &[String], current: Version) -> Option<Version> {
    let known: Vec<Version> = tags
        .iter()
        .filter_map(|t| parse_release_tag(t.trim()))
        .collect();
    if current.rc.is_some_and(|n| n > 1) {
        let earlier_candidate = known
            .iter()
            .copied()
            .filter(|v| v.rc.is_some() && v.release() == current.release() && *v < current)
            .max();
        if earlier_candidate.is_some() {
            return earlier_candidate;
        }
    }
    known
        .into_iter()
        .filter(|v| v.rc.is_none() && *v < current)
        .max()
}

/// The tag name of [`previous_tag`], as `git` and GitHub know it (`v1.0.0-rc.1`): what the
/// release body's "What's Changed" list (`previous_tag_name` of the generate-notes call) is based
/// on, so it covers the same range as the Upgrading section.
pub fn previous_tag_name(tags: &[String], current: Version) -> Option<String> {
    previous_tag(tags, current).map(|v| format!("v{v}"))
}

/// The release-body section: breaking changes in `(prev, tag]`, oldest first.
/// Always a section, even when empty, so a reader can tell "nothing breaks" from
/// "nobody wrote the note".
pub fn release_section(page: &str, prev: Option<Version>, tag: Version) -> String {
    let mut entries: Vec<(Version, String)> = parse_entries(page)
        .into_iter()
        .filter(|(v, _)| *v <= tag && prev.is_none_or(|p| *v > p))
        .collect();
    entries.sort_by_key(|(v, _)| *v);

    let heading = match prev {
        Some(p) => format!("## Upgrading from v{p}"),
        None => "## Upgrading".to_string(),
    };
    if entries.is_empty() {
        return format!("{heading}\n\nNo breaking changes.\n");
    }
    let mut out = format!("{heading}\n\n");
    for (v, note) in entries {
        out.push_str(&format!("- **v{v}** — {note}\n"));
    }
    out.push_str(
        "\nThe full history is in the \
         [upgrading page](https://bynk-lang.org/reference/upgrading/).\n",
    );
    out
}

/// Consistency problems on the upgrading page (empty means consistent).
///
/// The stamp writes the page, so these only fire on a hand edit or a stamp bug:
/// the marker is missing, a `## v…` heading does not parse, versions are not
/// strictly newest-first, an entry has no note, or a version has no row in the
/// changelog (`changelog`, the changelog page's text) — an entry for an
/// increment that never shipped.
pub fn check_page(page: &str, changelog: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(at) = page.find(ENTRIES_MARKER) else {
        return vec![format!("{UPGRADING_PAGE}: missing `{ENTRIES_MARKER}`")];
    };
    let headings = page[at..]
        .lines()
        .filter(|l| l.starts_with("## "))
        .collect::<Vec<_>>();
    let entries = parse_entries(page);
    if headings.len() != entries.len() {
        problems.push(format!(
            "{UPGRADING_PAGE}: {} heading(s) but {} parse as `## vX.Y.Z`",
            headings.len(),
            entries.len()
        ));
    }
    for pair in entries.windows(2) {
        if pair[0].0 <= pair[1].0 {
            problems.push(format!(
                "{UPGRADING_PAGE}: v{} must come before v{} (newest first, no duplicates)",
                pair[1].0, pair[0].0
            ));
        }
    }
    for (version, note) in &entries {
        if note.is_empty() {
            problems.push(format!("{UPGRADING_PAGE}: v{version} has no note"));
        }
        if !changelog.contains(&format!("**v{version}**")) {
            problems.push(format!(
                "{UPGRADING_PAGE}: v{version} has no row in the changelog"
            ));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    const PAGE: &str = "# Upgrading\n\nIntro.\n\n<!-- stamp:breaking-entries -->\n\n## v0.3.0\n\nThree breaks `a`.\n\n## v0.2.1\n\nTwo-one breaks `b`.\n\n## v0.1.0\n\nOne breaks `c`.\n\n";

    #[test]
    fn entries_round_trip_newest_first() {
        let es = parse_entries(PAGE);
        let got: Vec<String> = es.iter().map(|(v, _)| v.to_string()).collect();
        assert_eq!(got, ["0.3.0", "0.2.1", "0.1.0"]);
        assert_eq!(es[1].1, "Two-one breaks `b`.");
    }

    #[test]
    fn insertion_puts_new_entries_above_old_ones() {
        let new = vec![upgrading_entry(v("0.4.0"), "Four breaks `d`.")];
        let out = insert_upgrading_entries(PAGE, &new).unwrap();
        let es = parse_entries(&out);
        assert_eq!(es.len(), 4);
        assert_eq!(es[0].0, v("0.4.0"));
        assert!(out.starts_with("# Upgrading\n\nIntro."));
    }

    #[test]
    fn insertion_needs_the_marker() {
        assert!(insert_upgrading_entries("# no marker\n", &[]).is_err());
    }

    #[test]
    fn a_release_tag_may_be_a_release_candidate() {
        assert_eq!(parse_release_tag("v0.16.0"), Some(v("0.16.0")));
        assert_eq!(parse_release_tag("v1.0.0-rc.1"), Some(v("1.0.0-rc.1")));
        assert_eq!(
            parse_release_tag("v1.0.0-rc.12").unwrap().to_string(),
            "1.0.0-rc.12"
        );
        // Other suffixes are not release tags; neither is an unprefixed version.
        for bad in [
            "0.16.0",
            "vjunk",
            "v0.16.0-rc1",
            "v1.0.0-rc",
            "v1.0.0-beta.1",
            "v1.0.0-rc.0",
        ] {
            assert_eq!(parse_release_tag(bad), None, "{bad}");
        }
    }

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn previous_tag_of_a_stable_release_skips_candidates_and_later_tags() {
        let t = tags(&[
            "v0.1.0",
            "v0.2.1",
            "v0.3.0-rc.1",
            "v0.3.0",
            "v0.4.0",
            "junk",
        ]);
        assert_eq!(previous_tag(&t, v("0.3.0")), Some(v("0.2.1")));
        assert_eq!(previous_tag(&t, v("0.1.0")), None);
        // Numeric, not lexical, ordering.
        let t = tags(&["v0.9.0", "v0.10.0"]);
        assert_eq!(previous_tag(&t, v("0.11.0")), Some(v("0.10.0")));
    }

    #[test]
    fn the_previous_tag_name_is_the_tag_as_git_knows_it() {
        let t = tags(&["v0.923.1", "v1.0.0-rc.1", "v1.0.0-rc.4"]);
        assert_eq!(
            previous_tag_name(&t, v("1.0.0-rc.4")).as_deref(),
            Some("v1.0.0-rc.1")
        );
        assert_eq!(
            previous_tag_name(&t, v("1.0.0")).as_deref(),
            Some("v0.923.1")
        );
        assert_eq!(previous_tag_name(&t, v("0.1.0")), None);
    }

    #[test]
    fn the_first_candidate_and_the_release_cover_since_the_last_stable_release() {
        let t = tags(&["v0.922.0", "v0.923.1", "v1.0.0-rc.1", "v1.0.0-rc.4"]);
        assert_eq!(previous_tag(&t, v("1.0.0-rc.1")), Some(v("0.923.1")));
        // 1.0.0 covers since the last STABLE release, not since the last candidate.
        assert_eq!(previous_tag(&t, v("1.0.0")), Some(v("0.923.1")));
    }

    #[test]
    fn a_later_candidate_covers_since_the_previous_candidate() {
        let t = tags(&["v0.923.1", "v1.0.0-rc.1", "v1.0.0-rc.4", "v1.0.0-rc.9"]);
        assert_eq!(previous_tag(&t, v("1.0.0-rc.4")), Some(v("1.0.0-rc.1")));
        assert_eq!(previous_tag(&t, v("1.0.0-rc.9")), Some(v("1.0.0-rc.4")));
        // Candidates are counted by increments, so an untagged number is no gap in the history.
        assert_eq!(previous_tag(&t, v("1.0.0-rc.3")), Some(v("1.0.0-rc.1")));
        // With no earlier candidate tagged it falls back to the last stable release.
        let t = tags(&["v0.923.1"]);
        assert_eq!(previous_tag(&t, v("1.0.0-rc.5")), Some(v("0.923.1")));
        // Candidates of another X.Y.Z are not this candidate's predecessor.
        let t = tags(&["v0.923.1", "v0.924.0-rc.2"]);
        assert_eq!(previous_tag(&t, v("1.0.0-rc.5")), Some(v("0.923.1")));
    }

    #[test]
    fn a_candidates_section_covers_its_own_increments_and_keeps_the_suffix() {
        let page = "<!-- stamp:breaking-entries -->\n\n## v1.0.0-rc.3\n\nThree.\n\n## v1.0.0-rc.2\n\nTwo.\n\n## v1.0.0-rc.1\n\nOne.\n\n## v0.923.1\n\nOld.\n\n";
        let s = release_section(page, Some(v("1.0.0-rc.1")), v("1.0.0-rc.3"));
        assert!(s.starts_with("## Upgrading from v1.0.0-rc.1\n"), "{s}");
        assert!(s.contains("**v1.0.0-rc.2** — Two."), "{s}");
        assert!(s.contains("**v1.0.0-rc.3** — Three."), "{s}");
        assert!(!s.contains("One.") && !s.contains("Old."), "{s}");
        // The release covers every candidate since the last stable release.
        let s = release_section(page, Some(v("0.923.1")), v("1.0.0"));
        for note in ["One.", "Two.", "Three."] {
            assert!(s.contains(note), "{s}");
        }
        assert!(!s.contains("Old."), "{s}");
        assert!(
            check_page(
                page,
                "**v1.0.0-rc.3** **v1.0.0-rc.2** **v1.0.0-rc.1** **v0.923.1**"
            )
            .is_empty()
        );
    }

    #[test]
    fn section_covers_exactly_the_versions_after_prev_up_to_tag() {
        let s = release_section(PAGE, Some(v("0.1.0")), v("0.3.0"));
        assert!(s.starts_with("## Upgrading from v0.1.0\n"));
        assert!(s.contains("**v0.2.1** — Two-one breaks `b`."));
        assert!(s.contains("**v0.3.0** — Three breaks `a`."));
        assert!(!s.contains("One breaks"));
        // Oldest first.
        assert!(s.find("v0.2.1").unwrap() < s.find("v0.3.0").unwrap());
        // A version beyond the tag is not in this release.
        let s = release_section(PAGE, Some(v("0.1.0")), v("0.2.1"));
        assert!(!s.contains("Three breaks"));
    }

    #[test]
    fn section_says_so_when_nothing_breaks() {
        let s = release_section(PAGE, Some(v("0.3.0")), v("0.3.0"));
        assert!(s.contains("No breaking changes."));
        let s = release_section("# no entries\n", None, v("0.3.0"));
        assert!(s.starts_with("## Upgrading\n"));
    }

    const LOG: &str = "| **v0.3.0** | x |\n| **v0.2.1** | x |\n| **v0.1.0** | x |\n";

    #[test]
    fn the_sample_page_is_consistent() {
        assert_eq!(check_page(PAGE, LOG), Vec::<String>::new());
    }

    #[test]
    fn the_gate_flags_each_kind_of_drift() {
        assert!(check_page("# none\n", LOG)[0].contains("missing"));
        let swapped = PAGE.replace("## v0.3.0", "## v0.0.9");
        assert!(
            check_page(&swapped, LOG)
                .iter()
                .any(|p| p.contains("newest first"))
        );
        let dup = PAGE.replace("## v0.2.1", "## v0.3.0");
        assert!(
            check_page(&dup, LOG)
                .iter()
                .any(|p| p.contains("newest first"))
        );
        let junk = PAGE.replace("## v0.2.1", "## v0.2");
        assert!(check_page(&junk, LOG).iter().any(|p| p.contains("parse")));
        let empty = format!("{PAGE}## v0.0.1\n");
        assert!(
            check_page(&empty, LOG)
                .iter()
                .any(|p| p.contains("no note"))
        );
        assert!(check_page(PAGE, "").iter().any(|p| p.contains("no row")));
    }
}
