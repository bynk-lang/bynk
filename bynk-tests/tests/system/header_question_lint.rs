//! #2839 (Decision B): `headers.get("X")?` in an `HttpResult` handler lifts a
//! missing header to `404`; the warning says so and offers the `let … else`
//! rewrite that answers `400`. The behaviour of the rewrite on the wire is
//! pinned by the `2839_http_header_question_behaviour` positive fixture.
//!
//! The lint is a checker warning, so it is driven through the real
//! `bynk check` on a scratch project (the `--fix` flag applies its rewrite).
//!
//! #5179 (ruling (b) of #4992): the same lint covers `RequestQuery.get(…)` and
//! `RequestCookies.get(…)` under `?`, and `result.ok()?` where `result` is a `Result`, each with
//! its own code. `bearer()`, `clientIp()`, the `all` lists, a typed request record's `Option`
//! fields and a bare `.ok()` are not flagged.

use std::path::PathBuf;
use std::process::Command;

const CODE: &str = "bynk.http.header_question_not_found";
const QUERY_CODE: &str = "bynk.http.query_question_not_found";
const COOKIE_CODE: &str = "bynk.http.cookie_question_not_found";
const RESULT_OK_CODE: &str = "bynk.http.result_ok_question_not_found";

fn handler(body: &str) -> String {
    handler_with("headers: RequestHeaders", body)
}

/// A handler taking `params` (a request-input view), whose body is `body`.
fn handler_with(params: &str, body: &str) -> String {
    format!(
        "context demo.hooks\n\nfn find(k: String) -> Option[String] {{ None }}\n\nservice hooks from http {{\n  on GET(\"/e\") ({params}) -> Effect[HttpResult[String]] by v: Visitor {{\n{body}\n  }}\n}}\n"
    )
}

fn project(tag: &str, source: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bynk-2839-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src/demo")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/demo/hooks.bynk"), source).unwrap();
    dir
}

fn check(dir: &PathBuf, fix: bool) -> (bool, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"));
    cmd.arg("check").arg(dir).args(["--format", "short"]);
    if fix {
        cmd.arg("--fix");
    }
    let out = cmd.output().expect("bynk check runs");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.success(), s)
}

const FLAGGED: &str = "    let event = headers.get(\"X-Event\")?\n    Ok(event)";

#[test]
fn a_header_question_in_an_http_handler_is_a_warning() {
    let dir = project("warn", &handler(FLAGGED));
    let (ok, out) = check(&dir, false);
    assert!(ok, "a warning never fails the check:\n{out}");
    assert!(out.contains(&format!("warning[{CODE}]")), "{out}");
}

#[test]
fn the_fix_rewrites_to_a_let_else_that_answers_400() {
    let dir = project("fix", &handler(FLAGGED));
    let (ok, out) = check(&dir, true);
    assert!(ok, "{out}");
    let fixed = std::fs::read_to_string(dir.join("src/demo/hooks.bynk")).unwrap();
    assert!(
        fixed.contains(
            "let Some(event) = headers.get(\"X-Event\") else { BadRequest(\"missing X-Event\") }"
        ),
        "{fixed}"
    );
    let (ok, again) = check(&dir, false);
    assert!(
        ok && !again.contains(CODE),
        "the fixed handler is clean:\n{again}"
    );
}

#[test]
fn a_header_question_that_is_not_a_plain_let_is_flagged_without_a_fix() {
    let dir = project("nested", &handler("    Ok(headers.get(\"X-Event\")?)"));
    let (_, out) = check(&dir, true);
    assert!(out.contains(CODE), "still reported after --fix:\n{out}");
    let src = std::fs::read_to_string(dir.join("src/demo/hooks.bynk")).unwrap();
    assert!(
        src.contains("headers.get(\"X-Event\")?"),
        "left untouched: {src}"
    );
}

#[test]
fn question_on_a_non_header_option_is_not_flagged() {
    let dir = project(
        "other",
        &handler("    let stored = find(\"k\")\n    let x = stored?\n    Ok(x)"),
    );
    let (ok, out) = check(&dir, false);
    assert!(ok, "{out}");
    assert!(!out.contains(CODE), "{out}");
}

// ---- #5179: the same lint on query, cookies and `result.ok()?` ----

const QUERY_FLAGGED: &str = "    let page = query.get(\"page\")?\n    Ok(page)";
const COOKIE_FLAGGED: &str = "    let theme = cookies.get(\"theme\")?\n    Ok(theme)";
const RESULT_FLAGGED: &str =
    "    let r: Result[String, String] = Ok(\"v\")\n    let v = r.ok()?\n    Ok(v)";

