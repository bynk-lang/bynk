//! #3752 (pass-through HTTP, slice 3): an `on ANY(…)` route on workerd, forwarding
//! to a loopback upstream (`design/tracks/pass-through-http.md` §10.2). It shows
//! what only a real Worker can: the upstream's status, headers and streamed body
//! pass through, nothing is synthesised on a path the route owns, an ordinary
//! route keeps the paths it owns, and the §8 SSRF requests never reach a host or
//! path the program didn't name. Each check names the decision or §8 row it holds.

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
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the upstream received, one line per request: `METHOD target host=…`.
type Seen = Arc<Mutex<Vec<String>>>;

fn header_of(head: &str, name: &str) -> Option<String> {
    head.lines().skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case(name)
            .then(|| v.trim().to_string())
    })
}

/// The body after `head`, read by its `content-length` or as chunks.
fn read_body(stream: &mut std::net::TcpStream, head: &str, mut rest: Vec<u8>) -> Vec<u8> {
    let mut buf = [0u8; 4096];
    if let Some(len) = header_of(head, "content-length").and_then(|l| l.parse::<usize>().ok()) {
        while rest.len() < len {
            match stream.read_some(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => rest.extend_from_slice(&buf[..n]),
            }
        }
        rest.truncate(len);
        return rest;
    }
    if header_of(head, "transfer-encoding").is_some_and(|t| t.eq_ignore_ascii_case("chunked")) {
        while !rest.windows(5).any(|w| w == b"0\r\n\r\n") {
            match stream.read_some(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => rest.extend_from_slice(&buf[..n]),
            }
        }
        return dechunk(&rest);
    }
    rest
}

