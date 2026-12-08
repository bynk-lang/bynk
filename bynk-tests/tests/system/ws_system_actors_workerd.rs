//! #5189 — a `from websocket` upgrade, presented as a browser or the generated client presents it, end to
//! end on a real `workerd`, with raw upgrade requests and no test-language involvement.
//!
//! A `system` case presents a `SignedCookie` or `Oidc` actor with the handshake the Worker expects
//! (`system_ws.rs`), and the in-process cases in `positive/5189_ws_system_*` check the verdicts. A case
//! cannot name a header, though, so what only a real network handshake shows is checked here:
//!
//! * `SignedCookie`: log in over HTTP (the #3430 loop) and open the socket with that cookie and a listed
//!   `Origin`, as a browser does: `101` and the welcome frame. The same cookie from an `Origin` the service
//!   does not list, or with none, is `403` before the cookie is read; a listed `Origin` with no cookie, or a
//!   tampered one, is `401`.
//! * `Oidc`: a token signed by a key a local JWKS endpoint publishes, offered as `["bynk.oidc", token]`, is
//!   `101` and the welcome frame, with `bynk.oidc` selected; no offer, a token signed by another key, and an
//!   expired one are `401`, and an offer after another marker is `400`.
//!
//! * a refinement of a `Bearer` actor: a token carrying the claim its predicate reads is `101`; a valid token
//!   without it is `403`, and no offer, another secret's token and an expired one are `401`.
//! * an actor sum (`Staff | Visitor`): a `Staff` token is admitted as that member, and no offer, or a token the
//!   `Staff` seam refuses, is admitted as the anonymous `Visitor`, the members resolving first-wins.
//! * the close handshake (#5201): a client's close frame is answered with a close frame whether or not `on close`
//!   drops the held connection, so a close after the client's is the handshake's completion, never the server
//!   closing of its own accord.
//!
//! Same toolchain-skip and `BYNK_REQUIRE_WORKERD` gate as the other workerd tests; teardown goes through
//! [`wrangler::Wrangler`].

use bynk_driver::project::BuildTarget;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

#[path = "../require/mod.rs"]
mod require;
#[path = "../wrangler/mod.rs"]
mod wrangler;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_WORKERD";
const WRANGLER: &str = wrangler::SPEC;

/// The origin the cookie service lists in `cors`, and one it does not.
const LISTED_ORIGIN: &str = "https://desk.example.com";
const OTHER_ORIGIN: &str = "https://evil.example";

const COOKIE_SOURCE: &str = r#"context shop.desk

consumes bynk { Cookie, Clock }

type StaffId = String where NonEmpty && MaxLength(64)

type Login = { user: String }

type Frame = { text: String }

actor Staff { auth = SignedCookie(secret = "SESSION_KEY", ttl = 12.hours), identity = StaffId }

service api from http {
  on POST("/login") (body: Login) -> Effect[HttpResult[String]] by v: Visitor given Clock {
    let Ok(id) = StaffId.of(body.user) else {
      BadRequest("bad user")
    }
    let c <- Staff.issue(id)
    Created("welcome").withCookie(c)
  }

  on GET("/ready") () -> Effect[HttpResult[String]] by v: Visitor {
    Ok("up")
  }
}

service live from websocket(in: Frame, out: Frame) {
  cors { origins: ["https://desk.example.com"], credentials: true }

  on open() -> Effect[()] by who: Staff {
    let _ <- connection.send(Frame { text: "welcome \(who.identity)" })
    let _ <- Desk("main").keep(who.identity, connection)
  }

  on close() -> Effect[()] by who: Staff {
    let _ <- Desk("main").drop(who.identity)
  }
}

agent Desk {
  key id: String
  store held: Map[StaffId, Connection[Frame]]

  on call keep(s: StaffId, conn: Connection[Frame]) -> Effect[()] {
    let _ <- held.put(s, conn)
    ()
  }

  on call drop(s: StaffId) -> Effect[()] {
    let _ <- held.remove(s)
    ()
  }
}
"#;

const OIDC_SOURCE: &str = r#"context shop.audit

type StaffId = String where NonEmpty && MaxLength(64)

type Frame = { text: String }

actor Auditor {
  auth = Oidc(issuer = "https://id.example", audience = "audit", jwks = "https://id.example/jwks", trustFrom = "ID_TRUST"),
  identity = StaffId
}