#[test]
fn a_query_question_in_an_http_handler_is_a_warning_with_a_400_fix() {
    let dir = project("query", &handler_with("query: RequestQuery", QUERY_FLAGGED));
    let (ok, out) = check(&dir, false);
    assert!(ok, "a warning never fails the check:\n{out}");
    assert!(out.contains(&format!("warning[{QUERY_CODE}]")), "{out}");
    let (ok, out) = check(&dir, true);
    assert!(ok, "{out}");
    let fixed = std::fs::read_to_string(dir.join("src/demo/hooks.bynk")).unwrap();
    assert!(
        fixed
            .contains("let Some(page) = query.get(\"page\") else { BadRequest(\"missing page\") }"),
        "{fixed}"
    );
    let (ok, again) = check(&dir, false);
    assert!(
        ok && !again.contains(QUERY_CODE),
        "the fixed handler is clean:\n{again}"
    );
}

#[test]
fn a_cookie_question_in_an_http_handler_is_a_warning_with_a_400_fix() {
    let dir = project(
        "cookie",
        &handler_with("cookies: RequestCookies", COOKIE_FLAGGED),
    );
    let (ok, out) = check(&dir, false);
    assert!(ok, "a warning never fails the check:\n{out}");
    assert!(out.contains(&format!("warning[{COOKIE_CODE}]")), "{out}");
    let (ok, out) = check(&dir, true);
    assert!(ok, "{out}");
    let fixed = std::fs::read_to_string(dir.join("src/demo/hooks.bynk")).unwrap();
    assert!(
        fixed.contains(
            "let Some(theme) = cookies.get(\"theme\") else { BadRequest(\"missing theme\") }"
        ),
        "{fixed}"
    );
    let (ok, again) = check(&dir, false);
    assert!(
        ok && !again.contains(COOKIE_CODE),
        "the fixed handler is clean:\n{again}"
    );
}

#[test]
fn a_result_ok_question_in_an_http_handler_is_a_warning_with_no_fix() {
    let dir = project("resultok", &handler(RESULT_FLAGGED));
    let (ok, out) = check(&dir, false);
    assert!(ok, "a warning never fails the check:\n{out}");
    assert!(out.contains(&format!("warning[{RESULT_OK_CODE}]")), "{out}");
    // The status an error deserves is the author's to choose, so there is nothing to apply.
    let (_, out) = check(&dir, true);
    assert!(
        out.contains(RESULT_OK_CODE),
        "still reported after --fix:\n{out}"
    );
    let src = std::fs::read_to_string(dir.join("src/demo/hooks.bynk")).unwrap();
    assert!(src.contains("r.ok()?"), "left untouched: {src}");
}

#[test]
fn the_other_accessors_and_a_bare_ok_are_not_flagged() {
    // `all` is a list, `bearer()` and `clientIp()` are not request values a missing client answers
    // `400` for, and a bare `.ok()` is the deliberate discard of an error.
    let bearer = project(
        "bearer",
        &handler("    let t = headers.bearer()?\n    Ok(t)"),
    );
    let (ok, out) = check(&bearer, false);
    assert!(ok, "{out}");
    for code in [CODE, QUERY_CODE, COOKIE_CODE, RESULT_OK_CODE] {
        assert!(
            !out.contains(code),
            "bearer() is not flagged ({code}):\n{out}"
        );
    }
    let bare = project(
        "bareok",
        &handler(
            "    let r: Result[String, String] = Ok(\"v\")\n    let o = r.ok()\n    match o {\n      Some(v) => Ok(v),\n      None => BadRequest(\"no\"),\n    }",
        ),
    );
    let (ok, out) = check(&bare, false);
    assert!(ok, "{out}");
    assert!(
        !out.contains(RESULT_OK_CODE),
        "a bare `.ok()` is not flagged:\n{out}"
    );
}

#[test]
fn a_query_or_cookie_question_outside_an_http_result_handler_is_not_flagged() {
    // `?` lifts into `Option` here, where `None` returns `None`, not a `404`.
    let dir = project(
        "optionfn",
        "context demo.hooks\n\nfn page(query: RequestQuery) -> Option[String] {\n  let p = query.get(\"page\")?\n  Some(p)\n}\n\nservice hooks from http {\n  on GET(\"/e\") () -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"x\")\n  }\n}\n",
    );
    let (_, out) = check(&dir, false);
    assert!(!out.contains(QUERY_CODE), "{out}");
}
