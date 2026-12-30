//! #5733: an agent's timers run on time on a real `workerd`, with nothing calling the instance.
//!
//! The unit and `system` fixtures drive timers from the test clock, through a storage that stands in for
//! the Durable Object's. Here the alarm is `workerd`'s own: a one-off timer runs once, one that schedules
//! itself keeps running, and one that is cancelled never runs.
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

const SOURCE: &str = r#"context shop

agent Basket {
  key id: String

  store expired: Cell[Int] = 0
  store ticks: Cell[Int] = 0

  on call start() -> Effect[()] {
    do self.timers.expire("kept").after(1.second)
    do self.timers.expire("dropped").after(1.second)
    do self.timers.expire("dropped").cancel()
    do self.timers.tick().after(500.milliseconds)
  }

  on call summary() -> Effect[String] {
    "expired=\(expired) ticks=\(ticks)"
  }

  on timer expire(order: String) -> Effect[()] {
    let _ <- expired.update((n) => n + (if order == "kept" { 1 } else { 100 }))
  }

  on timer tick() -> Effect[()] {
    let _ <- ticks.update((n) => n + 1)
    if ticks < 3 {
      do self.timers.tick().after(500.milliseconds)
    }
  }
}

service api from http {
  on GET("/ready") () -> Effect[HttpResult[String]] by Visitor {
    Ok("ready")
  }

  on POST("/start") () -> Effect[HttpResult[()]] by Visitor {
    do Basket("b1").start()
    NoContent
  }

  on GET("/state") () -> Effect[HttpResult[String]] by Visitor {
    let s <- Basket("b1").summary()
    Ok(s)
  }
}
"#;

const MANIFEST: &str = r#"[project]
name = "timers"
version = "0.1.0"

[unstable]
allow = ["bynk.agent.timers"]
"#;

fn skip(reason: &str) -> bool {
    eprintln!("\n!!! AGENT TIMERS (WORKERD) SKIPPED !!!\n{reason}\n");
    if require::is_required(REQUIRE_ENV) {
        panic!("{REQUIRE_ENV} is set but {reason}");
    }
    true
}

/// One request, HTTP/1.1, connection-close: the status and the body.
fn send(port: u16, method: &str, path: &str) -> Result<(u16, String), String> {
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
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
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
fn timers_run_on_the_durable_objects_alarm() {
    for tool in ["npx", "node"] {
        if which::which(tool).is_err() && skip(&format!("`{tool}` is not on PATH")) {
            return;
        }
    }

    let tmp = std::env::temp_dir().join(format!("bynk-agent-timers-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("shop.bynk"), SOURCE).unwrap();
    fs::write(proj.join("bynk.toml"), MANIFEST).unwrap();

    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(proj).target(BuildTarget::Workers),
    )
    .unwrap_or_else(|failure| {
        panic!(
            "compile the timers project to workers:\n{}",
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
            .current_dir(tmp.join("workers/shop"))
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

    let control = || matches!(send(port, "GET", "/ready"), Ok((200, _)));
    if let Err(why) = wrangler::wait_until_ready(&log_path, port, &control) {
        let log = read_log();
        drop(server);
        let _ = fs::remove_dir_all(&tmp);
        skip(&format!("{why}\n{log}"));
        return;
    }

    let (status, body) = send(port, "POST", "/start").expect("the route answers");
    assert_eq!(status, 204, "{body}\n{}", read_log());
    // Nothing is sent to the instance while its timers fall due: only the alarm can wake it.
    std::thread::sleep(Duration::from_secs(4));
    let state = send(port, "GET", "/state");
    let log = read_log();
    drop(server);
    let _ = fs::remove_dir_all(&tmp);

    let (status, body) = state.expect("the route answers");
    assert_eq!(status, 200, "{body}\n{log}");
    assert!(body.contains("expired=1 ticks=3"), "{body}\n{log}");
}
