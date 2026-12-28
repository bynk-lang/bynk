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
//! dot-directory (`.wrangler`) are not the compiler's and are not read. The maps are the Worker's
//! own and the shared ones at the build root, which `bynk tail` maps frames through too; so a
//! change to a shared module moves the identity of every Worker of the build, which can read
//! `differs` for a Worker the change does not touch, never `same` for one it does.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// The first character of an id whose Worker answers a request that names it (#5700,
/// `bynk-emit/runtime/src/build_check.ts`). An id from a `bynk` before that is all hex, so the
/// ledger, a version's facts and a revert each carry whether a build can be asked for, unaided.
const ANSWERS: char = 'w';

/// Whether the Worker of build `id` answers a request that names it.
pub(crate) fn answers_to(id: &str) -> bool {
    id.starts_with(ANSWERS)
}

/// The build identity of the Worker built in `worker_dir` (its `*.map` files), for the project at
/// `project_root`: [`ANSWERS`] and 15 hex characters. `None` when the directory holds no readable source map, or
/// a source a map names cannot be read, so there is nothing sound to compare.
pub(crate) fn of_worker(worker_dir: &Path, project_root: &Path) -> Option<String> {
    let root = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    // (path relative to the project, hash of its text) of every `.bynk` source any map names.
    let mut sources: BTreeMap<String, String> = BTreeMap::new();
    let mut found = false;
    let roots = (project_root, root.as_path());
    if !collect(worker_dir, roots, None, &mut sources, &mut found) {
        return None;
    }
    // The modules a Worker shares (a context it uses, the runtime) are mapped through the maps at
    // the build root, beside its `workers/` directory: `bynk tail` reads them as it does the
    // Worker's own. Another Worker's directory is not this Worker's.
    if let Some(workers) = worker_dir.parent().filter(|p| p.ends_with("workers"))
        && let Some(build_dir) = workers.parent()
        && !collect(build_dir, roots, Some(workers), &mut sources, &mut found)
    {
        return None;
    }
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
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    Some(format!("{ANSWERS}{}", &hex[..15]))
}

