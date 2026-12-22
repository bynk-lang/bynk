//! [`Wrangler`]: each account operation as a wrangler process (#4043, Decision A).
//!
//! The command comes from [`bynk_driver::tools::wrangler::command`], the one place a wrangler
//! spawn is built. The resource operations run from the project root, where wrangler cannot load
//! and reject a generated config still carrying a placeholder (the KV id before the namespace
//! exists); `d1 migrations apply` runs from the Worker's directory, where its config names the
//! migrations directory.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;

use crate::probe::Provenance;

use super::api::{Op, PushCall, PushRun};
use super::error::{CloudflareError, Exit, Failure, WranglerError};
use crate::deploy::Deployment;

/// The process adapter: wrangler as `provenance` resolves it, run from `project_root`.
pub(crate) struct Wrangler<'a> {
    provenance: &'a Provenance,
    project_root: &'a Path,
    /// The account every call runs against, in place of the run's `CLOUDFLARE_ACCOUNT_ID` (#5575).
    account: Option<String>,
    /// Tests only: run `sh -c <script> sh <argv…>` instead of wrangler, so a test of the
    /// process path (signals, stdin, the tee) needs no stand-in written to disk.
    #[cfg(test)]
    script: Option<String>,
}

/// The test-only `sh -c` behind [`Wrangler::scripted`], in a test module so that
/// `tool_spawn_sites` reads it as the test code it is.
#[cfg(test)]
mod scripting {
    use std::process::Command;

    /// `sh -c <script> sh <argv…>`, so `"$*"` is the call's arguments.
    pub(super) fn command(script: &str, argv: &[String]) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script, "sh"]).args(argv);
        command
    }
}

impl<'a> Wrangler<'a> {
    pub(crate) fn new(provenance: &'a Provenance, project_root: &'a Path) -> Self {
        Wrangler {
            provenance,
            project_root,
            account: None,
            #[cfg(test)]
            script: None,
        }
    }

    /// The adapter over a shell script held in memory: each call runs `sh -c <script> sh` with
    /// the call's arguments, so `"$*"` reads as an on-disk stand-in's did. Unix only, as `sh` is.
    #[cfg(test)]
    pub(crate) fn scripted(script: &str, project_root: &'a Path) -> Self {
        static NONE: Provenance = Provenance::Missing;
        Wrangler {
            provenance: &NONE,
            project_root,
            account: None,
            script: Some(script.to_string()),
        }
    }

    /// The adapter with every call run against `account`.
    pub(crate) fn on_account(mut self, account: &str) -> Self {
        self.account = Some(account.to_string());
        self
    }

    /// The program for `argv`, against [`Wrangler::on_account`]'s account when there is one.
    fn base(&self, op: &Op<'_>, argv: &[String]) -> Result<Command, WranglerError> {
        let mut command = self.program(op, argv)?;
        if let Some(account) = &self.account {
            command.env("CLOUDFLARE_ACCOUNT_ID", account);
        }
        Ok(command)
    }

    /// Wrangler as resolved, or a test's script.
    fn program(&self, op: &Op<'_>, argv: &[String]) -> Result<Command, WranglerError> {
        let (subcommand, rest) = argv
            .split_first()
            .expect("an operation names its subcommand");
        #[cfg(test)]
        if let Some(script) = &self.script {
            return Ok(scripting::command(script, argv));
        }
        let mut command = bynk_driver::tools::wrangler::command(self.provenance, subcommand)
            .ok_or_else(|| WranglerError::missing(op))?;
        command.args(rest);
        Ok(command)
    }

    fn command(&self, op: &Op<'_>, dir: &Path) -> Result<Command, WranglerError> {
        let mut command = self.base(op, &op.argv())?;
        command.current_dir(dir);
        Ok(command)
    }

    /// [`command`](Self::command) run from wherever `bynk` was started.
    fn command_anywhere(&self, op: &Op<'_>) -> Result<Command, WranglerError> {
        self.base(op, &op.argv())
    }

    /// Run `op` from `dir`, capturing both streams: its stdout on success.
    fn run(&self, op: &Op<'_>, dir: &Path, close_stdin: bool) -> Result<String, WranglerError> {
        let mut command = self.command(op, dir)?;
        if close_stdin {
            command.stdin(Stdio::null());
        }
        let output = command
            .output()
            .map_err(|e| WranglerError::new(op, Failure::Start(e)))?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if output.status.success() {
            return Ok(stdout);
        }
        Err(WranglerError::exit(
            op,
            Exit::of(&output.status),
            &stdout,
            &String::from_utf8_lossy(&output.stderr),
        ))
    }

