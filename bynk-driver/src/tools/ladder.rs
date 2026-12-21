//! The runner ladders for `tsc` and `tsx`: the tool itself when it is on PATH,
//! then the package manager's runner (`npx`, `pnpm dlx`, `bunx`) fetching it.
//!
//! `bynk test` and `bynk check --emit` both walk the `tsc` ladder, so it is
//! written once here. A rung is resolved through detection
//! ([`crate::probe::detect`]) when the walk reaches it, and spawned at the path
//! detection found, so a Windows npm shim (`tsc.cmd`) is also the program that
//! runs (#1758).

use crate::npm_install::PackageManager;
use crate::probe::{DetectOpts, SystemToolbox, Toolbox};
use crate::tools::pins;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The programs to try, in order, to run `tool` (a binary of `package`, which
/// may be pinned): the tool itself, then the runner that fetches it on demand
/// when `manager` (or `npx`, for a manager with no runner) is on PATH. Each is
/// a program name with its leading arguments.
pub fn tool_ladder(
    tool: &str,
    package: &str,
    manager: PackageManager,
    tb: &dyn Toolbox,
) -> Vec<(String, Vec<String>)> {
    let mut rungs = vec![(tool.to_string(), Vec::new())];
    if let Some(runner) = manager.runner(tb)
        && let Some(program) = runner.runner_program()
    {
        rungs.push((program.to_string(), runner.runner_args(package, tool)));
    }
    rungs
}

/// [`tool_ladder`] over the real PATH.
pub fn system_tool_ladder(
    tool: &str,
    package: &str,
    manager: PackageManager,
) -> Vec<(String, Vec<String>)> {
    tool_ladder(tool, package, manager, &SystemToolbox)
}

/// Where `name` is installed on `PATH`, if it is. #1758: callers spawn this
/// path, not the bare name, so a Windows npm shim (`tsc.cmd`) that detection
/// finds is also the program that runs.
pub(crate) fn resolve_tool(name: &str) -> Option<PathBuf> {
    crate::probe::detect(&SystemToolbox, name, DetectOpts::default())
        .provenance
        .path()
        .map(Path::to_path_buf)
}

/// #1758: a runner that was found but would not start. Recorded instead of
/// silently skipped, so a run with no working runner reports the real cause
/// rather than advising an install of something already installed.
pub(crate) fn start_failure(path: &Path, e: &std::io::Error) -> String {
    format!(
        "`{}` was found but could not be started: {e}",
        path.display()
    )
}

/// A tool's ladder over the real PATH, for one package manager.
pub struct Ladder {
    rungs: Vec<(String, Vec<String>)>,
    /// #5302: spawn the platform's native executable when the resolved `tool` is the `typescript`
    /// package's launcher and the package carries it ([`native_tsc`]), before the launcher rung.
    native_tsc: bool,
}

impl Ladder {
    /// `tsc`, then the runner fetching [`pins::typescript_spec`].
    pub fn tsc(manager: PackageManager) -> Self {
        Ladder {
            rungs: system_tool_ladder("tsc", &pins::typescript_spec(), manager),
            native_tsc: true,
        }
    }

    /// `tsx`, then the runner fetching [`pins::TSX_SPEC`].
    pub fn tsx(manager: PackageManager) -> Self {
        Ladder {
            rungs: system_tool_ladder("tsx", pins::TSX_SPEC, manager),
            native_tsc: false,
        }
    }

    /// Each rung that is on PATH, in order. A rung is resolved only when the
    /// walk reaches it, so a caller that stops at the first that runs never
    /// probes the rest.
    ///
    /// #5302: for `tsc`, when the first rung resolves to the `typescript` package's launcher and the
    /// package carries the platform's native executable, that executable is a rung of its own ahead
    /// of the launcher. It is the same compiler (the launcher only spawns it, which costs about 40 ms
    /// a run), so what it reports is the same; if it will not start, the walk goes on to the launcher.
    pub fn rungs(&self) -> impl Iterator<Item = Rung> + '_ {
        let native = self.native_tsc;
        self.rungs
            .iter()
            .enumerate()
            .filter_map(|(i, (program, prefix))| {
                resolve_tool(program).map(|path| (i == 0, path, prefix.clone()))
            })
            .flat_map(move |(first, path, prefix)| {
                let direct = (native && first)
                    .then(|| native_tsc(&path))
                    .flatten()
                    .map(|exe| Rung {
                        path: exe,
                        prefix: Vec::new(),
                    });
                direct
                    .into_iter()
                    .chain(std::iter::once(Rung { path, prefix }))
            })
    }
}

