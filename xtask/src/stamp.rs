//! The merge-time stamp (increment-allocation track, Slice 1).
//!
//! After a merge, [`plan`] reads the pending files and assigns the next ADR number(s) in merge
//! order, and [`apply`] materialises them: it inserts the changelog row(s), writes each
//! `design/decisions/NNNN-<slug>.md` and its index row, and deletes the consumed pending files.
//! Deleting what it consumes is what makes a re-run a no-op.
//!
//! It does not move the version. Only a release has one (release-versioning track, D1), so what the
//! stamp writes names the increment by its pull request, and [`next_release`] picks the number from
//! the ledger when a release is cut.

use crate::{Adr, Level, validated_pending_in};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A version `MAJOR.MINOR.PATCH`, a release candidate of one (`1.0.0-rc.2`, N from 1), or a
/// development build, which is what `main` reads between releases: `1.1.0-dev` on the way to
/// 1.1.0, or `1.0.0-rc.2.dev` after a candidate.
///
/// They order as semver orders pre-releases:
/// `1.0.0-rc.1 < 1.0.0-rc.1.dev < 1.0.0-rc.2 < 1.0.0 < 1.1.0-dev < 1.1.0-rc.1 < 1.1.0`. No other
/// pre-release form is used (design/bynk-release-discipline.md Part 4), so none is parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// The candidate number, for `X.Y.Z-rc.N`; `None` for the release `X.Y.Z`.
    pub rc: Option<u64>,
    /// Whether this is a development build and not something released.
    pub dev: bool,
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // `dev` alone comes before every candidate, and a release after them all.
        let stage = |v: &Version| match (v.rc, v.dev) {
            (None, true) => (0, 0, false),
            (Some(n), dev) => (1, n, dev),
            (None, false) => (2, 0, false),
        };
        (self.major, self.minor, self.patch, stage(self)).cmp(&(
            other.major,
            other.minor,
            other.patch,
            stage(other),
        ))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Version {
    /// The release a candidate or a development build leads to: `1.0.0-rc.2` → `1.0.0`. A release
    /// is itself.
    pub fn release(self) -> Version {
        Version {
            rc: None,
            dev: false,
            ..self
        }
    }

    /// What `main` reads once this has been released: `1.0.0-rc.2` → `1.0.0-rc.2.dev`, and
    /// `1.0.0` → `1.1.0-dev`. The next minor, not the next patch, so that a build of `main` is
    /// newer than any patch release cut meanwhile.
    pub fn development(self) -> Version {
        if self.rc.is_some() {
            return Version { dev: true, ..self };
        }
        Version {
            minor: self.minor + 1,
            patch: 0,
            dev: true,
            ..self
        }
    }

    /// Parse `X.Y.Z`, `X.Y.Z-rc.N`, or either's development form. Anything else is `None`: a
    /// different pre-release name, no number (`-rc1`), `-rc.0`, a leading zero (`-rc.01`) or a sign.
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim();
        let (core, pre) = match s.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (s, None),
        };
        let mut it = core.split('.');
        let major = it.next()?.parse().ok()?;
        let minor = it.next()?.parse().ok()?;
        let patch = it.next()?.parse().ok()?;
        if it.next().is_some() {
            return None;
        }
        let (rc, dev) = match pre {
            None => (None, false),
            Some("dev") => (None, true),
            Some(pre) => {
                let n = pre.strip_prefix("rc.")?;
                let (n, dev) = match n.strip_suffix(".dev") {
                    Some(n) => (n, true),
                    None => (n, false),
                };
                let value: u64 = n.parse().ok().filter(|v| *v >= 1)?;
                // Canonical digits only: `rc.01` and `rc.+1` are not the candidate `rc.1`.
                if n != value.to_string() {
                    return None;
                }
                (Some(value), dev)
            }
        };
        Some(Version {
            major,
            minor,
            patch,
            rc,
            dev,
        })
    }
}

/// The version to release next, from what `main` reads (`workspace`), the last stable release and
/// the ledger lines stamped since the previous tag (track D1.3):
///
/// - during a candidate series, the next candidate, whatever the levels;
/// - otherwise the version `main` leads to when any increment is `minor`, and the next patch of the
///   last stable release when none is. Such a minor is its first candidate, `1.1.0-rc.1`, when any
///   increment touches a surface that 1.0 promises (track D2.4).
///
/// Ending a series (`1.0.0-rc.4.dev` → `1.0.0`) is a decision, so it is named by hand and never
/// returned here.
pub fn next_release(
    workspace: Version,
    last_stable: Option<Version>,
    stamped: &[crate::stamped::Entry],
) -> Result<Version, String> {
    if !workspace.dev {
        return Err(format!(
            "the workspace version is v{workspace}, which is not a development version, so it \
             already names a release"
        ));
    }
    if stamped.is_empty() {
        return Err(
            "nothing has been stamped since the previous tag, so there is nothing to release"
                .into(),
        );
    }
    if let Some(n) = workspace.rc {
        return Ok(Version {
            rc: Some(n + 1),
            dev: false,
            ..workspace
        });
    }
    // A line from before the ledger recorded a level counts as `minor`: the safe reading.
    if stamped.iter().any(|e| e.level != Some(Level::Patch)) {
        use crate::surface::Surface::{Foundations, StableCore, StablePlatform, State};
        let promised = [Foundations, StableCore, StablePlatform, State];
        let touches = stamped
            .iter()
            .any(|e| e.surface.iter().any(|s| promised.contains(s)));
        return Ok(Version {
            rc: touches.then_some(1),
            dev: false,
            ..workspace
        });
    }
    let last = last_stable.ok_or("no earlier release is tagged, so there is none to patch")?;
    Ok(Version {
        patch: last.patch + 1,
        ..last
    })
}

