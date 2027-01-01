//! #3565 (agent-context moves, slice 4c): a whole `bynk deploy --move-agent`, end to end, with no
//! account. The run is [`crate::deploy::run`] itself, from the build to the ledger. Two fakes stand
//! in for Cloudflare:
//!
//! - **wrangler** is a shell script the run finds on its `PATH` (a fake [`Toolbox`]). It logs each
//!   push, with its directory and arguments, and answers `whoami` and `secret list`.
//! - **the REST API** is a local server ([`crate::cloudflare::rest::seam`], a test-only seam with
//!   no production override). It answers the namespace listing, each Worker's deployments and each
//!   version's deploy facts from the push log, as Cloudflare would: every push is a new deployment
//!   whose version carries its facts, and a commit moves the class's namespace to its receiver
//!   with the same id (S5).
//!
//! `shop.orders`, which hosts agent `Counter`, moves from its own Worker `shop-orders` (dissolved,
//! so it commits through a stub) into group `core` (a first deploy).
//!
//! Unix: the fake wrangler is `sh`.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::probe::{SystemToolbox, Toolbox, Version};

use super::facts::{FACTS_VAR, Facts};
use super::ledger::{DeployLock, MoveStep, read_lock};

/// The run's tools: the fake wrangler, and the machine's own everything else.
pub(super) struct Tools {
    pub(super) wrangler: PathBuf,
}

impl Toolbox for Tools {
    fn on_path(&self, tool: &str) -> Option<PathBuf> {
        if tool == "wrangler" {
            Some(self.wrangler.clone())
        } else {
            SystemToolbox.on_path(tool)
        }
    }
    fn in_dir(&self, _: &Path, _: &str) -> Option<PathBuf> {
        None
    }
    fn version(&self, _: &Path) -> Option<Version> {
        Some(Version::new(99, 0, 0))
    }
    fn npx_available(&self) -> bool {
        false
    }
}

const ORDERS: &str = "context shop.orders\n\nagent Counter {\n\tkey id: String\n\n\tstore count: Cell[Int]\n\n\ton call current() -> Effect[Int] {\n\t\tcount\n\t}\n}\n";

