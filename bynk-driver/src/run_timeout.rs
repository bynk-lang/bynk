//! Running a child process with a time limit (#3069, #5164): the limit kills the child and
//! everything it started, and an expired limit is decisive.

use std::process::Command as ProcCommand;

/// Kill `child` and everything it started: its process group on Unix, its
/// process tree through `taskkill /T` on Windows.
pub(crate) fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // SAFETY: `killpg` takes plain integers; the child leads its own group
        // (`process_group(0)` before spawn), so the group id is its pid.
        unsafe {
            libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        let _ = ProcCommand::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// Wait for `child` to end, or until `deadline`, whichever the loop sees first, and kill it (and
/// reap it) at the deadline. `None` is a timeout: a child not seen to have ended by then, however
/// close it was.
///
/// #5164: the deadline is looked at before the child, so one that has passed is decisive: a child
/// that ended after it, but before the loop first looked, is still a timeout. Looking at the child
/// first made a zero timeout depend on how fast the child ended against how soon this ran.
fn wait_until(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
) -> std::io::Result<Option<std::process::ExitStatus>> {
    loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            kill_tree(child);
            // Reaped here, so a child that had already ended is not left a zombie.
            let _ = child.wait();
            return Ok(None);
        }
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        // Never past the deadline, so the last look at the child lands on it.
        std::thread::sleep((deadline - now).min(std::time::Duration::from_millis(20)));
    }
}

/// `cmd.output()`, except that a process still running after `timeout` is
/// killed and the call fails with [`std::io::ErrorKind::TimedOut`] (#3069).
/// `cmd`'s stdout and stderr must be piped.
pub(crate) fn output_within(
    cmd: &mut ProcCommand,
    timeout: Option<std::time::Duration>,
) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    let Some(timeout) = timeout else {
        return cmd.output();
    };
    // The runner may start children of its own (`tsx` and `npx` start `node`;
    // `bynk dev` starts workers) that hold the output pipes open: put the run
    // in its own process group so the kill below reaches them all.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(cmd, 0);
    let mut child = cmd.spawn()?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out_reader = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err_reader = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let status = wait_until(&mut child, std::time::Instant::now() + timeout)?;
    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    match status {
        Some(status) => Ok(std::process::Output {
            status,
            stdout,
            stderr,
        }),
        None => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("timed out after {}s", timeout.as_secs()),
        )),
    }
}

#[cfg(test)]
mod output_within_tests {
    // OS tier (`.config/os-surface.toml`): killing and reaping a child is the platform's.
    mod os {
        use super::super::*;
        use std::process::Stdio;

        /// #5164: a deadline that has passed is decisive. A child that has already ended when the
        /// loop first looks used to be reported as an ordinary result, so `--mutate-timeout 0` gave a
        /// mutant's own outcome now and then (a loaded machine delays the first look past the run).
        /// The ordering is forced here: the child has ended and is not yet reaped, the deadline has
        /// passed.
        #[cfg(unix)]
        #[test]
        fn an_expired_deadline_is_a_timeout_even_for_a_child_that_has_already_ended() {
            let mut child = ProcCommand::new("true").spawn().unwrap();
            // Ended, and still a zombie: nothing has waited for it.
            std::thread::sleep(std::time::Duration::from_millis(300));
            let status = wait_until(&mut child, std::time::Instant::now()).unwrap();
            assert!(status.is_none(), "an expired deadline is a timeout");
            assert!(
                child.try_wait().unwrap().is_some(),
                "the timed-out child was reaped by the call"
            );
        }

        #[cfg(unix)]
        #[test]
        fn a_zero_timeout_is_always_a_timeout() {
            for i in 0..50 {
                let mut cmd = ProcCommand::new("true");
                cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
                let err = output_within(&mut cmd, Some(std::time::Duration::ZERO))
                    .expect_err(&format!("iteration {i}: a zero timeout has always expired"));
                assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
            }
        }

