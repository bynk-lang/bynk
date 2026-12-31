//! #3517 (slice 1c): a `from tail` consumer against a real `workerd`.
//!
//! Slice 0's probe (`scripts/probes/tail-workers-local`) showed that a Tail Worker receives a
//! producer's trace events across two `wrangler dev` processes joined through the dev registry.
//! This runs the same topology with the Workers Bynk compiles: a producer context `tail.app`
//! (three `GET` routes: one answers `200`, one answers `500`, one faults) and a consumer context `tail.logs`
//! whose `from tail` handler logs one line per event. `bynk.toml` names the consumer in
//! `[deploy] tail_consumers`, so the build writes `[[tail_consumers]]` into the producer's
//! `wrangler.toml`, and the test asserts it did.
//!
//! The producer's link to the consumer is made through the dev registry after the producer is
//! `Ready`, and an event for a request served before it is `[connected]` is dropped (#5478), so the
//! requests whose events are asserted on are made after wrangler reports the link; the readiness
//! probe is another route (`204`) whose own event nothing asserts on.
//!
//! What it pins, on the platform and not on a double:
//!
//! - the Worker's `tail()` export is called, and the lenient decode accepts what the platform
//!   sends (`outcome`, a `fetch` event's `request` and `response.status`, `logs`);
//! - a returned `500` reads as outcome `ok` with status `500` (the consumer logs both), the
//!   reading `status` is kept beside `outcome` for;
//! - the producer logs the commit in its facts beside that `500` and beside a fault, and the event carries it, though the
//!   platform gives a Tail Worker nothing about the version but its id;
//! - the consumer never receives its own events (the project's list names it, so it is an
//!   observer and gets no `[[tail_consumers]]` itself): every event it logs has a `fetch`
//!   status, which a self-tailed invocation would not.
//!
//! No assertion is made for a handler that throws: a local run reports `ok` for it, and only
//! production reports `exception`.
//!
//! Skips loudly without the toolchain; a non-empty `BYNK_REQUIRE_WORKERD` (Linux CI sets `1`)
//! turns the skip into a failure.

use bynk_driver::project::BuildTarget;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

#[path = "../require/mod.rs"]
mod require;
#[path = "../wrangler/mod.rs"]
mod wrangler;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_WORKERD";
const WRANGLER: &str = wrangler::SPEC;

/// What `bynk deploy` would record in the producer's facts. It logs it beside a `500`.
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

const SOURCE_APP: &str = r#"context tail.app

service api from http {
  on GET("/ok") () -> Effect[HttpResult[String]] by v: Visitor {
    Ok("fine")
  }

  on GET("/boom") () -> Effect[HttpResult[String]] by v: Visitor {
    ServerError("boom")
  }

  on GET("/broken/:n") (n: Int) -> Effect[HttpResult[Int]] by v: Visitor {
    Ok(n * n)
  }

  on GET("/ready") () -> Effect[HttpResult[String]] by v: Visitor {
    NoContent
  }
}
"#;

const SOURCE_LOGS: &str = r#"context tail.logs

consumes bynk { Logger }
consumes bynk.cloudflare { TraceEvent, TraceOutcome }

fn outcomeOf(e: TraceEvent) -> String {
  match e.outcome {
    OutcomeOk => "ok"
    OutcomeException => "exception"
    _ => "other"
  }
}

service ship from tail {
  on trace(events: List[TraceEvent]) -> Effect[()] given Logger {
    let summary = events.map((e) => "tail event \(outcomeOf(e)) status \(e.status.getOrElse(0)) script \(e.scriptName.getOrElse("none")) commit \(e.commit.getOrElse("none")) path \(e.request.map((r) => r.path).getOrElse("none"))").join(" ; ")
    let _ <- Logger.info("tail batch of \(events.length()): \(summary)")
    Effect.pure(())
  }
}
"#;

