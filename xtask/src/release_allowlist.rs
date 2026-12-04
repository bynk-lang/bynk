//! The release diff's allowlist (CI/CD redesign S5.1, #4908; D1 step 3 of
//! `design/tracks/ci-cd-redesign.md`).
//!
//! A release is `R` (a commit whose suite is green) plus the diff `cargo xtask stamp --apply` and
//! `cargo xtask release-page --apply` write. The parent's record covers the code of `R`, not
//! generated content, so the release is trustworthy only if that diff touches nothing but the
//! files those two commands are meant to write, and each in the way it is meant to: a pending file
//! is deleted, never added or edited; a release page and an ADR are added, never rewritten. This
//! module is the one list of them. [`violations`] names every change outside it, and
//! `cargo xtask release-diff [--base REV]` fails on any, before anything leaves the runner.
//!
//! The list is what the tools write, not what the stamp workflows stage (`git add` of `site` and
//! `design` wholesale is much wider). `xtask/tests/release_diff.rs` runs the real stamp and the
//! real release cut (page, index, shipped codes, route, sidebar) on a scratch tree and asserts the
//! diff they produce is inside this list, and replays the real v0.884.8 stamp commits. What it does
//! not run is `scripts/bump-version.sh` (it needs `cargo update` and `npm`): the version files it
//! edits are listed here by hand, and the dry run itself, which runs the real script, is what
//! checks them. D7.2's derived files are listed here as the release writes them: the editor-contract
//! snapshot (S1.2, #4946; the greenfield table and the decisions index were already listed). The
//! generated docs pages the site reads are not release-time outputs yet and are not listed.

/// How a path changed, as `git diff --name-status` letters it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Added,
    Modified,
    Deleted,
}

impl Status {
    fn letter(self) -> char {
        match self {
            Status::Added => 'A',
            Status::Modified => 'M',
            Status::Deleted => 'D',
        }
    }
}

/// One allowed change: a path pattern and the ways that path may change. A `*` in a pattern
/// matches any run of characters within one path segment, and nothing else is special.
struct Rule {
    pattern: &'static str,
    allowed: &'static [Status],
    why: &'static str,
}

use Status::{Added, Deleted, Modified};

const RULES: &[Rule] = &[
    // The version bump (scripts/bump-version.sh).
    Rule {
        pattern: "Cargo.toml",
        allowed: &[Modified],
        why: "the workspace version",
    },
    Rule {
        pattern: "Cargo.lock",
        allowed: &[Modified],
        why: "the workspace members' versions",
    },
    Rule {
        pattern: "tree-sitter-bynk/package.json",
        allowed: &[Modified],
        why: "the grammar's version",
    },
    Rule {
        pattern: "tree-sitter-bynk/package-lock.json",
        allowed: &[Modified],
        why: "the grammar's lockfile",
    },
    Rule {
        pattern: "bynk*/README.md",
        allowed: &[Modified],
        why: "a crate README's pinned MAJOR.MINOR",
    },
    Rule {
        pattern: "site/public/llms.txt",
        allowed: &[Modified],
        why: "the primer's current version",
    },
    Rule {
        pattern: "site/src/content/docs/book/index.md",
        allowed: &[Modified],
        why: "the Book's version banner",
    },
    Rule {
        pattern: "site/src/content/docs/reference/tooling/index.mdx",
        allowed: &[Modified],
        why: "the Tooling version banner",
    },
    Rule {
        pattern: "site/src/content/docs/project/versioning-and-roadmap.md",
        allowed: &[Modified],
        why: "the roadmap's version banner",
    },
    Rule {
        pattern: "site/src/content/docs/reference/spec/scope.md",
        allowed: &[Modified],
        why: "the spec's version banner",
    },
    Rule {
        pattern: "site/src/content/docs/reference/spec/appendix-version-history.md",
        allowed: &[Modified],
        why: "the spec's version banner",
    },
    Rule {
        pattern: "site/src/content/docs/reference/spec/index.md",
        allowed: &[Modified],
        why: "the spec's version banner",
    },
    // The stamp (xtask/src/stamp.rs): increments consumed, numbers assigned, ledgers appended.
    Rule {
        pattern: "design/pending/*.md",
        allowed: &[Deleted],
        why: "a stamped increment's pending file is consumed",
    },
    Rule {
        pattern: "design/decisions/*.md",
        allowed: &[Added],
        why: "an ADR assigned its number",
    },
    Rule {
        pattern: "design/decisions/README.md",
        allowed: &[Modified],
        why: "the ADR index",
    },
    Rule {
        pattern: "design/greenfield-status.md",
        allowed: &[Modified],
        why: "the gated rows of the status table",
    },
    Rule {
        pattern: "design/greenfield-status-rules.md",
        allowed: &[Added, Modified],
        why: "the rule ledger",
    },
    Rule {
        pattern: "design/greenfield-status-raises.md",
        allowed: &[Added, Modified],
        why: "the raise ledger",
    },
    // Derived at release (S1.2, #4946; D7.2): rewritten by the release cut
    // (`cargo xtask release-page --apply`), then checked by `tests/release_checks.rs`.
    Rule {
        pattern: "bynk-lsp/editor-contract.json",
        allowed: &[Modified],
        why: "the editor contract snapshot, derived at release",
    },
    Rule {
        pattern: "design/stamped.txt",
        allowed: &[Added, Modified],
        why: "the stamped-files ledger",
    },
    Rule {
        pattern: "site/src/content/docs/reference/upgrading.md",
        allowed: &[Modified],
        why: "a breaking increment's entry",
    },
    // The release cut (xtask/src/release_pages.rs).
    Rule {
        pattern: "site/src/content/docs/reference/releases/unreleased.md",
        allowed: &[Modified],
        why: "the changelog rows, then emptied",
    },
    Rule {
        pattern: "site/src/content/docs/reference/releases/index.md",
        allowed: &[Modified],
        why: "the release index",
    },
    Rule {
        pattern: "site/src/content/docs/reference/releases/v*-*-*.md",
        allowed: &[Added],
        why: "the release page",
    },
    Rule {
        pattern: "bynk-syntax/shipped-codes.txt",
        allowed: &[Modified],
        why: "the codes any release has carried",
    },
    Rule {
        pattern: "site/src/generated/reference-sidebar.json",
        allowed: &[Modified],
        why: "the release page's sidebar entry",
    },
    Rule {
        pattern: "site/src/data/published-routes.txt",
        allowed: &[Modified],
        why: "the release page's route",
    },
];