/// The version the maintainer names for a release, given the `next` one the increments call for. It is
/// never earlier: a patch release would then carry what only a minor one may. Nor is it past the
/// versions that can follow, because a slip such as `1.30.0` could never be taken back from the
/// registries: it is `next`'s own number, the one `main` is working towards, or the next major, as the
/// release or as the next candidate for it.
pub fn named_release(
    name: &str,
    workspace: Version,
    next: Version,
    tags: &[String],
) -> Result<Version, String> {
    let named = Version::parse(name)
        .filter(|v| !v.dev)
        .ok_or_else(|| format!("`{name}` is neither X.Y.Z nor X.Y.Z-rc.N"))?;
    if tags.iter().any(|t| *t == format!("v{named}")) {
        return Err(format!(
            "v{named} is already tagged. If its publishing failed, re-run the failed jobs of its \
             release run"
        ));
    }
    if named < next {
        return Err(format!(
            "v{named} is earlier than v{next}, which the increments since the last release call for"
        ));
    }
    let number = |v: Version| (v.major, v.minor, v.patch);
    let (this, coming) = (number(workspace), (workspace.major + 1, 0, 0));
    let follows = [number(next), this, coming].contains(&number(named));
    let candidate = match named.rc {
        None => true,
        Some(n) if number(named) == number(next) => Some(n) == next.rc,
        Some(n) => n == 1,
    };
    if !follows || !candidate {
        return Err(format!(
            "v{named} skips past what can follow: v{next}, {}.{}.{} or {}.0.0, or the next \
             candidate for one of them",
            this.0, this.1, this.2, coming.0
        ));
    }
    Ok(named)
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        match (self.rc, self.dev) {
            (None, false) => Ok(()),
            (None, true) => write!(f, "-dev"),
            (Some(n), false) => write!(f, "-rc.{n}"),
            (Some(n), true) => write!(f, "-rc.{n}.dev"),
        }
    }
}

/// One pending increment to stamp.
#[derive(Debug)]
pub struct Stamped {
    /// The hash of the pending file's bytes, which the ledger records (#4319).
    pub hash: String,
    /// The pending file that produced this (relative name under `design/pending/`).
    pub file: String,
    /// The PR that added the pending file to `main`, read from that commit's subject, if git
    /// history has it. A batch of several increments gets each one's own PR this way.
    pub pr: Option<u32>,
    pub changelog: String,
    pub adrs: Vec<Adr>,
    /// Greenfield reference rule ids this increment closes (#1001) — already
    /// validated (syntax and existence) by `validated_pending_in`.
    pub closes_rule: Vec<String>,
    /// Gated greenfield-status probes this increment acknowledges moving — the
    /// stamp rewrites only these rows of the table.
    pub probes: Vec<String>,
    /// Growth probes this increment raises, with reasons (#3679); the stamp
    /// records each actual rise in `design/greenfield-status-raises.md`.
    pub raises: Vec<crate::Raise>,
    /// The increment's breaking-change note (#3178), if it declared one; the
    /// stamp writes it, under **Unreleased**, into the Book's
    /// `reference/upgrading.md`, with the reason the promise allowed it.
    pub breaking: Option<String>,
    /// The declared bump level and the tiers of the promise, for the ledger.
    pub level: Level,
    pub surface: Vec<crate::surface::Surface>,
}

impl Stamped {
    /// The pending file's slug.
    pub fn slug(&self) -> &str {
        self.file.strip_suffix(".md").unwrap_or(&self.file)
    }

    /// What names this increment in the rows and notes the stamp writes: its pull request `pr`, or
    /// its slug when that is not known.
    pub fn label(&self, pr: Option<u32>) -> String {
        pr.map_or_else(|| self.slug().to_string(), |n| format!("#{n}"))
    }
}

/// A pending file whose slug and content the ledger already holds (#4319).
#[derive(Debug)]
pub struct AlreadyStamped {
    pub file: String,
    pub entry: crate::stamped::Entry,
}

/// The full stamp plan for the pending files present.
#[derive(Debug)]
pub struct Plan {
    pub increments: Vec<Stamped>,
    /// Pending files the ledger says the stamp has already consumed (#4319). Nothing is assigned to them:
    /// `apply` deletes them and says so.
    pub already_stamped: Vec<AlreadyStamped>,
    /// The next free ADR number, for materialisation.
    pub first_adr_number: u32,
    /// Growth-probe rises measured at stamp time (committed row before the stamp
    /// to the live reading), filled by the CLI after [`plan`] (which reads no
    /// probes). A raise an increment declares is ledgered only if its probe
    /// appears here; empty means no growth probe rose.
    pub growth_rises: Vec<crate::greenfield_status::GrowthRise>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.increments.is_empty()
    }

    /// Nothing to stamp and nothing stale to remove.
    pub fn has_nothing(&self) -> bool {
        self.increments.is_empty() && self.already_stamped.is_empty()
    }
}

/// Build the plan for `root`: read the pending files, in merge order (see [`merge_order`]).
/// Returns validation errors verbatim, and refuses while the workspace version names a release that
/// has been cut: `main` was not moved to its development version, and what merged since is not in
/// that release.
pub fn plan(root: &Path) -> Result<Plan, Vec<String>> {
    let cargo = root.join("Cargo.toml");
    let cargo_src = fs::read_to_string(&cargo)
        .map_err(|e| vec![format!("cannot read {}: {e}", cargo.display())])?;
    let workspace = parse_workspace_version(&cargo_src)
        .ok_or_else(|| vec![format!("no `version = \"X.Y.Z\"` in {}", cargo.display())])?;

    let mut pending = validated_pending_in(root)?;
    let cut = !workspace.dev
        && root
            .join(crate::release_pages::release_page(workspace))
            .exists();
    if cut && !pending.is_empty() {
        return Err(vec![format!(
            "v{workspace} has been cut, so what merged since is not in it. Move main to its \
             development version first: `scripts/bump-version.sh {}`",
            workspace.development()
        )]);
    }
    let order = merge_order(root);
    // Oldest addition first. `sort_by_key` is stable, so files git does not know (no history, or
    // not yet committed) keep their filename order, after every file it does.
    pending.sort_by_key(|(file, _)| match order.get(file.as_str()) {
        Some(m) => (0, std::cmp::Reverse(m.rank)),
        None => (1, std::cmp::Reverse(0)),
    });
    let first_adr_number = next_adr_number(root).map_err(|e| {
        vec![format!(
            "cannot scan {}: {e}",
            root.join("design/decisions").display()
        )]
    })?;

    let ledger = crate::stamped::read(root).map_err(|e| {
        vec![format!(
            "cannot read {}: {e}",
            root.join(crate::stamped::LEDGER_PATH).display()
        )]
    })?;
    let mut increments = Vec::new();
    let mut already_stamped = Vec::new();
    for (file, p) in pending {
        // A file the ledger holds (same slug, same bytes) was consumed by an earlier stamp and
        // came back on a branch. It is not stamped again (#4319).
        let bytes = fs::read(root.join("design/pending").join(&file))
            .map_err(|e| vec![format!("{file}: cannot read: {e}")])?;
        let hash = crate::stamped::content_hash(&bytes);
        let slug = file.strip_suffix(".md").unwrap_or(&file);
        // The ledger first; then git history, for a stamp made before the ledger held it.
        let known = crate::stamped::find(&ledger, slug, &hash)
            .cloned()
            .or_else(|| crate::stamped::find_in_git_history(root, &file, &hash));
        if let Some(entry) = known {
            already_stamped.push(AlreadyStamped { file, entry });
            continue;
        }
        let breaking = p.upgrading_note();
        let pr = order.get(file.as_str()).and_then(|m| m.pr);
        increments.push(Stamped {
            hash,
            pr,
            file,
            changelog: p.changelog,
            adrs: p.adrs,
            closes_rule: p.closes_rule,
            probes: p.probes,
            raises: p.raises,
            breaking,
            level: p.level,
            surface: p.surface,
        });
    }

    Ok(Plan {
        increments,
        already_stamped,
        first_adr_number,
        growth_rises: Vec::new(),
    })
}