fn dechunk(mut raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(i) = raw.windows(2).position(|w| w == b"\r\n") {
        let size =
            usize::from_str_radix(String::from_utf8_lossy(&raw[..i]).trim(), 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        let start = i + 2;
        out.extend_from_slice(&raw[start..(start + size).min(raw.len())]);
        raw = &raw[(start + size + 2).min(raw.len())..];
    }
    out
}

/// One request off `stream`: its head and body.
fn read_request(stream: &mut std::net::TcpStream) -> Option<(String, Vec<u8>)> {
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    let split = loop {
        if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        match stream.read_some(&mut buf) {
            Ok(0) | Err(_) => return None,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    };
    let head = String::from_utf8_lossy(&got[..split]).to_string();
    let body = read_body(stream, &head, got[split..].to_vec());
    Some((head, body))
}

/// The loopback upstream (§10.2). `/status/<n>` answers that status with a strong
/// `ETag`, an `x-up` header, a `Set-Cookie` and its own HSTS; `/echo` answers what
/// it was sent; `/hang` never answers; anything else is `404`.
fn upstream(seen: Seen) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind the upstream");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let seen = seen.clone();
            std::thread::spawn(move || {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let Some((head, body)) = read_request(&mut stream) else {
                    return;
                };
                let mut first = head.lines().next().unwrap_or("").split_whitespace();
                let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
                let host = header_of(&head, "host").unwrap_or_default();
                seen.lock()
                    .unwrap()
                    .push(format!("{method} {target} host={host}"));
                let path = target.split('?').next().unwrap_or("");
                let has = |n: &str| {
                    if header_of(&head, n).is_some() {
                        "yes"
                    } else {
                        "no"
                    }
                };
                let (status, headers, text): (&str, String, String) = match path {
                    "/status/200" => (
                        "200 OK",
                        "content-type: text/plain\r\netag: \"u1\"\r\nx-up: 1\r\nset-cookie: up=1; Domain=example.org\r\nstrict-transport-security: max-age=1; includeSubDomains\r\n".into(),
                        "hello".into(),
                    ),
                    "/status/304" => ("304 Not Modified", "etag: \"u1\"\r\n".into(), String::new()),
                    "/status/404" => ("404 Not Found", "content-type: text/html\r\n".into(), "<p>missing</p>".into()),
                    // D16: an off-host redirect, passed through and never followed.
                    "/status/302off" => (
                        "302 Found",
                        "location: https://elsewhere.example/landing\r\n".into(),
                        String::new(),
                    ),
                    "/status/308" => ("308 Permanent Redirect", "location: /posts/x/\r\n".into(), String::new()),
                    // Slice 4b (D9): a shared-cache policy, which a credentialed route makes `private`.
                    "/cached" => (
                        "200 OK",
                        "content-type: text/plain\r\ncache-control: public, max-age=60\r\n".into(),
                        "cached".into(),
                    ),
                    // Slice 4b (D14, D16): the `/v1` upstream behind `/shop`, which keeps its cookies.
                    "/v1/cookie" => (
                        "200 OK",
                        "content-type: text/plain\r\ncache-control: public, max-age=60\r\nset-cookie: cart=1; Path=/v1; Domain=example.org; HttpOnly\r\nset-cookie: __Host-s=1; Path=/; Secure\r\n".into(),
                        "cookie".into(),
                    ),
                    // #4669: a cookie named like the proxy's own session, `__Host-sid`, with its prefix set aside, and one that isn't.
                    "/v1/owned" => (
                        "200 OK",
                        "content-type: text/plain\r\nset-cookie: sid=evil; Path=/v1\r\nset-cookie: theme=evil; Path=/v1\r\nset-cookie: kept=1; Path=/v1\r\n".into(),
                        "owned".into(),
                    ),
                    "/v1/loc" => ("302 Found", "location: /v1/y?a=1#f\r\n".into(), String::new()),
                    "/v1/prefix" => ("302 Found", "location: /v1beta/x\r\n".into(), String::new()),
                    "/echo" => (
                        "200 OK",
                        "content-type: text/plain\r\n".into(),
                        format!(
                            "{method} {target} body={} cookie={} auth={}",
                            String::from_utf8_lossy(&body),
                            has("cookie"),
                            has("authorization")
                        ),
                    ),
                    // Slice 4a (D14, D15): the request headers and framing that reached the upstream.
                    "/headers" => (
                        "200 OK",
                        "content-type: text/plain\r\n".into(),
                        [
                            "x-forwarded-for",
                            "x-forwarded-host",
                            "x-forwarded-proto",
                            "forwarded",
                            "x-real-ip",
                            "true-client-ip",
                            "x-client-ip",
                            "x-cluster-client-ip",
                            "client-ip",
                            "fastly-client-ip",
                            "x-originating-ip",
                            "x-remote-ip",
                            "x-remote-addr",
                            "accept",
                            "x-hop",
                            "x-other",
                            "keep-alive",
                            "traceparent",
                            "cookie",
                            "authorization",
                            "content-length",
                            "transfer-encoding",
                        ]
                        .iter()
                        .map(|n| format!("{n}={}", header_of(&head, n).unwrap_or_else(|| "-".into())))
                        .collect::<Vec<_>>()
                        .join("\n")
                            + &format!("\nbody={}", String::from_utf8_lossy(&body)),
                    ),
                    "/hang" => {
                        std::thread::sleep(Duration::from_secs(30));
                        return;
                    }
                    _ => ("404 Not Found", String::new(), "no such page".into()),
                };
                let body = if method == "HEAD" || status.starts_with("304") {
                    ""
                } else {
                    text.as_str()
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    if method == "HEAD" {
                        text.len()
                    } else {
                        body.len()
                    }
                );
                let _ = stream.write_all(reply.as_bytes());
            });
        }
    });
    port
}

/// A response as the test reads it.
struct Answer {
    status: u16,
    head: String,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<String> {
        header_of(&self.head, name)
    }
}

