//! #5049: an identity for what a Worker's `.bynk` line mapping was built from.
//!
//! `bynk tail` maps a deployed Worker's stack frames through its own build's source maps, so the
//! mapping is right only if that build read the same sources as the deploy did. This hashes
//! exactly what the compiler's source maps for a Worker carry: the `.bynk` files they name and the
//! text of each (`sourcesContent`), with the compiler's version, which decides how lines are mapped.
//!
//! It is deliberately **not** a hash of the emitted TypeScript: a deploy build that records a
//! sample of requests (`trace_sample`) emits different code from `bynk tail`'s build of the same
//! sources, and the maps hold absolute paths. Each source is keyed by its path relative to the
//! project root (a source outside it by the `..` path to it from the root), after canonicalising
//! both, so the same sources in the same layout give the same id on any machine. A change to a
//! file the Worker's maps do not name changes nothing; maps a bundler or Wrangler leaves in a
//! dot-directory (`.wrangler`) are not the compiler's and are not read.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// The build identity of the Worker built in `worker_dir` (its `*.map` files), for the project at
/// `project_root`: 16 hex characters. `None` when the directory holds no readable source map, or
/// a source a map names cannot be read, so there is nothing sound to compare.
pub(crate) fn of_worker(worker_dir: &Path, project_root: &Path) -> Option<String> {
    let root = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    // (path relative to the project, hash of its text) of every `.bynk` source any map names.
    let mut sources: BTreeMap<String, String> = BTreeMap::new();
    let mut found = false;
    if !collect(worker_dir, (project_root, &root), &mut sources, &mut found) || !found {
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

/// Read every compiler source map under `dir` into `sources`; `false` when a source cannot be read.
fn collect(
    dir: &Path,
    roots: (&Path, &Path),
    sources: &mut BTreeMap<String, String>,
    found: &mut bool,
) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let hidden = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with('.') || n == "node_modules");
        if path.is_dir() {
            // Installed packages and tool state (`.wrangler`) are not the compiler's output.
            if !hidden && !collect(&path, roots, sources, found) {
                return false;
            }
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
                let Some(name) = name.as_str().filter(|n| n.ends_with(".bynk")) else {
                    continue;
                };
                // The text the compiler read; a map without it falls back to the file itself.
                let text = match contents.and_then(|c| c.get(i)).and_then(|t| t.as_str()) {
                    Some(text) => text.to_string(),
                    None => {
                        let file = if Path::new(name).is_absolute() {
                            PathBuf::from(name)
                        } else {
                            roots.0.join(name)
                        };
                        match std::fs::read_to_string(&file) {
                            Ok(text) => text,
                            // Not readable: say nothing rather than hash a gap.
                            Err(_) => return false,
                        }
                    }
                };
                let text_hash: String = Sha256::digest(text.as_bytes())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                sources.insert(key(name, roots), text_hash);
            }
        }
    }
    true
}

/// `name`, a source as a map names it, relative to the project root: the same on any machine.
fn key(name: &str, (project_root, root): (&Path, &Path)) -> String {
    let path = Path::new(name);
    if !path.is_absolute() {
        // A name the compiler gives itself (`bynk/locale/types.bynk`): it is the same everywhere.
        return slashed(path);
    }
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    for (base, source) in [(root, &canonical), (project_root, &path.to_path_buf())] {
        if let Ok(relative) = source.strip_prefix(base) {
            return slashed(relative);
        }
    }
    slashed(&relative_from(root, &canonical))
}

/// `path` as seen from `base`, going up with `..` where it is not below it.
fn relative_from(base: &Path, path: &Path) -> PathBuf {
    let (base, path): (Vec<Component>, Vec<Component>) =
        (base.components().collect(), path.components().collect());
    let common = base.iter().zip(&path).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..base.len() {
        out.push("..");
    }
    for part in &path[common..] {
        out.push(part);
    }
    out
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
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
        fn cleanup(worker: &Path) {
            let _ = std::fs::remove_dir_all(worker.parent().unwrap().parent().unwrap());
        }

        /// A source outside the project root (a path dependency beside it) is keyed by its path
        /// from the root, so two machines with the same layout agree.
        #[test]
        fn a_source_outside_the_project_has_a_machine_independent_key() {
            let make = |name: &str, base: &str| {
                let worker = project(name, &format!("{base}/shop"), "context shop");
                let map = serde_json::json!({
                    "version": 3, "file": "x.ts",
                    "sources": [format!("{base}/shared/x.bynk")],
                    "sourcesContent": ["context shared"], "mappings": ";AASA",
                });
                std::fs::write(worker.join("x.ts.map"), map.to_string()).unwrap();
                worker
            };
            let (a, b) = (make("out-a", "/home/ann/work"), make("out-b", "/ci/build"));
            let id_a = of_worker(&a, Path::new("/home/ann/work/shop")).unwrap();
            let id_b = of_worker(&b, Path::new("/ci/build/shop")).unwrap();
            assert_eq!(id_a, id_b);
            // A different sibling text is a different identity.
            let c = make("out-c", "/ci/build");
            let map = serde_json::json!({
                "version": 3, "file": "x.ts", "sources": ["/ci/build/shared/x.bynk"],
                "sourcesContent": ["context shared // edited"], "mappings": ";AASA",
            });
            std::fs::write(c.join("x.ts.map"), map.to_string()).unwrap();
            assert_ne!(id_a, of_worker(&c, Path::new("/ci/build/shop")).unwrap());
            for w in [a, b, c] {
                cleanup(&w);
            }
        }

        /// Only the compiler's own `.bynk` sources count: a map Wrangler leaves in `.wrangler`, or
        /// one naming generated TypeScript, does not move the identity.
        #[test]
        fn tool_state_and_generated_sources_do_not_change_the_identity() {
            let worker = project("tool", "/p/shop", "context shop");
            let before = of_worker(&worker, Path::new("/p/shop")).unwrap();
            let hidden = worker.join(".wrangler").join("tmp");
            std::fs::create_dir_all(&hidden).unwrap();
            let stray = serde_json::json!({
                "version": 3, "sources": ["/tmp/dyn-1/gen.bynk"],
                "sourcesContent": ["anything"], "mappings": "",
            });
            std::fs::write(hidden.join("bundle.js.map"), stray.to_string()).unwrap();
            let generated = serde_json::json!({
                "version": 3, "sources": ["/tmp/dyn-2/index.ts"],
                "sourcesContent": ["export {}"], "mappings": "",
            });
            std::fs::write(worker.join("g.ts.map"), generated.to_string()).unwrap();
            assert_eq!(of_worker(&worker, Path::new("/p/shop")).unwrap(), before);
            cleanup(&worker);
        }

        /// A source that cannot be read leaves no identity, not the identity of an empty file.
        #[test]
        fn an_unreadable_source_leaves_no_identity() {
            let worker = project("unread", "/p/shop", "context shop");
            let map = serde_json::json!({
                "version": 3, "sources": ["/p/shop/src/missing.bynk"], "mappings": "",
            });
            std::fs::write(worker.join("m.ts.map"), map.to_string()).unwrap();
            assert_eq!(of_worker(&worker, Path::new("/p/shop")), None);
            cleanup(&worker);
        }
    }
}