    fn run_from_root(&self, op: Op<'_>) -> Result<String, WranglerError> {
        self.run(&op, self.project_root, false)
    }

    /// Run `command` (spawned for `op`) with `stdin` on its stdin and both streams captured.
    /// `no_pipe` is the text of a stdin that could not be opened.
    fn feed(
        op: &Op<'_>,
        mut command: Command,
        stdin: &str,
        no_pipe: &'static str,
    ) -> Result<(), WranglerError> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| WranglerError::new(op, Failure::Start(e)))?;
        let mut unread: Option<std::io::Error> = None;
        {
            // Taken and dropped inside the block: wrangler reads to EOF, so the pipe must close
            // before `wait_with_output`, or both ends block.
            let mut pipe = child
                .stdin
                .take()
                .ok_or_else(|| WranglerError::new(op, Failure::Pipe(no_pipe)))?;
            // #4103: wrangler may exit without reading stdin (it fails early on auth, config or a
            // bad Worker name), which closes the pipe under the write. That is wrangler's
            // failure to report, not an I/O error of ours: carry on to its exit and streams.
            if let Err(e) = pipe.write_all(stdin.as_bytes()) {
                if e.kind() != std::io::ErrorKind::BrokenPipe {
                    return Err(WranglerError::new(op, Failure::Io(e)));
                }
                unread = Some(e);
            }
        }
        let output = child
            .wait_with_output()
            .map_err(|e| WranglerError::new(op, Failure::Wait(e)))?;
        if output.status.success() {
            // Exited 0 without reading the whole value: it may not have been set.
            return unread.map_or(Ok(()), |e| Err(WranglerError::new(op, Failure::Io(e))));
        }
        Err(WranglerError::exited(
            op,
            &output.status,
            &String::from_utf8_lossy(&output.stdout),
            &String::from_utf8_lossy(&output.stderr),
        ))
    }

    /// Run `command` (spawned for `op`) without letting a signal end `bynk` first, so the caller
    /// can always remove the secrets file it carries (#2055).
    ///
    /// SIGINT and SIGTERM are recorded for as long as wrangler runs ([`crate::stop::defer`]),
    /// then the earlier dispositions are restored. A Ctrl-C has already reached wrangler through
    /// the foreground group, so only a SIGTERM is passed on to it: one sent to `bynk` alone (a
    /// CI step's cancel) would otherwise leave wrangler running and `bynk` waiting on it. The
    /// signal received, if any, is returned with the exit for the caller to act on. SIGKILL
    /// cannot be deferred.
    fn hold_signals(op: &Op<'_>, mut command: Command) -> Result<PushRun, WranglerError> {
        let deferred = crate::stop::defer();
        let mut child = command
            .spawn()
            .map_err(|e| WranglerError::new(op, Failure::Start(e)))?;
        let said = tee_stderr(&mut child);
        #[cfg_attr(not(unix), allow(unused_mut, unused_variables))]
        let mut forwarded = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(e) => return Err(WranglerError::new(op, Failure::Wait(e))),
            }
            #[cfg(unix)]
            if !forwarded && crate::stop::received() == Some(libc::SIGTERM) {
                // SAFETY: signalling our own child, which has not been reaped.
                unsafe {
                    libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
                }
                forwarded = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let signalled = crate::stop::received();
        drop(deferred);
        let said = said.and_then(|t| t.join().ok()).unwrap_or_default();
        Ok(PushRun {
            exit: Exit::of(&status),
            said,
            signalled,
        })
    }
}

/// `wrangler <subcommand>` for the long-running and streamed uses no account operation covers:
/// `bynk dev`'s servers, `bynk tail`, and `bynk dev`'s warm-up (#1957). `None` when wrangler is
/// missing. Their streaming and process-group handling stay with their commands.
pub(crate) fn spawn_command(provenance: &Provenance, subcommand: &str) -> Option<Command> {
    bynk_driver::tools::wrangler::command(provenance, subcommand)
}

