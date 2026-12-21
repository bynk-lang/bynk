//! The merge-time stamp (increment-allocation track, Slice 1).
//!
//! On merge, [`plan`] reads the pending files, assigns the next version(s) in
//! merge order and the next ADR number(s), and [`apply`] materialises them:
//! it runs `scripts/bump-version.sh`, inserts the changelog row(s), writes each
//! `design/decisions/NNNN-<slug>.md` and its index row, and deletes the consumed
//! pending files. Deleting what it consumes is what makes a re-run a no-op —
//! which is why version assignment and ADR materialisation are one atomic pass
//! (the entangled-by-delete finding, proposal #689 DECISION A).
//!
//! The version bump is injected (see [`apply`]) so the whole flow is testable on
//! a fixture tree without running the real, side-effect-heavy bump script.

use crate::{Adr, Level, validated_pending_in};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A semantic version `MAJOR.MINOR.PATCH`, or a release candidate of one,
/// `MAJOR.MINOR.PATCH-rc.N` (N from 1). `rc` is `None` for a release.
///
/// A candidate sorts before the release it leads to and after the candidate before
/// it (`1.0.0-rc.1 < 1.0.0-rc.2 < 1.0.0`), as semver orders pre-releases. `rc` is the
/// only pre-release form the release process uses (design/bynk-release-discipline.md
/// Part 4), so it is the only one parsed: `-beta.1` and `-rc1` are not versions here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// The candidate number, for `X.Y.Z-rc.N`; `None` for the release `X.Y.Z`.
    pub rc: Option<u64>,
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.rc, other.rc) {
                (None, None) => Ordering::Equal,
                // The release comes after every candidate of it.
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(&b),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Version {
    /// The next version for `level`: `minor` bumps MINOR and resets PATCH,
    /// `patch` bumps PATCH. (MAJOR is 0 pre-1.0 and never moved here.)
    ///
    /// From a candidate the level does not apply: the series is being counted, so an
    /// increment is the next candidate (`1.0.0-rc.1` → `1.0.0-rc.2`) whatever its level, as
    /// every merged increment advances the workspace version and a tag is cut at one of
    /// them. The release the series ends in is a cut, not an increment:
    /// [`release`](Version::release) (`1.0.0-rc.4` → `1.0.0`).
    pub fn next(self, level: &Level) -> Version {
        if let Some(n) = self.rc {
            return Version {
                rc: Some(n + 1),
                ..self
            };
        }
        match level {
            Level::Minor => Version {
                minor: self.minor + 1,
                patch: 0,
                ..self
            },
            Level::Patch => Version {
                patch: self.patch + 1,
                ..self
            },
        }
    }

    /// Whether this is a release candidate (`X.Y.Z-rc.N`) and not a release.
    pub fn is_prerelease(self) -> bool {
        self.rc.is_some()
    }

    /// The release a candidate leads to: `1.0.0-rc.2` → `1.0.0`. A release is itself.
    pub fn release(self) -> Version {
        Version { rc: None, ..self }
    }

    /// The first candidate of this release: `1.0.0` → `1.0.0-rc.1`. `None` for a candidate,
    /// which already is one.
    pub fn first_candidate(self) -> Option<Version> {
        self.rc.is_none().then_some(Version {
            rc: Some(1),
            ..self
        })
    }

    /// The candidate after this one: `1.0.0-rc.1` → `1.0.0-rc.2`. `None` for a release.
    pub fn next_candidate(self) -> Option<Version> {
        self.rc.map(|n| Version {
            rc: Some(n + 1),
            ..self
        })
    }

    /// Parse `X.Y.Z` or `X.Y.Z-rc.N`. Anything else is `None`: a different pre-release
    /// name, no number (`-rc1`), `-rc.0`, a leading zero (`-rc.01`) or a sign.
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
        let rc = match pre {
            None => None,
            Some(pre) => {
                let n = pre.strip_prefix("rc.")?;
                let value: u64 = n.parse().ok().filter(|v| *v >= 1)?;
                // Canonical digits only: `rc.01` and `rc.+1` are not the candidate `rc.1`.
                if n != value.to_string() {
                    return None;
                }
                Some(value)
            }
        };
        Some(Version {
            major,
            minor,
            patch,
            rc,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        match self.rc {
            Some(n) => write!(f, "-rc.{n}"),
            None => Ok(()),
        }
    }
}

impl Version {
    /// The ADR/index version string, following the corpus convention: a MINOR
    /// increment is `MAJOR.MINOR` (`0.186`), a PATCH increment keeps its patch
    /// (`0.185.1`, like the existing `v0.29.1`). Since [`next`](Version::next)
    /// resets PATCH to 0 for a minor bump, `patch == 0` is exactly the minor case.
    /// A candidate keeps its whole version (`1.0.0-rc.1`): `1.0` would name the release.
    pub fn short(self) -> String {
        if self.patch == 0 && self.rc.is_none() {
            format!("{}.{}", self.major, self.minor)
        } else {
            self.to_string()
        }
    }
}

/// One pending increment stamped with the version it will ship as.
#[derive(Debug)]
pub struct Stamped {
    /// The hash of the pending file's bytes, which the ledger records (#4319).
    pub hash: String,
    /// The pending file that produced this (relative name under `design/pending/`).
    pub file: String,
    /// The PR that added the pending file to `main`, read from that commit's subject, if git
    /// history has it. A batch of several increments gets each one's own PR this way.
    pub pr: Option<u32>,
    pub version: Version,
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
    /// stamp writes it, under this increment's version, into the Book's
    /// `reference/upgrading.md`, with the reason the promise allowed it.
    pub breaking: Option<String>,
    /// The declared bump level and the tiers of the promise, for the ledger.
    pub level: Level,
    pub surface: Vec<crate::surface::Surface>,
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
    pub base_version: Version,
    pub increments: Vec<Stamped>,
    /// Pending files the ledger says the stamp has already consumed (#4319). They get no version:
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
    /// The version the manifests end on — the last increment's, or the base if
    /// there is nothing to stamp.
    pub fn final_version(&self) -> Version {
        self.increments
            .last()
            .map(|s| s.version)
            .unwrap_or(self.base_version)
    }

    pub fn is_empty(&self) -> bool {
        self.increments.is_empty()
    }

    /// Nothing to stamp and nothing stale to remove.
    pub fn has_nothing(&self) -> bool {
        self.increments.is_empty() && self.already_stamped.is_empty()
    }
}

/// Build the plan for `root`: read the workspace version and the pending files,
/// and assign each pending file its own next version, in merge order (see
/// [`merge_order`]). Returns validation errors verbatim.
pub fn plan(root: &Path) -> Result<Plan, Vec<String>> {
    let cargo = root.join("Cargo.toml");
    let cargo_src = fs::read_to_string(&cargo)
        .map_err(|e| vec![format!("cannot read {}: {e}", cargo.display())])?;
    let base_version = parse_workspace_version(&cargo_src)
        .ok_or_else(|| vec![format!("no `version = \"X.Y.Z\"` in {}", cargo.display())])?;

    let mut pending = validated_pending_in(root)?;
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
    let mut version = base_version;
    let mut increments = Vec::new();
    let mut already_stamped = Vec::new();
    for (file, p) in pending {
        // A file the ledger holds (same slug, same bytes) was consumed by an earlier stamp and
        // came back on a branch. It gets no version of its own (#4319).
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
        version = version.next(&p.level);
        let breaking = p.upgrading_note();
        let pr = order.get(file.as_str()).and_then(|m| m.pr);
        increments.push(Stamped {
            hash,
            pr,
            file,
            version,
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
        base_version,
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
/// would hand out versions in an order unrelated to when the increments merged. Empty when git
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
/// run `bump` for the final version, then delete the consumed pending files.
///
/// The whole thing is transactional. Every write is *staged* in memory first —
/// the changelog and index edits are computed, ADR contents rendered, and any
/// ADR-number collision detected — before a single byte hits disk, so a
/// malformed table or a stale number fails with nothing written. During the
/// commit phase the tree is mutated in a fixed order (ADR files, changelog,
/// index, then the flaky `bump`); if any step fails, the tree is *rolled back*
/// to its pre-apply state — the edited docs restored and the freshly written
/// ADR files removed. Only once everything has succeeded are the consumed
/// pending files deleted.
///
/// This is what makes a re-run safe: a failed run (a `bump` that errors, most
/// likely) leaves the pending files intact *and* no partial changelog/ADR edits
/// behind, so a retry recomputes the identical plan rather than duplicating rows
/// or re-numbering ADRs past the files a previous attempt wrote. (`bump`'s own
/// partial effects on the manifests it rewrites are outside this function's
/// reach; the CLI additionally refuses to `--apply` on a dirty worktree so that
/// debris is surfaced too.)
///
/// `bump` is injected so tests exercise the whole flow on a fixture tree with a
/// stub that just rewrites the fixture's `Cargo.toml`. `pr_number` is the PR
/// whose merge triggered *this run*, if it could be recovered from the
/// triggering commit message (#1001) — `None` records a ledger row without
/// one (e.g. a local `stamp --apply` run outside CI) rather than guessing.
/// Only trusted for a single-increment plan: a multi-increment run (a prior
/// run's failed push left its pending file for this one to pick up) has no
/// way to tell which increment the recovered number actually belongs to, so
/// every row in that case gets a blank cell instead of one confidently wrong
/// number applied to increments from different PRs.
pub fn apply(
    root: &Path,
    plan: &Plan,
    pr_number: Option<u32>,
    bump: impl Fn(Version) -> io::Result<()>,
) -> io::Result<()> {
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
    let mut upgrading_entries = Vec::new();
    let mut stamped_lines: Vec<String> = Vec::new();
    for inc in &plan.increments {
        let first_number = number;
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
            adr_files.push((path, adr_file_contents(number, adr, inc.version)));
            index_rows.push(index_row(number, adr, inc.version));
            number += 1;
        }
        stamped_lines.push(stamped_ledger_line(inc, first_number..number));
        changelog_rows.push(changelog_row(inc.version, &inc.changelog));
        // The increment's own PR, from the commit that added its pending file, before the run's.
        let pr = inc.pr.or(ledger_pr_number);
        rule_ledger_rows_all.extend(rule_ledger_rows(inc, pr));
        raise_ledger_rows_all.extend(raise_ledger_rows(inc, &plan.growth_rises, pr));
        if let Some(note) = &inc.breaking {
            upgrading_entries.push(crate::release_notes::upgrading_entry(inc.version, note));
        }
    }

    // Newest on top: the highest version/number is applied last, so reverse the
    // ascending lists before prepending them as a block.
    changelog_rows.reverse();
    index_rows.reverse();
    rule_ledger_rows_all.reverse();
    raise_ledger_rows_all.reverse();
    upgrading_entries.reverse();

    let changelog_before = fs::read_to_string(&changelog_path)?;
    let changelog_after =
        insert_after_table_separator(&changelog_before, "| Version |", &changelog_rows)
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
    let upgrading_edit = if upgrading_entries.is_empty() {
        None
    } else {
        let before = fs::read_to_string(&upgrading_path)?;
        let after = crate::release_notes::insert_upgrading_entries(&before, &upgrading_entries)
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
    // (the injected `bump` is the likely one) can be unwound. ---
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
        fs::write(&stamped_path, &stamped_after)?;
        // The flaky step, run last so its failure unwinds cleanly here rather
        // than stranding a changelog that cites a version the manifests never
        // reached.
        bump(plan.final_version())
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

/// The ledger line for an increment stamped as `inc.version` with the ADR numbers in `adrs`.
fn stamped_ledger_line(inc: &Stamped, adrs: std::ops::Range<u32>) -> String {
    let slug = inc.file.strip_suffix(".md").unwrap_or(&inc.file);
    let numbers: Vec<u32> = adrs.collect();
    crate::stamped::line(
        slug,
        &inc.hash,
        &inc.version.to_string(),
        &numbers,
        &inc.level,
        &inc.surface,
    )
}

/// Delete the pending files the ledger says were already stamped, saying which and why (#4319).
fn remove_already_stamped(root: &Path, plan: &Plan) -> io::Result<()> {
    for stale in &plan.already_stamped {
        println!(
            "stamp: {} was already stamped as v{} — removing the stale copy, assigning nothing",
            stale.file, stale.entry.version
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
pub fn changelog_row(version: Version, blurb: &str) -> String {
    format!("| **v{version}** | {blurb} |")
}

/// The `design/decisions/NNNN-<slug>.md` file contents: a `# NNNN — <title>`
/// heading, a status line carrying the version, then the body verbatim.
pub fn adr_file_contents(number: u32, adr: &Adr, version: Version) -> String {
    format!(
        "# {number:04} — {title}\n\n- **Status:** {status} (v{ver})\n\n{body}\n",
        title = adr.title,
        status = adr.status(),
        ver = version.short(),
        body = adr.body,
    )
}

/// The `design/decisions/README.md` index row for a materialised ADR.
pub fn index_row(number: u32, adr: &Adr, version: Version) -> String {
    format!(
        "| [{number:04}]({number:04}-{slug}.md) | **{title}** (v{ver}) — {summary} | {status} (v{ver}) |",
        slug = adr.slug,
        title = adr.title,
        ver = version.short(),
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
/// if `inc.closes_rule` is empty. `pr` renders as `#NNNN`, or the empty string
/// when it couldn't be recovered (kept as an empty cell, not a placeholder like
/// `"unknown"`, so the table stays a clean Markdown grid either way).
pub fn rule_ledger_rows(inc: &Stamped, pr: Option<u32>) -> Vec<String> {
    let pr_cell = pr.map(|n| format!("#{n}")).unwrap_or_default();
    inc.closes_rule
        .iter()
        .map(|rule| {
            format!(
                "| {rule} | v{} | {pr_cell} | {} |",
                inc.version, inc.changelog
            )
        })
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
                "| {} | {} | {} | v{} | {pr_cell} | {} |",
                raise.probe, rise.from, rise.to, inc.version, raise.reason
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
            version: Version::parse("0.250.3").unwrap(),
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
            vec!["| ts_writes | 1502 | 1510 | v0.250.3 | #42 | no typed node for Y yet (#1) |"]
        );
        // No PR recovered: an empty cell, not a placeholder.
        assert!(raise_ledger_rows(&inc, &rises, None)[0].contains("| v0.250.3 |  |"));
        assert!(raise_ledger_rows(&inc, &[], Some(42)).is_empty());
        assert!(raise_ledger_rows(&stamped_with_raises(vec![]), &rises, None).is_empty());
    }

    #[test]
    fn raise_ledger_header_has_the_anchored_table() {
        let row = "| ts_any | 1 | 2 | v0.1.1 |  | why |".to_string();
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
        for v in ["1.0.0", "0.185.1", "1.0.0-rc.1", "2.3.4-rc.20"] {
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

    /// The two moves a candidate makes: to the next candidate, and to the release.
    #[test]
    fn a_candidate_moves_to_the_next_candidate_or_to_the_release() {
        let rc1 = Version::parse("1.0.0-rc.1").unwrap();
        assert_eq!(rc1.next_candidate().unwrap().to_string(), "1.0.0-rc.2");
        assert_eq!(rc1.release().to_string(), "1.0.0");
        let rc7 = Version::parse("1.0.0-rc.7").unwrap();
        assert_eq!(rc7.next_candidate().unwrap().to_string(), "1.0.0-rc.8");
        assert_eq!(rc7.release().to_string(), "1.0.0");
        // A release has no next candidate, and is its own release; it starts a series.
        let release = Version::parse("1.0.0").unwrap();
        assert!(release.next_candidate().is_none());
        assert_eq!(release.release(), release);
        assert_eq!(release.first_candidate().unwrap().to_string(), "1.0.0-rc.1");
        assert!(rc1.first_candidate().is_none());
        assert!(rc1.is_prerelease() && !release.is_prerelease());
    }

    #[test]
    fn short_keeps_a_candidates_whole_version() {
        // `1.0` would name the release, not the candidate.
        assert_eq!(Version::parse("1.0.0-rc.1").unwrap().short(), "1.0.0-rc.1");
        assert_eq!(Version::parse("1.0.0").unwrap().short(), "1.0");
    }

    /// An increment on a candidate is the next candidate, at either level; a release's levels
    /// are unchanged.
    #[test]
    fn an_increment_on_a_candidate_is_the_next_candidate() {
        let rc = Version::parse("1.0.0-rc.3").unwrap();
        assert_eq!(rc.next(&Level::Minor).to_string(), "1.0.0-rc.4");
        assert_eq!(rc.next(&Level::Patch).to_string(), "1.0.0-rc.4");
        let release = Version::parse("1.0.0").unwrap();
        assert_eq!(release.next(&Level::Minor).to_string(), "1.1.0");
        assert_eq!(release.next(&Level::Patch).to_string(), "1.0.1");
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
    fn version_next() {
        let v = Version {
            major: 0,
            minor: 185,
            patch: 0,
            rc: None,
        };
        assert_eq!(v.next(&Level::Minor).to_string(), "0.186.0");
        assert_eq!(v.next(&Level::Patch).to_string(), "0.185.1");
        let p = Version {
            major: 0,
            minor: 185,
            patch: 3,
            rc: None,
        };
        assert_eq!(p.next(&Level::Minor).to_string(), "0.186.0");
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
    fn changelog_row_format() {
        let v = Version {
            major: 0,
            minor: 186,
            patch: 0,
            rc: None,
        };
        assert_eq!(
            changelog_row(v, "Add a thing"),
            "| **v0.186.0** | Add a thing |"
        );
    }

    #[test]
    fn version_short_follows_the_corpus_convention() {
        // Minor (patch == 0) → MAJOR.MINOR; patch → full.
        assert_eq!(
            Version {
                major: 0,
                minor: 186,
                patch: 0,
                rc: None,
            }
            .short(),
            "0.186"
        );
        assert_eq!(
            Version {
                major: 0,
                minor: 185,
                patch: 1,
                rc: None,
            }
            .short(),
            "0.185.1"
        );
    }

    #[test]
    fn adr_file_and_index_row_use_the_short_version() {
        let v = Version {
            major: 0,
            minor: 186,
            patch: 0,
            rc: None,
        };
        let a = adr("a-slug", "The title");
        let file = adr_file_contents(206, &a, v);
        assert!(file.starts_with("# 0206 — The title\n"));
        // MINOR-only, matching every existing ADR — not the full 0.186.0.
        assert!(file.contains("- **Status:** Accepted (v0.186)"));
        assert!(file.trim_end().ends_with("Do the thing."));

        let row = index_row(206, &a, v);
        assert_eq!(
            row,
            "| [0206](0206-a-slug.md) | **The title** (v0.186) — The title | Accepted (v0.186) |"
        );
    }

    #[test]
    fn patch_increment_index_row_keeps_the_patch() {
        let v = Version {
            major: 0,
            minor: 185,
            patch: 1,
            rc: None,
        };
        let a = adr("s", "T");
        assert!(index_row(9, &a, v).contains("(v0.185.1)"));
    }

    #[test]
    fn index_row_uses_explicit_summary_and_status() {
        let v = Version {
            major: 0,
            minor: 1,
            patch: 0,
            rc: None,
        };
        let a = Adr {
            slug: "s".into(),
            title: "T".into(),
            summary: Some("the distillation".into()),
            status: Some("Proposed".into()),
            body: "b".into(),
        };
        assert_eq!(
            index_row(7, &a, v),
            "| [0007](0007-s.md) | **T** (v0.1) — the distillation | Proposed (v0.1) |"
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
