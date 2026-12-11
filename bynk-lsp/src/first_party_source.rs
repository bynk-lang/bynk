//! #5349 (ADR 0057, 0095, amended): the source of a first-party (`bynk.*`) unit, written where an
//! editor can open it.
//!
//! The standard library's sources are embedded in the toolchain (`bynk-std`), so there is no file
//! to point a go-to-definition or a document link at. This writes each unit, on first need, to
//! `<bynk_home>/std/<toolchain version>/<identity path>` (`bynk/url.bynk`), read-only, and hands
//! back the path, so every client that can open a `file://` location can read it. Nothing reads the
//! file back: the server always uses the embedded text, so an edit to a copy changes nothing.
//!
//! The write is lazy and atomic (a temporary file, then a rename) and is skipped when the file's
//! content already matches, so two servers asking at once do not race. When the store directory
//! cannot be found or written, the answer is `None` and the caller behaves as it did before this
//! existed: no location and no link.

#[cfg(test)]
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The directory under the store root that holds the sources.
const STD_DIR: &str = "std";

/// The toolchain version a materialised tree is filed under, so two versions never share a file.
const TOOLCHAIN_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
thread_local! {
    /// A store root that stands in for `bynk_home()` on this thread: set by a test through
    /// [`override_store_root`], so no test touches the process-wide environment.
    static STORE_ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// While the returned guard lives, this thread uses `root` as the store root instead of
/// `bynk_home()`. For tests: the environment is process-wide, a thread-local is not.
#[cfg(test)]
pub fn override_store_root(root: PathBuf) -> StoreRootOverride {
    STORE_ROOT.with(|r| *r.borrow_mut() = Some(root));
    StoreRootOverride
}

/// Ends an [`override_store_root`] when dropped.
#[cfg(test)]
pub struct StoreRootOverride;

#[cfg(test)]
impl Drop for StoreRootOverride {
    fn drop(&mut self) {
        STORE_ROOT.with(|r| *r.borrow_mut() = None);
    }
}

/// The store root: this thread's override, else `$BYNK_HOME` and its fallbacks.
fn store_root() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(root) = STORE_ROOT.with(|r| r.borrow().clone()) {
        return Some(root);
    }
    bynk_project::lock::bynk_home()
}

/// The file for the first-party unit whose permanent identity path is `identity_path`
/// (`bynk/url.bynk`), written if need be. `None` without a store directory or when it cannot be
/// written.
pub fn materialise(identity_path: &str) -> Option<PathBuf> {
    let home = store_root()?;
    materialise_in(&home, identity_path)
}

/// [`materialise`] under an explicit store root.
pub fn materialise_in(home: &Path, identity_path: &str) -> Option<PathBuf> {
    let unit = unit_by_identity_path(identity_path)?;
    let target = path_in(home, identity_path);
    write_if_changed(&target, unit.source).ok()?;
    Some(target)
}

/// Where the source for `identity_path` lives under `home`, whether or not it is written.
pub fn path_in(home: &Path, identity_path: &str) -> PathBuf {
    home.join(STD_DIR)
        .join(TOOLCHAIN_VERSION)
        .join(identity_path)
}

/// The first-party unit that has `identity_path`.
fn unit_by_identity_path(identity_path: &str) -> Option<&'static bynk_check::firstparty::Unit> {
    bynk_check::firstparty::UNITS
        .iter()
        .find(|unit| unit.identity_path == identity_path)
}

/// Whether `path` is a materialised first-party source of any toolchain version: a file under
/// `<bynk_home>/std/`. The server treats such a file as read-only and gives it no diagnostics and
/// no code actions (it is never a project file).
pub fn is_materialised(path: &Path) -> bool {
    let Some(home) = store_root() else {
        return false;
    };
    is_materialised_in(&home, path)
}

/// [`is_materialised`] under an explicit store root.
pub fn is_materialised_in(home: &Path, path: &Path) -> bool {
    path.starts_with(home.join(STD_DIR))
}