/// Copy a child's stderr to ours as it arrives, and keep it, so a watched push shows what
/// wrangler shows and can still be read afterwards. `None` unless the child was spawned with a
/// piped stderr.
pub(crate) fn tee_stderr(child: &mut Child) -> Option<JoinHandle<String>> {
    let stderr = child.stderr.take()?;
    Some(std::thread::spawn(move || {
        let mut kept = String::new();
        let mut out = std::io::stderr();
        let mut reader = BufReader::new(stderr);
        let mut line = Vec::new();
        // Bytes, not `lines()`: a line that is not UTF-8 must not end the copy, which would drop
        // the pipe under wrangler and lose everything after it.
        while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            let _ = out.write_all(&line);
            kept.push_str(&String::from_utf8_lossy(&line));
            line.clear();
        }
        kept
    }))
}

/// The file `WRANGLER_OUTPUT_FILE_PATH` names for one call: created empty and exclusively (so
/// nothing else's file is ever written through), removed when dropped.
struct OutputFile(std::path::PathBuf);

impl OutputFile {
    fn create() -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let path = std::env::temp_dir().join(format!(
            "bynk-wrangler-output-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(OutputFile(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn read(&self) -> std::io::Result<String> {
        std::fs::read_to_string(&self.0)
    }
}

impl Drop for OutputFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Each operation that still runs as a wrangler process; [`super::Account`] routes the trait's
/// methods here.
impl Wrangler<'_> {
    pub(crate) fn d1_migrations_apply(
        &self,
        worker_dir: &Path,
        binding: &str,
        environment: &str,
    ) -> Result<(), WranglerError> {
        let op = Op::D1MigrationsApply {
            binding,
            environment,
        };
        self.run(&op, worker_dir, true).map(drop)
    }

    pub(crate) fn push(&self, call: PushCall<'_>) -> Result<PushRun, WranglerError> {
        let op = Op::Push {
            args: call.args,
            secrets_file: call.secrets_file,
            environment: call.environment,
        };
        let mut command = self.command(&op, call.worker_dir)?;
        if call.tee {
            command.stderr(Stdio::piped());
        }
        if call.secrets_file.is_some() {
            return Self::hold_signals(&op, command);
        }
        let ran = if call.tee {
            command.spawn().and_then(|mut child| {
                let said = tee_stderr(&mut child);
                let status = child.wait()?;
                Ok((status, said.and_then(|t| t.join().ok()).unwrap_or_default()))
            })
        } else {
            command.status().map(|status| (status, String::new()))
        };
        let (status, said) = ran.map_err(|e| WranglerError::new(&op, Failure::Start(e)))?;
        Ok(PushRun {
            exit: Exit::of(&status),
            said,
            signalled: None,
        })
    }

    pub(crate) fn triggers_deploy(
        &self,
        worker_dir: &Path,
        environment: &str,
    ) -> Result<(), WranglerError> {
        let op = Op::TriggersDeploy { environment };
        let status = self
            .command(&op, worker_dir)?
            .status()
            .map_err(|e| WranglerError::new(&op, Failure::Start(e)))?;
        if status.success() {
            Ok(())
        } else {
            Err(WranglerError::exited(&op, &status, "", ""))
        }
    }

