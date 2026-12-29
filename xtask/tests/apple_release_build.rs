//! The release's macOS binaries and tests are compiled on Linux, because GitHub's macOS runners are
//! scarce (#4263, #5555), and a Mac only runs them. These guards keep it so, and test the check that
//! stands in for `lipo` and `otool` on Linux (`scripts/ci/apple-macho.py`).

use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(rel: &str) -> String {
    let path = root().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"))
}

/// The non-comment lines of top-level job `name`, from its `  name:` line to the next job.
fn job(yaml: &str, name: &str) -> String {
    let head = format!("  {name}:");
    let mut lines = yaml.lines().skip_while(|l| *l != head);
    assert!(lines.next().is_some(), "no job `{name}`");
    lines
        .take_while(|l| !(l.starts_with("  ") && !l.starts_with("   ") && l.ends_with(':')))
        .filter(|l| !l.trim_start().starts_with('#'))
        .map(|l| format!("{l}\n"))
        .collect()
}

#[test]
fn no_release_job_compiles_on_a_macos_runner() {
    let release = read(".github/workflows/release.yml");
    assert!(
        !job(&release, "binaries").contains("os: macos"),
        "`binaries` builds the Apple targets on Linux (scripts/ci/apple-build.sh)"
    );
    assert!(job(&release, "apple-tests").contains("runs-on: ubuntu-latest"));
    let test = job(&release, "test");
    let steps: Vec<&str> = test.split("\n      - ").collect();
    for command in ["--no-run", "--workspace --locked --profile ci\n"] {
        for step in steps.iter().filter(|s| s.contains(command)) {
            assert!(
                step.contains("if: matrix.os != 'macos-latest'"),
                "the macOS leg runs the archive and compiles nothing: {step}"
            );
        }
    }
    assert!(
        steps
            .iter()
            .any(|s| s.contains("--archive-file") && s.contains("matrix.os == 'macos-latest'")),
        "the macOS leg runs the archive `apple-tests` built"
    );
}

#[test]
fn the_macos_leg_needs_its_tests_but_not_when_it_is_dropped() {
    let release = read(".github/workflows/release.yml");
    let test = job(&release, "test");
    for part in [
        "needs: [verify, plan, apple-tests]",
        "!cancelled()",
        "needs.verify.result == 'success'",
        "needs.plan.result == 'success'",
        "needs.apple-tests.result == 'success' || needs.apple-tests.result == 'skipped'",
    ] {
        assert!(test.contains(part), "`test` must have `{part}`");
    }
}

/// ci.yml's macOS leg (pushes to `main` and the nightly) works the same way, for the same reason.
#[test]
fn the_ci_macos_leg_runs_what_linux_compiled_on_an_intel_runner() {
    let ci = read(".github/workflows/ci.yml");
    let build = job(&ci, "apple-tests");
    assert!(build.contains("runs-on: ubuntu-latest"));
    assert!(build.contains("contains(needs.changes.outputs.test_other, 'macos-latest')"));
    let leg = job(&ci, "test-os");
    for part in [
        "needs: [changes, ready-gate, apple-tests]",
        "matrix.os == 'macos-latest' && 'macos-15-intel' || matrix.os",
        "needs.apple-tests.result == 'success' || needs.apple-tests.result == 'skipped'",
    ] {
        assert!(leg.contains(part), "`test-os` must have `{part}`");
    }
    // `test-os` shares `test`'s steps.
    let test = job(&ci, "test");
    for step in test.split("\n      - ") {
        if step.contains("run: cargo nextest run --workspace") {
            assert!(
                step.contains("if: matrix.os == 'ubuntu-latest'")
                    || step.contains("if: matrix.os == 'windows-latest'"),
                "the macOS leg compiles nothing: {step}"
            );
        }
    }
    assert!(test.contains("--archive-file"));
}

#[test]
fn the_intel_binary_runs_on_a_mac_before_the_release_and_arm64_holds_nothing() {
    let release = read(".github/workflows/release.yml");
    for name in ["check-apple-intel", "check-apple-arm64"] {
        let body = job(&release, name);
        assert!(body.contains("runs-on: macos-"), "{name} runs on a Mac");
    }
    assert!(release.contains("scripts/ci/apple-check.sh"));
    assert!(job(&release, "github-release").contains("check-apple-intel"));
    // An arm64 macOS runner may never come (#4263), so nothing may wait for one.
    assert!(
        !release
            .lines()
            .any(|l| l.contains("needs") && l.contains("check-apple-arm64")),
        "a job waits for the arm64 check"
    );
    assert!(!job(&release, "release-complete").contains("check-apple-arm64"));
}

#[test]
fn the_macos_tests_are_not_published() {
    // `github-release` publishes every artifact it downloads.
    let release = read(".github/workflows/release.yml");
    assert!(job(&release, "apple-tests").contains("name: apple-tests"));
    let publish = job(&release, "github-release");
    assert!(publish.contains("pattern: \"!apple-tests\""));
    assert!(publish.contains("if [ -e apple-tests ]"));
}