/// Where a pending file was added on `main`'s first-parent line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Added {
    /// 0 for the newest adding commit, rising with age.
    pub rank: usize,
    /// The PR named in that commit's subject (`… (#1234)`), if any.
    pub pr: Option<u32>,
}

/// The merge order of the pending files, from git: for each file under `design/pending/`, the
/// most recent commit on `main`'s first-parent line that added it (#4319 cut-over).
///
/// Numbering in filename order was a fair proxy while each merge got its own stamp run, so a
/// plan held one file. A batched stamp holds many, and filename order (`l11-…` before `l2-…`)
/// would hand out ADR numbers in an order unrelated to when the increments merged. Empty when git
/// or the history is unavailable, which leaves the caller's filename order in place.
pub fn merge_order(root: &Path) -> std::collections::HashMap<String, Added> {
    let mut order = std::collections::HashMap::new();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .ok()
            .filter(|out| out.status.success())
    };
    // In a shallow clone the boundary commit looks like a root that added every file present
    // there, which would give them all its PR and one rank. Filename order is the honest answer.
    match git(&["rev-parse", "--is-shallow-repository"]) {
        Some(out) if String::from_utf8_lossy(&out.stdout).trim() == "false" => {}
        _ => return order,
    }
    let Some(out) = git(&[
        "log",
        "--first-parent",
        "--diff-merges=first-parent",
        // Independent of `diff.renames`: a renamed pending file is an addition here.
        "--no-renames",
        "--diff-filter=A",
        "--format=%x01%s",
        "--name-only",
        "--",
        "design/pending",
    ]) else {
        return order;
    };
    parse_merge_order(&String::from_utf8_lossy(&out.stdout), &mut order);
    order
}

/// Parse `git log --format=%x01%s --name-only` output, newest commit first, into `order`. A file
/// added more than once keeps its newest addition: that is the copy now pending.
fn parse_merge_order(log: &str, order: &mut std::collections::HashMap<String, Added>) {
    for (rank, commit) in log.split('\u{1}').filter(|c| !c.is_empty()).enumerate() {
        let mut lines = commit.lines();
        let subject = lines.next().unwrap_or_default();
        let pr = crate::pr_number_from_subject(subject.trim());
        for path in lines {
            let Some(file) = path.trim().strip_prefix("design/pending/") else {
                continue;
            };
            if file.contains('/') || !file.ends_with(".md") {
                continue;
            }
            order.entry(file.to_string()).or_insert(Added { rank, pr });
        }
    }
}

