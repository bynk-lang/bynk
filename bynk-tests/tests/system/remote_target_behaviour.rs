//! #2138 (end-to-end testing track §3.5, §3.7, §3.8): `bynk test --against
//! <name>` runs the `system` suites against a deployment named under
//! `[test.targets]`.
//!
//! The "deployment" here is a **local stand-in**: a Node HTTP server that
//! serves the emitted Worker's own `fetch`, as `wrangler dev` or Cloudflare
//! would, with the secret it verifies with. Nothing reaches the network beyond
//! `127.0.0.1`. The test checks:
//!
//! - a case drives the stand-in over HTTP, signing with the secret the
//!   runner's environment holds, and the document reports
//!   `transport: "remote:local"`;
//! - a wrong secret in the environment is rejected by the deployment, so the
//!   secret really comes from the environment, not a fixed test value;
//! - a case a remote run can't honour (`advance Clock`) refuses the run, and
//!   `--skip-unsupported` skips it, naming why;
//! - a case that reads a participant's test database with `D1.peek` (#3147) is
//!   refused like the others, and skipped under `--skip-unsupported`: a
//!   deployment has no in-process database, and `D1.seed` (#3563) likewise;
//! - `--deployed` (#5700) takes answers only from the build `bynk.deploy.lock`
//!   records, past an older build that answers first, and is refused when the
//!   ledger records none;
//! - a bare URL, an unknown name, a `production = true` target and a missing
//!   secret are each refused before any request.
//!
//! Skipped when no TypeScript runner is on `PATH`, unless `BYNK_REQUIRE_TSC`
//! is set (the same contract as `behaviour_fixtures.rs`). The stand-in runs in
//! its own process group, stopped by a guard on drop.

#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

#[path = "../require/mod.rs"]
mod require;
#[path = "../support/runtime_js.rs"]
mod runtime_js;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

const SOURCE: &str = r#"context shop.api

type UserId = String where NonEmpty
actor User { auth = Bearer(secret = "AUTH_SECRET"), identity = UserId }

type Item = { sku: String }

agent Cart {
  key owner: UserId
  store items: Map[String, Item]

  on call add(sku: String) -> Effect[Item] {
    let item = Item { sku: sku }
    let _ <- items.put(sku, item)
    item
  }
  on call size() -> Effect[Int] {
    items.values.count()
  }
}

// Counts its reads: a stand-in for state a real system makes visible late.
agent Ticks {
  key id: String
  store n: Cell[Int]

  on call tick() -> Effect[Int] {
    let _ <- n.update((x) => x + 1)
    n
  }
}

// Counts its writes, so a test can see a write ran exactly once.
agent Writes {
  key id: String
  store n: Cell[Int]

  on call bump() -> Effect[Int] {
    let _ <- n.update((x) => x + 1)
    n
  }
  on call count() -> Effect[Int] {
    n
  }
}

service api from http {
  on GET("/ticks") () -> Effect[HttpResult[Int]] by Visitor {
    let n <- Ticks("t").tick()
    Ok(n)
  }
  on GET("/slow") () -> Effect[HttpResult[Int]] by Visitor {
    let n <- Ticks("slow").tick()
    Ok(n)
  }
  on POST("/writes") (body: Int) -> Effect[HttpResult[Int]] by Visitor {
    let n <- Writes("w").bump()
    Created(n)
  }
  on GET("/writes") () -> Effect[HttpResult[Int]] by Visitor {
    let n <- Writes("w").count()
    Ok(n)
  }
  on POST("/cart") (body: Item) -> Effect[HttpResult[Item]] by u: User {
    let item <- Cart(u.identity).add(body.sku)
    Created(item)
  }
  on GET("/cart/size") () -> Effect[HttpResult[Int]] by u: User {
    let n <- Cart(u.identity).size()
    Ok(n)
  }
  on POST("/returns") (body: Item) -> Effect[HttpResult[Item]] by Visitor {
    SeeOther("/returns")
  }
  on GET("/returns") () -> Effect[HttpResult[String]] by Visitor {
    Ok("the returns page")
  }
}
"#;

