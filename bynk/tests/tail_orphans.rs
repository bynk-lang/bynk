//! #5186: a `wrangler tail` must not outlive `bynk tail`, even when `bynk tail` is killed with
//! SIGKILL (which runs no clean-up): each orphan would keep holding one of Cloudflare's live-log
//! slots. No real wrangler and no network: the child is a shell script that records its pid and
//! sleeps.
//!
//! Linux only: the guarantee is `PR_SET_PDEATHSIG`. macOS and Windows have no such call, and keep
//! the SIGTERM clean-up (`stop_all`) alone.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Set in the re-run of this test binary that plays `bynk tail`.
const ROLE: &str = "BYNK_TAIL_ORPHANS_PARENT";

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("tail-orphans")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether `pid` is gone: no process, or a zombie nobody has reaped yet (a container's init may
/// not reap).
fn is_gone(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(_) => true,
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z')),
    }
}

/// The part of the test that runs as `bynk tail`: start a fake `wrangler tail` through the
/// launcher `tail::run` uses, then wait to be killed.
fn play_parent(dir: &Path) {
    let script = dir.join("fake-wrangler");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 300\n",
            dir.join("child.pid").display()
        ),
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&script, perms).unwrap();
    let mut cmd = Command::new(&script);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = bynk::tail::spawn_tail_child(&mut cmd).expect("the fake wrangler starts");
    std::fs::write(dir.join("parent.ready"), "").unwrap();
    // Wait for it, as `bynk tail` does: this stand-in is killed while it waits.
    let _ = child.wait();
}

#[test]
fn a_wrangler_tail_dies_with_a_bynk_tail_that_is_killed() {
    if let Ok(dir) = std::env::var(ROLE) {
        play_parent(Path::new(&dir));
        return;
    }
    let dir = scratch("sigkill");
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_wrangler_tail_dies_with_a_bynk_tail_that_is_killed",
            "--nocapture",
        ])
        .env(ROLE, &dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // The pid file exists before the shell has written the pid: wait until it holds one.
    wait_for("the fake wrangler to start", || {
        std::fs::read_to_string(dir.join("child.pid"))
            .is_ok_and(|s| s.trim().parse::<u32>().is_ok())
    });
    wait_for("the parent to be ready", || {
        dir.join("parent.ready").is_file()
    });
    let child: u32 = std::fs::read_to_string(dir.join("child.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        !is_gone(child),
        "the fake wrangler runs while its parent does"
    );

    // SIGKILL: no handler, no clean-up of the parent's own.
    parent.kill().unwrap();
    let _ = parent.wait();
    let outcome = std::panic::catch_unwind(|| {
        wait_for("the fake wrangler to die with its parent", || {
            is_gone(child)
        })
    });
    // Whatever happened, do not leave the stub sleeping.
    let _ = Command::new("kill")
        .args(["-9", &child.to_string()])
        .status();
    if let Err(e) = outcome {
        std::panic::resume_unwind(e);
    }
}