/// Apply `plan` to `root`: write ADR files + index rows, insert changelog rows,
/// then delete the consumed pending files. The workspace version is not touched.
///
/// The whole thing is transactional. Every write is *staged* in memory first —
/// the changelog and index edits are computed, ADR contents rendered, and any
/// ADR-number collision detected — before a single byte hits disk, so a
/// malformed table or a stale number fails with nothing written. During the
/// commit phase the tree is mutated in a fixed order (ADR files, changelog,
/// index, the ledgers); if any step fails, the tree is *rolled back*
/// to its pre-apply state — the edited docs restored and the freshly written
/// ADR files removed. Only once everything has succeeded are the consumed
/// pending files deleted.
///
/// This is what makes a re-run safe: a failed run leaves the pending files intact
/// *and* no partial changelog/ADR edits behind, so a retry recomputes the
/// identical plan rather than duplicating rows or re-numbering ADRs past the
/// files a previous attempt wrote.
///
/// `pr_number` is the PR
/// whose merge triggered *this run*, if it could be recovered from the
/// triggering commit message (#1001) — `None` records a ledger row without
/// one (e.g. a local `stamp --apply` run outside CI) rather than guessing.
/// Only trusted for a single-increment plan: a multi-increment run (a prior
/// run's failed push left its pending file for this one to pick up) has no
/// way to tell which increment the recovered number actually belongs to, so
/// every row in that case gets a blank cell instead of one confidently wrong
/// number applied to increments from different PRs.
pub fn apply(root: &Path, plan: &Plan, pr_number: Option<u32>) -> io::Result<()> {
    if plan.is_empty() {
        // Nothing to stamp, but a stale copy of a consumed file still goes (#4319).
        return remove_already_stamped(root, plan);
    }

    let decisions = root.join("design/decisions");
    // The changelog rows go to the Book's Unreleased page; `cargo xtask
    // release-page` later cuts them into a release's page (#3868).
    let changelog_path = root.join(crate::release_pages::UNRELEASED_PAGE);
    let readme_path = decisions.join("README.md");
    let rule_ledger_path = root.join("design/greenfield-status-rules.md");
    let raise_ledger_path = root.join(RAISE_LEDGER_PATH);
    let upgrading_path = root.join(crate::release_notes::UPGRADING_PAGE);

    // `pr_number` names the PR whose merge triggered *this run*, not any one
    // increment in `plan` — those are usually the same increment, but not
    // always: a stamp run that exhausts its push retries (`stamp.yml`) exits
    // without consuming its pending file, so the *next* run's plan can carry
    // two increments from two different PRs. Attributing both to the second
    // PR would be a confidently wrong provenance record — worse than the
    // blank cell this design already accepts for "couldn't recover a PR
    // number" — so the recovered number is only trusted when it can only mean
    // one increment.
    let ledger_pr_number = if plan.increments.len() == 1 {
        pr_number
    } else {
        None
    };

    // --- Stage: compute every write in memory. Nothing is on disk yet, so a
    // fault here (a missing table anchor, an ADR-number collision) aborts with
    // the tree untouched. ---
    let mut number = plan.first_adr_number;
    let mut adr_files: Vec<(PathBuf, String)> = Vec::new();
    let mut changelog_rows = Vec::new();
    let mut index_rows = Vec::new();
    let mut rule_ledger_rows_all = Vec::new();
    let mut raise_ledger_rows_all = Vec::new();
    let mut upgrading_notes = Vec::new();
    let mut stamped_lines: Vec<String> = Vec::new();
    for inc in &plan.increments {
        let first_number = number;
        // The increment's own PR, from the commit that added its pending file, before the run's.
        let pr = inc.pr.or(ledger_pr_number);
        let label = inc.label(pr);
        for adr in &inc.adrs {
            let path = decisions.join(format!("{number:04}-{}.md", adr.slug));
            // Refuse to clobber an ADR that already exists: a number that is not
            // actually free (e.g. debris from a prior partial run) must surface,
            // not be silently overwritten and the series restarted.
            if path.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!(
                        "ADR {} already exists — refusing to overwrite",
                        path.display()
                    ),
                ));
            }
            adr_files.push((path, adr_file_contents(number, adr, &label)));
            index_rows.push(index_row(number, adr, &label));
            number += 1;
        }
        stamped_lines.push(stamped_ledger_line(inc, pr, first_number..number));
        changelog_rows.push(changelog_row(&label, &inc.changelog));
        rule_ledger_rows_all.extend(rule_ledger_rows(inc, pr));
        raise_ledger_rows_all.extend(raise_ledger_rows(inc, &plan.growth_rises, pr));
        if let Some(note) = &inc.breaking {
            upgrading_notes.push(crate::release_notes::unreleased_note(note, &label));
        }
    }

    // Newest on top: the highest number is applied last, so reverse the
    // ascending lists before prepending them as a block.
    changelog_rows.reverse();
    index_rows.reverse();
    rule_ledger_rows_all.reverse();
    raise_ledger_rows_all.reverse();

    let changelog_before = fs::read_to_string(&changelog_path)?;
    let changelog_after = insert_after_table_separator(
        &changelog_before,
        crate::release_pages::ROWS_ANCHOR,
        &changelog_rows,
    )
    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    // Only touch the index when there are ADRs to add; `None` means "leave it".
    let readme_edit = if index_rows.is_empty() {
        None
    } else {
        let before = fs::read_to_string(&readme_path)?;
        let after = insert_after_table_separator(&before, "| # | Decision |", &index_rows)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Some((before, after))
    };

    // Only touch the ledger when some increment actually closes a rule.
    // Unlike the changelog/index, this file may not exist yet — no increment
    // has ever cited `closes_rule` before #1001 — so a missing file synthesises
    // a fresh header rather than erroring; `ledger_before` stays `None` in that
    // case so a rollback removes the file instead of restoring stale content.
    let ledger_existed = rule_ledger_path.exists();
    let ledger_edit = if rule_ledger_rows_all.is_empty() {
        None
    } else {
        let ledger_before = if ledger_existed {
            Some(fs::read_to_string(&rule_ledger_path)?)
        } else {
            None
        };
        let base = ledger_before
            .clone()
            .unwrap_or_else(|| RULE_LEDGER_HEADER.to_string());
        let after = insert_after_table_separator(&base, "| Rule |", &rule_ledger_rows_all)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Some((ledger_before, after))
    };

    // Same shape for the raise ledger: touched only when a declared raise
    // actually happened, synthesised on first use, removed on rollback if new.
    let raise_existed = raise_ledger_path.exists();
    let raise_edit = if raise_ledger_rows_all.is_empty() {
        None
    } else {
        let before = if raise_existed {
            Some(fs::read_to_string(&raise_ledger_path)?)
        } else {
            None
        };
        let base = before
            .clone()
            .unwrap_or_else(|| RAISE_LEDGER_HEADER.to_string());
        let after = insert_after_table_separator(&base, "| Probe |", &raise_ledger_rows_all)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Some((before, after))
    };

    // Only touch the upgrading page when some increment declared `breaking:` —
    // a tree whose increments break nothing never needs the page to exist, which
    // keeps the stamp backward-compatible with fixtures and forks that lack it.
    let upgrading_edit = if upgrading_notes.is_empty() {
        None
    } else {
        let before = fs::read_to_string(&upgrading_path)?;
        let after = crate::release_notes::add_unreleased_notes(&before, &upgrading_notes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Some((before, after))
    };

    // The stamped-files ledger (#4319): every increment stamped here is recorded, so a stale copy
    // of its pending file is never stamped again. Synthesised on first use, restored or removed
    // on rollback like the other ledgers.
    let stamped_path = root.join(crate::stamped::LEDGER_PATH);
    let stamped_before = fs::read_to_string(&stamped_path).ok();
    let stamped_after =
        crate::stamped::appended(stamped_before.as_deref().unwrap_or(""), &stamped_lines);

    // --- Commit: mutate the tree. Track what we write so a mid-flight failure
    // can be unwound. ---
    let mut written_adrs: Vec<PathBuf> = Vec::new();
    let commit = (|| -> io::Result<()> {
        for (path, contents) in &adr_files {
            fs::write(path, contents)?;
            written_adrs.push(path.clone());
        }
        fs::write(&changelog_path, &changelog_after)?;
        if let Some((_, after)) = &readme_edit {
            fs::write(&readme_path, after)?;
        }
        if let Some((_, after)) = &ledger_edit {
            fs::write(&rule_ledger_path, after)?;
        }
        if let Some((_, after)) = &raise_edit {
            fs::write(&raise_ledger_path, after)?;
        }
        if let Some((_, after)) = &upgrading_edit {
            fs::write(&upgrading_path, after)?;
        }
        fs::write(&stamped_path, &stamped_after)
    })();

    if let Err(e) = commit {
        // Roll back, best effort: restore the edited docs to their pre-apply
        // bytes and delete the ADR files we created. The pending files were not
        // touched (they are consumed only below), so the run is a clean retry.
        let _ = fs::write(&changelog_path, &changelog_before);
        if let Some((before, _)) = &readme_edit {
            let _ = fs::write(&readme_path, before);
        }
        if let Some((before, _)) = &upgrading_edit {
            let _ = fs::write(&upgrading_path, before);
        }
        if let Some((before, _)) = &ledger_edit {
            match before {
                Some(orig) => {
                    let _ = fs::write(&rule_ledger_path, orig);
                }
                None => {
                    let _ = fs::remove_file(&rule_ledger_path);
                }
            }
        }
        if let Some((before, _)) = &raise_edit {
            match before {
                Some(orig) => {
                    let _ = fs::write(&raise_ledger_path, orig);
                }
                None => {
                    let _ = fs::remove_file(&raise_ledger_path);
                }
            }
        }
        match &stamped_before {
            Some(orig) => {
                let _ = fs::write(&stamped_path, orig);
            }
            None => {
                let _ = fs::remove_file(&stamped_path);
            }
        }
        for path in &written_adrs {
            let _ = fs::remove_file(path);
        }
        return Err(e);
    }

    // Consume last: delete each pending file only once everything else has
    // succeeded, so a re-run finds nothing to do.
    for inc in &plan.increments {
        fs::remove_file(root.join("design/pending").join(&inc.file))?;
    }
    remove_already_stamped(root, plan)
}

