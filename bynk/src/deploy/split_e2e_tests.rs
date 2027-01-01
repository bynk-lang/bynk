//! #5131 (gradual deployments, slice 4b): a whole `bynk deploy --percentage`, end to end, with no
//! account, in the style of `move_e2e_tests`. The run is [`crate::deploy::run`] itself, from the
//! plan to the ledger. Two fakes stand in for Cloudflare:
//!
//! - **wrangler** is a shell script the run finds on its `PATH`. It keeps each Worker's
//!   deployments (`state/dep/<script>`, newest first) and each version's deploy facts
//!   (`state/facts/<version>`), and logs every call to `state/log`: a `deploy` is a new version at
//!   100%, `versions upload` is a new version at 0%, `versions deploy` a new deployment, and
//!   `deployments status` prints the newest.
//! - **the REST API** is a local server ([`crate::cloudflare::rest::seam`]) answering the plan's
//!   reads (the deployments and each version's facts) from those files.
//!
//! `shop.web` consumes `shop.orders`: two Workers, the callee first. The ledger and the account's
//! files are what the tests assert, with the log of wrangler calls.
//!
//! Unix: the fake wrangler is `sh`.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::facts::FACTS_VAR;
use super::ledger::{DeployLock, read_lock};
use super::move_e2e_tests::Tools;

const ORDERS: &str = "context shop.orders\n\nservice ping {\n\ton call(n: Int) -> Effect[Int] by Caller {\n\t\tBODY\n\t}\n}\n";
const WEB: &str = "context shop.web\n\nconsumes shop.orders as Orders\n\nservice go {\n\ton call(n: Int) -> Effect[Int] by Caller {\n\t\tlet r <- Orders.ping(n)\n\t\tBODY\n\t}\n}\n";