service live from websocket(in: Frame, out: Frame) {
  on open() -> Effect[()] by who: Auditor {
    let _ <- connection.send(Frame { text: "welcome \(who.identity)" })
    let _ <- Desk("main").keep(who.identity, connection)
  }

  on close() -> Effect[()] by who: Auditor {
    let _ <- Desk("main").drop(who.identity)
  }
}

agent Desk {
  key id: String
  store held: Map[StaffId, Connection[Frame]]

  on call keep(s: StaffId, conn: Connection[Frame]) -> Effect[()] {
    let _ <- held.put(s, conn)
    ()
  }

  on call drop(s: StaffId) -> Effect[()] {
    let _ <- held.remove(s)
    ()
  }
}
"#;

/// Mints, under Node, an ES256 key pair and the tokens the Oidc test presents, printed as one JSON object:
/// the public `jwk` the JWKS endpoint publishes, a `valid` token for `ada`, one signed by `other` key, and
/// an `expired` one. The claims match `ID_TRUST`.
const MINT_JS: &str = r#"
const { generateKeyPairSync, createSign } = require("node:crypto");
const [issuer, audience] = process.argv.slice(-2);
const b64 = (b) => Buffer.from(b).toString("base64url");
const pair = () => generateKeyPairSync("ec", { namedCurve: "P-256" });
const good = pair(), other = pair();
const kid = "ws-test";
const token = (key, exp) => {
  const head = b64(JSON.stringify({ alg: "ES256", typ: "JWT", kid }));
  const now = Math.floor(Date.now() / 1000);
  const body = b64(JSON.stringify({ sub: "ada", iss: issuer, aud: audience, iat: now, exp: now + exp }));
  const sig = createSign("SHA256").update(`${head}.${body}`).sign({ key: key.privateKey, dsaEncoding: "ieee-p1363" });
  return `${head}.${body}.${b64(sig)}`;
};
const jwk = { ...good.publicKey.export({ format: "jwk" }), kid, alg: "ES256", use: "sig" };
console.log(JSON.stringify({ jwk, valid: token(good, 3600), other: token(other, 3600), expired: token(good, -3600) }));
"#;

const REFINEMENT_SOURCE: &str = r#"context shop.managers

type StaffId = String where NonEmpty && MaxLength(64)

type Frame = { text: String }

actor Staff { auth = Bearer(secret = "DESK_SECRET"), identity = StaffId }
actor Manager = Staff where claims.getBool("manager") == Some(true)

service live from websocket(in: Frame, out: Frame) {
  on open() -> Effect[()] by who: Manager {
    let _ <- connection.send(Frame { text: "welcome manager \(who.identity)" })
    let _ <- Desk("main").keep(who.identity, connection)
  }

  on close() -> Effect[()] by who: Manager {
    let _ <- Desk("main").drop(who.identity)
  }
}

agent Desk {
  key id: String
  store held: Map[StaffId, Connection[Frame]]

  on call keep(s: StaffId, conn: Connection[Frame]) -> Effect[()] {
    let _ <- held.put(s, conn)
    ()
  }

  on call drop(s: StaffId) -> Effect[()] {
    let _ <- held.remove(s)
    ()
  }
}
"#;

const SUM_SOURCE: &str = r#"context shop.crew

type StaffId = String where NonEmpty && MaxLength(64)

type Frame = { text: String }

actor Staff { auth = Bearer(secret = "STAFF_SECRET"), identity = StaffId }

service live from websocket(in: Frame, out: Frame) {
  on open() -> Effect[()] by who: Staff | Visitor {
    let name = match who {
      Staff(s) => "staff \(s)",
      Visitor => "a guest",
    }
    let _ <- connection.send(Frame { text: "welcome \(name)" })
    let _ <- Desk("main").keep(name, connection)
  }

  on close() -> Effect[()] by who: Staff | Visitor {
    let name = match who {
      Staff(s) => "staff \(s)",
      Visitor => "a guest",
    }
    let _ <- Desk("main").drop(name)
  }
}

agent Desk {
  key id: String
  store held: Map[String, Connection[Frame]]

  on call keep(n: String, conn: Connection[Frame]) -> Effect[()] {
    let _ <- held.put(n, conn)
    ()
  }

  on call drop(n: String) -> Effect[()] {
    let _ <- held.remove(n)
    ()
  }
}
"#;