fn tool_exists(name: &str) -> bool {
    which::which(name).is_ok()
}

fn skip(reason: &str) -> bool {
    eprintln!("\n!!! TAIL WORKER (WORKERD) SKIPPED !!!\n{reason}\n");
    if require::is_required(REQUIRE_ENV) {
        panic!("{REQUIRE_ENV} is set but {reason}");
    }
    true
}

/// Both `wrangler dev`s, stopped together on every exit path.
struct Wranglers(Vec<wrangler::Wrangler>);

impl Drop for Wranglers {
    fn drop(&mut self) {
        wrangler::stop_all(&mut self.0);
    }
}

/// One `GET`, HTTP/1.1, connection-close: the status and the body.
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
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("no status line: {:?}", response.lines().next()))?;
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    Ok((status, body))
}

fn read_log(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| format!("<could not read {path:?}: {e}>"))
}

#[test]
fn a_tail_consumer_receives_a_producers_events_on_workerd() {
    if !tool_exists("npx") && skip("`npx` is not on PATH") {
        return;
    }
    if !tool_exists("node") && skip("`node` is not on PATH") {
        return;
    }

    let tmp = std::env::temp_dir().join(format!("bynk-tail-workerd-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj");
    fs::create_dir_all(proj.join("tail")).unwrap();
    fs::write(
        proj.join("bynk.toml"),
        "[project]\nname = \"tail-smoke\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.tail\"]\n\n[deploy]\ntail_consumers = [\"tail.logs\"]\n",
    )
    .unwrap();
    fs::write(proj.join("tail/app.bynk"), SOURCE_APP).unwrap();
    fs::write(proj.join("tail/logs.bynk"), SOURCE_LOGS).unwrap();

    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(proj.clone()).target(BuildTarget::Workers),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the tail project to workers:\n{}",
            bynk_driver::render::render_project_errors(&failure.flatten())
        ),
    };
    let out = bynk_driver::strip::strip_project_to_js(out).expect("the tail project strips to JS");
    bynk_driver::write_output(&out, &tmp).unwrap();

    let names = ["logs", "app"];
    let dirs: Vec<_> = names
        .iter()
        .map(|n| tmp.join(format!("workers/tail-{n}")))
        .collect();
    for dir in &dirs {
        assert!(
            dir.join("index.js").is_file() && dir.join("wrangler.toml").is_file(),
            "expected {dir:?}: context dasherisation changed?"
        );
    }
    // The wiring is the build's: the producer names the consumer, and the consumer names no one.
    let producer_config = read_log(&dirs[1].join("wrangler.toml"));
    assert!(
        producer_config.contains("[[tail_consumers]]\nservice = \"tail-logs\""),
        "the producer's wrangler.toml names the consumer:\n{producer_config}"
    );
    let consumer_config = read_log(&dirs[0].join("wrangler.toml"));
    assert!(
        !consumer_config.contains("tail_consumers"),
        "a consumer the project lists is an observer and consumes no one:\n{consumer_config}"
    );

    let [p0, p1, i0, i1] = wrangler::ports::free_ports();
    let (ports, inspector_ports) = ([p0, p1], [i0, i1]);
    let logs_paths: Vec<_> = names
        .iter()
        .map(|n| tmp.join(format!("{n}-wrangler.log")))
        .collect();
    let facts = format!("BYNK_DEPLOY_FACTS:{{\"v\":1,\"commit\":\"{COMMIT}\"}}");
    let spawn = |i: usize| -> std::io::Result<wrangler::Wrangler> {
        let out_log = fs::File::create(&logs_paths[i])?;
        let err_log = out_log.try_clone()?;
        wrangler::Wrangler::spawn(
            wrangler::npx()
                .args(["dev"])
                .args(["--var", &facts])
                .args([
                    "--port",
                    &ports[i].to_string(),
                    "--inspector-port",
                    &inspector_ports[i].to_string(),
                ])
                .current_dir(&dirs[i])
                .stdout(Stdio::from(out_log))
                .stderr(Stdio::from(err_log)),
            &tmp.join("registry"),
        )
    };
    let spawned: Vec<_> = (0..2).map(spawn).collect();
    if spawned.iter().any(|s| s.is_err()) {
        drop(Wranglers(spawned.into_iter().flatten().collect()));
        if skip("could not launch npx for one or more workers") {
            return;
        }
        unreachable!()
    }
    let wranglers = Wranglers(spawned.into_iter().flatten().collect());
    let logs = || {
        let mut text = String::new();
        for (n, p) in names.iter().zip(&logs_paths) {
            text.push_str(&format!("--- {n} log ---\n{}\n", read_log(p)));
        }
        text.push_str(&format!(
            "--- dev registry ---\n{}",
            wrangler::registry_listing(&tmp.join("registry"))
        ));
        text
    };

    let app_port = ports[1];
    if let Err(why) = wrangler::wait_until_all_ready(
        &[(&logs_paths[0], ports[0])],
        (&logs_paths[1], app_port),
        &|| matches!(get(app_port, "/ready"), Ok((204, _))),
    ) {
        let logs = logs();
        drop(wranglers);
        let _ = fs::remove_dir_all(&tmp);
        if skip(&format!(
            "{why} (likely no network to provision {WRANGLER})\n{logs}"
        )) {
            return;
        }
        unreachable!()
    }

    // Both Workers are up, but the producer's link to its consumer is made through the dev registry
    // after the producer is `Ready` (it logs `[not connected]`, then `[connected]`), and a request
    // served before then has its event dropped, not delayed: nothing buffers it (#5478). So the
    // requests whose events are asserted on are made once wrangler reports the consumer connected.
    if let Err(why) =
        wrangler::wait_until_tail_connected(&logs_paths[1], "tail-logs", &logs_paths[0])
    {
        drop(wranglers);
        let _ = fs::remove_dir_all(&tmp);
        panic!("{why}");
    }

    // A `200` and a `500` the handlers return. (The readiness probe was the `204` route.)
    assert_eq!(
        get(app_port, "/ok").map(|(status, _)| status),
        Ok(200),
        "the producer answers its ok route with a 200"
    );
    assert_eq!(
        get(app_port, "/boom").map(|(status, _)| status),
        Ok(500),
        "the producer answers its error route with a 500"
    );
    assert_eq!(
        get(app_port, "/broken/99999999999").map(|(status, _)| status),
        Ok(500),
        "a handler that faults answers a 500"
    );

    // Delivery is asynchronous, so the consumer's own log is awaited for the line the platform
    // owes it: the `500` as outcome `ok` with status `500` (the script name is null locally, so
    // it reads `none`; production sets it).
    let want = [
        "tail event ok status 200 script none commit none path /ok",
        &format!("tail event ok status 500 script none commit {COMMIT} path /boom"),
        &format!("tail event ok status 500 script none commit {COMMIT} path /broken/99999999999"),
    ];
    let deadline = Instant::now() + Duration::from_secs(60);
    let consumer_log = loop {
        let log = read_log(&logs_paths[0]);
        if want.iter().all(|line| log.contains(line)) || Instant::now() > deadline {
            break log;
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    let all = logs();
    for line in want {
        assert!(
            consumer_log.contains(line),
            "the consumer logged {line:?}\n{all}"
        );
    }
    assert!(
        consumer_log.contains("tail batch of"),
        "the consumer logged a batch\n{all}"
    );
    // The consumer's own invocations are not traced to itself: such an item is not a `fetch`
    // event, so it would read as status 0, and every event a producer sends here has a status.
    assert!(
        !consumer_log.contains("status 0"),
        "the consumer received its own events\n{all}"
    );

    drop(wranglers);
    let _ = fs::remove_dir_all(&tmp);
}