/// The platform part of the `typescript` package's native package name, as Node spells it
/// (`process.platform` and `process.arch`): `linux-x64`, `darwin-arm64`, `win32-x64`. `None` for a
/// platform Node would spell some other way than the package does.
fn node_platform() -> Option<String> {
    let os = match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "darwin",
        "windows" => "win32",
        _ => return None,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        _ => return None,
    };
    Some(format!("{os}-{arch}"))
}

/// #5302: the native `tsc` executable the `typescript` package that `launcher` belongs to carries
/// for this platform, if it carries one.
///
/// This mirrors the package's own `lib/getExePath.js` rather than assuming one layout: the launcher
/// (`<package>/bin/tsc`, reached through however many symlinks `PATH` and a package manager put in
/// front of it) lives in the package named `typescript`; its platform package is
/// `@typescript/typescript-<platform>-<arch>`, resolved as Node resolves it from `<package>/lib`
/// (the nearest `node_modules` up the tree that holds it, so a hoisted or a pnpm-linked one is found);
/// and the executable is that package's `lib/tsc` (`lib/tsc.exe` on Windows). `None` when any step
/// does not hold (a TypeScript before 7, which has no native compiler; a shim script that is not the
/// package's launcher; a package installed without its platform package), so the caller keeps the
/// launcher. The dependency on this layout is recorded in the doctor page's version notes.
pub(crate) fn native_tsc(launcher: &Path) -> Option<PathBuf> {
    let launcher = std::fs::canonicalize(launcher).ok()?;
    let bin = launcher.parent()?;
    if bin.file_name()? != "bin" {
        return None;
    }
    let package = bin.parent()?;
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(package.join("package.json")).ok()?).ok()?;
    if manifest.get("name")?.as_str()? != "typescript" {
        return None;
    }
    let platform_package = format!("typescript-{}", node_platform()?);
    // Node's lookup from `<package>/lib`: `node_modules` beside each ancestor that is not itself one.
    let found = package
        .join("lib")
        .ancestors()
        .filter(|dir| dir.file_name().is_none_or(|n| n != "node_modules"))
        .map(|dir| {
            dir.join("node_modules")
                .join("@typescript")
                .join(&platform_package)
        })
        .find(|dir| dir.join("package.json").is_file())?;
    let exe = found
        .join("lib")
        .join(if cfg!(windows) { "tsc.exe" } else { "tsc" });
    exe.is_file().then_some(exe)
}

/// One resolved rung of a [`Ladder`].
pub struct Rung {
    path: PathBuf,
    prefix: Vec<String>,
}

