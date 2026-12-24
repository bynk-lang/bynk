//! The `bynk.cloudflare` binding against a real `workerd`, and the KV fake
//! against the platform (standard-library S2, #1952).
//!
//! `binding_behaviour.rs` tests `WorkersKv` against a fake `KVNamespace` built
//! from Cloudflare's documented contract. That only proves anything if the fake
//! and the platform agree. This test runs one Worker under `wrangler dev`, whose
//! Miniflare KV is the platform's own local implementation, and drives every
//! `Kv` operation through compiled Bynk handlers: `put`, `putTtl`, `get` (present
//! and absent), `list` by prefix (in key order), and `delete`. The answers are
//! the ones the fake gives. S4a (#1966) adds two derived instances
//! (`capability Sessions = Kv`, `capability PriceCache = Kv`): each is its own
//! namespace, so a key written through one is absent through the others.
//!
//! P4a (#2602) adds `WorkersD1`: statements through compiled Bynk handlers
//! against Miniflare's own D1, pinning the shape a blob column arrives in.
//!
//! P5 (#2323) adds `WorkersR2` the same way: every `R2` operation through
//! compiled Bynk handlers against Miniflare's own R2, including both
//! conditions of `putWith` failing as `None` and `list` paging past R2's 1000
//! objects a page. P5b (#2626) adds the streamed reads and writes (a wrong
//! declared size faulting, nothing stored) and multipart uploads (completed
//! from the handle in a later request; R2's minimum part size) to the same
//! smoke.
//!
//! The same toolchain skip and `BYNK_REQUIRE_WORKERD` gate as the events smokes;
//! see `wrangler/mod.rs` for why each exists. Teardown is the shared
//! [`wrangler::Wrangler`]'s process-group stop.

#[path = "../require/mod.rs"]
mod require;
#[path = "../tools/mod.rs"]
mod tools;
#[path = "../wrangler/mod.rs"]
mod wrangler;

use std::fs;
use std::io::{Read, Write};

/// #4578: a socket `read` may return `ErrorKind::Interrupted` (`EINTR`) when a signal arrives while it
/// waits, which says nothing about the connection. `read_some` reads again, as `Read::read_to_end` and
/// `read_exact` do, so a signal under load is not taken for the peer closing or for a failure.
trait ReadSome: Read {
    fn read_some(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            match self.read(buf) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                other => return other,
            }
        }
    }
}

impl<R: Read + ?Sized> ReadSome for R {}
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const REQUIRE_ENV: &str = "BYNK_REQUIRE_WORKERD";

const SOURCE: &str = "context kv.smoke

consumes bynk.cloudflare { Kv, KvPut, KvGet, KvList, KvExpiration }

capability Sessions = Kv
capability PriceCache = Kv