/// Prints, under Node, an HS256 token signed with the secret and carrying the claims (a JSON object) the two last
/// arguments give.
const HS256_JS: &str = r#"
const { createHmac } = require("node:crypto");
const [secret, claims] = process.argv.slice(-2);
const b64 = (b) => Buffer.from(b).toString("base64url");
const head = b64(JSON.stringify({ alg: "HS256", typ: "JWT" }));
const body = b64(claims);
process.stdout.write(`${head}.${body}.${createHmac("sha256", secret).update(`${head}.${body}`).digest("base64url")}`);
"#;

/// What one HTTP request got back.
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A response's head, and the bytes after its blank line.
struct Head<'a> {
    status: u16,
    headers: Vec<(String, String)>,
    rest: &'a [u8],
}

/// Split a response head off `raw`.
fn parse_head(raw: &[u8]) -> Result<Head<'_>, String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| format!("no header end in {} bytes", raw.len()))?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("no status in {head:?}"))?;
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Ok(Head {
        status,
        headers,
        rest: &raw[split + 4..],
    })
}

fn connect(port: u16) -> Result<TcpStream, String> {
    let addr = format!("127.0.0.1:{port}");
    let stream = TcpStream::connect_timeout(
        &addr.parse().map_err(|e| format!("{e}"))?,
        Duration::from_secs(2),
    )
    .map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .map_err(|e| e.to_string())?;
    Ok(stream)
}

/// One plain request (a `Connection: close` HTTP/1.1 exchange), as a browser's own page sends it. A `204`
/// or an empty body is read to the close.
fn request(port: u16, method: &str, path: &str, body: Option<&str>) -> Result<Reply, String> {
    let mut stream = connect(port)?;
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nSec-Fetch-Site: same-origin\r\n"
    );
    match body {
        Some(b) => req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}",
            b.len()
        )),
        None => req.push_str("\r\n"),
    }
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let head = parse_head(&raw)?;
    Ok(Reply {
        status: head.status,
        headers: head.headers,
    })
}

/// What a WebSocket upgrade got back: the status, the `Sec-WebSocket-Protocol` the Worker selected, and, for a
/// `101`, the text of the first frame the server sent.
struct Upgrade {
    status: u16,
    selected: Option<String>,
    first_frame: Option<String>,
}

/// One WebSocket upgrade, written by hand as a browser writes it: the headers `extra` names beside the
/// handshake's own. A `101` is read on for the server's first (unmasked, short, text) frame.
fn upgrade(port: u16, extra: &[(&str, &str)]) -> Result<Upgrade, String> {
    let mut stream = connect(port)?;
    let mut req = format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n"
    );
    for (name, value) in extra {
        req.push_str(&format!("{name}: {value}\r\n"));
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    // The head, then (for a `101`) the first frame: read until both are in.
    loop {
        if let Ok(head) = parse_head(&raw)
            && (head.status != 101 || frame_text(head.rest).is_some())
        {
            break;
        }
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..n]);
    }
    let head = parse_head(&raw)?;
    Ok(Upgrade {
        status: head.status,
        selected: head
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-protocol"))
            .map(|(_, v)| v.clone()),
        first_frame: frame_text(head.rest),
    })
}

/// The payload of the first frame in `bytes` when it is a short text frame (`0x81`, length below 126) that has
/// all arrived.
fn frame_text(bytes: &[u8]) -> Option<String> {
    let (&opcode, rest) = bytes.split_first()?;
    let (&len, payload) = rest.split_first()?;
    (opcode == 0x81 && len < 126 && payload.len() >= usize::from(len))
        .then(|| String::from_utf8_lossy(&payload[..usize::from(len)]).to_string())
}

fn tool_exists(name: &str) -> bool {
    which::which(name).is_ok()
}

fn skip(reason: &str) -> bool {
    eprintln!("\n!!! WEBSOCKET SYSTEM ACTORS (WORKERD) SKIPPED !!!\n{reason}\n");
    if require::is_required(REQUIRE_ENV) {
        panic!("{REQUIRE_ENV} is set but {reason}");
    }
    true
}

fn read_log(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| format!("<could not read {path:?}: {e}>"))
}

