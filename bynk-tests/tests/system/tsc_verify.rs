//! v0.9.1: TypeScript verification of emitted output.
//!
//! For every positive fixture, project-form and (#1767) single-file alike,
//! compile to a temp directory and run `tsc --strict --noEmit` over the
//! result. Any TypeScript error fails the fixture and surfaces the raw `tsc`
//! output.
//!
//! This catches emitter bugs that visual review (and the snapshot tests)
//! miss — it's the backstop for every emission change. Per the v0.9.1 spec
//! §4.3:
//!
//! - If `tsc` is unavailable in the environment, the stage **must skip
//!   loudly** so a CI breakage isn't quietly mistaken for green.
//! - In CI the skip is a hard failure; locally it's permitted with a
//!   visible warning. Setting `BYNK_REQUIRE_TSC=1` enforces the strict CI
//!   behaviour; otherwise an unavailable tsc prints a warning and passes.
//! - #1671: the same switch governs the Node strip-types checks (ADR 0136's
//!   strip-only invariant, which `bynk test --inspect` and in-browser eval
//!   depend on). Under it, a missing Node, or one too old for
//!   `stripTypeScriptTypes` (< 22.13), fails rather than skips.

#[path = "../par/mod.rs"]
mod par;
#[path = "../require/mod.rs"]
mod require;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

/// Whether the local `node` exists and is recent enough to be worth invoking for
/// a strip check. The committed `strip_check.mjs` harness performs the precise
/// API gate (`stripTypeScriptTypes`, Node ≥ 22.13) and exits 2 when it is
/// unavailable; this coarse check just avoids spawning an ancient/absent Node.
fn node_present() -> bool {
    Command::new("node")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[derive(Clone)]
struct TscRunner {
    program: String,
    args: Vec<String>,
}

fn discover_tsc() -> Option<TscRunner> {
    if tool_exists("tsc") {
        return Some(TscRunner {
            program: "tsc".to_string(),
            args: vec![],
        });
    }
    if tool_exists("npx") {
        // Pin TypeScript to avoid surprising upgrades: #1672, the newest
        // verified major, the one users get. CI installs both verified majors
        // explicitly, so this fallback is for a local run without `tsc`.
        return Some(TscRunner {
            program: "npx".to_string(),
            args: vec![
                "--yes".to_string(),
                "-p".to_string(),
                format!("typescript@{}", bynk_emit::TYPESCRIPT_MAJOR_TESTED),
                "tsc".to_string(),
            ],
        });
    }
    None
}

/// Build a `Command` for `program`, routing through `cmd /C` on Windows so
/// npm's `.cmd` shims (`tsc.cmd`, `npx.cmd`) resolve — Rust's CreateProcess
/// deliberately refuses to run batch scripts directly (the BatBadBut
/// hardening), so a bare `Command::new("npx")` fails there.
fn base_command(program: &str) -> Command {
    if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(program);
        c
    } else {
        Command::new(program)
    }
}

