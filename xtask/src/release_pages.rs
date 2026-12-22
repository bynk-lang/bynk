//! The Book's release pages (web presence track, slice 3, #3868): one page per
//! release tag under [`RELEASES_DIR`], an Unreleased page the stamp writes each
//! increment's row into ([`UNRELEASED_PAGE`]), and an index listing every
//! release ([`INDEX_PAGE`]).
//!
//! `cargo xtask release-page` cuts a release: it turns Unreleased into the page
//! for the workspace's current version, starts an empty Unreleased, and adds
//! the release to the index. The maintainer runs it before tagging; the release
//! workflow refuses a tag whose page doesn't exist. A cut also writes the other two things the site's
//! checks need for a new page: its entry in the generated Reference sidebar and its published route
//! (#4805, S0.4 of the CI/CD redesign, #4889); `site/scripts/check-release-cut.mjs` checks all three.

use crate::release_notes::{UPGRADING_PAGE, has_unreleased, name_unreleased, parse_entries};
use crate::stamp::{Version, insert_after_table_separator, parse_workspace_version};
use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

/// The release pages' directory, from the repository root.
pub const RELEASES_DIR: &str = "site/src/content/docs/reference/releases";
/// The page the stamp writes each increment's changelog row into.
pub const UNRELEASED_PAGE: &str = "site/src/content/docs/reference/releases/unreleased.md";
/// The index of every release.
pub const INDEX_PAGE: &str = "site/src/content/docs/reference/releases/index.md";

/// Every page the site has published, one route per line (#4010). It only grows, so a cut adds the
/// new release page's route to it.
pub const ROUTES_FILE: &str = "site/src/data/published-routes.txt";
/// The generated Reference sidebar, which lists each release page found in the releases folder.
pub const REFERENCE_SIDEBAR: &str = "site/src/generated/reference-sidebar.json";
/// The script that regenerates the sidebars, run from the repository root.
pub const SIDEBAR_SCRIPT: &str = "site/scripts/generate-sidebar.mjs";

/// The anchor of the changelog table on Unreleased and each release page.
pub const ROWS_ANCHOR: &str = "| Change |";
/// The anchor of the release table on the index.
pub const INDEX_ANCHOR: &str = "| Release |";

const TABLE: &str = "| Change | Highlights |\n|---|---|";
/// What every changelog row starts with.
const ROW: &str = "| **";

/// A release page's file stem, `v0-639-1` for v0.639.1. Astro slugifies a
/// file name into its URL and drops dots, so `v0.639.1.md` would be served at
/// `/v06391/`, which another version could also claim; dashes keep the URL
/// readable and unique. The page's title keeps the dots. A release candidate has a page of its own
/// (`v1-0-0-rc-1`, #5346), and the release it leads to keeps `v1-0-0`; `scripts/ci/release-version.sh`
/// derives the same stem for the release workflow (`v${ver//[.-]/-}`-style), and a test pins them
/// together.
pub fn release_stem(version: Version) -> String {
    let base = format!("v{}-{}-{}", version.major, version.minor, version.patch);
    match version.rc {
        Some(n) => format!("{base}-rc-{n}"),
        None => base,
    }
}

/// The route the site serves the release page for `version` at.
pub fn release_route(version: Version) -> String {
    format!("/reference/releases/{}/", release_stem(version))
}

