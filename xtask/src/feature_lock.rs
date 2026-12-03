//! The Dev Container feature's version moves with its content (CI/CD redesign S4.3, #4945).
//!
//! The feature is published from `features/src/bynk` by `devcontainers/action`, which skips a
//! version GHCR already has, so a changed install script (or a changed option text) with the same
//! `version` reaches nobody (the case of #4802). `cargo xtask sync` already bumps the version when
//! a pin changes the script; this records the pair so `sync --check` also fails when a person edits
//! the feature without the bump, or bumps the version without an edit.
//!
//! `features/bynk.lock` holds the `version` last recorded and the `sha256` of what ships: the install
//! script and the feature manifest with its own `version` value left out, so editing the version alone
//! does not move the digest. It sits beside `src/`, not in it, so it is not published. Against it, the
//! tree is in one of five states, each told apart by [`state`]:
//!
//! | digest | version | state |
//! |---|---|---|
//! | same | same | [`State::InStep`] |
//! | changed | same | [`State::ChangedWithoutBump`]: `sync` raises the patch and records the pair |
//! | same | changed | [`State::BumpedWithoutChange`]: `sync` records the pair |
//! | changed | changed | [`State::LockStale`]: `sync` records the pair |
//! | (no lock) | | [`State::NoLock`]: `sync` records the current pair, taking it as published |
//!
//! A version is compared as numbers, not as text, and a version below the lock's is never accepted:
//! [`State::VersionBehind`] (a rebase can leave a branch's older version over a lock that already
//! records a higher one, which GHCR may already have). `sync` takes the lock's version as the base:
//! the lock's own if nothing changed, its next patch if the script or manifest did.

use sha2::{Digest, Sha256};

/// The lock, from the repository root.
pub const LOCK: &str = "features/bynk.lock";

/// What the lock records.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Lock {
    pub version: String,
    pub sha256: String,
}

/// How the feature's content and version stand against the lock.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum State {
    InStep,
    ChangedWithoutBump,
    BumpedWithoutChange,
    LockStale,
    /// The manifest's version is below the lock's.
    VersionBehind,
    NoLock,
}

impl State {
    /// The one-line reason `sync --check` prints, or `None` when in step.
    pub fn reason(self) -> Option<&'static str> {
        match self {
            State::InStep => None,
            State::ChangedWithoutBump => Some(
                "the feature's script or manifest changed but its `version` did not: a published \
                 feature reaches users only under a new version",
            ),
            State::BumpedWithoutChange => {
                Some("the feature's `version` moved but its script and manifest did not change")
            }
            State::LockStale => Some(
                "the feature changed and its `version` moved, but the lock does not record the \
                 pair",
            ),
            State::VersionBehind => Some(
                "the feature's `version` is below the one the lock records: a version GHCR may \
                 already have would not publish the change; run `cargo xtask sync` to continue from \
                 the lock's version",
            ),
            State::NoLock => Some(
                "the lock that records the feature's version and digest is missing: restore it \
                 (`git checkout origin/main -- features/bynk.lock`) and run `cargo xtask sync`; \
                 deleting it makes `sync` record whatever is here as published, with no bump",
            ),
        }
    }
}

/// The feature manifest's own `"version": "x.y.z"` value, and where it is in the text.
fn version_span(manifest: &str) -> Result<(usize, usize), String> {
    let key = "\"version\": \"";
    let at = manifest
        .find(key)
        .ok_or("the feature manifest has no `version`")?
        + key.len();
    let end = at
        + manifest[at..]
            .find('"')
            .ok_or("the feature manifest's `version` string is not closed")?;
    Ok((at, end))
}

/// The feature manifest's `version`.
pub fn feature_version(manifest: &str) -> Result<String, String> {
    let (at, end) = version_span(manifest)?;
    Ok(manifest[at..end].to_string())
}

/// `x.y.z` as numbers, for comparing versions numerically (`1.1.10` is above `1.1.9`).
pub fn numbers(version: &str) -> Result<Vec<u64>, String> {
    version
        .split('.')
        .map(|n| {
            n.parse::<u64>()
                .map_err(|_| format!("`{version}` is not a dotted version of numbers"))
        })
        .collect()
}

/// The manifest with its `"version"` value made `version`.
pub fn with_version(manifest: &str, version: &str) -> Result<String, String> {
    let (at, end) = version_span(manifest)?;
    Ok(format!("{}{version}{}", &manifest[..at], &manifest[end..]))
}

/// `version` with its patch number raised by one.
pub fn next_patch(version: &str) -> Result<String, String> {
    let mut parts = numbers(version)?;
    *parts.last_mut().ok_or("the version has no patch number")? += 1;
    Ok(parts
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join("."))
}

