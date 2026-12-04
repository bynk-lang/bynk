//! #5024: the installer attached to a release installs THAT release.
//!
//! `scripts/install.sh` and `install.ps1` default to the latest release; `release.yml` uploads a copy
//! of each stamped with its own tag (`scripts/ci/stamp-install.sh`), so `releases/download/vX/install.sh`
//! installs vX. This holds the pieces together: the stamp script writes the tag and refuses a copy it
//! cannot stamp, a stamped `install.sh` goes for the tagged release's archive (with `curl` and `wget`
//! both stood in for, so no request leaves the machine and the script cannot reach the network by
//! falling back to the other), an unstamped one asks for the latest, `BYNK_VERSION` overrides either,
//! and `release.yml` still stamps before it uploads and no longer attaches the raw scripts.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("bynk-install-stamp-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run the stamp script: `(succeeded, stderr)`.
fn stamp(tag: &str, src: &Path, out: &Path) -> (bool, String) {
    let o = Command::new("sh")
        .arg(repo().join("scripts/ci/stamp-install.sh"))
        .args([tag])
        .arg(src)
        .arg(out)
        .output()
        .unwrap();
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
fn the_stamp_names_the_tag_in_each_installer_and_changes_nothing_else() {
    let s = Scratch::new("stamp");
    for (file, marker, stamped) in [
        (
            "install.sh",
            "bynk_default_version=latest",
            "bynk_default_version=v1.2.3",
        ),
        (
            "install.ps1",
            "$defaultVersion = 'latest'",
            "$defaultVersion = 'v1.2.3'",
        ),
    ] {
        let src = read(&format!("scripts/{file}"));
        assert_eq!(src.lines().filter(|l| *l == marker).count(), 1, "{file}");
        let out = s.path(file);
        let (ok, err) = stamp("v1.2.3", &repo().join("scripts").join(file), &out);
        assert!(ok, "{file}: {err}");
        let got = std::fs::read_to_string(&out).unwrap();
        assert_eq!(got.lines().filter(|l| *l == stamped).count(), 1, "{file}");
        assert!(!got.lines().any(|l| l == marker), "{file}");
        // Only that one line differs.
        let rest = |t: &str, skip: &str| {
            t.lines()
                .filter(|l| *l != skip)
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(rest(&got, stamped), rest(&src, marker), "{file}");
    }
}

#[test]
fn the_stamp_refuses_what_it_cannot_stamp() {
    let s = Scratch::new("refuse");
    let real = repo().join("scripts/install.sh");
    let out = s.path("out");
    // A tag that is not a release tag, or that carries a character sed or a shell would read.
    for bad in [
        "",
        "1.2.3",
        "latest",
        "v1.2.3;rm",
        "v1/2",
        "v1 2",
        "v$(id)",
        "v1.2.3\\n",
    ] {
        let (ok, err) = stamp(bad, &real, &out);
        assert!(!ok, "tag {bad:?} was accepted");
        assert!(err.contains("stamp-install"), "{err}");
    }
    // The marker removed, or twice: the stamp would do nothing, or be ambiguous.
    let text = std::fs::read_to_string(&real).unwrap();
    let gone = s.path("gone.sh");
    std::fs::write(&gone, text.replace("bynk_default_version=latest\n", "")).unwrap();
    let (ok, err) = stamp("v1.2.3", &gone, &out);
    assert!(!ok && err.contains("expected exactly one"), "{err}");
    let twice = s.path("twice.sh");
    std::fs::write(
        &twice,
        text.replace(
            "bynk_default_version=latest\n",
            "bynk_default_version=latest\nbynk_default_version=latest\n",
        ),
    )
    .unwrap();
    let (ok, err) = stamp("v1.2.3", &twice, &out);
    assert!(!ok && err.contains("expected exactly one"), "{err}");
    // An indented or commented marker is not the marker.
    let shifted = s.path("shifted.sh");
    std::fs::write(
        &shifted,
        text.replace(
            "\nbynk_default_version=latest\n",
            "\n # bynk_default_version=latest\n",
        ),
    )
    .unwrap();
    assert!(!stamp("v1.2.3", &shifted, &out).0);
    // A file that is neither installer.
    let other = s.path("other.txt");
    std::fs::write(&other, "bynk_default_version=latest\n").unwrap();
    assert!(!stamp("v1.2.3", &other, &out).0);
}

/// Run `install.sh` with a `curl` and a `wget` that log their arguments and fail, ahead of anything real
/// on the path; the URLs it asked for, in order. `None` when the script stopped before asking (a
/// host the installer refuses, such as musl Linux), which says nothing about the stamp.
fn requested(script: &Path, version: Option<&str>) -> Option<Vec<String>> {
    let s = Scratch::new(&format!(
        "run-{}",
        script.file_name().unwrap().to_string_lossy()
    ));
    let bin = s.path("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = s.path("log");
    for tool in ["curl", "wget"] {
        let stub = bin.join(tool);
        std::fs::write(
            &stub,
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$BYNK_TEST_LOG\"\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let mut cmd = Command::new("sh");
    cmd.arg(script)
        .env_clear()
        .env("PATH", path)
        .env("HOME", s.path("home"))
        .env("BYNK_TEST_LOG", &log);
    if let Some(v) = version {
        cmd.env("BYNK_VERSION", v);
    }
    let out = cmd.output().unwrap();
    assert!(
        !out.status.success(),
        "the stubbed network cannot have installed anything"
    );
    let text = std::fs::read_to_string(&log).ok()?;
    let urls: Vec<String> = text
        .lines()
        .flat_map(|l| l.split_whitespace().map(str::to_string).collect::<Vec<_>>())
        .filter(|w| w.starts_with("https://"))
        .collect();
    (!urls.is_empty()).then_some(urls)
}

const RELEASES: &str = "https://github.com/bynk-lang/bynk/releases";

#[test]
fn a_stamped_install_sh_goes_for_its_own_release_and_an_unstamped_one_for_the_latest() {
    let s = Scratch::new("behaviour");
    let real = repo().join("scripts/install.sh");
    let stamped = s.path("install.sh");
    assert!(stamp("v1.2.3", &real, &stamped).0);

    // Unstamped (the repository's copy): it asks which release is the latest.
    let Some(urls) = requested(&real, None) else {
        eprintln!("install.sh stopped before any request on this host; nothing to check");
        return;
    };
    assert_eq!(urls[0], format!("{RELEASES}/latest"), "{urls:?}");

    // Stamped: no question about the latest; it goes for v1.2.3's archive.
    let urls = requested(&stamped, None).expect("a request");
    assert!(
        urls[0].starts_with(&format!("{RELEASES}/download/v1.2.3/bynk-v1.2.3-"))
            && urls[0].ends_with(".tar.gz"),
        "{urls:?}"
    );
    assert!(urls.iter().all(|u| !u.ends_with("/latest")), "{urls:?}");

    // BYNK_VERSION overrides the stamp, with or without the `v`; on an unstamped copy too.
    for script in [&stamped, &real] {
        for (given, tag) in [("v9.9.9", "v9.9.9"), ("9.9.9", "v9.9.9")] {
            let urls = requested(script, Some(given)).expect("a request");
            assert!(
                urls[0].starts_with(&format!("{RELEASES}/download/{tag}/bynk-{tag}-")),
                "{given}: {urls:?}"
            );
        }
    }
}

/// The PowerShell installer, where a PowerShell is installed: the same three answers, with
/// `Invoke-WebRequest` shadowed so nothing leaves the machine.
#[test]
fn a_stamped_install_ps1_goes_for_its_own_release_when_powershell_is_available() {
    let s = Scratch::new("ps1");
    let real = repo().join("scripts/install.ps1");
    let stamped = s.path("install.ps1");
    assert!(stamp("v1.2.3", &real, &stamped).0);
    let text = std::fs::read_to_string(&stamped).unwrap();
    // Static, without a PowerShell: the stamped default is what the tag logic reads, and the
    // unstamped copy still resolves the latest.
    assert!(text.contains("$defaultVersion = 'v1.2.3'"), "{text}");
    assert!(text.contains("-not $tag -and $defaultVersion -ne 'latest'"));
    if Command::new("pwsh")
        .arg("-NoProfile")
        .arg("-Command")
        .arg("exit 0")
        .output()
        .is_err()
    {
        eprintln!("pwsh is not installed; the PowerShell installer was checked statically");
        return;
    }
    let run = |script: &Path, version: &str| -> String {
        let driver = format!(
            "function Invoke-WebRequest {{ param($Uri, $OutFile) Write-Output \"GET $Uri\"; throw 'stop' }}; \
             $env:LOCALAPPDATA = '{}'; $env:BYNK_VERSION = '{version}'; & '{}'",
            s.0.display(),
            script.display()
        );
        let o = Command::new("pwsh")
            .args(["-NoProfile", "-Command", &driver])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let got = run(&stamped, "");
    assert!(
        got.contains(&format!("GET {RELEASES}/download/v1.2.3/bynk-v1.2.3-")),
        "{got}"
    );
    let got = run(&stamped, "v9.9.9");
    assert!(
        got.contains(&format!("GET {RELEASES}/download/v9.9.9/bynk-v9.9.9-")),
        "{got}"
    );
}

#[test]
fn the_release_workflow_stamps_the_installers_before_it_attaches_them() {
    let wf = read(".github/workflows/release.yml");
    let upload = wf
        .find("softprops/action-gh-release")
        .expect("the release upload");
    for installer in ["install.sh", "install.ps1"] {
        let call = format!(
            "stamp-install.sh \"$TAG\" scripts/{installer} \"$RUNNER_TEMP/installers/{installer}\""
        );
        let at = wf
            .find(&call)
            .unwrap_or_else(|| panic!("release.yml no longer stamps {installer}"));
        assert!(at < upload, "{installer} is stamped after the upload");
        // The stamped copy is what is attached, not the repository's.
        assert!(
            wf.contains(&format!("${{{{ runner.temp }}}}/installers/{installer}")),
            "{installer}"
        );
        assert!(
            !wf.lines()
                .any(|l| l.trim() == format!("scripts/{installer}")),
            "release.yml attaches the raw scripts/{installer}"
        );
    }
    // The tag reaches the shell through the environment, never interpolated into `run:`.
    assert!(wf.contains("TAG: ${{ github.ref_name }}"));
    let stamp_step = &wf[wf.find("Stamp the installers").unwrap()..upload];
    assert!(
        !stamp_step.contains("run: |\n")
            || !stamp_step.split("run: |").nth(1).unwrap().contains("${{"),
        "a `${{ }}` inside the stamp step's run:"
    );
}