/// Removes the test's scratch directory when it goes out of scope, panic or early return included.
struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Compile `source` (a context `shop.<name>`) to Workers into `tmp`, and return its Worker's directory.
fn build(tmp: &Path, name: &str, source: &str) -> std::path::PathBuf {
    let proj = tmp.join("proj/shop");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join(format!("{name}.bynk")), source).unwrap();
    fs::write(
        tmp.join("proj/bynk.toml"),
        "[project]\nname = \"ws-system-actors\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(tmp.join("proj")).target(BuildTarget::Workers),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the {name} project to workers:\n{}",
            bynk_driver::render::render_project_errors(&failure.flatten())
        ),
    };
    let out = bynk_driver::strip::strip_project_to_js(out).expect("the project strips to JS");
    bynk_driver::write_output(&out, tmp).unwrap();
    let dir = tmp.join(format!("workers/shop-{name}"));
    assert!(
        dir.join("index.js").is_file() && dir.join("wrangler.toml").is_file(),
        "expected workers/shop-{name} — context dasherisation changed?"
    );
    dir
}

/// Start `wrangler dev` in `dir` with the `--var`s given (`NAME:value`). `Err` is the reason it could not
/// be launched.
fn spawn_worker(
    dir: &Path,
    tmp: &Path,
    vars: &[String],
) -> Result<(wrangler::Wrangler, u16, std::path::PathBuf), String> {
    let [port, inspector_port] = wrangler::ports::free_ports();
    let log_path = tmp.join("wrangler.log");
    let out_log = fs::File::create(&log_path).map_err(|e| e.to_string())?;
    let err_log = out_log.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = wrangler::npx();
    // The Worker fetches the identity provider's JWKS from this machine; a proxy in the environment must not
    // stand between them.
    cmd.env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost");
    cmd.args(["dev"]).args([
        "--port",
        &port.to_string(),
        "--inspector-port",
        &inspector_port.to_string(),
        "--persist-to",
        &tmp.join("state").to_string_lossy(),
    ]);
    for var in vars {
        cmd.args(["--var", var]);
    }
    let child = wrangler::Wrangler::spawn(
        cmd.current_dir(dir)
            .stdout(Stdio::from(out_log))
            .stderr(Stdio::from(err_log)),
        &tmp.join("registry"),
    )
    .map_err(|e| format!("could not launch npx: {e}"))?;
    Ok((child, port, log_path))
}

/// Wait for the Worker on `port` to log its Ready line and answer `ready`.
fn wait_ready(port: u16, log_path: &Path, ready: &dyn Fn() -> bool) -> Result<(), String> {
    wrangler::wait_until_ready(log_path, port, ready)
        .map_err(|why| format!("{why}\n{}", read_log(log_path)))
}

struct Wranglers(Vec<wrangler::Wrangler>);

impl Drop for Wranglers {
    fn drop(&mut self) {
        wrangler::stop_all(&mut self.0);
    }
}

/// Boot the Worker in `dir`, or `None` after skipping (loudly) when it cannot be served here.
fn boot(
    dir: &Path,
    tmp: &Path,
    vars: &[String],
    ready: &dyn Fn(u16) -> bool,
) -> Option<(Wranglers, u16, std::path::PathBuf)> {
    let mut wranglers = Wranglers(Vec::new());
    match spawn_worker(dir, tmp, vars) {
        Ok((child, port, log)) => {
            wranglers.0.push(child);
            if let Err(why) = wait_ready(port, &log, &|| ready(port)) {
                drop(wranglers);
                skip(&format!(
                    "wrangler dev did not serve within the boot window (likely no network to \
                     provision {WRANGLER})\n{why}"
                ));
                return None;
            }
            Some((wranglers, port, log))
        }
        Err(reason) => {
            skip(&reason);
            None
        }
    }
}

fn node_and_npx_present() -> bool {
    for tool in ["npx", "node"] {
        if !tool_exists(tool) && skip(&format!("`{tool}` is not on PATH")) {
            return false;
        }
    }
    true
}