const SUITE: &str = r#"suite shop.api as system {
  case "a created item is counted over the wire" {
    let item <- api.POST("/cart", Item { sku: "w" }) by User("alice")
    expect item is Created(_)
    let n <- api.GET("/cart/size") by User("alice")
    expect n is Ok(1)
  }
}
"#;

/// #5267: a route that answers `303` is reported as `SeeOther(_)`, as an in-process run reports it;
/// the deployment's page at the redirect's target is not what the case sees.
const REDIRECTS: &str = r#"suite shop.api as system {
  case "a form post is answered with its redirect" {
    let r <- api.POST("/returns", Item { sku: "w" }) by Visitor
    expect r is SeeOther(_)
    expect r is SeeOther("/returns")
  }
  case "the redirect's target is a route of its own" {
    let page <- api.GET("/returns") by Visitor
    expect page is Ok("the returns page")
  }
}
"#;

/// `run.id` is `"local"` in process and a fresh value for a remote run.
const RUN_ID: &str = r#"suite shop.api as system {
  case "the remote run has its own id" {
    expect run.id != "local"
  }
  case "an exported BYNK_TEST_RUN_ID is not reused" {
    expect run.id != "stale"
  }
}
"#;

/// In process, `run.id` stays `"local"` even with `BYNK_TEST_RUN_ID` set,
/// at `unit` and at `system`: only a remote build reads the variable.
const RUN_ID_LOCAL: &str = r#"suite shop.api {
  case "an in-process case's run id is local" {
    expect run.id == "local"
  }
}

suite shop.api as system {
  case "an in-process case's run id is local" {
    expect run.id == "local"
  }
}
"#;

/// The third read of `/ticks` answers `3`: a case that holds only after its
/// read is replayed, as `--settle` does.
const SETTLES: &str = r#"suite shop.api as system {
  case "a read holds once it is replayed" {
    let n <- api.GET("/ticks") by Visitor
    expect n is Ok(3)
  }
}
"#;

/// The safety half of `--settle`: a write before a retried read runs once.
/// The `POST` sits inside an `if`, so only a fail-closed classification keeps
/// it out of the replayed segment. The next case counts the writes; the last
/// has a `let … else` after a segment, which must see the segment's bindings.
const WRITES_ONCE: &str = r#"suite shop.api as system {
  case "a write before a retried read runs once" {
    let w <- if true { api.POST("/writes", 1) } else { api.GET("/writes") } by Visitor
    let n <- api.GET("/slow") by Visitor
    expect n is Ok(3)
  }
  case "the write ran exactly once" {
    let c <- api.GET("/writes") by Visitor
    expect c is Ok(1)
  }
  case "a let-else after a segment sees its bindings" {
    let c <- api.GET("/writes") by Visitor
    let q = 1
    expect c is Ok(_)
    let Ok(k) = c else { expect false }
    expect k == q
  }
}
"#;

const ADVANCES: &str = r#"suite shop.api as system {
  case "the clock moves between calls" {
    advance Clock by 16.minutes
    let n <- api.GET("/cart/size") by User("carol")
    expect n is Ok(0)
  }
}
"#;