/// `method path` on `port` with `headers` and `body`, as an [`Answer`].
fn send(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Result<Answer, String> {
    let addr = format!("127.0.0.1:{port}");
    let mut stream = std::net::TcpStream::connect_timeout(
        &addr.parse().map_err(|e| format!("{e}"))?,
        Duration::from_secs(2),
    )
    .map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .map_err(|e| e.to_string())?;
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    for (k, v) in headers {
        request.push_str(&format!("{k}: {v}\r\n"));
    }
    if !body.is_empty() {
        request.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| format!("no response head: {:?}", String::from_utf8_lossy(&raw)))?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let rest = raw[split + 4..].to_vec();
    let body = if header_of(&head, "transfer-encoding")
        .is_some_and(|t| t.eq_ignore_ascii_case("chunked"))
    {
        dechunk(&rest)
    } else {
        rest
    };
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("unparseable response: {head:?}"))?;
    Ok(Answer {
        status,
        head,
        body: String::from_utf8_lossy(&body).to_string(),
    })
}

/// Whether `body` (the `/headers` echo) reports `line`.
fn echoed(body: &str, line: &str) -> bool {
    body.lines().any(|l| l == line)
}

const MANIFEST: &str = "[project]\nname = \"p-smoke\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.http.rest\", \"bynk.http.ANY\", \"bynk.Upstream\", \"bynk.InboundRequest\", \"bynk.Forwarded\", \"bynk.PassThrough\", \"bynk.UpstreamError\"]\n";