/// The fake account and the project: `root/proj`, the account's files in `root/state`.
struct Fixture {
    root: PathBuf,
    proj: PathBuf,
    state: PathBuf,
    wrangler: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "bynk-split-e2e-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (proj, state) = (root.join("proj"), root.join("state"));
        std::fs::create_dir_all(proj.join("src/shop")).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("bynk-pid"), std::process::id().to_string()).unwrap();
        std::fs::write(
            proj.join("bynk.toml"),
            "[project]\nname = \"splitting\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
        )
        .unwrap();
        let wrangler = root.join("wrangler");
        std::fs::write(
            &wrangler,
            format!(
                r#"#!/bin/sh
state='{state}'
w=$(basename "$PWD")
echo "$w: $*" >> "$state/log"
# Signal bynk alone: it runs in the test process, whose pid the fixture wrote down; a parent that
# is not that process (the harness) is never signalled.
signal_bynk() {{
  pid=$(cat "$state/bynk-pid")
  if [ "$pid" != "$PPID" ] || [ "$pid" -le 1 ]; then
    echo "refused to signal $pid (parent $PPID)" >> "$state/other"
    return
  fi
  kill -"$1" "$pid"
  sleep 1
}}
next() {{ n=$(cat "$state/n" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$state/n"; echo $n; }}
# A new deployment of script $1 holding versions $2 (`v1:90,v2:10`), made by trigger $3 with
# message $4 (`-` for none, spaces as `_`), newest first.
deployment() {{
  mkdir -p "$state/dep"; n=$(next)
  {{ echo "d$n $2 $3 $4"; cat "$state/dep/$1" 2>/dev/null; }} > "$state/dep/$1.new"
  mv "$state/dep/$1.new" "$state/dep/$1"
}}
facts_of() {{ for a in "$@"; do case "$a" in {facts}:*) printf '%s' "${{a#{facts}:}}" ;; esac; done; }}
case "$1" in
  whoami) exit 0 ;;
  secret)
    mkdir -p "$state/secrets/$w"
    if [ "$2" = put ]; then cat > "$state/secrets/$w/$3"; echo '[]'; exit 0; fi
    if [ "$2" = delete ]; then rm -f "$state/secrets/$w/$3"; exit 0; fi
    # A secret deleted behind the plan's back: from the `hide-secrets-from`th list on, wrangler
    # sees none, while the REST list the plan read still shows them.
    n=$(cat "$state/lists" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$state/lists"
    if [ -f "$state/fail-secrets-from" ] && [ "$n" -ge "$(cat "$state/fail-secrets-from")" ]; then echo "the account is unreachable" >&2; exit 1; fi
    if [ -f "$state/hide-secrets-from" ] && [ "$n" -ge "$(cat "$state/hide-secrets-from")" ]; then echo '[]'; exit 0; fi
    printf '['; sep=''
    for f in "$state/secrets/$w"/*; do
      [ -f "$f" ] || continue
      printf '%s{{"name":"%s","type":"secret_text"}}' "$sep" "$(basename "$f")"; sep=','
    done
    echo ']'; exit 0 ;;
  deploy)
    prev=''
    for a in "$@"; do
      if [ "$prev" = --secrets-file ]; then
        mkdir -p "$state/secrets/$w"
        {{ tr ',' '\n' < "$a"; echo; }} | sed 's/[{{}}" ]//g' | while IFS=: read -r k v; do
          [ -n "$k" ] && printf '%s' "$v" > "$state/secrets/$w/$k"
        done
      fi
      prev="$a"
    done
    v="v$(next)"; mkdir -p "$state/facts"; facts_of "$@" > "$state/facts/$v"
    deployment "$w" "$v:100" upload -; exit 0 ;;
  versions)
    if [ "$2" = upload ]; then
      if [ -f "$state/fail-upload-$w" ]; then echo "upload refused" >&2; exit 1; fi
      v="v$(next)"; mkdir -p "$state/facts"; facts_of "$@" > "$state/facts/$v"
      printf '{{"type":"wrangler-session"}}\n{{"type":"version-upload","version_id":"%s"}}\n' "$v" > "$WRANGLER_OUTPUT_FILE_PATH"
      exit 0
    fi
    # `versions deploy v1@90% v2@10% --name script --message m -y`
    spec=''; script=''; prev=''; msg='-'
    for a in "$@"; do
      case "$a" in *@*%) spec="$spec,$(echo "${{a%@*}}:${{a#*@}}" | tr -d '%')" ;; esac
      [ "$prev" = --name ] && script="$a"
      [ "$prev" = --message ] && msg=$(printf '%s' "$a" | tr ' ' '_')
      prev="$a"
    done
    if [ -f "$state/fail-deploy-$script" ]; then echo "the routing was refused" >&2; exit 1; fi
    deployment "$script" "${{spec#,}}" deployment "$msg"
    # A Ctrl-C that reaches bynk while the routing lands (the terminal signals the whole group).
    if [ -f "$state/ctrl-c-deploy-$script" ]; then rm "$state/ctrl-c-deploy-$script"; signal_bynk INT; fi
    exit 0 ;;
  deployments)
    script=''; prev=''
    for a in "$@"; do [ "$prev" = --name ] && script="$a"; prev="$a"; done
    # The account stops answering after its first read of a Worker, once `fail-status-<script>` is set.
    if [ -f "$state/fail-status-$script" ]; then
      n=$(cat "$state/status-n-$script" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$state/status-n-$script"
      if [ "$n" -ge 2 ]; then echo "the account is unreachable" >&2; exit 1; fi
    fi
    if [ ! -f "$state/dep/$script" ]; then echo "This Worker does not exist on your account. [code: 10007]" >&2; exit 1; fi
    read -r id spec _ < "$state/dep/$script"
    printf '{{"id":"%s","created_on":"2026-12-01T00:00:00Z","annotations":{{"workers/triggered_by":"upload"}},"versions":[' "$id"
    sep=''
    for pair in $(echo "$spec" | tr ',' ' '); do
      printf '%s{{"version_id":"%s","percentage":%s}}' "$sep" "${{pair%:*}}" "${{pair#*:}}"; sep=','
    done
    echo ']}}'; exit 0 ;;
  *) echo "$*" >> "$state/other"; exit 0 ;;
esac
"#,
                state = state.display(),
                facts = FACTS_VAR
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&wrangler, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fx = Fixture {
            root,
            proj,
            state,
            wrangler,
        };
        fx.sources("n", "r");
        fx
    }

    /// The two contexts' handler bodies: a change of either is a new build of its Worker.
    fn sources(&self, orders: &str, web: &str) {
        std::fs::write(
            self.proj.join("src/shop/orders.bynk"),
            ORDERS.replace("BODY", orders),
        )
        .unwrap();
        std::fs::write(
            self.proj.join("src/shop/web.bynk"),
            WEB.replace("BODY", web),
        )
        .unwrap();
    }

    fn lock(&self) -> DeployLock {
        read_lock(&self.proj.join("bynk.deploy.lock")).unwrap()
    }

    /// Every wrangler call so far, as `worker-dir: arguments`, in order.
    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.state.join("log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// The calls of one kind (`versions upload`, `versions deploy`), without their arguments'
    /// facts (a long JSON), so a test reads them as a list.
    fn calls(&self, kind: &str) -> Vec<String> {
        self.log()
            .into_iter()
            .filter(|line| line.contains(&format!(": {kind}")))
            .map(|line| line.split(" --var ").next().unwrap_or_default().to_string())
            .collect()
    }

    /// The newest deployment of `script` on the fake account: its versions and percentages.
    fn newest(&self, script: &str) -> String {
        deployments(&self.state, script)
            .first()
            .map(|(_, spec)| spec.clone())
            .unwrap_or_default()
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
        let tools = Tools {
            wrangler: self.wrangler.clone(),
        };
        let _signals = crate::stop::TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::stop::reset();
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
        let other = std::fs::read_to_string(self.state.join("other")).unwrap_or_default();
        assert!(other.is_empty(), "unexpected wrangler calls:\n{other}");
        code
    }

    fn deploy(&self) -> ExitCode {
        self.run(|_| {})
    }

    fn split(&self, percentage: u8) -> ExitCode {
        self.run(|opts| opts.percentage = Some(percentage))
    }

    fn promote(&self) -> ExitCode {
        self.run(|opts| opts.promote = true)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A script's deployments on the fake account, newest first: `(id, "v1:90,v2:10")`.
fn deployments(state: &Path, script: &str) -> Vec<(String, String)> {
    deployments_made(state, script)
        .into_iter()
        .map(|(id, spec, _, _)| (id, spec))
        .collect()
}

/// [`deployments`] with the trigger and the message each was made with (`None` for none).
fn deployments_made(state: &Path, script: &str) -> Vec<(String, String, String, Option<String>)> {
    std::fs::read_to_string(state.join("dep").join(script))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let (id, spec) = (fields.next()?, fields.next()?);
            let trigger = fields.next().unwrap_or("upload");
            let message = fields
                .next()
                .filter(|m| *m != "-")
                .map(|m| m.replace('_', " "));
            Some((
                id.to_string(),
                spec.to_string(),
                trigger.to_string(),
                message,
            ))
        })
        .collect()
}

/// The local fake REST API, answering from the account's files until stopped.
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
    let route = path.strip_prefix("/accounts/acct").unwrap_or(&path);
    let route = route.split('?').next().unwrap_or_default();
    let segments: Vec<&str> = route.trim_start_matches('/').split('/').collect();
    let (status, body, unknown) = match segments.as_slice() {
        ["workers", "scripts", script, "deployments"] => {
            let list = deployments_made(state, script);
            if list.is_empty() {
                (
                    404,
                    serde_json::json!({"success": false, "errors": [{"code": 10007, "message": "This Worker does not exist on your account."}]}),
                    false,
                )
            } else {
                let result: Vec<serde_json::Value> = list
                    .iter()
                    .map(|(id, spec, trigger, message)| {
                        let versions: Vec<serde_json::Value> = spec
                            .split(',')
                            .filter_map(|pair| pair.split_once(':'))
                            .map(|(v, p)| serde_json::json!({"version_id": v, "percentage": p.parse::<f64>().unwrap_or(0.0)}))
                            .collect();
                        serde_json::json!({"id": id, "created_on": "2026-12-01T00:00:00Z",
                            "annotations": {"workers/triggered_by": trigger, "workers/message": message},
                            "versions": versions})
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
        }
        ["workers", "scripts", _, "versions"] => (
            200,
            serde_json::json!({"success": true, "errors": [], "result": {"items": []}}),
            false,
        ),
        ["workers", "scripts", _, "versions", version] => {
            let facts = std::fs::read_to_string(state.join("facts").join(version)).ok();
            let bindings: Vec<serde_json::Value> = facts
                .filter(|text| !text.is_empty())
                .map(|text| serde_json::json!({"name": FACTS_VAR, "type": "plain_text", "text": text}))
                .into_iter()
                .collect();
            (
                200,
                serde_json::json!({"success": true, "errors": [], "result": {"resources": {"bindings": bindings}}}),
                false,
            )
        }
        ["workers", "scripts", script, "secrets"] => {
            let held: Vec<serde_json::Value> =
                std::fs::read_dir(state.join("secrets").join(script))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|f| serde_json::json!({"name": f.file_name().to_string_lossy(), "type": "secret_text"}))
                    .collect();
            (
                200,
                serde_json::json!({"success": true, "errors": [], "result": held}),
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

/// A first deploy asks the account about each Worker, by its name there, before it pushes one; a
/// redeploy, whose Workers the ledger records, doesn't ask.
#[test]
fn only_a_first_deploy_asks_whether_its_names_are_taken() {
    for (environment, suffix) in [("default", ""), ("staging", "-staging")] {
        let fx = Fixture::new("taken");
        let deploy = || fx.run(|opts| opts.environment = environment.into());
        assert_eq!(deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
        let asked = ["shop-orders", "shop-web"]
            .map(|name| format!("proj: deployments list --name {name}{suffix} --json"));
        let log = fx.log();
        assert_eq!(fx.calls("deployments list"), asked, "{log:?}");
        let first = |kind: &str| log.iter().position(|line| line.contains(kind));
        assert!(first(": deployments list") < first(": deploy "), "{log:?}");

        std::fs::write(fx.state.join("log"), "").unwrap();
        assert_eq!(deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
        assert!(fx.calls("deployments list").is_empty(), "{:?}", fx.log());
    }
}

/// A split of every Worker: each is uploaded and routed in dependency order, and the ledger records
/// each at the asked percentage with the candidate's contracts filed.
/// #5718: both ways of uploading a version name the commit in its message, and the split's
/// deployments keep the message `bynk revert` reads.
#[test]
fn a_plain_and_a_split_deploy_name_the_commit_they_were_built_from() {
    let fx = Fixture::new("commit");
    let git = |args: &[&str]| {
        let args = [
            &["-c", "user.name=t", "-c", "user.email=t@example.com"],
            args,
        ]
        .concat();
        super::commit::git(&fx.proj, &args).unwrap_or_else(|| panic!("git {args:?}"))
    };
    git(&["init", "--quiet"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--quiet",
        "-m",
        "one",
    ]);
    let head = git(&["rev-parse", "HEAD"]);
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    let plain = fx.calls("deploy ");
    assert_eq!(plain.len(), 2, "{plain:?}");
    let named = format!("--message bynk deploy commit {head}");
    assert!(plain.iter().all(|call| call.ends_with(&named)), "{plain:?}");
    let facts = |kind: &str, commit: &str| {
        let fact = format!("\"commit\":\"{commit}\"");
        let log = fx.log();
        log.iter()
            .filter(|line| line.contains(kind) && line.contains(&fact))
            .count()
    };
    assert_eq!(facts(": deploy", &head), 2, "{:?}", fx.log());

    fx.sources("n + 1", "r + 1");
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    let uploads = fx.calls("versions upload");
    assert_eq!(uploads.len(), 2, "{uploads:?}");
    let named = format!("--message bynk split commit {head}-dirty");
    assert!(
        uploads.iter().all(|call| call.ends_with(&named)),
        "{uploads:?}"
    );
    let dirty = format!("{head}-dirty");
    assert_eq!(facts(": versions upload", &dirty), 2, "{:?}", fx.log());
    let routes = fx.calls("versions deploy");
    assert!(
        routes
            .iter()
            .all(|call| call.contains("--message bynk split -y")),
        "{routes:?}"
    );
}

#[test]
fn a_split_uploads_and_routes_every_worker_in_order_and_records_it() {
    let fx = Fixture::new("whole");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    let (orders, web) = (fx.newest("shop-orders"), fx.newest("shop-web"));
    assert!(!orders.contains(','), "the stable alone: {orders}");
    fx.sources("n + 1", "r + 1");
    std::fs::write(fx.state.join("log"), "").unwrap();
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    let uploads = fx.calls("versions upload");
    assert_eq!(uploads.len(), 2, "{uploads:?}");
    assert!(uploads[0].starts_with("shop-orders:") && uploads[1].starts_with("shop-web:"));
    let routes = fx.calls("versions deploy");
    assert_eq!(routes.len(), 2, "{routes:?}");
    assert!(routes[0].contains("--name shop-orders") && routes[0].contains("@90%"));
    assert!(routes[1].contains("--name shop-web") && routes[1].contains("@10%"));
    // The account: each Worker's newest deployment is its stable at 90% and its candidate at 10%.
    let stable_orders = orders.trim_end_matches(":100");
    assert!(
        fx.newest("shop-orders")
            .starts_with(&format!("{stable_orders}:90,")),
        "{}",
        fx.newest("shop-orders")
    );
    assert!(fx.newest("shop-web").ends_with(":10"));
    // The ledger: both split at 10%, each with the candidate's build and contracts.
    let lock = fx.lock();
    let splits = lock.splits("default");
    assert_eq!(splits.len(), 2, "{splits:?}");
    for (worker, record) in splits {
        assert_eq!(record.percentage, 10, "{worker}");
        assert!(
            record.deployment.is_some() && record.build.is_some(),
            "{worker}"
        );
        assert!(!record.candidate.is_empty() && record.candidate != record.stable);
    }
    assert!(!splits["shop-orders"].contracts.is_empty());
    let _ = web;
}

/// A Worker that fails after an earlier one was split: the earlier stays split, the failed one is
/// as far as it got, and the next run carries on (no second upload for the first).
#[test]
fn a_failure_part_way_leaves_the_first_split_and_a_rerun_carries_on() {
    let fx = Fixture::new("partial");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.sources("n + 1", "r + 1");
    std::fs::write(fx.state.join("fail-upload-shop-web"), "").unwrap();
    assert_eq!(fx.split(10), ExitCode::FAILURE);
    let lock = fx.lock();
    let splits = lock.splits("default");
    assert_eq!(
        splits.keys().map(String::as_str).collect::<Vec<_>>(),
        ["shop-orders"],
        "only the first Worker is split"
    );
    assert_eq!(splits["shop-orders"].percentage, 10);
    let uploaded = fx.calls("versions upload").len();
    std::fs::remove_file(fx.state.join("fail-upload-shop-web")).unwrap();
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    let lock = fx.lock();
    assert_eq!(lock.splits("default").len(), 2);
    // The first Worker was not uploaded again: one more upload (the second Worker's) and its
    // earlier refused attempt.
    assert_eq!(fx.calls("versions upload").len(), uploaded + 1);
}

/// What the run printed as errors, so a test sees which refusal stopped it.
fn printed() -> Vec<String> {
    super::split_run::PRINTED.with(|p| p.borrow().clone())
}

/// The refusal entries a stopped Worker carried: their codes and facts.
fn entries() -> Vec<serde_json::Value> {
    super::split_run::ENTRIES.with(|e| e.borrow().clone())
}

/// Forget what an earlier run in this thread printed.
fn forget() {
    super::split_run::PRINTED.with(|p| p.borrow_mut().clear());
    super::split_run::ENTRIES.with(|e| e.borrow_mut().clear());
}

/// §13 item 8: the secrets are read again just before the upload. The plan and the migrations
/// saw the edge keys; wrangler's list, read again at the upload (the fifth `secret list` of the
/// run), no longer shows them: the Worker is refused as `bynk.split.secrets` before anything is
/// uploaded, by the re-read and not by the earlier decision of what the run would set.
#[test]
fn a_secret_gone_by_the_upload_refuses_the_worker_before_anything_is_uploaded() {
    let fx = Fixture::new("secrets");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.sources("n + 1", "r + 1");
    // Lists 3 and 4 are the run's reading of both Workers' secrets; the 5th is the re-read.
    std::fs::write(fx.state.join("hide-secrets-from"), "5").unwrap();
    forget();
    assert_eq!(fx.split(10), ExitCode::FAILURE);
    let said = printed();
    assert!(
        said.iter()
            .any(|l| l.starts_with("bynk.split.secrets:") && l.contains("lacks")),
        "{said:?}"
    );
    // The entry is the apply's own (`phase: apply`), found by the re-read of the secrets.
    let found = entries();
    assert!(
        found.iter().any(|e| e["code"] == "bynk.split.secrets"
            && e["phase"] == "apply"
            && e["worker"] == "shop-orders"),
        "{found:?}"
    );
    assert!(fx.calls("versions upload").is_empty(), "{:?}", fx.log());
    assert!(fx.calls("versions deploy").is_empty());
    assert!(fx.lock().splits("default").is_empty());
}

/// A secret list that cannot be read at the upload is refused with the cause, not assumed full.
#[test]
fn a_secret_list_that_fails_at_the_upload_is_refused_with_its_cause() {
    let fx = Fixture::new("secrets-unreadable");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.sources("n + 1", "r + 1");
    std::fs::write(fx.state.join("fail-secrets-from"), "5").unwrap();
    forget();
    assert_eq!(fx.split(10), ExitCode::FAILURE);
    let said = printed();
    assert!(
        said.iter().any(|l| l.starts_with("bynk.split.secrets:")
            && l.contains("could not be listed")
            && l.contains("the account is unreachable")),
        "{said:?}"
    );
    assert!(
        entries()
            .iter()
            .any(|e| e["code"] == "bynk.split.secrets" && e["phase"] == "apply"),
        "{:?}",
        entries()
    );
    assert!(fx.calls("versions upload").is_empty(), "{:?}", fx.log());
}

/// A Ctrl-C that arrives while the first Worker's routing lands: that Worker is split and
/// recorded, the second is never started, `bynk.split.partial` says so, and the run exits as
/// interrupted (130), never success. A re-run carries on with the second Worker only.
#[test]
fn a_ctrl_c_between_workers_stops_the_run_with_its_report_and_a_rerun_carries_on() {
    let fx = Fixture::new("ctrl-c");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.sources("n + 1", "r + 1");
    std::fs::write(fx.state.join("ctrl-c-deploy-shop-orders"), "").unwrap();
    forget();
    assert_eq!(fx.split(10), ExitCode::from(130));
    let said = printed();
    assert!(
        said.iter().any(|l| l.starts_with("bynk.split.partial:")
            && l.contains("Split: `shop-orders`")
            && l.contains("Untouched: `shop-web`")),
        "{said:?}"
    );
    let lock = fx.lock();
    assert_eq!(
        lock.splits("default")
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["shop-orders"]
    );
    assert_eq!(fx.calls("versions upload").len(), 1, "{:?}", fx.log());
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    assert_eq!(fx.lock().splits("default").len(), 2);
    assert_eq!(fx.calls("versions upload").len(), 2);
}

/// §8.1: a promotion makes each candidate its Worker's only version, callee first, with the
/// message the revert reads, and moves the record: the split is gone and the Worker's record is
/// the candidate's. Nothing is built, uploaded or pushed.
#[test]
fn a_promotion_makes_every_candidate_alone_and_moves_the_records() {
    let fx = Fixture::new("promote");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.sources("n + 1", "r + 1");
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    let candidates: Vec<String> = ["shop-orders", "shop-web"]
        .iter()
        .map(|w| {
            fx.newest(w)
                .split(',')
                .nth(1)
                .unwrap()
                .trim_end_matches(":10")
                .to_string()
        })
        .collect();
    let split_lock = fx.lock();
    let carried: Vec<_> = split_lock
        .splits("default")
        .iter()
        .map(|(w, r)| (w.clone(), r.clone()))
        .collect();
    std::fs::write(fx.state.join("log"), "").unwrap();
    assert_eq!(fx.promote(), ExitCode::SUCCESS, "{:?}", fx.log());
    let routes = fx.calls("versions deploy");
    assert_eq!(routes.len(), 2, "{routes:?}");
    assert!(
        routes[0].contains("--name shop-orders")
            && routes[0].contains(&format!("{}@100%", candidates[0]))
    );
    assert!(
        routes[1].contains("--name shop-web")
            && routes[1].contains(&format!("{}@100%", candidates[1]))
    );
    assert!(
        routes
            .iter()
            .all(|r| r.contains("--message bynk split promote"))
    );
    assert_eq!(fx.newest("shop-orders"), format!("{}:100", candidates[0]));
    assert_eq!(fx.newest("shop-web"), format!("{}:100", candidates[1]));
    assert!(fx.calls("versions upload").is_empty());
    let lock = fx.lock();
    assert!(
        lock.splits("default").is_empty(),
        "{:?}",
        lock.splits("default")
    );
    // Each Worker's record is the candidate's: its build, sampling rate, contracts and the rest.
    assert_eq!(carried.len(), 2);
    for (worker, split) in carried {
        let built = lock.recorded_built("default", &worker).unwrap();
        assert!(split.build.is_some());
        assert_eq!(built.build, split.build, "{worker}");
        assert_eq!(built.trace_sample, split.trace_sample, "{worker}");
        let (contracts, expects) = lock.live_contract_record("default", &worker).unwrap();
        assert_eq!(contracts, &split.contracts, "{worker}");
        assert_eq!(expects, &split.expects, "{worker}");
        assert_eq!(
            lock.live_foreign("default", &worker),
            Some(&split.foreign),
            "{worker}"
        );
        assert_eq!(
            lock.contract_owners_of("default", &worker),
            split.contract_owners,
            "{worker}"
        );
    }
}

/// The routing landed and the run could not read the account back: the account has moved, so the
/// partial report says the Worker is promoted but not yet recorded (not "still split"), and the
/// re-run records it from the account without deploying again.
#[test]
fn a_promotion_that_landed_but_was_not_confirmed_is_reported_as_unrecorded() {
    let fx = Fixture::new("promote-unconfirmed");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.sources("n + 1", "r + 1");
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    // The first read of `shop-web` in the promotion is the run's own; the next fails.
    std::fs::write(fx.state.join("fail-status-shop-web"), "").unwrap();
    forget();
    assert_eq!(fx.promote(), ExitCode::FAILURE);
    let said = printed();
    assert!(
        said.iter().any(|l| l.starts_with("bynk.split.partial:")
            && l.contains("Promoted: `shop-orders`")
            && l.contains("Already changed on the account, not yet recorded: `shop-web`")
            && !l.contains("Still split")),
        "{said:?}"
    );
    // The account has it; the ledger still records the split.
    assert!(
        fx.newest("shop-web").ends_with(":100"),
        "{}",
        fx.newest("shop-web")
    );
    assert_eq!(fx.lock().splits("default").len(), 1);
    std::fs::remove_file(fx.state.join("fail-status-shop-web")).unwrap();
    let deploys = fx.calls("versions deploy").len();
    assert_eq!(fx.promote(), ExitCode::SUCCESS, "{:?}", fx.log());
    assert_eq!(
        fx.calls("versions deploy").len(),
        deploys,
        "the re-run only records it"
    );
    assert!(fx.lock().splits("default").is_empty());
}

/// A promotion with no split is refused (`bynk.split.none`) and deploys nothing.
#[test]
fn a_promotion_with_no_split_is_refused_and_deploys_nothing() {
    let fx = Fixture::new("promote-none");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    std::fs::write(fx.state.join("log"), "").unwrap();
    assert_eq!(fx.promote(), ExitCode::FAILURE);
    assert!(fx.calls("versions deploy").is_empty(), "{:?}", fx.log());
}

/// The second Worker's promotion is refused: the first stays promoted, the second stays split at
/// its share, `bynk.split.partial` says so, and the re-run finishes the second only.
#[test]
fn a_promotion_that_fails_part_way_is_partial_and_the_rerun_finishes_it() {
    let fx = Fixture::new("promote-partial");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.sources("n + 1", "r + 1");
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    std::fs::write(fx.state.join("fail-deploy-shop-web"), "").unwrap();
    forget();
    assert_eq!(fx.promote(), ExitCode::FAILURE);
    let said = printed();
    assert!(
        said.iter().any(|l| l.starts_with("bynk.split.partial:")
            && l.contains("Promoted: `shop-orders`")
            && l.contains("Still split at the share they had: `shop-web`")),
        "{said:?}"
    );
    let lock = fx.lock();
    assert_eq!(
        lock.splits("default")
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["shop-web"]
    );
    std::fs::remove_file(fx.state.join("fail-deploy-shop-web")).unwrap();
    let before = fx.calls("versions deploy").len();
    assert_eq!(fx.promote(), ExitCode::SUCCESS, "{:?}", fx.log());
    assert_eq!(
        fx.calls("versions deploy").len(),
        before + 1,
        "only the second Worker is routed again"
    );
    assert!(fx.lock().splits("default").is_empty());
}

/// #5132: after a split and its promotion, the deployments the account lists (read as `bynk
/// revert` reads them, over REST) place the revert: the live version is the promoted candidate
/// and the target is the stable the promotion replaced, not a refusal naming `--to`.
#[test]
fn the_first_revert_after_a_promotion_goes_back_to_the_stable() {
    let fx = Fixture::new("promote-revert");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    let stable: Vec<String> = ["shop-orders", "shop-web"]
        .iter()
        .map(|w| fx.newest(w).trim_end_matches(":100").to_string())
        .collect();
    fx.sources("n + 1", "r + 1");
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    assert_eq!(fx.promote(), ExitCode::SUCCESS, "{:?}", fx.log());
    let server = Server::start(fx.state.clone());
    let located: Vec<_> = crate::cloudflare::rest::seam::with(server.base.clone(), || {
        let rest =
            crate::cloudflare::rest::for_purpose("revert", crate::migrate::SWEEP_TOKEN_NEEDS)
                .expect("the fake REST");
        ["shop-orders", "shop-web"]
            .iter()
            .map(|script| {
                let history = super::revert::rest_deployments(&rest, script).unwrap();
                super::revert::locate(&history, None, &|_| Ok(None))
            })
            .collect()
    });
    assert!(server.stop().is_empty());
    for (i, located) in located.into_iter().enumerate() {
        let located = located.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(located.target_version, stable[i], "the stable it replaced");
        assert_ne!(located.live_version, stable[i]);
    }
}

impl Fixture {
    /// `bynk deploy --yes --context NAME`, with the options `change` sets.
    fn run_context(&self, name: &str, change: impl FnOnce(&mut super::DeployOptions)) -> ExitCode {
        self.run(|opts| {
            opts.context = Some(name.to_string());
            change(opts);
        })
    }

    /// Split `shop.orders` alone, 10%, after a first deploy and an edit of both sources.
    fn with_orders_split(label: &str) -> Self {
        let fx = Fixture::new(label);
        assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
        fx.sources("n + 1", "r + 1");
        assert_eq!(
            fx.run_context("shop.orders", |o| o.percentage = Some(10)),
            ExitCode::SUCCESS,
            "{:?}",
            fx.log()
        );
        std::fs::write(fx.state.join("log"), "").unwrap();
        fx
    }

    /// The calls that push code: `deploy` and `versions upload`, which a refused run makes none of.
    fn pushes(&self) -> Vec<String> {
        self.log()
            .into_iter()
            .filter(|l| l.contains(": deploy ") || l.contains(": versions "))
            .collect()
    }
}

/// #5133 (§8.4, D5): a plain deploy while a Worker is split changes nothing and exits non-zero:
/// no push, no new deployment, and the split stays as it was.
#[test]
fn a_plain_deploy_while_a_worker_is_split_changes_nothing_and_exits_non_zero() {
    let fx = Fixture::with_orders_split("open-whole");
    let before = (fx.newest("shop-orders"), fx.newest("shop-web"));
    assert_eq!(fx.deploy(), ExitCode::FAILURE);
    assert_eq!(refused(), ["bynk.split.open"]);
    assert!(fx.pushes().is_empty(), "{:?}", fx.log());
    assert_eq!((fx.newest("shop-orders"), fx.newest("shop-web")), before);
    assert_eq!(fx.lock().splits("default").len(), 1);
    // `--context` of the split Worker is refused alike.
    assert_eq!(fx.run_context("shop.orders", |_| {}), ExitCode::FAILURE);
    assert_eq!(refused(), ["bynk.split.open"], "before any contract check");
    assert!(fx.pushes().is_empty(), "{:?}", fx.log());
    assert_eq!(fx.newest("shop-orders"), before.0);
    // A dry run of the whole project still succeeds and warns, so the plan predicts the refusal.
    assert_eq!(fx.run(|o| o.dry_run = true), ExitCode::SUCCESS);
}

/// #5285 (D9): a deploy that would set a secret on a split Worker is refused as `bynk.split.open`
/// and, after it, `bynk.split.secrets`, so the message names the secret as well as the split; no
/// secret is written and nothing is pushed. (`--force` here: `shop.orders` holds the edge keys a
/// deploy mints, so it has secrets to overwrite.)
#[test]
fn a_deploy_that_sets_a_secret_while_a_worker_is_split_is_refused_for_the_secret_too() {
    let fx = Fixture::with_orders_split("open-secret");
    let before = fx.newest("shop-orders");
    assert_eq!(fx.run(|o| o.force = true), ExitCode::FAILURE);
    assert_eq!(refused(), ["bynk.split.open", "bynk.split.secrets"]);
    assert!(fx.pushes().is_empty(), "{:?}", fx.log());
    assert!(
        fx.log().iter().all(|l| !l.contains("secret put")),
        "{:?}",
        fx.log()
    );
    assert_eq!(fx.newest("shop-orders"), before);
    assert_eq!(fx.lock().splits("default").len(), 1);
    // `--context` of the split Worker says the same.
    assert_eq!(
        fx.run_context("shop.orders", |o| o.force = true),
        ExitCode::FAILURE
    );
    assert_eq!(refused(), ["bynk.split.open", "bynk.split.secrets"]);
    assert!(fx.pushes().is_empty(), "{:?}", fx.log());
}

/// #5285 (D9): a `--secret` no Worker the run deploys declares is not this split Worker's secret
/// to refuse: the refusal is `bynk.split.open` alone.
#[test]
fn a_secret_the_split_worker_does_not_declare_is_refused_only_as_open() {
    let fx = Fixture::with_orders_split("open-other-secret");
    assert_eq!(
        fx.run(|o| o.secrets = vec!["NOT_ORDERS_KEY".to_string()]),
        ExitCode::FAILURE
    );
    assert_eq!(refused(), ["bynk.split.open"]);
    assert!(fx.pushes().is_empty(), "{:?}", fx.log());
}

/// §8.4: `--context` for a Worker that merely binds to the split one deploys normally when the
/// pair checks pass against both versions (here the candidate changes no contract).
#[test]
fn a_context_deploy_of_a_caller_of_a_split_worker_goes_ahead_when_the_pairs_pass() {
    let fx = Fixture::with_orders_split("open-caller");
    assert_eq!(
        fx.run_context("shop.web", |_| {}),
        ExitCode::SUCCESS,
        "{:?}",
        fx.log()
    );
    assert!(
        fx.log().iter().any(|l| l.starts_with("shop-web: deploy ")),
        "{:?}",
        fx.log()
    );
    assert_eq!(
        fx.lock().splits("default").len(),
        1,
        "the split is untouched"
    );
}

/// §6.2 extended (§8.4): the same deploy is refused when the candidate of the split Worker provides
/// a contract the caller was not compiled against, though the stable still does.
#[test]
fn a_context_deploy_of_a_caller_is_refused_against_the_candidates_contract() {
    let fx = Fixture::with_orders_split("open-caller-skew");
    // The candidate now provides `ping` under another hash than the caller expects.
    let path = fx.proj.join("bynk.deploy.lock");
    let mut lock = fx.lock();
    let mut record = lock.splits("default")["shop-orders"].clone();
    assert!(
        !record.contracts.is_empty(),
        "the split carries its contracts"
    );
    for hash in record.contracts.values_mut() {
        *hash = "deadbeef00000000".to_string();
    }
    lock.record_split("default", "shop-orders", record);
    super::ledger::write_lock(&path, &lock).unwrap();
    assert_eq!(fx.run_context("shop.web", |_| {}), ExitCode::FAILURE);
    assert_eq!(refused(), ["bynk.deploy.contract_skew"]);
    assert!(
        fx.log().iter().all(|l| !l.starts_with("shop-web: deploy ")),
        "{:?}",
        fx.log()
    );
}

/// The refusal codes the last run on this thread stopped with.
fn refused() -> Vec<String> {
    super::REFUSED.with(|r| r.borrow().clone())
}

/// The callee half: `shop.web` is split and its candidate was compiled against a contract the
/// callee does not provide (its `expects` in the ledger's split), though the stable's still match.
/// A `--context` deploy of the callee `shop.orders` is refused by the skew gate, not by the split.
#[test]
fn a_context_deploy_of_a_callee_is_refused_against_the_candidates_expects() {
    let fx = Fixture::new("open-callee-skew");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.sources("n + 1", "r + 1");
    assert_eq!(
        fx.run_context("shop.web", |o| o.percentage = Some(10)),
        ExitCode::SUCCESS,
        "{:?}",
        fx.log()
    );
    std::fs::write(fx.state.join("log"), "").unwrap();
    // Control: with the ledger as the split left it, the callee deploys (pairs pass both ways).
    // The candidate's `expects` now name a contract `shop.orders` does not provide.
    let path = fx.proj.join("bynk.deploy.lock");
    let mut lock = fx.lock();
    let mut record = lock.splits("default")["shop-web"].clone();
    assert!(!record.expects.is_empty(), "the split carries its expects");
    for services in record.expects.values_mut() {
        for hash in services.values_mut() {
            *hash = "deadbeef00000000".to_string();
        }
    }
    lock.record_split("default", "shop-web", record);
    super::ledger::write_lock(&path, &lock).unwrap();
    assert_eq!(fx.run_context("shop.orders", |_| {}), ExitCode::FAILURE);
    // Refused by the skew gate (its callee half), not by the split and not for another reason.
    assert_eq!(refused(), ["bynk.deploy.contract_skew"]);
    assert!(
        fx.log()
            .iter()
            .all(|l| !l.starts_with("shop-orders: deploy ")),
        "{:?}",
        fx.log()
    );
}

/// `shop.orders` providing `price` over a `Quote` and `shop.web` calling it. `NOTE` is the field
/// the candidate adds (or not) to the `Quote`: an optional one, a change `bynk` classifies as
/// compatible in both directions.
const QUOTE_ORDERS: &str = "context shop.orders {\n\texports transparent { Quote }\n\ttype Quote = { cents: Int NOTE_FIELD }\n\tservice price {\n\t\ton call(n: Int) -> Effect[Quote] by Caller {\n\t\t\tQuote { cents: n NOTE_VALUE }\n\t\t}\n\t}\n}\n";
const QUOTE_WEB: &str = "context shop.web {\n\tconsumes shop.orders as Orders\n\tservice go {\n\t\ton call(n: Int) -> Effect[Int] by Caller {\n\t\t\tlet q <- Orders.price(n)\n\t\t\tq.cents\n\t\t}\n\t}\n}\n";

impl Fixture {
    /// The orders contract with the optional `note` the candidate adds (`note`), or without it.
    fn quote_sources(&self, note: bool) {
        let (field, value) = if note {
            (", note: Option[String]", ", note: None")
        } else {
            ("", "")
        };
        std::fs::write(
            self.proj.join("src/shop/orders.bynk"),
            QUOTE_ORDERS
                .replace("NOTE_FIELD", field)
                .replace("NOTE_VALUE", value),
        )
        .unwrap();
        std::fs::write(self.proj.join("src/shop/web.bynk"), QUOTE_WEB).unwrap();
    }
}

/// D11(a) and (b), #5316: a project-wide split that changes a contract goes ahead. The callee
/// goes first and its candidate is built accepting the stable caller's hash; the caller's candidate
/// is uploaded with `BYNK_SPLIT_PINS` naming the callee's candidate, which the ledger records beside
/// the callee's `accepts`. A caller that is split alone against the same change is refused, and a
/// split that changes no contract pins nothing.
#[test]
fn a_project_wide_split_that_changes_a_contract_pins_the_candidate_caller() {
    let fx = Fixture::new("contract-pins");
    fx.quote_sources(false);
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    // The candidate gives `Quote` an optional `note`: a compatible change that changes the hash.
    fx.quote_sources(true);
    std::fs::write(fx.state.join("log"), "").unwrap();
    // The caller alone: its stable callee cannot learn the hash, so the plan refuses it, naming the
    // remedy, before anything is uploaded (a dry run says the same).
    assert_eq!(
        fx.run_context("shop.web", |o| {
            o.percentage = Some(10);
            o.dry_run = true
        }),
        ExitCode::FAILURE
    );
    assert_eq!(refused(), ["bynk.split.contract_callee_fixed"]);
    assert_eq!(
        fx.run_context("shop.web", |o| o.percentage = Some(10)),
        ExitCode::FAILURE
    );
    assert!(fx.calls("versions upload").is_empty(), "{:?}", fx.log());
    assert!(fx.lock().splits("default").is_empty());
    // Both together: the callee first.
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    let lock = fx.lock();
    let (orders, web) = (
        &lock.splits("default")["shop-orders"],
        &lock.splits("default")["shop-web"],
    );
    assert!(
        orders.pins.is_empty() && !orders.accepts.is_empty(),
        "{orders:?}"
    );
    assert_eq!(
        web.pins,
        BTreeMap::from([("shop-orders".to_string(), orders.candidate.clone())]),
        "the caller is pinned to the callee's candidate, and the record says so"
    );
    let uploads: Vec<String> = fx
        .log()
        .into_iter()
        .filter(|l| l.contains(": versions upload"))
        .collect();
    assert_eq!(uploads.len(), 2, "{uploads:?}");
    assert!(uploads[0].starts_with("shop-orders:") && !uploads[0].contains("BYNK_SPLIT_PINS"));
    assert!(
        uploads[1].starts_with("shop-web:")
            && uploads[1].contains(&format!(
                "BYNK_SPLIT_PINS:{{\"shop-orders\":\"{}\"}}",
                orders.candidate
            )),
        "{uploads:?}"
    );
    // A promote does not re-upload, so the promoted caller keeps the pins it was uploaded with
    // (D11-3 warns about it when the callee is split again, `bynk.split.pin_baked`).
    // A split that changes no contract pins nothing.
    assert_eq!(fx.promote(), ExitCode::SUCCESS, "{:?}", fx.log());
    std::fs::write(
        fx.proj.join("src/shop/web.bynk"),
        QUOTE_WEB.replace("q.cents", "q.cents + 1"),
    )
    .unwrap();
    std::fs::write(fx.state.join("log"), "").unwrap();
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    assert!(
        fx.log().iter().all(|l| !l.contains("BYNK_SPLIT_PINS")),
        "an unchanged edge is not pinned: {:?}",
        fx.log()
    );
    assert!(fx.lock().splits("default")["shop-web"].pins.is_empty());
}

/// #5133: `bynk revert` on split Workers, through the real account seam (REST reads and wrangler
/// calls to the fakes): each goes back to its stable by `versions deploy <stable>@100%` with the
/// revert message (never `rollback`), the split entries leave the ledger, and the account's newest
/// deployment is the stable alone.
#[test]
fn a_revert_puts_each_split_worker_back_to_its_stable() {
    use super::revert::{LiveAccount, RevertOptions, execute, plan};
    let fx = Fixture::new("revert-split");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    let stable: Vec<String> = ["shop-orders", "shop-web"]
        .iter()
        .map(|w| fx.newest(w).trim_end_matches(":100").to_string())
        .collect();
    fx.sources("n + 1", "r + 1");
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    std::fs::write(fx.state.join("log"), "").unwrap();
    let mut lock = fx.lock();
    let workers = lock.deployed_workers("default");
    let server = Server::start(fx.state.clone());
    let opts = RevertOptions {
        environment: "default".into(),
        ..RevertOptions::default()
    };
    let lock_path = fx.proj.join("bynk.deploy.lock");
    let mut done = Vec::new();
    let planned = crate::cloudflare::rest::seam::with(server.base.clone(), || {
        let rest =
            crate::cloudflare::rest::for_purpose("revert", crate::migrate::SWEEP_TOKEN_NEEDS)
                .expect("the fake REST");
        let tools = Tools {
            wrangler: fx.wrangler.clone(),
        };
        let probe = crate::probe::detect(
            &tools,
            "wrangler",
            crate::probe::DetectOpts {
                project_root: Some(&fx.proj),
                allow_npx: false,
                manager: None,
            },
        );
        let api = crate::cloudflare::Account::new(crate::cloudflare::Wrangler::new(
            &probe.provenance,
            &fx.proj,
        ));
        let account = LiveAccount { rest, api: &api };
        let now = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(4_000_000_000);
        let planned = plan(&account, &lock, &BTreeMap::new(), &workers, &opts, now).unwrap();
        assert!(planned.plan.ok, "{}", planned.plan.render(false));
        execute(
            &account, &planned, &mut lock, &lock_path, "default", &mut done,
        )
        .unwrap();
        planned
    });
    assert!(server.stop().is_empty());
    assert_eq!(done.len(), 2);
    assert_eq!(planned.plan.splits.len(), 2);
    let deploys = fx.calls("versions deploy");
    assert_eq!(deploys.len(), 2, "{deploys:?}");
    for (i, script) in ["shop-orders", "shop-web"].iter().enumerate() {
        let call = deploys
            .iter()
            .find(|c| c.contains(&format!("--name {script}")))
            .unwrap();
        assert!(call.contains(&format!("{}@100%", stable[i])), "{call}");
        assert!(call.contains("--message bynk revert"), "{call}");
        assert_eq!(fx.newest(script), format!("{}:100", stable[i]));
    }
    assert!(
        fx.log().iter().all(|l| !l.contains(": rollback")),
        "never a rollback: {:?}",
        fx.log()
    );
    assert!(fx.lock().splits("default").is_empty());
}

/// #5210: `bynk lock forget-split`, end to end through the same fakes. The ledger names the wrong
/// stable for one Worker (a disagreement `bynk revert` refuses, naming the command), the command
/// forgets that one record and writes nothing to the account, its plan names the version the
/// revert then deploys, and the revert goes back to the history's stable. A Worker whose record
/// agrees with the account has nothing to forget.
#[test]
fn forget_split_settles_a_disagreement_so_that_a_revert_goes_back_to_the_historys_stable() {
    use super::ledger::{SplitRecord, write_lock};
    use super::revert::{
        ForgetSplitOptions, LiveAccount, RevertOptions, execute, forget_split, plan,
    };
    let fx = Fixture::new("forget-split");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    let stable: Vec<String> = ["shop-orders", "shop-web"]
        .iter()
        .map(|w| fx.newest(w).trim_end_matches(":100").to_string())
        .collect();
    fx.sources("n + 1", "r + 1");
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());

    // The ledger comes to name the candidate as shop-orders' stable; shop-web's record is right.
    let lock_path = fx.proj.join("bynk.deploy.lock");
    let mut lock = fx.lock();
    let right = lock.splits("default")["shop-orders"].clone();
    assert_eq!(
        right.stable, stable[0],
        "the split is recorded as it was made"
    );
    lock.record_split(
        "default",
        "shop-orders",
        SplitRecord {
            stable: right.candidate.clone(),
            candidate: right.stable.clone(),
            ..right.clone()
        },
    );
    write_lock(&lock_path, &lock).unwrap();
    std::fs::write(fx.state.join("log"), "").unwrap();

    let forget_opts = |worker: &str, dry_run: bool| ForgetSplitOptions {
        environment: "default".into(),
        context: Some(worker.into()),
        by_worker: true,
        dry_run,
        yes: true,
        ..ForgetSplitOptions::default()
    };
    let revert_opts = RevertOptions {
        environment: "default".into(),
        context: Some("shop-orders".into()),
        by_worker: true,
        ..RevertOptions::default()
    };
    // One revert of shop-orders, planned and, when it is allowed, carried out. Returns the plan's
    // rendering and whether it was ok.
    let revert_orders = |lock: &mut super::DeployLock| {
        let tools = Tools {
            wrangler: fx.wrangler.clone(),
        };
        let probe = crate::probe::detect(
            &tools,
            "wrangler",
            crate::probe::DetectOpts {
                project_root: Some(&fx.proj),
                allow_npx: false,
                manager: None,
            },
        );
        let api = crate::cloudflare::Account::new(crate::cloudflare::Wrangler::new(
            &probe.provenance,
            &fx.proj,
        ));
        let rest =
            crate::cloudflare::rest::for_purpose("revert", crate::migrate::SWEEP_TOKEN_NEEDS)
                .expect("the fake REST");
        let account = LiveAccount { rest, api: &api };
        let now = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(4_000_000_000);
        let planned = plan(
            &account,
            lock,
            &BTreeMap::new(),
            &["shop-orders".to_string()],
            &revert_opts,
            now,
        )
        .unwrap();
        let rendered = planned.plan.render(false);
        if planned.plan.ok {
            execute(
                &account,
                &planned,
                lock,
                &lock_path,
                "default",
                &mut Vec::new(),
            )
            .unwrap();
        }
        (planned.plan.ok, rendered)
    };

    let server = Server::start(fx.state.clone());
    let would_deploy = crate::cloudflare::rest::seam::with(server.base.clone(), || {
        // (1) A revert refuses, and the refusal names the command that settles it.
        let mut lock = fx.lock();
        let (ok, text) = revert_orders(&mut lock);
        assert!(!ok, "{text}");
        assert!(
            text.contains("`bynk lock forget-split --worker shop-orders`"),
            "{text}"
        );
        assert!(!text.contains("bynk.deploy.lock"), "no hand edit: {text}");

        // (2) The plan says what a revert would then deploy.
        let read =
            super::revert::forget_split::read_plan(&fx.proj, &forget_opts("shop-orders", true))
                .unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(
            read.plan.history_stable.as_deref(),
            Some(stable[0].as_str())
        );
        assert_eq!(read.plan.revert_would.as_ref().unwrap().deploy, stable[0]);

        // (3) A dry run changes nothing; the real run forgets the one record.
        let before = std::fs::read_to_string(&lock_path).unwrap();
        assert_eq!(
            forget_split(&fx.proj, &forget_opts("shop-orders", true)),
            ExitCode::SUCCESS
        );
        assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), before);
        assert_eq!(
            forget_split(&fx.proj, &forget_opts("shop-orders", false)),
            ExitCode::SUCCESS
        );
        read.plan.revert_would.unwrap().deploy
    });
    assert!(
        fx.log().is_empty(),
        "the command writes nothing to the account: {:?}",
        fx.log()
    );
    let after = fx.lock();
    assert!(after.splits("default").get("shop-orders").is_none());
    assert!(
        after.splits("default").get("shop-web").is_some(),
        "only that Worker's record goes"
    );

    // (4) The same revert now succeeds, to the version the plan named, and only by `versions deploy`.
    crate::cloudflare::rest::seam::with(server.base.clone(), || {
        let mut lock = fx.lock();
        let (ok, text) = revert_orders(&mut lock);
        assert!(ok, "{text}");
    });
    assert_eq!(would_deploy, stable[0]);
    let deploys = fx.calls("versions deploy");
    assert_eq!(deploys.len(), 1, "{deploys:?}");
    assert!(
        deploys[0].contains(&format!("{}@100%", would_deploy)),
        "{deploys:?}"
    );
    assert_eq!(fx.newest("shop-orders"), format!("{}:100", stable[0]));

    // (5) shop-web's record agrees with the account: there is nothing to forget, and nothing moves.
    let lock_before = std::fs::read_to_string(&lock_path).unwrap();
    let log_before = fx.log();
    let refused = crate::cloudflare::rest::seam::with(server.base.clone(), || {
        forget_split(&fx.proj, &forget_opts("shop-web", false))
    });
    assert_eq!(refused, ExitCode::FAILURE);
    assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), lock_before);
    assert_eq!(fx.log(), log_before);
    assert!(server.stop().is_empty());
}

/// #5210: a split promoted outside bynk (`wrangler versions deploy <candidate>@100%`) leaves a
/// ledger record the account has moved past. An ordinary `bynk revert` would roll the code back
/// to clear it; `bynk lock forget-split` clears it, writes nothing to the account, and the plan
/// says how the split ended.
#[test]
fn forget_split_clears_a_split_promoted_outside_bynk_without_touching_the_account() {
    use super::revert::{ForgetSplitOptions, forget_split};
    let fx = Fixture::new("forget-promoted");
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.sources("n + 1", "r + 1");
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    let candidate = fx.lock().splits("default")["shop-orders"].candidate.clone();
    // Someone promotes the candidate with wrangler: a deployment of it alone, newest first.
    let file = fx.state.join("dep").join("shop-orders");
    let history = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        format!("d99 {candidate}:100 deployment -\n{history}"),
    )
    .unwrap();
    std::fs::write(fx.state.join("log"), "").unwrap();
    let opts = ForgetSplitOptions {
        environment: "default".into(),
        context: Some("shop-orders".into()),
        by_worker: true,
        yes: true,
        ..ForgetSplitOptions::default()
    };
    let server = Server::start(fx.state.clone());
    let plan = crate::cloudflare::rest::seam::with(server.base.clone(), || {
        let read = super::revert::forget_split::read_plan(&fx.proj, &opts)
            .unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(forget_split(&fx.proj, &opts), ExitCode::SUCCESS);
        read.plan
    });
    assert!(server.stop().is_empty());
    assert_eq!(plan.case, "promoted_outside_bynk");
    assert!(plan.revert_would.is_none());
    assert!(
        fx.log().is_empty(),
        "no call to the account: {:?}",
        fx.log()
    );
    assert_eq!(fx.newest("shop-orders"), format!("{candidate}:100"));
    let lock = fx.lock();
    assert!(lock.splits("default").get("shop-orders").is_none());
    assert!(lock.splits("default").get("shop-web").is_some());
}

/// Whether any text file under `dir` (outside `node_modules`) holds `needle`.
fn source_files_hold(dir: &Path, needle: &str) -> bool {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let path = entry.path();
            if path.file_name().is_some_and(|n| n == "node_modules") {
                return false;
            }
            if path.is_dir() {
                return source_files_hold(&path, needle);
            }
            std::fs::read_to_string(&path).is_ok_and(|text| text.contains(needle))
        })
}

impl Fixture {
    /// `bynk.contracts.lock` as the project holds it, or `None` without one.
    fn contracts_lock(&self) -> Option<String> {
        std::fs::read_to_string(self.proj.join("bynk.contracts.lock")).ok()
    }

    /// The contracts `shop.web` was compiled against, as the ledger recorded them at its deploy.
    fn web_expects(&self) -> String {
        self.lock()
            .live_expects("default")
            .find(|(worker, _)| *worker == "shop-web")
            .and_then(|(_, expects)| expects.cloned())
            .and_then(|e| e["shop.orders"].get("price").cloned())
            .expect("shop-web records the hash it expects")
    }

    /// A project with `shop.orders` and `shop.web` deployed, and the orders contract then changed
    /// compatibly (an optional `note`): the callee-only case of D11(a).
    fn with_changed_callee(label: &str) -> Self {
        let fx = Fixture::new(label);
        fx.quote_sources(false);
        assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
        fx.quote_sources(true);
        std::fs::write(fx.state.join("log"), "").unwrap();
        fx
    }
}

/// D11(a), #5315: the callee alone is split (`--context shop.orders`) with a compatible contract
/// change. Its candidate is built accepting the hash the stable caller sends: the ledger records
/// what the split added (and a dry run only says it would), `bynk.contracts.lock` gains it, the
/// candidate's built manifest carries it, one candidate is uploaded and routed, and nothing is
/// done to the caller. A promote then leaves the lock exactly as it is.
#[test]
fn the_callee_alone_splits_with_a_changed_contract_and_accepts_its_stable_callers() {
    let fx = Fixture::with_changed_callee("callee-accepts");
    let wanted = fx.web_expects();
    // A dry run reports the change and writes nothing.
    assert_eq!(
        fx.run_context("shop.orders", |o| {
            o.percentage = Some(10);
            o.dry_run = true
        }),
        ExitCode::SUCCESS,
        "{:?}",
        fx.log()
    );
    assert!(fx.contracts_lock().is_none(), "a dry run writes no lock");
    assert!(fx.lock().splits("default").is_empty());
    assert!(fx.calls("versions upload").is_empty());
    assert_eq!(
        fx.run_context("shop.orders", |o| o.percentage = Some(10)),
        ExitCode::SUCCESS,
        "{:?}",
        fx.log()
    );
    let lock = fx.lock();
    let record = &lock.splits("default")["shop-orders"];
    assert!(
        !record.candidate.is_empty() && record.percentage == 10,
        "{record:?}"
    );
    assert_eq!(
        record.accepts["shop.orders"]["price"],
        std::slice::from_ref(&wanted),
        "the split records exactly the hash the stable caller sends"
    );
    let contracts = fx.contracts_lock().expect("the split wrote the lock");
    assert!(
        contracts.contains("[accepts.\"shop.orders\"]") && contracts.contains("price"),
        "{contracts}"
    );
    // The candidate's built manifest carries the stable caller's hash.
    let manifest = super::config::read_contracts_manifest(
        &fx.proj
            .join(".bynk")
            .join("deploy")
            .join("workers")
            .join("shop-orders"),
    )
    .unwrap();
    assert_eq!(manifest.accepts["price"], std::slice::from_ref(&wanted));
    // And the emitted entry the candidate uploads checks a caller's hash against it: the hash the
    // stable caller sends is in the generated Worker's accepted contracts.
    let entry_dir = fx
        .proj
        .join(".bynk")
        .join("deploy")
        .join("workers")
        .join("shop-orders");
    assert!(
        source_files_hold(&entry_dir, &wanted),
        "the candidate's generated Worker carries {wanted}"
    );
    // One candidate for the callee, routed at 10%; nothing is done to the caller.
    let uploads = fx.calls("versions upload");
    assert_eq!(uploads.len(), 1, "{:?}", fx.log());
    assert!(
        uploads[0].starts_with("shop-orders: versions upload --tag bynk-")
            && uploads[0].ends_with("--message bynk split"),
        "{uploads:?}"
    );
    let deploys = fx.calls("versions deploy");
    assert_eq!(deploys.len(), 1, "{deploys:?}");
    assert!(
        deploys[0].contains("--name shop-orders") && deploys[0].contains("@10%"),
        "{deploys:?}"
    );
    assert!(
        fx.log()
            .iter()
            .all(|l| !l.starts_with("shop-web:") || l.contains("secret list")),
        "the caller is only read, never changed: {:?}",
        fx.log()
    );
    // A promote leaves the lock alone and drops the split entry (with its record of the accepts).
    let before = fx.contracts_lock();
    assert_eq!(
        fx.run_context("shop.orders", |o| o.promote = true),
        ExitCode::SUCCESS,
        "{:?}",
        fx.log()
    );
    assert_eq!(
        fx.contracts_lock(),
        before,
        "a promote does not touch the lock"
    );
    assert!(fx.lock().splits("default").is_empty());
}

/// D11(a): a split that stops after the candidate's build but before the upload leaves the ledger's
/// record of what it added (an entry with no candidate), and the lock holds the entry. Running it
/// again uploads and routes without adding the entry twice, and keeps the record.
#[test]
fn a_split_that_stops_before_the_upload_is_resumed_with_its_accepts_recorded_once() {
    let fx = Fixture::with_changed_callee("callee-accepts-resume");
    let wanted = fx.web_expects();
    std::fs::write(fx.state.join("fail-upload-shop-orders"), "").unwrap();
    assert_eq!(
        fx.run_context("shop.orders", |o| o.percentage = Some(10)),
        ExitCode::FAILURE,
        "{:?}",
        fx.log()
    );
    let lock = fx.lock();
    let pending = &lock.splits("default")["shop-orders"];
    assert!(
        pending.is_pending() && pending.percentage == 0,
        "{pending:?}"
    );
    assert_eq!(
        pending.accepts["shop.orders"]["price"],
        std::slice::from_ref(&wanted)
    );
    let held = fx
        .contracts_lock()
        .expect("the lock was written before the upload");
    std::fs::remove_file(fx.state.join("fail-upload-shop-orders")).unwrap();
    assert_eq!(
        fx.run_context("shop.orders", |o| o.percentage = Some(10)),
        ExitCode::SUCCESS,
        "{:?}",
        fx.log()
    );
    let lock = fx.lock();
    let record = &lock.splits("default")["shop-orders"];
    assert!(
        !record.is_pending() && record.percentage == 10,
        "{record:?}"
    );
    assert_eq!(record.accepts["shop.orders"]["price"], [wanted]);
    assert_eq!(fx.contracts_lock(), Some(held), "no entry was added twice");
}

/// D11(a): a run that stopped after the ledger write and before the lock write (the entry names
/// what the lock should hold; the lock holds nothing) carries on: the entry is written to the
/// lock and the record is kept as it was, not recorded twice.
#[test]
fn a_split_that_stopped_before_the_lock_write_writes_it_on_the_next_run() {
    use super::ledger::{SplitRecord, write_lock};
    let fx = Fixture::with_changed_callee("callee-accepts-before-lock");
    let wanted = fx.web_expects();
    let stable = fx
        .newest("shop-orders")
        .trim_end_matches(":100")
        .to_string();
    let mut lock = fx.lock();
    lock.record_split(
        "default",
        "shop-orders",
        SplitRecord {
            stable,
            accepts: BTreeMap::from([(
                "shop.orders".to_string(),
                BTreeMap::from([("price".to_string(), vec![wanted.clone()])]),
            )]),
            ..SplitRecord::default()
        },
    );
    write_lock(&fx.proj.join("bynk.deploy.lock"), &lock).unwrap();
    assert!(fx.contracts_lock().is_none());
    assert_eq!(
        fx.run_context("shop.orders", |o| o.percentage = Some(10)),
        ExitCode::SUCCESS,
        "{:?}",
        fx.log()
    );
    let lock = fx.lock();
    let record = &lock.splits("default")["shop-orders"];
    assert_eq!(record.accepts["shop.orders"]["price"], [wanted]);
    assert!(
        !record.is_pending() && record.percentage == 10,
        "{record:?}"
    );
    assert!(fx.contracts_lock().is_some_and(|c| c.contains("price")));
}

/// D11(a): reverting the callee's split takes out of `bynk.contracts.lock` the entry the split
/// added. The revert itself is `bynk revert`'s (#5133); this releases the lock after its execute.
#[test]
fn a_revert_removes_exactly_what_the_split_added_to_the_lock() {
    use super::revert::{LiveAccount, RevertOptions, execute, plan};
    let fx = Fixture::with_changed_callee("callee-accepts-revert");
    assert_eq!(
        fx.run_context("shop.orders", |o| o.percentage = Some(10)),
        ExitCode::SUCCESS,
        "{:?}",
        fx.log()
    );
    assert!(fx.contracts_lock().is_some_and(|c| c.contains("price")));
    let mut lock = fx.lock();
    let added = super::split_accepts::recorded_by_worker(&lock, "default", ["shop-orders"]);
    assert_eq!(added.len(), 1);
    let workers = vec!["shop-orders".to_string()];
    let server = Server::start(fx.state.clone());
    let opts = RevertOptions {
        environment: "default".into(),
        ..RevertOptions::default()
    };
    let lock_path = fx.proj.join("bynk.deploy.lock");
    let mut done = Vec::new();
    crate::cloudflare::rest::seam::with(server.base.clone(), || {
        let rest =
            crate::cloudflare::rest::for_purpose("revert", crate::migrate::SWEEP_TOKEN_NEEDS)
                .expect("the fake REST");
        let tools = Tools {
            wrangler: fx.wrangler.clone(),
        };
        let probe = crate::probe::detect(
            &tools,
            "wrangler",
            crate::probe::DetectOpts {
                project_root: Some(&fx.proj),
                allow_npx: false,
                manager: None,
            },
        );
        let api = crate::cloudflare::Account::new(crate::cloudflare::Wrangler::new(
            &probe.provenance,
            &fx.proj,
        ));
        let account = LiveAccount { rest, api: &api };
        let now = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(4_000_000_000);
        let planned = plan(&account, &lock, &BTreeMap::new(), &workers, &opts, now).unwrap();
        assert!(planned.plan.ok, "{}", planned.plan.render(false));
        execute(
            &account, &planned, &mut lock, &lock_path, "default", &mut done,
        )
        .unwrap();
    });
    assert!(server.stop().is_empty());
    let lines = super::split_accepts::release(&fx.proj, &lock, "default", &added);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("1 accepted contract(s) removed for shop-orders; commit it"),
        "{lines:?}"
    );
    assert!(
        fx.contracts_lock().is_none_or(|c| !c.contains("price")),
        "{:?}",
        fx.contracts_lock()
    );
}

impl Fixture {
    /// A split that stopped after the rebuild and before the upload: the ledger holds the pending
    /// entry (the stable and what it added), the lock holds that entry, and nothing was uploaded.
    fn with_pending_split(label: &str) -> Self {
        let fx = Fixture::with_changed_callee(label);
        std::fs::write(fx.state.join("fail-upload-shop-orders"), "").unwrap();
        assert_eq!(
            fx.run_context("shop.orders", |o| o.percentage = Some(10)),
            ExitCode::FAILURE,
            "{:?}",
            fx.log()
        );
        std::fs::remove_file(fx.state.join("fail-upload-shop-orders")).unwrap();
        assert!(fx.lock().splits("default")["shop-orders"].is_pending());
        std::fs::write(fx.state.join("log"), "").unwrap();
        fx
    }

    /// What the account's wrangler calls changed (a `versions deploy` or a `rollback`), since the
    /// log was last cleared.
    fn account_changes(&self) -> Vec<String> {
        self.log()
            .into_iter()
            .filter(|l| l.contains(": versions deploy") || l.contains(": rollback"))
            .collect()
    }
}

/// D11(a), #5315 review: `bynk revert` of a split that uploaded nothing drops the ledger's record
/// and the lock entries it added, and changes nothing on the account: it is never a rollback of the
/// healthy stable. With the Worker named and without.
#[test]
fn reverting_a_pending_split_changes_nothing_on_the_account_and_releases_the_lock() {
    use super::revert::{LiveAccount, RevertOptions, execute, plan};
    for named in [true, false] {
        let fx = Fixture::with_pending_split(if named {
            "pending-revert-named"
        } else {
            "pending-revert"
        });
        let stable = fx.newest("shop-orders");
        assert!(fx.contracts_lock().is_some_and(|c| c.contains("price")));
        let mut lock = fx.lock();
        let added = super::split_accepts::recorded_by_worker(&lock, "default", ["shop-orders"]);
        assert_eq!(added.len(), 1);
        // With no Worker named, a plain revert selects the Workers that have a split (§8.2).
        let workers: Vec<String> = if named {
            vec!["shop-orders".to_string()]
        } else {
            lock.splits("default").keys().cloned().collect()
        };
        let server = Server::start(fx.state.clone());
        let opts = RevertOptions {
            environment: "default".into(),
            ..RevertOptions::default()
        };
        let lock_path = fx.proj.join("bynk.deploy.lock");
        let mut done = Vec::new();
        crate::cloudflare::rest::seam::with(server.base.clone(), || {
            let rest =
                crate::cloudflare::rest::for_purpose("revert", crate::migrate::SWEEP_TOKEN_NEEDS)
                    .expect("the fake REST");
            let tools = Tools {
                wrangler: fx.wrangler.clone(),
            };
            let probe = crate::probe::detect(
                &tools,
                "wrangler",
                crate::probe::DetectOpts {
                    project_root: Some(&fx.proj),
                    allow_npx: false,
                    manager: None,
                },
            );
            let api = crate::cloudflare::Account::new(crate::cloudflare::Wrangler::new(
                &probe.provenance,
                &fx.proj,
            ));
            let account = LiveAccount { rest, api: &api };
            let now =
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(4_000_000_000);
            let planned = plan(&account, &lock, &BTreeMap::new(), &workers, &opts, now).unwrap();
            assert!(planned.plan.ok, "{}", planned.plan.render(false));
            execute(
                &account, &planned, &mut lock, &lock_path, "default", &mut done,
            )
            .unwrap();
        });
        assert!(server.stop().is_empty());
        assert!(
            fx.account_changes().is_empty(),
            "nothing on the account changes: {:?}",
            fx.log()
        );
        assert_eq!(fx.newest("shop-orders"), stable, "the stable still serves");
        assert!(fx.lock().splits("default").is_empty(), "the record is gone");
        let lines = super::split_accepts::release(&fx.proj, &lock, "default", &added);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            fx.contracts_lock().is_none_or(|c| !c.contains("price")),
            "the lock entry the split added is gone"
        );
    }
}

/// D11(a), #5315 review: `--promote` of a split that uploaded nothing is refused with a message that
/// is true (nothing was uploaded) and points to revert, and changes nothing.
#[test]
fn promoting_a_pending_split_is_refused_and_points_to_revert() {
    let fx = Fixture::with_pending_split("pending-promote");
    let before = fx.lock().splits("default")["shop-orders"].clone();
    assert_eq!(
        fx.run_context("shop.orders", |o| {
            o.promote = true;
            o.dry_run = true
        }),
        ExitCode::FAILURE
    );
    assert_eq!(refused(), ["bynk.split.none"]);
    assert_eq!(
        fx.run_context("shop.orders", |o| o.promote = true),
        ExitCode::FAILURE
    );
    let printed = super::split_run::PRINTED.with(|p| p.borrow().clone());
    assert!(
        printed
            .iter()
            .all(|l| !l.contains("uploaded but not routed")),
        "{printed:?}"
    );
    assert!(fx.account_changes().is_empty(), "{:?}", fx.log());
    assert_eq!(fx.lock().splits("default")["shop-orders"], before);
}

/// D11(b), #5331 review: once the callee is promoted, the pin its candidate caller was uploaded with
/// names the callee's only version, which is not stale: adjusting the caller goes ahead and keeps
/// the pin. A callee that was instead reverted leaves the pin naming a version no longer serving,
/// which stays `bynk.split.pin_stale`.
#[test]
fn a_candidate_caller_pinned_to_a_promoted_callee_can_still_be_adjusted() {
    let fx = Fixture::new("promoted-callee-pin");
    fx.quote_sources(false);
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.quote_sources(true);
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    let pinned = fx.lock().splits("default")["shop-web"].pins.clone();
    assert_eq!(pinned.len(), 1, "{pinned:?}");
    // The callee alone is promoted: its candidate is its only version.
    assert_eq!(
        fx.run_context("shop.orders", |o| o.promote = true),
        ExitCode::SUCCESS,
        "{:?}",
        fx.log()
    );
    assert!(fx.lock().splits("default").get("shop-orders").is_none());
    std::fs::write(fx.state.join("log"), "").unwrap();
    assert_eq!(
        fx.run_context("shop.web", |o| o.percentage = Some(50)),
        ExitCode::SUCCESS,
        "{:?}",
        fx.log()
    );
    let lock = fx.lock();
    let web = &lock.splits("default")["shop-web"];
    assert_eq!((web.percentage, &web.pins), (50, &pinned));
    assert!(
        fx.calls("versions upload").is_empty(),
        "an adjustment uploads nothing"
    );
}

/// D11(c), #5317: `bynk revert --worker <callee>` while a candidate caller is pinned to the callee's
/// candidate is refused with `bynk.revert.split_pinned`, naming the caller to revert first, and
/// changes nothing; reverting both together, or the caller first, is allowed.
#[test]
fn reverting_a_callee_a_candidate_caller_is_pinned_to_is_refused_naming_the_caller() {
    use super::revert::{LiveAccount, RevertOptions, plan};
    let fx = Fixture::new("split-pinned");
    fx.quote_sources(false);
    assert_eq!(fx.deploy(), ExitCode::SUCCESS, "{:?}", fx.log());
    fx.quote_sources(true);
    assert_eq!(fx.split(10), ExitCode::SUCCESS, "{:?}", fx.log());
    assert!(!fx.lock().splits("default")["shop-web"].pins.is_empty());
    std::fs::write(fx.state.join("log"), "").unwrap();
    let lock = fx.lock();
    let server = Server::start(fx.state.clone());
    let opts = RevertOptions {
        environment: "default".into(),
        ..RevertOptions::default()
    };
    let planned = |workers: &[&str]| {
        crate::cloudflare::rest::seam::with(server.base.clone(), || {
            let rest =
                crate::cloudflare::rest::for_purpose("revert", crate::migrate::SWEEP_TOKEN_NEEDS)
                    .expect("the fake REST");
            let tools = Tools {
                wrangler: fx.wrangler.clone(),
            };
            let probe = crate::probe::detect(
                &tools,
                "wrangler",
                crate::probe::DetectOpts {
                    project_root: Some(&fx.proj),
                    allow_npx: false,
                    manager: None,
                },
            );
            let api = crate::cloudflare::Account::new(crate::cloudflare::Wrangler::new(
                &probe.provenance,
                &fx.proj,
            ));
            let account = LiveAccount { rest, api: &api };
            let now =
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(4_000_000_000);
            let workers: Vec<String> = workers.iter().map(|w| w.to_string()).collect();
            plan(&account, &lock, &BTreeMap::new(), &workers, &opts, now).unwrap()
        })
    };
    let alone = planned(&["shop-orders"]);
    assert!(!alone.plan.ok);
    let text = alone.plan.render(false);
    assert!(
        text.contains("bynk.revert.split_pinned") || text.contains("is split and pinned"),
        "{text}"
    );
    assert!(
        text.contains("`shop-web`") && text.contains("revert that caller first"),
        "{text}"
    );
    // Together, the caller is reverted in the same run: allowed.
    let both = planned(&["shop-orders", "shop-web"]);
    assert!(both.plan.ok, "{}", both.plan.render(false));
    // The caller alone is allowed too.
    let caller = planned(&["shop-web"]);
    assert!(caller.plan.ok, "{}", caller.plan.render(false));
    assert!(server.stop().is_empty());
    assert!(
        fx.account_changes().is_empty(),
        "a plan changes nothing: {:?}",
        fx.log()
    );
}