impl Rung {
    /// The rung's command: its resolved program and leading arguments. The
    /// caller adds its own.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.path);
        cmd.args(&self.prefix);
        cmd
    }

    /// Why this rung, found on PATH, did not start.
    pub fn start_failure(&self, e: &std::io::Error) -> String {
        start_failure(&self.path, e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::Version;

    /// A toolbox with chosen programs on PATH and `npx` present or not.
    struct Tools {
        path: &'static [&'static str],
        npx: bool,
    }

    impl Toolbox for Tools {
        fn on_path(&self, tool: &str) -> Option<PathBuf> {
            self.path
                .contains(&tool)
                .then(|| PathBuf::from(format!("/bin/{tool}")))
        }
        fn in_dir(&self, _: &Path, _: &str) -> Option<PathBuf> {
            None
        }
        fn version(&self, _: &Path) -> Option<Version> {
            None
        }
        fn npx_available(&self) -> bool {
            self.npx
        }
    }

    #[test]
    fn the_tool_ladder_is_the_tool_then_the_runner() {
        let tb = Tools {
            path: &["pnpm"],
            npx: true,
        };
        let typescript = pins::typescript_spec();
        let rungs = tool_ladder("tsc", &typescript, PackageManager::Pnpm, &tb);
        assert_eq!(
            rungs,
            [
                ("tsc".to_string(), vec![]),
                (
                    "pnpm".to_string(),
                    ["dlx", "--package", typescript.as_str(), "tsc"]
                        .map(String::from)
                        .to_vec()
                )
            ]
        );
        // Yarn classic goes through `npx`, as before.
        let yarn = tool_ladder("tsx", pins::TSX_SPEC, PackageManager::Yarn, &tb);
        assert_eq!(yarn[1].0, "npx");
        assert_eq!(yarn[1].1, ["--yes", "-p", "tsx", "tsx"]);
        // With no runner at all, only the tool itself is tried.
        let bare = Tools {
            path: &[],
            npx: false,
        };
        assert_eq!(
            tool_ladder("tsx", pins::TSX_SPEC, PackageManager::Yarn, &bare).len(),
            1
        );
    }

    #[test]
    fn each_manager_puts_its_own_runner_on_the_second_rung() {
        let tb = Tools {
            path: &["pnpm", "bunx"],
            npx: true,
        };
        let typescript = pins::typescript_spec();
        let second = |m: PackageManager| tool_ladder("tsc", &typescript, m, &tb)[1].clone();
        assert_eq!(
            second(PackageManager::Npm),
            (
                "npx".to_string(),
                ["--yes", "-p", typescript.as_str(), "tsc"]
                    .map(String::from)
                    .to_vec()
            )
        );
        assert_eq!(second(PackageManager::Pnpm).0, "pnpm");
        assert_eq!(
            second(PackageManager::Bun),
            (
                "bunx".to_string(),
                ["--package", typescript.as_str(), "tsc"]
                    .map(String::from)
                    .to_vec()
            )
        );
        assert_eq!(second(PackageManager::Yarn).0, "npx");
    }

    #[test]
    fn a_rung_runs_its_path_with_its_prefix() {
        let rung = Rung {
            path: PathBuf::from("/bin/npx"),
            prefix: ["--yes", "-p", "tsx", "tsx"].map(String::from).to_vec(),
        };
        let cmd = rung.command();
        assert_eq!(cmd.get_program(), std::ffi::OsStr::new("/bin/npx"));
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
        assert_eq!(args, ["--yes", "-p", "tsx", "tsx"]);
        let e = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert!(
            rung.start_failure(&e)
                .starts_with("`/bin/npx` was found but could not be started: "),
            "{}",
            rung.start_failure(&e)
        );
    }

    // ---- #5302: the native `tsc` -------------------------------------------------------------

    /// A scratch directory, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "bynk-ladder-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
        fn write(&self, relative: &str, text: &str) -> PathBuf {
            let path = self.0.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn exe_name() -> &'static str {
        if cfg!(windows) { "tsc.exe" } else { "tsc" }
    }

    /// An installed `typescript` package at `at` (relative to the scratch directory), with its launcher.
    fn typescript_package(scratch: &Scratch, at: &str, name: &str) -> PathBuf {
        scratch.write(
            &format!("{at}/package.json"),
            &format!("{{\"name\": \"{name}\"}}"),
        );
        scratch.write(&format!("{at}/lib/tsc.js"), "");
        scratch.write(&format!("{at}/bin/tsc"), "#!/usr/bin/env node\n")
    }

    /// The platform package where `at` puts it: `<at>/@typescript/typescript-<platform>/lib/tsc`.
    fn platform_package(scratch: &Scratch, at: &str) -> PathBuf {
        let platform = node_platform().expect("a platform the package names");
        scratch.write(
            &format!("{at}/@typescript/typescript-{platform}/package.json"),
            "{}",
        );
        scratch.write(
            &format!("{at}/@typescript/typescript-{platform}/lib/{}", exe_name()),
            "",
        )
    }

    /// The executable is the platform package's, found inside the package's own `node_modules`, the
    /// layout an `npm install -g` makes.
    #[test]
    fn the_native_executable_is_found_beside_the_package() {
        let scratch = Scratch::new("nested");
        let launcher = typescript_package(&scratch, "lib/node_modules/typescript", "typescript");
        let exe = platform_package(&scratch, "lib/node_modules/typescript/node_modules");
        assert_eq!(
            native_tsc(&launcher).map(|p| p.canonicalize().unwrap()),
            Some(exe.canonicalize().unwrap())
        );
    }

    /// A hoisted platform package (one `node_modules` up, as npm and yarn hoist a dependency) is found
    /// as Node would resolve it.
    #[test]
    fn a_hoisted_platform_package_is_found() {
        let scratch = Scratch::new("hoisted");
        let launcher =
            typescript_package(&scratch, "project/node_modules/typescript", "typescript");
        let exe = platform_package(&scratch, "project/node_modules");
        assert_eq!(
            native_tsc(&launcher).map(|p| p.canonicalize().unwrap()),
            Some(exe.canonicalize().unwrap())
        );
    }

    /// pnpm keeps the package at `.pnpm/typescript@x/node_modules/typescript` and links its platform
    /// package beside it, so the lookup climbs past a directory that is itself `node_modules`.
    #[test]
    fn a_pnpm_style_sibling_platform_package_is_found() {
        let scratch = Scratch::new("pnpm");
        let launcher = typescript_package(
            &scratch,
            "node_modules/.pnpm/typescript@7.0.2/node_modules/typescript",
            "typescript",
        );
        let exe = platform_package(&scratch, "node_modules/.pnpm/typescript@7.0.2/node_modules");
        assert_eq!(
            native_tsc(&launcher).map(|p| p.canonicalize().unwrap()),
            Some(exe.canonicalize().unwrap())
        );
    }

    /// The launcher is usually reached through a symlink (`/usr/bin/tsc`, `node_modules/.bin/tsc`),
    /// which is followed to the package.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_launcher_is_followed_to_its_package() {
        let scratch = Scratch::new("symlink");
        let launcher = typescript_package(&scratch, "lib/node_modules/typescript", "typescript");
        let exe = platform_package(&scratch, "lib/node_modules/typescript/node_modules");
        let link = scratch.0.join("bin/tsc");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&launcher, &link).unwrap();
        assert_eq!(
            native_tsc(&link).map(|p| p.canonicalize().unwrap()),
            Some(exe.canonicalize().unwrap())
        );
    }

    /// Each way the layout can fail to hold leaves the launcher: a `typescript` without its platform
    /// package (before 7, or installed without optional dependencies), one whose executable is
    /// missing, a launcher that is not in a package named `typescript`, and a shim script.
    #[test]
    fn the_launcher_is_kept_when_the_layout_does_not_hold() {
        let scratch = Scratch::new("fallback");
        let none = typescript_package(&scratch, "a/node_modules/typescript", "typescript");
        assert_eq!(native_tsc(&none), None, "no platform package");

        let platform = node_platform().unwrap();
        let hollow = typescript_package(&scratch, "b/node_modules/typescript", "typescript");
        scratch.write(
            &format!("b/node_modules/typescript/node_modules/@typescript/typescript-{platform}/package.json"),
            "{}",
        );
        assert_eq!(
            native_tsc(&hollow),
            None,
            "the package is there and its executable is not"
        );

        let other = typescript_package(&scratch, "c/node_modules/not-typescript", "not-typescript");
        platform_package(&scratch, "c/node_modules/not-typescript/node_modules");
        assert_eq!(native_tsc(&other), None, "not the typescript package");

        let shim = scratch.write(
            "d/node_modules/.bin/tsc",
            "#!/bin/sh\nexec node tsc.js \"$@\"\n",
        );
        assert_eq!(
            native_tsc(&shim),
            None,
            "a shim script is not the package's launcher"
        );

        assert_eq!(
            native_tsc(&scratch.0.join("missing/tsc")),
            None,
            "nothing there"
        );
    }

    /// A rung that carries the native executable runs it with no leading arguments.
    #[test]
    fn the_native_rung_runs_the_executable_alone() {
        let rung = Rung {
            path: PathBuf::from("/pkg/node_modules/@typescript/typescript-linux-x64/lib/tsc"),
            prefix: Vec::new(),
        };
        let cmd = rung.command();
        assert_eq!(
            cmd.get_program(),
            std::ffi::OsStr::new("/pkg/node_modules/@typescript/typescript-linux-x64/lib/tsc")
        );
        assert_eq!(cmd.get_args().count(), 0);
    }

    /// Where the installed `tsc` has a native executable, it reports exactly what the launcher does,
    /// for a program that type-checks and for one that does not: the same text on stdout and stderr and
    /// the same exit status, so `bynk.codegen.tsc_failed` reads the same through either path. Skipped
    /// where no such `tsc` is installed.
    #[test]
    fn the_native_executable_reports_what_the_launcher_reports() {
        let Some(launcher) = resolve_tool("tsc") else {
            return;
        };
        let Some(native) = native_tsc(&launcher) else {
            return;
        };
        let scratch = Scratch::new("tsc-twins");
        scratch.write(
            "tsconfig.json",
            r#"{"compilerOptions":{"strict":true,"noEmit":true},"include":["*.ts"]}"#,
        );
        let run = |program: &Path, project: &Path| {
            let o = Command::new(program)
                .arg("-p")
                .arg(project.join("tsconfig.json"))
                .args(["--pretty", "false"])
                .output()
                .expect("tsc starts");
            (
                o.status.code(),
                String::from_utf8_lossy(&o.stdout).into_owned(),
                String::from_utf8_lossy(&o.stderr).into_owned(),
            )
        };
        for source in [
            "export const x: number = 1;\n",
            "export const x: number = \"a\";\n",
        ] {
            scratch.write("a.ts", source);
            let (via_launcher, via_native) = (run(&launcher, &scratch.0), run(&native, &scratch.0));
            assert_eq!(via_launcher, via_native, "{source}");
        }
        // A type error is a failing status. Which one is the compiler's to choose (TypeScript 7.0
        // answered 1 and 7.1 answers 2), and the twins agreeing on it is asserted above.
        assert!(
            run(&native, &scratch.0).0.is_some_and(|code| code != 0),
            "a type error is a failing exit status"
        );
    }
}