/// The ledger line for an increment given the ADR numbers in `adrs`.
fn stamped_ledger_line(inc: &Stamped, pr: Option<u32>, adrs: std::ops::Range<u32>) -> String {
    let numbers: Vec<u32> = adrs.collect();
    crate::stamped::line(
        inc.slug(),
        &inc.hash,
        &pr.map_or_else(|| "-".to_string(), |n| format!("#{n}")),
        &numbers,
        &inc.level,
        &inc.surface,
    )
}

/// Delete the pending files the ledger says were already stamped, saying which and why (#4319).
fn remove_already_stamped(root: &Path, plan: &Plan) -> io::Result<()> {
    for stale in &plan.already_stamped {
        println!(
            "stamp: {} was already stamped as {} — removing the stale copy, assigning nothing",
            stale.file,
            stale.entry.name()
        );
        fs::remove_file(root.join("design/pending").join(&stale.file))?;
    }
    Ok(())
}

// --- Pure rendering / parsing helpers (unit-tested without the filesystem) ---

/// The `[workspace.package] version = "X.Y.Z"` from a `Cargo.toml`. Scoped to
/// the `[workspace.package]` section: the first line-anchored `version = "..."`
/// *within that table*, not a `version` under some other section (e.g. a stray
/// top-level `[package]`) nor the inline `version = "..."` inside a dependency
/// spec — the same value `bump-version.sh` rewrites.
pub fn parse_workspace_version(cargo_toml: &str) -> Option<Version> {
    let mut in_section = false;
    for line in cargo_toml.lines() {
        let trimmed = line.trim();
        // A `[section]` header ends the previous table and opens a new one.
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_section = trimmed == "[workspace.package]";
            continue;
        }
        if in_section
            && let Some(value) = line
                .strip_prefix("version = \"")
                .and_then(|r| r.strip_suffix('"'))
        {
            return Version::parse(value);
        }
    }
    None
}

/// The next free ADR number: one past the highest `NNNN-*.md` in
/// `design/decisions`. Errors if the directory can't be read — a swallowed
/// failure would silently default to `1` and restart the ADR series.
pub fn next_adr_number(root: &Path) -> io::Result<u32> {
    let dir = root.join("design/decisions");
    let mut max = 0;
    for entry in fs::read_dir(&dir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let bytes = name.as_bytes();
        let is_adr = name.ends_with(".md")
            && bytes.len() > 5
            && bytes[4] == b'-'
            && bytes[..4].iter().all(u8::is_ascii_digit);
        if is_adr && let Ok(n) = name[..4].parse::<u32>() {
            max = max.max(n);
        }
    }
    Ok(max + 1)
}

/// The changelog table row for a stamped increment.
pub fn changelog_row(label: &str, blurb: &str) -> String {
    format!("| **{label}** | {blurb} |")
}

/// The `design/decisions/NNNN-<slug>.md` file contents: a `# NNNN — <title>`
/// heading, a status line naming the increment, then the body verbatim.
pub fn adr_file_contents(number: u32, adr: &Adr, label: &str) -> String {
    format!(
        "# {number:04} — {title}\n\n- **Status:** {status} ({label})\n\n{body}\n",
        title = adr.title,
        status = adr.status(),
        body = adr.body,
    )
}

/// The `design/decisions/README.md` index row for a materialised ADR.
pub fn index_row(number: u32, adr: &Adr, label: &str) -> String {
    format!(
        "| [{number:04}]({number:04}-{slug}.md) | **{title}** ({label}) — {summary} | {status} ({label}) |",
        slug = adr.slug,
        title = adr.title,
        summary = adr.summary(),
        status = adr.status(),
    )
}

/// The header `design/greenfield-status-rules.md` is synthesised with the first
/// time any increment closes a rule — this file has no other reason to exist,
/// so `apply` doesn't require it pre-created the way it does the changelog and
/// the decisions index.
const RULE_LEDGER_HEADER: &str = "<!-- GENERATED, APPEND-ONLY — written by `cargo xtask stamp \
--apply` (xtask/src/stamp.rs) at merge, one row per rule id an increment cites in its \
`closes_rule` frontmatter (#1001).\n     Read by `cargo xtask greenfield-status` to populate \
the reference's rule-citation surface. Do not hand-edit. -->\n\n# Rules closed\n\n\
| Rule | Version | PR | Changelog |\n|---|---|---|---|\n";