fn tool_exists(name: &str) -> bool {
    // `where` is the Windows counterpart of `which`.
    let finder = if cfg!(windows) { "where" } else { "which" };
    Command::new(finder)
        .arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn fixture_dirs(category: &str) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(category);
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(&root) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn fixture_target(dir: &Path) -> bynk_driver::project::BuildTarget {
    let marker = dir.join("target.txt");
    if let Ok(s) = fs::read_to_string(&marker)
        && s.trim() == "workers"
    {
        return bynk_driver::project::BuildTarget::Workers;
    }
    bynk_driver::project::BuildTarget::Bundle
}

/// v0.18: read the deploy-platform marker from a fixture root, if present.
fn fixture_platform(dir: &Path) -> bynk_check::firstparty::Platform {
    let marker = dir.join("platform.txt");
    if let Ok(s) = fs::read_to_string(&marker) {
        match s.trim() {
            "node" => return bynk_check::firstparty::Platform::Node,
            "browser" => return bynk_check::firstparty::Platform::Browser,
            _ => {}
        }
    }
    bynk_check::firstparty::Platform::Cloudflare
}

fn compile_fixture(
    fixture_root: &Path,
    target: bynk_driver::project::BuildTarget,
) -> Result<bynk_driver::project::ProjectOutput, Vec<bynk_syntax::CompileError>> {
    let bynk_toml = fixture_root.join("bynk.toml");
    if bynk_toml.exists() {
        let paths = bynk_driver::project::try_read_project_paths(fixture_root)
            .expect("well-formed fixture manifest");
        bynk_driver::project::compile_project(
            &bynk_testkit::compile_options_split(fixture_root.to_path_buf(), paths).target(target),
        )
        .map_err(bynk_driver::project::ProjectFailure::flatten)
    } else {
        let src_dir = fixture_root.join("src");
        let platform = fixture_platform(fixture_root);
        bynk_driver::project::compile_project(
            &bynk_testkit::compile_options_single(src_dir)
                .target(target)
                .platform(platform),
        )
        .map_err(bynk_driver::project::ProjectFailure::flatten)
    }
}

/// #4190: a test module that stubs a consumed service at `integration` imports that context's
/// wire codecs from the `workers` output, which `bynk test` overlays on the bundle output. Stage
/// the same overlay (everything but the `tests/` tree) so the module's imports resolve.
fn overlay_wire_workers(
    dir: &Path,
    compiled: &bynk_driver::project::ProjectOutput,
    root: &Path,
) -> Result<(), String> {
    let imports_wire = compiled.artefacts.docs.iter().any(|(path, doc)| {
        path.starts_with("tests") && doc.text().contains(bynk_emit::testgen::WIRE_IMPORT_MARK)
    });
    if !imports_wire {
        return Ok(());
    }
    let workers = compile_fixture(dir, bynk_driver::project::BuildTarget::Workers)
        .map_err(|e| bynk_driver::render::render_project_errors(&e))?;
    for (path, doc) in &workers.artefacts.docs {
        if path.starts_with("tests") {
            continue;
        }
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&target, doc.text()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn write_outputs(out: &bynk_driver::project::ProjectOutput, root: &Path) -> std::io::Result<()> {
    for (path, doc) in &out.artefacts.docs {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        // Only write TypeScript / JSON / TOML artefacts; `tsc` will
        // process the .ts and read tsconfig.json. wrangler.toml is left
        // in place but ignored by tsc.
        fs::write(&target, doc.text())?;
    }
    Ok(())
}

/// The heap ceiling for each `tsc` run, in MiB.
///
/// The single pass (now chunked, see [`TSC_CHUNK_FIXTURES`]) type-checked every staged fixture (507 at the time of
/// writing) in one process, and its working set grows with the corpus. On
/// 15 October 2026 it crossed Node's default old-space limit (~2 GiB) on the
/// `macos-latest` runner: `FATAL ERROR: Ineffective mark-compacts near heap
/// limit`, reported as an unattributable tsc failure, failing every push to
/// `main` from then on. (Linux and Windows still fitted, and PRs don't run
/// macOS, so it first showed up post-merge.) 4 GiB leaves headroom on the
/// 7 GB macOS runner alongside nextest's other test processes.
///
/// On 7 November 2026, at 787 staged fixtures, 4 GiB was exceeded on the
/// Linux `Node floor` job (Node 22.13), ejecting merge-queue groups. Linux
/// and Windows runners have 16 GB, so they get 8 GiB; macOS keeps 4 GiB
/// until its runner has room. Sharding the pass ([`TSC_CHUNK_FIXTURES`]) is
/// what now bounds it; this ceiling is headroom per chunk.
const TSC_MAX_OLD_SPACE_MIB: u32 = if cfg!(target_os = "macos") {
    4096
} else {
    8192
};

/// `NODE_OPTIONS` for the `tsc` child: the caller's own options, plus
/// [`TSC_MAX_OLD_SPACE_MIB`] unless the caller already set a heap limit (an
/// explicit local choice wins).
fn tsc_node_options() -> String {
    let existing = std::env::var("NODE_OPTIONS").unwrap_or_default();
    if existing.contains("--max-old-space-size") {
        existing
    } else {
        format!("{existing} --max-old-space-size={TSC_MAX_OLD_SPACE_MIB}")
            .trim()
            .to_string()
    }
}

/// How many staged fixtures one `tsc` type-checks.
///
/// A single `tsc` over the whole corpus paid its startup once, but its heap
/// grows with the corpus: at 797 fixtures it passed the 4 GiB
/// [`TSC_MAX_OLD_SPACE_MIB`] on the 7 GB `macos-latest` runner (`JavaScript
/// heap out of memory`, then a nextest timeout), failing the v0.512.7 release.
/// PR CI and post-merge CI don't run macOS, so the release was the first to
/// see it. Chunks keep each process's working set bounded however large the
/// corpus grows, at the price of one extra `tsc` startup per chunk.
const TSC_CHUNK_FIXTURES: usize = 200;

/// A `tsconfig.json` for one chunk: it extends the root config (so the
/// compiler options are exactly the emitted ones) and narrows `include` to the
/// chunk's fixture subdirs.
fn chunk_tsconfig(chunk: &[String]) -> String {
    let include = chunk
        .iter()
        .map(|name| format!("\"{name}/**/*.ts\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{{ \"extends\": \"./tsconfig.json\", \"include\": [{include}] }}\n")
}

fn run_tsc_in(runner: &TscRunner, project_dir: &Path) -> (bool, String) {
    run_tsc_with_config(runner, &project_dir.join("tsconfig.json"))
}

fn run_tsc_with_config(runner: &TscRunner, tsconfig: &Path) -> (bool, String) {
    let mut cmd = base_command(&runner.program);
    for a in &runner.args {
        cmd.arg(a);
    }
    cmd.arg("--strict").arg("--noEmit").arg("-p").arg(tsconfig);
    cmd.env("NODE_OPTIONS", tsc_node_options());
    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) => return (false, format!("could not launch tsc: {e}")),
    };
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let combined = if stderr.is_empty() {
        stdout
    } else if stdout.is_empty() {
        stderr
    } else {
        format!("{stdout}\n{stderr}")
    };
    (output.status.success(), combined)
}

/// #1767: stage a single-file fixture in `fixture_root`: its compiled output
/// as `main.ts`, and beside it a copy of `emit_runtime_module()`'s
/// `runtime.ts`, written here for each such fixture. `Ok(false)` when `dir`
/// holds no `input.bynk`; `Err` with a failure section when it can't be read,
/// doesn't compile, or can't be written.
fn stage_single_file(dir: &Path, fixture_root: &Path) -> Result<bool, String> {
    let input = dir.join("input.bynk");
    if !input.is_file() {
        return Ok(false);
    }
    let source = fs::read_to_string(&input).map_err(|e| {
        format!(
            "\n=== {} ===\nfailed to read {}: {e}",
            dir.display(),
            input.display()
        )
    })?;
    let name = input.display().to_string();
    let ts = bynk_emit::compile(&source, &name).map_err(|errors| {
        format!(
            "\n=== {} ===\nexpected compile success but got errors:\n{}",
            dir.display(),
            bynk_driver::render::render_errors(&errors, &source, &name),
        )
    })?;
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(fixture_root)?;
        fs::write(fixture_root.join("main.ts"), &ts)?;
        bynk_testkit::write_runtime_modules(fixture_root)
    };
    write().map_err(|e| {
        format!(
            "\n=== {} ===\nfailed to stage emitted output in {}: {e}",
            dir.display(),
            fixture_root.display(),
        )
    })?;
    Ok(true)
}

/// Run `tsc --strict --noEmit` against every positive fixture's emitted
/// TypeScript, project-form and (#1767) single-file alike. Fixtures that
/// compile but don't type-check are failures here.
///
/// **One `tsc` per chunk of fixtures.** Spawning `tsc` per fixture paid its multi-
/// second startup (process launch + `lib.*.d.ts` load + program construction)
/// ~165 times over — the dominant cost, while the actual type-check of each
/// small fixture is cheap. Instead we stage every fixture into its own subdir
/// under one temp root and type-check it in a few `tsc` invocations of
/// [`TSC_CHUNK_FIXTURES`] fixtures each, so that startup is paid a handful of
/// times, not once per fixture. The fixtures stay isolated: every
/// import in the emitted output is relative (`./`, `../`) so nothing resolves
/// across subdir boundaries, and the emitted modules declare no `declare
/// global` / ambient / triple-slash surface that would collide in one program.
#[test]
fn emitted_typescript_passes_tsc_strict() {
    let runner = match discover_tsc() {
        Some(r) => r,
        None => {
            let require = require::is_required(REQUIRE_ENV);
            eprintln!(
                "\n!!! TYPESCRIPT VERIFICATION SKIPPED !!!\n\
                 neither `tsc` nor `npx` is on PATH.\n\
                 Emitted TypeScript was NOT type-checked.\n\
                 Install TypeScript locally (`npm i -g typescript`) or run in an environment with `npx`.\n"
            );
            if require {
                panic!(
                    "{REQUIRE_ENV} is set but no tsc runner was found — refusing to skip TypeScript verification",
                );
            }
            return;
        }
    };

    let dirs = fixture_dirs("positive");
    assert!(!dirs.is_empty(), "no positive fixtures found");

    // One temp root; each fixture is staged into `root/<fixture-name>/…`,
    // preserving its emitted layout (its own `runtime.ts`, `src/…`, etc.).
    let root = std::env::temp_dir().join(format!("bynk-tsc-verify-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("create tsc-verify temp root");

    // Compile and stage each fixture on a worker pool (#3387): each writes only
    // under its own `root/<name>`, and `par_map` keeps the results in fixture
    // order, so `staged` and `failures` come out as they did serially.
    enum Staging {
        Staged(String),
        Skipped,
        Failed(String),
    }
    let results = par::par_map(&dirs, |dir| {
        let name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("fixture")
            .to_string();
        let src_dir = dir.join("src");
        if !src_dir.is_dir() {
            // #1767: a single-file fixture (`input.bynk` → one `.ts`) imports
            // nothing but `./runtime.js`, so staged beside the runtime it is a
            // complete module graph like any project's.
            return match stage_single_file(dir, &root.join(&name)) {
                Ok(true) => Staging::Staged(name),
                Ok(false) => Staging::Skipped,
                Err(failure) => Staging::Failed(failure),
            };
        }
        let target = fixture_target(dir);
        let compiled = match compile_fixture(dir, target) {
            Ok(out) => out,
            Err(errors) => {
                let rendered = bynk_driver::render::render_project_errors(&errors);
                return Staging::Failed(format!(
                    "\n=== {} ===\nexpected compile success but got errors:\n{}",
                    dir.display(),
                    rendered,
                ));
            }
        };
        let fixture_root = root.join(&name);
        if let Err(e) = write_outputs(&compiled, &fixture_root) {
            return Staging::Failed(format!(
                "\n=== {} ===\nfailed to write emitted output to {}: {e}",
                dir.display(),
                fixture_root.display(),
            ));
        }
        if let Err(e) = overlay_wire_workers(dir, &compiled, &fixture_root) {
            return Staging::Failed(format!("\n=== {} ===\n{e}", dir.display()));
        }
        Staging::Staged(name)
    });
    let mut failures: Vec<String> = Vec::new();
    // Fixture names successfully staged into the tree: the set the chunked
    // `tsc` runs actually type-check.
    let mut staged: Vec<String> = Vec::new();
    for r in results {
        match r {
            Staging::Staged(name) => staged.push(name),
            Staging::Skipped => {}
            Staging::Failed(f) => failures.push(f),
        }
    }

    // A root `tsconfig.json` (from `emit_tsconfig`) that each chunk's config
    // extends, narrowing `include` to its own fixture subdirs. The
    // per-fixture `tsconfig.json` files in each subdir are inert here —
    // `tsc -p` consults only the config it is given.
    fs::write(
        root.join("tsconfig.json"),
        bynk_emit::emitter::emit_tsconfig(),
    )
    .expect("write root tsconfig");

    // Type-check the staged tree in chunks of [`TSC_CHUNK_FIXTURES`], one
    // `tsc` per chunk, run one after another so only one is resident at a time.
    let mut ok = true;
    for (index, chunk) in staged.chunks(TSC_CHUNK_FIXTURES).enumerate() {
        let config = root.join(format!("tsconfig.chunk-{index}.json"));
        fs::write(&config, chunk_tsconfig(chunk)).expect("write chunk tsconfig");
        let (chunk_ok, output) = run_tsc_with_config(&runner, &config);
        if chunk_ok {
            continue;
        }
        ok = false;
        // Attribute each error to the fixture whose subdir name appears in the
        // diagnostic path, so a failure still points at the offending fixture
        // rather than a wall of paths.
        let mut blamed: Vec<&String> = chunk
            .iter()
            .filter(|name| {
                output.contains(&format!("{name}/")) || output.contains(&format!("{name}\\"))
            })
            .collect();
        blamed.sort();
        let blame_line = if blamed.is_empty() {
            "(could not attribute errors to a specific fixture — see output)".to_string()
        } else {
            format!(
                "fixtures with errors: {}",
                blamed
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        failures.push(format!(
            "\n=== tsc --strict --noEmit reported errors (chunk {index}) ===\n{blame_line}\n{output}",
        ));
    }
    if ok {
        // Best-effort cleanup; leave on failure for inspection.
        let _ = fs::remove_dir_all(&root);
    }

    let checked = if ok { staged.len() } else { 0 };
    assert!(
        !staged.is_empty(),
        "no positive fixtures were staged for tsc"
    );
    if !failures.is_empty() {
        panic!(
            "tsc verification failed ({} fixtures staged, {} clean, {} failure section(s)):\n{}",
            staged.len(),
            checked,
            failures.len(),
            failures.join("\n"),
        );
    }
    // #1767: every fixture is staged, whatever its layout. Until #1767 the
    // single-file ones were skipped, and `734_is_bindings_and_chain` carried
    // TS2339s in its golden unnoticed. Checked after `failures`, so a fixture
    // that failed to compile reports its errors rather than this count.
    assert_eq!(
        staged.len(),
        dirs.len(),
        "every positive fixture must be staged for tsc"
    );
}

/// #1538: `bynk_ts::verbatim_violations` scans a `Verbatim`-tagged text blob
/// for the six constructs R7.1 forbids the tree from ever representing
/// (`enum`, `namespace`, a decorator, a constructor parameter property,
/// `: any`/`as any`) — a byte-golden fixture is blind to what's *inside* an
/// opaque block, so this is the one check that actually watches it. Written
/// (#1307/#1387) and left uncalled: `lint.rs`'s own module doc said wiring it
/// in was "meaningful only once real `Verbatim` content exists to check" —
/// that trigger fired (`project.rs`'s adapter-binding copy loop and
/// `runtime.ts` staging, both `TsStmt::verbatim`; #1539 added `TsExpr::
/// VerbatimExpr` sites in `bynk-emit/src/emitter/emit.rs`) with nothing
/// wired up since.
///
/// Runs `verbatim_violations` over every `Verbatim`/`VerbatimExpr` leaf
/// found by walking each positive fixture's compiled `Document::Ts` tree
/// (`TsProgram::verbatim_content`, #1538) — not the tree's whole printed
/// text. An earlier version of this test scanned each document's entire
/// printed output instead, on the theory that a real (non-`Verbatim`) node
/// can never *produce* one of the six banned constructs, so scanning
/// everything would find exactly what scanning only the opaque portions
/// would. That theory is false: `TsType::named("any")` is a real,
/// structured node — `bynk-emit`'s own already-tracked `any` residue
/// (`xtask`'s `ts_any` gated probe) — that prints the literal substring
/// `any` from real tree structure, not a smuggled `Verbatim` blob; scanning
/// whole documents flagged ~571 such lines across the fixture corpus, almost
/// none of them an actual escape-hatch violation. Walking only the opaque
/// leaves is what this check is actually for, and is what #1538 asked for:
/// every `Verbatim`/`VerbatimExpr` leaf, checked, not trusted by
/// construction.
///
/// **Every origin is linted, including `NotYetConverted`.** #1538 names the
/// two `NotYetConverted` sites specifically (`runtime.ts` and each
/// platform's `bynk-<platform>.ts` adapter binding) as the ones that were
/// "trusted by construction" — and that trust was misplaced: both carried a
/// real `(... as any)` cast. `verbatim_sites`' own argued floor ("neither
/// ever generated by bynk-emit") is about why that content can't be
/// *converted* to real tree nodes; it says nothing about whether its content
/// gets to violate R7.1's `any` rule, whose rationale (an `any` anywhere in
/// emitted output blinds `tsc --strict`, the strip-only fast path can't
/// erase it either way) applies to shipped runtime/binding code exactly as
/// much as to tree output. Both real violations are fixed at their source
/// (`bynk-emit/runtime/src/boundary.ts`, re-bundled via `npm run bundle`;
/// `bynk-std/lib/core/bindings/bynk-{node,cloudflare}.ts`), not
/// exempted here.
///
/// **A known, separate gap this check cannot yet close:** no
/// `VerbatimOrigin::Emit` leaf (#1539's expression-level residue,
/// `bynk-emit/src/emitter/emit.rs`) can currently reach a returned
/// `TsProgram` at all — every real construction site builds the node, prints
/// it immediately (`bynk_ts::print_expr`/`print_stmt`), and splices the
/// resulting text into a plain `String` buffer that a caller further up
/// wraps in `TsStmt::raw` (no `VerbatimOrigin`, walked but never attributed
/// — see `TsStmtKind::Raw`'s own doc). `TsExpr::VerbatimExpr`'s own doc
/// promises this content is "visible to `crate::verbatim_violations`"; today
/// that's only true at the moment of construction, not once the surrounding
/// document is returned. Closing it needs a real Arc C conversion slice
/// (keeping `emit.rs`'s own `TsStmt`/`TsExpr` construction live instead of
/// printing it away), not a change to this test.
///
/// No `tsc` dependency — a pure Rust-side text scan, so this always runs,
/// `tsc`/`npx` on `PATH` or not.
#[test]
fn emitted_typescript_has_no_verbatim_violations() {
    let dirs = fixture_dirs("positive");
    assert!(!dirs.is_empty(), "no positive fixtures found");

    let mut failures: Vec<String> = Vec::new();
    let mut leaves_checked = 0usize;
    for dir in &dirs {
        let target = fixture_target(dir);
        // A fixture that fails to compile has no output to check here —
        // `emitted_typescript_passes_tsc_strict` (and the checker/compile
        // stages themselves) already cover that failure mode.
        let Ok(compiled) = compile_fixture(dir, target) else {
            continue;
        };
        for (path, doc) in &compiled.artefacts.docs {
            let bynk_driver::project::Document::Ts(program) = doc else {
                continue;
            };
            for (origin, text) in program.verbatim_content() {
                leaves_checked += 1;
                let violations = bynk_ts::verbatim_violations(text);
                if !violations.is_empty() {
                    failures.push(format!(
                        "\n=== {} :: {} ({origin:?}) ===\n{}",
                        dir.display(),
                        path.display(),
                        violations
                            .iter()
                            .map(|v| format!("  [{}] {}", v.construct, v.line))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ));
                }
            }
        }
    }
    assert!(
        leaves_checked > 0,
        "no non-NotYetConverted Verbatim/VerbatimExpr leaves were found to check"
    );
    if !failures.is_empty() {
        panic!(
            "verbatim_violations found R7.1-forbidden constructs in emitted TypeScript \
             ({} finding(s), {} leaf/leaves checked):\n{}",
            failures.len(),
            leaves_checked,
            failures.join("\n"),
        );
    }
}

/// v0.48: the embedded runtime (`emitter/runtime.ts`) — which now
/// carries the Bearer JWT verifier — must pass `tsc --strict` standalone, not
/// only transitively inside a fixture. It is self-contained (no imports), so a
/// temp dir with just `runtime.ts` + the emitted `tsconfig.json` type-checks it
/// in isolation. (The `.ts` *bindings* import the emitted adapter surface, so
/// they are checked beside a project built for them: `binding_scaffold.rs`,
/// standard-library S2, #1952.)
/// #5033: every context's view of a `uses`-commons type is the one commons type. Until #5033 a
/// context's rebrand carried an *optional* brand (#1704,
/// `Point = __CommonsPoint & { readonly __ctxBrand?: "left" }`), so a plain commons value fit it but
/// another context's value did not, and a value the checker had accepted across two contexts (an
/// event's field into an agent key) failed `tsc`. This stages `1704_context_brands_distinct` with a
/// probe module asserting that every direction now fits under `tsc --strict`, the one that used to be
/// rejected (`crossed`) included.
#[test]
fn one_commons_type_is_one_type_in_every_context() {
    let runner = match discover_tsc() {
        Some(r) => r,
        None => {
            eprintln!(
                "\n!!! TYPESCRIPT VERIFICATION SKIPPED (context brands) !!!\n\
                 neither `tsc` nor `npx` is on PATH.\n"
            );
            if require::is_required(REQUIRE_ENV) {
                panic!("{REQUIRE_ENV} is set but no tsc runner was found");
            }
            return;
        }
    };
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/positive/1704_context_brands_distinct");
    let out = compile_fixture(&fixture, bynk_driver::project::BuildTarget::Bundle)
        .unwrap_or_else(|e| panic!("fixture failed to compile: {e:?}"));
    let tmp = std::env::temp_dir().join(format!("bynk-brand-tsc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    write_outputs(&out, &tmp).unwrap();
    fs::write(
        tmp.join("brand_probe.ts"),
        r#"import type { Point as GeoPoint } from "./geo.js";
import type { Point as LeftPoint } from "./left.js";
import type { Point as RightPoint } from "./right.js";

declare const plain: GeoPoint;
declare const left: LeftPoint;

// A commons value and a literal fit a context's type.
export const fromCommons: LeftPoint = plain;
export const fromLiteral: LeftPoint = { x: 1, y: 2 };
// A context's value fits the commons type.
export const toCommons: GeoPoint = left;
// And another context's value fits this one's: there is one type (#5033).
export const crossed: RightPoint = left;
"#,
    )
    .unwrap();
    let (ok, output) = run_tsc_in(&runner, &tmp);
    if ok {
        let _ = fs::remove_dir_all(&tmp);
    }
    assert!(ok, "context type probe failed tsc --strict:\n{output}");
}

#[test]
fn embedded_runtime_passes_tsc_strict_standalone() {
    let runner = match discover_tsc() {
        Some(r) => r,
        None => {
            let require = require::is_required(REQUIRE_ENV);
            eprintln!(
                "\n!!! TYPESCRIPT VERIFICATION SKIPPED (runtime standalone) !!!\n\
                 neither `tsc` nor `npx` is on PATH.\n"
            );
            if require {
                panic!("{REQUIRE_ENV} is set but no tsc runner was found");
            }
            return;
        }
    };
    let tmp = std::env::temp_dir().join(format!("bynk-runtime-tsc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    bynk_testkit::write_runtime_modules(&tmp).unwrap();
    fs::write(
        tmp.join("tsconfig.json"),
        bynk_emit::emitter::emit_tsconfig(),
    )
    .unwrap();
    let (ok, output) = run_tsc_in(&runner, &tmp);
    if ok {
        let _ = fs::remove_dir_all(&tmp);
    }
    assert!(
        ok,
        "embedded runtime.ts failed tsc --strict --noEmit:\n{output}"
    );
}

/// v0.104 (real-time track slice 3b): the embedded runtime must also be
/// **type-strippable** — Node runs the emitted `.ts` directly under
/// `--experimental-strip-types` on the `--inspect` debug path (and the bundle
/// test runner), which is *stricter* than `tsc`: it rejects non-erasable TS such
/// as constructor **parameter properties**, `enum`, and `namespace`. `tsc`
/// accepts all of these, so the standalone-tsc check above does not catch them; a
/// parameter property in the runtime silently broke every `--inspect` debug
/// session (the module fails to parse before any breakpoint binds). This guards
/// that class of regression cheaply and deterministically — no debugger, no hang.
#[test]
fn embedded_runtime_strips_types_under_node() {
    if !node_present() {
        // #1671: fails rather than skips under `BYNK_REQUIRE_TSC`.
        if require::is_required(REQUIRE_ENV) {
            panic!(
                "{REQUIRE_ENV} is set but `node` is not on PATH — refusing to skip the \
                 strip-types check"
            );
        }
        eprintln!("\n!!! NODE STRIP-TYPES CHECK SKIPPED (runtime) !!!\n`node` is not on PATH.\n");
        return;
    }
    let tmp = std::env::temp_dir().join(format!("bynk-runtime-strip-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    bynk_testkit::write_runtime_modules(&tmp).unwrap();
    // The same oracle as `all_emitted_typescript_strips_under_node`, not
    // `node --experimental-strip-types --check`: Node 24's `--check` doesn't
    // strip types at all, so it rejects the first type annotation in the file.
    let out = run_strip_check(&tmp);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    match out.status.code() {
        Some(0) => {
            let _ = fs::remove_dir_all(&tmp);
        }
        Some(2) => {
            if require::is_required(REQUIRE_ENV) {
                panic!(
                    "{REQUIRE_ENV} is set but `stripTypeScriptTypes` is unavailable (Node \
                     >= 22.13 is required) — refusing to skip the strip-types check:\n{}",
                    stderr.trim()
                );
            }
            eprintln!(
                "\n!!! NODE STRIP-TYPES CHECK SKIPPED (runtime) !!!\n{}\n",
                stderr.trim()
            );
            let _ = fs::remove_dir_all(&tmp);
        }
        _ => panic!(
            "embedded runtime.ts is not type-strippable (a non-erasable construct such as a \
             constructor parameter property, `enum`, or `namespace` — these break every \
             `--inspect` debug session):\n{}\n{}",
            stdout.trim(),
            stderr.trim(),
        ),
    }
}

/// Run the committed strip-only harness (`tests/support/strip_check.mjs`) over
/// every `.ts` under `root`: exit 0 when all strip, 1 on a non-erasable file,
/// 2 when `stripTypeScriptTypes` is unavailable (Node < 22.13).
fn run_strip_check(root: &Path) -> std::process::Output {
    let harness = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("support")
        .join("strip_check.mjs");
    Command::new("node")
        .arg("--no-warnings")
        .arg(&harness)
        .arg(root)
        .output()
        .expect("run strip_check.mjs")
}

/// In-browser track, slice 0 — the **strip-only emission invariant** (ADR 0136):
/// *every* `.ts` bynk emits must be erasable by pure type-stripping, not just the
/// embedded `runtime.ts` covered above. Node runs emitted `.ts` directly under
/// `--experimental-strip-types` on the `--inspect` debug path (and the in-browser
/// eval this track is built toward), which rejects non-erasable TS — parameter
/// properties, `enum`, `namespace`. `tsc` accepts all of those, so
/// `emitted_typescript_passes_tsc_strict` cannot catch them; this test is the
/// guard that makes the invariant load-bearing across the whole emitted surface:
/// the de-sugared provider `given` constructor (`emit.rs`), the first-party
/// bindings (`bynk-{cloudflare,node}.ts`, `cloudflare.binding.ts`), the emitted
/// test scaffolding, and any user binding copied into a fixture.
///
/// Every positive fixture, project-form and (#1767) single-file, is compiled
/// and its emitted output staged into one temp root; then each `.ts` is
/// checked by `strip_check.mjs` (`node:module`'s `stripTypeScriptTypes`) in
/// one Node process.
#[test]
fn all_emitted_typescript_strips_under_node() {
    if !node_present() {
        // #1671: fails rather than skips under `BYNK_REQUIRE_TSC`.
        if require::is_required(REQUIRE_ENV) {
            panic!(
                "{REQUIRE_ENV} is set but `node` is not on PATH — refusing to skip the \
                 strip-types check"
            );
        }
        eprintln!(
            "\n!!! NODE STRIP-TYPES CHECK SKIPPED (all emitted output) !!!\n\
             `node` is not on PATH.\n"
        );
        return;
    }

    let dirs = fixture_dirs("positive");
    assert!(!dirs.is_empty(), "no positive fixtures found");

    let root = std::env::temp_dir().join(format!("bynk-strip-verify-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("create strip-verify temp root");

    let mut staged: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    for dir in &dirs {
        let name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("fixture")
            .to_string();
        // #1767: a single-file fixture's output is the same emitter's, so the
        // strip-only invariant governs it too.
        if !dir.join("src").is_dir() {
            match stage_single_file(dir, &root.join(&name)) {
                Ok(true) => staged.push(name),
                Ok(false) => {}
                Err(failure) => failures.push(failure),
            }
            continue;
        }
        let target = fixture_target(dir);
        match compile_fixture(dir, target) {
            Ok(out) => {
                let fixture_root = root.join(&name);
                if let Err(e) = write_outputs(&out, &fixture_root) {
                    failures.push(format!(
                        "\n=== {} ===\nfailed to write emitted output: {e}",
                        dir.display()
                    ));
                } else {
                    staged.push(name);
                }
            }
            Err(errors) => failures.push(format!(
                "\n=== {} ===\nexpected compile success but got errors:\n{}",
                dir.display(),
                bynk_driver::render::render_project_errors(&errors),
            )),
        }
    }
    assert!(
        failures.is_empty(),
        "staging for strip verification failed:\n{}",
        failures.join("\n")
    );
    assert!(
        !staged.is_empty(),
        "no positive fixtures were staged for strip verification"
    );
    // #1767: every fixture is staged, as in `emitted_typescript_passes_tsc_strict`.
    assert_eq!(
        staged.len(),
        dirs.len(),
        "every positive fixture must be staged for strip verification"
    );

    // One Node process strips the whole staged tree (see strip_check.mjs).
    let out = run_strip_check(&root);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);

    match out.status.code() {
        Some(0) => {
            let _ = fs::remove_dir_all(&root);
        }
        // `stripTypeScriptTypes` unavailable (Node < 22.13): skip loudly, like the
        // `tsc`-presence and runtime strip gates above — and, #1671, fail instead
        // under `BYNK_REQUIRE_TSC`.
        Some(2) => {
            if require::is_required(REQUIRE_ENV) {
                panic!(
                    "{REQUIRE_ENV} is set but `stripTypeScriptTypes` is unavailable (Node \
                     >= 22.13 is required) — refusing to skip the strip-types check:\n{}",
                    stderr.trim()
                );
            }
            eprintln!(
                "\n!!! NODE STRIP-TYPES CHECK SKIPPED (all emitted output) !!!\n\
                 {}\n",
                stderr.trim()
            );
            let _ = fs::remove_dir_all(&root);
        }
        _ => panic!(
            "emitted TypeScript is not strip-removable — a non-erasable construct (a constructor \
             parameter property, `enum`, or `namespace`) breaks both `--inspect` debug sessions \
             and the in-browser eval path. De-sugar it in the emitter (e.g. a declared field + \
             assigning constructor instead of a parameter property).\nFAIL <file> <code> \
             <reason>:\n{}\n{}",
            stdout.trim(),
            stderr.trim(),
        ),
    }
}

// ---------------------------------------------------------------------------
// In-browser track, slice 1 — the first-class JS artefact (ADR 0137).
//
// `bynk compile --emit js` type-strips the emitted TypeScript to JavaScript via
// `bynk_driver::strip::strip_project_to_js` (oxc). These two tests guard that path: the first
// is pure-Rust and always runs (the strip must succeed on every fixture and yield
// a JS-shaped tree); the second parses the emitted `.js` as ES modules in Node to
// confirm it is valid, runnable ES module syntax with no TypeScript residue.
// ---------------------------------------------------------------------------

/// Every project fixture must strip to a JavaScript artefact without error, and
/// the result must be JS-shaped: no `.ts` files survive, the `tsconfig.json` is
/// dropped, and at least one `.js` module is produced. Pure Rust — the primary
/// guard, run even where Node is absent. A strip failure here means the emitter
/// produced TypeScript oxc could not erase (it should be strip-only — ADR 0136).
#[test]
fn js_artefact_strips_every_fixture_to_js_shape() {
    let dirs = fixture_dirs("positive");
    assert!(!dirs.is_empty(), "no positive fixtures found");

    // On a small worker pool, as `emitted_javascript_is_valid_under_node` below. Serially this
    // passed nextest's 10-minute limit on the release's Intel macOS runner, and failed the first
    // v1.0.0 release run. The fixtures share nothing: each is compiled and checked in memory.
    let project_dirs: Vec<&PathBuf> = dirs.iter().filter(|d| d.join("src").is_dir()).collect();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let checked_count = std::sync::atomic::AtomicUsize::new(0);
    let failures_shared: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(dir) = project_dirs.get(i) else {
                        break;
                    };
                    let name = dir
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("fixture")
                        .to_string();
                    let target = fixture_target(dir);
                    // Compile failures are the TS tests' concern, not this one.
                    let Ok(out) = compile_fixture(dir, target) else {
                        continue;
                    };
                    let js_out = match bynk_driver::strip::strip_project_to_js(out) {
                        Ok(o) => o,
                        Err(e) => {
                            failures_shared
                                .lock()
                                .unwrap()
                                .push(format!("{name}: strip failed: {e}"));
                            continue;
                        }
                    };
                    checked_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let mut found: Vec<String> = Vec::new();
                    let mut js_count = 0;
                    for path in js_out.artefacts.docs.keys() {
                        let p = path.to_string_lossy();
                        if p.ends_with(".ts") {
                            found.push(format!("{name}: a .ts file survived JS emission: {p}"));
                        }
                        if path.file_name().and_then(|n| n.to_str()) == Some("tsconfig.json") {
                            found.push(format!("{name}: tsconfig.json was not dropped"));
                        }
                        if p.ends_with(".js") {
                            js_count += 1;
                        }
                    }
                    if js_count == 0 {
                        found.push(format!("{name}: JS emission produced no .js modules"));
                    }
                    failures_shared.lock().unwrap().append(&mut found);
                }
            });
        }
    });
    let checked = checked_count.into_inner();
    let mut failures = failures_shared.into_inner().unwrap();
    failures.sort();

    assert!(checked > 0, "no project-form fixtures were stripped");
    assert!(
        failures.is_empty(),
        "JS artefact issues across {checked} fixture(s):\n{}",
        failures.join("\n"),
    );
}

/// Stage every project fixture's `--emit js` output into one tree and run
/// parse every `.js` as an ES module in one Node process (`vm.SourceTextModule`,
/// parse only) — proof the stripped output is valid, runnable
/// ES-module JavaScript (a surviving type annotation would fail the check). Node
/// is the only requirement; skips loudly when it is absent, like the `tsc` gate.
#[test]
fn emitted_javascript_is_valid_under_node() {
    if !node_present() {
        eprintln!("\n!!! NODE JS-CHECK SKIPPED (emitted JavaScript) !!!\n`node` is not on PATH.\n");
        return;
    }

    let dirs = fixture_dirs("positive");
    assert!(!dirs.is_empty(), "no positive fixtures found");

    let root = std::env::temp_dir().join(format!("bynk-js-verify-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("create js-verify temp root");

    // Compile, strip and write each project fixture on a small worker pool
    // (#3387): serially this was about two thirds of the test outside Node. Each
    // fixture writes only under its own `root/<name>`, so the workers are
    // independent.
    let project_dirs: Vec<&PathBuf> = dirs.iter().filter(|d| d.join("src").is_dir()).collect();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let staged_count = std::sync::atomic::AtomicUsize::new(0);
    let failures_shared: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(dir) = project_dirs.get(i) else {
                        break;
                    };
                    let name = dir
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("fixture")
                        .to_string();
                    let target = fixture_target(dir);
                    let Ok(out) = compile_fixture(dir, target) else {
                        continue;
                    };
                    let js_out = match bynk_driver::strip::strip_project_to_js(out) {
                        Ok(o) => o,
                        Err(e) => {
                            failures_shared
                                .lock()
                                .unwrap()
                                .push(format!("{name}: strip failed: {e}"));
                            continue;
                        }
                    };
                    if let Err(e) = write_outputs(&js_out, &root.join(&name)) {
                        failures_shared
                            .lock()
                            .unwrap()
                            .push(format!("{name}: failed to write JS output: {e}"));
                        continue;
                    }
                    staged_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            });
        }
    });
    let staged = staged_count.into_inner();
    let mut failures = failures_shared.into_inner().unwrap();
    failures.sort();
    assert!(
        failures.is_empty(),
        "staging JS output failed:\n{}",
        failures.join("\n")
    );
    assert!(
        staged > 0,
        "no project-form fixtures were staged for JS verification"
    );

    let harness = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("support")
        .join("js_check.mjs");
    let out = Command::new("node")
        .arg("--experimental-vm-modules")
        .arg("--no-warnings")
        .arg(&harness)
        .arg(&root)
        .output()
        .expect("run js_check.mjs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.status.success() {
        let _ = fs::remove_dir_all(&root);
    } else {
        panic!(
            "emitted JavaScript does not parse as an ES module under Node — a TypeScript construct survived \
             stripping, or the JS is malformed.\nFAIL <file> <reason>:\n{}\n{}",
            stdout.trim(),
            stderr.trim(),
        );
    }
}

/// #3580 (the dev request-traces track): a build that records per-request traces
/// must be strict-clean too, since `bynk dev --trace-events` serves it. The
/// wrapped cross-context, agent and capability sites, the `fetch` wrapper and the
/// `trace` runtime module are checked as emitted.
#[test]
fn traced_build_passes_tsc_strict() {
    let Some(runner) = discover_tsc() else {
        eprintln!(
            "\n!!! TYPESCRIPT VERIFICATION SKIPPED (traced build) !!!\nneither `tsc` nor `npx` is on PATH.\n"
        );
        assert!(
            !require::is_required(REQUIRE_ENV),
            "{REQUIRE_ENV} is set but no tsc runner was found"
        );
        return;
    };
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/positive/174_integration_full_checkout/src");
    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(fixture)
            .target(bynk_driver::project::BuildTarget::Workers)
            .tests(false)
            .trace_requests(true),
    )
    .map_err(bynk_driver::project::ProjectFailure::flatten)
    .unwrap_or_else(|e| panic!("compile failed: {e:?}"));
    let root = std::env::temp_dir().join(format!("bynk-tsc-traced-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    write_outputs(&out, &root).unwrap();
    fs::write(
        root.join("tsconfig.json"),
        bynk_emit::emitter::emit_tsconfig(),
    )
    .unwrap();
    let (ok, output) = run_tsc_in(&runner, &root);
    if ok {
        let _ = fs::remove_dir_all(&root);
    }
    assert!(
        ok,
        "the traced build failed tsc --strict --noEmit:\n{output}"
    );
}

/// #3807: fixtures pinned to the `workers` target (their goldens are the Workers output), built
/// for the `bundle` target as well, because a cross-context boundary cast on that target names a
/// namespace the module imports, and the corpus' bundle fixtures have no cross-context call into a
/// context whose declarations span several files. `2704` is that shape (`cyc.client` calls
/// `cyc.graph`, split over `dirs.bynk` and `entries.bynk`); `2901` calls across an alias.
const ALSO_BUNDLE: &[&str] = &[
    "2704_recursive_cycle_across_files",
    "2901_alias_caller_plain",
];

#[test]
fn workers_pinned_cross_context_fixtures_pass_tsc_strict_on_the_bundle_target() {
    let Some(runner) = discover_tsc() else {
        eprintln!(
            "\n!!! TYPESCRIPT VERIFICATION SKIPPED (bundle target) !!!\nneither `tsc` nor `npx` is on PATH.\n"
        );
        assert!(
            !require::is_required(REQUIRE_ENV),
            "{REQUIRE_ENV} is set but no tsc runner was found"
        );
        return;
    };
    let root = std::env::temp_dir().join(format!("bynk-tsc-bundle-also-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    for name in ALSO_BUNDLE {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/positive")
            .join(name);
        let out =
            compile_fixture(&dir, bynk_driver::project::BuildTarget::Bundle).unwrap_or_else(|e| {
                panic!(
                    "`{name}` does not build for bundle:\n{}",
                    bynk_driver::render::render_project_errors(&e)
                )
            });
        write_outputs(&out, &root.join(name)).unwrap();
    }
    fs::write(
        root.join("tsconfig.json"),
        bynk_emit::emitter::emit_tsconfig(),
    )
    .unwrap();
    let staged: Vec<String> = ALSO_BUNDLE.iter().map(|n| (*n).to_string()).collect();
    fs::write(root.join("tsconfig.chunk.json"), chunk_tsconfig(&staged)).unwrap();
    let (ok, output) = run_tsc_with_config(&runner, &root.join("tsconfig.chunk.json"));
    if ok {
        let _ = fs::remove_dir_all(&root);
    }
    assert!(
        ok,
        "a workers-pinned cross-context fixture's bundle output failed tsc --strict --noEmit:\n{output}"
    );
}

/// #3581 (the dev agent-inspection track): a build that records agent instances
/// and answers the inspect route must be strict-clean too, since `bynk dev` serves
/// it. The recording factory, the agent's inspect branch, the Worker's route and
/// the `inspect` runtime module are checked as emitted.
#[test]
fn inspected_build_passes_tsc_strict() {
    let Some(runner) = discover_tsc() else {
        eprintln!(
            "\n!!! TYPESCRIPT VERIFICATION SKIPPED (inspected build) !!!\nneither `tsc` nor `npx` is on PATH.\n"
        );
        assert!(
            !require::is_required(REQUIRE_ENV),
            "{REQUIRE_ENV} is set but no tsc runner was found"
        );
        return;
    };
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/positive/174_integration_full_checkout/src");
    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(fixture)
            .target(bynk_driver::project::BuildTarget::Workers)
            .tests(false)
            .inspect_agents(true),
    )
    .map_err(bynk_driver::project::ProjectFailure::flatten)
    .unwrap_or_else(|e| panic!("compile failed: {e:?}"));
    let root = std::env::temp_dir().join(format!("bynk-tsc-inspected-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    write_outputs(&out, &root).unwrap();
    fs::write(
        root.join("tsconfig.json"),
        bynk_emit::emitter::emit_tsconfig(),
    )
    .unwrap();
    let (ok, output) = run_tsc_in(&runner, &root);
    if ok {
        let _ = fs::remove_dir_all(&root);
    }
    assert!(
        ok,
        "the inspected build failed tsc --strict --noEmit:\n{output}"
    );
}