/// One fake account and project: `root/proj`, the push log in `root/state`, and the script.
struct Fixture {
    root: PathBuf,
    proj: PathBuf,
    state: PathBuf,
    wrangler: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "bynk-move-e2e-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (proj, state) = (root.join("proj"), root.join("state"));
        std::fs::create_dir_all(proj.join("src/shop")).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        // The pid the fake wrangler may signal: this process, where bynk runs (#4682).
        std::fs::write(state.join("bynk-pid"), std::process::id().to_string()).unwrap();
        std::fs::write(
            proj.join("bynk.toml"),
            "[project]\nname = \"moving\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n\n[deploy.workers.core]\ncontexts = [\"shop.orders\"]\n",
        )
        .unwrap();
        std::fs::write(proj.join("src/shop/orders.bynk"), ORDERS).unwrap();
        std::fs::write(
            proj.join("bynk.deploy.lock"),
            "version = 1\n\n[environments.default.workers.shop-orders]\ndeployed = true\ncontexts = [\"shop.orders\"]\nscript = \"shop-orders\"\n",
        )
        .unwrap();
        let wrangler = root.join("wrangler");
        std::fs::write(
            &wrangler,
            format!(
                r#"#!/bin/sh
state='{state}'
# #4682 (review of the merge queue's SIGINT): signal bynk alone, never a group or pid 0. bynk runs
# in the test process, which wrote its pid down; a parent that is not that process (the harness)
# is never signalled, and the refusal fails the test. Then wait, with bynk blocked on this push
# and its handler held, until the signal is surely delivered: a signal is acted on when a thread
# takes it, with the disposition in force then, so one taken late could meet the default.
signal_bynk() {{
  pid=$(cat "$state/bynk-pid")
  if [ "$pid" != "$PPID" ] || [ "$pid" -le 1 ]; then
    echo "refused to signal $pid (parent $PPID)" >> "$state/other"
    return
  fi
  kill -"$1" "$pid"
  sleep 1
}}
case "$1" in
  whoami) exit 0 ;;
  # `secret put` reads the value from stdin: drain it, or bynk's write can find the pipe closed.
  # The account keeps each Worker's secrets (`$state/secrets/<script>/<name>`, the value in the file),
  # so a test can see whether a caller and its callee hold one key (#4700). A Worker is the
  # directory the run is in; `put` reads its value from stdin, and `list` names what is held.
  secret)
    w=$(basename "$PWD"); prev=''
    # A secret set by the Worker's name (`--name <script>`, from a scratch directory) is that Worker's.
    for a in "$@"; do if [ "$prev" = --name ]; then w="$a"; fi; prev="$a"; done
    mkdir -p "$state/secrets/$w"
    echo "$w $2 $3" >> "$state/secret-log"
    if [ "$2" = put ]; then cat > "$state/secrets/$w/$3"; echo '[]'; exit 0; fi
    if [ "$2" = delete ]; then rm -f "$state/secrets/$w/$3"; exit 0; fi
    printf '['; sep=''
    for f in "$state/secrets/$w"/*; do
      [ -f "$f" ] || continue
      printf '%s{{"name":"%s","type":"secret_text"}}' "$sep" "$(basename "$f")"; sep=','
    done
    echo ']'; exit 0 ;;
  deploy)
    # A first version's secrets ride its push in `--secrets-file` (a flat JSON object).
    w=$(basename "$PWD"); prev=''
    for a in "$@"; do
      if [ "$prev" = --secrets-file ]; then
        mkdir -p "$state/secrets/$w"
        {{ tr ',' '\n' < "$a"; echo; }} | sed 's/[{{}}" ]//g' | while IFS=: read -r k v; do
          [ -n "$k" ] && printf '%s' "$v" > "$state/secrets/$w/$k"
        done
      fi
      prev="$a"
    done
    {{ echo "@@ $PWD"; for a in "$@"; do echo "$a"; done; }} >> "$state/pushes"
    case "$*" in *wrangler.commit.toml*) phase=commit ;; *"--config wrangler.toml"*) phase=go-live ;; *) phase=other ;; esac
    if [ "$phase" = commit ]; then
      if [ -f "$state/s6" ]; then cp "$state/s6" "$state/s6-fired"; fi
      if [ -f "$state/interrupt-commit" ]; then rm "$state/interrupt-commit"; kill -INT $$; fi
    fi
    # A terminal's Ctrl-C signals the whole foreground group: bynk, then this push.
    if [ -f "$state/ctrl-c-$phase" ]; then rm "$state/ctrl-c-$phase"; signal_bynk INT; kill -INT $$; fi
    # A SIGTERM sent to bynk alone: this push still finishes.
    if [ -f "$state/term-$phase" ]; then rm "$state/term-$phase"; signal_bynk TERM; fi
    exit 0 ;;
  # Whether the account has a Worker: one a push of this test uploaded, from its directory.
  deployments)
    echo "$4" >> "$state/looked-up"
    if grep -q "/$4\$" "$state/pushes" 2>/dev/null; then echo '[]'; exit 0; fi
    echo "This Worker does not exist on your account. [code: 10007]" >&2; exit 1 ;;
  *) echo "$*" >> "$state/other"; exit 0 ;;
esac
"#,
                state = state.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&wrangler, std::fs::Permissions::from_mode(0o755)).unwrap();
        Fixture {
            root,
            proj,
            state,
            wrangler,
        }
    }

    /// #4682: arrange that a Ctrl-C reaches both bynk and the next `phase` push (`commit` or
    /// `go-live`), as a terminal sends it to the whole foreground group.
    fn ctrl_c_during(&self, phase: &str) {
        std::fs::write(self.state.join(format!("ctrl-c-{phase}")), "").unwrap();
    }

    /// #4682: arrange that bynk alone is sent SIGTERM during the next `phase` push, which lands.
    fn sigterm_during(&self, phase: &str) {
        std::fs::write(self.state.join(format!("term-{phase}")), "").unwrap();
    }

    /// Arrange that the next commit push is cut short by a Ctrl-C once it has landed.
    fn interrupt_next_commit(&self) {
        std::fs::write(self.state.join("interrupt-commit"), "").unwrap();
    }

    /// Arrange that once the commit lands, the listing does not show it: with `Broken::Id`, the
    /// receiver's namespace for the class is a new one (the recorded namespace is gone, as a phase 3
    /// pushed early would leave it); with `Broken::Script`, the namespace is still the source's.
    fn break_the_commit(&self, how: Broken) {
        let how = match how {
            Broken::Id => "id",
            Broken::Script => "script",
        };
        std::fs::write(self.state.join("s6"), how).unwrap();
    }

    /// The number of REST requests so far, and those made since `from` (a count it returned).
    fn requests_since(&self, from: usize) -> (usize, Vec<String>) {
        let all: Vec<String> = std::fs::read_to_string(self.state.join("requests"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect();
        (all.len(), all[from.min(all.len())..].to_vec())
    }

    /// Each push, as `script config`, in order.
    fn pushes(&self) -> Vec<String> {
        pushes(&self.state)
            .into_iter()
            .map(|p| format!("{} {}", p.script, p.config))
            .collect()
    }

    /// The value of secret `name` on Worker `worker` in the fake account, if it holds one.
    fn secret(&self, worker: &str, name: &str) -> Option<String> {
        std::fs::read_to_string(self.state.join("secrets").join(worker).join(name)).ok()
    }

    /// Each secret put or deleted or listed, in order, as `<worker> <verb> <name>`.
    fn secret_log(&self) -> Vec<String> {
        std::fs::read_to_string(self.state.join("secret-log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Replace the project with a caller, `shop.web`, that consumes `shop.orders`: two Workers,
    /// no group, an empty ledger, so the first deploy mints the edge's key (#4700).
    fn with_a_caller(&self) {
        std::fs::write(
            self.proj.join("bynk.toml"),
            "[project]\nname = \"moving\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
        )
        .unwrap();
        std::fs::write(
            self.proj.join("src/shop/orders.bynk"),
            format!("{ORDERS}\nservice ping {{\n\ton call(n: Int) -> Effect[Int] by Caller {{\n\t\tn\n\t}}\n}}\n"),
        )
        .unwrap();
        std::fs::write(
            self.proj.join("src/shop/web.bynk"),
            "context shop.web\n\nconsumes shop.orders as Orders\n\nservice go {\n\ton call(n: Int) -> Effect[Int] by Caller {\n\t\tlet r <- Orders.ping(n)\n\t\tr\n\t}\n}\n",
        )
        .unwrap();
        let _ = std::fs::remove_file(self.proj.join("bynk.deploy.lock"));
    }

    /// Put `shop.orders` in group `core` (`true`) or on its own Worker (`false`).
    fn group_orders(&self, grouped: bool) {
        let tail = if grouped {
            "\n[deploy.workers.core]\ncontexts = [\"shop.orders\"]\n"
        } else {
            ""
        };
        std::fs::write(
            self.proj.join("bynk.toml"),
            format!("[project]\nname = \"moving\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n{tail}"),
        )
        .unwrap();
    }

    fn lock(&self) -> DeployLock {
        read_lock(&self.proj.join("bynk.deploy.lock")).unwrap()
    }

    fn lock_text(&self) -> String {
        std::fs::read_to_string(self.proj.join("bynk.deploy.lock")).unwrap()
    }

    /// `bynk deploy --yes` (with `--move-agent shop.orders` when `named`), against the fakes.
    fn deploy(&self, named: bool) -> ExitCode {
        self.deploy_with(named, &[])
    }

    /// [`Self::deploy`], accepting each of `fresh` with `--accept-fresh-agent`.
    fn deploy_with(&self, named: bool, fresh: &[&str]) -> ExitCode {
        self.run(|opts| {
            if named {
                opts.move_agent = vec!["shop.orders".into()];
            }
            opts.accept_fresh_agent = fresh.iter().map(|c| c.to_string()).collect();
        })
    }

    /// `bynk deploy --yes` against the fakes, with the options `change` sets.
    fn run(&self, change: impl FnOnce(&mut super::DeployOptions)) -> ExitCode {
        let server = Server::start(self.state.clone());
        let mut opts = super::DeployOptions {
            environment: "default".into(),
            yes: true,
            no_install: true,
            ..super::DeployOptions::default()
        };
        change(&mut opts);
        let moving = !opts.move_agent.is_empty() || opts.cancel_move.is_some();
        let _ = std::fs::remove_file(self.state.join("looked-up"));
        let tools = Tools {
            wrangler: self.wrangler.clone(),
        };
        // The interrupted commit needs SIGINT at its default in the fake wrangler, and a child
        // inherits an ignored SIGINT (a test binary started in the background has one). So the
        // run holds the lock of the tests that change this process's signals, from the default.
        let _signals = crate::stop::TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::stop::reset();
        // A recording handler around the run as well: a signal the fake sends bynk can never take
        // this test process down with the default action, however late a thread takes it.
        let held = crate::stop::defer();
        let code = crate::cloudflare::rest::seam::with(server.base.clone(), || {
            super::run(&tools, &self.proj, (18, 0), &opts)
        });
        drop(held);
        crate::stop::reset();
        let unexpected = server.stop();
        assert!(
            unexpected.is_empty(),
            "unexpected REST calls: {unexpected:?}"
        );
        // Every wrangler call the run makes is one the fake knows: a call the move should not
        // make (a trigger, a secret, a rollback) fails the test rather than passing unseen.
        let other = std::fs::read_to_string(self.state.join("other")).unwrap_or_default();
        assert!(other.is_empty(), "unexpected wrangler calls:\n{other}");
        // A move's new Workers are its own, so it never asks whether their names are taken.
        assert!(
            !(moving && self.state.join("looked-up").exists()),
            "a move looked its Workers up"
        );
        code
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// One logged push.
struct Push {
    script: String,
    config: String,
    facts: Option<String>,
}

fn pushes(state: &Path) -> Vec<Push> {
    let log = std::fs::read_to_string(state.join("pushes")).unwrap_or_default();
    let mut out = Vec::new();
    for entry in log.split("@@ ").filter(|e| !e.trim().is_empty()) {
        let mut lines = entry.lines();
        let dir = lines.next().unwrap_or_default();
        let args: Vec<&str> = lines.collect();
        let script = Path::new(dir)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let config = args
            .iter()
            .position(|a| *a == "--config")
            .and_then(|i| args.get(i + 1))
            .map_or("wrangler.toml", |c| c)
            .to_string();
        let facts = args
            .iter()
            .find_map(|a| a.strip_prefix(&format!("{FACTS_VAR}:")))
            .map(str::to_string);
        out.push(Push {
            script,
            config,
            facts,
        });
    }
    out
}

/// What the fake account holds, worked out from the push log.
struct Account {
    /// Script → (deployment id, version id, facts), newest first.
    deployments: std::collections::BTreeMap<String, Vec<(String, String, Option<String>)>>,
    /// (id, script, class).
    namespaces: Vec<(String, String, String)>,
}

fn account(state: &Path) -> Account {
    // The script `Counter` starts on: `shop-orders`, unless the fixture names another.
    let source = std::fs::read_to_string(state.join("source"))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "shop-orders".to_string());
    let mut deployments = std::collections::BTreeMap::new();
    deployments.insert(
        source.clone(),
        vec![("d0".to_string(), "v0".to_string(), None)],
    );
    let mut namespaces = vec![("ns-counter".to_string(), source, "Counter".to_string())];
    for (n, push) in pushes(state).into_iter().enumerate() {
        let (id, version) = (format!("d{}", n + 1), format!("v{}", n + 1));
        deployments
            .entry(push.script.clone())
            .or_insert_with(Vec::new)
            .insert(0, (id, version, push.facts.clone()));
        let transfer = push
            .facts
            .as_deref()
            .and_then(Facts::decode)
            .and_then(|f| f.transfer);
        if let Some(t) = transfer.filter(|t| t.phase == 2) {
            for (class, to) in &t.transferred {
                for ns in namespaces.iter_mut().filter(|ns| &ns.2 == class) {
                    ns.1 = to.clone();
                }
            }
        }
    }
    match std::fs::read_to_string(state.join("s6-fired")).as_deref() {
        Ok("id") => {
            namespaces = vec![(
                "ns-empty".to_string(),
                "core".to_string(),
                "Counter".to_string(),
            )];
        }
        Ok("script") => {
            namespaces = vec![(
                "ns-counter".to_string(),
                "shop-orders".to_string(),
                "Counter".to_string(),
            )];
        }
        _ => {}
    }
    Account {
        deployments,
        namespaces,
    }
}

/// The local fake REST API, answering from the push log until stopped.
struct Server {
    base: String,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Vec<String>>,
}

impl Server {
    fn start(state: PathBuf) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut unexpected = Vec::new();
            while !stopping.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        if let Some(path) = answer(stream, &state) {
                            unexpected.push(path);
                        }
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
                }
            }
            unexpected
        });
        Server { base, stop, thread }
    }

    /// Stop, and say which requests it had no answer for.
    fn stop(self) -> Vec<String> {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.join().unwrap()
    }
}

/// Answer one request; `Some(path)` when it is not one the fake knows.
fn answer(stream: std::net::TcpStream, state: &Path) -> Option<String> {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let path = line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_string();
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
            break;
        }
        if let Some(n) = header.to_ascii_lowercase().strip_prefix("content-length:") {
            length = n.trim().parse().unwrap_or(0);
        }
    }
    let _ = reader.read_exact(&mut vec![0u8; length]);
    // Every request, for a test to see which reads a run made.
    if let Ok(mut log) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(state.join("requests"))
    {
        use std::io::Write as _;
        let _ = writeln!(log, "{path}");
    }
    let account = account(state);
    let route = path.strip_prefix("/accounts/acct").unwrap_or(&path);
    let route = route.split('?').next().unwrap_or_default();
    let segments: Vec<&str> = route.trim_start_matches('/').split('/').collect();
    let (status, body, unknown) = match segments.as_slice() {
        ["workers", "durable_objects", "namespaces"] => {
            let result: Vec<serde_json::Value> = account
                .namespaces
                .iter()
                .map(|(id, script, class)| serde_json::json!({"id": id, "script": script, "class": class}))
                .collect();
            let n = result.len();
            (
                200,
                serde_json::json!({"success": true, "errors": [], "result": result,
                    "result_info": {"page": 1, "per_page": 1000, "count": n, "total_count": n, "total_pages": 1}}),
                false,
            )
        }
        ["workers", "scripts", script, "deployments"] => match account.deployments.get(*script) {
            None => (
                404,
                serde_json::json!({"success": false, "errors": [{"code": 10007, "message": "This Worker does not exist on your account."}]}),
                false,
            ),
            Some(list) => {
                let result: Vec<serde_json::Value> = list
                    .iter()
                    .map(|(id, version, _)| {
                        serde_json::json!({"id": id, "created_on": "2026-11-28T00:00:00Z",
                            "annotations": {"workers/triggered_by": "upload"},
                            "versions": [{"version_id": version, "percentage": 100}]})
                    })
                    .collect();
                let n = result.len();
                (
                    200,
                    serde_json::json!({"success": true, "errors": [], "result": {"deployments": result},
                        "result_info": {"page": 1, "per_page": 50, "count": n, "total_count": n, "total_pages": 1}}),
                    false,
                )
            }
        },
        // A plain deploy lists a Worker's versions; none is a move's, so none is listed.
        ["workers", "scripts", _, "versions"] => (
            200,
            serde_json::json!({"success": true, "errors": [], "result": {"items": []}}),
            false,
        ),
        ["workers", "scripts", script, "versions", version] => {
            let facts = account
                .deployments
                .get(*script)
                .and_then(|list| list.iter().find(|(_, v, _)| v == version))
                .and_then(|(_, _, f)| f.clone());
            let bindings: Vec<serde_json::Value> = facts
                .map(|text| serde_json::json!({"name": FACTS_VAR, "type": "plain_text", "text": text}))
                .into_iter()
                .collect();
            (
                200,
                serde_json::json!({"success": true, "errors": [], "result": {"resources": {"bindings": bindings}}}),
                false,
            )
        }
        _ => (
            404,
            serde_json::json!({"success": false, "errors": [{"code": 7003, "message": "no route"}]}),
            true,
        ),
    };
    let body = body.to_string();
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    unknown.then_some(path)
}

/// How [`Fixture::break_the_commit`] makes the listing disagree with the record.
#[derive(Clone, Copy)]
enum Broken {
    Id,
    Script,
}

/// The record of the move under way, if any.
fn open_step(lock: &DeployLock) -> Option<MoveStep> {
    lock.open_moves("default").first().map(|r| r.step)
}

/// A whole move: the receiver expects the class and forwards, the stub commits, the commit is
/// confirmed on the listing, the receiver goes live, and the record closes.
#[test]
fn a_move_runs_from_receive_to_go_live_and_closes_its_record() {
    let fx = Fixture::new("whole");
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    assert_eq!(
        fx.pushes(),
        [
            "core wrangler.receive.toml",
            "shop-orders wrangler.commit.toml",
            "core wrangler.toml",
        ]
    );
    let lock = fx.lock();
    assert_eq!(open_step(&lock), None);
    assert!(
        fx.lock_text().starts_with("version = 1\n"),
        "{}",
        fx.lock_text()
    );
    assert!(lock.is_deployed("default", "core"));
    assert_eq!(lock.worker_of("default", "shop.orders"), "core");
    // The data is the receiver's, under the namespace it had before the move.
    let account = account(&fx.state);
    assert_eq!(
        account.namespaces,
        [("ns-counter".into(), "core".into(), "Counter".into())]
    );
    // Each phase's version said which phase of which move pushed it.
    let phases: Vec<u8> = pushes(&fx.state)
        .iter()
        .filter_map(|p| p.facts.as_deref().and_then(Facts::decode))
        .filter_map(|f| f.transfer.map(|t| t.phase))
        .collect();
    assert_eq!(phases, [1, 2, 3]);
}

/// A commit cut short once it has landed is repeated by the next plain run, which resumes the move
/// without `--move-agent`, confirms the commit and goes live.
#[test]
fn a_move_whose_commit_was_cut_short_resumes_and_finishes() {
    let fx = Fixture::new("resume");
    fx.interrupt_next_commit();
    assert_eq!(
        fx.deploy(true),
        ExitCode::from(super::move_run::INTERRUPTED_EXIT),
        "a paused move is never a success"
    );
    assert_eq!(
        open_step(&fx.lock()),
        Some(MoveStep::Committing),
        "the first run must stop at the interrupted commit: {:?}",
        fx.pushes()
    );
    assert!(fx.lock_text().starts_with("version = 2\n"));

    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    assert_eq!(
        fx.pushes(),
        [
            "core wrangler.receive.toml",
            "shop-orders wrangler.commit.toml",
            "shop-orders wrangler.commit.toml",
            "core wrangler.toml",
        ]
    );
    assert_eq!(open_step(&fx.lock()), None);
    assert!(fx.lock_text().starts_with("version = 1\n"));
}

/// #4682: a Ctrl-C that reaches bynk during a push to an existing Worker (the commit on the
/// source, the go-live on the receiver) stops the move at that step, says how to go on, exits 130,
/// and the next plain run finishes it.
#[test]
fn a_ctrl_c_during_a_commit_or_go_live_push_stops_the_move_and_says_so() {
    for (phase, step, after) in [
        (
            "commit",
            MoveStep::Committing,
            &["shop-orders wrangler.commit.toml", "core wrangler.toml"][..],
        ),
        ("go-live", MoveStep::GoingLive, &["core wrangler.toml"][..]),
    ] {
        let fx = Fixture::new(&format!("ctrl-c-{phase}"));
        fx.ctrl_c_during(phase);
        assert_eq!(
            fx.deploy(true),
            ExitCode::from(super::move_run::INTERRUPTED_EXIT),
            "{phase}: a paused move is never a success"
        );
        let lock = fx.lock();
        assert_eq!(open_step(&lock), Some(step), "{phase}: {:?}", fx.pushes());
        assert_eq!(
            super::move_run::paused_lines(&lock, "default").len(),
            1,
            "{phase}: the stop line names the move"
        );
        let before = fx.pushes().len();
        assert_eq!(fx.deploy(false), ExitCode::SUCCESS, "{phase}: the resume");
        assert_eq!(&fx.pushes()[before..], after, "{phase}");
        assert_eq!(open_step(&fx.lock()), None, "{phase}");
    }
}

/// #4682: a SIGTERM sent to bynk alone lets the push it is running land, records it as landed,
/// and stops before the next step with `128 + SIGTERM`; the resume does not push it again.
#[test]
fn a_sigterm_during_a_commit_push_records_it_and_stops_before_going_live() {
    let fx = Fixture::new("sigterm-commit");
    fx.sigterm_during("commit");
    assert_eq!(fx.deploy(true), ExitCode::from(128 + libc::SIGTERM as u8));
    assert_eq!(
        fx.pushes(),
        [
            "core wrangler.receive.toml",
            "shop-orders wrangler.commit.toml",
        ],
        "no phase 3 push after the signal"
    );
    let lock = fx.lock();
    let record = &lock.open_moves("default")[0];
    assert_eq!(record.step, MoveStep::Committing);
    assert_eq!(
        record.done,
        ["shop-orders"],
        "the landed commit is recorded"
    );
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    assert_eq!(
        fx.pushes(),
        [
            "core wrangler.receive.toml",
            "shop-orders wrangler.commit.toml",
            "core wrangler.toml",
        ],
        "the commit is not pushed again"
    );
    assert_eq!(open_step(&fx.lock()), None);
}

/// S6: when the listing does not show the recorded namespace on the receiver after the commit
/// (a new id there, or the namespace still on its source), the receiver is never pushed live, and
/// the record stays at `committing` for the next run.
#[test]
fn a_commit_the_listing_does_not_confirm_never_goes_live() {
    for how in [Broken::Id, Broken::Script] {
        let fx = Fixture::new("s6");
        fx.break_the_commit(how);
        assert_eq!(fx.deploy(true), ExitCode::FAILURE);
        assert_eq!(
            fx.pushes(),
            [
                "core wrangler.receive.toml",
                "shop-orders wrangler.commit.toml",
            ],
            "no phase 3 push"
        );
        let lock = fx.lock();
        assert_eq!(open_step(&lock), Some(MoveStep::Committing));
        assert!(lock.open_moves("default")[0].done.is_empty());
    }
}

/// A run stopped mid-move says which move, where, and how to go on.
#[test]
fn a_stopped_move_says_how_to_resume_it() {
    let fx = Fixture::new("paused");
    fx.interrupt_next_commit();
    let _ = fx.deploy(true);
    let lines = super::move_run::paused_lines(&fx.lock(), "default");
    assert_eq!(lines.len(), 1, "{lines:?}");
    let id = &fx.lock().open_moves("default")[0].move_id.clone();
    assert_eq!(
        lines[0],
        format!(
            "bynk: the move `{id}` stopped at step `committing`; run `bynk deploy` to resume it"
        )
    );
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    assert!(super::move_run::paused_lines(&fx.lock(), "default").is_empty());
}

/// #3565 (slice 6b): a context moved into the receiver with `--accept-fresh-agent`, beside the
/// move, starts fresh there and leaves its old data on its own script. The receiver's go-live push
/// records that on the source, as an ordinary push does, so an orphan report never calls the
/// script empty.
#[test]
fn a_fresh_context_received_by_a_move_set_worker_is_recorded_on_its_source() {
    let fx = Fixture::new("fresh");
    std::fs::write(
        fx.proj.join("src/shop/cart.bynk"),
        "context shop.cart\n\nagent Basket {\n\tkey id: String\n\n\tstore n: Cell[Int]\n\n\ton call current() -> Effect[Int] {\n\t\tn\n\t}\n}\n",
    )
    .unwrap();
    let manifest = std::fs::read_to_string(fx.proj.join("bynk.toml"))
        .unwrap()
        .replace(
            "contexts = [\"shop.orders\"]",
            "contexts = [\"shop.orders\", \"shop.cart\"]",
        );
    std::fs::write(fx.proj.join("bynk.toml"), manifest).unwrap();
    let mut lock = std::fs::read_to_string(fx.proj.join("bynk.deploy.lock")).unwrap();
    lock.push_str("\n[environments.default.workers.shop-cart]\ndeployed = true\ncontexts = [\"shop.cart\"]\nscript = \"shop-cart\"\n");
    std::fs::write(fx.proj.join("bynk.deploy.lock"), lock).unwrap();

    assert_eq!(fx.deploy_with(true, &["shop.cart"]), ExitCode::SUCCESS);
    assert_eq!(open_step(&fx.lock()), None);
    let text = fx.lock_text();
    assert!(
        text.contains(
            "[environments.default.workers.shop-cart.fresh_agents]\n\"shop.cart\" = [\"Basket\"]\n"
        ),
        "{text}"
    );
}

/// #3565 (slice 6b, review): a source that stays in the build is pushed at its commit and never
/// at go-live. When it also takes in a context accepted fresh, its commit push records that
/// context's old data on that context's own script.
#[test]
fn a_staying_source_that_takes_in_a_fresh_context_records_it_at_its_commit() {
    let fx = Fixture::new("fresh-source");
    std::fs::write(fx.state.join("source"), "legacy").unwrap();
    std::fs::write(
        fx.proj.join("src/shop/web.bynk"),
        "context shop.web\n\nservice ping {\n\ton call(x: Int) -> Effect[Int] by Caller {\n\t\tEffect.pure(x)\n\t}\n}\n",
    )
    .unwrap();
    std::fs::write(
        fx.proj.join("src/shop/cart.bynk"),
        "context shop.cart\n\nagent Basket {\n\tkey id: String\n\n\tstore n: Cell[Int]\n\n\ton call current() -> Effect[Int] {\n\t\tn\n\t}\n}\n",
    )
    .unwrap();
    let manifest = std::fs::read_to_string(fx.proj.join("bynk.toml")).unwrap()
        + "\n[deploy.workers.legacy]\ncontexts = [\"shop.web\", \"shop.cart\"]\n";
    std::fs::write(fx.proj.join("bynk.toml"), manifest).unwrap();
    std::fs::write(
        fx.proj.join("bynk.deploy.lock"),
        "version = 1\n\n[environments.default.workers.legacy]\ndeployed = true\ncontexts = [\"shop.orders\", \"shop.web\"]\nscript = \"legacy\"\n\n[environments.default.workers.shop-cart]\ndeployed = true\ncontexts = [\"shop.cart\"]\nscript = \"shop-cart\"\n",
    )
    .unwrap();

    assert_eq!(fx.deploy_with(true, &["shop.cart"]), ExitCode::SUCCESS);
    assert_eq!(
        fx.pushes(),
        [
            "core wrangler.receive.toml",
            "legacy wrangler.commit.toml",
            "core wrangler.toml",
        ],
        "`legacy` is pushed at its commit only"
    );
    let text = fx.lock_text();
    assert!(
        text.contains(
            "[environments.default.workers.shop-cart.fresh_agents]\n\"shop.cart\" = [\"Basket\"]\n"
        ),
        "{text}"
    );
}

/// #4681: a finished move's source stays live on its commit version, which is no obstacle to
/// the next move: moving the context back (the receiver of the first move is the source of the
/// second, and the first move's source its receiver) is planned by the dry run and runs.
#[test]
fn a_finished_move_is_reversed_by_moving_the_context_back() {
    let fx = Fixture::new("reverse");
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    let first = fx.pushes().len();
    let lock = fx.lock();
    assert_eq!(lock.environments["default"].closed_moves.len(), 1);
    // The way back: no group, so `shop.orders` is its own Worker again.
    std::fs::write(
        fx.proj.join("bynk.toml"),
        "[project]\nname = \"moving\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
    )
    .unwrap();
    let (before, _) = fx.requests_since(0);
    let dry = fx.run(|o| {
        o.move_agent = vec!["shop.orders".into()];
        o.dry_run = true;
    });
    assert_eq!(dry, ExitCode::SUCCESS);
    assert_eq!(fx.pushes().len(), first, "a dry run pushes nothing");
    // It checked the Workers on the account (rather than taking the note's path), and passed.
    let (_, read) = fx.requests_since(before);
    assert!(
        read.iter()
            .any(|p| p.contains("/workers/scripts/shop-orders/deployments")),
        "{read:?}"
    );
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    assert_eq!(
        fx.pushes()[first..],
        [
            "shop-orders wrangler.receive.toml",
            "core wrangler.commit.toml",
            "shop-orders wrangler.toml",
        ]
    );
    let lock = fx.lock();
    assert_eq!(open_step(&lock), None);
    assert_eq!(lock.worker_of("default", "shop.orders"), "shop-orders");
    assert_eq!(lock.environments["default"].closed_moves.len(), 2);
    assert_eq!(
        account(&fx.state).namespaces,
        [("ns-counter".into(), "shop-orders".into(), "Counter".into())]
    );
}

/// #4681: a Worker live on the commit version of a move this ledger has no record of (under way
/// in another checkout) is refused before anything is pushed, by the dry run as by the run.
#[test]
fn a_move_over_a_worker_another_checkout_is_moving_is_refused_at_the_dry_run() {
    let fx = Fixture::new("elsewhere");
    let before = fx.lock_text();
    fx.interrupt_next_commit();
    assert_ne!(fx.deploy(true), ExitCode::SUCCESS);
    assert_eq!(open_step(&fx.lock()), Some(MoveStep::Committing));
    // This checkout's ledger is the one from before the move: the record is another's.
    std::fs::write(fx.proj.join("bynk.deploy.lock"), &before).unwrap();
    let pushed = fx.pushes().len();
    let (before, _) = fx.requests_since(0);
    let dry = fx.run(|o| {
        o.move_agent = vec!["shop.orders".into()];
        o.dry_run = true;
    });
    assert_eq!(dry, ExitCode::FAILURE);
    // The dry run's refusal is the live-version check's: it read `shop-orders`' live version and
    // its facts, the commit of a move this ledger does not know, and nothing else refused first.
    let (_, read) = fx.requests_since(before);
    assert!(
        read.iter()
            .any(|p| p.contains("/workers/scripts/shop-orders/versions/")),
        "{read:?}"
    );
    // And that check, run on its own against the same account, is the refusal: the commit
    // version of a move this ledger neither has under way nor remembers.
    let lock = fx.lock();
    let server = Server::start(fx.state.clone());
    let checked = crate::cloudflare::rest::seam::with(server.base.clone(), || {
        let rest =
            crate::cloudflare::rest::for_purpose("agent move", crate::migrate::SWEEP_TOKEN_NEEDS)
                .unwrap();
        super::move_apply::live_baselines(
            &super::move_apply::RestReads { rest },
            "default",
            &lock,
            &[crate::deploy::ledger::AgentMoveEntry {
                context: "shop.orders".into(),
                classes: vec!["Counter".into()],
                from_worker: "shop-orders".into(),
                from_script: "shop-orders".into(),
                to_worker: "core".into(),
                to_script: "core".into(),
            }],
        )
    });
    assert!(server.stop().is_empty());
    let (_, refusals) = checked.unwrap_or_else(|_| panic!("the account reads"));
    // Both Workers: the receiver on the move's phase 1, the source on its phase 2.
    let workers: Vec<&str> = refusals
        .iter()
        .map(|r| r.subject["worker"].as_str().unwrap())
        .collect();
    assert_eq!(workers, ["core", "shop-orders"], "{refusals:?}");
    for refusal in &refusals {
        assert_eq!(refusal.code, "bynk.deploy.move_interleaved");
        assert!(
            refusal.subject["move"]
                .as_str()
                .is_some_and(|m| !m.is_empty())
        );
        assert!(
            refusal.message.contains("under way in another checkout"),
            "{}",
            refusal.message
        );
    }
    assert_eq!(fx.deploy(true), ExitCode::FAILURE);
    assert_eq!(fx.pushes().len(), pushed, "nothing is pushed");
    let lock = fx.lock();
    assert_eq!(open_step(&lock), None, "and no move is recorded");
    assert!(lock.environments["default"].closed_moves.is_empty());
}

/// #4681: moves chained over the same Workers, each over a source left on an earlier move's
/// commit version: `shop-orders` → `core` → `core2` → `core`.
#[test]
fn moves_chained_over_earlier_moves_sources_each_run() {
    let fx = Fixture::new("chain");
    let group = |name: &str| {
        std::fs::write(
            fx.proj.join("bynk.toml"),
            format!(
                "[project]\nname = \"moving\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n\n[deploy.workers.{name}]\ncontexts = [\"shop.orders\"]\n"
            ),
        )
        .unwrap();
    };
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    for to in ["core2", "core"] {
        group(to);
        let pushed = fx.pushes().len();
        assert_eq!(fx.deploy(true), ExitCode::SUCCESS, "the move to {to}");
        assert_eq!(fx.pushes()[pushed..].len(), 3, "{:?}", fx.pushes());
        assert_eq!(fx.lock().worker_of("default", "shop.orders"), to);
        assert_eq!(
            account(&fx.state).namespaces,
            [("ns-counter".into(), to.into(), "Counter".into())]
        );
    }
    assert_eq!(fx.lock().environments["default"].closed_moves.len(), 3);
}

/// #4700 (Scratch run): move a context into a group and back, with a Ctrl-C at the commit and a
/// resume, and the caller's `BYNK_CALL_TO_SHOP__ORDERS` must be the callee's `BYNK_CALL_FROM_SHOP__WEB`
/// again. The edge's key names are per context, so after the way back each end already holds its
/// name; only the pair they were keyed against changed.
#[test]
fn a_move_back_leaves_the_caller_and_callee_holding_one_key() {
    let fx = Fixture::new("rekey");
    fx.with_a_caller();
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    let in_sync = |callee: &str| {
        let to = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
        // The callee verifies under either of two slots: a rotation puts the new key in the other.
        let held: Vec<Option<String>> = ["BYNK_CALL_FROM_SHOP__WEB", "BYNK_CALL_FROM2_SHOP__WEB"]
            .iter()
            .map(|name| fx.secret(callee, name))
            .collect();
        assert!(to.is_some(), "the caller holds no key");
        assert!(
            held.contains(&to),
            "the caller's key is not one {callee} verifies: {to:?} against {held:?}"
        );
    };
    in_sync("shop-orders");
    // Into the group, and back with the commit cut short.
    fx.group_orders(true);
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    in_sync("core");
    fx.group_orders(false);
    fx.interrupt_next_commit();
    assert_ne!(fx.deploy(true), ExitCode::SUCCESS);
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    assert_eq!(open_step(&fx.lock()), None);
    in_sync("shop-orders");
}

/// #4700: a plain deploy repairs an edge the ledger says was keyed against another Worker, with no
/// `--force`: here the caller's key was last set against `core`, as a ledger left by the move
/// into `core` records it, while `shop-orders` holds an older key.
#[test]
fn a_plain_deploy_rekeys_an_edge_whose_workers_changed() {
    let fx = Fixture::new("repair");
    fx.with_a_caller();
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    let before = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    // A plain deploy changes nothing while the ledger agrees.
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    assert_eq!(fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS"), before);
    // The ledger says the caller's key was set against `core`.
    let text = fx.lock_text();
    assert!(text.contains("shop-orders"), "{text}");
    let mut lock = fx.lock();
    lock.environments
        .get_mut("default")
        .unwrap()
        .edge_keyed
        .get_mut("shop-web")
        .unwrap()
        .insert("BYNK_CALL_TO_SHOP__ORDERS".into(), "core".into());
    std::fs::write(
        fx.proj.join("bynk.deploy.lock"),
        toml::to_string_pretty(&lock).unwrap(),
    )
    .unwrap();
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    let to = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    assert_ne!(to, before, "the plain deploy did not re-key the edge");
    let held: Vec<Option<String>> = ["BYNK_CALL_FROM_SHOP__WEB", "BYNK_CALL_FROM2_SHOP__WEB"]
        .iter()
        .map(|name| fx.secret("shop-orders", name))
        .collect();
    assert!(held.contains(&to), "{to:?} against {held:?}");
    // And the ledger agrees again, so the next plain deploy keeps it.
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    assert_eq!(fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS"), to);
}

/// #4700 review: two round trips inside the 15-day window. The second move back finds the callee's
/// slots holding one live and one retiring key, which a grace rotation refuses; leaving the edge
/// alone would keep the caller's key (neither slot's) refused, so the move writes it as a revoke does.
#[test]
fn a_second_round_trip_inside_the_window_still_leaves_one_key() {
    let fx = Fixture::new("rekey-twice");
    fx.with_a_caller();
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    for _ in 0..2 {
        fx.group_orders(true);
        assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
        fx.group_orders(false);
        assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    }
    let to = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    let held: Vec<Option<String>> = ["BYNK_CALL_FROM_SHOP__WEB", "BYNK_CALL_FROM2_SHOP__WEB"]
        .iter()
        .map(|name| fx.secret("shop-orders", name))
        .collect();
    assert!(
        to.is_some() && held.contains(&to),
        "{to:?} against {held:?}"
    );
}

/// The manifest with no `[deploy.workers]`: every context on its own Worker.
fn standalone_manifest(fx: &Fixture) {
    std::fs::write(
        fx.proj.join("bynk.toml"),
        "[project]\nname = \"moving\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
    )
    .unwrap();
}

/// The manifest with `shop.orders` in group `core`, as the fixture starts.
fn grouped_manifest(fx: &Fixture) {
    std::fs::write(
        fx.proj.join("bynk.toml"),
        "[project]\nname = \"moving\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n\n[deploy.workers.core]\ncontexts = [\"shop.orders\"]\n",
    )
    .unwrap();
}

/// #4671: a move stopped at its receive, then `bynk.toml` reverted so it no longer asks for the move:
/// `--cancel-move` still cancels, from the record, and closes it. The manifest on disk is not touched.
#[test]
fn a_cancel_works_from_the_record_when_the_manifest_no_longer_asks_for_the_move() {
    let fx = Fixture::new("cancel-reverted");
    fx.ctrl_c_during("other");
    assert_ne!(fx.deploy(true), ExitCode::SUCCESS);
    assert_eq!(open_step(&fx.lock()), Some(MoveStep::Receiving));
    standalone_manifest(&fx);
    let manifest = std::fs::read_to_string(fx.proj.join("bynk.toml")).unwrap();
    let pushed = fx.pushes().len();
    // A plain deploy is still refused: the manifest no longer asks for the move.
    assert_ne!(fx.deploy(false), ExitCode::SUCCESS);
    assert_eq!(fx.pushes().len(), pushed);
    // A dry run says what it would cancel and pushes nothing.
    let dry = fx.run(|o| {
        o.cancel_move = Some("shop.orders".into());
        o.dry_run = true;
    });
    assert_eq!(dry, ExitCode::SUCCESS);
    assert_eq!(fx.pushes().len(), pushed);
    let id = fx.lock().open_moves("default")[0].move_id.clone();
    let cancel = fx.run(|o| o.cancel_move = Some("shop.orders".into()));
    assert_eq!(cancel, ExitCode::SUCCESS);
    assert_eq!(fx.pushes()[pushed..], ["core wrangler.cancel.toml"]);
    let lock = fx.lock();
    assert_eq!(open_step(&lock), None);
    assert!(lock.environments["default"].closed_moves.contains(&id));
    assert!(fx.lock_text().starts_with("version = 1\n"));
    assert_eq!(
        std::fs::read_to_string(fx.proj.join("bynk.toml")).unwrap(),
        manifest
    );
    // The data never left the source.
    assert_eq!(
        account(&fx.state).namespaces,
        [("ns-counter".into(), "shop-orders".into(), "Counter".into())]
    );
}

/// #4671: the other direction: a move out of a group stopped at its receive, the manifest put back
/// to the group, and the cancel built from the record still cancels the standalone receiver.
#[test]
fn a_cancel_works_from_the_record_for_a_move_out_of_a_group() {
    let fx = Fixture::new("cancel-reverted-out");
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    let first = fx.pushes().len();
    standalone_manifest(&fx);
    fx.ctrl_c_during("other");
    assert_ne!(fx.deploy(true), ExitCode::SUCCESS);
    assert_eq!(open_step(&fx.lock()), Some(MoveStep::Receiving));
    // The manifest goes back to the group: it no longer asks for the move.
    grouped_manifest(&fx);
    let pushed = fx.pushes().len();
    assert_eq!(
        fx.run(|o| o.cancel_move = Some("shop.orders".into())),
        ExitCode::SUCCESS
    );
    assert_eq!(fx.pushes()[pushed..], ["shop-orders wrangler.cancel.toml"]);
    assert_eq!(open_step(&fx.lock()), None);
    assert!(fx.pushes().len() > first);
    assert_eq!(
        account(&fx.state).namespaces,
        [("ns-counter".into(), "core".into(), "Counter".into())]
    );
}

/// #4671: a source whose agents changed since the move was recorded is refused, not cancelled with a
/// variant that does not match the move.
#[test]
fn a_cancel_from_the_record_is_refused_when_the_agents_changed() {
    let fx = Fixture::new("cancel-changed");
    fx.ctrl_c_during("other");
    assert_ne!(fx.deploy(true), ExitCode::SUCCESS);
    standalone_manifest(&fx);
    std::fs::write(
        fx.proj.join("src/shop/orders.bynk"),
        format!("{ORDERS}\nagent Extra {{\n\tkey id: String\n\n\tstore n: Cell[Int]\n\n\ton call get() -> Effect[Int] {{\n\t\tn\n\t}}\n}}\n"),
    )
    .unwrap();
    let pushed = fx.pushes().len();
    assert_ne!(
        fx.run(|o| o.cancel_move = Some("shop.orders".into())),
        ExitCode::SUCCESS
    );
    assert_eq!(fx.pushes().len(), pushed);
    assert_eq!(open_step(&fx.lock()), Some(MoveStep::Receiving));
}

/// #4697: a cancel pushes the receivers alone, so an edge whose caller was not rebound to the
/// receiver is left as it is: no new key is minted for it and set on the receiver's end only.
/// The receive was cut short before `core`'s secrets landed (the upload is lost with the push), the
/// state in which the cancel used to re-key `shop-web → core`.
#[test]
fn a_cancel_leaves_the_keys_of_an_edge_it_abandons() {
    let fx = Fixture::new("cancel-keys");
    fx.with_a_caller();
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    let caller_key = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    assert!(caller_key.is_some());
    fx.group_orders(true);
    fx.ctrl_c_during("other");
    assert_ne!(fx.deploy(true), ExitCode::SUCCESS);
    assert_eq!(open_step(&fx.lock()), Some(MoveStep::Receiving));
    // The interrupted push's secrets never landed.
    let _ = std::fs::remove_dir_all(fx.state.join("secrets").join("core"));
    let cancel = fx.run(|o| o.cancel_move = Some("shop.orders".into()));
    assert_eq!(cancel, ExitCode::SUCCESS);
    assert_eq!(open_step(&fx.lock()), None);
    // Nothing was keyed for the abandoned edge: the caller's key is unchanged, and the receiver
    // holds no key for a caller that never reached it.
    assert_eq!(
        fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS"),
        caller_key
    );
    assert_eq!(fx.secret("core", "BYNK_CALL_FROM_SHOP__WEB"), None);
    assert!(
        fx.secret("shop-orders", "BYNK_CALL_FROM_SHOP__WEB")
            .is_some()
    );
}

/// #4696: a whole move reads the namespace listing at the start (the baselines), once to confirm the
/// commit and not again as the go-live gate, since the run has just confirmed it. (A run that resumes
/// at the go-live gate reads it again; the move_apply tests pin that.)
#[test]
fn a_whole_move_reads_the_namespace_listing_once_for_the_commit_and_the_go_live() {
    let fx = Fixture::new("reads");
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    let (_, requests) = fx.requests_since(0);
    let listings = requests
        .iter()
        .filter(|p| p.contains("/workers/durable_objects/namespaces"))
        .count();
    assert_eq!(listings, 2, "{requests:?}");
}

/// `held` is a slot of `worker`'s verifying keys (`BYNK_CALL_FROM_…` or the second slot).
fn callee_verifies(fx: &Fixture, worker: &str, key: &Option<String>) -> bool {
    ["BYNK_CALL_FROM_SHOP__WEB", "BYNK_CALL_FROM2_SHOP__WEB"]
        .iter()
        .any(|name| &fx.secret(worker, name) == key)
}

/// `shop.web` in its own group `front` (a Worker the caller moves to), or on its own Worker again.
fn group_web(fx: &Fixture, grouped: bool, orders_grouped: bool) {
    let mut tail = String::new();
    if grouped {
        tail.push_str("\n[deploy.workers.front]\ncontexts = [\"shop.web\"]\n");
    }
    if orders_grouped {
        tail.push_str("\n[deploy.workers.core]\ncontexts = [\"shop.orders\"]\n");
    }
    std::fs::write(
        fx.proj.join("bynk.toml"),
        format!("[project]\nname = \"moving\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n{tail}"),
    )
    .unwrap();
}

/// #4713: the lock keeps an `edge_keyed` record after the Worker it describes is dissolved, and a
/// move away, back and away again still re-keys the moved edge each time (a plain deploy between
/// keeps the keys).
#[test]
fn a_context_moved_away_back_and_away_again_is_rekeyed_each_leg() {
    let fx = Fixture::new("legs");
    fx.with_a_caller();
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    let first = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    fx.group_orders(true);
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    let away = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    assert_ne!(away, first);
    assert!(callee_verifies(&fx, "core", &away));
    // The dissolved `shop-orders` keeps its record, and its secret.
    let lock = fx.lock();
    assert!(
        lock.environments["default"]
            .edge_keyed
            .contains_key("shop-orders"),
        "{}",
        fx.lock_text()
    );
    fx.group_orders(false);
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    let back = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    assert_ne!(back, away);
    assert!(callee_verifies(&fx, "shop-orders", &back));
    // A plain deploy keeps what is set.
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    assert_eq!(fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS"), back);
    fx.group_orders(true);
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    let again = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    assert_ne!(again, back);
    assert!(callee_verifies(&fx, "core", &again));
}

/// #4713 review: both ends of an edge move in separate legs and come back in one run. The records
/// of the dissolved Workers are what show the pair changed: with them forgotten, the edge between the
/// two Workers that come back would keep two keys that no longer match, a 401. The caller `shop-web`
/// moves into `front`, the callee `shop-orders` into `core`, and both go back in one run.
#[test]
fn both_ends_moved_apart_and_back_in_one_run_are_rekeyed() {
    let fx = Fixture::new("both-ends");
    fx.with_a_caller();
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    let original = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    // The caller moves to `front`: the edge `front → shop-orders` is keyed.
    group_web(&fx, true, false);
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    // Then the callee moves to `core`: `front → core` is keyed.
    group_web(&fx, true, true);
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    // The old caller Worker still holds the key it had at the start.
    assert_eq!(fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS"), original);
    // Both come back in one run.
    group_web(&fx, false, false);
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    let to = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    assert_ne!(
        to, original,
        "the edge between the two returning Workers was kept"
    );
    assert!(
        callee_verifies(&fx, "shop-orders", &to),
        "{to:?} is not a key shop-orders verifies"
    );
}

/// #4696: before a move opens, the old script is given the new key beside the one it holds, so it
/// verifies a call signed with either from the moment the caller is rekeyed: directly, or forwarded
/// by the receiver. Nothing is marked retiring: the old key is still the caller's if the move is
/// cancelled, and may serve another context that stays on the source.
#[test]
fn the_old_source_verifies_the_new_key_before_the_caller_is_rekeyed() {
    let fx = Fixture::new("source-keys");
    fx.with_a_caller();
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    let old = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    assert!(old.is_some() && callee_verifies(&fx, "shop-orders", &old));
    let logged = fx.secret_log().len();
    fx.group_orders(true);
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    let new = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    assert_ne!(new, old, "the caller was rekeyed");
    // The receiver verifies the new key, and so does the old script, which also still verifies the old.
    assert!(callee_verifies(&fx, "core", &new));
    assert!(
        callee_verifies(&fx, "shop-orders", &new),
        "the source takes the new key"
    );
    assert!(
        callee_verifies(&fx, "shop-orders", &old),
        "and keeps the old one"
    );
    assert_eq!(fx.secret("shop-orders", "BYNK_CALL_UNTIL_SHOP__WEB"), None);
    assert_eq!(fx.secret("shop-orders", "BYNK_CALL_UNTIL2_SHOP__WEB"), None);
    // And the order: the source holds the new key before the caller's rebind writes it.
    let log = fx.secret_log();
    let at = |entry: &str| {
        log[logged..]
            .iter()
            .position(|l| l == entry)
            .unwrap_or_else(|| panic!("`{entry}` in {log:?}"))
    };
    assert!(
        at("shop-orders put BYNK_CALL_FROM2_SHOP__WEB")
            < at("shop-web put BYNK_CALL_TO_SHOP__ORDERS"),
        "{log:?}"
    );
}

/// #4696: a move cancelled part-way leaves the caller on the key it always had, which the old source
/// still verifies (no marker retires it), beside the new one it was given.
#[test]
fn a_cancelled_move_leaves_the_old_source_verifying_the_callers_key() {
    let fx = Fixture::new("source-keys-cancel");
    fx.with_a_caller();
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    let old = fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS");
    fx.group_orders(true);
    fx.ctrl_c_during("other");
    assert_ne!(fx.deploy(true), ExitCode::SUCCESS);
    assert_eq!(open_step(&fx.lock()), Some(MoveStep::Receiving));
    let cancel = fx.run(|o| o.cancel_move = Some("shop.orders".into()));
    assert_eq!(cancel, ExitCode::SUCCESS);
    assert_eq!(open_step(&fx.lock()), None);
    assert_eq!(fx.secret("shop-web", "BYNK_CALL_TO_SHOP__ORDERS"), old);
    assert!(
        callee_verifies(&fx, "shop-orders", &old),
        "the caller's key still verifies"
    );
    // Never retiring: nothing here turns into an outage when an instant passes.
    for marker in ["BYNK_CALL_UNTIL_SHOP__WEB", "BYNK_CALL_UNTIL2_SHOP__WEB"] {
        assert_eq!(fx.secret("shop-orders", marker), None, "{marker}");
    }
    // The move was given the new key ahead of the rebind, before it was cancelled.
    assert!(
        fx.secret_log()
            .iter()
            .any(|l| l == "shop-orders put BYNK_CALL_FROM2_SHOP__WEB")
    );
}

/// #4696 (review): a source that keeps running is left as it is. A second key written to it would
/// stay with nothing to clean it up, and its own edges' rotations would meet it. Only a dissolved
/// source, which is never called again, is given the new key ahead of the move.
#[test]
fn a_source_that_keeps_running_is_not_given_the_new_key() {
    let fx = Fixture::new("source-stays");
    std::fs::write(fx.state.join("source"), "legacy").unwrap();
    let orders = format!(
        "{ORDERS}\nservice ping {{\n\ton call(n: Int) -> Effect[Int] by Caller {{\n\t\tn\n\t}}\n}}\n"
    );
    std::fs::write(fx.proj.join("src/shop/orders.bynk"), orders).unwrap();
    std::fs::write(
        fx.proj.join("src/shop/web.bynk"),
        "context shop.web\n\nservice pong {\n\ton call(x: Int) -> Effect[Int] by Caller {\n\t\tEffect.pure(x)\n\t}\n}\n",
    )
    .unwrap();
    std::fs::write(
        fx.proj.join("src/shop/front.bynk"),
        "context shop.front\n\nconsumes shop.orders as Orders\n\nservice go {\n\ton call(n: Int) -> Effect[Int] by Caller {\n\t\tlet r <- Orders.ping(n)\n\t\tr\n\t}\n}\n",
    )
    .unwrap();
    let manifest = |orders_in: &str, legacy: &str| {
        format!(
            "[project]\nname = \"moving\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n\n[deploy.workers.legacy]\ncontexts = [{legacy}]\n{orders_in}"
        )
    };
    std::fs::write(
        fx.proj.join("bynk.toml"),
        manifest("", "\"shop.orders\", \"shop.web\""),
    )
    .unwrap();
    let _ = std::fs::remove_file(fx.proj.join("bynk.deploy.lock"));
    assert_eq!(fx.deploy(false), ExitCode::SUCCESS);
    let key = fx.secret("shop-front", "BYNK_CALL_TO_SHOP__ORDERS");
    assert!(key.is_some() && callee_verifies_front(&fx, "legacy", &key));
    // `shop.orders` moves out to `core`; `legacy` keeps `shop.web` and keeps running.
    std::fs::write(
        fx.proj.join("bynk.toml"),
        manifest(
            "\n[deploy.workers.core]\ncontexts = [\"shop.orders\"]\n",
            "\"shop.web\"",
        ),
    )
    .unwrap();
    assert_eq!(fx.deploy(true), ExitCode::SUCCESS);
    assert_ne!(
        fx.secret("shop-front", "BYNK_CALL_TO_SHOP__ORDERS"),
        key,
        "rekeyed"
    );
    // Nothing was written to `legacy` for the edge: it holds only the key it always did.
    assert_eq!(fx.secret("legacy", "BYNK_CALL_FROM2_SHOP__FRONT"), None);
    assert!(
        !fx.secret_log()
            .iter()
            .any(|l| l.starts_with("legacy put BYNK_CALL_FROM2")),
        "{:?}",
        fx.secret_log()
    );
}

/// `held` is the key `worker` holds for `shop.front` in either slot.
fn callee_verifies_front(fx: &Fixture, worker: &str, key: &Option<String>) -> bool {
    ["BYNK_CALL_FROM_SHOP__FRONT", "BYNK_CALL_FROM2_SHOP__FRONT"]
        .iter()
        .any(|name| &fx.secret(worker, name) == key)
}