fn source(upstream: u16) -> String {
    format!(
        "context p.smoke

consumes bynk {{ Upstream, InboundRequest, PassThrough, UpstreamError }}

type UserId = String where NonEmpty

actor User {{ auth = Bearer(secret = \"AUTH_SECRET\"), identity = UserId }}

type Prefs = {{ theme: String = \"light\" }}

actor Member {{ auth = SignedCookie(secret = \"SESSION_KEY\", ttl = 1.hour, cookie = \"__Host-sid\"), identity = UserId }}

capability Pages = Upstream @origin(\"http://127.0.0.1:{upstream}\") @timeout(2.seconds)

capability Shop = Upstream @origin(\"http://127.0.0.1:{upstream}\") @timeout(2.seconds) @responseCookies(true)

service proxy from http {{
\ton GET(\"/ready\") () -> Effect[HttpResult[String]] by Visitor {{
\t\tOk(\"ready\")
\t}}

\ton GET(\"/prefs\") (cookies: Prefs) -> Effect[HttpResult[String]] by Visitor {{
\t\tOk(cookies.theme)
\t}}

\ton GET(\"/blog\") () -> Effect[HttpResult[String]] by Visitor {{
\t\tPermanentRedirect(\"/blog/\")
\t}}

\t@limit(maxBody: 64)
\ton ANY(\"/blog/*path\") (path: String, request: InboundRequest) -> Effect[PassThrough] by Visitor given Pages {{
\t\tlet got <- Pages.forward(request, if path == \"\" {{ \"/\" }} else {{ path }})
\t\tmatch got {{
\t\t\tOk(response) => Forward(response)
\t\t\tErr(Timeout) => Respond(GatewayTimeout(\"the upstream timed out\"))
\t\t\tErr(InvalidPath) => Respond(BadRequest(\"not a path the upstream serves\"))
\t\t\tErr(_) => Respond(BadGateway(\"the upstream is unreachable\"))
\t\t}}
\t}}

\ton ANY(\"/shop/*path\") (path: String, request: InboundRequest) -> Effect[PassThrough] by Visitor given Shop {{
\t\tlet got <- Shop.forward(request, \"/v1\".concat(path))
\t\tmatch got {{
\t\t\tOk(response) => Forward(response)
\t\t\tErr(_) => Respond(BadGateway(\"the upstream is unreachable\"))
\t\t}}
\t}}

\ton ANY(\"/account/*path\") (path: String, request: InboundRequest) -> Effect[PassThrough] by User given Pages {{
\t\tlet got <- Pages.forward(request, path)
\t\tmatch got {{
\t\t\tOk(response) => Forward(response)
\t\t\tErr(_) => Respond(BadGateway(\"the upstream is unreachable\"))
\t\t}}
\t}}
}}

"
    )
}

/// One check: what it holds, and what was wrong, if anything.
fn check(
    failures: &mut Vec<String>,
    what: &str,
    answer: Result<Answer, String>,
    ok: &dyn Fn(&Answer) -> bool,
) {
    match answer {
        Ok(a) if ok(&a) => {}
        Ok(a) => failures.push(format!("{what}: got {} {:?}\n{}", a.status, a.body, a.head)),
        Err(e) => failures.push(format!("{what}: {e}")),
    }
}

/// The `User` actor's signing secret, for this case's Worker only.
const SECRET: &str = "pass-through-test-secret";

/// An HS256 bearer token for `sub`, signed with [`SECRET`] by Node's `crypto`.
fn bearer(sub: &str) -> Result<String, String> {
    let script = "const c=require('crypto');const b=(o)=>Buffer.from(JSON.stringify(o)).toString('base64url');\
const h=b({alg:'HS256',typ:'JWT'}),p=b({sub:process.argv[1],exp:Math.floor(Date.now()/1000)+3600});\
process.stdout.write(h+'.'+p+'.'+c.createHmac('sha256',process.argv[2]).update(h+'.'+p).digest('base64url'))";
    let out = std::process::Command::new("node")
        .args(["-e", script, sub, SECRET])
        .output()
        .map_err(|e| format!("run node: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Slice 4b: the response side (D9, D14, D16), and what a root `ANY("/*path")` never owns (§10.2).
fn answers(f: &mut Vec<String>, port: u16, up: u16) {
    let none: &[(&str, &str)] = &[];
    check(
        f,
        "D16: a Location into the mapped base is rewritten onto the mount, its query and fragment kept",
        send(port, "GET", "/shop/loc", none, ""),
        &|a| a.status == 302 && a.header("location").as_deref() == Some("/shop/y?a=1#f"),
    );
    check(
        f,
        "D16: a base matches on a segment boundary: /v1beta/x is the upstream's own, made absolute",
        send(port, "GET", "/shop/prefix", none, ""),
        &|a| {
            a.status == 302
                && a.header("location").as_deref()
                    == Some(format!("http://127.0.0.1:{up}/v1beta/x").as_str())
        },
    );
    check(
        f,
        "§8 Set-Cookie scoping (D14, D16): @responseCookies keeps a cookie with its Domain removed and Path mapped; a __Host- cookie under a non-root mount is dropped",
        send(port, "GET", "/shop/cookie", none, ""),
        &|a| {
            a.status == 200
                && a.header("set-cookie").as_deref() == Some("cart=1; HttpOnly; Path=/shop")
                && !a.head.contains("__Host-")
                && !a.head.to_ascii_lowercase().contains("domain=")
        },
    );
    check(
        f,
        "§8 Set-Cookie scoping (#4669, #4670): an upstream cookie named like the proxy's own session, or a field of its cookies record, is dropped; another is kept",
        send(port, "GET", "/shop/owned", none, ""),
        &|a| {
            a.status == 200
                && a.header("set-cookie").as_deref() == Some("kept=1; Path=/shop")
                && !a.head.contains("sid=")
                && !a.head.contains("theme=")
        },
    );
    check(
        f,
        "D9: a surviving Set-Cookie makes the answer private",
        send(port, "GET", "/shop/cookie", none, ""),
        &|a| a.header("cache-control").as_deref() == Some("private, max-age=60"),
    );
    check(
        f,
        "D9: an anonymous route keeps the upstream's shared-cache policy",
        send(port, "GET", "/blog/cached", none, ""),
        &|a| a.status == 200 && a.header("cache-control").as_deref() == Some("public, max-age=60"),
    );
    check(
        f,
        "D9: an actor's refusal is the route's own 401, with its challenge",
        send(port, "GET", "/account/cached", none, ""),
        &|a| a.status == 401 && a.header("www-authenticate").is_some(),
    );
    match bearer("ada") {
        Ok(token) => check(
            f,
            "D9: a credentialed route's answer is private, whatever the upstream said",
            send(
                port,
                "GET",
                "/account/cached",
                &[("authorization", &format!("Bearer {token}"))],
                "",
            ),
            &|a| {
                a.status == 200
                    && a.body == "cached"
                    && a.header("cache-control").as_deref() == Some("private, max-age=60")
            },
        ),
        Err(e) => f.push(format!("could not sign a bearer token: {e}")),
    }
}

#[test]
fn a_pass_through_route_forwards_to_a_loopback_upstream_on_workerd() {
    let seen: Seen = Arc::default();
    let up = upstream(seen.clone());
    let src = source(up);
    let Some((failures, log)) = super::binding_workerd::run_smoke_with(
        "p-smoke",
        "p",
        &src,
        &[("bynk.toml", MANIFEST)],
        &|dir| {
            std::fs::write(dir.join(".dev.vars"), format!("AUTH_SECRET={SECRET}\n"))
                .err()
                .map(|e| format!("write .dev.vars: {e}"))
        },
        "/ready",
        &[],
        &|port| {
            let mut f = Vec::new();
            let none: &[(&str, &str)] = &[];
            check(
                &mut f,
                "D9: status, headers and body pass through (200)",
                send(port, "GET", "/blog/status/200", none, ""),
                &|a| {
                    a.status == 200
                        && a.body == "hello"
                        && a.header("etag").as_deref() == Some("\"u1\"")
                        && a.header("x-up").as_deref() == Some("1")
                        && a.header("x-content-type-options").as_deref() == Some("nosniff")
                },
            );
            check(
                &mut f,
                "§8 credential leakage from the upstream: Set-Cookie stripped; D9 the upstream's HSTS never reaches the proxy",
                send(port, "GET", "/blog/status/200", none, ""),
                &|a| {
                    a.header("set-cookie").is_none()
                        && a.header("strict-transport-security").is_none()
                },
            );
            check(
                &mut f,
                "D9: no router 304 or weak ETag is synthesised on an ANY path",
                send(
                    port,
                    "GET",
                    "/blog/status/200",
                    &[("if-none-match", "\"u1\"")],
                    "",
                ),
                &|a| a.status == 200 && a.header("etag").as_deref() == Some("\"u1\""),
            );
            check(
                &mut f,
                "D9: an upstream 304 passes",
                send(port, "GET", "/blog/status/304", none, ""),
                &|a| a.status == 304,
            );
            check(
                &mut f,
                "D9: an upstream 404 page is the page",
                send(port, "GET", "/blog/status/404", none, ""),
                &|a| {
                    a.status == 404
                        && a.body == "<p>missing</p>"
                        && a.header("content-security-policy").is_some()
                },
            );
            check(
                &mut f,
                "D9, D16: an upstream 308 passes, its Location rewritten onto the mount",
                send(port, "GET", "/blog/status/308", none, ""),
                &|a| a.status == 308 && a.header("location").as_deref() == Some("/blog/posts/x/"),
            );
            check(
                &mut f,
                "D9: HEAD is forwarded as HEAD",
                send(port, "HEAD", "/blog/status/200", none, ""),
                &|a| a.status == 200 && a.body.is_empty(),
            );
            check(
                &mut f,
                "D9: OPTIONS is forwarded, not answered with Allow",
                send(port, "OPTIONS", "/blog/echo", none, ""),
                &|a| {
                    a.status == 200
                        && a.body.starts_with("OPTIONS /echo")
                        && a.header("allow").is_none()
                },
            );
            check(
                &mut f,
                "D13, D15: the method, raw query and body pass; no inbound header (§8 credential leakage to the upstream)",
                send(
                    port,
                    "POST",
                    "/blog/echo?q=%2F1",
                    &[("cookie", "s=1"), ("authorization", "Bearer t")],
                    "payload",
                ),
                &|a| {
                    a.status == 200 && a.body == "POST /echo?q=%2F1 body=payload cookie=no auth=no"
                },
            );
            check(
                &mut f,
                "§8 TRACE reflecting credentials; method confusion: a method outside the seven is 501",
                send(port, "PROPFIND", "/blog/echo", none, ""),
                &|a| a.status == 501,
            );
            check(
                &mut f,
                "§8 WebSocket upgrade tunnelling: an Upgrade is 501",
                send(
                    port,
                    "GET",
                    "/blog/echo",
                    &[("upgrade", "websocket"), ("connection", "upgrade")],
                    "",
                ),
                &|a| a.status == 501,
            );
            check(
                &mut f,
                "D5: an ordinary route keeps its path for every method (405 with Allow)",
                send(port, "POST", "/blog", none, ""),
                &|a| a.status == 405 && a.header("allow").is_some_and(|v| v.contains("GET")),
            );
            check(
                &mut f,
                "D5: an ordinary route at equal shape wins",
                send(port, "GET", "/blog", none, ""),
                &|a| a.status == 308 && a.header("location").as_deref() == Some("/blog/"),
            );
            check(
                &mut f,
                "§8 SSRF into the upstream's own private paths via `..`: refused, nothing sent",
                send(port, "GET", "/blog/..%2F..%2Fadmin", none, ""),
                &|a| a.status == 400,
            );
            check(
                &mut f,
                "§8 SSRF into the upstream's own private paths via `..`: a mixed-case `%2E%2e` segment never reaches it",
                send(port, "GET", "/blog/%2E%2e/admin", none, ""),
                &|a| a.status == 400 || a.status == 404,
            );
            check(
                &mut f,
                "§8 SSRF into the upstream's own private paths via `..`: a double-encoded `%252e%252e%252fadmin` is refused, nothing sent",
                send(port, "GET", "/blog/%252e%252e%252fadmin", none, ""),
                &|a| a.status == 400,
            );
            check(
                &mut f,
                "§8 SSRF into the upstream's own private paths via `..`: a triple-encoded `%25252e` is refused, nothing sent",
                send(port, "GET", "/blog/%25252e%25252e/admin", none, ""),
                &|a| a.status == 400,
            );
            check(
                &mut f,
                "§8 request smuggling (header and log injection through a decoding upstream): `%0d%0aX-Injected:%201` is refused, nothing sent",
                send(port, "GET", "/blog/%0d%0aX-Injected:%201", none, ""),
                &|a| a.status == 400,
            );
            check(
                &mut f,
                "§8 open redirect via the upstream (D16): an off-host Location passes unchanged and is never followed",
                send(port, "GET", "/blog/status/302off", none, ""),
                &|a| {
                    a.status == 302
                        && a.header("location").as_deref()
                            == Some("https://elsewhere.example/landing")
                },
            );
            check(
                &mut f,
                "§8 SSRF (protocol-relative): a path never changes the host",
                send(port, "GET", "/blog//other.example/x", none, ""),
                &|a| a.status == 404,
            );
            check(
                &mut f,
                "§8 oversized or slow upstream responses: @timeout bounds the head (504)",
                send(port, "GET", "/blog/hang", none, ""),
                &|a| a.status == 504,
            );
            check(
                &mut f,
                "§8 poisoning through forwarding headers (D14): a client's x-forwarded-*, forwarded, x-real-ip and other client-address headers never reach the upstream; ours replace them",
                send(
                    port,
                    "GET",
                    "/blog/headers",
                    &[
                        ("x-forwarded-for", "6.6.6.6"),
                        ("X-Forwarded-Host", "evil.example"),
                        ("x-forwarded-proto", "gopher"),
                        ("forwarded", "for=6.6.6.6"),
                        ("x-real-ip", "6.6.6.6"),
                        ("True-Client-IP", "6.6.6.6"),
                        ("x-client-ip", "6.6.6.6"),
                        ("x-cluster-client-ip", "6.6.6.6"),
                        ("client-ip", "6.6.6.6"),
                        ("fastly-client-ip", "6.6.6.6"),
                        ("x-originating-ip", "6.6.6.6"),
                        ("x-remote-ip", "6.6.6.6"),
                        ("x-remote-addr", "6.6.6.6"),
                    ],
                    "",
                ),
                &|a| {
                    a.status == 200
                        && !a.body.contains("6.6.6.6")
                        && !a.body.contains("evil.example")
                        && echoed(&a.body, &format!("x-forwarded-host=127.0.0.1:{port}"))
                        && echoed(&a.body, "x-forwarded-proto=http")
                        && echoed(&a.body, "forwarded=-")
                        && echoed(&a.body, "x-real-ip=-")
                },
            );
            // workerd consumes the client's `Connection` header before the Worker runs, so the
            // names it lists can't be seen here, and pass as end-to-end headers. The runtime's
            // stripping of Connection-listed names is held by its unit tests (`D14 (§8 request
            // smuggling)` in `pass_through.test.ts`); what the edge does is live check S3.
            check(
                &mut f,
                "§8 request smuggling (D14): hop-by-hop names are stripped whatever their case; an end-to-end header passes",
                send(
                    port,
                    "GET",
                    "/blog/headers",
                    &[("Keep-Alive", "timeout=5"), ("accept", "text/html")],
                    "",
                ),
                &|a| {
                    a.status == 200
                        && echoed(&a.body, "keep-alive=-")
                        && echoed(&a.body, "accept=text/html")
                },
            );
            check(
                &mut f,
                "D18: a client's traceparent is never forwarded",
                send(
                    port,
                    "GET",
                    "/blog/headers",
                    &[(
                        "traceparent",
                        "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
                    )],
                    "",
                ),
                &|a| a.status == 200 && !a.body.contains("0af7651916cd43dd8448eb211c80319c"),
            );
            check(
                &mut f,
                "§8 oversized request bodies (D15): a declared Content-Length over the route's cap is 413, nothing sent",
                send(port, "POST", "/blog/big", none, &"x".repeat(100)),
                &|a| a.status == 413 && !a.body.contains("xxxx"),
            );
            check(
                &mut f,
                "D15: a body within the cap reaches the upstream with its declared length, not chunked",
                send(port, "PUT", "/blog/headers", none, "payload"),
                &|a| {
                    a.status == 200
                        && echoed(&a.body, "content-length=7")
                        && echoed(&a.body, "transfer-encoding=-")
                        && echoed(&a.body, "body=payload")
                },
            );
            answers(&mut f, port, up);
            let seen = seen.lock().unwrap().clone();
            let host = format!("host=127.0.0.1:{up}");
            if seen.iter().any(|s| !s.ends_with(&host)) {
                f.push(format!(
                    "§8 SSRF: every request reaches the declared origin, got {seen:?}"
                ));
            }
            if seen.iter().any(|s| {
                s.contains("admin")
                    || s.contains("Injected")
                    || s.starts_with("PROPFIND")
                    || s.contains("upgrade")
                    || s.contains("/big")
            }) {
                f.push(format!("a refused request reached the upstream: {seen:?}"));
            }
            if !seen.iter().any(|s| s.starts_with("GET //other.example/x ")) {
                f.push(format!(
                    "§8 SSRF: `//other.example/x` is a path on the upstream, got {seen:?}"
                ));
            }
            if !seen.iter().any(|s| s.starts_with("HEAD /status/200 ")) {
                f.push(format!(
                    "D9: HEAD reaches the upstream as HEAD, got {seen:?}"
                ));
            }
            f
        },
    ) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "a pass-through route on workerd disagrees with D5–D15:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}

/// A root `ANY("/*path")` beside a CORS service (§10.2), in a Worker of its own: under a root
/// catch-all a path the parser normalises (`/blog/%2E%2e/admin` is `/admin`) is forwarded, so the
/// SSRF checks above keep a Worker without one.
fn root_source(upstream: u16) -> String {
    format!(
        "context q.smoke

consumes bynk {{ Upstream, InboundRequest, PassThrough, UpstreamError }}

capability Pages = Upstream @origin(\"http://127.0.0.1:{upstream}\") @timeout(2.seconds)

service api from http {{
\tcors {{ origins: [\"https://app.example.com\"] }}

\ton GET(\"/api/items\") () -> Effect[HttpResult[String]] by Visitor {{
\t\tOk(\"items\")
\t}}
}}

service site from http {{
\ton ANY(\"/*path\") (path: String, request: InboundRequest) -> Effect[PassThrough] by Visitor given Pages {{
\t\tlet got <- Pages.forward(request, if path == \"\" {{ \"/\" }} else {{ path }})
\t\tmatch got {{
\t\t\tOk(response) => Forward(response)
\t\t\tErr(_) => Respond(BadGateway(\"the upstream is unreachable\"))
\t\t}}
\t}}
}}
"
    )
}

#[test]
fn a_root_pass_through_route_leaves_a_cors_service_and_bynk_paths_alone_on_workerd() {
    let seen: Seen = Arc::default();
    let up = upstream(seen.clone());
    let src = root_source(up);
    let Some((failures, log)) = super::binding_workerd::run_smoke_with(
        "q-smoke",
        "q",
        &src,
        &[("bynk.toml", &MANIFEST.replace("p-smoke", "q-smoke"))],
        &|_| None,
        "/api/items",
        &[],
        &|port| {
            let mut f = Vec::new();
            let none: &[(&str, &str)] = &[];
            check(
                &mut f,
                "§10.2: a root ANY(\"/*path\") forwards a path no other route owns",
                send(port, "GET", "/status/200", none, ""),
                &|a| a.status == 200 && a.body == "hello",
            );
            check(
                &mut f,
                "§10.2: a CORS service's preflight is its own beside a root ANY",
                send(
                    port,
                    "OPTIONS",
                    "/api/items",
                    &[
                        ("origin", "https://app.example.com"),
                        ("access-control-request-method", "GET"),
                    ],
                    "",
                ),
                &|a| {
                    a.header("access-control-allow-origin").as_deref()
                        == Some("https://app.example.com")
                },
            );
            check(
                &mut f,
                "§10.2: a CORS service keeps its 405 with Allow beside a root ANY",
                send(port, "POST", "/api/items", none, ""),
                &|a| a.status == 405 && a.header("allow").is_some_and(|v| v.contains("GET")),
            );
            check(
                &mut f,
                "§10.2: a CORS service keeps its HEAD beside a root ANY",
                send(port, "HEAD", "/api/items", none, ""),
                &|a| a.status == 200 && a.body.is_empty(),
            );
            check(
                &mut f,
                "§10.2: /_bynk/ never reaches a root ANY",
                send(port, "GET", "/_bynk/inspect/agents", none, ""),
                &|a| !a.body.contains("no such page"),
            );
            let seen = seen.lock().unwrap().clone();
            if seen
                .iter()
                .any(|s| s.contains("_bynk") || s.contains("/api/"))
            {
                f.push(format!(
                    "§10.2: a CORS service's or /_bynk/ request reached the upstream: {seen:?}"
                ));
            }
            if !seen.iter().any(|s| s.starts_with("GET /status/200 ")) {
                f.push(format!(
                    "§10.2: the root ANY forwarded nothing, got {seen:?}"
                ));
            }
            f
        },
    ) else {
        return;
    };
    assert!(
        failures.is_empty(),
        "a root pass-through route on workerd disagrees with §10.2:\n{}\n--- wrangler log ---\n{log}",
        failures.join("\n")
    );
}