        #[cfg(unix)]
        #[test]
        fn output_within_kills_a_process_that_outlives_its_timeout() {
            let mut cmd = ProcCommand::new("sleep");
            cmd.arg("30").stdout(Stdio::piped()).stderr(Stdio::piped());
            let started = std::time::Instant::now();
            let err = output_within(&mut cmd, Some(std::time::Duration::from_millis(100)))
                .expect_err("sleep outlives 100ms");
            assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
            assert!(started.elapsed() < std::time::Duration::from_secs(10));

            // A grandchild that holds the pipes open must not outlast the kill.
            let mut tree = ProcCommand::new("sh");
            tree.args(["-c", "sleep 30 & wait"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let started = std::time::Instant::now();
            let err = output_within(&mut tree, Some(std::time::Duration::from_millis(200)))
                .expect_err("the shell outlives 200ms");
            assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
            assert!(
                started.elapsed() < std::time::Duration::from_secs(10),
                "the grandchild was killed with its parent"
            );

            let mut quick = ProcCommand::new("echo");
            quick
                .arg("hi")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let out = output_within(&mut quick, Some(std::time::Duration::from_secs(30))).unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hi");
        }

        /// #3086: the Windows path of `kill_tree` (`taskkill /T /F`), unrun until a
        /// Windows machine ran it. A runner whose grandchildren hold the output
        /// pipes open must still come back `TimedOut` promptly and have its whole
        /// tree killed. It carries its own outer deadline and prints what it saw, so
        /// a failure is a diagnosis in the log rather than a hung job.
        #[cfg(windows)]
        #[test]
        fn output_within_kills_a_windows_process_tree() {
            use std::os::windows::process::CommandExt;
            use std::time::{Duration, Instant};

            // A count no other test or tool uses, so the survivors are ours alone.
            const MARK: &str = "-n 37 127.0.0.1";

            fn survivors() -> Result<String, String> {
                let out = ProcCommand::new("powershell")
                    .args([
                        "-NoProfile",
                        "-Command",
                        "Get-CimInstance Win32_Process -Filter \"Name='ping.exe'\" | \
                     Where-Object { $_.CommandLine -like '*-n 37 127.0.0.1*' } | \
                     ForEach-Object { \"$($_.ProcessId) $($_.CommandLine)\" }",
                    ])
                    .output()
                    .map_err(|e| format!("could not run powershell: {e}"))?;
                if !out.status.success() {
                    return Err(format!(
                        "powershell failed ({}): {}",
                        out.status,
                        String::from_utf8_lossy(&out.stderr).trim()
                    ));
                }
                Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
            }
            fn cleanup() {
                let _ = ProcCommand::new("powershell")
                    .args([
                        "-NoProfile",
                        "-Command",
                        "Get-CimInstance Win32_Process -Filter \"Name='ping.exe'\" | \
                     Where-Object { $_.CommandLine -like '*-n 37 127.0.0.1*' } | \
                     ForEach-Object { Stop-Process -Id $_.ProcessId -Force }",
                    ])
                    .output();
            }

            // `cmd` runs one ping detached (`start /b`) and waits on another: two
            // grandchildren that both inherit the pipes `output_within` reads.
            let mut cmd = ProcCommand::new("cmd");
            cmd.raw_arg(format!("/c \"start /b ping {MARK} & ping {MARK}\""))
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            // Its own deadline: if `output_within` hangs on the held pipes this
            // test fails with output instead of stalling the merge queue.
            let (tx, rx) = std::sync::mpsc::channel();
            let started = Instant::now();
            std::thread::spawn(move || {
                let _ = tx.send(output_within(&mut cmd, Some(Duration::from_millis(500))));
            });
            let result = match rx.recv_timeout(Duration::from_secs(60)) {
                Ok(result) => result,
                Err(_) => {
                    let seen = survivors();
                    cleanup();
                    panic!(
                        "output_within did not return within 60s of a 500ms timeout: the \
                     grandchildren still held the pipes after taskkill. ping processes \
                     alive: {seen:?}. Switch kill_tree to a Job Object (kill on close)."
                    );
                }
            };
            let elapsed = started.elapsed();
            let err = match result {
                Err(e) => e,
                Ok(out) => {
                    cleanup();
                    panic!("expected a timeout, got status {:?}", out.status);
                }
            };
            assert_eq!(err.kind(), std::io::ErrorKind::TimedOut, "error: {err}");
            assert!(
                elapsed < Duration::from_secs(20),
                "TimedOut took {elapsed:?}; the pings last about 37s, so the tree was not killed"
            );

            // The tree is gone: no ping of ours outlives the kill (a short settle
            // for the OS to reap).
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut seen;
            loop {
                seen = survivors();
                if matches!(&seen, Ok(s) if s.is_empty()) || Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            match seen {
                Ok(s) if s.is_empty() => {}
                Ok(s) => {
                    cleanup();
                    panic!("taskkill left processes running after the timeout:\n{s}");
                }
                // No PowerShell to inspect with: the prompt return above is the check.
                Err(e) => eprintln!("could not check for survivors ({e}); relying on the timing"),
            }
        }
    }
}