/// Serves the emitted Worker's `fetch` on an ephemeral `127.0.0.1` port,
/// printing the port on stdout once it listens.
const STAND_IN: &str = r#"import http from "node:http";
const [out, secret] = process.argv.slice(2);
const worker = (await import(`${out}/workers/shop-api/index.js`)).default;
const handlers = await import(`${out}/workers/shop-api/handlers.js`);
const runtime = await import(`${out}/__bynk_runtime/testing/bindings.js`);
const env = { AUTH_SECRET: secret };
env.CART = runtime.__makeIntegrationDoNamespace(handlers.Cart, env);
env.TICKS = runtime.__makeIntegrationDoNamespace(handlers.Ticks, env);
env.WRITES = runtime.__makeIntegrationDoNamespace(handlers.Writes, env);
// #5700: the first requests that name a build reach an older one, as just after a deploy.
let stale = 3;
const from = (build) => ({ ...env, BYNK_DEPLOY_FACTS: JSON.stringify({ v: 1, build }) });
const server = http.createServer(async (req, res) => {
  const chunks = [];
  for await (const c of req) chunks.push(c);
  const body = chunks.length ? Buffer.concat(chunks) : undefined;
  const request = new Request(`http://127.0.0.1${req.url}`, { method: req.method, headers: req.headers, body });
  const older = request.headers.has("x-bynk-build") && stale-- > 0;
  const response = await worker.fetch(request, from(older ? "older" : "current"));
  res.writeHead(response.status, Object.fromEntries(response.headers));
  res.end(Buffer.from(await response.arrayBuffer()));
});
server.listen(0, "127.0.0.1", () => console.log(server.address().port));
"#;

