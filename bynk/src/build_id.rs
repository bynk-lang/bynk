//! #5049: an identity for what a Worker's `.bynk` line mapping was built from.
//!
//! `bynk tail` maps a deployed Worker's stack frames through its own build's source maps, so the
//! mapping is right only if that build read the same sources as the deploy did. This hashes
//! exactly what a Worker's source maps carry (the `.bynk` files they name and the text of each,
//! `sourcesContent`) with the compiler's version, which decides how lines are mapped.
//!
//! It is deliberately **not** a hash of the emitted TypeScript: a deploy build that records a
//! sample of requests (`trace_sample`) emits different code from `bynk tail`'s build of the same
//! sources, and the maps hold absolute paths. Paths are taken relative to the project root, so the
//! same sources give the same id on any machine. A change to a file the Worker's maps do not
//! name changes nothing.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

/// The build identity of the Worker built in `worker_dir` (its `*.map` files), for the project at
/// `project_root`: 16 hex characters. `None` when the directory holds no readable source map, so
/// there is nothing to compare.
pub(crate) fn of_worker(worker_dir: &Path, project_root: &Path) -> Option<String> {
    // (path relative to the project, hash of its text) of every source any map names.
    let mut sources: BTreeMap<String, String> = BTreeMap::new();
    let mut found = false;
    collect(worker_dir, project_root, &mut sources, &mut found);
    if !found {
        return None;
    }
    let mut hasher = Sha256::new();
    hasher.update(b"bynk-build-id\0");
    hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
    for (path, text_hash) in &sources {
        hasher.update(b"\0");
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(text_hash.as_bytes());
    }
    let digest = hasher.finalize();
    Some(digest.iter().take(8).map(|b| format!("{b:02x}")).collect())
}

fn collect(
    dir: &Path,
    project_root: &Path,
    sources: &mut BTreeMap<String, String>,
    found: &mut bool,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // Installed packages are not the project's sources.
            if path.file_name().is_some_and(|n| n == "node_modules") {
                continue;
            }
            collect(&path, project_root, sources, found);
        } else if path.extension().is_some_and(|e| e == "map")
            && let Some(doc) = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            && doc.get("version").and_then(|v| v.as_u64()) == Some(3)
        {
            *found = true;
            let names = doc.get("sources").and_then(|s| s.as_array());
            let contents = doc.get("sourcesContent").and_then(|s| s.as_array());
            for (i, name) in names.into_iter().flatten().enumerate() {
                let Some(name) = name.as_str() else { continue };
                // The text the compiler read; a map without it falls back to the file itself.
                let text = contents
                    .and_then(|c| c.get(i))
                    .and_then(|t| t.as_str())
                    .map(str::to_string)
                    .or_else(|| std::fs::read_to_string(name).ok())
                    .unwrap_or_default();
                let relative = Path::new(name).strip_prefix(project_root).map_or_else(
                    |_| name.to_string(),
                    |p| p.to_string_lossy().replace('\\', "/"),
                );
                let text_hash: String = Sha256::digest(text.as_bytes())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                sources.insert(relative, text_hash);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The OS tier (`ci-os-tier`) runs the tests under `os::` on Windows and macOS too: the
    // identity reads real directories and takes paths relative to the project root, which must
    // come out the same with either platform's separators (`.config/os-surface.toml`).
    mod os {
        use super::*;

        fn project(name: &str, root: &str, text: &str) -> std::path::PathBuf {
            let base =
                std::env::temp_dir().join(format!("bynk-build-id-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let worker = base.join("workers").join("shop");
            std::fs::create_dir_all(&worker).unwrap();
            let map = serde_json::json!({
                "version": 3, "file": "h.ts",
                "sources": [format!("{root}/src/a.bynk"), "bynk/locale/types.bynk"],
                "sourcesContent": [text, "context bynk.locale"],
                "mappings": ";AASA",
            });
            std::fs::write(worker.join("h.ts.map"), map.to_string()).unwrap();
            worker
        }

        #[test]
        fn the_same_sources_give_the_same_id_wherever_the_project_lives() {
            let a = project("a", "/home/ann/shop", "context shop");
            let b = project("b", "/ci/work/shop", "context shop");
            let id_a = of_worker(&a, Path::new("/home/ann/shop")).unwrap();
            let id_b = of_worker(&b, Path::new("/ci/work/shop")).unwrap();
            assert_eq!(id_a, id_b);
            assert_eq!(id_a.len(), 16);
            assert!(id_a.chars().all(|c| c.is_ascii_hexdigit()));
            let _ = std::fs::remove_dir_all(a.parent().unwrap().parent().unwrap());
            let _ = std::fs::remove_dir_all(b.parent().unwrap().parent().unwrap());
        }

        #[test]
        fn a_changed_source_gives_another_id() {
            let a = project("c", "/p/shop", "context shop");
            let b = project("d", "/p/shop", "context shop // edited");
            assert_ne!(
                of_worker(&a, Path::new("/p/shop")),
                of_worker(&b, Path::new("/p/shop"))
            );
            let _ = std::fs::remove_dir_all(a.parent().unwrap().parent().unwrap());
            let _ = std::fs::remove_dir_all(b.parent().unwrap().parent().unwrap());
        }

        #[test]
        fn a_worker_with_no_source_map_has_no_id() {
            let dir =
                std::env::temp_dir().join(format!("bynk-build-id-none-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("index.js"), "x").unwrap();
            assert_eq!(of_worker(&dir, Path::new("/p")), None);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