/// One `design/greenfield-status-rules.md` row per rule id `inc` closes — empty
/// if `inc.closes_rule` is empty. The version cell is empty (`—`): an increment has none. `pr` renders as `#NNNN`, or the empty string
/// when it couldn't be recovered (kept as an empty cell, not a placeholder like
/// `"unknown"`, so the table stays a clean Markdown grid either way).
pub fn rule_ledger_rows(inc: &Stamped, pr: Option<u32>) -> Vec<String> {
    let pr_cell = pr.map(|n| format!("#{n}")).unwrap_or_default();
    inc.closes_rule
        .iter()
        .map(|rule| format!("| {rule} | — | {pr_cell} | {} |", inc.changelog))
        .collect()
}

/// Where the raise ledger lives, relative to the repo root.
pub const RAISE_LEDGER_PATH: &str = "design/greenfield-status-raises.md";

/// The header `design/greenfield-status-raises.md` is synthesised with the first
/// time an increment raises a growth probe (#3679, ADR 0389/0390 amended).
const RAISE_LEDGER_HEADER: &str = "<!-- GENERATED, APPEND-ONLY — written by `cargo xtask stamp \
--apply` (xtask/src/stamp.rs) at merge, one row per growth probe an increment raises with its \
`raises` frontmatter (#3679).\n     `from` is the probe's committed leading count before the \
stamp and `to` the live count the stamp commits; a PR that moves no growth probe upward writes \
nothing here. Do not hand-edit. -->\n\n# Growth-probe raises\n\n\
| Probe | From | To | Version | PR | Reason |\n|---|---|---|---|---|---|\n";

/// One `design/greenfield-status-raises.md` row per growth probe `inc` raises
/// *and* that actually rose (`rises`: the committed row before the stamp to the
/// live reading). A declared raise whose probe did not rise is a stale
/// declaration and records nothing. When one stamp run covers several
/// increments that raise the same probe, each row carries the run's whole
/// from/to, since the stamp reads the probes once. `pr` as in
/// [`rule_ledger_rows`].
pub fn raise_ledger_rows(
    inc: &Stamped,
    rises: &[crate::greenfield_status::GrowthRise],
    pr: Option<u32>,
) -> Vec<String> {
    let pr_cell = pr.map(|n| format!("#{n}")).unwrap_or_default();
    inc.raises
        .iter()
        .filter_map(|raise| {
            let rise = rises.iter().find(|r| r.probe == raise.probe)?;
            Some(format!(
                "| {} | {} | {} | — | {pr_cell} | {} |",
                raise.probe, rise.from, rise.to, raise.reason
            ))
        })
        .collect()
}

/// Insert `rows` (already newest-first) immediately after the separator line of
/// the table whose header row contains `header_anchor` (e.g. `"| Version |"`).
/// Anchoring on the header — rather than the first separator in the file — keeps
/// the insert correct if another table (a legend, say) is ever added above.
pub fn insert_after_table_separator(
    md: &str,
    header_anchor: &str,
    rows: &[String],
) -> Result<String, String> {
    if rows.is_empty() {
        return Ok(md.to_string());
    }
    let mut out = Vec::new();
    let mut seen_header = false;
    let mut inserted = false;
    for line in md.lines() {
        out.push(line.to_string());
        if inserted {
            continue;
        }
        if !seen_header {
            seen_header = line.contains(header_anchor);
        } else if is_table_separator(line) {
            out.extend(rows.iter().cloned());
            inserted = true;
        }
    }
    if !inserted {
        return Err(format!(
            "no table with header {header_anchor:?} (and a `|---|` separator) to insert after"
        ));
    }
    // Preserve a trailing newline if the input had one.
    let mut joined = out.join("\n");
    if md.ends_with('\n') {
        joined.push('\n');
    }
    Ok(joined)
}

