//! #5698: a cycle of agents that goes through a function faults as `ReentrantAgentCall` on a real
//! `workerd`.
//!
//! On Workers each agent instance is its own Durable Object, and the chain of instances a call has
//! passed through travels in the `env` the agent factories read. A function builds its agents from
//! its caller's `deps`, so it has to hand that same `env` on: one that did not would lose the chain,
//! and the cycle would wait out the busy limit and end as `AgentBusy` instead.
//!
//! The control calls the same agent through the same function, with no cycle, and answers `200`.
//!
//! Skips loudly without the toolchain; a non-empty `BYNK_REQUIRE_WORKERD` (Linux CI sets `1`) turns
//! the skip into a failure.

use bynk_driver::project::BuildTarget;
use std::fs;
use std::io::{Read, Write};
use std::process::Stdio;
use std::time::Duration;

#[path = "../require/mod.rs"]
mod require;
#[path = "../wrangler/mod.rs"]
mod wrangler;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_WORKERD";

const SOURCE: &str = r#"context cycle

agent Ping {
  key id: String

  store hits: Cell[Int] = 0

  on call hit() -> Effect[Int] {
    let _ <- hits.update((h) => h + 1)
    hits
  }

  on call around() -> Effect[Int] {
    toPong(self.id)
  }
}

agent Pong {
  key id: String

  store hits: Cell[Int] = 0

  on call around() -> Effect[Int] {
    toPing(self.id)
  }
}

fn hitPing(id: String) -> Effect[Int] given Ping {
  Ping(id).hit()
}

fn toPing(id: String) -> Effect[Int] given Ping {
  Ping(id).around()
}

fn toPong(id: String) -> Effect[Int] given Pong {
  Pong(id).around()
}

service api from http {
  on GET("/hit") () -> Effect[HttpResult[Int]] by Visitor {
    let n <- hitPing("a")
    Ok(n)
  }

  on GET("/around") () -> Effect[HttpResult[Int]] by Visitor {
    let n <- toPing("a")
    Ok(n)
  }
}
"#;

const MANIFEST: &str = r#"[project]
name = "cycle"
version = "0.1.0"

[unstable]
allow = ["bynk.given.agents"]
"#;

fn skip(reason: &str) -> bool {
    eprintln!("\n!!! FN AGENT CYCLE (WORKERD) SKIPPED !!!\n{reason}\n");
    if require::is_required(REQUIRE_ENV) {
        panic!("{REQUIRE_ENV} is set but {reason}");
    }
    true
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

#[test]
fn a_cycle_through_a_function_faults_as_reentrant() {
    for tool in ["npx", "node"] {
        if which::which(tool).is_err() && skip(&format!("`{tool}` is not on PATH")) {
            return;
        }
    }

    let tmp = std::env::temp_dir().join(format!("bynk-fn-agent-cycle-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("cycle.bynk"), SOURCE).unwrap();
    fs::write(proj.join("bynk.toml"), MANIFEST).unwrap();

    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(proj).target(BuildTarget::Workers),
    )
    .unwrap_or_else(|failure| {
        panic!(
            "compile the cycle project to workers:\n{}",
            bynk_driver::render::render_project_errors(&failure.flatten())
        )
    });
    let out = bynk_driver::strip::strip_project_to_js(out).expect("the project strips to JS");
    bynk_driver::write_output(&out, &tmp).unwrap();

    let [port, inspector] = wrangler::ports::free_ports();
    let log_path = tmp.join("wrangler.log");
    let log = fs::File::create(&log_path).unwrap();
    let errors = log.try_clone().unwrap();
    let spawned = wrangler::Wrangler::spawn(
        wrangler::npx()
            .args(["dev", "--port", &port.to_string()])
            .args(["--inspector-port", &inspector.to_string()])
            .current_dir(tmp.join("workers/cycle"))
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(errors)),
        &tmp.join("registry"),
    );
    let server = match spawned {
        Ok(server) => server,
        Err(e) => {
            skip(&format!("could not launch npx: {e}"));
            return;
        }
    };
    let read_log = || fs::read_to_string(&log_path).unwrap_or_default();

    let control = || matches!(get(port, "/hit"), Ok((200, _)));
    if let Err(why) = wrangler::wait_until_ready(&log_path, port, &control) {
        let log = read_log();
        drop(server);
        let _ = fs::remove_dir_all(&tmp);
        skip(&format!("{why}\n{log}"));
        return;
    }

    let (status, body) = get(port, "/around").expect("the route answers");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !read_log().contains("ReentrantAgentCall") && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    let log = read_log();
    // The cycle left nothing busy: the same instance still answers.
    let after = get(port, "/hit");
    drop(server);
    let _ = fs::remove_dir_all(&tmp);

    assert_eq!(status, 500, "{body}\n{log}");
    assert!(log.contains("ReentrantAgentCall"), "{log}");
    assert!(!log.contains("busy: waited"), "{log}");
    assert!(matches!(after, Ok((200, _))), "{after:?}\n{log}");
}
