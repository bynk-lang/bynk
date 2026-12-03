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
            State::NoLock => {
                Some("the lock that records the feature's version and digest is missing")
            }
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
    let same_version = feature_version(manifest)? == lock.version;
    Ok(match (same_digest, same_version) {
        (true, true) => State::InStep,
        (false, true) => State::ChangedWithoutBump,
        (true, false) => State::BumpedWithoutChange,
        (false, false) => State::LockStale,
    })
}

/// The pair `sync` records for `script` and `manifest`: [`State::ChangedWithoutBump`] raises the patch
/// (through `bump`, which returns the manifest with its version raised), every other state keeps the
/// manifest as it is. Returns the manifest to write and the lock to write.
pub fn settle(
    script: &str,
    manifest: &str,
    lock: Option<&Lock>,
    bump: impl Fn(&str) -> Result<String, String>,
) -> Result<(String, Lock), String> {
    let manifest = match state(script, manifest, lock)? {
        State::ChangedWithoutBump => bump(manifest)?,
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
    fn a_malformed_lock_is_an_error() {
        assert!(parse("version = \"1.0.0\"\n").is_err());
        assert!(parse("version = 1\nsha256 = \"x\"\n").is_err());
        assert!(parse("version = \"1\"\nsha256 = \"x\"\nwhat = \"y\"\n").is_err());
    }
}
