//! #5207: a `wrangler tail` must not outlive `bynk tail` on Windows either, even when `bynk tail` is
//! ended with `TerminateProcess` (Task Manager's End task, `taskkill /F`), which runs no clean-up:
//! each orphan would keep holding one of Cloudflare's live-log slots. The Linux counterpart is
//! `tail_orphans.rs`; here the guarantee is the job object `spawn_tail_child` puts the child in
//! (`TailProcess`), which ends every process in it when the last handle to it closes, and the
//! operating system closes `bynk tail`'s handles when the process ends.
//!
//! No real wrangler and no network. The fake `wrangler` is a `.cmd`, as wrangler is on Windows, so
//! the child `spawn_tail_child` starts is `cmd.exe` and the process that records its id is a level
//! below it, with a further process below that:
//!
//! ```text
//! bynk tail (this test binary, re-run as the parent)
//!   cmd.exe                 the .cmd shim: the child spawn_tail_child starts
//!     powershell.exe        the "wrangler": records its id, then waits
//!       ping.exe            its own child: a descendant the shim never knew of
//! ```
//!
//! The test asserts that both the recorded processes are running while `bynk tail` is, and gone after
//! it is killed.
//!
//! Windows only. The `tasklist` command, which reads whether a process exists, is part of Windows.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Set in the re-run of this test binary that plays `bynk tail`.
const ROLE: &str = "BYNK_TAIL_ORPHANS_WINDOWS_PARENT";

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("tail-orphans-windows")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Whether a process with this id is running, read with `tasklist`: it lists the process as a CSV
/// row quoting the id, and prints an `INFO:` line instead when there is none.
fn is_running(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .expect("tasklist runs");
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

/// The id a file records, once it holds one.
fn pid_in(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The part of the test that runs as `bynk tail`: start a fake `wrangler tail` through the
/// launcher `tail::run` uses, then wait to be killed.
fn play_parent(dir: &Path) {
    // What `wrangler` is: it starts a process of its own, writes the two ids (its own last, which
    // is what the test waits for) and waits. `Set-Content` is given the paths, not a shell string.
    let ps1 = dir.join("fake-wrangler.ps1");
    std::fs::write(
        &ps1,
        format!(
            "$p = Start-Process -FilePath ping -ArgumentList '-n','300','127.0.0.1' -PassThru -WindowStyle Hidden\r\n\
             Set-Content -Path '{grandchild}' -Value $p.Id\r\n\
             Set-Content -Path '{child}' -Value $PID\r\n\
             Start-Sleep -Seconds 300\r\n",
            grandchild = dir.join("grandchild.pid").display(),
            child = dir.join("child.pid").display(),
        ),
    )
    .unwrap();
    // The shim, as wrangler's own is on Windows: a `.cmd`, which Rust runs under `cmd.exe /c`.
    let script = dir.join("fake-wrangler.cmd");
    std::fs::write(
        &script,
        format!(
            "@echo off\r\npowershell -NoProfile -ExecutionPolicy Bypass -File \"{}\"\r\n",
            ps1.display()
        ),
    )
    .unwrap();
    let mut cmd = Command::new(&script);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = bynk::tail::spawn_tail_child(&mut cmd).expect("the fake wrangler starts");
    std::fs::write(dir.join("parent.ready"), "").unwrap();
    // Wait for it, as `bynk tail` does: this stand-in is killed while it waits.
    let _ = child.wait();
}

/// Stop what a failed run left, so the test does not leave processes sleeping.
fn taskkill(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/F", "/T", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[test]
fn a_wrangler_tail_tree_dies_with_a_bynk_tail_that_is_killed_on_windows() {
    if let Ok(dir) = std::env::var(ROLE) {
        play_parent(Path::new(&dir));
        return;
    }
    let dir = scratch("terminate");
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_wrangler_tail_tree_dies_with_a_bynk_tail_that_is_killed_on_windows",
            "--nocapture",
        ])
        .env(ROLE, &dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // The file exists before the process has written its id: wait until each holds one.
    wait_for("the fake wrangler to start", || {
        pid_in(&dir.join("child.pid")).is_some() && pid_in(&dir.join("grandchild.pid")).is_some()
    });
    wait_for("the parent to be ready", || {
        dir.join("parent.ready").is_file()
    });
    let child = pid_in(&dir.join("child.pid")).unwrap();
    let grandchild = pid_in(&dir.join("grandchild.pid")).unwrap();
    let alive = (is_running(child), is_running(grandchild));
    if alive != (true, true) {
        taskkill(child);
        taskkill(grandchild);
        let _ = parent.kill();
        panic!(
            "the fake wrangler and its child run while `bynk tail` does: \
             wrangler running = {}, its child running = {}",
            alive.0, alive.1
        );
    }

    // TerminateProcess: no handler, no clean-up of the parent's own. `Child::kill` is exactly that.
    parent.kill().unwrap();
    let _ = parent.wait();
    let outcome = std::panic::catch_unwind(|| {
        wait_for(
            "the fake wrangler and its child to die with `bynk tail`",
            || !is_running(child) && !is_running(grandchild),
        )
    });
    // Whatever happened, do not leave the stand-ins sleeping.
    taskkill(child);
    taskkill(grandchild);
    if let Err(e) = outcome {
        std::panic::resume_unwind(e);
    }
}