/// Read every compiler source map under `dir` (but not under `skip`) into `sources`; `false` when a
/// source cannot be read.
fn collect(
    dir: &Path,
    roots: (&Path, &Path),
    skip: Option<&Path>,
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
            if !hidden
                && skip != Some(path.as_path())
                && !collect(&path, roots, skip, sources, found)
            {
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
    // come out the same with either platform's separators and with the canonical form the
    // platform gives a path (`/private/var` on macOS, `\\?\` on Windows) (`.config/os-surface.toml`).
    mod os {
        use super::*;

        /// A scratch "machine": a real directory, whose `shop` project and `shared` sibling the
        /// maps below name by their real, platform-native paths.
        struct Machine {
            base: PathBuf,
        }

        impl Machine {
            fn new(name: &str) -> Machine {
                let base = std::env::temp_dir()
                    .join(format!("bynk-build-id-{name}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&base);
                std::fs::create_dir_all(base.join("shop").join("src")).unwrap();
                std::fs::create_dir_all(base.join("shared")).unwrap();
                std::fs::create_dir_all(base.join("shop/out/workers/shop")).unwrap();
                Machine { base }
            }

            fn root(&self) -> PathBuf {
                self.base.join("shop")
            }

            fn worker(&self) -> PathBuf {
                self.base.join("shop/out/workers/shop")
            }

            /// A source under the project (`src/a.bynk`) or beside it (`shared/x.bynk`), as the
            /// compiler would: the file exists and a map names it with its text.
            fn source(&self, relative: &str, text: &str) -> serde_json::Value {
                let file = self.base.join(relative);
                std::fs::write(&file, text).unwrap();
                serde_json::json!(file.display().to_string())
            }

            fn map(&self, file: &str, sources: Vec<(serde_json::Value, &str)>) {
                let doc = serde_json::json!({
                    "version": 3, "file": "h.ts",
                    "sources": sources.iter().map(|(s, _)| s.clone()).collect::<Vec<_>>(),
                    "sourcesContent": sources.iter().map(|(_, t)| *t).collect::<Vec<_>>(),
                    "mappings": ";AASA",
                });
                std::fs::write(self.worker().join(file), doc.to_string()).unwrap();
            }

            fn id(&self) -> Option<String> {
                of_worker(&self.worker(), &self.root())
            }
        }

        impl Drop for Machine {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.base);
            }
        }

        #[test]
        fn the_same_sources_give_the_same_id_wherever_the_project_lives() {
            let ids: Vec<String> = ["a", "b"]
                .iter()
                .map(|name| {
                    let m = Machine::new(&format!("same-{name}"));
                    let a = m.source("shop/src/a.bynk", "context shop");
                    // The compiler names its own library sources by a relative name.
                    m.map(
                        "h.ts.map",
                        vec![
                            (a, "context shop"),
                            ("bynk/locale/types.bynk".into(), "context bynk.locale"),
                        ],
                    );
                    m.id().unwrap()
                })
                .collect();
            assert_eq!(ids[0], ids[1]);
            assert_eq!(ids[0].len(), 16);
            assert!(answers_to(&ids[0]) && !answers_to("0123456789abcdef"));
            assert!(ids[0][1..].chars().all(|c| c.is_ascii_hexdigit()));
        }

        #[test]
        fn a_changed_source_gives_another_id() {
            let (a, b) = (Machine::new("chg-a"), Machine::new("chg-b"));
            for (m, text) in [(&a, "context shop"), (&b, "context shop // edited")] {
                let s = m.source("shop/src/a.bynk", text);
                m.map("h.ts.map", vec![(s, text)]);
            }
            assert_ne!(a.id(), b.id());
        }

        #[test]
        fn a_worker_with_no_source_map_has_no_id() {
            let m = Machine::new("none");
            std::fs::write(m.worker().join("index.js"), "x").unwrap();
            assert_eq!(m.id(), None);
        }

        /// A source outside the project root (a path dependency beside it) is keyed by its path
        /// from the root, so two machines with the same layout agree, and its text counts.
        #[test]
        fn a_source_outside_the_project_has_a_machine_independent_key() {
            let make = |name: &str, shared: &str| {
                let m = Machine::new(name);
                let a = m.source("shop/src/a.bynk", "context shop");
                let x = m.source("shared/x.bynk", shared);
                m.map("h.ts.map", vec![(a, "context shop"), (x, shared)]);
                m
            };
            let (a, b) = (
                make("out-a", "context shared"),
                make("out-b", "context shared"),
            );
            assert_eq!(a.id(), b.id());
            assert_ne!(a.id(), make("out-c", "context shared // edited").id());
        }

        /// Only the compiler's own `.bynk` sources count: a map Wrangler leaves in `.wrangler`, or
        /// one naming generated TypeScript, does not move the identity.
        #[test]
        fn tool_state_and_generated_sources_do_not_change_the_identity() {
            let m = Machine::new("tool");
            let a = m.source("shop/src/a.bynk", "context shop");
            m.map("h.ts.map", vec![(a, "context shop")]);
            let before = m.id().unwrap();
            let hidden = m.worker().join(".wrangler").join("tmp");
            std::fs::create_dir_all(&hidden).unwrap();
            let stray = serde_json::json!({
                "version": 3, "sources": ["/tmp/dyn-1/gen.bynk"],
                "sourcesContent": ["anything"], "mappings": "",
            });
            std::fs::write(hidden.join("bundle.js.map"), stray.to_string()).unwrap();
            m.map(
                "g.ts.map",
                vec![(serde_json::json!("/tmp/dyn-2/index.ts"), "export {}")],
            );
            assert_eq!(m.id().unwrap(), before);
        }

        /// A source that cannot be read leaves no identity, not the identity of an empty file.
        #[test]
        fn an_unreadable_source_leaves_no_identity() {
            let m = Machine::new("unread");
            let missing =
                serde_json::json!(m.root().join("src/missing.bynk").display().to_string());
            let doc = serde_json::json!({"version": 3, "sources": [missing], "mappings": ""});
            std::fs::write(m.worker().join("m.ts.map"), doc.to_string()).unwrap();
            assert_eq!(m.id(), None);
        }
    }

    /// The identity across real compiles of one project: a deploy-style build (recording a sample
    /// of requests, for an environment) and `bynk tail`'s build of the same sources get the same
    /// identity, in different build directories; one changed byte of a `.bynk` source gets another.
    mod compiled {
        use super::*;
        use crate::workers;

        fn copy_dir(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap().flatten() {
                let (src, dst) = (entry.path(), to.join(entry.file_name()));
                if src.is_dir() {
                    copy_dir(&src, &dst);
                } else {
                    std::fs::copy(&src, &dst).unwrap();
                }
            }
        }

        fn project(name: &str) -> PathBuf {
            let root =
                std::env::temp_dir().join(format!("bynk-build-id-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            copy_dir(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/hello-world"),
                &root,
            );
            let manifest = std::fs::read_to_string(root.join("bynk.toml")).unwrap();
            std::fs::write(
                root.join("bynk.toml"),
                format!("{manifest}\n[deploy.environments.staging]\ntrace_sample = 0.5\n"),
            )
            .unwrap();
            root
        }

        /// `(worker, identity)` of every Worker the project builds into `build_dir`.
        fn ids(root: &Path, build_dir: &Path, deploy_style: bool) -> Vec<(String, Option<String>)> {
            let build = if deploy_style {
                workers::Build::new(true, true)
                    .no_install(true)
                    .environment("staging")
                    .sampled_traces()
            } else {
                workers::Build::new(false, false).no_install(true)
            };
            assert!(workers::compile_once_reporting(
                root, build_dir, build, None
            ));
            let dir = build_dir.join("workers");
            workers::discover_workers(&dir)
                .into_iter()
                .map(|w| {
                    let id = of_worker(&dir.join(&w), root);
                    (w, id)
                })
                .collect()
        }

        #[test]
        fn a_deploy_style_and_a_tail_style_build_of_the_same_sources_agree() {
            let root = project("compiled");
            let deploy = ids(&root, &root.join(".bynk").join("deploy"), true);
            let tail = ids(&root, &root.join(".bynk").join("tail"), false);
            assert!(!deploy.is_empty());
            assert!(deploy.iter().all(|(_, id)| id.is_some()), "{deploy:?}");
            assert_eq!(
                deploy, tail,
                "the build style and directory do not move the identity"
            );

            // One changed byte of a source a Worker's map names is a different identity.
            let source = root.join("src/hello/text.bynk");
            let mut text = std::fs::read_to_string(&source).unwrap();
            text.push('\n');
            std::fs::write(&source, text).unwrap();
            let edited = ids(&root, &root.join(".bynk").join("tail2"), false);
            assert_ne!(
                tail, edited,
                "an edited source changes some Worker's identity"
            );
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