/// Whether `pattern` matches `path`: segment by segment, `*` standing for any run of characters
/// inside a segment.
fn matches(pattern: &str, path: &str) -> bool {
    let (p, s): (Vec<&str>, Vec<&str>) = (pattern.split('/').collect(), path.split('/').collect());
    p.len() == s.len() && p.iter().zip(&s).all(|(p, s)| segment(p, s))
}

fn segment(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((head, tail)) => {
            let Some(rest) = text.strip_prefix(head) else {
                return false;
            };
            // `*` takes any prefix of `rest`; the remaining pattern must match what is left.
            (0..=rest.len())
                .filter(|&i| rest.is_char_boundary(i))
                .any(|i| segment(tail, &rest[i..]))
        }
    }
}

/// One change in a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub status: char,
    pub path: String,
}

/// The changes of `git diff --name-status --no-renames` output (tab-separated, one per line).
/// A status letter outside A, M and D (a rename, a copy, a type change, an unmerged path) is kept
/// as it is, so [`violations`] refuses it.
pub fn parse_name_status(text: &str) -> Result<Vec<Change>, String> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let (status, path) = l
                .split_once('\t')
                .ok_or_else(|| format!("not a name-status line: {l:?}"))?;
            let status = status.chars().next().ok_or("empty status")?;
            Ok(Change {
                status,
                path: path.trim().to_string(),
            })
        })
        .collect()
}