#[test]
fn a_cookie_upgrade_needs_the_session_cookie_and_a_listed_origin_on_workerd() {
    if !node_and_npx_present() {
        return;
    }
    let tmp = std::env::temp_dir().join(format!("bynk-ws-cookie-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let _scratch = Scratch(tmp.clone());
    let dir = build(&tmp, "desk", COOKIE_SOURCE);
    let key = bynk_driver::dev_run::TEST_SESSION_KEY;
    let Some((wranglers, port, log_path)) =
        boot(&dir, &tmp, &[format!("SESSION_KEY:{key}")], &|p| {
            request(p, "GET", "/ready", None).is_ok_and(|r| r.status == 200)
        })
    else {
        return;
    };
    let log = || {
        std::thread::sleep(Duration::from_millis(1000)); // let wrangler flush the Worker's console
        read_log(&log_path)
    };

    // The browser's flow: log in over HTTP, which sets the session cookie, then open the socket from the page.
    let r = request(port, "POST", "/login", Some(r#"{"user":"ada"}"#))
        .unwrap_or_else(|e| panic!("/login: {e}\n{}", log()));
    assert_eq!(r.status, 201, "/login\n{}", log());
    let set_cookie = r.header("set-cookie").expect("the login sets the cookie");
    let cookie = set_cookie.split(';').next().unwrap().trim().to_string();
    assert!(
        cookie.starts_with("__Host-session="),
        "the session cookie: {set_cookie}"
    );

    // Cookie and a listed Origin: admitted as `ada` and welcomed.
    let up = upgrade(port, &[("Cookie", &cookie), ("Origin", LISTED_ORIGIN)])
        .unwrap_or_else(|e| panic!("upgrade: {e}\n{}", log()));
    assert_eq!(up.status, 101, "a listed origin with the cookie\n{}", log());
    assert_eq!(
        up.first_frame.as_deref(),
        Some(r#"{"text":"welcome ada"}"#),
        "the welcome frame names the cookie's identity\n{}",
        log()
    );

    // The cookie rides on a cross-site upgrade too, which no same-origin policy stops: an Origin the service
    // does not list, or none, is refused before the cookie is read.
    let evil = upgrade(port, &[("Cookie", &cookie), ("Origin", OTHER_ORIGIN)])
        .unwrap_or_else(|e| panic!("upgrade (other origin): {e}\n{}", log()));
    assert_eq!(evil.status, 403, "an unlisted origin\n{}", log());
    let none = upgrade(port, &[("Cookie", &cookie)])
        .unwrap_or_else(|e| panic!("upgrade (no origin): {e}\n{}", log()));
    assert_eq!(none.status, 403, "no Origin\n{}", log());
    // A near miss is no match: the origin must be exactly a listed one.
    let near = upgrade(
        port,
        &[
            ("Cookie", &cookie),
            ("Origin", "https://desk.example.com.evil.example"),
        ],
    )
    .unwrap_or_else(|e| panic!("upgrade (near origin): {e}\n{}", log()));
    assert_eq!(
        near.status,
        403,
        "an origin that only starts like a listed one\n{}",
        log()
    );

    // A listed Origin is not enough: no cookie, and a cookie whose signature was tampered with, are `401`.
    let anon = upgrade(port, &[("Origin", LISTED_ORIGIN)])
        .unwrap_or_else(|e| panic!("upgrade (no cookie): {e}\n{}", log()));
    assert_eq!(anon.status, 401, "no cookie\n{}", log());
    let mut tampered = cookie.clone();
    tampered.pop();
    tampered.push(if cookie.ends_with('A') { 'B' } else { 'A' });
    let forged = upgrade(port, &[("Cookie", &tampered), ("Origin", LISTED_ORIGIN)])
        .unwrap_or_else(|e| panic!("upgrade (tampered): {e}\n{}", log()));
    assert_eq!(forged.status, 401, "a tampered cookie\n{}", log());

    drop(wranglers);
}

/// A JWKS endpoint on a free port: answers every request with the published keys until `stop` is set.
fn serve_jwks(jwks: String, (stop, hits): (Arc<AtomicBool>, Arc<AtomicUsize>)) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port for the JWKS endpoint");
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut conn, _)) => {
                    hits.fetch_add(1, Ordering::SeqCst);
                    let _ = conn.set_nonblocking(false);
                    let mut buf = [0u8; 2048];
                    let _ = conn.read(&mut buf);
                    let _ = write!(
                        conn,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{jwks}",
                        jwks.len()
                    );
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    });
    port
}

#[test]
fn an_oidc_upgrade_offers_its_token_after_bynk_oidc_on_workerd() {
    if !node_and_npx_present() {
        return;
    }
    let tmp = std::env::temp_dir().join(format!("bynk-ws-oidc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let _scratch = Scratch(tmp.clone());

    // The identity provider: a key pair, its tokens, and a JWKS endpoint the Worker fetches.
    let minted = std::process::Command::new("node")
        .args(["-e", MINT_JS, "https://id.example", "audit"])
        .output()
        .expect("node runs the token minter");
    assert!(
        minted.status.success(),
        "minting tokens: {}",
        String::from_utf8_lossy(&minted.stderr)
    );
    let minted: serde_json::Value =
        serde_json::from_slice(&minted.stdout).expect("the minter prints JSON");
    let token = |name: &str| minted[name].as_str().expect(name).to_string();
    let jwks = serde_json::json!({ "keys": [minted["jwk"].clone()] }).to_string();
    let stop = Arc::new(AtomicBool::new(false));
    let hits = Arc::new(AtomicUsize::new(0));
    let jwks_port = serve_jwks(jwks, (stop.clone(), hits.clone()));
    let trust = format!(
        r#"ID_TRUST:{{"issuer":"https://id.example","audience":"audit","jwks":"http://127.0.0.1:{jwks_port}/jwks"}}"#
    );

    let dir = build(&tmp, "audit", OIDC_SOURCE);
    let booted = boot(&dir, &tmp, &[trust], &|p| {
        // Any answer shows the Worker is serving; there is no HTTP route to ask.
        request(p, "GET", "/", None).is_ok()
    });
    let Some((wranglers, port, log_path)) = booted else {
        stop.store(true, Ordering::SeqCst);
        return;
    };
    let log = || {
        std::thread::sleep(Duration::from_millis(1000));
        read_log(&log_path)
    };
    let offer = |token: &str| format!("bynk.oidc, {token}");

    // The valid token, offered the way the generated client offers it: admitted as `ada` and welcomed, with
    // `bynk.oidc` the subprotocol the Worker selects.
    let valid = token("valid");
    let up = upgrade(port, &[("Sec-WebSocket-Protocol", &offer(&valid))])
        .unwrap_or_else(|e| panic!("upgrade: {e}\n{}", log()));
    assert_eq!(
        up.status,
        101,
        "a valid token (the JWKS endpoint was fetched {} time(s))\n{}",
        hits.load(Ordering::SeqCst),
        log()
    );
    assert_eq!(
        up.selected.as_deref(),
        Some("bynk.oidc"),
        "the selected subprotocol"
    );
    assert_eq!(
        up.first_frame.as_deref(),
        Some(r#"{"text":"welcome ada"}"#),
        "the welcome frame names the token's subject\n{}",
        log()
    );

    // The offer of another marker is no `Oidc` offer: the Worker answers `400`, naming the pair it wants, and
    // does not read the token.
    let wrong = upgrade(
        port,
        &[("Sec-WebSocket-Protocol", &format!("bynk.bearer, {valid}"))],
    )
    .unwrap_or_else(|e| panic!("upgrade (bearer marker): {e}\n{}", log()));
    assert_eq!(
        wrong.status,
        400,
        "the bearer marker offers no Oidc token\n{}",
        log()
    );

    // Everything else the seam must refuse.
    for (what, header) in [
        ("no offer at all", None),
        (
            "a token signed by another key",
            Some(offer(&token("other"))),
        ),
        ("an expired token", Some(offer(&token("expired")))),
    ] {
        let extra: Vec<(&str, &str)> = header
            .as_deref()
            .map(|h| vec![("Sec-WebSocket-Protocol", h)])
            .unwrap_or_default();
        let r =
            upgrade(port, &extra).unwrap_or_else(|e| panic!("upgrade ({what}): {e}\n{}", log()));
        assert_eq!(r.status, 401, "{what} is refused\n{}", log());
    }

    stop.store(true, Ordering::SeqCst);
    drop(wranglers);
}

/// An HS256 token for `sub` signed with `secret`, carrying `extra` claims (a JSON object's members, or none) and
/// expiring `ttl` seconds from now.
fn hs256(secret: &str, sub: &str, extra: &str, ttl: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after the epoch")
        .as_secs() as i64;
    let comma = if extra.is_empty() { "" } else { "," };
    let claims = format!(r#"{{"sub":"{sub}","exp":{}{comma}{extra}}}"#, now + ttl);
    let out = std::process::Command::new("node")
        .args(["-e", HS256_JS, secret, &claims])
        .output()
        .expect("node runs the token signer");
    assert!(
        out.status.success(),
        "signing a token: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

/// A Worker serving `source` (a context `shop.<name>`) with `SECRET` set to `secret`; `None` after a loud skip.
fn boot_bearer(
    tmp: &Path,
    (name, source): (&str, &str),
    (var, secret): (&str, &str),
) -> Option<(Wranglers, u16, std::path::PathBuf)> {
    let dir = build(tmp, name, source);
    boot(&dir, tmp, &[format!("{var}:{secret}")], &|p| {
        request(p, "GET", "/", None).is_ok()
    })
}

#[test]
fn a_refinement_upgrade_needs_the_claim_its_predicate_reads_on_workerd() {
    if !node_and_npx_present() {
        return;
    }
    let tmp = std::env::temp_dir().join(format!("bynk-ws-refinement-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let _scratch = Scratch(tmp.clone());
    let secret = "refinement-test-secret";
    let Some((wranglers, port, log_path)) = boot_bearer(
        &tmp,
        ("managers", REFINEMENT_SOURCE),
        ("DESK_SECRET", secret),
    ) else {
        return;
    };
    let log = || {
        std::thread::sleep(Duration::from_millis(1000));
        read_log(&log_path)
    };
    let offer = |token: &str| format!("bynk.bearer, {token}");

    // The token with the claim the predicate reads: admitted as `ann` and welcomed.
    let manager = hs256(secret, "ann", r#""manager":true"#, 3600);
    let up = upgrade(port, &[("Sec-WebSocket-Protocol", &offer(&manager))])
        .unwrap_or_else(|e| panic!("upgrade: {e}\n{}", log()));
    assert_eq!(up.status, 101, "a manager's token\n{}", log());
    assert_eq!(
        up.first_frame.as_deref(),
        Some(r#"{"text":"welcome manager ann"}"#),
        "{}",
        log()
    );

    // A valid token that lacks the claim, or has it false, is refused as forbidden, not unauthenticated.
    for (what, token) in [
        ("a token without the claim", hs256(secret, "ann", "", 3600)),
        (
            "a token whose claim is false",
            hs256(secret, "ann", r#""manager":false"#, 3600),
        ),
    ] {
        let r = upgrade(port, &[("Sec-WebSocket-Protocol", &offer(&token))])
            .unwrap_or_else(|e| panic!("upgrade ({what}): {e}\n{}", log()));
        assert_eq!(r.status, 403, "{what} is forbidden\n{}", log());
    }

    // A token that does not verify is refused before the predicate is read.
    for (what, token) in [
        (
            "a token signed with another secret",
            hs256("another-secret", "ann", r#""manager":true"#, 3600),
        ),
        (
            "an expired token",
            hs256(secret, "ann", r#""manager":true"#, -3600),
        ),
    ] {
        let r = upgrade(port, &[("Sec-WebSocket-Protocol", &offer(&token))])
            .unwrap_or_else(|e| panic!("upgrade ({what}): {e}\n{}", log()));
        assert_eq!(r.status, 401, "{what} is refused\n{}", log());
    }
    let anon = upgrade(port, &[]).unwrap_or_else(|e| panic!("upgrade (none): {e}\n{}", log()));
    assert_eq!(anon.status, 401, "no offer\n{}", log());

    drop(wranglers);
}

#[test]
fn an_actor_sum_upgrade_resolves_its_members_first_wins_on_workerd() {
    if !node_and_npx_present() {
        return;
    }
    let tmp = std::env::temp_dir().join(format!("bynk-ws-sum-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let _scratch = Scratch(tmp.clone());
    let secret = "sum-test-secret";
    let Some((wranglers, port, log_path)) =
        boot_bearer(&tmp, ("crew", SUM_SOURCE), ("STAFF_SECRET", secret))
    else {
        return;
    };
    let log = || {
        std::thread::sleep(Duration::from_millis(1000));
        read_log(&log_path)
    };
    let welcomed = |extra: &[(&str, &str)], what: &str, frame: &str| {
        let up =
            upgrade(port, extra).unwrap_or_else(|e| panic!("upgrade ({what}): {e}\n{}", log()));
        assert_eq!(up.status, 101, "{what}\n{}", log());
        assert_eq!(up.first_frame.as_deref(), Some(frame), "{what}\n{}", log());
    };

    // The `Staff` member's token: admitted as `ann`.
    let token = hs256(secret, "ann", "", 3600);
    welcomed(
        &[("Sec-WebSocket-Protocol", &format!("bynk.bearer, {token}"))],
        "a staff token",
        r#"{"text":"welcome staff ann"}"#,
    );
    // Nothing offered, or a token the `Staff` seam refuses, resolves as the anonymous member.
    welcomed(&[], "no offer", r#"{"text":"welcome a guest"}"#);
    let forged = hs256("another-secret", "ann", "", 3600);
    welcomed(
        &[("Sec-WebSocket-Protocol", &format!("bynk.bearer, {forged}"))],
        "a forged token",
        r#"{"text":"welcome a guest"}"#,
    );

    drop(wranglers);
}

/// A public WebSocket service whose `on close` drops the held connection (`drops`) or leaves it held.
fn close_source(drops: bool) -> String {
    let on_close = if drops {
        "let _ <- Desk(\"main\").drop(\"c\")"
    } else {
        "()"
    };
    let ctx = if drops { "dropper" } else { "keeper" };
    format!(
        r#"context shop.{ctx}

type Frame = {{ text: String }}

service live from websocket(in: Frame, out: Frame) {{
  on open() -> Effect[()] by who: Visitor {{
    let _ <- connection.send(Frame {{ text: "welcome" }})
    let _ <- Desk("main").keep("c", connection)
  }}

  on close() -> Effect[()] by who: Visitor {{
    {on_close}
  }}
}}

agent Desk {{
  key id: String
  store held: Map[String, Connection[Frame]]

  on call keep(n: String, conn: Connection[Frame]) -> Effect[()] {{
    let _ <- held.put(n, conn)
    ()
  }}

  on call drop(n: String) -> Effect[()] {{
    let _ <- held.remove(n)
    ()
  }}
}}
"#
    )
}

/// Open the socket, send a masked close frame with code 1000, and report the code of the close frame the server
/// answers with, or `None` when the connection ended without one.
fn close_handshake(port: u16) -> Result<Option<u16>, String> {
    let mut stream = connect(port)?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let req = format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    // The head and the welcome frame.
    loop {
        if let Ok(head) = parse_head(&raw) {
            if head.status != 101 {
                return Err(format!("the upgrade answered {}", head.status));
            }
            if frame_text(head.rest).is_some() {
                break;
            }
        }
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("the connection ended before the welcome frame".to_string());
        }
        raw.extend_from_slice(&chunk[..n]);
    }
    // A client frame is masked: `0x88` (close), `0x82` (masked, two bytes), the key, then the masked code.
    let mask = [0x12u8, 0x34, 0x56, 0x78];
    let code = 1000u16.to_be_bytes();
    let close = [
        0x88,
        0x82,
        mask[0],
        mask[1],
        mask[2],
        mask[3],
        code[0] ^ mask[0],
        code[1] ^ mask[1],
    ];
    stream.write_all(&close).map_err(|e| e.to_string())?;
    // What follows the welcome frame: a close frame (`0x88`) from the server, or the end of the connection.
    let head = parse_head(&raw)?;
    let mut frames = head.rest.to_vec();
    let welcome_len = 2 + usize::from(frames.get(1).copied().unwrap_or(0));
    frames.drain(..welcome_len.min(frames.len()));
    loop {
        if frames.first() == Some(&0x88) && frames.len() >= 4 {
            return Ok(Some(u16::from_be_bytes([frames[2], frames[3]])));
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => {
                return Ok(match frames.first() {
                    Some(0x88) if frames.len() >= 4 => {
                        Some(u16::from_be_bytes([frames[2], frames[3]]))
                    }
                    _ => None,
                });
            }
            Ok(n) => frames.extend_from_slice(&chunk[..n]),
        }
    }
}

#[test]
fn a_client_close_is_answered_the_same_whether_or_not_on_close_drops_the_connection_on_workerd() {
    if !node_and_npx_present() {
        return;
    }
    let mut answers = Vec::new();
    for drops in [true, false] {
        let tmp = std::env::temp_dir().join(format!(
            "bynk-ws-close-{}-{}",
            if drops { "drops" } else { "keeps" },
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let _scratch = Scratch(tmp.clone());
        let name = if drops { "dropper" } else { "keeper" };
        let dir = build(&tmp, name, &close_source(drops));
        let Some((wranglers, port, log_path)) =
            boot(&dir, &tmp, &[], &|p| request(p, "GET", "/", None).is_ok())
        else {
            return;
        };
        let answer = close_handshake(port)
            .unwrap_or_else(|e| panic!("close handshake ({name}): {e}\n{}", read_log(&log_path)));
        answers.push((name, answer));
        drop(wranglers);
    }
    // The answer is a close frame with the code the client sent, whether or not `on close` drops the connection.
    for (name, answer) in &answers {
        assert_eq!(*answer, Some(1000), "the close frame {name} answers with");
    }
    assert_eq!(
        answers[0].1, answers[1].1,
        "the server's answer to a client close must not depend on `on close` dropping the connection: {answers:?}"
    );
}
