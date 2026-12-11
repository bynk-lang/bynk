//! #5302: `bynk test --mutate-fast`'s replacement for `tsc`: the emitted TypeScript, stripped of
//! its types in process, written where `tsc` would have written its JavaScript.
//!
//! The emitter's TypeScript is strip-only (ADR 0136), so erasing the types is all `tsc` did to
//! produce the JavaScript; what `tsc` also did, and this does not, is type-check it. A mutant
//! `tsc` would refuse therefore runs here. `mutate.rs` says which results are checked again.

use std::path::Path;

/// Strip every `.ts` file under `output_root` to `<out_js_root>/<same path>.js`, and copy its
/// `.json` files alongside (`resolveJsonModule`), as the emitted `tsconfig.json` has `tsc` do.
///
/// Left alone, as `tsc` leaves them: declaration files, `node_modules`, `out-js` itself, and the
/// `bynk-client` modules the config excludes.
pub fn strip_emitted(output_root: &Path, out_js_root: &Path) -> Result<(), String> {
    walk(output_root, output_root, out_js_root)
}

fn walk(root: &Path, dir: &Path, out_js_root: &Path) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| io_error("read", dir, &e))?;
    for entry in entries {
        let path = entry.map_err(|e| io_error("read", dir, &e))?.path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if path.is_dir() {
            if name != "node_modules" && path != out_js_root {
                walk(root, &path, out_js_root)?;
            }
        } else if let Some(target) = target_of(root, &path, name, out_js_root) {
            write_stripped(&path, &target, name.ends_with(".ts"))?;
        }
    }
    Ok(())
}

/// Where `tsc` would have put the output for this file, when it emits one.
fn target_of(
    root: &Path,
    path: &Path,
    name: &str,
    out_js_root: &Path,
) -> Option<std::path::PathBuf> {
    let relative = path.strip_prefix(root).ok()?;
    let skipped =
        name.ends_with(".d.ts") || name == "bynk-client.ts" || name.ends_with(".bynk-client.ts");
    if name.ends_with(".ts") && !skipped {
        Some(out_js_root.join(relative).with_extension("js"))
    } else if name.ends_with(".json") && !matches!(name, "tsconfig.json" | "package.json") {
        Some(out_js_root.join(relative))
    } else {
        None
    }
}

fn write_stripped(from: &Path, to: &Path, strip: bool) -> Result<(), String> {
    let source = std::fs::read_to_string(from).map_err(|e| io_error("read", from, &e))?;
    let text = if strip {
        bynk_strip::strip_types(&source, &from.display().to_string())
            .map_err(|e| format!("could not strip the types of {}: {e}", from.display()))?
    } else {
        source
    };
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_error("create", parent, &e))?;
    }
    std::fs::write(to, text).map_err(|e| io_error("write", to, &e))
}

fn io_error(what: &str, path: &Path, e: &std::io::Error) -> String {
    format!("could not {what} {}: {e}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `tsc` emits for, and what it leaves alone, as the emitted `tsconfig.json` says.
    #[test]
    fn targets_follow_what_tsc_would_emit() {
        let (root, js) = (Path::new("/o"), Path::new("/o/out-js"));
        let target = |p: &str| {
            let path = Path::new(p);
            target_of(root, path, path.file_name().unwrap().to_str().unwrap(), js)
        };
        let some = |p: &str| Some(std::path::PathBuf::from(p));
        assert_eq!(target("/o/tests/main.ts"), some("/o/out-js/tests/main.js"));
        assert_eq!(target("/o/data/x.json"), some("/o/out-js/data/x.json"));
        for left in [
            "/o/api.d.ts",
            "/o/bynk-client.ts",
            "/o/web.bynk-client.ts",
            "/o/tsconfig.json",
            "/o/package.json",
            "/o/readme.md",
        ] {
            assert_eq!(target(left), None, "{left}");
        }
    }

    /// The types go and the code stays, in the layout the run of `tests/main.js` expects.
    #[test]
    fn strips_a_tree_into_the_js_root() {
        let dir = std::env::temp_dir().join(format!("bynk-fast-strip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules/x")).unwrap();
        std::fs::write(dir.join("a.ts"), "export const n: number = 1;\n").unwrap();
        std::fs::write(
            dir.join("tests/main.ts"),
            "import { n } from \"../a.js\";\nconsole.log(n as number);\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("node_modules/x/i.ts"),
            "export const z: number = 2;",
        )
        .unwrap();
        let js = dir.join("out-js");
        strip_emitted(&dir, &js).unwrap();
        let a = std::fs::read_to_string(js.join("a.js")).unwrap();
        assert!(a.contains("const n = 1") && !a.contains("number"), "{a}");
        assert!(js.join("tests/main.js").is_file());
        assert!(
            !js.join("node_modules").exists(),
            "node_modules is left alone"
        );
        // Run again over a tree that now holds `out-js`: it is not stripped into itself.
        strip_emitted(&dir, &js).unwrap();
        assert!(!js.join("out-js").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file the stripper cannot read is an error, not a silent skip: the run then fails closed.
    #[test]
    fn a_file_that_does_not_parse_is_an_error() {
        let dir = std::env::temp_dir().join(format!("bynk-fast-strip-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bad.ts"), "const = = =;").unwrap();
        let err = strip_emitted(&dir, &dir.join("out-js")).unwrap_err();
        assert!(err.contains("bad.ts"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