fn tool_exists(name: &str) -> bool {
    which::which(name).is_ok()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bynk-remote-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn project(dir: &Path, suites: &[&str], manifest: &str) -> PathBuf {
    let proj = dir.join("proj");
    // A fresh `tests/`: an earlier step's extra suite files don't linger.
    let _ = fs::remove_dir_all(proj.join("tests"));
    fs::create_dir_all(proj.join("src/shop")).unwrap();
    fs::create_dir_all(proj.join("tests")).unwrap();
    fs::write(proj.join("src/shop/api.bynk"), SOURCE).unwrap();
    for (i, suite) in suites.iter().enumerate() {
        fs::write(proj.join(format!("tests/s{i}.bynk")), suite).unwrap();
    }
    fs::write(
        proj.join("bynk.toml"),
        format!(
            "[project]\nname = \"remote\"\n\n[paths]\ninclude = [\"src\", \"tests\"]\n\n{manifest}"
        ),
    )
    .unwrap();
    proj
}

/// Stops the stand-in's process group on drop.
struct StandIn(Child);

impl Drop for StandIn {
    fn drop(&mut self) {
        // The stand-in leads its own process group (`process_group(0)`), so
        // `-<pid>` names exactly that group and nothing else on the machine.
        let group = Command::new("kill")
            .args(["-s", "KILL", "--"])
            .arg(format!("-{}", self.0.id()))
            .status();
        if !group.is_ok_and(|s| s.success()) {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

fn start_stand_in(dir: &Path, out_js: &Path, secret: &str) -> (StandIn, u16) {
    // The doubles are imported by a test build only, not by this production compile.
    runtime_js::stage_test_doubles(out_js);
    let script = dir.join("stand-in.mjs");
    fs::write(&script, STAND_IN).unwrap();
    let mut cmd = Command::new("node");
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd
        .arg(&script)
        .arg(out_js)
        .arg(secret)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn the stand-in");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .expect("the stand-in prints its port");
    let port = line.trim().parse().expect("a port");
    (StandIn(child), port)
}

fn bynk_test(
    proj: &Path,
    out: &Path,
    extra: &[&str],
    env: &[(&str, &str)],
) -> (bool, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"));
    cmd.arg("test")
        .arg(proj)
        .arg("--output")
        .arg(out)
        .arg("--format")
        .arg("json");
    cmd.args(extra);
    cmd.env_remove("AUTH_SECRET");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let o = cmd.output().expect("run bynk test");
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn json(stdout: &str, stderr: &str) -> serde_json::Value {
    serde_json::from_str(stdout).unwrap_or_else(|e| {
        panic!("not a JSON document ({e})\nstdout:\n{stdout}\nstderr:\n{stderr}")
    })
}

fn runner_available() -> bool {
    if tool_exists("node") && (tool_exists("tsc") || tool_exists("npx") || tool_exists("tsx")) {
        return true;
    }
    if require::is_required(REQUIRE_ENV) {
        panic!("no TypeScript runner on PATH, but {REQUIRE_ENV} is set");
    }
    eprintln!("skipping: no TypeScript runner on PATH");
    false
}

#[test]
fn system_suites_run_against_a_named_target() {
    if !runner_available() {
        return;
    }
    let dir = scratch("run");
    let target = |port: u16| {
        format!(
            "[test.targets.local]\nurl.shop-api = \"http://127.0.0.1:{port}\"\nsecrets = [\"AUTH_SECRET\"]\n"
        )
    };
    // An in-process run first: it writes the compiled Worker the stand-in
    // serves (`out/out-js/workers/shop-api`).
    let proj = project(&dir, &[SUITE, RUN_ID_LOCAL], "");
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("build/out"),
        &[],
        &[("BYNK_TEST_RUN_ID", "leaked")],
    );
    assert!(ok, "the in-process run passes\n{stdout}\n{stderr}");
    assert_eq!(json(&stdout, &stderr)["passed"], 3, "{stdout}");
    let (_stand_in, port) = start_stand_in(&dir, &dir.join("build/out/out-js"), "deployed-secret");
    let proj = project(&dir, &[SUITE, RUN_ID], &target(port));

    // Against the stand-in, signing with the secret from the environment.
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("remote/out"),
        &["--against", "local"],
        // #2175: a stale id in the environment is overwritten, not reused.
        &[
            ("AUTH_SECRET", "deployed-secret"),
            ("BYNK_TEST_RUN_ID", "stale"),
        ],
    );
    let doc = json(&stdout, &stderr);
    assert!(ok, "the remote run passes\n{stdout}\n{stderr}");
    assert_eq!(doc["passed"], 3, "{doc}");
    assert_eq!(doc["transport"], "remote:local", "{doc}");
    assert!(
        stderr.contains("against target `local`")
            && stderr.contains(&format!("http://127.0.0.1:{port}")),
        "the target is printed before the run: {stderr}"
    );

    // #5700: `--deployed` sends each request until the recorded build answers it: the stand-in's
    // first three answers to such a request come from an older one, which refuses.
    let lock = |build: &str| {
        fs::write(
            proj.join("bynk.deploy.lock"),
            format!(
                "version = 1\n\n[environments.staging.workers.shop-api]\ndeployed = true\nbuild = \"{build}\"\n"
            ),
        )
        .unwrap();
    };
    lock("current");
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("deployed/out"),
        &["--against", "local", "--deployed", "staging"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    let doc = json(&stdout, &stderr);
    assert!(ok, "the deployed run passes\n{stdout}\n{stderr}");
    assert_eq!(doc["passed"], 3, "{doc}");
    assert!(stderr.contains("build current"), "{stderr}");

    // An environment the ledger does not know is refused, as is a Worker with no recorded build.
    for (args, needle) in [
        ("preview", "records no deploy to `preview`"),
        ("staging", "records no build for `shop-api` in `staging`"),
    ] {
        fs::write(
            proj.join("bynk.deploy.lock"),
            "version = 1\n\n[environments.staging.workers.shop-api]\ndeployed = true\n",
        )
        .unwrap();
        let (ok, stdout, stderr) = bynk_test(
            &proj,
            &dir.join("undeployed/out"),
            &["--against", "local", "--deployed", args],
            &[("AUTH_SECRET", "deployed-secret")],
        );
        assert!(!ok);
        let message = json(&stdout, &stderr)["error"]["message"].to_string();
        assert!(message.contains(needle), "{message}");
    }

    // `--settle`: a failing `expect` is retried, replaying the read before
    // it, until it holds; the document counts the retries.
    let settling = project(&dir, &[SETTLES], &target(port));
    let (ok, stdout, stderr) = bynk_test(
        &settling,
        &dir.join("settle/out"),
        &["--against", "local", "--settle", "5s"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    let doc = json(&stdout, &stderr);
    assert!(
        ok,
        "the case holds once its read is replayed\n{doc:#}\n{stderr}"
    );
    assert_eq!(doc["suites"][0]["cases"][0]["retries"], 2, "{doc:#}");
    // With `--settle 0` nothing is retried: the fourth read is not `3`.
    let (ok, stdout, stderr) = bynk_test(
        &settling,
        &dir.join("nosettle/out"),
        &["--against", "local", "--settle", "0"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    let doc = json(&stdout, &stderr);
    assert!(!ok, "without settling the case fails\n{doc:#}");
    assert!(
        doc["suites"][0]["cases"][0].get("retries").is_none(),
        "{doc:#}"
    );

    // ...and an unsafe address before the read is never replayed: the read
    // is retried twice, the write runs once.
    let writes = project(&dir, &[WRITES_ONCE], &target(port));
    let (ok, stdout, stderr) = bynk_test(
        &writes,
        &dir.join("writes/out"),
        &["--against", "local", "--settle", "5s"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    let doc = json(&stdout, &stderr);
    assert!(ok, "the write ran once\n{doc:#}\n{stderr}");
    assert_eq!(doc["passed"], 3, "{doc:#}");
    assert_eq!(doc["suites"][0]["cases"][0]["retries"], 2, "{doc:#}");

    // #5267: a `303` is the answer the case asserts on: it is not followed to the page it names.
    let redirects = project(&dir, &[REDIRECTS], &target(port));
    let (ok, stdout, stderr) = bynk_test(
        &redirects,
        &dir.join("redirects/out"),
        &["--against", "local"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    let doc = json(&stdout, &stderr);
    assert!(
        ok,
        "the redirect is reported, not followed\n{doc:#}\n{stderr}"
    );
    assert_eq!(doc["passed"], 2, "{doc:#}");

    // A different secret in the environment: the deployment rejects the
    // credential, so the runner really signs with the environment's value.
    // (`project` rewrites the one project directory, so restore its suite.)
    let proj = project(&dir, &[SUITE], &target(port));
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("wrong/out"),
        &["--against", "local"],
        &[("AUTH_SECRET", "not-the-deployed-secret")],
    );
    let doc = json(&stdout, &stderr);
    assert!(!ok, "a wrong secret fails the run");
    assert_eq!(doc["failed"], 1, "{doc}");

    // A case a remote run can't honour refuses the run before any request...
    let proj = project(&dir, &[SUITE, ADVANCES], &target(port));
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("refused/out"),
        &["--against", "local"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    assert!(!ok);
    let doc = json(&stdout, &stderr);
    assert_eq!(doc["error"]["kind"], "compile", "{doc}");
    assert!(
        doc["error"]["diagnostics"]
            .to_string()
            .contains("bynk.test.remote_unsupported_advance"),
        "{doc}"
    );

    // ...and `--skip-unsupported` skips it, saying why.
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("skipped/out"),
        &["--against", "local", "--skip-unsupported"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    let doc = json(&stdout, &stderr);
    assert!(ok, "the supported case still passes\n{stdout}\n{stderr}");
    assert_eq!(doc["skipped"], 1, "{doc}");
    let cases = doc["suites"].to_string();
    assert!(
        cases.contains("\"skipped\"") && cases.contains("moves the harness clock"),
        "{doc}"
    );
    // The skipped case is reported in the suite the passing one ran in.
    let suites = doc["suites"].as_array().expect("suites");
    assert_eq!(suites.len(), 1, "one suite: {doc}");
    let outcomes: Vec<&str> = suites[0]["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .map(|c| c["outcome"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(outcomes, ["pass", "skipped"], "{doc}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unsafe_targets_are_refused_before_any_request() {
    // No runner is needed: each refusal happens before the build. (`--against dev`
    // was refused here when this drove `bynk`, which cannot start `bynk dev`; `bynk`
    // starts it, and `bynk/tests/test_against_dev.rs` covers that.)
    let dir = scratch("refuse");
    let manifest = "[test.targets.prod]\nurl.shop-api = \"http://127.0.0.1:9\"\nproduction = true\n\n[test.targets.preview]\nurl.shop-api = \"http://127.0.0.1:9\"\nsecrets = [\"AUTH_SECRET\"]\n";
    let proj = project(&dir, &[SUITE], manifest);
    for (args, needle) in [
        (
            vec!["--against", "https://shop.example.workers.dev"],
            "names a URL",
        ),
        (
            vec!["--against", "staging"],
            "the targets are `preview`, `prod`",
        ),
        (vec!["--against", "prod"], "marked `production = true`"),
        (
            vec!["--against", "preview"],
            "needs the secret `AUTH_SECRET`",
        ),
    ] {
        let (ok, stdout, stderr) = bynk_test(&proj, &dir.join("out"), &args, &[]);
        assert!(!ok, "{args:?} is refused");
        let doc = json(&stdout, &stderr);
        let message = doc["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains(needle), "{args:?}: {message}");
        assert!(!dir.join("out").exists(), "{args:?}: nothing is built");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// #3147: `D1.peek` reads the participant's in-process test database, which a
/// deployment has none of, so a case that uses it is refused against a target
/// (`bynk.test.remote_unsupported_peek`), like the other cases a real runtime
/// can't honour, and skipped with its reason under `--skip-unsupported`, while
/// the rest of the suite runs.
#[test]
fn a_case_that_peeks_is_refused_or_skipped_against_a_target() {
    if !runner_available() {
        return;
    }
    let dir = scratch("peek");
    let source = SOURCE.replacen(
        "context shop.api\n",
        "context shop.api\n\nconsumes bynk.cloudflare { D1 }\n\ncapability Notes = D1\n",
        1,
    );
    let suite = r#"suite shop.api as system {
  case "a created item is counted over the wire" {
    let item <- api.POST("/cart", Item { sku: "w" }) by User("alice")
    expect item is Created(_)
    let n <- api.GET("/cart/size") by User("alice")
    expect n is Ok(1)
  }
  case "the database is read" {
    let db = D1.peek(shop.api.Notes)
    let rows <- db.all("SELECT 1", [])
    expect rows is Ok(_)
  }
}
"#;
    let target = |port: u16| {
        format!(
            "[test.targets.local]\nurl.shop-api = \"http://127.0.0.1:{port}\"\nsecrets = [\"AUTH_SECRET\"]\n"
        )
    };
    // In process first, which writes the Worker the stand-in serves: both
    // cases pass, the peeking one reading the real test database.
    let proj = project(&dir, &[suite], "");
    fs::write(proj.join("src/shop/api.bynk"), &source).unwrap();
    let (ok, stdout, stderr) = bynk_test(&proj, &dir.join("build/out"), &[], &[]);
    assert!(ok, "the in-process run passes\n{stdout}\n{stderr}");
    assert_eq!(json(&stdout, &stderr)["passed"], 2, "{stdout}");

    let (_stand_in, port) = start_stand_in(&dir, &dir.join("build/out/out-js"), "deployed-secret");
    let proj = project(&dir, &[suite], &target(port));
    fs::write(proj.join("src/shop/api.bynk"), &source).unwrap();
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("refused/out"),
        &["--against", "local"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    assert!(!ok, "the peeking case refuses the run");
    assert!(
        json(&stdout, &stderr)["error"]["diagnostics"]
            .to_string()
            .contains("bynk.test.remote_unsupported_peek"),
        "{stdout}"
    );
    // ...and `--skip-unsupported` skips it, saying why.
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("remote/out"),
        &["--against", "local", "--skip-unsupported"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    let doc = json(&stdout, &stderr);
    assert!(
        ok,
        "the other case passes, and none fails\n{stdout}\n{stderr}"
    );
    assert_eq!(doc["passed"], 1, "{doc}");
    assert_eq!(doc["failed"], 0, "{doc}");
    assert_eq!(doc["skipped"], 1, "{doc}");
    let cases = doc["suites"].to_string();
    assert!(
        cases.contains("\"skipped\"")
            && cases.contains("reads a participant's database with `D1.peek`"),
        "{doc}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// #5271: a case that signs in to a route an `Oidc` actor guards cannot run against a target: the
/// driver mints the token and answers the Worker's JWKS fetch in process, and a real target fetches its
/// own. It is refused before the run (`bynk.test.remote_unsupported_oidc`, naming the target), not run
/// to fail with a runtime error, and skipped, saying why, under `--skip-unsupported`.
#[test]
fn a_case_that_signs_in_through_oidc_is_refused_or_skipped_against_a_target() {
    if !runner_available() {
        return;
    }
    let dir = scratch("oidc");
    let source = SOURCE
        .replacen(
            "type Item = { sku: String }\n",
            "type Item = { sku: String }\n\ntype StaffId = String where NonEmpty\nactor Staff {\n  auth = Oidc(issuer = \"https://issuer.example.com\", audience = \"bynk-registry\", jwks = \"https://issuer.example.com/.well-known/jwks.json\"),\n  identity = StaffId\n}\n",
            1,
        )
        .replacen(
            "service api from http {\n",
            "service api from http {\n  on GET(\"/staff\") () -> Effect[HttpResult[String]] by s: Staff {\n    Ok(\"\\(s.identity)\")\n  }\n",
            1,
        );
    let suite = r#"suite shop.api as system {
  case "a created item is counted over the wire" {
    let item <- api.POST("/cart", Item { sku: "w" }) by User("alice")
    expect item is Created(_)
    let n <- api.GET("/cart/size") by User("alice")
    expect n is Ok(1)
  }
  case "staff sign in with the identity provider" {
    let r <- api.GET("/staff") by Staff("sam")
    expect r is Ok("sam")
  }
}
"#;
    let target = |port: u16| {
        format!(
            "[test.targets.local]\nurl.shop-api = \"http://127.0.0.1:{port}\"\nsecrets = [\"AUTH_SECRET\"]\n"
        )
    };
    // In process first, which writes the Worker the stand-in serves: both cases pass, the `Oidc` one
    // against the in-process issuer.
    let proj = project(&dir, &[suite], "");
    fs::write(proj.join("src/shop/api.bynk"), &source).unwrap();
    let (ok, stdout, stderr) = bynk_test(&proj, &dir.join("build/out"), &[], &[]);
    assert!(ok, "the in-process run passes\n{stdout}\n{stderr}");
    assert_eq!(json(&stdout, &stderr)["passed"], 2, "{stdout}");

    let (_stand_in, port) = start_stand_in(&dir, &dir.join("build/out/out-js"), "deployed-secret");
    let proj = project(&dir, &[suite], &target(port));
    fs::write(proj.join("src/shop/api.bynk"), &source).unwrap();
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("refused/out"),
        &["--against", "local"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    assert!(!ok, "the `Oidc` case refuses the run");
    let diagnostics = json(&stdout, &stderr)["error"]["diagnostics"].to_string();
    assert!(
        diagnostics.contains("bynk.test.remote_unsupported_oidc")
            && diagnostics.contains("the target `local`")
            && !diagnostics.contains("in-process"),
        "{stdout}"
    );
    // ...and `--skip-unsupported` skips it, saying why, and the other case runs.
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("remote/out"),
        &["--against", "local", "--skip-unsupported"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    let doc = json(&stdout, &stderr);
    assert!(
        ok,
        "the other case passes, and none fails\n{stdout}\n{stderr}"
    );
    assert_eq!(doc["passed"], 1, "{doc}");
    assert_eq!(doc["failed"], 0, "{doc}");
    assert_eq!(doc["skipped"], 1, "{doc}");
    let cases = doc["suites"].to_string();
    assert!(
        cases.contains("\"skipped\"") && cases.contains("which the `Oidc` actor `Staff` guards"),
        "{doc}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// #3563: `D1.seed` writes the participant's in-process test database, which a
/// deployment has none of (and seeding a deployed D1 would write real data), so a
/// case that uses it is refused against a target
/// (`bynk.test.remote_unsupported_seed`), like the other cases a real runtime
/// can't honour, and skipped with its reason under `--skip-unsupported`, while
/// the rest of the suite runs.
#[test]
fn a_case_that_seeds_is_refused_or_skipped_against_a_target() {
    if !runner_available() {
        return;
    }
    let dir = scratch("seed");
    let source = SOURCE.replacen(
        "context shop.api\n",
        "context shop.api\n\nconsumes bynk.cloudflare { D1 }\n\ncapability Notes = D1\n",
        1,
    );
    let suite = r#"suite shop.api as system {
  case "a created item is counted over the wire" {
    let item <- api.POST("/cart", Item { sku: "w" }) by User("alice")
    expect item is Created(_)
    let n <- api.GET("/cart/size") by User("alice")
    expect n is Ok(1)
  }
  case "the database is seeded" {
    let db = D1.seed(shop.api.Notes)
    let r <- db.run("INSERT INTO notes (id) VALUES (?1)", [Text("a")])
    expect true
  }
}
"#;
    let target = |port: u16| {
        format!(
            "[test.targets.local]\nurl.shop-api = \"http://127.0.0.1:{port}\"\nsecrets = [\"AUTH_SECRET\"]\n"
        )
    };
    // In process first, which writes the Worker the stand-in serves: both
    // cases pass, the seeding one writing the real test database.
    let proj = project(&dir, &[suite], "");
    fs::write(proj.join("src/shop/api.bynk"), &source).unwrap();
    let (ok, stdout, stderr) = bynk_test(&proj, &dir.join("build/out"), &[], &[]);
    assert!(ok, "the in-process run passes\n{stdout}\n{stderr}");
    assert_eq!(json(&stdout, &stderr)["passed"], 2, "{stdout}");

    let (_stand_in, port) = start_stand_in(&dir, &dir.join("build/out/out-js"), "deployed-secret");
    let proj = project(&dir, &[suite], &target(port));
    fs::write(proj.join("src/shop/api.bynk"), &source).unwrap();
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("refused/out"),
        &["--against", "local"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    assert!(!ok, "the seeding case refuses the run");
    assert!(
        json(&stdout, &stderr)["error"]["diagnostics"]
            .to_string()
            .contains("bynk.test.remote_unsupported_seed"),
        "{stdout}"
    );
    // ...and `--skip-unsupported` skips it, saying why.
    let (ok, stdout, stderr) = bynk_test(
        &proj,
        &dir.join("remote/out"),
        &["--against", "local", "--skip-unsupported"],
        &[("AUTH_SECRET", "deployed-secret")],
    );
    let doc = json(&stdout, &stderr);
    assert!(
        ok,
        "the other case passes, and none fails\n{stdout}\n{stderr}"
    );
    assert_eq!(doc["passed"], 1, "{doc}");
    assert_eq!(doc["failed"], 0, "{doc}");
    assert_eq!(doc["skipped"], 1, "{doc}");
    let cases = doc["suites"].to_string();
    assert!(
        cases.contains("\"skipped\"")
            && cases.contains("seeds a participant's database with `D1.seed`"),
        "{doc}"
    );
    let _ = fs::remove_dir_all(&dir);
}