/// The routes list `existing` with `route` added in its place. The list is `# ` comments, a blank
/// line and then one route per line in byte order, so the route goes before the first line that
/// sorts after it; a route that is there already leaves the text as it is.
pub fn with_route(existing: &str, route: &str) -> String {
    let lines: Vec<&str> = existing.lines().collect();
    if lines.contains(&route) {
        return existing.to_string();
    }
    let at = lines
        .iter()
        .position(|l| !l.is_empty() && !l.starts_with('#') && *l > route)
        .unwrap_or(lines.len());
    let mut out: Vec<&str> = lines;
    out.insert(at, route);
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// The release page for `version`, from the repository root.
pub fn release_page(version: Version) -> String {
    format!("{RELEASES_DIR}/{}.md", release_stem(version))
}

/// Every version the release pages name, as `**vX.Y.Z**` lines in one text: each release, and each
/// increment from when an increment had a version. What a check that "this version shipped" reads.
pub fn version_names(root: &Path) -> io::Result<String> {
    let mut text = String::new();
    let mut entries: Vec<_> = fs::read_dir(root.join(RELEASES_DIR))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    entries.sort();
    for path in entries {
        for line in fs::read_to_string(&path)?.lines() {
            let released = line.strip_prefix("title: v");
            if let Some(version) = released.or_else(|| row_version(line)) {
                text.push_str(&format!("**v{version}**\n"));
            }
        }
    }
    Ok(text)
}

/// The version a changelog row names, on a row from when each increment had one:
/// `| **v0.639.1** | …` → `0.639.1`. `None` for a row that names a pull request.
fn row_version(row: &str) -> Option<&str> {
    let rest = row.strip_prefix("| **v")?;
    Some(&rest[..rest.find("**")?])
}

/// A date as the Book writes it: `2026-11-17` → `17 November 2026`.
pub fn long_date(iso: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let mut parts = iso.splitn(3, '-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    let month = MONTHS.get(m.parse::<usize>().ok()?.checked_sub(1)?)?;
    Some(format!("{} {month} {y}", d.parse::<u32>().ok()?))
}

/// Today's UTC date as `YYYY-MM-DD`, from the system clock.
pub fn today_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    civil_from_days((secs / 86_400) as i64)
}

/// Days since 1970-01-01 → `YYYY-MM-DD` (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The pages a cut writes.
#[derive(Debug, PartialEq)]
pub struct Cut {
    /// The new release page's text.
    pub release: String,
    /// Unreleased, emptied.
    pub unreleased: String,
    /// The index, with the release added at the top of its table.
    pub index: String,
    /// The Upgrading page, with its Unreleased notes under the release.
    pub upgrading: String,
}

/// The shipped-codes list (#4277): every diagnostic code any release has carried.
pub const SHIPPED_CODES: &str = "bynk-syntax/shipped-codes.txt";

/// `existing` (one code per line) with `codes` added, sorted and without duplicates. The release
/// cut appends the registry's codes, so the list grows at each release without any change
/// touching it, and a code later removed must then be tombstoned in `RETIRED`.
pub fn with_shipped_codes(existing: &str, codes: &[&str]) -> String {
    let mut all: std::collections::BTreeSet<&str> =
        existing.lines().filter(|l| !l.is_empty()).collect();
    all.extend(codes.iter().copied());
    all.into_iter().map(|c| format!("{c}\n")).collect()
}

/// What a cut of `version` in the tree at `root` would write: the release page's path, the cut and
/// how many increments it holds. Everything that can refuse the cut refuses here, before anything
/// is written, and the dry run and `apply_cut` both call it: `version` must be a release whose page
/// does not exist yet, Unreleased must have something to ship, and `node` must run, since the sidebar is regenerated with it.
pub fn plan_cut(root: &Path, version: Version, date: &str) -> Result<(String, Cut, usize), String> {
    let read = |rel: &str| {
        fs::read_to_string(root.join(rel)).map_err(|e| format!("cannot read {rel}: {e}"))
    };
    if version.dev {
        return Err(format!(
            "the workspace version is v{version}, a development version. Set the release's first: \
             `cargo xtask release-version` names it and `scripts/bump-version.sh` sets it."
        ));
    }
    let page = release_page(version);
    if root.join(&page).exists() {
        return Err(format!(
            "{page} already exists: v{version} has been cut. Move main to its \
             development version, `scripts/bump-version.sh {}`, before cutting the next release.",
            version.development()
        ));
    }
    Command::new("node")
        .arg("--version")
        .output()
        .map_err(|e| {
            format!("node is needed to regenerate {REFERENCE_SIDEBAR}, and cannot run: {e}")
        })?;
    let mut done = cut(
        &read(UNRELEASED_PAGE)?,
        &read(INDEX_PAGE)?,
        &read(UPGRADING_PAGE)?,
        version,
        date,
    )?;
    done.release = with_candidate_links(&done.release, version, &candidates_cut(root, version));
    let rows = done.release.lines().filter(|l| l.starts_with(ROW)).count();
    Ok((page, done, rows))
}

/// The release candidates of `version` that have a page already (`v1-0-0-rc-1.md`, …), oldest
/// first. Empty for a candidate, which has no candidates of its own.
fn candidates_cut(root: &Path, version: Version) -> Vec<Version> {
    if version.rc.is_some() {
        return Vec::new();
    }
    let prefix = format!("{}-rc-", release_stem(version));
    let mut found: Vec<Version> = fs::read_dir(root.join(RELEASES_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let n: u64 = name
                .strip_prefix(&prefix)?
                .strip_suffix(".md")?
                .parse()
                .ok()?;
            Some(Version {
                rc: Some(n),
                ..version
            })
        })
        .collect();
    found.sort();
    found
}

/// `release` (a release page) with a line linking each of its candidates' pages, so a reader can
/// walk the series from the release back through every candidate (#5346). A release with no
/// candidate page is returned as it is. The line goes before the changelog table.
pub fn with_candidate_links(release: &str, version: Version, candidates: &[Version]) -> String {
    if candidates.is_empty() {
        return release.to_string();
    }
    let links: Vec<String> = candidates
        .iter()
        .map(|c| format!("[v{c}]({})", release_route(*c)))
        .collect();
    let line = format!(
        "The release candidates that led to v{version}: {}.\n\n",
        links.join(", ")
    );
    match release.find(TABLE) {
        Some(at) => format!("{}{line}{}", &release[..at], &release[at..]),
        None => release.to_string(),
    }
}

/// Refuse a change that cuts a release while increments are still pending: a change since `base` that
/// sets the workspace version to a release. What a pending file describes would ship without a
/// changelog row or an upgrade note, and without counting towards the release's number. The merge
/// queue runs this too, so it catches an increment that merged after the cut's pull request was
/// opened. A change that merges after the cut leaves the version alone and is not refused.
pub fn check_cut_against(root: &Path, base: &str) -> Result<(), Vec<String>> {
    let cargo = fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|e| vec![format!("cannot read Cargo.toml: {e}")])?;
    let version =
        parse_workspace_version(&cargo).ok_or("Cargo.toml has no [workspace.package] version");
    let version = version.map_err(|e| vec![e.to_string()])?;
    if version.dev {
        return Ok(());
    }
    let out = Command::new("git")
        .args(["show", &format!("{base}:Cargo.toml")])
        .current_dir(root)
        .output()
        .map_err(|e| vec![format!("cannot run git: {e}")])?;
    if !out.status.success() {
        return Err(vec![format!(
            "cannot read Cargo.toml at {base}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )]);
    }
    if parse_workspace_version(&String::from_utf8_lossy(&out.stdout)) == Some(version) {
        return Ok(());
    }
    let mut pending: Vec<String> = fs::read_dir(root.join("design/pending"))
        .and_then(|dir| {
            dir.map(|e| Ok(e?.file_name().to_string_lossy().into_owned()))
                .collect()
        })
        .map_err(|e: io::Error| vec![format!("cannot read design/pending: {e}")])?;
    pending.retain(|name| name.ends_with(".md") && name != "README.md");
    if pending.is_empty() {
        return Ok(());
    }
    pending.sort();
    Err(vec![format!(
        "this change cuts v{version}, and these increments are not stamped, so the release would \
         ship them unlisted: {}. Let the stamp consume them, then cut the release again from `main`.",
        pending.join(", ")
    )])
}

/// Cut the release for `version` in the tree at `root`: the release page, the emptied Unreleased
/// page, the index, the Upgrading page's heading, the shipped codes, the published route, and the Reference sidebar, which the
/// site's own generator writes (`node site/scripts/generate-sidebar.mjs`), so the entry is what the
/// docs build would produce. Returns the page's path and how many increments it holds. It writes
/// nothing when [`plan_cut`] refuses (a development version, an existing page, nothing to release,
/// no `node`); only the generator failing after the files are written leaves a partial
/// cut, and the error then says how to finish it.
pub fn apply_cut(
    root: &Path,
    version: Version,
    date: &str,
    codes: &[&str],
) -> Result<(String, usize), String> {
    let read = |rel: &str| {
        fs::read_to_string(root.join(rel)).map_err(|e| format!("cannot read {rel}: {e}"))
    };
    let write = |rel: &str, text: &str| {
        fs::write(root.join(rel), text).map_err(|e| format!("cannot write {rel}: {e}"))
    };
    let (page, done, rows) = plan_cut(root, version, date)?;
    let routes = with_route(&read(ROUTES_FILE)?, &release_route(version));
    let codes = with_shipped_codes(&read(SHIPPED_CODES)?, codes);
    write(&page, &done.release)?;
    write(UNRELEASED_PAGE, &done.unreleased)?;
    write(INDEX_PAGE, &done.index)?;
    write(UPGRADING_PAGE, &done.upgrading)?;
    write(SHIPPED_CODES, &codes)?;
    write(ROUTES_FILE, &routes)?;
    // The sidebar lists a release by reading the releases folder, so it is regenerated after the
    // page is written, by the generator the site's `--check` compares it with.
    let unfinished = |why: String| {
        format!(
            "{why}\nThe page, Unreleased, the index, Upgrading, the shipped codes and the route are written; \
             finish with `node {SIDEBAR_SCRIPT}` from the repository root, then check the cut with \
             `node site/scripts/check-release-cut.mjs {version}`."
        )
    };
    let out = Command::new("node")
        .arg(SIDEBAR_SCRIPT)
        .current_dir(root)
        .output()
        .map_err(|e| {
            unfinished(format!(
                "cannot run node to regenerate {REFERENCE_SIDEBAR}: {e}"
            ))
        })?;
    if !out.status.success() {
        return Err(unfinished(format!(
            "regenerating {REFERENCE_SIDEBAR} failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    Ok((page, rows))
}

/// Cut Unreleased into the release page for `version`, released on `date`
/// (`YYYY-MM-DD`). Refuses an Unreleased with no rows, as there is nothing to
/// release, unless the release ends a candidate series: `1.0.0` may be exactly
/// its last candidate.
///
/// `upgrading` is the Book's Upgrading page. When it has no entry for the increments being cut, the
/// release page says there is nothing to change, so a reader can tell that from a missing note (#5544).
pub fn cut(
    unreleased: &str,
    index: &str,
    upgrading: &str,
    version: Version,
    date: &str,
) -> Result<Cut, String> {
    let rows: Vec<&str> = unreleased.lines().filter(|l| l.starts_with(ROW)).collect();
    let ends_a_series =
        version.rc.is_none() && index.contains(&format!("\n| [v{}-rc.", version.release()));
    if rows.is_empty() && !ends_a_series {
        return Err(format!(
            "{UNRELEASED_PAGE} has no increments, so there is nothing to release"
        ));
    }
    let when = long_date(date).ok_or_else(|| format!("{date:?} is not a YYYY-MM-DD date"))?;
    let span = match rows.len() {
        0 => "no change since its last release candidate".to_string(),
        1 => "one increment".to_string(),
        n => format!("{n} increments"),
    };
    // A release also answers for its candidates: a reader moving from the last full release passes
    // over every one of them, though their rows are on the candidates' own pages.
    let of_a_candidate = |v: &Version| {
        version.rc.is_none()
            && v.rc.is_some()
            && (v.major, v.minor, v.patch) == (version.major, version.minor, version.patch)
    };
    let breaking = has_unreleased(upgrading)
        || parse_entries(upgrading).iter().any(|(v, _)| {
            of_a_candidate(v) || rows.iter().any(|r| row_version(r) == Some(&v.to_string()))
        });
    let to_change = if breaking {
        "See [Upgrading](/reference/upgrading/) for what to change when you move to it."
    } else if rows.is_empty() {
        "There is nothing to change when you move to it from the release before."
    } else if rows.len() == 1 {
        "This increment is not breaking: there is nothing to change when you move to it from the \
         release before."
    } else {
        "None of these increments is breaking: there is nothing to change when you move to it from \
         the release before."
    };
    let release = format!(
        "---\ntitle: v{version}\ndescription: The increments released in Bynk v{version}.\n---\n\
         Released on {when} as **v{version}**, with {span}.\n\
         {to_change}\n\n\
         {TABLE}\n{}\n",
        rows.join("\n")
    );
    let unreleased = format!(
        "---\ntitle: Unreleased\ndescription: The increments merged since the latest Bynk release.\n---\n\
         The increments merged since **v{version}**, the latest release. They ship in\n\
         the next one. Each increment's row, which names its pull request, is added here\n\
         soon after it merges.\n\n{TABLE}\n"
    );
    // Rows from when each increment had a version say where the range began; a release since then is
    // the one version in it.
    let range = match rows.last().and_then(|r| row_version(r)) {
        Some(oldest) if oldest != version.to_string() => format!("v{oldest} to v{version}"),
        _ => format!("v{version}"),
    };
    let index_row = format!(
        "| [v{version}](/reference/releases/{}/) | {when} | {range} | {} |",
        release_stem(version),
        rows.len()
    );
    let index = insert_after_table_separator(index, INDEX_ANCHOR, &[index_row])?;
    Ok(Cut {
        release,
        unreleased,
        index,
        upgrading: name_unreleased(upgrading, version),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn a_candidate_has_a_page_of_its_own_and_the_release_keeps_the_plain_one() {
        assert_eq!(release_stem(v("1.0.0-rc.1")), "v1-0-0-rc-1");
        assert_eq!(release_stem(v("1.0.0-rc.12")), "v1-0-0-rc-12");
        assert_eq!(release_stem(v("1.0.0")), "v1-0-0");
        assert_eq!(release_stem(v("0.639.1")), "v0-639-1");
        assert_eq!(
            release_route(v("1.0.0-rc.1")),
            "/reference/releases/v1-0-0-rc-1/"
        );
        assert_eq!(
            release_page(v("1.0.0-rc.2")),
            format!("{RELEASES_DIR}/v1-0-0-rc-2.md")
        );
    }

    #[test]
    fn a_release_links_each_of_its_candidates_pages() {
        let page = "---\ntitle: v1.0.0\n---\nReleased.\n\n| Change | Highlights |\n|---|---|\n| **v1.0.0** | x |\n";
        let out = with_candidate_links(page, v("1.0.0"), &[v("1.0.0-rc.1"), v("1.0.0-rc.3")]);
        assert!(
            out.contains(
                "The release candidates that led to v1.0.0: [v1.0.0-rc.1](/reference/releases/v1-0-0-rc-1/), [v1.0.0-rc.3](/reference/releases/v1-0-0-rc-3/).\n\n| Change |"
            ),
            "{out}"
        );
        // No candidate page, no line.
        assert_eq!(with_candidate_links(page, v("1.0.0"), &[]), page);
    }

    const INDEX: &str = "---\ntitle: Releases\n---\nIntro.\n\n\
        | Release | Released | Versions | Increments |\n|---|---|---|---|\n\
        | [v0.1.0](/reference/releases/v0-1-0/) | 1 January 2026 | v0.1.0 | 1 |\n";

    const NOTHING_BREAKS: &str = "<!-- stamp:breaking-entries -->\n\n## v0.1.0\n\nOld break.\n";

    #[test]
    fn a_cut_says_whether_there_is_anything_to_change() {
        let two = unreleased(&["| **v0.2.1** | Second |", "| **v0.2.0** | First |"]);
        let quiet = cut(&two, INDEX, NOTHING_BREAKS, v("0.2.1"), "2026-11-22").unwrap();
        assert!(
            quiet
                .release
                .contains("None of these increments is breaking: there is nothing to change"),
            "{}",
            quiet.release
        );
        assert!(!quiet.release.contains("/reference/upgrading/"));
        // A break in any increment of the range, not only the newest, brings the pointer back.
        let page = "<!-- stamp:breaking-entries -->\n\n## v0.2.0\n\nA break.\n";
        let breaks = cut(&two, INDEX, page, v("0.2.1"), "2026-11-22").unwrap();
        assert!(
            breaks
                .release
                .contains("See [Upgrading](/reference/upgrading/) for what to change"),
            "{}",
            breaks.release
        );
        // The release after a candidate that broke something points there too.
        let page = "<!-- stamp:breaking-entries -->\n\n## v0.2.0-rc.1\n\nA break.\n";
        let one = unreleased(&["| **v0.2.0** | Only |"]);
        let after = cut(&one, INDEX, page, v("0.2.0"), "2026-11-22").unwrap();
        assert!(
            after.release.contains("See [Upgrading]"),
            "{}",
            after.release
        );
        let single = cut(&one, INDEX, NOTHING_BREAKS, v("0.2.0"), "2026-11-22").unwrap();
        assert!(single.release.contains("This increment is not breaking"));
    }

    fn unreleased(rows: &[&str]) -> String {
        format!(
            "---\ntitle: Unreleased\n---\nSince v0.1.0.\n\n{TABLE}\n{}\n",
            rows.join("\n")
        )
    }

    #[test]
    fn shipped_codes_grow_sorted_and_never_lose_a_code() {
        let out = with_shipped_codes("code-b\ncode-a\n", &["code-c", "code-a"]);
        assert_eq!(out, "code-a\ncode-b\ncode-c\n");
    }

    #[test]
    fn a_cut_moves_every_row_and_empties_unreleased() {
        let page = unreleased(&["| **v0.2.1** | Second |", "| **v0.2.0** | First |"]);
        let cut = cut(&page, INDEX, NOTHING_BREAKS, v("0.2.1"), "2026-11-22").unwrap();
        assert!(cut.release.contains("title: v0.2.1"));
        assert!(
            cut.release
                .contains("Released on 22 November 2026 as **v0.2.1**")
        );
        assert!(cut.release.contains("with 2 increments."));
        assert!(
            cut.release
                .contains("| **v0.2.1** | Second |\n| **v0.2.0** | First |")
        );
        assert!(!cut.unreleased.contains(ROW), "{}", cut.unreleased);
        assert!(cut.unreleased.contains("since **v0.2.1**"));
        assert!(cut.unreleased.contains(TABLE));
    }

    #[test]
    fn a_cut_adds_the_release_to_the_top_of_the_index() {
        let page = unreleased(&["| **v0.2.0** | Only |"]);
        let cut = cut(&page, INDEX, NOTHING_BREAKS, v("0.2.0"), "2026-11-22").unwrap();
        let new = cut.index.find("[v0.2.0]").unwrap();
        let old = cut.index.find("[v0.1.0]").unwrap();
        assert!(new < old, "{}", cut.index);
        assert!(
            cut.index.contains(
                "| [v0.2.0](/reference/releases/v0-2-0/) | 22 November 2026 | v0.2.0 | 1 |"
            )
        );
        assert_eq!(
            release_page(v("0.2.0")),
            format!("{RELEASES_DIR}/v0-2-0.md")
        );
        assert!(cut.release.contains("with one increment."));
    }

    #[test]
    fn a_cut_names_what_was_unreleased() {
        let page = unreleased(&["| **#12** | Second |", "| **#11** | First |"]);
        let upgrading = "<!-- stamp:breaking-entries -->\n\n## Unreleased\n\nA break. (#11)\n\n## v0.1.0\n\nOld.\n";
        let done = cut(&page, INDEX, upgrading, v("0.2.0"), "2026-11-22").unwrap();
        assert!(
            done.release
                .contains("as **v0.2.0**, with 2 increments.\nSee [Upgrading]"),
            "{}",
            done.release
        );
        assert!(
            done.release
                .contains("| **#12** | Second |\n| **#11** | First |")
        );
        assert!(!done.unreleased.contains("#1"), "{}", done.unreleased);
        assert!(
            done.index.contains("| 22 November 2026 | v0.2.0 | 2 |"),
            "{}",
            done.index
        );
        assert!(
            done.upgrading.contains("## v0.2.0\n\nA break. (#11)")
                && !done.upgrading.contains("Unreleased"),
            "{}",
            done.upgrading
        );
    }

    #[test]
    fn a_release_may_be_exactly_its_last_candidate() {
        let index = INDEX.replace(
            "| [v0.1.0]",
            "| [v0.2.0-rc.1](/reference/releases/v0-2-0-rc-1/) | 2 January 2026 | v0.2.0-rc.1 | 3 |\n| [v0.1.0]",
        );
        let none = unreleased(&[]);
        let done = cut(&none, &index, NOTHING_BREAKS, v("0.2.0"), "2026-11-22").unwrap();
        assert!(
            done.release
                .contains("no change since its last release candidate"),
            "{}",
            done.release
        );
        // Another candidate, or another release, still needs something to ship.
        for other in ["0.2.0-rc.2", "0.3.0"] {
            assert!(cut(&none, &index, NOTHING_BREAKS, v(other), "2026-11-22").is_err());
        }
    }

    #[test]
    fn an_empty_unreleased_is_refused() {
        let err = cut(
            &unreleased(&[]),
            INDEX,
            NOTHING_BREAKS,
            v("0.2.0"),
            "2026-11-22",
        )
        .unwrap_err();
        assert!(err.contains("nothing to release"), "{err}");
    }

    #[test]
    fn an_index_without_its_table_is_refused() {
        let page = unreleased(&["| **v0.2.0** | Only |"]);
        assert!(
            cut(
                &page,
                "no table here",
                NOTHING_BREAKS,
                v("0.2.0"),
                "2026-11-22"
            )
            .is_err()
        );
    }

    const ROUTES: &str = "# Every page.\n#\n\n/\n/reference/releases/\n/reference/releases/v0-1-0/\n/reference/releases/v0-10-0/\n/reference/zz/\n";

    #[test]
    fn a_route_goes_in_its_sorted_place_and_only_once() {
        let r = with_route(ROUTES, &release_route(v("0.2.0")));
        let lines: Vec<&str> = r.lines().collect();
        let at = lines
            .iter()
            .position(|l| *l == "/reference/releases/v0-2-0/")
            .unwrap();
        assert_eq!(lines[at - 1], "/reference/releases/v0-10-0/", "{r}");
        assert_eq!(lines[at + 1], "/reference/zz/", "{r}");
        assert_eq!(with_route(&r, "/reference/releases/v0-2-0/"), r);
        assert!(
            r.ends_with('\n') && r.starts_with("# Every page.\n#\n\n/\n"),
            "{r}"
        );
    }

    #[test]
    fn a_route_that_sorts_last_is_appended() {
        let r = with_route(ROUTES, "/zzz/");
        assert!(r.ends_with("/reference/zz/\n/zzz/\n"), "{r}");
    }

    #[test]
    fn dates_read_the_british_way() {
        assert_eq!(long_date("2026-11-07").as_deref(), Some("7 November 2026"));
        assert_eq!(long_date("2026-13-01"), None);
        assert_eq!(civil_from_days(0), "1970-01-01");
        assert_eq!(civil_from_days(20_779), "2026-11-22");
    }
}