service api from http {
\ton GET(\"/put/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Kv {
\t\tlet _ <- Kv.put(key, value)
\t\tOk(\"put\")
\t}

\ton GET(\"/ttl/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Kv {
\t\tlet _ <- Kv.putTtl(key, value, 2.minutes)
\t\tOk(\"ttl\")
\t}

\ton GET(\"/get/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Kv {
\t\tlet found <- Kv.get(key)
\t\tmatch found {
\t\t\tSome(v) => Ok(v)
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/delete/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Kv {
\t\tlet _ <- Kv.delete(key)
\t\tOk(\"deleted\")
\t}

\ton GET(\"/list/:prefix\") (prefix: String) -> Effect[HttpResult[List[String]]] by Visitor given Kv {
\t\tlet keys <- Kv.list(Some(prefix))
\t\tOk(keys)
\t}

\ton GET(\"/sessions/put/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Sessions {
\t\tlet _ <- Sessions.put(key, value)
\t\tOk(\"put\")
\t}

\ton GET(\"/sessions/get/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Sessions {
\t\tlet found <- Sessions.get(key)
\t\tmatch found {
\t\t\tSome(v) => Ok(v)
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/prices/get/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given PriceCache {
\t\tlet found <- PriceCache.get(key)
\t\tmatch found {
\t\t\tSome(v) => Ok(v)
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/meta/put/:key/:who\") (key: String, who: String) -> Effect[HttpResult[String]] by Visitor given Kv {
\t\tlet _ <- Kv.putWith(key, \"v\", KvPut { expiration: After(5.minutes), metadata: Map.empty().insert(\"user\", who) })
\t\tOk(\"put\")
\t}

\ton GET(\"/meta/get/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Kv {
\t\tlet found <- Kv.getWith(key, KvGet { cacheTtl: Some(30.seconds) })
\t\tmatch found {
\t\t\tSome(e) => Ok(\"\\(e.value) \\(e.metadata.get(\"user\").getOrElse(\"?\"))\")
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/bytes/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Sessions {
\t\tlet _ <- Sessions.putBytes(key, Bytes.fromHex(\"00ff07\").getOrElse(Bytes.empty()), KvPut { expiration: Never, metadata: Map.empty() })
\t\tlet back <- Sessions.getBytes(key)
\t\tmatch back {
\t\t\tSome(b) => Ok(b.toHex())
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/pages/:prefix\") (prefix: String) -> Effect[HttpResult[String]] by Visitor given Kv {
\t\tlet first <- Kv.listPage(KvList { prefix: Some(prefix), cursor: None, limit: Some(2) })
\t\tlet second <- Kv.listPage(KvList { prefix: Some(prefix), cursor: first.cursor, limit: Some(2) })
\t\tlet expiring = first.keys.filter((k) => k.expiration.isSome()).length()
\t\tOk(\"\\(first.keys.length()) \\(first.cursor.isSome()) \\(second.keys.length()) \\(second.cursor.isSome()) \\(expiring)\")
\t}
}
";

fn skip(reason: &str) -> bool {
    if require::is_required(REQUIRE_ENV) {
        panic!("{REQUIRE_ENV} is set but {reason}");
    }
    eprintln!("\n!!! BINDING (WORKERD) SKIPPED !!!\n{reason}\n");
    true
}

/// `GET path` on `port`, as `(status, body)`.
fn get(port: u16, path: &str) -> Result<(u16, String), String> {
    let addr = format!("127.0.0.1:{port}");
    let mut stream = std::net::TcpStream::connect_timeout(
        &addr.parse().map_err(|e| format!("{e}"))?,
        Duration::from_secs(2),
    )
    .map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .map_err(|e| e.to_string())?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|e| e.to_string())?;
    let status = response
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("unparseable response: {response:?}"))?;
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    Ok((status, body))
}

fn read_log(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| format!("<could not read {path:?}: {e}>"))
}

/// Each of `steps` (`(path, status, body)`, an empty body not being compared)
/// against the Worker on `port`: what it answered, beside what was expected.
fn check_steps(port: u16, steps: &[(&str, u16, &str)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (path, status, body) in steps {
        match get(port, path) {
            Ok((s, b)) if s == *status && (body.is_empty() || b.trim() == *body) => {}
            Ok((s, b)) => failures.push(format!("{path}: {s} {b:?}, expected {status} {body}")),
            Err(e) => failures.push(format!("{path}: {e}")),
        }
    }
    failures
}

/// One Worker under `wrangler dev`, driven over HTTP. `source` is a context
/// named `<ctx>.smoke` in the project `<project>`, which must answer `GET
/// <boot>` once up; `drive` talks to it on its port and returns what the
/// platform answered differently from the contract. The Worker and its
/// inspector take ports the operating system says are free. The
/// disagreements with the wrangler log, or `None` when the smoke was skipped.
fn run_smoke(
    project: &str,
    ctx: &str,
    source: &str,
    boot: &str,
    drive: &dyn Fn(u16) -> Vec<String>,
) -> Option<(Vec<String>, String)> {
    run_smoke_with(project, ctx, source, &[], &|_| None, boot, &[], drive)
}

/// [`run_smoke`] with `files` (project-relative path, content) written into
/// the project beside the source, and `prepare` run on the compiled Worker's
/// directory before `wrangler dev` starts; a `Some` from it is a failure that
/// stops the smoke. `env` is set on `wrangler dev`'s own environment (and
/// nowhere else), as `bynk dev` sets a Hyperdrive binding's local connection
/// string (#3319).
#[allow(clippy::too_many_arguments)]
pub(super) fn run_smoke_with(
    project: &str,
    ctx: &str,
    source: &str,
    files: &[(&str, &str)],
    prepare: &dyn Fn(&std::path::Path) -> Option<String>,
    boot: &str,
    env: &[(&str, &str)],
    drive: &dyn Fn(u16) -> Vec<String>,
) -> Option<(Vec<String>, String)> {
    run_smoke_awaiting(project, ctx, source, files, prepare, boot, env, &[], drive)
}

/// How long the wrangler log is given to hold the lines a smoke asserts on
/// (#4479): `wrangler dev` prints a Worker's console asynchronously, so a log
/// read the instant the last request was answered can lack lines the Worker
/// has already written, most of all on a loaded machine.
const LOG_DEADLINE: Duration = Duration::from_secs(60);

/// The wrangler log at `path`, once it holds every one of `lines` or after
/// [`LOG_DEADLINE`] (the caller's own assertion then names the missing line).
fn read_log_awaiting(path: &Path, lines: &[&str]) -> String {
    let deadline = Instant::now() + LOG_DEADLINE;
    loop {
        let log = read_log(path);
        if lines.iter().all(|line| log.contains(line)) || Instant::now() > deadline {
            return log;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// #4578: the scratch directory of one smoke run. It is named by the project and the process, and
/// by a count of the runs so far, because two tests can run the same project name (`q-smoke` is
/// in this file and in `pass_through_workerd`) in the one test process: with a name that was not
/// unique each one deleted the other's directory, `wrangler.log` included, when it started and
/// when it finished, and the test that lost never saw wrangler log anything.
fn scratch_dir(project: &str) -> std::path::PathBuf {
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    std::env::temp_dir().join(format!(
        "bynk-binding-workerd-{project}-{}-{}",
        std::process::id(),
        RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

/// [`run_smoke_with`] that, after `drive`, waits for the wrangler log to hold
/// each of `awaits` before it reads the log back.
#[allow(clippy::too_many_arguments)]
fn run_smoke_awaiting(
    project: &str,
    ctx: &str,
    source: &str,
    files: &[(&str, &str)],
    prepare: &dyn Fn(&std::path::Path) -> Option<String>,
    boot: &str,
    env: &[(&str, &str)],
    awaits: &[&str],
    drive: &dyn Fn(u16) -> Vec<String>,
) -> Option<(Vec<String>, String)> {
    if !tools::tool_exists("npx") && skip("`npx` is not on PATH") {
        return None;
    }
    if !tools::tool_exists("node") && skip("`node` is not on PATH") {
        return None;
    }

    let tmp = scratch_dir(project);
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join(format!("proj/src/{ctx}"))).unwrap();
    fs::write(
        tmp.join("proj/bynk.toml"),
        format!(
            "[project]\nname = \"{project}\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.given.parameters\", \"bynk.crypto\", \"bynk.email\", \"bynk.cloudflare.R2\", \"bynk.cloudflare.Tcp\", \"bynk.cloudflare.RateLimit\", \"bynk.cloudflare.Queue\", \"bynk.cloudflare.Analytics\", \"bynk.cloudflare.Version\", \"bynk.cloudflare.StoredSecret\", \"bynk.cloudflare.Email\", \"bynk.cloudflare.Ai\", \"bynk.cloudflare.Postgres\", \"bynk.cloudflare.MySql\", \"bynk.sql.typed\", \"bynk.Fetch.sendWith\", \"bynk.Fetch.receiveBytes\", \"bynk.Fetch.sendBytes\", \"bynk.Fetch.receiveStream\", \"bynk.Fetch.sendStream\", \"bynk.cloudflare.Kv.getWith\", \"bynk.cloudflare.Kv.putWith\", \"bynk.cloudflare.Kv.getBytes\", \"bynk.cloudflare.Kv.putBytes\", \"bynk.cloudflare.Kv.listPage\", \"bynk.http.rest\"]\n"
        ),
    )
    .unwrap();
    fs::write(tmp.join(format!("proj/src/{ctx}/smoke.bynk")), source).unwrap();
    for (path, content) in files {
        let path = tmp.join("proj").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let compiled = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .args(["compile", "--target", "workers", "--emit", "js", "-o"])
        .arg(tmp.join("out"))
        .arg(tmp.join("proj"))
        .output()
        .expect("run bynk");
    assert!(
        compiled.status.success(),
        "the {project} smoke does not compile:\n{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let dir = tmp.join(format!("out/workers/{project}"));
    assert!(
        dir.join("index.js").is_file() && dir.join("wrangler.toml").is_file(),
        "expected out/workers/{project} — context dasherisation changed?"
    );

    if let Some(failure) = prepare(&dir) {
        let _ = fs::remove_dir_all(&tmp);
        return Some((vec![failure], String::new()));
    }

    let [port, inspector_port] = wrangler::ports::free_ports();
    let log_path = tmp.join("wrangler.log");
    let out_log = fs::File::create(&log_path).unwrap();
    let err_log = out_log.try_clone().unwrap();
    let spawned = wrangler::Wrangler::spawn(
        wrangler::npx()
            .args([
                "dev",
                "--port",
                &port.to_string(),
                "--inspector-port",
                &inspector_port.to_string(),
            ])
            .envs(env.iter().copied())
            .current_dir(&dir)
            .stdout(Stdio::from(out_log))
            .stderr(Stdio::from(err_log)),
        &tmp.join("registry"),
    );
    let Ok(server) = spawned else {
        skip("could not launch npx");
        return None;
    };

    if let Err(why) = wrangler::wait_until_ready(&log_path, port, &|| get(port, boot).is_ok()) {
        let log = read_log(&log_path);
        drop(server);
        skip(&format!(
            "{why} (likely no network to provision {})\n--- wrangler log ---\n{log}",
            wrangler::SPEC
        ));
        return None;
    }

    let failures = drive(port);
    let log = read_log_awaiting(&log_path, awaits);
    drop(server);
    let _ = fs::remove_dir_all(&tmp);
    Some((failures, log))
}

#[test]
fn workers_kv_round_trips_on_workerd() {
    // Each step, then what the platform answered, beside what the fake answers.
    let steps: &[(&str, u16, &str)] = &[
        ("/put/user:2/b", 200, r#""put""#),
        ("/put/user:1/a", 200, r#""put""#),
        ("/ttl/user:3/c", 200, r#""ttl""#),
        ("/put/order:1/z", 200, r#""put""#),
        ("/get/user:1", 200, r#""a""#),
        ("/get/user:3", 200, r#""c""#),
        ("/get/absent", 404, ""),
        ("/list/user:", 200, r#"["user:1","user:2","user:3"]"#),
        ("/delete/user:1", 200, r#""deleted""#),
        ("/get/user:1", 404, ""),
        ("/delete/never-there", 200, r#""deleted""#),
        ("/list/user:", 200, r#"["user:2","user:3"]"#),
        ("/list/nothing:", 200, "[]"),
        // S4a (#1966): three namespaces, not one.
        ("/sessions/put/user:2/s", 200, r#""put""#),
        ("/sessions/get/user:2", 200, r#""s""#),
        ("/get/user:2", 200, r#""b""#),
        ("/prices/get/user:2", 404, ""),
        ("/sessions/get/user:3", 404, ""),
        // P1 (#2590): metadata and an expiry, binary values, and paging.
        ("/meta/put/user:4/ada", 200, r#""put""#),
        ("/meta/get/user:4", 200, r#""v ada""#),
        ("/meta/get/absent", 404, ""),
        ("/bytes/blob:1", 200, r#""00ff07""#),
        // user:2, user:3 (TTL'd) and user:4 (expiring): two pages.
        ("/pages/user:", 200, r#""2 true 1 false 1""#),
    ];
    let Some((failures, log)) = run_smoke("kv-smoke", "kv", SOURCE, "/get/boot", &|port| {
        check_steps(port, steps)
    }) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "WorkersKv on workerd disagrees with the contract its fake models:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

/// #3959 (capability parameters, slice 1): a commons function that takes its
/// `Kv` as a capability parameter, bound at each call. Track §11: the
/// instance is written at every call and never inferred, so the namespace a
/// call reads and writes is the one its binding names.
const CAP_PARAMS_COMMONS: &str = "commons lib.cache

consumes bynk { Logger }
consumes bynk.cloudflare { Kv }

fn remember(key: String, value: String) -> Effect[String] given Store: Kv, Logger {
\tlet hit <- Store.get(key)
\tmatch hit {
\t\tSome(text) => Effect.pure(text),
\t\tNone => {
\t\t\tlet _ <- Store.put(key, value)
\t\t\tlet _ <- Logger.info(\"stored \\(key)\")
\t\t\tEffect.pure(value)
\t\t},
\t}
}
";

const CAP_PARAMS_SOURCE: &str = "context params.smoke

consumes bynk { Logger }
consumes bynk.cloudflare { Kv }
uses lib.cache

capability Sessions = Kv

capability Notes {
\tfn note(key: String, value: String) -> Effect[String]
}

provides Notes = KvNotes given Sessions, Logger {
\tfn note(key: String, value: String) -> Effect[String] {
\t\tremember(key, value, given Store = Sessions)
\t}
}

service api from http {
\ton GET(\"/sessions/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Sessions, Logger {
\t\tlet v <- remember(key, value, given Store = Sessions)
\t\tOk(v)
\t}

\ton GET(\"/bare/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Kv, Logger {
\t\tlet v <- remember(key, value, given Store = Kv)
\t\tOk(v)
\t}

\ton GET(\"/notes/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Notes {
\t\tlet v <- Notes.note(key, value)
\t\tOk(v)
\t}
}
";

/// #3959, slice 1: the commons function runs on workerd through a derived
/// instance, through the bare `Kv`, and from a Bynk-bodied provider, and each
/// call reaches exactly the namespace its binding names (track §11).
#[test]
fn capability_parameter_binds_the_named_instance_on_workerd() {
    let steps: &[(&str, u16, &str)] = &[
        // A derived instance: the first value is stored, the second read back.
        ("/sessions/k/first", 200, r#""first""#),
        ("/sessions/k/second", 200, r#""first""#),
        // The bare `Kv`, bound explicitly, is its own namespace.
        ("/bare/k/plain", 200, r#""plain""#),
        ("/bare/k/again", 200, r#""plain""#),
        // A provider binds its own `given Sessions`: it sees the session value.
        ("/notes/k/note", 200, r#""first""#),
        ("/notes/n/note", 200, r#""note""#),
        ("/sessions/n/other", 200, r#""note""#),
    ];
    let Some((failures, log)) = run_smoke_with(
        "params-smoke",
        "params",
        CAP_PARAMS_SOURCE,
        &[("src/lib/cache.bynk", CAP_PARAMS_COMMONS)],
        &|_| None,
        "/sessions/boot/boot",
        &[],
        &|port| check_steps(port, steps),
    ) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "a capability parameter on workerd reached a namespace other than its binding names:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

const R2_SOURCE: &str = "context r2.smoke

consumes bynk.cloudflare
consumes bynk.cloudflare { R2 }

capability Archives = R2
capability Indexes = R2

service api from http {
\ton GET(\"/put/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet o <- Archives.put(key, Bytes.fromUtf8(value))
\t\tOk(o.etag)
\t}

\ton GET(\"/get/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet found <- Archives.get(key)
\t\tmatch found {
\t\t\tSome(b) => Ok(b.toHex())
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/size/:key\") (key: String) -> Effect[HttpResult[Int]] by Visitor given Archives {
\t\tlet found <- Archives.head(key)
\t\tmatch found {
\t\t\tSome(o) => Ok(o.size)
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/etag/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet found <- Archives.head(key)
\t\tmatch found {
\t\t\tSome(o) => Ok(o.etag)
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/meta/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet _ <- Archives.putWith(key, Bytes.fromUtf8(value), R2Put {
\t\t\tcontentType: Some(\"text/plain\"),
\t\t\tmetadata: Map.empty().insert(\"origin\", value),
\t\t\tonlyIf: Always,
\t\t})
\t\tlet found <- Archives.head(key)
\t\tmatch found {
\t\t\tSome(o) => {
\t\t\t\tlet ct = o.contentType.getOrElse(\"-\")
\t\t\t\tlet origin = o.metadata.get(\"origin\").getOrElse(\"-\")
\t\t\t\tOk(\"\\(ct):\\(origin)\")
\t\t\t}
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/create/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet stored <- Archives.putWith(key, Bytes.fromUtf8(value), R2Put {
\t\t\tcontentType: None,
\t\t\tmetadata: Map.empty(),
\t\t\tonlyIf: Absent,
\t\t})
\t\tmatch stored {
\t\t\tSome(_) => Ok(\"created\")
\t\t\tNone => Ok(\"exists\")
\t\t}
\t}

\ton GET(\"/swap/:key/:etag/:value\") (key: String, etag: String, value: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet stored <- Archives.putWith(key, Bytes.fromUtf8(value), R2Put {
\t\t\tcontentType: None,
\t\t\tmetadata: Map.empty(),
\t\t\tonlyIf: EtagMatches(etag),
\t\t})
\t\tmatch stored {
\t\t\tSome(_) => Ok(\"swapped\")
\t\t\tNone => Ok(\"stale\")
\t\t}
\t}

\ton GET(\"/delete/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet _ <- Archives.delete(key)
\t\tOk(\"deleted\")
\t}

\ton GET(\"/list/:prefix\") (prefix: String) -> Effect[HttpResult[List[String]]] by Visitor given Archives {
\t\tlet page <- Archives.list(Some(prefix), None)
\t\tOk(page.keys.map((o) => o.key))
\t}

\ton GET(\"/range/:key/:offset/:length\") (key: String, offset: Int, length: Int) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet found <- Archives.getRange(key, Span(offset, Some(length)))
\t\tmatch found {
\t\t\tSome(p) => Ok(partial(p))
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/rangeto/:key/:offset\") (key: String, offset: Int) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet found <- Archives.getRange(key, Span(offset, None))
\t\tmatch found {
\t\t\tSome(p) => Ok(partial(p))
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/suffix/:key/:length\") (key: String, length: Int) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet found <- Archives.getRange(key, Suffix(length))
\t\tmatch found {
\t\t\tSome(p) => Ok(partial(p))
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/ifmatch/:key/:etag\") (key: String, etag: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet r <- Archives.getStreamIf(key, IfEtagMatches(etag))
\t\tOk(describe(r))
\t}

\ton GET(\"/ifdiffer/:key/:etag\") (key: String, etag: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet r <- Archives.getStreamIf(key, IfEtagDiffers(etag))
\t\tOk(describe(r))
\t}

\ton GET(\"/children/:prefix/:delim\") (prefix: String, delim: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet page <- Archives.listWith(R2List { prefix: Some(prefix), cursor: None, delimiter: Some(delim) })
\t\tOk(\"\\(page.keys.map((o) => o.key).join(\",\")) | \\(page.prefixes.join(\",\"))\")
\t}

\ton GET(\"/page1/:prefix\") (prefix: String) -> Effect[HttpResult[List[String]]] by Visitor given Archives {
\t\tlet first <- Archives.list(Some(prefix), None)
\t\tOk(first.keys.map((o) => o.key))
\t}

\ton GET(\"/page2/:prefix\") (prefix: String) -> Effect[HttpResult[List[String]]] by Visitor given Archives {
\t\tlet first <- Archives.list(Some(prefix), None)
\t\tlet second <- Archives.list(Some(prefix), first.cursor)
\t\tOk(second.keys.map((o) => o.key))
\t}

\ton GET(\"/indexes/put/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Indexes {
\t\tlet _ <- Indexes.put(key, Bytes.fromUtf8(value))
\t\tOk(\"put\")
\t}

\ton GET(\"/indexes/get/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Indexes {
\t\tlet found <- Indexes.get(key)
\t\tmatch found {
\t\t\tSome(b) => Ok(b.toHex())
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/stream/:key\") (key: String) -> Effect[HttpResult[()]] by Visitor given Archives {
\t\tlet found <- Archives.getStream(key)
\t\tmatch found {
\t\t\tSome(o) => RawStreamed(o.body, o.object.contentType.getOrElse(\"application/octet-stream\"))
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/copy/:src/:dst\") (src: String, dst: String) -> Effect[HttpResult[Int]] by Visitor given Archives {
\t\tlet found <- Archives.getStream(src)
\t\tmatch found {
\t\t\tSome(o) => {
\t\t\t\tlet copied <- Archives.putStream(dst, o.body, o.object.size)
\t\t\t\tOk(copied.size)
\t\t\t}
\t\t\tNone => NotFound
\t\t}
\t}

\ton GET(\"/sized/:key/:value/:fit\") (key: String, value: String, fit: String) -> Effect[HttpResult[Int]] by Visitor given Archives {
\t\tlet held = 2 * Bytes.fromUtf8(value).length()
\t\tlet size = if fit == \"long\" { held - 1 } else if fit == \"short\" { held + 1 } else { held }
\t\tlet o <- Archives.putStream(key, Stream.of([Bytes.fromUtf8(value), Bytes.fromUtf8(\"\"), Bytes.fromUtf8(value)]), size)
\t\tOk(o.size)
\t}

\ton GET(\"/screate/:key/:value\") (key: String, value: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet stored <- Archives.putStreamWith(key, Stream.of([Bytes.fromUtf8(value)]), Bytes.fromUtf8(value).length(), R2Put {
\t\t\tcontentType: Some(\"text/plain\"),
\t\t\tmetadata: Map.empty(),
\t\t\tonlyIf: Absent,
\t\t})
\t\tmatch stored {
\t\t\tSome(_) => Ok(\"created\")
\t\t\tNone => Ok(\"exists\")
\t\t}
\t}

\ton GET(\"/mp/begin/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet u <- Archives.createUpload(key, R2UploadOptions { contentType: Some(\"text/plain\"), metadata: Map.empty().insert(\"by\", \"smoke\") })
\t\tOk(u.uploadId)
\t}

\ton GET(\"/mp/finish/:key/:id\") (key: String, id: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet u = R2Upload { key: key, uploadId: id }
\t\tlet tail <- Archives.uploadPart(u, 2, Bytes.fromUtf8(\"tail\"))
\t\tlet head <- Archives.uploadPart(u, 1, grow(Bytes.fromUtf8(\"x\"), 23))
\t\tlet o <- Archives.completeUpload(u, [tail, head])
\t\tOk(\"\\(o.size) \\(o.contentType.getOrElse(\"-\")) \\(o.metadata.get(\"by\").getOrElse(\"-\"))\")
\t}

\ton GET(\"/mp/small/:key\") (key: String) -> Effect[HttpResult[Int]] by Visitor given Archives {
\t\tlet u <- Archives.createUpload(key, R2UploadOptions { contentType: None, metadata: Map.empty() })
\t\tlet a <- Archives.uploadPart(u, 1, Bytes.fromUtf8(\"a\"))
\t\tlet b <- Archives.uploadPart(u, 2, Bytes.fromUtf8(\"b\"))
\t\tlet o <- Archives.completeUpload(u, [a, b])
\t\tOk(o.size)
\t}

\ton GET(\"/mp/abort/:key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Archives {
\t\tlet u <- Archives.createUpload(key, R2UploadOptions { contentType: None, metadata: Map.empty() })
\t\tlet _ <- Archives.uploadPart(u, 1, Bytes.fromUtf8(\"a\"))
\t\tlet _ <- Archives.abortUpload(u)
\t\tOk(\"aborted\")
\t}
}

// The text of a range, with what R2 served and the object's whole size.
fn partial(p: R2Partial) -> String {
\t\"range \\(p.offset)+\\(p.length) of \\(p.object.size)\"
}

fn describe(r: R2Read) -> String {
\tmatch r {
\t\tPresent(b) => \"found \\(b.object.size)\"
\t\tMissing => \"missing\"
\t\tNotModified(o) => \"not modified \\(o.size)\"
\t}
}

// 2^n copies of `b`: 8 MiB from one byte at n = 23, over R2's 5 MiB minimum part.
fn grow(b: Bytes, n: Int) -> Bytes {
\tif n == 0 {
\t\tb
\t} else {
\t\tgrow(b.concat(b), n - 1)
\t}
}
";

#[test]
fn workers_r2_round_trips_on_workerd() {
    // Each step, then what the platform answered, beside what the fake answers.
    // "hi" is 6869 in hex, "yo" 796f.
    let steps: &[(&str, u16, &str)] = &[
        // get / head / put, present and absent
        ("/put/a/hi", 200, ""),
        ("/get/a", 200, r#""6869""#),
        ("/get/absent", 404, ""),
        ("/size/a", 200, "2"),
        ("/size/absent", 404, ""),
        // content type and custom metadata survive a write
        ("/meta/m/yo", 200, r#""text/plain:yo""#),
        // Absent: create only; an existing key is None and unchanged
        ("/create/c/hi", 200, r#""created""#),
        ("/create/c/yo", 200, r#""exists""#),
        ("/get/c", 200, r#""6869""#),
        // EtagMatches: a stale etag is None and unchanged
        ("/swap/a/not-the-etag/yo", 200, r#""stale""#),
        ("/get/a", 200, r#""6869""#),
        ("/swap/never-written/not-the-etag/yo", 200, r#""stale""#),
        ("/get/never-written", 404, ""),
        // delete is idempotent
        ("/delete/a", 200, r#""deleted""#),
        ("/delete/a", 200, r#""deleted""#),
        ("/get/a", 404, ""),
        // #4049: a byte range is the bytes R2 serves, with the offset and length of the body
        // (a length past the end is clamped), a suffix is the last bytes, and a missing key is None
        ("/put/rg/0123456789", 200, ""),
        ("/range/rg/2/4", 200, r#""range 2+4 of 10""#),
        ("/range/rg/8/50", 200, r#""range 8+2 of 10""#),
        ("/rangeto/rg/7", 200, r#""range 7+3 of 10""#),
        ("/suffix/rg/3", 200, r#""range 7+3 of 10""#),
        ("/suffix/rg/50", 200, r#""range 0+10 of 10""#),
        ("/range/absent/0/1", 404, ""),
        // a range that starts at the end of the object is R2's own refusal, not clamped
        ("/rangeto/rg/10", 500, ""),
        ("/range/rg/99/1", 500, ""),
        // #4049: a delimiter folds keys into prefixes
        ("/put/d~a~1/x", 200, ""),
        ("/put/d~a~2/x", 200, ""),
        ("/put/d~b~1/x", 200, ""),
        ("/put/d~c/x", 200, ""),
        ("/children/d~/~", 200, r#""d~c | d~a~,d~b~""#),
        ("/children/d~a~/~", 200, r#""d~a~1,d~a~2 | ""#),
        ("/children/d~/-", 200, r#""d~a~1,d~a~2,d~b~1,d~c | ""#),
        // list by prefix, in key order
        ("/put/p~2/x", 200, ""),
        ("/put/p~1/x", 200, ""),
        ("/put/q~1/x", 200, ""),
        ("/list/p~", 200, r#"["p~1","p~2"]"#),
        ("/list/nothing~", 200, "[]"),
        // two buckets, not one
        ("/indexes/put/p~1/z", 200, r#""put""#),
        ("/indexes/get/p~1", 200, r#""7a""#),
        ("/indexes/get/c", 404, ""),
        // P5b (#2626): a streamed write of its declared size, through
        // `FixedLengthStream`; a size the stream doesn't hold faults, and
        // nothing is stored
        ("/sized/s/hi/exact", 200, "4"),
        ("/get/s", 200, r#""68696869""#),
        ("/sized/long/hi/long", 500, ""),
        ("/get/long", 404, ""),
        ("/sized/short/hi/short", 500, ""),
        ("/get/short", 404, ""),
        // a streamed read copied into a streamed write
        ("/copy/s/s2", 200, "4"),
        ("/get/s2", 200, r#""68696869""#),
        ("/copy/absent/x", 404, ""),
        ("/stream/absent", 404, ""),
        // putStreamWith honours its condition
        ("/screate/sc/hi", 200, r#""created""#),
        ("/screate/sc/yo", 200, r#""exists""#),
        ("/get/sc", 200, r#""6869""#),
        // an aborted upload stores nothing
        ("/mp/abort/ab", 200, r#""aborted""#),
        ("/get/ab", 404, ""),
    ];
    let Some((failures, log)) = run_smoke("r2-smoke", "r2", R2_SOURCE, "/get/boot", &|port| {
        let mut failures = check_steps(port, steps);
        // Compare-and-swap on the etag R2 minted: it swaps once, and the same
        // etag is then stale.
        match get(port, "/etag/c") {
            Ok((200, body)) => {
                let etag = body.trim().trim_matches('"').to_string();
                failures.extend(check_steps(
                    port,
                    &[
                        (&format!("/swap/c/{etag}/yo"), 200, r#""swapped""#),
                        ("/get/c", 200, r#""796f""#),
                        (&format!("/swap/c/{etag}/again"), 200, r#""stale""#),
                        ("/get/c", 200, r#""796f""#),
                    ],
                ));
            }
            other => failures.push(format!("/etag/c: {other:?}")),
        }
        // #4049: a read gated on the etag R2 minted reads when it holds, and answers
        // not modified (the object's metadata, no body) when it does not
        match get(port, "/etag/rg") {
            Ok((200, body)) => {
                let etag = body.trim().trim_matches('"').to_string();
                failures.extend(check_steps(
                    port,
                    &[
                        (&format!("/ifmatch/rg/{etag}"), 200, r#""found 10""#),
                        ("/ifmatch/rg/not-the-etag", 200, r#""not modified 10""#),
                        (&format!("/ifdiffer/rg/{etag}"), 200, r#""not modified 10""#),
                        ("/ifdiffer/rg/not-the-etag", 200, r#""found 10""#),
                        ("/ifmatch/absent/x", 200, r#""missing""#),
                        ("/ifdiffer/absent/x", 200, r#""missing""#),
                    ],
                ));
            }
            other => failures.push(format!("/etag/rg: {other:?}")),
        }
        // P5b (#2626): a streamed body is served as the object's bytes.
        match get(port, "/stream/sc") {
            Ok((200, body)) if body.contains("hi") => {}
            other => failures.push(format!("/stream/sc: {other:?}, expected 200 with hi")),
        }
        // A multipart upload begun in one request and completed in another,
        // from its handle alone: an 8 MiB part and a short last one.
        match get(port, "/mp/begin/big") {
            Ok((200, body)) => {
                let id = body.trim().trim_matches('"').to_string();
                failures.extend(check_steps(
                    port,
                    &[
                        (
                            &format!("/mp/finish/big/{id}"),
                            200,
                            r#""8388612 text/plain smoke""#,
                        ),
                        ("/size/big", 200, "8388612"),
                    ],
                ));
            }
            other => failures.push(format!("/mp/begin/big: {other:?}")),
        }
        // Parts under R2's 5 MiB minimum, but for the last, are refused.
        failures.extend(check_steps(
            port,
            &[("/mp/small/sm", 500, ""), ("/get/sm", 404, "")],
        ));
        // R2 lists at most 1000 objects a page (fewer, when asked for their
        // metadata, as `list` does), so 1001 span at least two: the cursor
        // `list` returns is the one the platform accepts, and the second page
        // carries on in key order after the first.
        for i in 0..1001 {
            if !matches!(get(port, &format!("/put/bulk-{i:04}/x")), Ok((200, _))) {
                failures.push(format!("seeding bulk-{i:04} failed"));
                return failures;
            }
        }
        let page = |path: &str| -> Result<Vec<String>, String> {
            let (status, body) = get(port, path)?;
            let keys: serde_json::Value =
                serde_json::from_str(body.trim()).map_err(|e| format!("{path}: {e}"))?;
            match (status, keys.as_array()) {
                (200, Some(a)) => Ok(a
                    .iter()
                    .filter_map(|k| k.as_str().map(str::to_string))
                    .collect()),
                _ => Err(format!("{path}: {status} {body:?}")),
            }
        };
        match (page("/page1/bulk-"), page("/page2/bulk-")) {
            (Ok(first), Ok(second)) => {
                let ordered = first.windows(2).all(|w| w[0] < w[1])
                    && second.windows(2).all(|w| w[0] < w[1])
                    && first.last() < second.first();
                if first.is_empty() || first.len() > 1000 || second.is_empty() || !ordered {
                    failures.push(format!(
                        "pages of {} and {} keys, not two disjoint pages in key order",
                        first.len(),
                        second.len()
                    ));
                }
            }
            (a, b) => failures.push(format!("paging: {a:?} {b:?}")),
        }
        failures
    }) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "WorkersR2 on workerd disagrees with the contract its fake models:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

// #3752 (slice 1): R2 keys that hold `/`, served through a `*key` rest segment.
// The key is the rest, decoded by the handler; a literal beside it still wins.
const R2_REST_SOURCE: &str = "context files.smoke

consumes bynk.cloudflare { R2 }

capability Files = R2

service files from http {
\ton GET(\"/files/index.json\") () -> Effect[HttpResult[String]] by Visitor {
\t\tOk(\"index\")
\t}

\ton GET(\"/seed/:value/*key\") (value: String, key: String) -> Effect[HttpResult[String]] by Visitor given Files {
\t\tlet k = keyOf(key)
\t\tlet _ <- Files.put(k, Bytes.fromUtf8(value))
\t\tOk(k)
\t}

\ton GET(\"/files/*key\") (key: String) -> Effect[HttpResult[String]] by Visitor given Files {
\t\tlet k = keyOf(key)
\t\tlet got <- Files.get(k)
\t\tmatch got {
\t\t\tSome(b) => Ok(\"\\(k)=\\(b.decodeUtf8().getOrElse(\"?\"))\")
\t\t\tNone => NotFound
\t\t}
\t}
}

// The R2 key a rest names: decoded, without its leading `/`.
fn keyOf(rest: String) -> String {
\tlet d = rest.percentDecode().getOrElse(rest)
\td.slice(1, d.length())
}
";

#[test]
fn rest_segment_serves_r2_keys_with_slashes_on_workerd() {
    let steps: &[(&str, u16, &str)] = &[
        ("/seed/hello/docs/a/b.txt", 200, r#""docs/a/b.txt""#),
        (
            "/seed/bonjour/caf%C3%A9/menu%20du%20jour.txt",
            200,
            r#""café/menu du jour.txt""#,
        ),
        ("/files/docs/a/b.txt", 200, r#""docs/a/b.txt=hello""#),
        (
            "/files/caf%C3%A9/menu%20du%20jour.txt",
            200,
            r#""café/menu du jour.txt=bonjour""#,
        ),
        ("/files/docs/a", 404, ""),
        ("/files/index.json", 200, r#""index""#),
    ];
    let Some((failures, log)) = run_smoke(
        "files-smoke",
        "files",
        R2_REST_SOURCE,
        "/files/index.json",
        &|port| check_steps(port, steps),
    ) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "a rest route over R2 on workerd answered otherwise:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

/// The two limiters' windows (`@period` in [`RATELIMIT_SOURCE`]), each with the
/// room the steps need before the window ends: far more than they take, on a
/// loaded machine too.
const RATELIMIT_LOGIN_WINDOW: (Duration, Duration) =
    (Duration::from_secs(60), Duration::from_secs(15));
const RATELIMIT_READS_WINDOW: (Duration, Duration) =
    (Duration::from_secs(10), Duration::from_secs(5));

/// Wait until the wall clock is at least `room` away from the end of the
/// current window of each `(period, room)`. Miniflare's limiter keeps one count
/// per key per window of `period` aligned to the clock (`floor(now / period)`),
/// so the steps of a smoke that counts requests must all fall in one window.
/// This sleeps only for the part of a window that is too short, never past the
/// window's own end, and then asks again.
fn wait_for_window_room(windows: &[(Duration, Duration)]) {
    loop {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is after 1970");
        let short = windows
            .iter()
            .filter_map(|(period, room)| {
                let left =
                    *period - Duration::from_nanos((now.as_nanos() % period.as_nanos()) as u64);
                (left < *room).then_some(left)
            })
            .max();
        match short {
            Some(left) => std::thread::sleep(left + Duration::from_millis(50)),
            None => return,
        }
    }
}

const RATELIMIT_SOURCE: &str = "context rl.smoke

consumes bynk.cloudflare
consumes bynk.cloudflare { RateLimit }

capability Login = RateLimit @limit(2) @period(60.seconds)
capability Reads = RateLimit @limit(1) @period(10.seconds)

service api from http {
\ton GET(\"/login/:key\") (key: String) -> Effect[HttpResult[Bool]] by Visitor given Login {
\t\tlet allowed <- Login.allow(key)
\t\tOk(allowed)
\t}

\ton GET(\"/reads/:key\") (key: String) -> Effect[HttpResult[Bool]] by Visitor given Reads {
\t\tlet allowed <- Reads.allow(key)
\t\tOk(allowed)
\t}
}
";

#[test]
fn workers_ratelimit_counts_on_workerd() {
    // P3 (#2342): Miniflare simulates `[[ratelimits]]` from the emitted stanza
    // — its placeholder `namespace_id` included — and counts per key, per
    // limiter, as the fakes do.
    let steps: &[(&str, u16, &str)] = &[
        ("/login/a", 200, "true"),
        ("/login/a", 200, "true"),
        ("/login/a", 200, "false"),
        ("/login/b", 200, "true"),
        // Another limiter counts apart: the same key is fresh there.
        ("/reads/a", 200, "true"),
        ("/reads/a", 200, "false"),
    ];
    let Some((failures, log)) =
        run_smoke("rl-smoke", "rl", RATELIMIT_SOURCE, "/reads/boot", &|port| {
            // Miniflare counts in fixed windows aligned to the wall clock, so a pair of
            // requests that straddles a window's end is counted in two windows (#4479).
            wait_for_window_room(&[RATELIMIT_LOGIN_WINDOW, RATELIMIT_READS_WINDOW]);
            check_steps(port, steps)
        })
    else {
        return;
    };
    assert!(
        failures.is_empty(),
        "WorkersRateLimit on workerd disagrees with the contract its fake models:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

const CRYPTO_SOURCE: &str = "context cr.smoke

consumes bynk.crypto { Crypto, CryptoError }

fn show(r: Result[Bytes, CryptoError]) -> String {
\tmatch r {
\t\tOk(b) => b.decodeUtf8().getOrElse(\"not text\")
\t\tErr(_) => \"open failed\"
\t}
}

service api from http {
\ton GET(\"/seal/:text\") (text: String) -> Effect[HttpResult[String]] by Visitor given Crypto {
\t\tlet imported <- Crypto.importCipherKey(Bytes.fromHex(\"0000000000000000000000000000000000000000000000000000000000000001\").getOrElse(Bytes.empty()))
\t\tmatch imported {
\t\t\tOk(key) => {
\t\t\t\tlet sealed <- Crypto.seal(key, Bytes.fromUtf8(text), Bytes.fromUtf8(\"ctx\"))
\t\t\t\tlet back <- Crypto.open(key, sealed, Bytes.fromUtf8(\"ctx\"))
\t\t\t\tlet wrong <- Crypto.open(key, sealed, Bytes.fromUtf8(\"other\"))
\t\t\t\tOk(\"\\(show(back)) | \\(show(wrong)) | \\(sealed.length())\")
\t\t\t}
\t\t\tErr(_) => Ok(\"bad key\")
\t\t}
\t}

\ton GET(\"/roundtrip/:pw\") (pw: String) -> Effect[HttpResult[String]] by Visitor given Crypto {
\t\tlet stored <- Crypto.hashPassword(pw)
\t\tlet ok <- Crypto.verifyPassword(pw, stored)
\t\tlet wrong <- Crypto.verifyPassword(pw.concat(\"x\"), stored)
\t\tlet stale <- Crypto.needsRehash(stored)
\t\tOk(\"\\(ok) \\(wrong) \\(stale)\")
\t}

\ton GET(\"/derive\") () -> Effect[HttpResult[String]] by Visitor given Crypto {
\t\tlet okm <- Crypto.deriveKey(Bytes.fromUtf8(\"master\"), Bytes.fromUtf8(\"salt\"), Bytes.fromUtf8(\"webhook-mac/v1\"), 32)
\t\tOk(okm.toHex())
\t}

\ton GET(\"/high/:pw\") (pw: String) -> Effect[HttpResult[String]] by Visitor given Crypto {
\t\tlet stored = \"pbkdf2-sha256$150000$c2FsdFNBTFRzYWx0U0FMVHNhbHRTQUxUc2FsdFNBTFRzYWx0$fFHzxfX1vycWjsrju6y+e7OVY5XXMfCEDWrzb9AnxCZlmKkH6ZlWgA\"
\t\tlet ok <- Crypto.verifyPassword(pw, stored)
\t\tlet wrong <- Crypto.verifyPassword(pw.concat(\"x\"), stored)
\t\tOk(\"\\(ok) \\(wrong)\")
\t}
}
";

#[test]
fn crypto_password_hashing_hkdf_and_seal_run_on_workerd() {
    // #4118, #4117: `crypto.subtle` on a real `workerd`, not Node: `hashPassword` and `verifyPassword` at the
    // Workers count (100,000), a stored hash above it (refused by the binding's own cap, `false`), and the
    // HKDF answer `node:crypto` gives for the same input. What this cannot see is the limit itself:
    // `wrangler dev` runs the open-source workerd, which accepts 600,000, while deployed Workers refuse
    // more than 100,000 (`NotSupportedError: Pbkdf2 failed: iteration counts above 100000 are not
    // supported`), so a local run would pass at either count. The cap is pinned by the binding's own tests
    // (`bynk-std/test/crypto.mjs`), which simulate the platform's refusal, and by the count the binding
    // chooses for the cloudflare platform.
    let steps: &[(&str, u16, &str)] = &[
        ("/roundtrip/horse", 200, "\"true false false\""),
        (
            "/derive",
            200,
            "\"c1a70c6be6f6e6bf655da130593cef039aa373a2c7b62622c0bbc3c62fe6f146\"",
        ),
        ("/high/passwordPASSWORDpassword", 200, "\"false false\""),
        // seal then open with the same scope, then with another; 1 + 12 + len + 16 bytes sealed.
        ("/seal/hello", 200, "\"hello | open failed | 34\""),
    ];
    let Some((failures, log)) = run_smoke("cr-smoke", "cr", CRYPTO_SOURCE, "/derive", &|port| {
        check_steps(port, steps)
    }) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "bynk.crypto on workerd disagrees with the contract the Node suite checks:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

const QUEUE_SOURCE: &str = "context q.smoke

consumes bynk
consumes bynk.cloudflare { Kv, Queue, QueueSend, InboundEmail, EmailVerdict, EmailReply, DmarcVerdict, SenderIdentity }

type Placed = {
\tid: String,
\ttotal: Int,
}

capability Orders = Queue @name(\"q-smoke-orders\")

service api from http {
\ton GET(\"/send/:id\") (id: String) -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet _ <- Orders.send(Json.encode(Placed { id: id, total: 7 }))
\t\tOk(\"sent\")
\t}

\ton GET(\"/later/:id\") (id: String) -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet _ <- Orders.sendWith(Json.encode(Placed { id: id, total: 8 }), QueueSend { delay: Some(1.second) })
\t\tOk(\"sent\")
\t}

\ton GET(\"/batch/:a/:b\") (a: String, b: String) -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet _ <- Orders.sendBatch([Json.encode(Placed { id: a, total: 1 }), Json.encode(Placed { id: b, total: 2 })])
\t\tOk(\"sent\")
\t}

\ton GET(\"/value/:id\") (id: String) -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet _ <- Orders.sendValue(Placed { id: id, total: 9 })
\t\tOk(\"sent\")
\t}

\ton GET(\"/valuelater/:id\") (id: String) -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet _ <- Orders.sendValueWith(Placed { id: id, total: 10 }, QueueSend { delay: Some(1.second) })
\t\tOk(\"sent\")
\t}

\ton GET(\"/valuebatch/:a/:b\") (a: String, b: String) -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet _ <- Orders.sendValueBatch([Placed { id: a, total: 11 }, Placed { id: b, total: 12 }])
\t\tOk(\"sent\")
\t}

\ton GET(\"/raw/:text\") (text: String) -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet _ <- Orders.send(text)
\t\tOk(\"sent\")
\t}

\ton GET(\"/seen/:id\") (id: String) -> Effect[HttpResult[String]] by Visitor given Kv {
\t\tlet found <- Kv.get(id)
\t\tmatch found {
\t\t\tSome(total) => Ok(total)
\t\t\tNone => NotFound
\t\t}
\t}
}

service fulfilment from queue(\"q-smoke-orders\") {
\ton message(m: Placed) -> Effect[QueueResult] by Producer given Kv {
\t\tlet _ <- Kv.put(m.id, m.total.toString())
\t\tAck
\t}
}

service intake from email(\"Support@Q.Example\") {
\ton message(mail: InboundEmail) -> Effect[EmailVerdict] by s: Sender {
\t\tif mail.subject == \"forward\" {
\t\t\tForward(\"team@q.example\")
\t\t} else if mail.subject == \"reject\" {
\t\t\tReject(\"not wanted\")
\t\t} else if mail.subject == \"reply\" {
\t\t\tReply(EmailReply { text: Some(\"Thanks\") })
\t\t} else if mail.subject == \"dmarc\" {
\t\t\tif s.identity.dmarc == DmarcPass { Reject(\"dmarc pass\") } else { Reject(\"dmarc not pass\") }
\t\t} else if mail.subject == \"fault\" {
\t\t\tlet zero = mail.size - mail.size
\t\t\tReject((10 / zero).toString())
\t\t} else {
\t\t\tAccept
\t\t}
\t}
}

service catchall from email(\"*@q.example\") {
\ton message(mail: InboundEmail) -> Effect[EmailVerdict] by Sender {
\t\tReject(\"no such mailbox\")
\t}
}
";

/// How long the queue smoke waits for its consumer to have seen every message: a local queue
/// delivers in batches after a timeout, so this is the one wait there that is the platform's.
const QUEUE_DELIVERY_DEADLINE: Duration = Duration::from_secs(120);

/// What the platform's own email handler logged for each outcome the runtime applied (#3328).
const QUEUE_EMAIL_LOG_LINES: [(&str, &str); 3] = [
    ("a forward", "Email handler forwarded message"),
    ("a reply", "Email handler replied to sender"),
    (
        "a reject",
        "Email handler rejected message with the following reason: \"not wanted\"",
    ),
];

#[test]
fn workers_queue_delivers_to_a_bynk_consumer_on_workerd() {
    // P2 (#2578): Miniflare simulates `[[queues.producers]]` and
    // `[[queues.consumers]]` in one Worker. A body sent as parsed JSON reaches
    // the generated consumer as the value its decoder expects, which is the
    // contract `WorkersQueue` exists to keep; text that is not JSON is refused
    // before anything is sent.
    let Some((failures, log)) = run_smoke_awaiting(
        "q-smoke",
        "q",
        QUEUE_SOURCE,
        &[],
        &install_npm_dependencies,
        "/seen/boot",
        &[],
        &QUEUE_EMAIL_LOG_LINES.map(|(_, line)| line),
        &|port| {
            let mut failures = check_steps(
                port,
                &[
                    ("/send/o-1", 200, r#""sent""#),
                    ("/later/o-2", 200, r#""sent""#),
                    ("/batch/o-3/o-4", 200, r#""sent""#),
                    // `sendValue` encodes at the call site and must reach the same
                    // consumer, decoded the same way, as `send(Json.encode(…))`.
                    ("/value/o-5", 200, r#""sent""#),
                    ("/valuelater/o-6", 200, r#""sent""#),
                    ("/valuebatch/o-7/o-8", 200, r#""sent""#),
                    ("/raw/not-json", 500, ""),
                ],
            );
            // Local queues deliver in batches, after a timeout: poll.
            let expected = [
                ("o-1", "7"),
                ("o-2", "8"),
                ("o-3", "1"),
                ("o-4", "2"),
                ("o-5", "9"),
                ("o-6", "10"),
                ("o-7", "11"),
                ("o-8", "12"),
            ];
            let deadline = Instant::now() + QUEUE_DELIVERY_DEADLINE;
            loop {
                let seen = expected
                    .iter()
                    .map(|(id, _)| get(port, &format!("/seen/{id}")))
                    .collect::<Vec<_>>();
                let all = seen.iter().zip(&expected).all(
                |(r, (_, total))| matches!(r, Ok((200, b)) if b.trim() == format!("\"{total}\"")),
            );
                if all || Instant::now() > deadline {
                    if !all {
                        failures.push(format!(
                            "not every message was consumed within the {QUEUE_DELIVERY_DEADLINE:?} delivery deadline: {seen:?}"
                        ));
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            failures.extend(email_steps(port));
            failures
        },
    ) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "WorkersQueue on workerd disagrees with the contract its fake models:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
    // #3328: what the platform's own handler did with each message, beside the
    // outcomes the runtime applied.
    for (what, line) in QUEUE_EMAIL_LOG_LINES {
        assert!(
            log.contains(line),
            "{what} is not in the wrangler log ({line:?}) within {LOG_DEADLINE:?}:\n{log}"
        );
    }
    assert!(
        !log.contains("SECRET"),
        "nothing of a message may reach the log:\n{log}"
    );
}

/// The Worker's `email()` export on workerd (#3328 slice 2): `POST
/// /cdn-cgi/local/email` takes the envelope in the query and an RFC 5322 body,
/// which must carry a `Message-ID`. Each case is `(subject, to, extra headers,
/// expected status, a fragment the answer must hold)`.
///
/// The platform's own answer to a *throw* out of `email()` was observed, not
/// asserted, because the runtime never lets one escape: a thrown error comes
/// back as a `500` carrying the error's message and stack, and `wrangler dev`
/// logs `Uncaught Error: <message>`. That is why a handler's fault is caught and
/// rejected with a fixed reason instead (ADR 0805 G). Under `bynk dev` locally,
/// DMARC and the one-reply rule are not enforced by the platform.
fn email_steps(port: u16) -> Vec<String> {
    let pass = "Authentication-Results: mx.cloudflare.net; dmarc=pass header.from=example.org\r\n";
    let spoof = "Authentication-Results: mx.cloudflare.net; dmarc=fail\r\nAuthentication-Results: mx.cloudflare.net; dmarc=pass\r\n";
    let cases: &[(&str, &str, &str, u16, &str)] = &[
        (
            "hello",
            "support@q.example",
            "",
            200,
            "successfully processed",
        ),
        (
            "forward",
            "support@q.example",
            "",
            200,
            "successfully processed",
        ),
        (
            "reply",
            "support@q.example",
            "",
            200,
            "successfully processed",
        ),
        ("reject", "support@q.example", "", 400, "not wanted"),
        // The address is matched without regard to case, an exact one before the catch-all.
        ("reject", "SUPPORT@Q.EXAMPLE", "", 400, "not wanted"),
        // A catch-all takes the rest of its domain; another domain is unclaimed.
        ("hello", "anyone@q.example", "", 400, "no such mailbox"),
        (
            "hello",
            "nobody@elsewhere.example",
            "",
            400,
            "recipient not accepted",
        ),
        // The DMARC verdict is Cloudflare's first header, never a later one.
        ("dmarc", "support@q.example", "", 400, "dmarc not pass"),
        ("dmarc", "support@q.example", pass, 400, "dmarc pass"),
        ("dmarc", "support@q.example", spoof, 400, "dmarc not pass"),
        // A handler fault is a fixed, non-revealing reject, not a throw.
        (
            "fault",
            "support@q.example",
            "",
            400,
            "message could not be processed",
        ),
    ];
    let mut failures = Vec::new();
    for (subject, to, extra, status, fragment) in cases {
        let raw = format!(
            "{extra}Message-ID: <smoke@example.org>\r\nFrom: a@example.org\r\nTo: {to}\r\nSubject: {subject}\r\n\r\nSECRET body\r\n"
        );
        match post_email(port, "a@example.org", to, &raw) {
            Ok((s, b)) if s == *status && b.contains(fragment) => {}
            Ok((s, b)) => failures.push(format!(
                "email {subject:?} to {to}: {s} {b:?}, expected {status} holding {fragment:?}"
            )),
            Err(e) => failures.push(format!("email {subject:?} to {to}: {e}")),
        }
    }
    failures
}

/// `POST /cdn-cgi/local/email` on `port`, as `(status, body)`.
fn post_email(port: u16, from: &str, to: &str, raw: &str) -> Result<(u16, String), String> {
    let addr = format!("127.0.0.1:{port}");
    let mut stream = std::net::TcpStream::connect_timeout(
        &addr.parse().map_err(|e| format!("{e}"))?,
        Duration::from_secs(2),
    )
    .map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .map_err(|e| e.to_string())?;
    let request = format!(
        "POST /cdn-cgi/local/email?from={from}&to={to} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{raw}",
        raw.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|e| e.to_string())?;
    let status = response
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("unparseable response: {response:?}"))?;
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    Ok((status, body))
}

/// `prepare` for a smoke whose Worker imports an npm package (`postal-mime`, for
/// inbound email): install the emitted `package.json`'s dependencies beside the
/// Worker, as a project does before `wrangler dev`.
fn install_npm_dependencies(dir: &Path) -> Option<String> {
    let out = dir.parent()?.parent()?;
    let npm = tools::base_command("npm")
        .args([
            "install",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--silent",
        ])
        .current_dir(out)
        .output();
    match npm {
        Ok(o) if o.status.success() => None,
        Ok(o) => Some(format!(
            "npm install failed: {}",
            String::from_utf8_lossy(&o.stderr)
        )),
        Err(e) => Some(format!("could not run npm: {e}")),
    }
}

/// #3301: the value the smoke seeds into the local Secrets Store. A test
/// value, never a credential.
const LOCAL_SECRET_VALUE: &str = "workerd-smoke-secret";

/// `prepare` for the smoke with a `StoredSecret`: create the secret the
/// Worker reads in the local Secrets Store beside its configuration, where
/// `wrangler dev` finds it. `None` on success.
fn seed_local_secret(dir: &std::path::Path) -> Option<String> {
    let created = wrangler::npx()
        .args([
            "secrets-store",
            "secret",
            "create",
            "payments",
            "--name",
            "stripe-live",
            "--scopes",
            "workers",
            "--value",
            LOCAL_SECRET_VALUE,
        ])
        .current_dir(dir)
        .stdin(Stdio::null())
        .output();
    match created {
        Ok(out) if out.status.success() => None,
        Ok(out) => Some(format!(
            "could not seed the local Secrets Store: {}",
            String::from_utf8_lossy(&out.stderr)
        )),
        Err(e) => Some(format!(
            "could not run wrangler to seed the local Secrets Store: {e}"
        )),
    }
}

const ANALYTICS_SOURCE: &str = "context a.smoke

consumes bynk
consumes bynk.cloudflare { DataPoint, Analytics, Version, StoredSecret, Email, EmailMessage, EmailAttachment }

capability Mail = Email @allowedSenders([\"orders@smoke.example\"])
capability Signups = Analytics
capability StripeKey = StoredSecret @store(\"payments\") @secret(\"stripe-live\")
capability MissingKey = StoredSecret @store(\"payments\") @secret(\"absent\")

service api from http {
\ton GET(\"/write/:plan\") (plan: String) -> Effect[HttpResult[String]] by Visitor given Signups {
\t\tlet _ <- Signups.write(DataPoint { index: Some(plan), blobs: [plan, \"web\"], doubles: [1.0, 2.5] })
\t\tOk(\"written\")
\t}

\ton GET(\"/bare\") () -> Effect[HttpResult[String]] by Visitor given Signups {
\t\tlet _ <- Signups.write(DataPoint { index: None, blobs: [], doubles: [] })
\t\tOk(\"written\")
\t}

\ton GET(\"/version\") () -> Effect[HttpResult[String]] by Visitor given Signups, Version {
\t\tlet v <- Version.current()
\t\tlet _ <- Signups.write(DataPoint { index: None, blobs: [v.id], doubles: [] })
\t\tif v.id == \"\" { Ok(\"no id\") } else { Ok(\"versioned\") }
\t}

\ton GET(\"/secret\") () -> Effect[HttpResult[String]] by Visitor given StripeKey {
\t\tlet key <- StripeKey.get()
\t\tif key.matches(\"workerd-smoke-secret\") { Ok(\"matched\") } else { Ok(\"different\") }
\t}

\ton GET(\"/missing\") () -> Effect[HttpResult[String]] by Visitor given MissingKey {
\t\tlet key <- MissingKey.get()
\t\tOk(\"read\")
\t}

\ton GET(\"/mail\") () -> Effect[HttpResult[String]] by Visitor given Mail {
\t\tlet sent <- Mail.send(EmailMessage { from: \"orders@smoke.example\", to: [\"buyer@example.com\"], subject: \"Smoke\", text: Some(\"smoke-body-secret\") })
\t\tmatch sent {
\t\t\tOk(id) => if id == \"\" { Ok(\"no id\") } else { Ok(\"sent\") }
\t\t\tErr(_) => Ok(\"refused\")
\t\t}
\t}

\ton GET(\"/mail-attached\") () -> Effect[HttpResult[String]] by Visitor given Mail {
\t\tlet file = EmailAttachment { filename: \"a.bin\", contentType: \"application/octet-stream\", content: Bytes.fromUtf8(\"smoke-file-secret\") }
\t\tlet sent <- Mail.send(EmailMessage { from: \"orders@smoke.example\", to: [\"buyer@example.com\"], subject: \"Smoke\", html: Some(\"<p>hi</p>\"), attachments: [file] })
\t\tmatch sent {
\t\t\tOk(_) => Ok(\"sent\")
\t\t\tErr(_) => Ok(\"refused\")
\t\t}
\t}

\ton GET(\"/mail-empty\") () -> Effect[HttpResult[String]] by Visitor given Mail {
\t\tlet _ <- Mail.send(EmailMessage { from: \"orders@smoke.example\", to: [\"buyer@example.com\"], subject: \"Nothing\" })
\t\tOk(\"sent\")
\t}

\ton GET(\"/wide\") () -> Effect[HttpResult[String]] by Visitor given Signups {
\t\tlet _ <- Signups.write(DataPoint { index: None, blobs: [], doubles: [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0, 19.0, 20.0, 21.0] })
\t\tOk(\"written\")
\t}
}
";

/// The contents of every attachment the local `send_email` simulator saved
/// below `dir` (each in a file of its own, in an `email-attachment` directory).
fn saved_attachments(dir: &Path) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(at) = pending.pop() {
        for entry in fs::read_dir(&at).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                pending.push(path);
            } else if at.ends_with("email-attachment") {
                found.push(fs::read(&path).unwrap());
            }
        }
    }
    found
}

#[test]
fn workers_analytics_writes_on_workerd() {
    // P3b (#2582): `wrangler dev` binds `[[analytics_engine_datasets]]` and
    // drops the writes, so this shows the stanza and the binding agree and a
    // write within the limits goes through; a point over them is refused
    // before the platform sees it. #3300: the same Worker reads `Version`,
    // so `[version_metadata]` binds beside the dataset and its timestamp
    // parses (a fault would be a 500).
    //
    // #3301: and a `StoredSecret`. `wrangler dev` reads a local Secrets
    // Store, whose id is the store's name as written, and `prepare` seeds it
    // the way a developer does (`wrangler secrets-store secret create`, no
    // `--remote`, so no account or credentials are involved). The handler
    // reports whether the value matched, never the value, and the log is
    // checked not to hold it. A secret the local store lacks faults at the
    // read, as the platform answers it, which is the platform fault the
    // checker's `String` (not `Option`) result stands on.
    //
    // #3302: and an `Email`. Under `wrangler dev` the `[[send_email]]` binding
    // is simulated locally: it answers a message id, saves the bodies and each
    // attachment to files under `.wrangler/tmp/email`, and logs their paths. It
    // accepts a base64 string as an attachment and saves the text undecoded, as
    // the platform delivers it, so the saved file is compared with the content.
    // The log is checked not to hold a body or an attachment's content.
    let project = std::cell::RefCell::new(std::path::PathBuf::new());
    let Some((failures, log)) = run_smoke_with(
        "a-smoke",
        "a",
        ANALYTICS_SOURCE,
        &[],
        &|dir| {
            *project.borrow_mut() = dir.to_path_buf();
            seed_local_secret(dir)
        },
        "/bare",
        &[],
        &|port| {
            let mut failures = check_steps(
                port,
                &[
                    ("/write/pro", 200, r#""written""#),
                    ("/bare", 200, r#""written""#),
                    ("/version", 200, r#""versioned""#),
                    ("/secret", 200, r#""matched""#),
                    ("/missing", 500, ""),
                    // #3302: `[[send_email]]` binds under `wrangler dev`, a
                    // send answers a message id, an attachment (as
                    // bytes) is accepted by the local simulator, and a message
                    // with neither text nor html faults before the platform.
                    ("/mail", 200, r#""sent""#),
                    ("/mail-attached", 200, r#""sent""#),
                    ("/mail-empty", 500, ""),
                    ("/wide", 500, ""),
                ],
            );
            // The simulator saves the file after it has answered the send.
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut saved = saved_attachments(&project.borrow());
            while saved.iter().all(Vec::is_empty) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
                saved = saved_attachments(&project.borrow());
            }
            if saved != [b"smoke-file-secret".to_vec()] {
                failures.push(format!(
                    "the simulator saved these attachments: {:?}",
                    saved
                        .iter()
                        .map(|b| String::from_utf8_lossy(b))
                        .collect::<Vec<_>>()
                ));
            }
            failures
        },
    ) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "WorkersAnalytics on workerd disagrees with the contract its fake models:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
    assert!(
        !log.contains(LOCAL_SECRET_VALUE),
        "the wrangler log holds a Secrets Store value"
    );
    // #3302: nor a message body or an attachment's content.
    for secret in ["smoke-body-secret", "smoke-file-secret"] {
        assert!(!log.contains(secret), "the wrangler log holds `{secret}`");
    }
}

const D1_SOURCE: &str = "context d.smoke

consumes bynk
consumes bynk.cloudflare { D1, SqlValue, SqlStatement, SqlError }

capability Orders = D1

type Order = { id: String, total: Int, paid: Int, receipt: Bytes, note: Option[String], weight: Float }

service api from http {
\ton GET(\"/setup\") () -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet made <- Orders.run(\"CREATE TABLE IF NOT EXISTS orders (id TEXT PRIMARY KEY, total INTEGER NOT NULL CHECK (total BETWEEN 0 AND 100), paid INTEGER NOT NULL, receipt BLOB NOT NULL, note TEXT, weight REAL)\", [])
\t\tmatch made {
\t\t\tOk(_) => Ok(\"ready\")
\t\t\tErr(e) => ServerError(\"setup failed\")
\t\t}
\t}

\ton GET(\"/put/:id\") (id: String) -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet total = if id == \"c\" { 5 } else { 95 }
\t\tlet made <- Orders.run(\"INSERT INTO orders VALUES (?1, ?2, ?3, ?4, ?5, ?6)\", [Text(id), Integer(total), Boolean(true), Blob(Bytes.fromUtf8(id)), Null, Real(1.5)])
\t\tmatch made {
\t\t\tOk(run) => Ok(\"changed \\(run.changes)\")
\t\t\tErr(Constraint(_)) => Conflict(\"exists\")
\t\t\tErr(_) => ServerError(\"insert failed\")
\t\t}
\t}

\ton GET(\"/get/:id\") (id: String) -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet row <- Orders.first(\"SELECT * FROM orders WHERE id = ?1\", [Text(id)])
\t\tmatch row {
\t\t\tOk(Some(text)) => match Json.decode[Order](text) {
\t\t\t\tOk(o) => Ok(\"\\(o.id) \\(o.total) \\(o.paid) \\(o.receipt.toHex()) \\(o.weight)\")
\t\t\t\tErr(_) => ServerError(\"did not decode: \\(text)\")
\t\t\t}
\t\t\tOk(None) => NotFound
\t\t\tErr(_) => ServerError(\"query failed\")
\t\t}
\t}

\ton GET(\"/count\") () -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet rows <- Orders.all(\"SELECT * FROM orders ORDER BY id\", [])
\t\tmatch rows {
\t\t\tOk(text) => match Json.decode[List[Order]](text) {
\t\t\t\tOk(os) => Ok(\"\\(os.length())\")
\t\t\t\tErr(_) => ServerError(\"did not decode: \\(text)\")
\t\t\t}
\t\t\tErr(_) => ServerError(\"query failed\")
\t\t}
\t}

\ton GET(\"/move/:a/:b\") (a: String, b: String) -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet ran <- Orders.batch([
\t\t\tSqlStatement { sql: \"UPDATE orders SET total = total - 10 WHERE id = ?1\", params: [Text(a)] },
\t\t\tSqlStatement { sql: \"UPDATE orders SET total = total + 10 WHERE id = ?1\", params: [Text(b)] }
\t\t])
\t\tmatch ran {
\t\t\tOk(runs) => Ok(\"moved \\(runs.length())\")
\t\t\tErr(Constraint(_)) => Conflict(\"refused\")
\t\t\tErr(_) => ServerError(\"batch failed\")
\t\t}
\t}

\ton GET(\"/bad\") () -> Effect[HttpResult[String]] by Visitor given Orders {
\t\tlet r <- Orders.all(\"SELEC 1\", [])
\t\tmatch r {
\t\t\tErr(Failed(_)) => Ok(\"failed\")
\t\t\t_ => ServerError(\"not a failure\")
\t\t}
\t}
}
";

#[test]
fn workers_d1_round_trips_on_workerd() {
    // P4a (#2602): Miniflare's local D1 behind the generated `[[d1_databases]]`
    // stanza (its placeholder id is a local name). Every `SqlValue` binds, a
    // blob column decodes as `Bytes` (so the binding reads D1's blob shape), a
    // UNIQUE or CHECK breach is `Constraint`, a batch that breaks one rolls
    // back, and a syntax error is `Failed`.
    let Some((failures, log)) = run_smoke("d-smoke", "d", D1_SOURCE, "/setup", &|port| {
        check_steps(
            port,
            &[
                ("/put/a", 200, r#""changed 1""#),
                ("/put/a", 409, ""),
                ("/put/b", 200, r#""changed 1""#),
                ("/put/c", 200, r#""changed 1""#),
                ("/get/a", 200, r#""a 95 1 61 1.5""#),
                ("/get/z", 404, ""),
                ("/count", 200, r#""3""#),
                ("/move/a/c", 200, r#""moved 2""#),
                // `a` drops to 75, then `b` would pass 100: neither stays.
                ("/move/a/b", 409, ""),
                ("/get/a", 200, r#""a 85 1 61 1.5""#),
                ("/get/b", 200, r#""b 95 1 62 1.5""#),
                ("/bad", 200, r#""failed""#),
            ],
        )
    }) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "WorkersD1 on workerd disagrees with the contract its fake models:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

/// The sql-prefix track, S4: a `select[T]` and a `firstAs[T]` whose tail is a `Sql` with holes.
const D1_SQL_SELECT_SOURCE: &str = r#"context ds.smoke

consumes bynk
consumes bynk.cloudflare { D1, Sql, SqlReadError }

capability Items = D1

type Item = { id: String, qty: Int, note: Option[String] }

fn between(low: Int, high: Int) -> Sql {
  sql"FROM items WHERE qty >= \(low) AND qty <= \(high) ORDER BY id"
}

service api from http {
  on GET("/setup") () -> Effect[HttpResult[String]] by Visitor given Items {
    let made <- Items.run("CREATE TABLE IF NOT EXISTS items (id TEXT PRIMARY KEY, qty INTEGER NOT NULL, note TEXT)", [])
    let none: Option[String] = None
    let a <- Items.run(sql"INSERT INTO items (id, qty, note) VALUES (\("a"), \(3), \(Some("first")))")
    let b <- Items.run(sql"INSERT INTO items (id, qty, note) VALUES (\("b"), \(7), \(none))")
    let c <- Items.run(sql"INSERT INTO items (id, qty, note) VALUES (\("c"), \(9), \(none))")
    Ok("ready")
  }

  on GET("/between/:low/:high") (low: Int, high: Int) -> Effect[HttpResult[String]] by Visitor given Items {
    let rows <- Items.select[Item](between(low, high))
    match rows {
      Ok(found) => Ok("\(found.length())")
      Err(_) => ServerError("select failed")
    }
  }

  on GET("/note/:id") (id: String) -> Effect[HttpResult[String]] by Visitor given Items {
    let row <- Items.firstAs[Item](sql"FROM items WHERE id = \(id)")
    match row {
      Ok(Some(item)) => match item.note {
        Some(n) => Ok(n)
        None => Ok("no note")
      }
      Ok(None) => NotFound
      Err(_) => ServerError("firstAs failed")
    }
  }
}
"#;

#[test]
fn a_sql_tail_binds_its_holes_from_the_first_on_workerd() {
    // The compiler writes the column list, which binds nothing, so the tail's holes are `?1`, `?2`,
    // and Miniflare's own D1 reads the rows they select.
    let Some((failures, log)) =
        run_smoke("ds-smoke", "ds", D1_SQL_SELECT_SOURCE, "/setup", &|port| {
            check_steps(
                port,
                &[
                    ("/between/1/5", 200, r#""1""#),
                    ("/between/3/9", 200, r#""3""#),
                    ("/between/4/8", 200, r#""1""#),
                    ("/between/10/20", 200, r#""0""#),
                    ("/note/a", 200, r#""first""#),
                    ("/note/b", 200, r#""no note""#),
                    ("/note/z", 404, ""),
                ],
            )
        })
    else {
        return;
    };
    assert!(
        failures.is_empty(),
        "a `Sql` tail disagrees with the contract on workerd:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

const D1_MIGRATIONS_SOURCE: &str = "context m.smoke

consumes bynk
consumes bynk.cloudflare { D1, SqlValue, SqlStatement, SqlError }

capability Items = D1

type Item = { id: String, label: String }

service api from http {
\ton GET(\"/items\") () -> Effect[HttpResult[String]] by Visitor given Items {
\t\tlet rows <- Items.all(\"SELECT id, label FROM items ORDER BY id\", [])
\t\tmatch rows {
\t\t\tOk(text) => match Json.decode[List[Item]](text) {
\t\t\t\tOk(items) => Ok(\"\\(items.length())\")
\t\t\t\tErr(_) => ServerError(\"did not decode: \\(text)\")
\t\t\t}
\t\t\tErr(_) => ServerError(\"query failed\")
\t\t}
\t}

\ton GET(\"/label/:id\") (id: String) -> Effect[HttpResult[String]] by Visitor given Items {
\t\tlet row <- Items.first(\"SELECT id, label FROM items WHERE id = ?1\", [Text(id)])
\t\tmatch row {
\t\t\tOk(Some(text)) => match Json.decode[Item](text) {
\t\t\t\tOk(item) => Ok(item.label)
\t\t\t\tErr(_) => ServerError(\"did not decode: \\(text)\")
\t\t\t}
\t\t\tOk(None) => NotFound
\t\t\tErr(_) => ServerError(\"query failed\")
\t\t}
\t}
}
";

#[test]
fn d1_migrations_apply_to_the_emitted_config_on_workerd() {
    // P4b (#2608): the copied migrations and the stanza's `migrations_dir`
    // are what real wrangler applies: with stdin closed it takes its "yes"
    // fallback rather than asking, and the Worker then reads the table the
    // first migration made and the column the second added.
    let files = [
        (
            "migrations/m-smoke-items/0001_create_items.sql",
            "CREATE TABLE items (id TEXT PRIMARY KEY);\nINSERT INTO items (id) VALUES ('a');\n",
        ),
        (
            "migrations/m-smoke-items/0002_add_label.sql",
            "ALTER TABLE items ADD COLUMN label TEXT NOT NULL DEFAULT 'none';\nINSERT INTO items (id, label) VALUES ('b', 'bee');\n",
        ),
    ];
    let apply = |dir: &std::path::Path| -> Option<String> {
        let out = wrangler::npx()
            .args(["d1", "migrations", "apply", "D1_ITEMS", "--local"])
            .current_dir(dir)
            .stdin(Stdio::null())
            .output()
            .expect("run wrangler");
        (!out.status.success()).then(|| {
            format!(
                "`wrangler d1 migrations apply` failed:\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        })
    };
    let Some((failures, log)) = run_smoke_with(
        "m-smoke",
        "m",
        D1_MIGRATIONS_SOURCE,
        &files,
        &apply,
        "/items",
        &[],
        &|port| {
            check_steps(
                port,
                &[
                    ("/items", 200, r#""2""#),
                    ("/label/a", 200, r#""none""#),
                    ("/label/b", 200, r#""bee""#),
                ],
            )
        },
    ) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "D1 migrations on workerd disagree with the emitted config:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

/// K5a (#2586): an upstream on `127.0.0.1` for the Fetch smoke. `/redirect`
/// answers `302` to `/landed`, `/landed` answers `200 landed`, and `/hang`
/// reads the request and never answers. Each connection gets its own thread,
/// so a hanging one blocks nothing else.
fn upstream() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind the upstream");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let n = stream.read_some(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]);
                let path = head.split_whitespace().nth(1).unwrap_or("/");
                let reply = match path {
                    "/redirect" => "HTTP/1.1 302 Found\r\nlocation: /landed\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_string(),
                    "/landed" => "HTTP/1.1 200 OK\r\ncontent-length: 6\r\nconnection: close\r\n\r\nlanded".to_string(),
                    // #4115: two `Set-Cookie` headers, the first with an `Expires` comma.
                    "/cookies" => "HTTP/1.1 200 OK\r\nset-cookie: a=1; Expires=Wed, 09 Jun 2027 10:18:14 GMT\r\nset-cookie: b=2\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_string(),
                    _ => {
                        std::thread::sleep(Duration::from_secs(30));
                        return;
                    }
                };
                let _ = stream.write_all(reply.as_bytes());
            });
        }
    });
    port
}

fn fetch_source(upstream: u16) -> String {
    format!(
        "context f.smoke

consumes bynk {{ Fetch, Request, Method, FetchOptions, Redirect, FetchError }}

service api from http {{
\ton GET(\"/go/:path/:manual/:wait\") (path: String, manual: String, wait: String) -> Effect[HttpResult[String]] by Visitor given Fetch {{
\t\tlet req = Request {{ method: Get, url: \"http://127.0.0.1:{upstream}/\\(path)\", contentType: None, authorization: None, headers: Map.empty(), body: None }}
\t\tlet redirect = if manual == \"manual\" {{ Manual }} else {{ Follow }}
\t\tlet timeout = if wait == \"short\" {{ 300.milliseconds }} else {{ 5.seconds }}
\t\tlet res <- Fetch.sendWith(req, FetchOptions {{ timeout: Some(timeout), redirect: redirect }})
\t\tmatch res {{
\t\t\tOk(r) => Ok(\"\\(r.status) \\(r.body)\")
\t\t\tErr(Timeout) => Ok(\"timeout\")
\t\t\tErr(_) => Ok(\"other\")
\t\t}}
\t}}

\ton GET(\"/cookies\") () -> Effect[HttpResult[String]] by Visitor given Fetch {{
\t\tlet res <- Fetch.send(Request {{ method: Get, url: \"http://127.0.0.1:{upstream}/cookies\" }})
\t\tmatch res {{
\t\t\tOk(r) => Ok(r.setCookies.fold(\"\", (acc, c) => acc.concat(\"[\").concat(c).concat(\"]\")))
\t\t\tErr(_) => Ok(\"other\")
\t\t}}
\t}}

\ton GET(\"/ready\") () -> Effect[HttpResult[String]] by Visitor {{
\t\tOk(\"ready\")
\t}}
}}
"
    )
}

#[test]
fn fetch_send_with_times_out_and_returns_a_manual_redirect_on_workerd() {
    // K5a (#2586): `sendWith`'s two options against workerd's own `fetch`,
    // which is what `AbortSignal.timeout` and `redirect: "manual"` have to
    // agree with: a followed redirect lands, a manual one comes back as the
    // `302`, and an upstream that never answers is `Err(Timeout)`.
    let upstream = upstream();
    let source = fetch_source(upstream);
    let Some((failures, log)) = run_smoke("f-smoke", "f", &source, "/ready", &|port| {
        check_steps(
            port,
            &[
                ("/go/redirect/follow/long", 200, r#""200 landed""#),
                ("/go/redirect/manual/long", 200, r#""302 ""#),
                ("/go/hang/follow/short", 200, r#""timeout""#),
                // #4115: both cookies reach `setCookies` intact on workerd, the `Expires` comma included.
                (
                    "/cookies",
                    200,
                    r#""[a=1; Expires=Wed, 09 Jun 2027 10:18:14 GMT][b=2]""#,
                ),
            ],
        )
    }) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "Fetch.sendWith on workerd disagrees with the contract its fake models:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

// ---- #3518: outbound `Tcp` on workerd ------------------------------------------------------------
//
// `bynk-std/test/cloudflare.binding.test.mjs` tests `WorkersTcp` against a scripted socket that follows
// what `design/probes/tcp-3518/` measured on `wrangler dev`. That proves nothing unless the script and
// the platform agree, so this runs compiled Bynk handlers through the real `connect()` against
// loopback servers: framed reads across chunk boundaries (a server that answers in tiny pieces), EOF
// before a frame is complete (`Closed`), a peer reset (`Reset`), a silent peer (`Timeout`, the
// instance's `@timeout`) and a closed port (`Other`, the platform's one message). Port 25 and the
// platform's refused addresses are `bynk.tcp.*` compile errors and are not run here, and `startTls()`
// needs a TLS server this fixture does not start, so its success case is covered by the scripted
// socket only.

const TCP_SMOKE: &str = r#"context t.smoke

consumes bynk.cloudflare { Tcp, TcpError, TcpConn }

const LOOP: String = env(LOOP_HOST, "127.0.0.1")

capability LineServer = Tcp @host(LOOP) @port({LINE}) @tls(off) @cleartext("loopback fixture") @timeout(5.seconds)
capability ResetServer = Tcp @host(LOOP) @port({RESET}) @tls(off) @cleartext("loopback fixture") @timeout(5.seconds)
capability EofServer = Tcp @host(LOOP) @port({EOF}) @tls(off) @cleartext("loopback fixture") @timeout(5.seconds)
capability SilentServer = Tcp @host(LOOP) @port({SILENT}) @tls(off) @cleartext("loopback fixture") @timeout(1.second)
capability NoServer = Tcp @host(LOOP) @port({GONE}) @tls(off) @cleartext("loopback fixture") @timeout(5.seconds)

fn why(e: TcpError) -> String {
  match e {
    Timeout => "timeout"
    Closed => "closed"
    Reset => "reset"
    Other(_) => "other"
    _ => "unexpected"
  }
}

fn answer(r: Result[String, TcpError]) -> String {
  match r {
    Ok(s) => s
    Err(e) => why(e)
  }
}

service api from http {
  on GET("/line") () -> Effect[HttpResult[String]] by Visitor given LineServer {
    let r <- LineServer.withConnection((c: TcpConn) => {
      let sent <- c.send(Bytes.fromUtf8("PING\r\n"))
      let first <- c.readLine()
      let second <- c.readLine()
      match first {
        Ok(a) => match second {
          Ok(b) => Effect.pure("\(a)|\(b)")
          Err(e) => Effect.pure(why(e))
        }
        Err(e) => Effect.pure(why(e))
      }
    })
    match r {
      Ok(s) => Ok(s)
      Err(e) => Ok(why(e))
    }
  }

  on GET("/reset") () -> Effect[HttpResult[String]] by Visitor given ResetServer {
    let r <- ResetServer.withConnection((c: TcpConn) => {
      let sent <- c.send(Bytes.fromUtf8("PING\r\n"))
      let line <- c.readLine()
      Effect.pure(answer(line))
    })
    match r {
      Ok(s) => Ok(s)
      Err(e) => Ok(why(e))
    }
  }

  on GET("/eof") () -> Effect[HttpResult[String]] by Visitor given EofServer {
    let r <- EofServer.withConnection((c: TcpConn) => {
      let line <- c.readLine()
      Effect.pure(answer(line))
    })
    match r {
      Ok(s) => Ok(s)
      Err(e) => Ok(why(e))
    }
  }

  on GET("/silent") () -> Effect[HttpResult[String]] by Visitor given SilentServer {
    let r <- SilentServer.withConnection((c: TcpConn) => {
      let line <- c.readLine()
      Effect.pure(answer(line))
    })
    match r {
      Ok(s) => Ok(s)
      Err(e) => Ok(why(e))
    }
  }

  on GET("/closed") () -> Effect[HttpResult[String]] by Visitor given NoServer {
    let r <- NoServer.withConnection((c: TcpConn) => {
      let line <- c.readLine()
      Effect.pure(answer(line))
    })
    match r {
      Ok(s) => Ok(s)
      Err(e) => Ok(why(e))
    }
  }

  on GET("/ready") () -> Effect[HttpResult[String]] by Visitor {
    Ok("ready")
  }
}
"#;

/// The loopback servers, as their ports: `line` answers in small pieces with a pause between, `reset`
/// sends a few bytes and then closes with the client's request unread (which makes the kernel reset the
/// connection), `eof` sends an unfinished line and closes, `silent` accepts and never answers, and
/// `gone` is a port nothing listens on.
struct TcpServers {
    line: u16,
    reset: u16,
    eof: u16,
    silent: u16,
    gone: u16,
}

fn tcp_servers() -> TcpServers {
    fn listener() -> std::net::TcpListener {
        std::net::TcpListener::bind("127.0.0.1:0").expect("bind a loopback server")
    }
    fn serve(l: std::net::TcpListener, each: fn(std::net::TcpStream)) -> u16 {
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in l.incoming().flatten() {
                std::thread::spawn(move || each(stream));
            }
        });
        port
    }
    // Claimed from the shared port registry and never bound: nothing listens on it, and no other
    // test is issued it, so the refusal can't turn into a connection to a parallel workerd.
    let [gone_port] = wrangler::ports::free_ports();
    TcpServers {
        line: serve(listener(), |mut stream| {
            let mut buf = [0u8; 64];
            let _ = stream.read_some(&mut buf);
            let _ = stream.set_nodelay(true);
            for piece in ["+O", "K\r", "\n", "hello", ", ", "world\r\n"] {
                let _ = stream.write_all(piece.as_bytes());
                let _ = stream.flush();
                std::thread::sleep(Duration::from_millis(30));
            }
        }),
        reset: serve(listener(), |mut stream| {
            let _ = stream.write_all(b"partial");
            // The client's request arrives meanwhile and is never read: closing now resets.
            std::thread::sleep(Duration::from_millis(400));
        }),
        eof: serve(listener(), |mut stream| {
            let _ = stream.write_all(b"no newline");
            std::thread::sleep(Duration::from_millis(100));
        }),
        silent: serve(listener(), |_stream| {
            std::thread::sleep(Duration::from_secs(30));
        }),
        gone: gone_port,
    }
}

#[test]
fn tcp_frames_reads_and_maps_failures_on_workerd() {
    let servers = tcp_servers();
    let source = TCP_SMOKE
        .replace("{LINE}", &servers.line.to_string())
        .replace("{RESET}", &servers.reset.to_string())
        .replace("{EOF}", &servers.eof.to_string())
        .replace("{SILENT}", &servers.silent.to_string())
        .replace("{GONE}", &servers.gone.to_string());
    let Some((failures, log)) = run_smoke("t-smoke", "t", &source, "/ready", &|port| {
        check_steps(
            port,
            &[
                // Six writes, a pause between each: the lines are whole whatever the chunks were.
                ("/line", 200, r#""+OK|hello, world""#),
                ("/reset", 200, r#""reset""#),
                ("/eof", 200, r#""closed""#),
                ("/silent", 200, r#""timeout""#),
                ("/closed", 200, r#""other""#),
            ],
        )
    }) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "Tcp on workerd disagrees with the contract its scripted socket models:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

/// K5b (#2604): every byte value 0–255, base64 — 0x80 and up alone are not
/// UTF-8, so a `String` body would have lost them.
const ALL_BYTES_BASE64: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0+P0BBQkNERUZHSElKS0xNTk9QUVJTVFVWV1hZWltcXV5fYGFiY2RlZmdoaWprbG1ub3BxcnN0dXZ3eHl6e3x9fn+AgYKDhIWGh4iJiouMjY6PkJGSk5SVlpeYmZqbnJ2en6ChoqOkpaanqKmqq6ytrq+wsbKztLW2t7i5uru8vb6/wMHCw8TFxsfIycrLzM3Oz9DR0tPU1dbX2Nna29zd3t/g4eLj5OXm5+jp6uvs7e7v8PHy8/T19vf4+fr7/P3+/w==";

/// K5b (#2604): an upstream on `127.0.0.1` for the byte-body smoke. `/bin`
/// answers the bytes 0–255; `/echo` answers the request body it was sent,
/// with the request's Content-Type as `x-seen-type`.
fn bytes_upstream() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind the upstream");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                // The head, then as much body as its content-length says.
                let mut got = Vec::new();
                let mut buf = [0u8; 4096];
                let split = loop {
                    if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                    match stream.read_some(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                };
                let head = String::from_utf8_lossy(&got[..split]).to_string();
                let header = |name: &str| {
                    head.lines().find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
                    })
                };
                let length: usize = header("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                while got.len() < split + length {
                    match stream.read_some(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                let path = head.split_whitespace().nth(1).unwrap_or("/");
                let (extra, body): (String, Vec<u8>) = match path {
                    "/bin" => (String::new(), (0..=255u8).collect()),
                    _ => (
                        format!(
                            "x-seen-type: {}\r\n",
                            header("content-type").unwrap_or_else(|| "none".into())
                        ),
                        got[split..].to_vec(),
                    ),
                };
                let mut reply = format!(
                    "HTTP/1.1 200 OK\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(&body);
                let _ = stream.write_all(&reply);
            });
        }
    });
    port
}

/// K5c: the head timeout the streamed download is given. It is generous because
/// it bounds a request's head, which a machine loaded past its core count can
/// take well over the 300 ms it once was to answer (#4479).
const STREAM_HEAD_TIMEOUT_MS: u64 = 3_000;
/// K5c: the gap between the parts of `/chunks`. Four of them make a body of
/// twice [`STREAM_HEAD_TIMEOUT_MS`], which is what the smoke needs: a body that
/// outlasts the head timeout and is not cut by it.
const STREAM_PART_GAP_MS: u64 = 1_500;
/// K5c: the timeout of the upload the downloaded stream is piped into. Its
/// response head only arrives once the whole body has been sent, so it is
/// several times the body's own length.
const STREAM_UPLOAD_TIMEOUT_MS: u64 = 30_000;

/// K5c (#2627): an upstream on `127.0.0.1` for the streamed-body smoke.
/// `/chunks` answers the bytes 0–255 chunked, in four parts `STREAM_PART_GAP_MS`
/// apart, so the body outlasts the `STREAM_HEAD_TIMEOUT_MS` head timeout; `/text` answers `alpha beta
/// gamma` chunked; `/echo` answers the request body it was sent — read chunked
/// or by content-length — with how it was framed as `x-seen-te` and
/// `x-seen-length`.
fn streams_upstream() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind the upstream");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let mut got = Vec::new();
                let fill = |got: &mut Vec<u8>, stream: &mut std::net::TcpStream| -> bool {
                    let mut buf = [0u8; 4096];
                    match stream.read_some(&mut buf) {
                        Ok(0) | Err(_) => false,
                        Ok(n) => {
                            got.extend_from_slice(&buf[..n]);
                            true
                        }
                    }
                };
                let split = loop {
                    if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                    if !fill(&mut got, &mut stream) {
                        return;
                    }
                };
                let head = String::from_utf8_lossy(&got[..split]).to_string();
                let header = |name: &str| {
                    head.lines().find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
                    })
                };
                let te = header("transfer-encoding");
                let length = header("content-length");
                let mut body = Vec::new();
                if te
                    .as_deref()
                    .is_some_and(|t| t.eq_ignore_ascii_case("chunked"))
                {
                    // `<hex size>\r\n<data>\r\n`, until a size of zero.
                    let mut at = split;
                    loop {
                        let line_end = loop {
                            if let Some(i) = got[at..].windows(2).position(|w| w == b"\r\n") {
                                break at + i;
                            }
                            if !fill(&mut got, &mut stream) {
                                return;
                            }
                        };
                        let size_text = String::from_utf8_lossy(&got[at..line_end]).to_string();
                        let size =
                            usize::from_str_radix(size_text.split(';').next().unwrap().trim(), 16)
                                .unwrap_or(0);
                        if size == 0 {
                            break;
                        }
                        while got.len() < line_end + 2 + size + 2 {
                            if !fill(&mut got, &mut stream) {
                                return;
                            }
                        }
                        body.extend_from_slice(&got[line_end + 2..line_end + 2 + size]);
                        at = line_end + 2 + size + 2;
                    }
                } else {
                    let n: usize = length.as_deref().and_then(|v| v.parse().ok()).unwrap_or(0);
                    while got.len() < split + n {
                        if !fill(&mut got, &mut stream) {
                            break;
                        }
                    }
                    body.extend_from_slice(&got[split..(split + n).min(got.len())]);
                }
                let path = head.split_whitespace().nth(1).unwrap_or("/");
                let chunked = |stream: &mut std::net::TcpStream, parts: Vec<Vec<u8>>, gap: u64| {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n",
                    );
                    for part in parts {
                        let mut chunk = format!("{:x}\r\n", part.len()).into_bytes();
                        chunk.extend_from_slice(&part);
                        chunk.extend_from_slice(b"\r\n");
                        let _ = stream.write_all(&chunk);
                        let _ = stream.flush();
                        std::thread::sleep(Duration::from_millis(gap));
                    }
                    let _ = stream.write_all(b"0\r\n\r\n");
                };
                match path {
                    "/chunks" => {
                        let all: Vec<u8> = (0..=255u8).collect();
                        chunked(
                            &mut stream,
                            all.chunks(64).map(<[u8]>::to_vec).collect(),
                            STREAM_PART_GAP_MS,
                        );
                    }
                    "/text" => chunked(
                        &mut stream,
                        vec![b"alpha ".to_vec(), b"beta ".to_vec(), b"gamma".to_vec()],
                        50,
                    ),
                    _ => {
                        let mut reply = format!(
                            "HTTP/1.1 200 OK\r\nx-seen-te: {}\r\nx-seen-length: {}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                            te.unwrap_or_else(|| "none".into()),
                            length.unwrap_or_else(|| "none".into()),
                            body.len()
                        )
                        .into_bytes();
                        reply.extend_from_slice(&body);
                        let _ = stream.write_all(&reply);
                    }
                }
            });
        }
    });
    port
}

/// K5c (#2627): the payload of a chunked HTTP/1.1 body, as [`get`] returns it
/// undecoded.
fn dechunk(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some((size, after)) = rest.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else {
            break;
        };
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].trim_start_matches("\r\n");
    }
    out
}

fn fetch_bytes_source(upstream: u16, streams: u16) -> String {
    format!(
        "context fb.smoke

consumes bynk {{ Fetch, Request, Method, FetchOptions, Redirect, FetchError }}

service api from http {{
\ton GET(\"/round\") () -> Effect[HttpResult[String]] by Visitor given Fetch {{
\t\tlet options = FetchOptions {{ timeout: Some(5.seconds), redirect: Follow }}
\t\tlet down = Request {{ method: Get, url: \"http://127.0.0.1:{upstream}/bin\", contentType: None, authorization: None, headers: Map.empty(), body: None }}
\t\tlet got <- Fetch.receiveBytes(down, options)
\t\tmatch got {{
\t\t\tOk(d) => {{
\t\t\t\tlet up = Request {{ method: Post, url: \"http://127.0.0.1:{upstream}/echo\", contentType: Some(\"application/octet-stream\"), authorization: None, headers: Map.empty(), body: None }}
\t\t\t\tlet echoed <- Fetch.sendBytes(up, d.body, options)
\t\t\t\tmatch echoed {{
\t\t\t\t\tOk(e) => Ok(\"\\(d.body.toBase64()) \\(e.body.toBase64()) \\(e.headers.get(\"x-seen-type\").getOrElse(\"\"))\")
\t\t\t\t\tErr(_) => Ok(\"upload failed\")
\t\t\t\t}}
\t\t\t}}
\t\t\tErr(_) => Ok(\"download failed\")
\t\t}}
\t}}

\t// K5c (#2627): a platform stream, piped from one fetch into the next. The
\t// head timeout bounds the head alone; the body takes twice as long.
\ton GET(\"/stream-round\") () -> Effect[HttpResult[String]] by Visitor given Fetch {{
\t\tlet options = FetchOptions {{ timeout: Some(Duration.millis({STREAM_HEAD_TIMEOUT_MS})), redirect: Follow }}
\t\tlet down = Request {{ method: Get, url: \"http://127.0.0.1:{streams}/chunks\", contentType: None, authorization: None, headers: Map.empty(), body: None }}
\t\tlet got <- Fetch.receiveStream(down, options)
\t\tmatch got {{
\t\t\tOk(d) => {{
\t\t\t\tlet up = Request {{ method: Post, url: \"http://127.0.0.1:{streams}/echo\", contentType: None, authorization: None, headers: Map.empty(), body: None }}
\t\t\t\tlet echoed <- Fetch.sendStream(up, d.body, FetchOptions {{ timeout: Some(Duration.millis({STREAM_UPLOAD_TIMEOUT_MS})), redirect: Follow }})
\t\t\t\tmatch echoed {{
\t\t\t\t\tOk(e) => {{
\t\t\t\t\t\tlet parts <- e.body.collect()
\t\t\t\t\t\tlet all = parts.fold(Bytes.empty(), (acc, b) => acc.concat(b))
\t\t\t\t\t\tOk(\"\\(all.toBase64()) \\(e.headers.get(\"x-seen-te\").getOrElse(\"\")) \\(e.headers.get(\"x-seen-length\").getOrElse(\"\"))\")
\t\t\t\t\t}}
\t\t\t\t\tErr(_) => Ok(\"upload failed\")
\t\t\t\t}}
\t\t\t}}
\t\t\tErr(_) => Ok(\"download failed\")
\t\t}}
\t}}

\ton GET(\"/proxy\") () -> Effect[HttpResult[()]] by Visitor given Fetch {{
\t\tlet down = Request {{ method: Get, url: \"http://127.0.0.1:{streams}/text\", contentType: None, authorization: None, headers: Map.empty(), body: None }}
\t\tlet got <- Fetch.receiveStream(down, FetchOptions {{ timeout: Some(5.seconds), redirect: Follow }})
\t\tmatch got {{
\t\t\tOk(d) => RawStreamed(d.body, \"text/plain\")
\t\t\tErr(_) => BadGateway(\"download failed\")
\t\t}}
\t}}

\ton GET(\"/stream-twice\") () -> Effect[HttpResult[String]] by Visitor given Fetch {{
\t\tlet down = Request {{ method: Get, url: \"http://127.0.0.1:{streams}/text\", contentType: None, authorization: None, headers: Map.empty(), body: None }}
\t\tlet got <- Fetch.receiveStream(down, FetchOptions {{ timeout: Some(5.seconds), redirect: Follow }})
\t\tmatch got {{
\t\t\tOk(d) => {{
\t\t\t\tlet first <- d.body.collect()
\t\t\t\tlet second <- d.body.collect()
\t\t\t\tOk(\"read twice: \\(first.length() + second.length())\")
\t\t\t}}
\t\t\tErr(_) => Ok(\"download failed\")
\t\t}}
\t}}

\ton GET(\"/ready\") () -> Effect[HttpResult[String]] by Visitor {{
\t\tOk(\"ready\")
\t}}
}}
"
    )
}

#[test]
fn fetch_bytes_round_trip_every_byte_on_workerd() {
    // K5b (#2604): `receiveBytes` and `sendBytes` against workerd's own
    // `fetch`: bytes 0–255 come down and go back up unchanged, and the
    // upload's Content-Type is the one the request set.
    //
    // K5c (#2627), in the same Worker (no new smoke is needed):
    // `receiveStream` hands out a platform stream that outlasts its head
    // timeout, `sendStream` pipes it upstream chunked with no content-length,
    // `RawStreamed` re-serves one, and a second read of one faults.
    let upstream = bytes_upstream();
    let streams = streams_upstream();
    let source = fetch_bytes_source(upstream, streams);
    let expected = format!(r#""{ALL_BYTES_BASE64} {ALL_BYTES_BASE64} application/octet-stream""#);
    let streamed = format!(r#""{ALL_BYTES_BASE64} chunked none""#);
    let Some((failures, log)) = run_smoke("fb-smoke", "fb", &source, "/ready", &|port| {
        let mut failures = check_steps(
            port,
            &[
                ("/round", 200, &expected),
                ("/stream-round", 200, &streamed),
                ("/stream-twice", 500, ""),
            ],
        );
        // A `RawStreamed` body has no content-length, so it arrives chunked.
        match get(port, "/proxy") {
            Ok((200, b)) if dechunk(&b) == "alpha beta gamma" => {}
            Ok((s, b)) => {
                failures.push(format!("/proxy: {s} {b:?}, expected 200 alpha beta gamma"))
            }
            Err(e) => failures.push(format!("/proxy: {e}")),
        }
        failures
    }) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "Fetch.receiveBytes/sendBytes/receiveStream/sendStream on workerd disagree with the contract their fake models:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

// ---- Hyperdrive H2 (#3319): `Postgres` through `wrangler dev` ----

/// A Postgres server of the smoke's own, in a scratch directory, on a free
/// port. Absent when no server binaries are installed, and then the smoke
/// skips (or fails under `BYNK_REQUIRE_POSTGRES`).
struct LocalPostgres {
    bin: std::path::PathBuf,
    dir: std::path::PathBuf,
    port: u16,
    /// The operating-system user the server runs as: Postgres refuses to run
    /// as root, so a root test run (a container) hands it to `postgres`.
    user: Option<String>,
}

const REQUIRE_POSTGRES_ENV: &str = "BYNK_REQUIRE_POSTGRES";

impl LocalPostgres {
    /// The directory holding `initdb` and `pg_ctl`: on `PATH`, or where the
    /// distribution packages put them (`/usr/lib/postgresql/<version>/bin`).
    fn find_bin() -> Option<std::path::PathBuf> {
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                if dir.join("initdb").is_file() && dir.join("pg_ctl").is_file() {
                    return Some(dir);
                }
            }
        }
        let mut versions: Vec<_> = fs::read_dir("/usr/lib/postgresql")
            .ok()?
            .flatten()
            .map(|e| e.path().join("bin"))
            .filter(|b| b.join("initdb").is_file() && b.join("pg_ctl").is_file())
            .collect();
        versions.sort();
        versions.pop()
    }

    fn is_root() -> bool {
        Command::new("id")
            .arg("-u")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "0")
            .unwrap_or(false)
    }

    /// Run `program args` as the server's user.
    fn run(&self, program: &Path, args: &[&str]) -> bool {
        let mut command = match &self.user {
            Some(user) => {
                let mut c = Command::new("su");
                let line = std::iter::once(program.display().to_string())
                    .chain(args.iter().map(|a| format!("'{a}'")))
                    .collect::<Vec<_>>()
                    .join(" ");
                c.args([user.as_str(), "-s", "/bin/sh", "-c", &line]);
                c
            }
            None => {
                let mut c = Command::new(program);
                c.args(args);
                c
            }
        };
        command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    /// A started server, or `None` when this machine cannot run one.
    fn start() -> Option<Self> {
        let bin = Self::find_bin()?;
        let dir = std::env::temp_dir().join(format!("bynk-pg-smoke-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).ok()?;
        let user = if Self::is_root() {
            if !Command::new("id")
                .arg("postgres")
                .output()
                .ok()?
                .status
                .success()
            {
                return None;
            }
            Command::new("chown")
                .arg("postgres")
                .arg(&dir)
                .status()
                .ok()?;
            Some("postgres".to_string())
        } else {
            None
        };
        let server = Self {
            bin,
            port: wrangler::ports::free_port(),
            dir,
            user,
        };
        let data = server.dir.join("data");
        let socket = server.dir.display().to_string();
        let options = format!(
            "-p {} -k {socket} -c listen_addresses=127.0.0.1 -c fsync=off",
            server.port
        );
        let started = server.run(
            &server.bin.join("initdb"),
            &[
                "-D",
                &data.display().to_string(),
                "-A",
                "trust",
                "-U",
                "postgres",
            ],
        ) && server.run(
            &server.bin.join("pg_ctl"),
            &[
                "-D",
                &data.display().to_string(),
                "-o",
                &options,
                "-l",
                &server.dir.join("log").display().to_string(),
                "-w",
                "start",
            ],
        );
        started.then_some(server)
    }

    /// A connection string for this server. `trust` authentication takes any
    /// password, so the string still carries one, as a real one does.
    fn url(&self) -> String {
        format!(
            "postgres://postgres:smoke-pw-4711@127.0.0.1:{}/postgres",
            self.port
        )
    }
}

impl Drop for LocalPostgres {
    fn drop(&mut self) {
        let data = self.dir.join("data").display().to_string();
        self.run(
            &self.bin.join("pg_ctl"),
            &["-D", &data, "-m", "immediate", "stop"],
        );
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The `Postgres` smoke's Worker: three instances, one per database the smoke
/// reaches (a real one; a port nothing listens on; a host that does not
/// resolve). The routes answer plain text so a step is one line.
const POSTGRES_SOURCE: &str = r#"context pg.smoke

consumes bynk
consumes bynk.cloudflare { Postgres, PgError, PgReadError, PgValue, PgRun, Sql }

capability Main = Postgres
capability Refused = Postgres
capability Nowhere = Postgres

type Row = { name: String, qty: Int }

fn why(e: PgError) -> String {
	match e {
		PgConstraint(state, _) => "constraint \(state)"
		PgSerialization(_) => "serialization"
		PgConnection(message) => "connection: \(message)"
		PgFailed(state, message) => "failed [\(state)] \(message)"
		_ => "other"
	}
}

service api from http {
	on GET("/ready") () -> Effect[HttpResult[String]] by Visitor {
		Ok("ready")
	}

	on GET("/sql/:name") (name: String) -> Effect[HttpResult[String]] by Visitor given Main {
		let at = Instant.fromIso("2026-02-03T04:05:06Z").getOrElse(Instant.fromEpochMillis(0))
		let raw = Bytes.fromHex("0102").getOrElse(Bytes.empty())
		let meta = "{\"k\":[3]}"
		// A `sql` literal: each hole is a `$n` parameter, and its type picks the value bound.
		let ins <- Main.run(sql"insert into items (name, qty, meta, stamp, raw) values (\(name), \(7), \(PgJson(meta)), \(at), \(raw))")
		let one <- Main.first(sql"select name, qty, meta, stamp, raw from items where name = \(name) and qty = \(7)")
		// A typed read takes its tail as a `Sql`: its holes are `$1` on, the column list binding none.
		let typed <- Main.firstAs[Row](sql"FROM items WHERE name = \(name) AND qty = \(7)")
		let del <- Main.transaction([sql"delete from items where name = \(name)"])
		match typed {
			Ok(Some(row)) => match one {
				Ok(Some(json)) => Ok(json)
				Ok(None) => NotFound
				Err(e) => Ok(why(e))
			}
			_ => Ok("typed read failed")
		}
	}

	on GET("/setup") () -> Effect[HttpResult[String]] by Visitor given Main {
		let dropped <- Main.run("drop table if exists items", [])
		let made <- Main.run("create table items (name text primary key, qty bigint not null, meta jsonb, stamp timestamptz, raw bytea)", [])
		match made {
			Ok(_) => Ok("made")
			Err(e) => Ok(why(e))
		}
	}

	on GET("/insert/:name") (name: String) -> Effect[HttpResult[String]] by Visitor given Main {
		let ran <- Main.run("insert into items (name, qty, meta, stamp, raw) values ($1, $2::bigint, $3::jsonb, $4, $5)", [PgText(name), PgNumeric(1152921504606846976d), PgJson("{\"k\":[1,2]}"), PgTimestamp(Instant.fromIso("2026-01-02T03:04:05Z").getOrElse(Instant.fromEpochMillis(0))), PgBytea(Bytes.fromHex("00ff07").getOrElse(Bytes.empty()))])
		match ran {
			Ok(r) => Ok("inserted \(r.rowCount)")
			Err(e) => Ok(why(e))
		}
	}

	on GET("/all") () -> Effect[HttpResult[String]] by Visitor given Main {
		let rows <- Main.all("select name, qty, meta, stamp, raw from items order by name", [])
		match rows {
			Ok(json) => Ok(json)
			Err(e) => Ok(why(e))
		}
	}

	on GET("/first/:name") (name: String) -> Effect[HttpResult[String]] by Visitor given Main {
		let one <- Main.first("select name, qty from items where name = $1", [PgText(name)])
		match one {
			Ok(Some(json)) => Ok(json)
			Ok(None) => NotFound
			Err(e) => Ok(why(e))
		}
	}

	on GET("/update/:name") (name: String) -> Effect[HttpResult[String]] by Visitor given Main {
		let ran <- Main.run("update items set qty = qty + 1 where name = $1", [PgText(name)])
		match ran {
			Ok(r) => Ok("updated \(r.rowCount)")
			Err(e) => Ok(why(e))
		}
	}

	on GET("/bad") () -> Effect[HttpResult[String]] by Visitor given Main {
		let rows <- Main.all("select * from no_such_table", [])
		match rows {
			Ok(json) => Ok(json)
			Err(e) => Ok(why(e))
		}
	}

	on GET("/refused") () -> Effect[HttpResult[String]] by Visitor given Refused {
		let rows <- Refused.all("select 1", [])
		match rows {
			Ok(json) => Ok(json)
			Err(e) => Ok(why(e))
		}
	}

	on GET("/nowhere") () -> Effect[HttpResult[String]] by Visitor given Nowhere {
		let rows <- Nowhere.all("select 1", [])
		match rows {
			Ok(json) => Ok(json)
			Err(e) => Ok(why(e))
		}
	}
}
"#;

/// A JSON string body's text; the body itself when it is not one.
fn unquote(body: &str) -> String {
    serde_json::from_str::<String>(body).unwrap_or_else(|_| body.to_string())
}

#[test]
fn workers_postgres_runs_through_hyperdrive_on_workerd() {
    let Some(postgres) = LocalPostgres::start() else {
        if require::is_required(REQUIRE_POSTGRES_ENV) {
            panic!("{REQUIRE_POSTGRES_ENV} is set but no Postgres server could be started");
        }
        eprintln!(
            "\n!!! POSTGRES SMOKE SKIPPED !!!\nno Postgres server binaries (`initdb`, `pg_ctl`) were found, or one could not be started\n"
        );
        return;
    };
    // The local strings, set on `wrangler dev` alone, as `bynk dev` sets them
    // from `[dev.hyperdrive]`. The dead ones are a port nothing listens on and
    // a name that does not resolve, each with a password and user to look for
    // in what comes back.
    let main = postgres.url();
    let refused = "postgres://deadly:refused-pw-9001@127.0.0.1:1/db".to_string();
    let nowhere = "postgres://ghost:nowhere-pw-9002@no-such-host.invalid:5432/db".to_string();
    let prefix = "CLOUDFLARE_HYPERDRIVE_LOCAL_CONNECTION_STRING_";
    let env = [
        (format!("{prefix}HYPERDRIVE_MAIN"), main.clone()),
        (format!("{prefix}HYPERDRIVE_REFUSED"), refused.clone()),
        (format!("{prefix}HYPERDRIVE_NOWHERE"), nowhere.clone()),
    ];
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let Some((failures, log)) = run_smoke_with(
        "pg-smoke",
        "pg",
        POSTGRES_SOURCE,
        &[],
        // The first-party `postgres` package, from the emitted
        // `package.json` (ADR 0808): the Worker imports it, so its `node:*`
        // imports must resolve under the emitted compatibility date.
        &install_npm_dependencies,
        "/ready",
        &env,
        &|port| {
            // A handler's `String` is a JSON string on the wire.
            let q = |text: &str| serde_json::to_string(text).unwrap();
            let all = q(
                r#"[{"name":"a","qty":"1152921504606846976","meta":{"k":[1,2]},"stamp":"2026-01-02T03:04:05.000Z","raw":"AP8H"},{"name":"b","qty":"1152921504606846976","meta":{"k":[1,2]},"stamp":"2026-01-02T03:04:05.000Z","raw":"AP8H"}]"#,
            );
            let first = q(r#"{"name":"a","qty":"1152921504606846976"}"#);
            let (made, inserted, updated, none, duplicate) = (
                q("made"),
                q("inserted 1"),
                q("updated 1"),
                q("updated 0"),
                q("constraint 23505"),
            );
            let sql_row = q(
                r#"{"name":"s","qty":"7","meta":{"k":[3]},"stamp":"2026-02-03T04:05:06.000Z","raw":"AQI="}"#,
            );
            let mut failures = check_steps(
                port,
                &[
                    ("/setup", 200, &made),
                    ("/insert/a", 200, &inserted),
                    ("/insert/b", 200, &inserted),
                    // `all` and `first`: the rules of ADR 0799 F. `int8` is a
                    // string (nothing past 2^53 is lost), `timestamptz` is
                    // ISO-8601, `bytea` is base64 and `jsonb` is nested.
                    ("/all", 200, &all),
                    ("/first/a", 200, &first),
                    ("/first/zzz", 404, ""),
                    ("/update/a", 200, &updated),
                    ("/update/zzz", 200, &none),
                    // A `sql` literal's holes are `$1…`, each bound as its type's `Pg` value
                    // (a hand-written `PgJson` as itself), in a `first` and a `transaction`.
                    ("/sql/s", 200, &sql_row),
                    // A unique violation is `PgConstraint` with its SQLSTATE.
                    ("/insert/a", 200, &duplicate),
                ],
            );
            // An error in the statement itself is `PgFailed` with its
            // SQLSTATE and the database's message.
            match get(port, "/bad") {
                Ok((200, body)) if unquote(&body).starts_with("failed [42P01]") => {}
                other => failures.push(format!("/bad: expected `failed [42P01] …`, got {other:?}")),
            }
            // A database that cannot be reached is an answer, not a fault,
            // and its message never carries the host, the user or the
            // password of the connection string.
            for (path, dead, secrets) in [
                (
                    "/refused",
                    &refused,
                    ["127.0.0.1:1", "deadly", "refused-pw-9001"],
                ),
                (
                    "/nowhere",
                    &nowhere,
                    ["no-such-host", "ghost", "nowhere-pw-9002"],
                ),
            ] {
                match get(port, path) {
                    Ok((200, body)) => {
                        let body = unquote(&body);
                        // A socket error under local Hyperdrive carries no
                        // driver `code`; it is `PgConnection` all the same
                        // (H3, #3320), with a fixed message.
                        if !body.starts_with("connection:") {
                            failures.push(format!("{path}: not a `PgConnection`: {body}"));
                        }
                        for secret in secrets {
                            if body.contains(secret) {
                                failures.push(format!(
                                    "{path}: the answer holds `{secret}` of the connection string: {body}"
                                ));
                            }
                        }
                        if body.contains(dead.as_str()) {
                            failures.push(format!("{path}: the answer holds the whole string"));
                        }
                    }
                    other => failures.push(format!("{path}: expected a 200 answer, got {other:?}")),
                }
            }
            failures
        },
    ) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "`Postgres` on workerd disagrees with the contract:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
    // No password in what `wrangler dev` logged. (Its own diagnostics name a
    // host it cannot reach, the local test string's, which is workerd's
    // output and not Bynk's.)
    for secret in ["smoke-pw-4711", "refused-pw-9001", "nowhere-pw-9002"] {
        assert!(
            !log.contains(secret),
            "the wrangler log holds `{secret}`:\n{log}"
        );
    }
}

// ---- Hyperdrive H5 (#3322): `MySql` through `wrangler dev` ----

/// A MariaDB server of the smoke's own, in a scratch directory, on a free port.
/// Absent when no server binaries are installed, and then the smoke skips (or
/// fails under `BYNK_REQUIRE_MYSQL`). It runs with `--skip-grant-tables`, so any
/// user and password are accepted and the connection string still carries both,
/// as a real one does. Under `BYNK_MYSQL_SMOKE_PORT` the smoke uses an existing
/// server instead (CI's service container), which does check them.
struct LocalMySql {
    /// The scratch directory of a server the smoke started; `None` for an
    /// existing one, which leaves nothing to remove.
    dir: Option<std::path::PathBuf>,
    port: u16,
    server: Option<std::process::Child>,
}

const REQUIRE_MYSQL_ENV: &str = "BYNK_REQUIRE_MYSQL";

/// The port of a server someone else started, when set: CI's MariaDB service
/// container. That server must already have a database `smoke` and a user
/// `smoke` with the password in [`LocalMySql::url`]. The smoke's `/setup` drops
/// and recreates its table, so a reused server is fine.
const MYSQL_PORT_ENV: &str = "BYNK_MYSQL_SMOKE_PORT";

impl LocalMySql {
    fn find(names: &[&str]) -> Option<std::path::PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .chain(["/usr/sbin", "/usr/bin"].map(std::path::PathBuf::from))
            .find_map(|dir| names.iter().map(|n| dir.join(n)).find(|p| p.is_file()))
    }

    /// A started server with a database `smoke`, or `None` when this machine
    /// cannot run one.
    fn start() -> Option<Self> {
        if let Some(port) = std::env::var(MYSQL_PORT_ENV).ok().filter(|p| !p.is_empty()) {
            let port = port
                .parse()
                .unwrap_or_else(|_| panic!("{MYSQL_PORT_ENV} is not a port: {port}"));
            // Probe it now, so a missing server fails as `BYNK_REQUIRE_MYSQL`
            // says rather than later as a connection error inside the smoke.
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(5)).ok()?;
            return Some(Self {
                dir: None,
                port,
                server: None,
            });
        }
        let server_bin = Self::find(&["mariadbd", "mysqld"])?;
        let install = Self::find(&["mariadb-install-db", "mysql_install_db"])?;
        let client = Self::find(&["mariadb", "mysql"])?;
        let dir = std::env::temp_dir().join(format!("bynk-mysql-smoke-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let data = dir.join("data");
        fs::create_dir_all(&data).ok()?;
        let installed = Command::new(&install)
            .args(["--no-defaults", "--user=root", "--skip-test-db"])
            .arg(format!("--datadir={}", data.display()))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()?
            .success();
        if !installed {
            let _ = fs::remove_dir_all(&dir);
            return None;
        }
        let socket = dir.join("mysql.sock");
        let mut me = Self {
            port: wrangler::ports::free_port(),
            dir: Some(dir),
            server: None,
        };
        me.server = Some(
            Command::new(&server_bin)
                .args(["--no-defaults", "--user=root", "--skip-grant-tables"])
                .arg(format!("--datadir={}", data.display()))
                .arg(format!("--socket={}", socket.display()))
                .arg(format!("--port={}", me.port))
                .arg("--bind-address=127.0.0.1")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()?,
        );
        // Wait for the socket to answer, then make the database.
        for _ in 0..100 {
            let ok = Command::new(&client)
                .args(["--no-defaults", "--user=root"])
                .arg(format!("--socket={}", socket.display()))
                .args(["-e", "create database if not exists smoke"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                return Some(me);
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        None
    }

    /// A connection string for this server.
    fn url(&self) -> String {
        format!("mysql://smoke:smoke-pw-4712@127.0.0.1:{}/smoke", self.port)
    }
}

impl Drop for LocalMySql {
    fn drop(&mut self) {
        if let Some(server) = self.server.as_mut() {
            let _ = server.kill();
            let _ = server.wait();
        }
        if let Some(dir) = &self.dir {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// The `MySql` smoke's Worker: three instances, one per database the smoke
/// reaches (a real one; a port nothing listens on; a host that does not
/// resolve), as the Postgres smoke has.
const MYSQL_SOURCE: &str = r#"context my.smoke

consumes bynk
consumes bynk.cloudflare { MySql, MySqlError, MySqlReadError, MySqlValue, MySqlRun, MySqlStatement, Sql }

capability Main = MySql
capability Refused = MySql
capability Nowhere = MySql

fn why(e: MySqlError) -> String {
	match e {
		MySqlConstraint(code, _) => "constraint \(code)"
		MySqlSerialization(code, _) => "serialization \(code)"
		MySqlConnection(message) => "connection: \(message)"
		MySqlFailed(code, message) => "failed [\(code)] \(message)"
		_ => "other"
	}
}

type Item = { name: String, big: String, flag: Bool }

service api from http {
	on GET("/ready") () -> Effect[HttpResult[String]] by Visitor {
		Ok("ready")
	}

	on GET("/sql/:name") (name: String) -> Effect[HttpResult[String]] by Visitor given Main {
		let raw = Bytes.fromHex("0102").getOrElse(Bytes.empty())
		let big = "5"
		let at = "2026-02-03 04:05:06"
		let doc = "{\"k\":[3]}"
		// A `sql` literal: each hole is a `?` parameter, and its type picks the value bound.
		let ins <- Main.run(sql"insert into items (name, big, flag, at, doc, raw) values (\(name), \(MySqlUnsigned(big)), \(true), \(MySqlDateTime(at)), \(MySqlJson(doc)), \(raw))")
		let one <- Main.first(sql"select name, big, flag from items where name = \(name) and flag = \(true)")
		// A typed read takes its tail as a `Sql`: each hole is a `?`, the column list binding none.
		let typed <- Main.firstAs[Item](sql"FROM items WHERE name = \(name) AND flag = \(true)")
		let del <- Main.transaction([sql"delete from items where name = \(name)"])
		match typed {
			Ok(Some(item)) => match one {
				Ok(Some(json)) => Ok(json)
				Ok(None) => NotFound
				Err(e) => Ok(why(e))
			}
			_ => Ok("typed read failed")
		}
	}

	on GET("/setup") () -> Effect[HttpResult[String]] by Visitor given Main {
		let dropped <- Main.run("drop table if exists items", [])
		let made <- Main.run("create table items (name varchar(64) primary key, big bigint unsigned not null, flag tinyint(1) not null, at datetime not null, doc json, raw blob, id int auto_increment unique)", [])
		match made {
			Ok(_) => Ok("made")
			Err(e) => Ok(why(e))
		}
	}

	on GET("/insert/:name") (name: String) -> Effect[HttpResult[String]] by Visitor given Main {
		let ran <- Main.run("insert into items (name, big, flag, at, doc, raw) values (?, ?, ?, ?, ?, ?)", [MySqlText(name), MySqlUnsigned("18446744073709551615"), MySqlBoolean(true), MySqlDateTime("2026-01-02 03:04:05"), MySqlJson("{\"k\":[1,2]}"), MySqlBytes(Bytes.fromHex("00ff07").getOrElse(Bytes.empty()))])
		match ran {
			Ok(r) => Ok("inserted \(r.rowCount) id \(r.insertId)")
			Err(e) => Ok(why(e))
		}
	}

	on GET("/all") () -> Effect[HttpResult[String]] by Visitor given Main {
		let rows <- Main.all("select name, big, flag, at, doc, raw from items order by name limit ?, ?", [MySqlInteger(0), MySqlInteger(10)])
		match rows {
			Ok(json) => Ok(json)
			Err(e) => Ok(why(e))
		}
	}

	on GET("/typed") () -> Effect[HttpResult[String]] by Visitor given Main {
		let rows <- Main.select[Item]("FROM items WHERE name <> ? ORDER BY name", [MySqlText("zzz")])
		match rows {
			Ok(list) => Ok("typed \(list.length())")
			Err(MySqlSql(e)) => Ok(why(e))
			Err(MySqlDecode(_)) => Ok("decode")
		}
	}

	on GET("/first/:name") (name: String) -> Effect[HttpResult[String]] by Visitor given Main {
		let one <- Main.first("select name, big from items where name = ?", [MySqlText(name)])
		match one {
			Ok(Some(json)) => Ok(json)
			Ok(None) => NotFound
			Err(e) => Ok(why(e))
		}
	}

	on GET("/update/:name") (name: String) -> Effect[HttpResult[String]] by Visitor given Main {
		let ran <- Main.run("update items set flag = ? where name = ?", [MySqlBoolean(false), MySqlText(name)])
		match ran {
			Ok(r) => Ok("updated \(r.rowCount)")
			Err(e) => Ok(why(e))
		}
	}

	on GET("/tx") () -> Effect[HttpResult[String]] by Visitor given Main {
		let done <- Main.transaction([
			MySqlStatement { sql: "insert into items (name, big, flag, at) values (?, 1, 0, '2026-01-02 03:04:05')", params: [MySqlText("t1")] },
			MySqlStatement { sql: "insert into items (name, big, flag, at) values (?, 1, 0, '2026-01-02 03:04:05')", params: [MySqlText("a")] },
		])
		match done {
			Ok(_) => Ok("applied")
			Err(e) => Ok(why(e))
		}
	}

	on GET("/tx-count") () -> Effect[HttpResult[String]] by Visitor given Main {
		let rows <- Main.first("select count(*) as n from items where name = ?", [MySqlText("t1")])
		match rows {
			Ok(Some(json)) => Ok(json)
			Ok(None) => Ok("none")
			Err(e) => Ok(why(e))
		}
	}

	on GET("/bad") () -> Effect[HttpResult[String]] by Visitor given Main {
		let rows <- Main.all("select * from no_such_table", [])
		match rows {
			Ok(json) => Ok(json)
			Err(e) => Ok(why(e))
		}
	}

	on GET("/refused") () -> Effect[HttpResult[String]] by Visitor given Refused {
		let rows <- Refused.all("select 1", [])
		match rows {
			Ok(json) => Ok(json)
			Err(e) => Ok(why(e))
		}
	}

	on GET("/nowhere") () -> Effect[HttpResult[String]] by Visitor given Nowhere {
		let rows <- Nowhere.all("select 1", [])
		match rows {
			Ok(json) => Ok(json)
			Err(e) => Ok(why(e))
		}
	}
}
"#;

#[test]
fn workers_mysql_runs_through_hyperdrive_on_workerd() {
    let Some(mysql) = LocalMySql::start() else {
        if require::is_required(REQUIRE_MYSQL_ENV) {
            panic!("{REQUIRE_MYSQL_ENV} is set but no MySQL or MariaDB server could be started");
        }
        eprintln!(
            "\n!!! MYSQL SMOKE SKIPPED !!!\nno MySQL or MariaDB server binaries (`mariadbd`, `mariadb-install-db`) were found, or one could not be started\n"
        );
        return;
    };
    let main = mysql.url();
    let refused = "mysql://deadly:refused-pw-9003@127.0.0.1:1/db".to_string();
    let nowhere = "mysql://ghost:nowhere-pw-9004@no-such-host.invalid:3306/db".to_string();
    let prefix = "CLOUDFLARE_HYPERDRIVE_LOCAL_CONNECTION_STRING_";
    let env = [
        (format!("{prefix}HYPERDRIVE_MAIN"), main.clone()),
        (format!("{prefix}HYPERDRIVE_REFUSED"), refused.clone()),
        (format!("{prefix}HYPERDRIVE_NOWHERE"), nowhere.clone()),
    ];
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let Some((failures, log)) = run_smoke_with(
        "my-smoke",
        "my",
        MYSQL_SOURCE,
        &[],
        // The first-party `mysql2` package, from the emitted `package.json`
        // (ADR 0808): the Worker imports it, so its `node:*` imports must
        // resolve under the emitted compatibility date, and `disableEval`
        // must be enough for workerd.
        &install_npm_dependencies,
        "/ready",
        &env,
        &|port| {
            let q = |text: &str| serde_json::to_string(text).unwrap();
            let (made, duplicate, updated, none) = (
                q("made"),
                q("constraint 1062"),
                q("updated 1"),
                q("updated 0"),
            );
            let mut failures = check_steps(
                port,
                &[
                    ("/setup", 200, &made),
                    ("/insert/a", 200, &q("inserted 1 id 1")),
                    ("/insert/b", 200, &q("inserted 1 id 2")),
                    ("/first/zzz", 404, ""),
                    ("/update/a", 200, &updated),
                    ("/update/zzz", 200, &none),
                    // A duplicate key is `MySqlConstraint` with MySQL's number.
                    ("/insert/a", 200, &duplicate),
                    ("/typed", 200, &q("typed 2")),
                    // A transaction whose second statement fails applies
                    // nothing: `t1` was rolled back.
                    ("/tx", 200, &duplicate),
                    ("/tx-count", 200, &q(r#"{"n":"0"}"#)),
                    // A `sql` literal's holes are `?`, each bound as its type's `MySql` value
                    // (a hand-written one as itself), in a `first` and a `transaction`.
                    ("/sql/s", 200, &q(r#"{"name":"s","big":"5","flag":true}"#)),
                ],
            );
            // The rows: a `BIGINT UNSIGNED` past 2^63 is text, a `TINYINT(1)` a
            // flag, a `DATETIME` the server's text with no zone, a `JSON`
            // column nested and a `BLOB` base64.
            let all = q(
                r#"[{"name":"a","big":"18446744073709551615","flag":false,"at":"2026-01-02 03:04:05","doc":{"k":[1,2]},"raw":"AP8H"},{"name":"b","big":"18446744073709551615","flag":true,"at":"2026-01-02 03:04:05","doc":{"k":[1,2]},"raw":"AP8H"}]"#,
            );
            match get(port, "/all") {
                Ok((200, body)) if body == all => {}
                other => failures.push(format!("/all: expected {all}, got {other:?}")),
            }
            match get(port, "/first/a") {
                Ok((200, body))
                    if unquote(&body) == r#"{"name":"a","big":"18446744073709551615"}"# => {}
                other => failures.push(format!("/first/a: unexpected {other:?}")),
            }
            // An error in the statement itself is `MySqlFailed` with its
            // number (1146, a missing table) and the database's message.
            match get(port, "/bad") {
                Ok((200, body)) if unquote(&body).starts_with("failed [1146]") => {}
                other => failures.push(format!("/bad: expected `failed [1146] …`, got {other:?}")),
            }
            for (path, dead, secrets) in [
                (
                    "/refused",
                    &refused,
                    ["127.0.0.1:1", "deadly", "refused-pw-9003"],
                ),
                (
                    "/nowhere",
                    &nowhere,
                    ["no-such-host", "ghost", "nowhere-pw-9004"],
                ),
            ] {
                match get(port, path) {
                    Ok((200, body)) => {
                        let body = unquote(&body);
                        if !body.starts_with("connection:") {
                            failures.push(format!("{path}: not a `MySqlConnection`: {body}"));
                        }
                        for secret in secrets {
                            if body.contains(secret) {
                                failures.push(format!(
                                    "{path}: the answer holds `{secret}` of the connection string: {body}"
                                ));
                            }
                        }
                        if body.contains(dead.as_str()) {
                            failures.push(format!("{path}: the answer holds the whole string"));
                        }
                    }
                    other => failures.push(format!("{path}: expected a 200 answer, got {other:?}")),
                }
            }
            failures
        },
    ) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "`MySql` on workerd disagrees with the contract:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
    for secret in ["smoke-pw-4712", "refused-pw-9003", "nowhere-pw-9004"] {
        assert!(
            !log.contains(secret),
            "the wrangler log holds `{secret}`:\n{log}"
        );
    }
}

const AI_SOURCE: &str = "context ai.smoke

consumes bynk
consumes bynk.cloudflare { Ai, AiError }

service api from http {
\ton GET(\"/ready\") () -> Effect[HttpResult[String]] by Visitor {
\t\tOk(\"ready\")
\t}

\ton GET(\"/stream/:model\") (model: String) -> Effect[HttpResult[String]] by Visitor given Ai {
\t\tlet started <- Ai.runStream(\"@cf/test/\\(model)\", \"{\\\"prompt\\\": \\\"hi\\\"}\")
\t\tmatch started {
\t\t\tOk(s) => Streaming(s)
\t\t\tErr(ModelNotFound) => NotFound
\t\t\tErr(_) => ServerError(\"model unavailable\")
\t\t}
\t}
}
";

/// A fake of Cloudflare's AI binding, in front of the compiled Worker: the real
/// `AI` binding runs models on the account, so the Worker's `[ai]` stanza is
/// taken out and `env.AI` is this instead. Its streams are what the platform
/// documents for `stream: true`, a `ReadableStream` of Server-Sent Events bytes,
/// cut mid-event so the decoder meets a boundary inside an event. The Worker
/// counts how many of them were cancelled at `/__cancelled`.
const AI_FAKE_ENTRY: &str = r#"import real from "./index.real.js";
export * from "./index.real.js";

globalThis.__cancelled = 0;
const enc = new TextEncoder();

function sse(chunks, { failAfter, hold } = {}) {
  let i = 0;
  return new ReadableStream({
    async pull(controller) {
      if (failAfter !== undefined && i === failAfter) return controller.error(new Error("connection reset"));
      if (i < chunks.length) controller.enqueue(enc.encode(chunks[i]));
      else if (hold) {
        // A model still generating: an event every so often, so the Worker is
        // never idle for good (workerd calls that hung code) and a write to a
        // client that has gone is how the platform finds out.
        await new Promise((resolve) => setTimeout(resolve, 100));
        controller.enqueue(enc.encode('data: {"response":"tick"}\n\n'));
        return;
      }
      else controller.close();
      i += 1;
    },
    cancel() { globalThis.__cancelled += 1; },
  });
}

const EVENTS = ['data: {"response":"h', 'e"}\n\nda', 'ta: {"response":"llo"}\n\ndata: [DO', "NE]\n\n"];

const AI = {
  async run(model, input) {
    if (input.stream !== true || input.prompt !== "hi") throw new Error("5004: the binding sent " + JSON.stringify(input));
    switch (model) {
      case "@cf/test/stream": return sse(EVENTS);
      case "@cf/test/broken": return sse(EVENTS, { failAfter: 2 });
      case "@cf/test/forever": return sse(['data: {"response":"first"}\n\n'], { hold: true });
      case "@cf/test/missing": throw new Error("5007: No such model `" + model + "` or task");
      default: throw new Error("3040: Capacity temporarily exceeded");
    }
  },
};

export default {
  ...real,
  fetch(request, env, ctx) {
    if (new URL(request.url).pathname === "/__cancelled") return new Response(String(globalThis.__cancelled));
    return real.fetch(request, { ...env, AI }, ctx);
  },
};
"#;

/// Take the `[ai]` stanza out of the compiled Worker and put [`AI_FAKE_ENTRY`] in
/// front of its entry point.
fn fake_ai(dir: &Path) -> Option<String> {
    let toml = dir.join("wrangler.toml");
    let text = fs::read_to_string(&toml).ok()?;
    if !text.contains("[ai]") {
        return Some("the compiled Worker has no [ai] stanza".to_string());
    }
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| *l != "[ai]" && !l.starts_with("binding = \"AI\""))
        .collect();
    fs::write(&toml, kept.join("\n") + "\n").ok()?;
    fs::rename(dir.join("index.js"), dir.join("index.real.js")).ok()?;
    fs::write(dir.join("index.js"), AI_FAKE_ENTRY).ok()?;
    None
}

/// `GET path` over a raw socket, read until `needle` has arrived, then dropped:
/// a client that disconnects mid-stream.
fn get_then_hang_up(port: u16, path: &str, needle: &str) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let mut stream = std::net::TcpStream::connect(&addr).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut seen = Vec::new();
    let mut buf = [0u8; 512];
    while !String::from_utf8_lossy(&seen).contains(needle) {
        let n = stream.read_some(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err(format!(
                "closed before {needle:?}: {:?}",
                String::from_utf8_lossy(&seen)
            ));
        }
        seen.extend_from_slice(&buf[..n]);
    }
    Ok(())
}

#[test]
fn workers_ai_stream_decodes_and_cancels_on_workerd() {
    // #3478: `Ai.runStream` against a fake `env.AI` on workerd's own streams:
    // each event (whatever the byte chunking, `[DONE]` consumed) is one SSE
    // event of the Bynk response, a refusal before the stream is an ordinary
    // response, a failure after the first event aborts the response, and a
    // client that hangs up cancels the model's stream.
    let Some((mut failures, log)) = run_smoke_with(
        "ai-smoke",
        "ai",
        AI_SOURCE,
        &[],
        &fake_ai,
        "/ready",
        &[],
        &|port| {
            let mut failures = Vec::new();
            match get(port, "/stream/stream") {
                Ok((200, body)) => {
                    let body = dechunk(&body);
                    let expected =
                        "data: {\"response\":\"he\"}\n\ndata: {\"response\":\"llo\"}\n\n";
                    if body != expected {
                        failures.push(format!("/stream/stream: {body:?}, expected {expected:?}"));
                    }
                }
                other => failures.push(format!("/stream/stream: {other:?}")),
            }
            failures.extend(check_steps(
                port,
                &[("/stream/missing", 404, ""), ("/stream/busy", 500, "")],
            ));
            // The head is sent with the first event, so a failure after it can
            // only cut the response short: the second event never arrives and
            // the chunked body is never ended.
            match get(port, "/stream/broken") {
                Ok((_, body)) if body.contains("llo") || body.ends_with("0\r\n\r\n") => {
                    failures.push(format!("/stream/broken ran on past the failure: {body:?}"))
                }
                _ => {}
            }
            match get_then_hang_up(port, "/stream/forever", "first") {
                Ok(()) => {
                    let deadline = Instant::now() + Duration::from_secs(15);
                    let mut cancelled = 0;
                    while Instant::now() < deadline {
                        cancelled = get(port, "/__cancelled")
                            .ok()
                            .and_then(|(_, b)| b.trim().parse::<u32>().ok())
                            .unwrap_or(0);
                        if cancelled >= 1 {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                    if cancelled < 1 {
                        failures.push(format!(
                            "a client that hung up did not cancel the model's stream (cancelled: {cancelled})"
                        ));
                    }
                }
                Err(e) => failures.push(format!("/stream/forever: {e}")),
            }
            failures
        },
    ) else {
        return;
    };
    failures.retain(|f| !f.is_empty());
    assert!(
        failures.is_empty(),
        "Ai.runStream on workerd disagrees with the contract its fake models:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

/// #4578: two smokes that name the same project (`q-smoke`) must not share a scratch directory,
/// or each deletes the other's `wrangler.log` while it runs.
#[test]
fn two_smokes_of_one_project_name_do_not_share_a_scratch_directory() {
    let first = scratch_dir("q-smoke");
    let second = scratch_dir("q-smoke");
    assert_ne!(first, second);
    assert_ne!(scratch_dir("q-smoke"), scratch_dir("p-smoke"));
}