    pub(crate) fn whoami(&self) -> Result<(), WranglerError> {
        // Wherever bynk runs: `whoami` reads no config.
        let op = Op::Whoami;
        let status = self
            .command_anywhere(&op)?
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| WranglerError::new(&op, Failure::Start(e)))?;
        if status.success() {
            Ok(())
        } else {
            Err(WranglerError::exited(&op, &status, "", ""))
        }
    }

    pub(crate) fn worker_deployments(&self, name: &str) -> Result<(), WranglerError> {
        self.run_from_root(Op::WorkerDeployments { name }).map(drop)
    }

    pub(crate) fn rollback(&self, script: &str, version: &str) -> Result<(), WranglerError> {
        self.run_from_root(Op::Rollback { script, version })
            .map(drop)
    }

    /// `versions upload`, with `WRANGLER_OUTPUT_FILE_PATH` pointing at a file only this call
    /// uses: the version it made is read from there, and the file is removed either way. Stdin is
    /// closed so wrangler never waits on a prompt.
    #[allow(dead_code)] // no caller until slice 4
    pub(crate) fn versions_upload(
        &self,
        worker_dir: &Path,
        args: &[String],
        environment: &str,
    ) -> Result<String, CloudflareError> {
        let op = Op::VersionsUpload { args, environment };
        let output = OutputFile::create().map_err(|e| WranglerError::new(&op, Failure::Io(e)))?;
        let mut command = self.command(&op, worker_dir)?;
        command
            .env("WRANGLER_OUTPUT_FILE_PATH", output.path())
            .stdin(Stdio::null());
        let ran = command
            .output()
            .map_err(|e| WranglerError::new(&op, Failure::Start(e)))?;
        if !ran.status.success() {
            return Err(WranglerError::exit(
                &op,
                Exit::of(&ran.status),
                &String::from_utf8_lossy(&ran.stdout),
                &String::from_utf8_lossy(&ran.stderr),
            )
            .into());
        }
        let written = output
            .read()
            .map_err(|e| WranglerError::new(&op, Failure::Io(e)))?;
        super::versions::upload_version_id(&written)
    }

    #[allow(dead_code)] // no caller until slice 4
    pub(crate) fn versions_deploy(
        &self,
        script: &str,
        versions: &[(&str, u32)],
        message: &str,
    ) -> Result<(), WranglerError> {
        self.run_from_root(Op::VersionsDeploy {
            script,
            versions,
            message,
        })
        .map(drop)
    }

    #[allow(dead_code)] // no caller until slice 4
    pub(crate) fn deployments_status(&self, script: &str) -> Result<Deployment, CloudflareError> {
        let printed = self.run_from_root(Op::DeploymentsStatus { script })?;
        super::versions::deployment_status(&printed)
    }

    pub(crate) fn secret_list(
        &self,
        worker_dir: &Path,
        environment: &str,
    ) -> Result<String, WranglerError> {
        // In the Worker's directory: `secret list` reads the Worker's name from the config
        // beside it, and any KV id is materialised by now.
        self.run(&Op::SecretList { environment }, worker_dir, false)
    }

    pub(crate) fn secret_put(
        &self,
        worker_dir: &Path,
        name: &str,
        value: &str,
        environment: &str,
    ) -> Result<(), WranglerError> {
        let op = Op::SecretPut { name, environment };
        let command = self.command(&op, worker_dir)?;
        // No trailing newline: wrangler trims trailing whitespace from what it reads, so one
        // would be dropped anyway.
        Self::feed(
            &op,
            command,
            value,
            "could not open a pipe for the secret value",
        )
    }

    pub(crate) fn named_secret(
        &self,
        dir: &Path,
        verb: &str,
        script: &str,
        name: &str,
        stdin: &str,
    ) -> Result<(), WranglerError> {
        let op = Op::NamedSecret { verb, script, name };
        let command = self.command(&op, dir)?;
        std::fs::create_dir_all(dir).map_err(|e| WranglerError::new(&op, Failure::Io(e)))?;
        Self::feed(&op, command, stdin, "could not open wrangler's stdin")
    }

    pub(crate) fn d1_migrations_apply_local(
        &self,
        worker_dir: &Path,
        binding: &str,
        persist: &[String],
    ) -> Result<(), WranglerError> {
        let op = Op::D1MigrationsApplyLocal { binding, persist };
        self.run(&op, worker_dir, true).map(drop)
    }

    pub(crate) fn secrets_store_list_local(
        &self,
        worker_dir: &Path,
        store: &str,
        persist: &[String],
    ) -> Result<String, WranglerError> {
        let op = Op::SecretsStoreListLocal { store, persist };
        self.run(&op, worker_dir, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #5575: a call goes to the account the adapter is on, whatever the run's own
    /// `CLOUDFLARE_ACCOUNT_ID` says.
    #[cfg(unix)]
    #[test]
    fn a_call_runs_against_the_account_it_is_given() {
        let dir = std::env::temp_dir();
        let says = "echo \"$CLOUDFLARE_ACCOUNT_ID\" >&2; exit 1";
        let err = Wrangler::scripted(says, &dir)
            .on_account("ppp")
            .named_secret(&dir, "put", "shop-production", "K", "v")
            .unwrap_err();
        assert_eq!(err.said(), "ppp");
    }

    /// The tee copies stderr through and keeps it, through a line that is not UTF-8, with the
    /// kept text readable afterwards. Unix: it runs `sh`.
    #[cfg(unix)]
    #[test]
    fn the_tee_keeps_everything_wrangler_says_even_past_invalid_utf8() {
        let mut child = Command::new("sh")
            .args([
                "-c",
                "printf 'first\\n\\377\\n' >&2; echo '[code: 10007]' >&2; exit 1",
            ])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let said = tee_stderr(&mut child).unwrap();
        let status = child.wait().unwrap();
        let said = said.join().unwrap();
        assert!(!status.success());
        assert!(said.starts_with("first\n"), "{said:?}");
        assert!(said.contains("[code: 10007]"), "{said:?}");
    }

    /// A scratch directory and the log a scripted adapter's calls append to.
    #[cfg(unix)]
    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bynk-adapter-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Each call runs where it always ran: the resource calls from the project root, the
    /// Worker's calls from its directory. Unix: it runs `sh`.
    #[cfg(unix)]
    #[test]
    fn each_call_runs_from_its_directory_with_its_arguments() {
        let root = scratch("cwd");
        let worker = root.join("workers/api");
        std::fs::create_dir_all(&worker).unwrap();
        let log = root.join("calls.log");
        let script = format!("echo \"$PWD $*\" >> '{}'", log.display());
        let api = Wrangler::scripted(&script, &root);
        api.worker_deployments("jobs").unwrap();
        api.secret_list(&worker, "staging").unwrap();
        api.d1_migrations_apply(&worker, "DB", "default").unwrap();
        let calls = std::fs::read_to_string(&log).unwrap();
        let root_at = std::fs::canonicalize(&root).unwrap();
        let worker_at = std::fs::canonicalize(&worker).unwrap();
        assert_eq!(
            calls,
            format!(
                "{} deployments list --name jobs --json\n{} secret list --format json --env staging\n{} d1 migrations apply DB --remote\n",
                root_at.display(),
                worker_at.display(),
                worker_at.display()
            )
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `d1 migrations apply` runs with stdin closed, so wrangler takes its "yes" fallback; a
    /// secret's value goes on stdin and never in argv (ADR 0195 D1). Unix: it runs `sh`.
    #[cfg(unix)]
    #[test]
    fn stdin_is_closed_for_migrations_and_carries_a_secrets_value() {
        let root = scratch("stdin");
        let log = root.join("calls.log");
        let script = format!(
            "if read -r line; then echo \"$* stdin:$line\"; else echo \"$* stdin:closed\"; fi >> '{}'",
            log.display()
        );
        let api = Wrangler::scripted(&script, &root);
        api.d1_migrations_apply(&root, "DB", "default").unwrap();
        api.secret_put(&root, "TOKEN", "s3cret\n", "default")
            .unwrap();
        api.named_secret(&root.join("sweep"), "put", "shop-api", "K", "k3y\n")
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "d1 migrations apply DB --remote stdin:closed\n\
             secret put TOKEN stdin:s3cret\n\
             secret put K --name shop-api stdin:k3y\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #4103: a wrangler that exits without reading stdin is reported as wrangler's own failure,
    /// not as the broken pipe under the write. The value is larger than any pipe buffer, so the
    /// write cannot finish before wrangler exits, whatever the timing. Unix: it runs `sh`.
    #[cfg(unix)]
    #[test]
    fn a_wrangler_that_never_reads_stdin_reports_its_own_failure() {
        let root = scratch("unread");
        let big = "x".repeat(1 << 20);
        let failing = Wrangler::scripted("echo 'it went wrong on stderr' >&2; exit 1", &root);
        let put = failing.secret_put(&root, "TOKEN", &big, "default");
        assert_eq!(put.unwrap_err().said(), "it went wrong on stderr");
        let named = failing.named_secret(&root.join("sweep"), "put", "shop-api", "K", &big);
        assert_eq!(named.unwrap_err().said(), "it went wrong on stderr");
        let silent = Wrangler::scripted("exit 3", &root)
            .secret_put(&root, "TOKEN", &big, "default")
            .unwrap_err();
        assert_eq!(silent.said(), "wrangler exited 3");
        // Exiting 0 without reading the value may mean it was not set: still an error.
        let unread = Wrangler::scripted("exit 0", &root)
            .secret_put(&root, "TOKEN", &big, "default")
            .unwrap_err();
        assert!(unread.said().contains("Broken pipe"), "{}", unread.said());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The four renderings of a failed call, from one real failed process. Unix: it runs `sh`.
    #[cfg(unix)]
    #[test]
    fn a_failed_call_renders_as_each_caller_always_rendered_it() {
        let root = scratch("render");
        let api = Wrangler::scripted("echo ' out '; echo ' err ' >&2; exit 2", &root);
        let e = api.rollback("s", "v").unwrap_err();
        assert_eq!(e.said(), "err\nout");
        assert_eq!(e.stderr_only(), "err");
        assert_eq!(e.said_or("silent"), "err\nout");
        assert_eq!(e.stderr_else_stdout(), "err");
        let quiet = Wrangler::scripted("exit 4", &root)
            .rollback("s", "v")
            .unwrap_err();
        assert_eq!(quiet.said(), "wrangler exited 4");
        assert_eq!(
            quiet.said_or("wrangler secret put failed"),
            "wrangler secret put failed"
        );
        let only_out = Wrangler::scripted("echo ' out '; exit 1", &root)
            .rollback("s", "v")
            .unwrap_err();
        assert_eq!(only_out.stderr_else_stdout(), "out");
        assert_eq!(only_out.stderr_only(), "");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A wrangler that cannot be started is its own failure, with the OS's text.
    #[test]
    fn a_wrangler_that_cannot_start_says_why() {
        let absent = Provenance::Path(std::env::temp_dir().join("bynk-no-such-wrangler"));
        let e = Wrangler::new(&absent, Path::new(".")).whoami().unwrap_err();
        assert!(matches!(e.failure(), Failure::Start(_)), "{e:?}");
        assert!(!e.to_string().is_empty());
    }

    #[test]
    fn a_missing_wrangler_is_an_error_before_anything_runs() {
        let missing = Provenance::Missing;
        let api = Wrangler::new(&missing, Path::new("."));
        assert_eq!(api.whoami().unwrap_err().to_string(), "wrangler not found");
        assert_eq!(
            api.worker_deployments("q").unwrap_err().to_string(),
            "wrangler not found"
        );
    }

    /// `versions upload` hands wrangler an output file, reads the version from it, and runs from
    /// the Worker's directory; the other two run from the root. Unix: it runs `sh`.
    #[cfg(unix)]
    #[test]
    fn versions_calls_run_where_they_should_and_read_their_answers() {
        let root = scratch("versions");
        let worker = root.join("workers/api");
        std::fs::create_dir_all(&worker).unwrap();
        let log = root.join("calls.log");
        let script = format!(
            r#"echo "$PWD $*" >> '{log}'
case "$1 $2" in
  "versions upload") printf '%s\n' '{{"type":"wrangler-session"}}' '{{"type":"version-upload","version_id":"4e7a"}}' >> "$WRANGLER_OUTPUT_FILE_PATH" ;;
  "deployments status") echo '{{"id":"d","created_on":"t","versions":[{{"version_id":"4e7a","percentage":100}}]}}' ;;
esac"#,
            log = log.display()
        );
        let api = Wrangler::scripted(&script, &root);
        let args = ["--tag".to_string(), "bynk-b1".to_string()];
        assert_eq!(
            api.versions_upload(&worker, &args, "default").unwrap(),
            "4e7a"
        );
        api.versions_deploy("api", &[("9b1c", 90), ("4e7a", 10)], "bynk split")
            .unwrap();
        let live = api.deployments_status("api").unwrap();
        assert_eq!(live.versions, vec![("4e7a".to_string(), 100)]);
        let root_at = std::fs::canonicalize(&root).unwrap();
        let worker_at = std::fs::canonicalize(&worker).unwrap();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            format!(
                "{} versions upload --tag bynk-b1\n{} versions deploy 9b1c@90% 4e7a@10% --name api --message bynk split -y\n{} deployments status --name api --json\n",
                worker_at.display(),
                root_at.display(),
                root_at.display()
            )
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A clean exit is not enough: an output file with no readable version, or a status that is
    /// not a deployment, is an error. A failed exit (bad percentage: exit 1) is wrangler's error.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_answer_or_a_failed_exit_is_an_error() {
        let root = scratch("versions-bad");
        let silent = Wrangler::scripted("exit 0", &root);
        assert!(silent.versions_upload(&root, &[], "default").is_err());
        let junk = Wrangler::scripted(
            "echo 'garbage' >> \"$WRANGLER_OUTPUT_FILE_PATH\"; echo '{}'",
            &root,
        );
        assert!(junk.versions_upload(&root, &[], "default").is_err());
        assert!(junk.deployments_status("api").is_err());
        let failing = Wrangler::scripted("echo 'add up to 90%' >&2; exit 1", &root);
        let e = failing
            .versions_deploy("api", &[("a", 90)], "m")
            .unwrap_err();
        assert!(e.said().contains("add up to 90%"));
        let e = failing.versions_upload(&root, &[], "default").unwrap_err();
        assert!(e.to_string().contains("add up to 90%"), "{e}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