#[test]
fn the_cross_build_check_builds_what_the_release_builds() {
    let ci = job(&read(".github/workflows/ci.yml"), "apple-cross-build");
    assert!(ci.contains("runs-on: ubuntu-latest"));
    for target in ["aarch64-apple-darwin", "x86_64-apple-darwin"] {
        assert!(
            ci.contains(&format!("scripts/ci/apple-build.sh {target}")),
            "{target}"
        );
    }
    let release = job(&read(".github/workflows/release.yml"), "binaries");
    assert!(release.contains("scripts/ci/apple-build.sh ${{ matrix.target }}"));
}

const ARM64: u32 = 0x0100_000C;
const X86_64: u32 = 0x0100_0007;

/// A Mach-O executable's header and load commands, and nothing else.
fn macho(cpu: u32, oldest: (u32, u32), library: &str, signed: bool) -> Vec<u8> {
    let mut commands: Vec<Vec<u32>> = vec![vec![
        0x32, // LC_BUILD_VERSION: platform, minos, sdk, ntools
        24,
        1,
        oldest.0 << 16 | oldest.1 << 8,
        27 << 16,
        0,
    ]];
    let mut name = library.as_bytes().to_vec();
    name.resize((name.len() / 8 + 1) * 8, 0);
    let mut dylib = vec![0xC, 24 + name.len() as u32, 24, 2, 0, 0]; // LC_LOAD_DYLIB
    dylib.extend(
        name.chunks(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap())),
    );
    commands.push(dylib);
    if signed {
        commands.push(vec![0x1D, 16, 0, 0]); // LC_CODE_SIGNATURE
    }
    let words = commands.concat();
    let header = [
        0xFEED_FACF,
        cpu,
        0,
        2, // MH_EXECUTE
        commands.len() as u32,
        words.len() as u32 * 4,
        0,
        0,
    ];
    header
        .iter()
        .chain(&words)
        .flat_map(|w| w.to_le_bytes())
        .collect()
}

/// `apple-macho.py`'s verdict and output, or `None` where there is no python3.
fn check(name: &str, target: &str, oldest: &str, bytes: &[u8]) -> Option<(bool, String)> {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("apple-macho");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(name);
    std::fs::write(&file, bytes).unwrap();
    let out = Command::new("python3")
        .arg(root().join("scripts/ci/apple-macho.py"))
        .args([target, oldest])
        .arg(&file)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    // Windows has a `python3` that only opens the Store: it prints nothing here.
    (!text.is_empty()).then_some((out.status.success(), text))
}

/// A file's name, target and oldest macOS, its bytes, and the fault to be named, if any.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    Vec<u8>,
    Option<&'static str>,
);

#[test]
fn a_binary_a_mac_can_run_passes_and_each_fault_is_named() {
    const ARM: &str = "aarch64-apple-darwin";
    const INTEL: &str = "x86_64-apple-darwin";
    const SYSTEM: &str = "/usr/lib/libSystem.B.dylib";
    let cases: [Case; 8] = [
        (
            "arm",
            ARM,
            "11.0",
            macho(ARM64, (11, 0), SYSTEM, true),
            None,
        ),
        (
            "intel-unsigned",
            INTEL,
            "10.12",
            macho(X86_64, (10, 12), SYSTEM, false),
            None,
        ),
        (
            "wrong-processor",
            ARM,
            "11.0",
            macho(X86_64, (11, 0), SYSTEM, true),
            Some("is for processor"),
        ),
        (
            "too-new",
            ARM,
            "11.0",
            macho(ARM64, (15, 0), SYSTEM, true),
            Some("needs macOS 15.0, expected 11.0"),
        ),
        (
            "foreign-library",
            ARM,
            "11.0",
            macho(ARM64, (11, 0), "/opt/homebrew/lib/libz.dylib", true),
            Some("/opt/homebrew/lib/libz.dylib, which is not part of macOS"),
        ),
        (
            "unsigned",
            ARM,
            "11.0",
            macho(ARM64, (11, 0), SYSTEM, false),
            Some("no code signature"),
        ),
        (
            "elf",
            ARM,
            "11.0",
            b"\x7fELF and then enough bytes to hold a header".to_vec(),
            Some("not a 64-bit Mach-O"),
        ),
        ("empty", ARM, "11.0", Vec::new(), Some("too short")),
    ];
    for (name, target, oldest, bytes, fault) in cases {
        let Some((ok, text)) = check(name, target, oldest, &bytes) else {
            return;
        };
        assert_eq!(ok, fault.is_none(), "{name}: {text}");
        if let Some(fault) = fault {
            assert!(text.contains(fault), "{name}: {text}");
        }
    }
}