/// Every change outside the allowlist, one message each, naming the path and why it is refused.
/// Empty when the whole diff is inside it.
pub fn violations(changes: &[Change]) -> Vec<String> {
    changes
        .iter()
        .filter_map(|c| {
            // A path can match more than one rule (an ADR's `*.md` and the ADR index): the change
            // is fine if any matching rule allows its status.
            let matching: Vec<&Rule> = RULES
                .iter()
                .filter(|r| matches(r.pattern, &c.path))
                .collect();
            let Some(first) = matching.first() else {
                return Some(format!(
                    "{} {}: not a file the stamp or the release cut writes",
                    c.status, c.path
                ));
            };
            if matching
                .iter()
                .any(|r| r.allowed.iter().any(|s| s.letter() == c.status))
            {
                None
            } else {
                let ok: String = matching
                    .iter()
                    .flat_map(|r| r.allowed.iter().map(|s| s.letter()))
                    .collect();
                Some(format!(
                    "{} {}: {} may only change by {ok}",
                    c.status, c.path, first.why
                ))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(status: char, path: &str) -> Change {
        Change {
            status,
            path: path.to_string(),
        }
    }

    #[test]
    fn the_derived_editor_contract_may_be_rewritten_and_nothing_else_about_it() {
        let path = "bynk-lsp/editor-contract.json";
        assert!(violations(&[c('M', path)]).is_empty());
        assert_eq!(violations(&[c('D', path)]).len(), 1);
        assert_eq!(violations(&[c('A', path)]).len(), 1);
        // Only the snapshot: its neighbours stay outside the list.
        assert_eq!(violations(&[c('M', "bynk-lsp/src/lib.rs")]).len(), 1);
    }

    #[test]
    fn a_star_stays_inside_its_segment() {
        assert!(matches("bynk*/README.md", "bynk-check/README.md"));
        assert!(matches("bynk*/README.md", "bynk/README.md"));
        assert!(!matches("bynk*/README.md", "bynk-check/src/README.md"));
        assert!(!matches("bynk*/README.md", "other/README.md"));
        assert!(matches(
            "design/decisions/*.md",
            "design/decisions/0885-x.md"
        ));
        assert!(!matches(
            "design/decisions/*.md",
            "design/decisions/sub/0885-x.md"
        ));
        assert!(matches("a/v*-*-*.md", "a/v0-885-1.md"));
        assert!(!matches("a/v*-*-*.md", "a/v0-885.md"));
    }

    #[test]
    fn a_diff_of_the_tools_own_outputs_is_clean() {
        let diff = [
            c('M', "Cargo.toml"),
            c('M', "Cargo.lock"),
            c('D', "design/pending/x.md"),
            c('A', "design/decisions/0885-x.md"),
            c('M', "design/decisions/README.md"),
            c('A', "site/src/content/docs/reference/releases/v0-885-0.md"),
            c('M', "site/src/generated/reference-sidebar.json"),
            c('M', "site/src/data/published-routes.txt"),
        ];
        assert_eq!(violations(&diff), Vec::<String>::new());
    }

    #[test]
    fn a_path_outside_the_list_is_refused_by_name() {
        for path in [
            ".github/workflows/release.yml",
            "bynk-check/src/lib.rs",
            "xtask/src/stamp.rs",
            "scripts/bump-version.sh",
            "site/src/content/docs/book/intro.md",
            "design/decisions/sub/0001-x.md",
            "README.md",
        ] {
            let v = violations(&[c('M', path)]);
            assert_eq!(v.len(), 1, "{path}: {v:?}");
            assert!(v[0].contains(path) && v[0].contains("not a file"), "{v:?}");
        }
    }

    #[test]
    fn an_allowed_path_changed_the_wrong_way_is_refused() {
        // A pending file added or edited, an ADR rewritten, a release page rewritten or deleted.
        for (status, path) in [
            ('A', "design/pending/new.md"),
            ('M', "design/pending/x.md"),
            ('M', "design/decisions/0001-old.md"),
            ('D', "design/decisions/0001-old.md"),
            ('M', "site/src/content/docs/reference/releases/v0-884-8.md"),
            ('D', "site/src/content/docs/reference/releases/v0-884-8.md"),
            ('D', "Cargo.toml"),
            ('A', "Cargo.lock"),
        ] {
            let v = violations(&[c(status, path)]);
            assert_eq!(v.len(), 1, "{status} {path}: {v:?}");
            assert!(
                v[0].contains(path) && v[0].contains("may only change by"),
                "{v:?}"
            );
        }
    }

    #[test]
    fn a_rename_a_copy_and_a_type_change_are_refused() {
        for status in ['R', 'C', 'T', 'U'] {
            assert_eq!(violations(&[c(status, "Cargo.toml")]).len(), 1, "{status}");
        }
    }

    #[test]
    fn one_stray_path_among_good_ones_is_the_only_one_named() {
        let diff = [
            c('M', "Cargo.toml"),
            c('M', "bynk-emit/src/lib.rs"),
            c('D', "design/pending/x.md"),
        ];
        let v = violations(&diff);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("bynk-emit/src/lib.rs"));
    }

    #[test]
    fn name_status_output_parses() {
        let text = "M\tCargo.toml\nD\tdesign/pending/x.md\n\nA\tsite/a b.md\n";
        let got = parse_name_status(text).unwrap();
        assert_eq!(
            got,
            [
                c('M', "Cargo.toml"),
                c('D', "design/pending/x.md"),
                c('A', "site/a b.md")
            ]
        );
        assert!(parse_name_status("garbage").is_err());
    }
}
