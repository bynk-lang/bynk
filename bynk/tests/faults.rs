//! `bynk faults`: the command against a stand-in for Bynk Faults' read-only API, on this machine.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

const LIST: &str = r#"{"site":"Shop staging","faults":[
{"id":12,"url":"https://faults.example.com/faults/12","state":"Open","worker":"shop-api","context":"shop.api","handler":"GET /orders/:id","kind":"BynkIntOverflow","place":{"file":"src/shop/api.bynk","line":19,"fn":"total","url":null},"sightings":14,"firstSeen":"2026-12-30T10:00:00.000Z","lastSeen":"2026-12-31T10:00:00.000Z","firstVersion":null,"version":"v1","builtFrom":"abc1234"},
{"id":9,"url":"https://faults.example.com/faults/9","state":"Ignored","worker":"blog","context":"","handler":"","kind":"Bad\u001b[31m\u202eName","place":null,"sightings":1,"firstSeen":"2026-12-30T10:00:00.000Z","lastSeen":"2026-12-30T10:00:00.000Z","firstVersion":null,"version":null,"builtFrom":null}
],"more":false,"workers":[{"name":"shop-api","lastHeard":"2026-12-31T10:00:00.000Z"}],"troubles":[]}"#;

const ONE: &str = r#"{"fault":{"id":12,"url":"https://faults.example.com/faults/12","state":"Open","worker":"shop-api","context":"shop.api","handler":"GET /orders/:id","kind":"BynkIntOverflow","place":null,"sightings":14,"firstSeen":"2026-12-30T10:00:00.000Z","lastSeen":"2026-12-31T10:00:00.000Z","firstVersion":null,"version":"v1","builtFrom":"abc1234"},
"places":[{"file":"src/shop/api.bynk","line":19,"fn":"total","url":"https://git.example.com/abc1234/src/shop/api.bynk#L19"}],
"latest":[{"at":"2026-12-31T10:00:00.000Z","version":"v1","trace":"0a"}],"message":"too large\nby far"}"#;

/// Answers one request with `answer`, and gives back the request it got.
fn serve(answer: String) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut buffer = [0u8; 4096];
        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut buffer).unwrap();
            assert!(n > 0, "the request ended early");
            got.extend_from_slice(&buffer[..n]);
        }
        stream.write_all(answer.as_bytes()).unwrap();
        String::from_utf8(got).unwrap()
    });
    (url, handle)
}

fn http(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn project(name: &str, manifest: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("faults-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bynk.toml"), manifest).unwrap();
    dir
}

