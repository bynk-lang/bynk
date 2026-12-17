//! The one wrangler package spec the workerd smokes provision, shared so CI's
//! pre-warm step and the tests cannot name different ones.
//!
//! Each workerd smoke runs `npx -y <spec> dev`, and they do it concurrently:
//! `events_boundary_workerd.rs`'s two tests run on two threads under
//! `cargo test`, and nextest runs every test as its own process in one pool. Concurrent `npx -y <spec>` invocations all resolve to the SAME
//! `~/.npm/_npx/<hash>` directory — the hash is of the package spec, not the
//! argv — and npm does not lock it. On a cold cache they race: the v0.245.0
//! release run had npm tear down its own half-extracted tree (`ENOTEMPTY` on
//! rmdir, then a fan of `TAR_ENTRY_ERROR ENOENT`), so no wrangler ever served
//! and both boundary tests burned the full 180s boot window before failing
//! under `BYNK_REQUIRE_WORKERD`.
//!
//! The fix is a CI step that provisions the spec once, serially, before the
//! suite runs — after which every test finds a complete cache and installs
//! nothing. That only works while the step names the spec the tests actually
//! run, which is what `wrangler_prewarm.rs` guards: a bump to the pin that
//! forgets the workflows would silently restore the race, visible only as an
//! intermittent red.
//!
//! Off CI, or on a job without that step, [`npx`] does the same once per
//! machine: it provisions the spec under a cross-process lock before it builds
//! the command (`support/wrangler_warm.rs`, 1D.3d). Every smoke spawns its
//! wrangler through it.

/// Free localhost ports that are never handed out twice in a process (#3526).
#[path = "../support/ports.rs"]
pub mod ports;

/// The one cold-cache provisioning per machine (1D.3d).
#[path = "../support/wrangler_warm.rs"]
pub mod warm;

/// The `npx` package spec every workerd smoke provisions: the toolchain's exact pin.
pub const SPEC: &str = warm::SPEC;

/// `npx -y <SPEC>`, ready for its subcommand, once the spec is provisioned
/// for this machine ([`warm::warm`]). Routed through `cmd /C` on Windows so
/// npm's `npx.cmd` shim resolves: Rust refuses to run a batch script directly
/// there (the BatBadBut hardening).
#[allow(dead_code)]
pub fn npx() -> std::process::Command {
    warm::warm();
    npx_command()
}

/// [`npx`] without the provisioning: the command itself. #4456: it carries
/// `WRANGLER_SEND_METRICS=false`, so no Wrangler a test starts sends telemetry.
#[allow(dead_code)]
pub fn npx_command() -> std::process::Command {
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "npx"]);
        c
    } else {
        std::process::Command::new("npx")
    };
    // #4578: miniflare fetches `Request.cf` from Cloudflare at start-up, through whatever proxy the
    // machine has, and wrangler logs `Ready` only after it answers or times out; behind a sandbox
    // proxy that fetch was cancelled and wrangler never became ready. No test reads `Request.cf`,
    // so it is told not to fetch and uses its placeholder.
    c.args(["-y", SPEC])
        .env(warm::TELEMETRY_OFF.0, warm::TELEMETRY_OFF.1)
        .env("CLOUDFLARE_CF_FETCH_ENABLED", "false");
    c
}

/// How long a smoke gives `wrangler dev` to start serving its Worker: the
/// cold-cache provisioning, then the start-up, on a machine that may be loaded
/// well past its core count (#4479).
#[allow(dead_code)]
pub const BOOT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(180);

/// The line `wrangler dev` logs once its Worker is serving on `port`, as Linux and macOS print it.
#[allow(dead_code)]
pub fn ready_line(port: u16) -> String {
    format!("Ready on http://localhost:{port}")
}

/// Whether `log` holds the line `wrangler dev` logs once its Worker is serving on `port`.
///
/// The line names the address wrangler bound, and that differs by OS: `localhost` on Linux and
/// macOS, `127.0.0.1` on Windows (#4579). Matching only the `localhost` form meant a Windows
/// boot never passed the gate. Every workerd test there waited out the whole
/// [`BOOT_DEADLINE`] and then skipped, which more than doubled the Windows job. So any of
/// wrangler's local host forms is accepted, and the port must be the whole number that follows,
/// so `:1870` does not match a line for `:18700`.
#[allow(dead_code)]
pub fn logged_ready(log: &str, port: u16) -> bool {
    const HOSTS: [&str; 3] = ["localhost:", "127.0.0.1:", "[::1]:"];
    log.lines().any(|line| {
        let Some(at) = line.find("Ready on http://") else {
            return false;
        };
        let rest = &line[at + "Ready on http://".len()..];
        HOSTS.iter().any(|host| {
            rest.strip_prefix(host).is_some_and(|after| {
                let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
                digits.parse::<u16>().is_ok_and(|p| p == port)
            })
        })
    })
}

/// Wait until `wrangler dev`, logging to `log_path`, is serving its Worker on `port`:
/// it has logged its `Ready on` line for that port (any of wrangler's host forms,
/// [`logged_ready`]) **and** `probe` (a request the Worker answers, with whatever status its
/// boot route gives) succeeds, within [`BOOT_DEADLINE`]. The log line
/// is the gate, and it names the port, because the port answering is not the Worker answering:
/// under load a probe that accepts any HTTP reply took another server's `403 Forbidden` for the
/// Worker (#4479). The error says which of the two waits expired.
#[allow(dead_code)]
pub fn wait_until_ready(
    log_path: &std::path::Path,
    port: u16,
    probe: &dyn Fn() -> bool,
) -> Result<(), String> {
    wait_until_ready_or_exit(log_path, port, probe, &mut || None)
}