/// Write `text` to `target`, read-only, unless it already holds exactly that.
fn write_if_changed(target: &Path, text: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(target).is_ok_and(|current| current == text) {
        return Ok(());
    }
    let parent = target
        .parent()
        .ok_or_else(|| std::io::Error::other("a source file has a directory"))?;
    std::fs::create_dir_all(parent)?;
    // A name of our own, in the same directory so the rename stays on one filesystem. The process
    // id keeps two servers apart and the counter two requests of one server: the language server
    // runs requests concurrently, and two writers of one temporary file could rename a
    // half-written copy into place.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temp = parent.join(format!(
        ".{}.{}.{}.tmp",
        target.file_name().and_then(|n| n.to_str()).unwrap_or("src"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = std::fs::write(&temp, text).and_then(|()| {
        let mut permissions = std::fs::metadata(&temp)?.permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&temp, permissions)?;
        replace(&temp, target, text)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Whether `target` already holds exactly `text`.
fn holds(target: &Path, text: &str) -> bool {
    std::fs::read_to_string(target).is_ok_and(|current| current == text)
}

/// Rename `temp` over `target`. A read-only target cannot be replaced on Windows, and a target
/// another request is replacing at the same moment may refuse the rename for a while, so a
/// refusal is met in order: if the target already holds `text` another writer won and this one
/// is done; else the target is made writable and removed, and the rename tried again; and if
/// that is refused too, the answer is whether the target holds `text` by now.
fn replace(temp: &Path, target: &Path, text: &str) -> std::io::Result<()> {
    let Err(first) = std::fs::rename(temp, target) else {
        return Ok(());
    };
    if holds(target, text) {
        let _ = std::fs::remove_file(temp);
        return Ok(());
    }
    if let Ok(metadata) = std::fs::metadata(target) {
        let mut permissions = metadata.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = std::fs::set_permissions(target, permissions);
    }
    let _ = std::fs::remove_file(target);
    match std::fs::rename(temp, target) {
        Ok(()) => Ok(()),
        Err(_) if holds(target, text) => {
            let _ = std::fs::remove_file(temp);
            Ok(())
        }
        Err(_) => Err(first),
    }
}

#[cfg(test)]
mod tests {
    // OS tier (`.config/os-surface.toml`): permissions, rename over a read-only file and the
    // path forms are the platform's.
    mod os {
        use super::super::*;

        fn store(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!("bynk-fp-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            dir
        }

        fn url_unit() -> &'static bynk_check::firstparty::Unit {
            unit_by_identity_path("bynk/url.bynk").expect("`bynk.url` is first-party")
        }

        /// The source is written under the toolchain version, read-only, with exactly the embedded
        /// text.
        #[test]
        fn writes_a_read_only_copy_under_the_version() {
            let home = store("write");
            let path = materialise_in(&home, "bynk/url.bynk").expect("written");
            assert_eq!(
                path,
                home.join("std")
                    .join(TOOLCHAIN_VERSION)
                    .join("bynk/url.bynk")
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), url_unit().source);
            assert!(std::fs::metadata(&path).unwrap().permissions().readonly());
            assert!(is_materialised_in(&home, &path));
            assert!(!is_materialised_in(&home, Path::new("/project/src/a.bynk")));
            std::fs::remove_dir_all(&home).unwrap();
        }

        /// A second call finds the file as it should be and does not write again; a changed copy is
        /// put right, with no temporary file left behind.
        #[test]
        fn is_idempotent_and_repairs_a_changed_copy() {
            let home = store("repair");
            let path = materialise_in(&home, "bynk/url.bynk").unwrap();
            let before = std::fs::metadata(&path).unwrap().modified().unwrap();
            assert_eq!(materialise_in(&home, "bynk/url.bynk").unwrap(), path);
            assert_eq!(
                std::fs::metadata(&path).unwrap().modified().unwrap(),
                before
            );
            let mut permissions = std::fs::metadata(&path).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            std::fs::set_permissions(&path, permissions).unwrap();
            std::fs::write(&path, "edited").unwrap();
            materialise_in(&home, "bynk/url.bynk").unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), url_unit().source);
            let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
                .collect();
            assert!(leftovers.is_empty(), "{leftovers:?}");
            std::fs::remove_dir_all(&home).unwrap();
        }

        /// Concurrent requests for one unit (the server runs them together) each get the file, and
        /// no temporary file is left: each writer has a temporary name of its own.
        #[test]
        fn concurrent_requests_all_get_the_file() {
            let home = store("concurrent");
            let results: Vec<Option<PathBuf>> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..16)
                    .map(|_| scope.spawn(|| materialise_in(&home, "bynk/url.bynk")))
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });
            assert!(results.iter().all(Option::is_some), "{results:?}");
            let path = results[0].clone().unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), url_unit().source);
            let leftovers = std::fs::read_dir(path.parent().unwrap())
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
                .count();
            assert_eq!(leftovers, 0);
            std::fs::remove_dir_all(&home).unwrap();
        }

        /// When the store cannot be written (a file where the directory should be), the answer is
        /// `None`, so the caller does what it did before; an unknown unit is `None` too.
        #[test]
        fn falls_back_to_none_when_it_cannot_write() {
            let home = store("blocked");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::write(home.join("std"), "not a directory").unwrap();
            assert_eq!(materialise_in(&home, "bynk/url.bynk"), None);
            assert_eq!(materialise_in(&home, "bynk/nope.bynk"), None);
            std::fs::remove_dir_all(&home).unwrap();
        }
    }
}
