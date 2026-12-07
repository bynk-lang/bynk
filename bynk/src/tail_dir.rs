//! #5084: one build directory per `bynk tail` run.
//!
//! Every run used to build into `.bynk/tail`, so two unrelated runs from one checkout (a second
//! terminal, a reconnect, an editor extension) replaced the files each other was reading. Now a run
//! builds into `.bynk/tail/run-<pid>-<n>/` and removes it when it ends.
//!
//! Liveness is an advisory file lock, not the pid in the name: the operating system releases the
//! lock when the owner dies however it dies, and a recycled pid cannot make a dead run look live.
//! A run that was killed (SIGKILL, power loss) leaves its directory behind; the next run's
//! [`RunDir::create`] sweeps every directory whose lock it can take, and never one that is held.
//! A directory with no lock file yet is a run that is still creating it, so it is swept only once
//! it is more than a minute old.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

const LOCK: &str = ".lock";
const PREFIX: &str = "run-";
/// How long a directory with no lock file is given to gain one before it counts as abandoned.
const GRACE: Duration = Duration::from_secs(60);

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A run's own build directory, removed when this is dropped (a normal end, an error return, or
/// the stop-signal path, which returns through `tail::run` like any other).
pub struct RunDir {
    path: PathBuf,
    /// Held for the run's life: its lock marks the directory live.
    lock: Option<File>,
}

impl RunDir {
    /// Sweep the directories dead runs left in `<project>/.bynk/tail`, then claim a fresh one.
    pub fn create(project_root: &Path) -> std::io::Result<RunDir> {
        let parent = project_root.join(".bynk").join("tail");
        std::fs::create_dir_all(&parent)?;
        sweep(&parent);
        loop {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("{PREFIX}{}-{n}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
            let lock = File::create(path.join(LOCK))?;
            lock.lock()?;
            return Ok(RunDir {
                path,
                lock: Some(lock),
            });
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for RunDir {
    fn drop(&mut self) {
        // Close the lock file first: Windows will not remove a directory holding an open, locked
        // file. Best effort after that; if something still holds the directory, the next run's
        // sweep takes it.
        drop(self.lock.take());
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Remove the run directories under `parent` whose owner is gone.
fn sweep(parent: &Path) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(PREFIX));
        if ours && path.is_dir() && abandoned(&path) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

fn abandoned(dir: &Path) -> bool {
    match File::options().write(true).open(dir.join(LOCK)) {
        // Taking the lock means no live run holds it.
        Ok(file) => matches!(file.try_lock(), Ok(())),
        // No lock file: a run mid-creation, unless it has been like that for a while.
        Err(_) => std::fs::metadata(dir)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > GRACE),
    }
}

#[cfg(test)]
mod tests {
    // OS tier (`.config/os-surface.toml`): the lock and the directory removal are the platform's.
    mod os {
        use super::super::*;

        fn project(name: &str) -> PathBuf {
            let root =
                std::env::temp_dir().join(format!("bynk-tail-dir-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            root
        }

        #[test]
        fn concurrent_runs_get_distinct_directories_and_neither_disturbs_the_other() {
            let root = project("distinct");
            let a = RunDir::create(&root).unwrap();
            let b = RunDir::create(&root).unwrap();
            assert_ne!(a.path(), b.path());
            std::fs::write(a.path().join("built"), "a").unwrap();
            drop(b);
            assert_eq!(
                std::fs::read_to_string(a.path().join("built")).unwrap(),
                "a"
            );
            let _ = std::fs::remove_dir_all(&root);
        }

        #[test]
        fn a_stale_directory_is_swept_and_a_live_one_is_not() {
            let root = project("sweep");
            let live = RunDir::create(&root).unwrap();
            // A killed run: its directory and lock file remain, its lock does not.
            let stale = root.join(".bynk").join("tail").join("run-999999-0");
            std::fs::create_dir_all(&stale).unwrap();
            std::fs::write(stale.join(LOCK), "").unwrap();
            std::fs::write(stale.join("leftover"), "x").unwrap();
            // Something that is not a run directory is left alone.
            let other = root.join(".bynk").join("tail").join("keep");
            std::fs::create_dir_all(&other).unwrap();

            let next = RunDir::create(&root).unwrap();
            assert!(!stale.exists(), "the dead run's directory is swept");
            assert!(live.path().exists(), "a live run's directory is kept");
            assert!(other.exists());
            drop(next);
            let _ = std::fs::remove_dir_all(&root);
        }

        #[test]
        fn a_lockless_directory_is_given_a_grace_period() {
            let root = project("grace");
            let young = root.join(".bynk").join("tail").join("run-1-1");
            std::fs::create_dir_all(&young).unwrap();
            let _run = RunDir::create(&root).unwrap();
            assert!(
                young.exists(),
                "a run still creating its directory is not swept"
            );
            let _ = std::fs::remove_dir_all(&root);
        }

        #[test]
        fn the_directory_is_removed_when_the_run_ends() {
            let root = project("drop");
            let run = RunDir::create(&root).unwrap();
            let path = run.path().to_path_buf();
            std::fs::create_dir_all(path.join("workers").join("x")).unwrap();
            drop(run);
            assert!(!path.exists());
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