/// [`wait_until_ready`] for a smoke that can tell its wrangler has already exited (#4174): a
/// wrangler that is gone will never serve, so `exited` (`Some(how)` once it has) ends the wait at
/// once with that in the error, not after the whole boot deadline.
#[allow(dead_code)]
pub fn wait_until_ready_or_exit(
    log_path: &std::path::Path,
    port: u16,
    probe: &dyn Fn() -> bool,
    exited: &mut dyn FnMut() -> Option<String>,
) -> Result<(), String> {
    // The boot slot taken at spawn is held for this wait and given back when it ends.
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            boot_finished();
        }
    }
    let _done = Done;
    let ready = ready_line(port);
    let deadline = std::time::Instant::now() + BOOT_DEADLINE;
    let mut logged_ready = false;
    loop {
        if !logged_ready {
            logged_ready =
                std::fs::read_to_string(log_path).is_ok_and(|log| self::logged_ready(&log, port));
        }
        if logged_ready && probe() {
            return Ok(());
        }
        if let Some(how) = exited() {
            return Err(format!("wrangler exited ({how}) before serving"));
        }
        if std::time::Instant::now() > deadline {
            return Err(if logged_ready {
                format!(
                    "wrangler logged `{ready}` but its Worker did not answer the boot \
                     probe within the {BOOT_DEADLINE:?} boot deadline"
                )
            } else {
                format!(
                    "wrangler had not logged `{ready}` (or its `127.0.0.1` or `[::1]` form) \
                     within the {BOOT_DEADLINE:?} boot deadline"
                )
            });
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// [`wait_until_ready`] for a smoke that boots several Workers: each of `others` (a log and the
/// port its Worker serves) must have logged its own Ready line, then the `entry` Worker must have
/// logged its and answer `probe`. The probe is a request that reaches the others through a Service
/// Binding, so it also waits out the binding connecting; `others` are gated first because the
/// entry's probe needs them up. The error names the Worker that did not come up.
#[allow(dead_code)]
pub fn wait_until_all_ready(
    others: &[(&std::path::Path, u16)],
    entry: (&std::path::Path, u16),
    probe: &dyn Fn() -> bool,
) -> Result<(), String> {
    for (log_path, port) in others {
        wait_until_ready(log_path, *port, &|| true)?;
    }
    wait_until_ready(entry.0, entry.1, probe)
}

/// What `wrangler dev` last reported about its Worker's connection to the Tail consumer
/// `consumer`: `Some(true)` for `[connected]`, `Some(false)` for `[not connected]`, `None` when
/// the log has not named it. The report is the list under `Your Worker is sending Tail events to
/// the following Workers:`, printed at start-up (`[not connected]`) and again, after
/// `Connection status updated`, once the dev registry has resolved the consumer (#5478). The last
/// report wins, so a consumer that drops out again reads as not connected; lines of the service
/// binding list, which look alike, are not read.
#[allow(dead_code)]
pub fn tail_consumer_status(log: &str, consumer: &str) -> Option<bool> {
    let mut in_tail_list = false;
    let mut last = None;
    for line in log.lines() {
        let line = line.trim();
        if line.contains("sending Tail events to the following Workers") {
            in_tail_list = true;
            continue;
        }
        if !in_tail_list {
            continue;
        }
        let Some(entry) = line.strip_prefix("- ") else {
            // The list ends at the first line that is not an entry.
            in_tail_list = false;
            continue;
        };
        if let Some(name) = entry.strip_suffix(" [not connected]") {
            if name.trim() == consumer {
                last = Some(false);
            }
        } else if let Some(name) = entry.strip_suffix(" [connected]")
            && name.trim() == consumer
        {
            last = Some(true);
        }
    }
    last
}

/// Wait until the producer's `wrangler dev` (logging to `producer_log`) reports its Tail consumer
/// `consumer` as `[connected]` (#5478), within [`BOOT_DEADLINE`].
///
/// The link from a producer to its Tail consumer is made through the dev registry after the
/// producer logs `Ready`: it starts `[not connected]` and converges. A request the producer serves
/// while it is not connected has its trace dropped. Nothing buffers it for later, so waiting for
/// the event does not help. A test that asserts on the events of its own requests must make them
/// after this. (A Service Binding smoke needs no such wait: its probe goes through the binding, so
/// an answer already proves the connection. A Tail link is invisible to a probe.) The error
/// carries both logs.
#[allow(dead_code)]
pub fn wait_until_tail_connected(
    producer_log: &std::path::Path,
    consumer: &str,
    consumer_log: &std::path::Path,
) -> Result<(), String> {
    let deadline = std::time::Instant::now() + BOOT_DEADLINE;
    loop {
        let log = std::fs::read_to_string(producer_log).unwrap_or_default();
        if tail_consumer_status(&log, consumer) == Some(true) {
            return Ok(());
        }
        if std::time::Instant::now() > deadline {
            let consumer_text = std::fs::read_to_string(consumer_log).unwrap_or_default();
            return Err(format!(
                "the producer did not report its Tail consumer `{consumer}` as [connected] \
                 within the {BOOT_DEADLINE:?} boot deadline\n--- producer log ---\n{log}\n\
                 --- consumer log ---\n{consumer_text}"
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// Who has `port` bound right now, for the message of an `Address already in use` (Linux only;
/// empty elsewhere): each listening or connected socket on the port, with the process that holds it
/// and its command line. A port from the shared allocator that wrangler then cannot bind is held by
/// something that did not go through the allocator, and this names it while it is still held.
#[allow(dead_code)]
pub fn port_holders(port: u16) -> String {
    use std::fmt::Write;
    let mut sockets = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = std::fs::read_to_string(table) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            let local_port = cols
                .get(1)
                .and_then(|a| a.rsplit(':').next())
                .and_then(|p| u16::from_str_radix(p, 16).ok());
            let remote_port = cols
                .get(2)
                .and_then(|a| a.rsplit(':').next())
                .and_then(|p| u16::from_str_radix(p, 16).ok());
            if local_port == Some(port) || remote_port == Some(port) {
                sockets.push(format!(
                    "{table} local {} remote {} state {} inode {}",
                    cols[1], cols[2], cols[3], cols[9]
                ));
            }
        }
    }
    let mut out = String::new();
    for socket in &sockets {
        let inode = socket.rsplit(' ').next().unwrap_or_default();
        let target = format!("socket:[{inode}]");
        let mut owners = Vec::new();
        for proc in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let name = proc.file_name().to_string_lossy().to_string();
            if !name.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let held = std::fs::read_dir(proc.path().join("fd"))
                .into_iter()
                .flatten()
                .flatten()
                .any(|fd| {
                    std::fs::read_link(fd.path()).is_ok_and(|l| l.to_string_lossy() == target)
                });
            if held {
                let cmd = std::fs::read(proc.path().join("cmdline")).unwrap_or_default();
                let cmd = String::from_utf8_lossy(&cmd).replace('\0', " ");
                owners.push(format!("pid {name}: {}", cmd.trim()));
            }
        }
        let _ = writeln!(out, "{socket} held by {owners:?}");
    }
    out
}

/// I2 (#1971): the `--var`s a workerd smoke passes `wrangler dev` so its
/// Worker holds the local key `bynk dev` gives it for each `(caller, callee)`
/// edge in `edges`, on both ends. A Worker holding a key for an edge it is not
/// on is harmless, so one list can serve every Worker of a test.
#[allow(dead_code)]
pub fn local_edge_vars(edges: &[(&str, &str)]) -> Vec<String> {
    let mut vars = Vec::new();
    for (caller, callee) in edges {
        for key in [
            bynk_check::wire_format::edge_key_from(caller),
            bynk_check::wire_format::edge_key_to(callee),
        ] {
            let key = key.expect("a test context's name is an edge name");
            vars.push("--var".to_string());
            vars.push(format!("{key}:{}", bynk_emit::LOCAL_CALL_KEY));
        }
    }
    vars
}

/// I2 (#1971): the headers `caller` signs a `POST` to `path` on `callee` with,
/// under the local key, computed by Node's `crypto` from the published signing
/// input (the smokes already need Node to run wrangler).
#[allow(dead_code)]
pub fn local_signed_headers(
    caller: &str,
    callee: &str,
    path: &str,
    body: &str,
) -> Vec<(String, String)> {
    use bynk_check::wire_format as wf;
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after 1970")
        .as_secs()
        .to_string();
    let script = r#"const c = require("node:crypto");
const [key, input, body] = process.argv.slice(1);
const digest = c.createHash("sha256").update(body, "utf8").digest("hex");
process.stdout.write(c.createHmac("sha256", key).update(input + digest, "utf8").digest("hex"));"#;
    // Everything but the body digest, which the script appends.
    let input = wf::signing_input(caller, callee, "POST", path, "", "1", &timestamp, "");
    let out = std::process::Command::new("node")
        .args(["-e", script, bynk_emit::LOCAL_CALL_KEY, &input, body])
        .output()
        .expect("node runs");
    assert!(out.status.success(), "node could not sign: {out:?}");
    vec![
        (wf::CALLER_HEADER.to_string(), caller.to_string()),
        (wf::TIMESTAMP_HEADER.to_string(), timestamp),
        (
            wf::SIGNATURE_HEADER.to_string(),
            String::from_utf8(out.stdout).expect("hex"),
        ),
    ]
}

/// The dev registry a test gave its wranglers ([`Wrangler::spawn`]), each
/// entry with the address it publishes, for a failure message: it names which
/// process a Service Binding was reaching.
#[allow(dead_code)]
pub fn registry_listing(registry: &std::path::Path) -> String {
    let Ok(entries) = std::fs::read_dir(registry) else {
        return format!("<no dev registry at {registry:?}>");
    };
    let mut listing: Vec<String> = entries
        .flatten()
        .map(|e| {
            let text = std::fs::read_to_string(e.path()).unwrap_or_default();
            format!("{}: {}", e.file_name().to_string_lossy(), text.trim())
        })
        .collect();
    listing.sort();
    listing.join("\n")
}

// ---- #4578: a limit on how many wranglers boot at once ----

/// The default for how many wranglers may be booting at once: one and a half per core, rounded
/// up, and at least two. A `wrangler dev` boot is minutes of CPU on a loaded machine, so with
/// more tests than cores they slow each other past [`BOOT_DEADLINE`] and fail with "had not
/// logged Ready". Measured on 4 cores with the `workerd` group at 48 threads and 8 CPU burners:
/// uncapped 39 to 44 failures in 200 per run, a cap of 4, 6 or 8 none; at 12 threads without
/// burners a cap of 6 costs nothing measurable.
#[allow(dead_code)]
fn default_boots(cores: usize) -> usize {
    (cores * 3).div_ceil(2).max(2)
}

/// The limit named by `BYNK_TEST_WRANGLER_BOOTS` (`off` or `0` for none, else a count), or the
/// default for `cores` when it is not set or not a number.
#[allow(dead_code)]
fn boots_from(env: Option<&str>, cores: usize) -> usize {
    match env {
        Some("off") => 0,
        Some(n) => n.parse().unwrap_or_else(|_| default_boots(cores)),
        None => default_boots(cores),
    }
}

/// How many wranglers may be booting at once, across every test process on the machine.
#[allow(dead_code)]
pub fn boot_limit() -> usize {
    boots_from(
        std::env::var("BYNK_TEST_WRANGLER_BOOTS").ok().as_deref(),
        std::thread::available_parallelism().map_or(2, |n| n.get()),
    )
}

/// One of a set of boot slots, held until dropped: an exclusive lock on `slot-<k>` in the set's
/// directory. A lock is released by the kernel when its holder exits, so a test process that is
/// killed leaves no slot taken.
#[allow(dead_code)]
struct BootSlot(#[allow(dead_code)] std::fs::File);

/// `limit` boot slots in `dir` (`0`: no limit).
///
/// A slot is released when its [`BootSlot`] drops, but a lock belongs to the open file, not to
/// the descriptor: another thread of this process that is part-way through a `fork` + `exec`
/// holds a copy of the descriptor until the `exec`, so a drop can free the slot a few
/// milliseconds late on a loaded machine (many tests spawn wranglers at once). Nothing depends
/// on it being sooner (a waiter polls), and the tests below wait for a slot to be free.
#[allow(dead_code)]
struct Slots {
    dir: std::path::PathBuf,
    limit: usize,
}

/// How a pass over the slots ended.
#[allow(dead_code)]
enum Pass {
    Taken(BootSlot),
    /// Every slot is held by someone else.
    Busy,
    /// No slot file could be opened and locked at all (an unwritable or full temp directory, a
    /// directory another user made, a file system without locks), with the first reason.
    Unusable(String),
}

/// How long a boot waits for a slot before it says so, once.
#[allow(dead_code)]
const QUEUE_NOTICE: std::time::Duration = std::time::Duration::from_secs(60);

#[allow(dead_code)]
impl Slots {
    /// The machine's: one directory in the temp directory for this user, shared by every test
    /// process of theirs.
    fn machine() -> Self {
        let user: String = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .collect();
        Slots {
            dir: std::env::temp_dir().join(format!("bynk-test-boot-slots-{user}")),
            limit: boot_limit(),
        }
    }

    /// One pass over the slots.
    fn pass(&self) -> Pass {
        let mut why: Option<String> = std::fs::create_dir_all(&self.dir)
            .err()
            .map(|e| format!("{}: {e}", self.dir.display()));
        let mut busy = false;
        for k in 0..self.limit {
            let path = self.dir.join(format!("slot-{k}"));
            let file = match std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)
            {
                Ok(file) => file,
                Err(e) => {
                    why.get_or_insert(format!("{}: {e}", path.display()));
                    continue;
                }
            };
            match file.try_lock() {
                Ok(()) => return Pass::Taken(BootSlot(file)),
                Err(std::fs::TryLockError::WouldBlock) => busy = true,
                Err(std::fs::TryLockError::Error(e)) => {
                    why.get_or_insert(format!("{}: {e}", path.display()));
                }
            }
        }
        if busy {
            Pass::Busy
        } else {
            Pass::Unusable(why.unwrap_or_else(|| "no slot".into()))
        }
    }

    /// A free slot, if one is free right now.
    fn try_take(&self) -> Option<BootSlot> {
        match self.pass() {
            Pass::Taken(slot) => Some(slot),
            _ => None,
        }
    }

    /// Wait for a free slot, polling. `None` when there is no limit, and when the slots cannot be
    /// used at all: the limit is an optimisation, not a gate, so a boot then goes ahead without
    /// one, and says so. A boot that has queued for [`QUEUE_NOTICE`] says so too, once, so a run
    /// that a timeout then kills can be told from one whose boots were slow.
    fn take(&self) -> Option<BootSlot> {
        if self.limit == 0 {
            return None;
        }
        let started = std::time::Instant::now();
        let mut said = false;
        loop {
            match self.pass() {
                Pass::Taken(slot) => return Some(slot),
                Pass::Unusable(why) => {
                    eprintln!(
                        "bynk tests: no wrangler boot limit, the slots cannot be used ({why})"
                    );
                    return None;
                }
                Pass::Busy => {}
            }
            if !said && started.elapsed() > QUEUE_NOTICE {
                said = true;
                eprintln!(
                    "bynk tests: a wrangler boot has waited {QUEUE_NOTICE:?} for one of {} boot \
                     slots in {} (BYNK_TEST_WRANGLER_BOOTS sets the number, `off` removes the limit)",
                    self.limit,
                    self.dir.display()
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// The slot a thread holds, and how many of its wranglers have been spawned and not yet waited
/// for. A thread holds at most one slot however many wranglers its test boots, so a test that
/// boots two Workers never waits for a second slot while holding the first.
///
/// The pairing assumed is the harness's own: each [`Wrangler::spawn`] is followed, on the same
/// thread, by one `wait_until_ready*` for the Worker it started (`wait_until_all_ready` is one
/// wait per Worker). Two mismatches are safe and only weaken the limit: a spawn that starts
/// several Workers (`bynk dev`) and is then waited for Worker by Worker gives the slot back after
/// the first wait, so the rest boot unlimited; a spawn with no wait keeps its slot until the
/// thread ends. A process that is not booting a wrangler (a test of the stopping code) starts
/// with [`Wrangler::spawn_unslotted`] and takes none.
#[derive(Default)]
#[allow(dead_code)]
struct Held {
    slot: Option<BootSlot>,
    booting: usize,
}

#[allow(dead_code)]
impl Held {
    /// A wrangler is about to boot: take a slot from `slots` if none is held.
    fn started(&mut self, slots: &Slots) {
        if self.slot.is_none() {
            self.slot = slots.take();
        }
        self.booting += 1;
    }

    /// A wrangler's boot wait is over (ready, failed or exited): when it was the last one, give
    /// the slot back.
    fn finished(&mut self) {
        self.booting = self.booting.saturating_sub(1);
        if self.booting == 0 {
            self.slot = None;
        }
    }
}

thread_local! {
    static HELD: std::cell::RefCell<Held> = std::cell::RefCell::new(Held::default());
}

/// A wrangler is about to boot on this thread.
#[allow(dead_code)]
fn boot_started() {
    HELD.with(|h| h.borrow_mut().started(&Slots::machine()));
}

/// A wrangler's boot wait on this thread is over.
#[allow(dead_code)]
fn boot_finished() {
    HELD.with(|h| h.borrow_mut().finished());
}

/// A spawned `npx -y wrangler@4 dev`, stopped together with **every process
/// under it** when it drops (#1686).
///
/// Signalling the child alone is not enough, whichever signal is used. The
/// child is `npx`, and the server is four processes further down: `npx` runs
/// `sh -c wrangler`, which runs wrangler's `node` launcher, which runs
/// wrangler's CLI, which runs two `workerd serve`s. Neither SIGKILL
/// (`Child::kill`) nor SIGTERM sent to `npx` reaches them. Both were tried, one
/// per smoke, and both left the whole chain re-parented to init with its ports
/// still bound. Over a day of local runs that was 172 processes, and the next
/// boot failed with `bind(): Address already in use`, which reads as a
/// regression in whatever was under test.
///
/// So the child gets a process group of its own, and the descendants inherit
/// it (wrangler never moves them out). Teardown signals the group. SIGTERM goes
/// first, because wrangler traps it and stops its `workerd`s cleanly. SIGKILL
/// follows only for what is still running after the grace period.
///
/// One cost: the group is not the terminal's foreground group, so a Ctrl-C on
/// a local `cargo test` no longer reaches the chain. The test process dies
/// without running `Drop`, and the wrangler it started is left running. Before
/// #1686 the SIGINT reached the whole chain directly. CI pays the same cost
/// when nextest terminates a hung test (`slow-timeout` in
/// `.config/nextest.toml`'s `ci` profile, #1929): the signal reaches the
/// test's process group, not this one, so the chain outlives the job's
/// remaining tests. The retry still boots, on its own fresh port. To clean up
/// after an interrupted run, kill the `workerd`s whose cwd is under
/// `/tmp/bynk-*`.
///
/// Off unix there are no process groups. On Windows the child is `cmd /C
/// npx`, so `Child::kill` alone stopped only `cmd` and left the rest of the
/// chain serving for the rest of the job (a dozen `LK` tests per run, and the
/// runner's orphan cleanup listing two dozen `node`s). Teardown there kills
/// the child's whole tree with `taskkill /T /F` instead.
///
/// Every wrangler is also given a dev registry of its own test's (see
/// [`Wrangler::spawn`]), so a chain that does outlive its test, whichever OS,
/// cannot be the Worker a later test's Service Binding reaches.
#[allow(dead_code)] // `wrangler_prewarm.rs` takes only `SPEC` from this module.
pub struct Wrangler {
    child: std::process::Child,
    /// `Some` once SIGTERM has been sent: whether `kill(1)` delivered it.
    terminated: Option<bool>,
    stopped: bool,
}

#[allow(dead_code)]
impl Wrangler {
    /// How long wrangler gets to stop its own `workerd`s after SIGTERM.
    pub const GRACE: std::time::Duration = std::time::Duration::from_secs(10);

    /// Spawn `cmd` as the leader of a new process group, with `registry` as
    /// its dev registry.
    ///
    /// The dev registry is where `wrangler dev` publishes each Worker's
    /// address by name, and where a Service Binding looks its target up. It
    /// defaults to one directory per machine, and miniflare will not register
    /// a name that a live process already holds: it skips, and retries once
    /// the entry is 90s stale. So a `fault-callee` leaked by a first nextest
    /// try kept the name, the retry's own callee never registered, and the
    /// retry's caller called the leaked one, which logged the fault into the
    /// first try's file. Every wrangler of one test gets the same
    /// `registry`, in that test's own temp directory, so the Workers it
    /// starts see each other and nothing else.
    ///
    /// Stdin is null. A process outside the terminal's foreground group that
    /// reads from the terminal, or changes its mode, is stopped by SIGTTIN or
    /// SIGTTOU. Wrangler's hotkeys would do both on a TTY, which would freeze
    /// it before it serves.
    pub fn spawn(
        cmd: &mut std::process::Command,
        registry: &std::path::Path,
    ) -> std::io::Result<Self> {
        boot_started();
        Self::spawn_unslotted(cmd, registry).inspect_err(|_| boot_finished())
    }

    /// [`Wrangler::spawn`] for a process that is not booting a wrangler, so it takes no boot slot
    /// and never waits behind real boots: the tests of the stopping code spawn `sh`.
    pub fn spawn_unslotted(
        cmd: &mut std::process::Command,
        registry: &std::path::Path,
    ) -> std::io::Result<Self> {
        Ok(Wrangler {
            child: Self::prepare(cmd, registry).spawn()?,
            terminated: None,
            stopped: false,
        })
    }

    /// What [`Wrangler::spawn`] sets on `cmd` before starting it: its own process group (Unix),
    /// the registry, a closed stdin and (#4456) no telemetry. The command may be `bynk dev`,
    /// which starts the Wranglers, so the variable is set here as well as on [`npx`]: the
    /// child inherits it either way.
    pub fn prepare<'a>(
        cmd: &'a mut std::process::Command,
        registry: &std::path::Path,
    ) -> &'a mut std::process::Command {
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(cmd, 0);
        cmd.env("WRANGLER_REGISTRY_PATH", registry)
            .env(warm::TELEMETRY_OFF.0, warm::TELEMETRY_OFF.1)
            .stdin(std::process::Stdio::null())
    }

    /// The spawned child, for reading its piped output. Read a pipe only
    /// after [`Wrangler::stop`]: every process in the group holds the write
    /// end, so a read before then blocks for as long as they run.
    pub fn child(&mut self) -> &mut std::process::Child {
        &mut self.child
    }

    /// Send SIGTERM to the group without waiting. [`stop_all`] does this for
    /// every wrangler before waiting on any, so their shutdowns overlap.
    /// Idempotent.
    pub fn request_stop(&mut self) {
        if self.terminated.is_some() {
            return;
        }
        #[cfg(unix)]
        let sent = signal_group("TERM", &self.group());
        #[cfg(not(unix))]
        let sent = false;
        self.terminated = Some(sent);
    }

    /// Stop the whole group, giving wrangler [`Wrangler::GRACE`] to do it
    /// cleanly. Idempotent; `Drop` calls it.
    pub fn stop(&mut self) {
        self.stop_within(Self::GRACE);
    }

    /// [`Wrangler::stop`] with an explicit grace period, so a test can reach
    /// the SIGKILL escalation without waiting the full ten seconds.
    ///
    /// When it returns, the group is gone, so a caller can check right away
    /// that nothing survived. The exception is a failed `kill(1)`. That leaves
    /// only `Child::kill`, which reaches the leader alone.
    pub fn stop_within(&mut self, grace: std::time::Duration) {
        if std::mem::replace(&mut self.stopped, true) {
            return;
        }
        self.request_stop();
        #[cfg(unix)]
        if self.terminated == Some(true) {
            let group = self.group();
            let deadline = std::time::Instant::now() + grace;
            // Reap the leader first: a zombie leader still counts as a member,
            // so the group would never look empty until it is reaped.
            while self.child.try_wait().is_ok_and(|s| s.is_none())
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let empty = self.child.try_wait().is_ok_and(|s| s.is_some())
                && wait_until_empty(&group, deadline);
            // Only a group that still has members gets SIGKILL. Once the group
            // is empty and the leader reaped, its id can be reused by an
            // unrelated group.
            if !empty {
                signal_group("KILL", &group);
                let _ = self.child.wait();
                // SIGKILL is delivered asynchronously. Wait until it has landed.
                let soon = std::time::Instant::now() + std::time::Duration::from_secs(1);
                wait_until_empty(&group, soon);
            }
        }
        // `/T` walks the tree from the child, so it must run while `cmd` is
        // still alive to be its root.
        #[cfg(windows)]
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &self.child.id().to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// The group's id in the form `kill(1)` takes. It is the leader's pid,
    /// because `process_group(0)` made it so.
    #[cfg(unix)]
    fn group(&self) -> String {
        format!("-{}", self.child.id())
    }
}

impl Drop for Wrangler {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Stop several wranglers. All of them are signalled before any is waited on,
/// so the worst case is one grace period rather than one per wrangler, and
/// none keeps serving while another shuts down.
#[allow(dead_code)]
pub fn stop_all(wranglers: &mut [Wrangler]) {
    for w in wranglers.iter_mut() {
        w.request_stop();
    }
    for w in wranglers.iter_mut() {
        w.stop();
    }
}

/// Poll until `group` has no members, or until `deadline`. `true` if it
/// emptied.
#[cfg(unix)]
fn wait_until_empty(group: &str, deadline: std::time::Instant) -> bool {
    loop {
        if !signal_group("0", group) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Send `signal` to the process group `group` (written `-<pgid>`) with
/// `kill(1)`, since std has no way to signal a group. `true` when some member
/// received it. With signal `0` nothing is sent, so the result says whether
/// the group still has members.
#[cfg(unix)]
fn signal_group(signal: &str, group: &str) -> bool {
    std::process::Command::new("kill")
        // `--` stops `kill` from reading the group's leading `-` as an option.
        .args([&format!("-{signal}"), "--", group])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The pids of the live processes whose working directory is `dir` or is
/// under it. Run this before removing `dir`: once it is gone, the kernel
/// reports each such cwd with a ` (deleted)` suffix and they no longer match.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
pub fn processes_under(dir: &std::path::Path) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read_link(format!("/proc/{pid}/cwd")).is_ok_and(|cwd| cwd.starts_with(dir))
        })
        .collect()
}

/// #4579: the boot gate reads wrangler's `Ready on` line on every OS.
#[cfg(test)]
mod ready_line_tests {
    use super::logged_ready;

    /// Linux and macOS name `localhost`; Windows names `127.0.0.1`. Both are the Worker serving.
    #[test]
    fn the_ready_line_is_read_in_each_host_form() {
        let linux = "[wrangler:info] Ready on http://localhost:18700\n";
        let windows = "[wrangler:info] Ready on http://127.0.0.1:18700\n";
        let ipv6 = "[wrangler:info] Ready on http://[::1]:18700\n";
        for log in [linux, windows, ipv6] {
            assert!(logged_ready(log, 18700), "{log}");
        }
        assert!(logged_ready(
            "[wrangler-ProxyWorker:info] Ready on http://127.0.0.1:18700\n",
            18700
        ));
    }

    /// The gate is still the line for this port: another port's line, a port that only starts
    /// with this one, and a log with no such line do not pass it.
    #[test]
    fn only_the_line_for_this_port_passes() {
        assert!(!logged_ready("Ready on http://localhost:18701\n", 18700));
        assert!(!logged_ready("Ready on http://127.0.0.1:18700\n", 1870));
        assert!(!logged_ready("⎔ Starting local server...\n", 18700));
        assert!(!logged_ready("Ready on http://example.com:18700\n", 18700));
    }
}

/// #5478: the producer's Tail link is read from wrangler's own status list.
#[cfg(test)]
mod tail_status_tests {
    use super::tail_consumer_status;

    const START: &str = "\n ⛅️ wrangler 4.171.0\n───\nYour Worker is sending Tail events to the following Workers:\n- tail-logs [not connected]\n\nService bindings, Durable Object bindings, and Tail consumers connect to other Wrangler or Vite dev processes running locally, with their connection status indicated by [connected] or [not connected].\n\n⎔ Starting local server...\n[wrangler:info] Ready on http://127.0.0.1:28989\n";
    const CONNECTED: &str = "⎔ Connection status updated\nYour Worker is sending Tail events to the following Workers:\n- tail-logs [connected]\n";

    #[test]
    fn a_consumer_starts_not_connected_and_converges() {
        assert_eq!(tail_consumer_status("", "tail-logs"), None);
        assert_eq!(tail_consumer_status(START, "tail-logs"), Some(false));
        let both = format!("{START}{CONNECTED}");
        assert_eq!(tail_consumer_status(&both, "tail-logs"), Some(true));
    }

    #[test]
    fn the_last_report_wins() {
        let dropped = format!(
            "{START}{CONNECTED}⎔ Connection status updated\nYour Worker is sending Tail events to the following Workers:\n- tail-logs [not connected]\n"
        );
        assert_eq!(tail_consumer_status(&dropped, "tail-logs"), Some(false));
    }

    #[test]
    fn only_the_named_consumer_and_only_the_tail_list_count() {
        let both = format!("{START}{CONNECTED}");
        assert_eq!(tail_consumer_status(&both, "other-logs"), None);
        // A service binding list looks alike and is not a Tail consumer.
        let binding =
            "Your Worker has access to the following bindings:\n- tail-logs [connected]\n";
        assert_eq!(tail_consumer_status(binding, "tail-logs"), None);
        // A name that merely ends with the consumer's is not it.
        let longer = "Your Worker is sending Tail events to the following Workers:\n- my-tail-logs [connected]\n";
        assert_eq!(tail_consumer_status(longer, "tail-logs"), None);
        // The tail list ends with its entries: a later binding list is not read as its continuation.
        let after = "Your Worker is sending Tail events to the following Workers:\n- tail-logs [not connected]\n\nYour Worker has access to the following bindings:\n- tail-logs [connected]\n";
        assert_eq!(tail_consumer_status(after, "tail-logs"), Some(false));
    }

    #[test]
    fn indentation_and_carriage_returns_are_ignored() {
        let windows = "  Your Worker is sending Tail events to the following Workers:\r\n  - tail-logs [connected]\r\n";
        assert_eq!(tail_consumer_status(windows, "tail-logs"), Some(true));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{Held, Slots, Wrangler, boots_from, default_boots, processes_under};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    /// Run `script` under a `Wrangler` guard in a fresh directory, wait until
    /// it has started its background `sleep`s, then stop it within `grace` and
    /// return what survived. The `sleep`s stand in for wrangler's `workerd`s:
    /// grandchildren the child never signals itself.
    fn survivors(tag: &str, script: &str, grace: Duration) -> Vec<u32> {
        // Unique per test copy, not per process: this module is compiled into
        // every `*_workerd` test module, so one process runs a copy of each
        // test per module at once. A `tag`+pid name made them share a
        // directory, and `processes_under` then counted the other copies'
        // live `sleep`s as survivors (#2717). `module_path!()` differs per
        // copy (a `static` counter would not: each copy has its own).
        let dir = std::env::temp_dir().join(format!(
            "bynk-wrangler-guard-{tag}-{}-{}",
            module_path!().replace("::", "-"),
            std::process::id(),
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Null stdio: a stranded `sleep` holding the harness's output pipe
        // would hang the run instead of failing the assertion below.
        let mut guard = Wrangler::spawn_unslotted(
            Command::new("sh")
                .args(["-c", script])
                .current_dir(&dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
            &dir.join("registry"),
        )
        .expect("sh spawns");
        // The `sh` and its two `sleep`s.
        let started = std::time::Instant::now();
        while processes_under(&dir).len() < 3 {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the script never started its background processes"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        guard.stop_within(grace);
        let left = processes_under(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        left
    }

    /// The #1686 regression: before, signalling the child stranded its
    /// grandchildren. They must go with it.
    #[test]
    fn stopping_takes_the_grandchildren_with_it() {
        let left = survivors("term", "sleep 300 & sleep 300 & wait", Wrangler::GRACE);
        assert!(left.is_empty(), "processes survived the guard: {left:?}");
    }

    /// A group that ignores SIGTERM is still stopped, by SIGKILL once the
    /// grace period is over. The `sleep`s inherit the ignored disposition.
    #[test]
    fn a_group_that_ignores_sigterm_is_killed_after_the_grace_period() {
        let left = survivors(
            "kill",
            "trap '' TERM; sleep 300 & sleep 300 & wait",
            Duration::from_millis(300),
        );
        assert!(left.is_empty(), "processes survived SIGKILL: {left:?}");
    }

    // ---- #4578: the limit on concurrent boots ----

    /// A directory of boot slots of this test's own. The module is compiled into every
    /// `*_workerd` test module, so one process runs a copy of each test per module at once: a
    /// name of the module, the process and a count keeps each copy's slots apart.
    fn slots(tag: &str, limit: usize) -> Slots {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "bynk-boot-slots-{tag}-{}-{}-{}",
            module_path!().replace("::", "-"),
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Slots { dir, limit }
    }

    /// A slot of `slots`, waiting up to five seconds for one to be free: a dropped slot can be
    /// free a moment late (see [`Slots`]).
    fn take_eventually(slots: &Slots) -> super::BootSlot {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(slot) = slots.try_take() {
                return slot;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no slot was free within five seconds"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_default_limit_is_one_and_a_half_per_core_and_at_least_two() {
        for (cores, want) in [(1, 2), (2, 3), (3, 5), (4, 6), (8, 12), (16, 24)] {
            assert_eq!(default_boots(cores), want, "{cores} cores");
        }
        assert_eq!(boots_from(None, 4), 6);
        assert_eq!(boots_from(Some("off"), 4), 0, "`off` is no limit");
        assert_eq!(boots_from(Some("0"), 4), 0, "and so is 0");
        assert_eq!(boots_from(Some("3"), 4), 3);
        assert_eq!(
            boots_from(Some("many"), 4),
            6,
            "a value that is no count is the default"
        );
    }

    #[test]
    fn a_slot_is_given_back_when_it_is_dropped_and_no_limit_takes_none() {
        let one = slots("take", 1);
        let first = one.try_take().expect("a free slot");
        assert!(one.try_take().is_none(), "the only slot is held");
        drop(first);
        drop(take_eventually(&one)); // free again once dropped
        assert!(
            slots("unlimited", 0).take().is_none(),
            "no limit holds nothing"
        );
        let _ = std::fs::remove_dir_all(&one.dir);
    }

    /// A test that boots two Workers holds one slot, not two, so it can never wait for a second
    /// slot while it holds the first: with every slot held by tests of that kind, none would ever
    /// finish waiting.
    #[test]
    fn a_thread_holds_one_slot_however_many_wranglers_it_boots() {
        let two = slots("held", 2);
        let mut held = Held::default();
        held.started(&two);
        held.started(&two);
        let other = two.try_take().expect("one of the two slots is still free");
        assert!(two.try_take().is_none(), "the thread holds exactly one");
        drop(other);
        held.finished();
        assert!(held.slot.is_some(), "one wrangler is still booting");
        let other = take_eventually(&two);
        assert!(two.try_take().is_none(), "and one held");
        drop(other);
        held.finished();
        assert!(
            held.slot.is_none(),
            "the last boot over gives the slot back"
        );
        let (_a, _b) = (take_eventually(&two), take_eventually(&two)); // both are free
        let _ = std::fs::remove_dir_all(&two.dir);
    }

    /// The limit is an optimisation, not a gate: slots that cannot be used at all (here a
    /// directory below a regular file) let the boot go ahead at once, not wait for ever.
    #[test]
    fn slots_that_cannot_be_used_let_a_boot_go_ahead() {
        let base = slots("unusable", 2);
        std::fs::create_dir_all(&base.dir).unwrap();
        let file = base.dir.join("not-a-directory");
        std::fs::write(&file, "").unwrap();
        let broken = Slots {
            dir: file.join("slots"),
            limit: 2,
        };
        let started = std::time::Instant::now();
        assert!(broken.take().is_none(), "no slot, and no waiting for one");
        assert!(started.elapsed() < Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&base.dir);
    }

    /// The child of [`a_dead_holders_slot_is_free_again`]: when `BYNK_SLOT_HOLDER_DIR` names a
    /// directory, take its only slot, say so, and wait to be killed; otherwise do nothing.
    #[test]
    fn a_slot_holder_for_a_test_to_kill() {
        let Some(dir) = std::env::var_os("BYNK_SLOT_HOLDER_DIR") else {
            return;
        };
        let slots = Slots {
            dir: dir.into(),
            limit: 1,
        };
        let _slot = slots.take();
        println!("held");
        std::thread::sleep(Duration::from_secs(120));
    }

    /// A slot is a lock the kernel drops with its holder: a test process that is killed leaves
    /// nothing taken.
    #[test]
    fn a_dead_holders_slot_is_free_again() {
        use std::io::BufRead;
        let one = slots("dead", 1);
        std::fs::create_dir_all(&one.dir).unwrap();
        // The libtest name, without the crate's: `module_path!` starts with the crate.
        let name = format!(
            "{}::tests::a_slot_holder_for_a_test_to_kill",
            module_path!()
                .split_once("::")
                .unwrap()
                .1
                .trim_end_matches("::tests")
        );
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture", "--test-threads", "1"])
            .env("BYNK_SLOT_HOLDER_DIR", &one.dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut said = false;
        for line in std::io::BufReader::new(child.stdout.take().unwrap()).lines() {
            // libtest prints the name first and the test's output after it: `test <name> ... held`.
            if line.unwrap().trim_end().ends_with("held") {
                said = true;
                break;
            }
        }
        assert!(said, "the child never took its slot");
        assert!(one.try_take().is_none(), "the live child holds the slot");
        child.kill().unwrap();
        child.wait().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while one.try_take().is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "the dead child's slot was never freed"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&one.dir);
    }
}