/// A Markdown table separator row — `|`, `-`, `:` and spaces only, with at least
/// one `-`.
fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.contains('-') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adr(slug: &str, title: &str) -> Adr {
        Adr {
            slug: slug.into(),
            title: title.into(),
            summary: None,
            status: None,
            body: "**Decision.** Do the thing.".into(),
        }
    }

    #[test]
    fn merge_order_ranks_newest_addition_first_and_reads_each_pr() {
        // `git log` lists the newest commit first. `b.md` was added, consumed, then added again:
        // the pending copy is the newer one, from #12.
        let log = "\u{1}Third (#12)\n\ndesign/pending/b.md\n\u{1}Second (#11)\n\ndesign/pending/a.md\ndesign/pending/README.md\n\u{1}chore(stamp): assign version + ADR number(s) on merge\n\ndesign/pending/c.md\n\u{1}First (#10)\n\ndesign/pending/b.md\n";
        let mut order = std::collections::HashMap::new();
        parse_merge_order(log, &mut order);
        assert_eq!(
            order["b.md"],
            Added {
                rank: 0,
                pr: Some(12)
            }
        );
        assert_eq!(
            order["a.md"],
            Added {
                rank: 1,
                pr: Some(11)
            }
        );
        assert_eq!(order["c.md"], Added { rank: 2, pr: None });
        // README.md is listed like any .md; `validated_pending_in` never offers it, so its entry
        // is harmless.
        assert_eq!(order.len(), 4);
    }

    fn stamped_with_raises(raises: Vec<crate::Raise>) -> Stamped {
        Stamped {
            hash: String::new(),
            file: "x.md".into(),
            pr: None,
            changelog: "c".into(),
            adrs: vec![],
            closes_rule: vec![],
            probes: vec![],
            raises,
            breaking: None,
            level: Level::Patch,
            surface: vec![crate::surface::Surface::Internal],
        }
    }

    #[test]
    fn raise_ledger_rows_record_only_actual_rises() {
        use crate::greenfield_status::GrowthRise;
        let inc = stamped_with_raises(vec![
            crate::Raise {
                probe: "ts_writes".into(),
                reason: "no typed node for Y yet (#1)".into(),
            },
            crate::Raise {
                probe: "ts_any".into(),
                reason: "stale declaration".into(),
            },
        ]);
        let rises = [GrowthRise {
            probe: "ts_writes",
            from: 1502,
            to: 1510,
        }];
        assert_eq!(
            raise_ledger_rows(&inc, &rises, Some(42)),
            vec!["| ts_writes | 1502 | 1510 | — | #42 | no typed node for Y yet (#1) |"]
        );
        // No PR recovered: an empty cell, not a placeholder.
        assert!(raise_ledger_rows(&inc, &rises, None)[0].contains("| — |  |"));
        assert!(raise_ledger_rows(&inc, &[], Some(42)).is_empty());
        assert!(raise_ledger_rows(&stamped_with_raises(vec![]), &rises, None).is_empty());
    }

    #[test]
    fn raise_ledger_header_has_the_anchored_table() {
        let row = "| ts_any | 1 | 2 | — |  | why |".to_string();
        let out = insert_after_table_separator(
            RAISE_LEDGER_HEADER,
            "| Probe |",
            std::slice::from_ref(&row),
        )
        .unwrap();
        assert!(out.trim_end().ends_with(&row));
    }

    #[test]
    fn parse_reads_a_release_and_a_release_candidate() {
        let release = Version::parse("1.0.0").unwrap();
        assert_eq!(release.rc, None);
        let rc = Version::parse("1.0.0-rc.1").unwrap();
        assert_eq!((rc.major, rc.minor, rc.patch, rc.rc), (1, 0, 0, Some(1)));
        assert_eq!(Version::parse(" 1.0.0-rc.12\n").unwrap().rc, Some(12));
        for v in [
            "1.0.0",
            "0.185.1",
            "1.0.0-rc.1",
            "2.3.4-rc.20",
            "1.1.0-dev",
            "1.0.0-rc.27.dev",
        ] {
            assert_eq!(Version::parse(v).unwrap().to_string(), v, "{v} round-trips");
        }
    }

    #[test]
    fn parse_refuses_what_is_not_a_release_or_a_candidate() {
        for bad in [
            "1.0",
            "1.0.0.0",
            "1.0.0-",
            "1.0.0-rc",
            "1.0.0-rc.",
            "1.0.0-rc1",
            "1.0.0-rc.0",
            "1.0.0-rc.01",
            "1.0.0-rc.+1",
            "1.0.0-rc.1.2",
            "1.0.0-beta.1",
            "1.0.0-alpha",
            "1.0.0+build",
            "v1.0.0",
            "1.0.0-rc.1-x",
            "1.0.0-dev.1",
            "1.0.0-dev.rc.1",
            "1.0.0-rc.dev",
            "1.0.0-rc.1.dev.2",
            "",
        ] {
            assert!(Version::parse(bad).is_none(), "{bad:?} is not a version");
        }
    }

    #[test]
    fn candidates_sort_before_their_release_and_in_order() {
        let v = |s: &str| Version::parse(s).unwrap();
        assert!(v("1.0.0-rc.1") < v("1.0.0-rc.2"));
        assert!(v("1.0.0-rc.2") < v("1.0.0-rc.10"));
        assert!(v("1.0.0-rc.9") < v("1.0.0"));
        assert!(v("1.0.0") > v("1.0.0-rc.9"));
        assert!(v("0.925.2") < v("1.0.0-rc.1"));
        assert!(v("1.0.0") < v("1.0.1-rc.1"));
        let mut all = [v("1.0.0"), v("1.0.0-rc.2"), v("0.9.0"), v("1.0.0-rc.1")];
        all.sort();
        let sorted: Vec<String> = all.iter().map(Version::to_string).collect();
        assert_eq!(sorted, ["0.9.0", "1.0.0-rc.1", "1.0.0-rc.2", "1.0.0"]);
    }

    #[test]
    fn a_development_version_sorts_between_the_releases_it_lies_between() {
        // The order semver gives them, which is what a user's tools compare with.
        let order = [
            "1.0.0-rc.27",
            "1.0.0-rc.27.dev",
            "1.0.0-rc.28",
            "1.0.0",
            "1.0.9",
            "1.1.0-dev",
            "1.1.0-rc.1",
            "1.1.0",
        ];
        for pair in order.windows(2) {
            let v = |s: &str| Version::parse(s).unwrap();
            assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
        }
    }

    #[test]
    fn a_release_is_followed_by_its_development_version() {
        let after = |s: &str| Version::parse(s).unwrap().development().to_string();
        assert_eq!(after("1.0.0-rc.27"), "1.0.0-rc.27.dev");
        assert_eq!(after("1.0.0"), "1.1.0-dev");
        assert_eq!(after("1.0.1"), "1.1.0-dev");
        for v in ["1.0.0", "1.0.0-rc.3", "1.0.0-rc.3.dev"] {
            assert_eq!(Version::parse(v).unwrap().release().to_string(), "1.0.0");
        }
    }

    #[test]
    fn the_next_release_follows_the_levels_stamped_since_the_last() {
        let ledger = |text: &str| crate::stamped::parse(text);
        let next = |workspace: &str, lines: &str| {
            next_release(
                Version::parse(workspace).unwrap(),
                Version::parse("1.0.3"),
                &ledger(lines),
            )
            .map(|v| v.to_string())
        };
        let patch = "a 0 #1 level=patch surface=internal\n";
        let minor = "b 0 #2 level=minor surface=tooling,wire\n";
        let promised = "c 0 #3 level=patch surface=stable-core\n";
        assert_eq!(next("1.1.0-dev", patch).unwrap(), "1.0.4");
        assert_eq!(
            next("1.1.0-dev", &format!("{patch}{minor}{patch}")).unwrap(),
            "1.1.0"
        );
        // A minor that touches what 1.0 promises is a candidate first; a patch is not.
        assert_eq!(
            next("1.1.0-dev", &format!("{promised}{minor}")).unwrap(),
            "1.1.0-rc.1"
        );
        assert_eq!(next("1.1.0-dev", promised).unwrap(), "1.0.4");
        // A line with no level is read as the larger step.
        assert_eq!(next("1.1.0-dev", "old 0 1.0.0-rc.9\n").unwrap(), "1.1.0");
        // In a candidate series the level does not matter.
        assert_eq!(next("1.0.0-rc.27.dev", patch).unwrap(), "1.0.0-rc.28");
        assert_eq!(next("1.0.0-rc.27.dev", minor).unwrap(), "1.0.0-rc.28");
        assert!(next("1.1.0-dev", "").unwrap_err().contains("nothing"));
        assert!(
            next("1.0.3", patch)
                .unwrap_err()
                .contains("already names a release")
        );
    }

    #[test]
    fn a_named_release_is_one_that_can_follow() {
        let v = |s: &str| Version::parse(s).unwrap();
        let tags = ["v1.2.0".to_string(), "v1.3.0-rc.1".to_string()];
        let named =
            |name: &str, main: &str, next: &str| named_release(name, v(main), v(next), &tags);
        for (name, main, next) in [
            ("1.3.0", "1.3.0-rc.1.dev", "1.3.0-rc.2"), // ends a candidate series
            ("1.3.0-rc.2", "1.3.0-rc.1.dev", "1.3.0-rc.2"),
            ("1.3.0", "1.3.0-dev", "1.2.1"), // a minor where a patch would do
            ("1.3.0", "1.3.0-dev", "1.3.0"),
            ("1.2.1", "1.3.0-dev", "1.2.1"),
            ("2.0.0", "1.3.0-dev", "1.3.0"),
            ("2.0.0-rc.1", "1.3.0-dev", "1.3.0"),
        ] {
            assert_eq!(named(name, main, next), Ok(v(name)));
        }
        for (name, main, next, why) in [
            ("1.2.1", "1.3.0-dev", "1.3.0", "earlier than v1.3.0"),
            ("1.2.0", "1.3.0-dev", "1.2.1", "already tagged"),
            ("1.3.0-rc.1", "1.3.0-dev", "1.3.0-rc.1", "already tagged"),
            ("1.3.0-dev", "1.3.0-dev", "1.3.0", "neither"),
            ("v1.3.0", "1.3.0-dev", "1.3.0", "neither"),
            ("1.30.0", "1.3.0-dev", "1.3.0", "skips past"),
            ("1.2.10", "1.3.0-dev", "1.2.1", "skips past"),
            ("13.0.0", "1.3.0-dev", "1.3.0", "skips past"),
            ("2.0.0-rc.3", "1.3.0-dev", "1.3.0", "skips past"),
            ("1.3.0-rc.20", "1.3.0-rc.1.dev", "1.3.0-rc.2", "skips past"),
        ] {
            let e = named(name, main, next).unwrap_err();
            assert!(e.contains(why), "{name}: {e}");
        }
    }

    #[test]
    fn the_workspace_version_may_be_a_candidate() {
        let cargo = "[workspace.package]\nversion = \"1.0.0-rc.1\"\n";
        assert_eq!(
            parse_workspace_version(cargo).unwrap().to_string(),
            "1.0.0-rc.1"
        );
    }

    #[test]
    fn parse_workspace_version_ignores_dep_specs() {
        let cargo = "[workspace.package]\nversion = \"0.185.0\"\n\n[workspace.dependencies]\nbynk = { path = \"bynk\", version = \"0.185.0\" }\n";
        assert_eq!(
            parse_workspace_version(cargo).unwrap().to_string(),
            "0.185.0"
        );
    }

    #[test]
    fn parse_workspace_version_is_scoped_to_the_workspace_package_table() {
        // A line-anchored `version` outside `[workspace.package]` (here a stray
        // top-level `[package]`) must not be mistaken for the workspace version.
        let cargo = "[package]\nname = \"root\"\nversion = \"9.9.9\"\n\n[workspace.package]\nversion = \"0.185.0\"\n";
        assert_eq!(
            parse_workspace_version(cargo).unwrap().to_string(),
            "0.185.0"
        );
    }

    #[test]
    fn parse_workspace_version_none_without_the_table() {
        // A bare top-level `version` with no `[workspace.package]` table is not
        // the workspace version.
        assert!(parse_workspace_version("version = \"1.2.3\"\n").is_none());
    }

    #[test]
    fn a_row_an_adr_and_its_index_row_name_the_pull_request() {
        assert_eq!(
            changelog_row("#5567", "Add a thing"),
            "| **#5567** | Add a thing |"
        );
        let a = adr("a-slug", "The title");
        let file = adr_file_contents(206, &a, "#5567");
        assert!(file.starts_with("# 0206 — The title\n"));
        assert!(file.contains("- **Status:** Accepted (#5567)"));
        assert!(file.trim_end().ends_with("Do the thing."));
        assert_eq!(
            index_row(206, &a, "#5567"),
            "| [0206](0206-a-slug.md) | **The title** (#5567) — The title | Accepted (#5567) |"
        );
        // Without one, the slug.
        assert_eq!(stamped_with_raises(vec![]).label(None), "x");
    }

    #[test]
    fn index_row_uses_explicit_summary_and_status() {
        let a = Adr {
            slug: "s".into(),
            title: "T".into(),
            summary: Some("the distillation".into()),
            status: Some("Proposed".into()),
            body: "b".into(),
        };
        assert_eq!(
            index_row(7, &a, "#7"),
            "| [0007](0007-s.md) | **T** (#7) — the distillation | Proposed (#7) |"
        );
    }

    #[test]
    fn insert_prepends_after_the_anchored_table_newest_first() {
        let md =
            "## Recent increments\n\n| Version | Highlights |\n|---|---|\n| **v0.185.0** | Old |\n";
        let out = insert_after_table_separator(
            md,
            "| Version |",
            &["| NEW1 |".into(), "| NEW2 |".into()],
        )
        .unwrap();
        let lines: Vec<&str> = out.lines().collect();
        let sep = lines.iter().position(|l| *l == "|---|---|").unwrap();
        assert_eq!(lines[sep + 1], "| NEW1 |");
        assert_eq!(lines[sep + 2], "| NEW2 |");
        assert_eq!(lines[sep + 3], "| **v0.185.0** | Old |");
        assert!(out.ends_with('\n'));
    }

    #[test]
    fn insert_skips_an_earlier_unrelated_table() {
        // A legend table sits above the target; the anchor must route past it.
        let md = "| Legend | Meaning |\n|---|---|\n| x | y |\n\n\
                  | Version | Highlights |\n|---|---|\n| **v0.185.0** | Old |\n";
        let out = insert_after_table_separator(md, "| Version |", &["| NEW |".into()]).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        // Inserted below the *second* separator, not the legend's.
        let target = lines
            .iter()
            .position(|l| *l == "| **v0.185.0** | Old |")
            .unwrap();
        assert_eq!(lines[target - 1], "| NEW |");
        assert!(
            !out.contains("| x | y |\n| NEW |"),
            "must not touch the legend table"
        );
    }

    #[test]
    fn insert_without_the_anchored_table_errors() {
        assert!(
            insert_after_table_separator("no table here\n", "| Version |", &["| r |".into()])
                .is_err()
        );
    }
}
