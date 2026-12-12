//! #3519 (slice 1b, ADR 0808): the rewriter's test engine, `html-rewriter-wasm`, is a first-party npm
//! pin that a project carries only when it uses the unit. Driven through the binary, since the lock is
//! what a project reads.

use std::path::PathBuf;
use std::process::Command;

const PAGE: &str = "\
commons shop.page {
	uses bynk.html
	uses bynk.html.rewriter

	fn banner() -> HtmlRewriter {
		HtmlRewriter.empty().on(\"body\", [Edit.Prepend(html\"<p>hi</p>\")])
	}
}
";

const PLAIN: &str = "commons shop.page {\n\tfn one() -> Int {\n\t\t1\n\t}\n}\n";

fn project(name: &str, source: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    let shop = root.join("apps/shop");
    std::fs::create_dir_all(shop.join("src/shop")).unwrap();
    std::fs::write(
        root.join("bynk.toml"),
        "[workspace]\nmembers = [\"packages/*\", \"apps/*\"]\n",
    )
    .unwrap();
    // A lock is written for a project with a dependency, so it has one (a package with one commons).
    std::fs::create_dir_all(root.join("packages/lib/src")).unwrap();
    std::fs::write(
        root.join("packages/lib/bynk.toml"),
        "[package]\nname = \"acme-labs/lib\"\nversion = \"1.0.0\"\nexports = [\"unit\"]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("packages/lib/src/unit.bynk"),
        "commons unit\n\nfn one() -> Int {\n  1\n}\n",
    )
    .unwrap();
    std::fs::write(
        shop.join("bynk.toml"),
        "[project]\nname = \"shop\"\n\n[dependencies]\nlib = { package = \"acme-labs/lib\", path = \"../../packages/lib\" }\n\n[unstable]\nallow = [\"bynk.html.rewriter\", \"bynk.html.typed\"]\n",
    )
    .unwrap();
    std::fs::write(shop.join("src/shop/page.bynk"), source).unwrap();
    shop
}

/// The project's check, and the workspace's `bynk.lock` it wrote.
fn check(shop: &PathBuf) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .args(["check", "."])
        .current_dir(shop)
        .output()
        .expect("spawn bynk");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{said}");
    std::fs::read_to_string(shop.join("../../bynk.lock")).unwrap_or_default()
}

/// A project that `uses bynk.html.rewriter` locks the pin as a first-party row that needs no approval,
/// and one that does not (or only mentions the name) locks nothing.
#[test]
fn using_the_rewriter_locks_its_test_engine_and_nothing_else_does() {
    let using = check(&project("rewriter-lock-using", PAGE));
    assert!(
        using.contains("[[npm]]\npackage = \"html-rewriter-wasm\"\nrange = \"0.4.1\"\nrequired-by = [\"bynk-std\"]\nfirst-party = true\n"),
        "{using}"
    );
    assert!(!using.contains("approved"), "{using}");

    let plain = check(&project("rewriter-lock-plain", PLAIN));
    assert!(!plain.contains("html-rewriter-wasm"), "{plain}");

    let words = check(&project(
        "rewriter-lock-words",
        "commons shop.page {\n\t// uses bynk.html.rewriter\n\tconst NOTE: String = \"uses bynk.html.rewriter\"\n}\n",
    ));
    assert!(!words.contains("html-rewriter-wasm"), "{words}");
}

/// Every file under `dir`, relative to it.
fn files_under(dir: &std::path::Path) -> Vec<String> {
    fn walk(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, base, out);
            } else {
                out.push(path.strip_prefix(base).unwrap().display().to_string());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

/// Compile the project to `out` and answer what it wrote and its `package.json`.
fn compile(shop: &PathBuf) -> (Vec<String>, String) {
    compile_for(shop, "bundle")
}

/// [`compile`] for a build target (`bundle` or `workers`).
fn compile_for(shop: &PathBuf, target: &str) -> (Vec<String>, String) {
    let out = shop.join("out");
    let run = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .args(["compile", ".", "--target", target, "-o"])
        .arg(&out)
        .current_dir(shop)
        .output()
        .expect("spawn bynk");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(run.status.success(), "{said}");
    let manifest = std::fs::read_to_string(out.join("package.json")).unwrap_or_default();
    (files_under(&out), manifest)
}

/// A project that never builds a rewriter emits nothing of it. One that does emits only the small
/// builders module (`htmlrewriter.ts`): the runner (`htmlrewrite.ts`), the test engine and the npm
/// package behind it are reached only by `transform`, and the engine only by a test build, since a
/// deployed Worker runs workerd's own `HTMLRewriter`.
#[test]
fn only_a_project_that_builds_a_rewriter_emits_the_builders_and_never_the_runner_or_engine() {
    for (name, source, adapter) in [
        (
            "rewriter-emit-html-only",
            "commons shop.page {\n\tuses bynk.html\n\n\tfn note() -> Html {\n\t\thtml\"<p>hi</p>\"\n\t}\n}\n",
            false,
        ),
        ("rewriter-emit-rewriter", PAGE, true),
        ("rewriter-emit-plain", PLAIN, false),
    ] {
        let (files, manifest) = compile(&project(name, source));
        assert_eq!(
            files
                .iter()
                .any(|f| f.ends_with("htmlrewriter.ts") && !f.contains("testing")),
            adapter,
            "{name}: {files:?}"
        );
        assert!(
            files.iter().all(|f| !f.contains("testing/htmlrewriter")),
            "{name}: {files:?}"
        );
        assert!(
            !manifest.contains("html-rewriter-wasm"),
            "{name}: {manifest}"
        );
    }
}

/// The test runner registers the engine on both targets (an integration suite on `workers` runs in Node
/// too), but that is a test build: a deployed build of either target carries no engine and no npm package.
#[test]
fn a_deployed_build_of_either_target_carries_no_test_engine() {
    for target in ["bundle", "workers"] {
        let (files, manifest) =
            compile_for(&project(&format!("rewriter-emit-{target}"), PAGE), target);
        assert!(
            files.iter().all(|f| !f.contains("testing/htmlrewriter")),
            "{target}: {files:?}"
        );
        assert!(
            !manifest.contains("html-rewriter-wasm"),
            "{target}: {manifest}"
        );
    }
}