/// The digest of what ships: the script, then the manifest with its own `version` value emptied.
pub fn digest(script: &str, manifest: &str) -> Result<String, String> {
    let (at, end) = version_span(manifest)?;
    let masked = format!("{}{}", &manifest[..at], &manifest[end..]);
    let mut hash = Sha256::new();
    // A separator no text of either file contains, so moving text across the boundary moves the digest.
    hash.update(script.as_bytes());
    hash.update([0u8]);
    hash.update(masked.as_bytes());
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The lock's text for `version` and `sha256`.
pub fn render(lock: &Lock) -> String {
    format!(
        "# Written by `cargo xtask sync` (CI/CD redesign S4.3, #4945): the Dev Container feature's version and the\n\
         # sha256 of what ships (features/src/bynk/install.sh, and devcontainer-feature.json with its\n\
         # own `version` left out). `sync --check` fails when they drift apart. Don't edit it by hand.\n\
         version = \"{}\"\nsha256 = \"{}\"\n",
        lock.version, lock.sha256
    )
}

/// The lock a text holds.
pub fn parse(text: &str) -> Result<Lock, String> {
    let mut version = None;
    let mut sha256 = None;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if ["<<<<<<<", "=======", ">>>>>>>"]
            .iter()
            .any(|m| line.starts_with(m))
        {
            return Err(format!(
                "{LOCK} has merge-conflict markers: take the lock from main with \
                 `git checkout origin/main -- {LOCK}`, then run `cargo xtask sync` (it raises the \
                 version once if the feature changed on this branch); do not delete the lock, which \
                 makes `sync` accept whatever version is here"
            ));
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("{LOCK}: `{line}` is not `key = \"value\"`"))?;
        let value = value
            .trim()
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .ok_or_else(|| format!("{LOCK}: `{line}` has an unquoted value"))?;
        match key.trim() {
            "version" => version = Some(value.to_string()),
            "sha256" => sha256 = Some(value.to_string()),
            other => return Err(format!("{LOCK}: unknown key `{other}`")),
        }
    }
    Ok(Lock {
        version: version.ok_or_else(|| format!("{LOCK} has no `version`"))?,
        sha256: sha256.ok_or_else(|| format!("{LOCK} has no `sha256`"))?,
    })
}

/// Where `script` and `manifest` stand against `lock` (`None` for no lock yet).
pub fn state(script: &str, manifest: &str, lock: Option<&Lock>) -> Result<State, String> {
    let Some(lock) = lock else {
        return Ok(State::NoLock);
    };
    let same_digest = digest(script, manifest)? == lock.sha256;
    let order = numbers(&feature_version(manifest)?)?.cmp(&numbers(&lock.version)?);
    Ok(match (same_digest, order) {
        (_, std::cmp::Ordering::Less) => State::VersionBehind,
        (true, std::cmp::Ordering::Equal) => State::InStep,
        (false, std::cmp::Ordering::Equal) => State::ChangedWithoutBump,
        (true, std::cmp::Ordering::Greater) => State::BumpedWithoutChange,
        (false, std::cmp::Ordering::Greater) => State::LockStale,
    })
}

/// The pair `sync` records for `script` and `manifest`, and the manifest to write. A changed feature
/// with its version not raised (or below the lock's) gets the lock's next patch; a version below the lock
/// with nothing changed goes back to the lock's; every other state keeps the manifest's version.
pub fn settle(script: &str, manifest: &str, lock: Option<&Lock>) -> Result<(String, Lock), String> {
    let changed = lock.is_some_and(|l| digest(script, manifest).map_or(true, |d| d != l.sha256));
    let manifest = match (state(script, manifest, lock)?, lock) {
        (State::ChangedWithoutBump | State::VersionBehind, Some(l)) if changed => {
            with_version(manifest, &next_patch(&l.version)?)?
        }
        (State::VersionBehind, Some(l)) => with_version(manifest, &l.version)?,
        _ => manifest.to_string(),
    };
    let lock = Lock {
        version: feature_version(&manifest)?,
        sha256: digest(script, &manifest)?,
    };
    Ok((manifest, lock))
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = "{\n  \"id\": \"bynk\",\n  \"version\": \"1.1.3\",\n  \"options\": { \"version\": { \"type\": \"string\" } }\n}\n";

    #[test]
    fn the_digest_ignores_the_version_value_and_nothing_else() {
        let a = digest("echo hi\n", JSON).unwrap();
        let moved = JSON.replace("1.1.3", "9.9.9");
        assert_eq!(a, digest("echo hi\n", &moved).unwrap());
        assert_ne!(a, digest("echo ho\n", JSON).unwrap());
        assert_ne!(
            a,
            digest("echo hi\n", &JSON.replace("bynk", "bynx")).unwrap()
        );
    }

    #[test]
    fn the_digest_is_not_moved_by_text_crossing_the_files_boundary() {
        assert_ne!(
            digest("ab", "{\"version\": \"1.0.0\"}").unwrap(),
            digest("a", "b{\"version\": \"1.0.0\"}").unwrap()
        );
    }

    #[test]
    fn the_lock_round_trips() {
        let lock = Lock {
            version: "1.2.3".into(),
            sha256: "ab".repeat(32),
        };
        assert_eq!(parse(&render(&lock)).unwrap(), lock);
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(numbers("1.1.10").unwrap() > numbers("1.1.9").unwrap());
        assert_eq!(next_patch("1.1.9").unwrap(), "1.1.10");
        assert!(numbers("1.x.0").is_err());
    }

    #[test]
    fn a_lock_with_conflict_markers_says_how_to_recover() {
        let e = parse("<<<<<<< HEAD\nversion = \"1.0.0\"\n=======\n>>>>>>> x\n").unwrap_err();
        assert!(
            e.contains("git checkout origin/main -- features/bynk.lock"),
            "{e}"
        );
        assert!(e.contains("do not delete"), "{e}");
    }

    #[test]
    fn a_malformed_lock_is_an_error() {
        assert!(parse("version = \"1.0.0\"\n").is_err());
        assert!(parse("version = 1\nsha256 = \"x\"\n").is_err());
        assert!(parse("version = \"1\"\nsha256 = \"x\"\nwhat = \"y\"\n").is_err());
    }
}