/// `bynk faults <args>` in `dir`: (success, stdout, stderr).
fn faults(dir: &Path, key: Option<&str>, args: &[&str]) -> (bool, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_bynk"));
    command.arg("faults").args(args).current_dir(dir);
    command.env_remove("BYNK_FAULTS_KEY");
    if let Some(key) = key {
        command.env("BYNK_FAULTS_KEY", key);
    }
    let out = command.output().expect("run bynk");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn the_list_comes_from_the_address_in_the_manifest() {
    let (url, server) = serve(http("200 OK", LIST));
    let dir = project("list", &format!("[faults]\nurl = \"{url}\"\n"));
    let (ok, out, err) = faults(&dir, Some("read-key"), &["--all", "--worker", "a&b"]);
    assert!(ok, "{err}");
    let request = server.join().unwrap();
    assert!(
        request.starts_with("GET /api/v1/faults?worker=a%26b&all=true HTTP/1.1"),
        "{request}"
    );
    assert!(
        request
            .to_lowercase()
            .contains("authorization: bearer read-key"),
        "{request}"
    );
    assert!(
        out.starts_with("2 faults of a&b at Shop staging\n"),
        "{out}"
    );
    assert!(
        out.contains("  12  BynkIntOverflow in shop.api GET /orders/:id\n     src/shop/api.bynk:19, 14 times, latest "),
        "{out}"
    );
    assert!(
        out.contains("  9  Bad [31m Name (ignored)\n     blog, once"),
        "{out}"
    );
    assert!(!out.contains('\u{1b}'), "a fault's text drove the terminal");
    assert!(!out.contains('\u{202e}'), "a fault's text reordered a line");
    assert!(out.contains("\nHeard from: shop-api "), "{out}");
}

#[test]
fn one_fault_shows_its_lines_and_sightings() {
    let (url, server) = serve(http("200 OK", ONE));
    let dir = project("one", "");
    let (ok, out, err) = faults(&dir, Some("k"), &["12", "--message", "--url", &url]);
    assert!(ok, "{err}");
    let request = server.join().unwrap();
    assert!(
        request.starts_with("GET /api/v1/faults/12?message=true "),
        "{request}"
    );
    for expected in [
        "BynkIntOverflow in shop.api GET /orders/:id\nOpen, 14 times since 2026-12-30T10:00:00.000Z",
        "\n  too large\n  by far\n",
        "  src/shop/api.bynk:19 total\n    https://git.example.com/abc1234/src/shop/api.bynk#L19\n",
        "Commit:  abc1234\n",
        "  2026-12-31T10:00:00.000Z  version v1  trace 0a\n",
    ] {
        assert!(out.contains(expected), "no {expected:?} in\n{out}");
    }
}

#[test]
fn an_empty_list_says_when_it_cannot_be_trusted() {
    let body = r#"{"site":"Shop","faults":[],"more":false,"workers":[],"troubles":[{"kind":"store","detail":"A fault in shop-api was not stored.","latest":"2026-12-31T10:00:00.000Z"}]}"#;
    let (url, server) = serve(http("200 OK", body));
    let (ok, out, err) = faults(&project("empty", ""), Some("k"), &["--url", &url]);
    assert!(ok, "{err}");
    server.join().unwrap();
    assert!(out.starts_with("Bynk Faults itself had trouble "), "{out}");
    assert!(out.contains("\nNo open faults at Shop\n"), "{out}");
    assert!(
        out.contains("No Worker has been heard from yet, so"),
        "{out}"
    );
}

#[test]
fn json_is_the_answer_itself() {
    let (url, server) = serve(http("200 OK", LIST));
    let (ok, out, err) = faults(
        &project("json", ""),
        Some("k"),
        &["--url", &url, "--format", "json"],
    );
    assert!(ok, "{err}");
    server.join().unwrap();
    let value: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["faults"][0]["id"], 12);
}

#[test]
fn a_refusal_says_what_to_do() {
    for (answer, args, expected) in [
        (http("401 Unauthorized", ""), vec![], "refused the key in `BYNK_FAULTS_KEY`"),
        (http("404 Not Found", ""), vec![], "the read-only API is off"),
        (http("404 Not Found", ""), vec!["7"], "has no fault 7"),
        (http("503 Service Unavailable", ""), vec![], "did not answer"),
        (http("200 OK", "<html>"), vec![], "is that its address?"),
        (http("200 OK", "{}"), vec![], "can't read"),
        (
            "HTTP/1.1 302 Found\r\nLocation: https://example.com/login\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
            vec![],
            "behind a sign-in page",
        ),
    ] {
        let (url, server) = serve(answer);
        let mut args = args;
        args.extend(["--url", &url]);
        let (ok, out, err) = faults(&project("refusal", ""), Some("secret-key"), &args);
        server.join().unwrap();
        assert!(!ok && out.is_empty(), "{out}");
        assert!(err.contains(expected), "no {expected:?} in {err}");
        assert!(!err.contains("secret-key"), "{err}");
    }
}

#[test]
fn it_asks_for_what_is_not_set() {
    let bare = project("bare", "");
    let (ok, _, err) = faults(&bare, Some("k"), &[]);
    assert!(!ok && err.contains("[faults]\n  url = "), "{err}");
    let (ok, _, err) = faults(&bare, None, &["--url", "https://faults.example.com"]);
    assert!(!ok && err.contains("set `BYNK_FAULTS_KEY`"), "{err}");
    let (ok, _, err) = faults(&bare, Some("k"), &["--url", "http://faults.example.com"]);
    assert!(!ok && err.contains("must start with `https://`"), "{err}");
    let path = project("path", "[faults]\nurl = \"https://faults.example.com/x\"\n");
    let (ok, _, err) = faults(&path, Some("k"), &[]);
    assert!(!ok && err.contains("only a scheme and a host"), "{err}");
}
