//! #3927 (typed HTML, slice 3): `bynk check --unsafe-html` lists every `Html.unsafe` call the
//! build compiles, the project's own first and then each dependency by name, each with its file,
//! line and reason. Drives the real CLI against `behaviour/3927_unsafe_html_listing`, whose
//! dependency `acme/markdown` calls `Html.unsafe` too.

use std::path::PathBuf;
use std::process::Command;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/3927_unsafe_html_listing")
}

fn run(extra: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(fixture())
        .args(extra)
        .output()
        .expect("run bynk check");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn the_listing_groups_calls_by_package_with_the_project_first() {
    let (ok, stdout, stderr) = run(&["--unsafe-html"]);
    // Paths print as the platform writes them.
    let stdout = stdout.replace('\\', "/");
    assert!(ok, "the fixture checks clean:\n{stderr}");
    assert!(
        stdout.starts_with("2 `Html.unsafe` calls in this build\n"),
        "{stdout}"
    );
    let own = stdout
        .find("this project\n")
        .expect("the project's own group");
    let dependency = stdout
        .find("acme/markdown\n")
        .expect("the dependency's group");
    assert!(
        own < dependency,
        "the project's own calls come first:\n{stdout}"
    );
    assert!(
        stdout.contains("src/t/page.bynk:9:2: \"a note the editor wrote, sanitised upstream\""),
        "{stdout}"
    );
    assert!(
        stdout.contains("render.bynk:9:2: \"markdown rendered by this package's own renderer\""),
        "{stdout}"
    );
}

#[test]
fn a_plain_check_prints_no_listing() {
    let (ok, stdout, _) = run(&[]);
    assert!(ok);
    assert!(!stdout.contains("Html.unsafe"), "{stdout}");
}

#[test]
fn the_listing_conflicts_with_fix_and_emit() {
    for flag in ["--fix", "--emit", "--each"] {
        let (ok, _, stderr) = run(&["--unsafe-html", flag]);
        assert!(!ok, "{flag} with --unsafe-html is refused");
        assert!(stderr.contains("cannot be used with"), "{flag}: {stderr}");
    }
}

fn hint_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/3927_unsafe_literal_hint")
}

/// `Html.unsafe("<literal>", …)` is a hint, `bynk.html.unsafe_literal`, which offers `html"…"` as a
/// machine-applicable fix only when the literal is a valid fragment (a literal that ends inside a
/// tag is not).
#[test]
fn a_literal_passed_to_unsafe_is_a_hint_with_a_fix_when_it_is_a_valid_fragment() {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(hint_fixture())
        .args(["--format", "ndjson"])
        .output()
        .expect("run bynk check");
    assert!(out.status.success(), "a hint does not fail the check");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let hints: Vec<&str> = stdout
        .lines()
        .filter(|l| l.contains("bynk.html.unsafe_literal"))
        .collect();
    assert_eq!(hints.len(), 2, "one hint per literal:\n{stdout}");
    assert!(
        hints[0].contains(r#""applicability":"machine""#),
        "{}",
        hints[0]
    );
    assert!(
        hints[0].contains(r#""replacement":"html\"<p class=\\\"ok\\\">Saved</p>\"""#),
        "the fix writes the literal as a fragment: {}",
        hints[0]
    );
    assert!(
        hints[1].contains(r#""fixes":[]"#),
        "a literal that is not a fragment gets no fix: {}",
        hints[1]
    );
}

/// `bynk check --fix=bynk.html.unsafe_literal` applies the fix to the literal that is a fragment.
#[test]
fn the_fix_rewrites_the_literal_and_leaves_the_one_that_is_not_a_fragment() {
    let dir = std::env::temp_dir().join(format!("bynk-unsafe-literal-fix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    copy(&hint_fixture(), &dir);
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(&dir)
        .arg("--fix=bynk.html.unsafe_literal")
        .output()
        .expect("run bynk check --fix");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let fixed = std::fs::read_to_string(dir.join("src/t/page.bynk")).unwrap();
    assert!(
        fixed.contains(r#"html"<p class=\"ok\">Saved</p>""#),
        "{fixed}"
    );
    assert!(
        fixed.contains(r#"Html.unsafe("<a href=\"/x\"", "a tag the next fragment closes")"#),
        "{fixed}"
    );
}

fn copy(from: &std::path::Path, to: &std::path::Path) {
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let dest = to.join(entry.file_name());
        if entry.path().is_dir() {
            std::fs::create_dir_all(&dest).unwrap();
            copy(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

/// A dependency that calls `Html.unsafe` compiles only in a project that allows `bynk.html.typed`:
/// the gate is the root project's, so the dependency's call is as experimental as the project's.
#[test]
fn a_dependency_that_uses_it_needs_the_projects_gate() {
    let dir = std::env::temp_dir().join(format!("bynk-unsafe-gate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    copy(&fixture(), &dir);
    let manifest = std::fs::read_to_string(dir.join("bynk.toml")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        manifest.replace("[unstable]\nallow = [\"bynk.html.typed\"]\n", ""),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(&dir)
        .output()
        .expect("run bynk check");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    // #5632: refused at the project's own entry for the package, which shows the use.
    let refused = stderr
        .split("[bynk.stability.experimental]")
        .find(|error| error.contains("the package `acme/markdown` uses `bynk.html.typed`"));
    assert!(
        refused.is_some_and(|error| error.contains("bynk.toml:") && error.contains("render.bynk:")),
        "the dependency's own use is refused:\n{stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn blocked_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/3927_csp_blocked_listing")
}

fn run_blocked(extra: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(blocked_fixture())
        .arg("--unsafe-html")
        .args(extra)
        .output()
        .expect("run bynk check");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// [`run_blocked`], with the platform's path separators written as `/`, for the text forms. (Not for
/// JSON, where a backslash is an escape.)
fn run_blocked_text(extra: &[&str]) -> (bool, String, String) {
    let (ok, stdout, stderr) = run_blocked(extra);
    (ok, stdout.replace('\\', "/"), stderr)
}

/// #3927 (slice 8b): the second section lists what a `csp: computed` service's pages hold that its
/// policy blocks, in the pages of its unit and the commons it uses, grouped by service.
#[test]
fn the_listing_names_what_a_computed_policy_blocks() {
    let (ok, stdout, stderr) = run_blocked_text(&[]);
    assert!(ok, "the fixture checks clean:\n{stderr}");
    assert!(
        stdout.contains("8 constructs blocked by `csp: computed` in this build"),
        "{stdout}"
    );
    let group = stdout.find("\nt.web.site\n").expect("the service's group");
    let section = &stdout[group..];
    for (place, what) in [
        ("embeds/page.html:5:2", "a `<base href>`"),
        ("embeds/page.html:7:2", "inline speculation rules"),
        ("embeds/page.html:9:1", "a `style` attribute"),
        ("embeds/page.html:10:2", "the event handler `onclick`"),
        ("embeds/page.html:11:2", "an `<object>` element"),
        (
            "src/t/page.bynk:12:2",
            "a `style` attribute in an `html\"…\"` fragment",
        ),
        (
            "src/t/page.bynk:12:2",
            "a `style` attribute in an `html\"…\"` fragment",
        ),
        (
            "src/t/page.bynk:16:2",
            "`Html.unsafe` markup, which the compiler does not read",
        ),
    ] {
        let line = section
            .lines()
            .find(|l| l.contains(place))
            .unwrap_or_else(|| panic!("{place} is listed:\n{stdout}"));
        assert!(line.contains(what), "{place}: {line}");
    }
    // The commons no computed service uses, and the service with no computed policy, add nothing.
    assert!(!stdout.contains("other.bynk"), "{stdout}");
    assert!(!stdout.contains("t.plain"), "{stdout}");
    // What the compiler hashes is not blocked: the page's own script and style are not listed.
    assert!(!stdout.contains("<script>"), "{stdout}");
}

/// The same sites in the `--format short` form: one `path:line:col: …` line each, no headings.
#[test]
fn the_blocked_section_has_a_short_form() {
    let (ok, stdout, stderr) = run_blocked_text(&["--format", "short"]);
    assert!(ok, "{stderr}");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.len(),
        9,
        "one Html.unsafe call and eight blocked: {stdout}"
    );
    assert!(
        lines[0].contains("src/t/page.bynk:16:2: unsafe-html: "),
        "{}",
        lines[0]
    );
    assert!(
        lines.iter().any(
            |l| l.contains("embeds/page.html:10:2: csp-blocked[event_handler]: ")
                && l.ends_with("(t.web.site)")
        ),
        "{stdout}"
    );
    assert!(
        lines.iter().all(|l| !l.is_empty() && !l.ends_with(':')),
        "{stdout}"
    );
}

/// And as one JSON document, both lists in it.
#[test]
fn the_blocked_section_has_a_json_form() {
    let (ok, stdout, stderr) = run_blocked(&["--format", "json"]);
    assert!(ok, "{stderr}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).expect("one JSON document");
    assert_eq!(
        doc["unsafe_html"].as_array().map(Vec::len),
        Some(1),
        "{stdout}"
    );
    let blocked = doc["csp_blocked"].as_array().expect("a list");
    assert_eq!(blocked.len(), 8, "{stdout}");
    let kinds: std::collections::BTreeSet<&str> =
        blocked.iter().filter_map(|b| b["kind"].as_str()).collect();
    for kind in [
        "base_href",
        "speculation_rules",
        "style_attribute",
        "event_handler",
        "plugin",
        "unsafe_html",
    ] {
        assert!(kinds.contains(kind), "{kind}: {stdout}");
    }
    assert!(
        blocked.iter().all(|b| b["service"] == "t.web.site"),
        "{stdout}"
    );
    assert!(
        blocked
            .iter()
            .all(|b| b["line"].as_u64().is_some_and(|l| l > 0)),
        "{stdout}"
    );
}

/// Two constructs of one kind in one fragment share the literal's position and are still two
/// constructs: the fixture's fragment holds two `style` attributes, and both are listed.
#[test]
fn two_constructs_in_one_fragment_are_two_rows() {
    let (ok, stdout, stderr) = run_blocked_text(&[]);
    assert!(ok, "{stderr}");
    let rows = stdout
        .lines()
        .filter(|l| {
            l.contains("src/t/page.bynk:12:2: a `style` attribute in an `html\"…\"` fragment")
        })
        .count();
    assert_eq!(rows, 2, "{stdout}");
}

/// `--format ndjson` is refused with `--unsafe-html`: the listing is one document.
#[test]
fn ndjson_is_refused_with_the_listing() {
    let (ok, stdout, stderr) = run_blocked(&["--format", "ndjson"]);
    assert!(!ok);
    assert!(stdout.is_empty(), "{stdout}");
    assert!(
        stderr.contains("`--format ndjson` is not available with `--unsafe-html`"),
        "{stderr}"
    );
}

/// A project with no `csp: computed` service has nothing blocked, and says so.
#[test]
fn a_project_with_no_computed_policy_lists_nothing_blocked() {
    let (ok, stdout, stderr) = run(&["--unsafe-html"]);
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains("no `style` attribute, event handler, `<base href>`, plugin element, inline speculation rules or `Html.unsafe` call in the pages of a `csp: computed` service"),
        "{stdout}"
    );
}

fn cross_origin_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/4744_csp_cross_origin_listing")
}

fn run_cross_origin(extra: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .arg("check")
        .arg(cross_origin_fixture())
        .arg("--unsafe-html")
        .args(extra)
        .output()
        .expect("run bynk check");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// #4744: a computed policy's `script-src 'self'` and `style-src 'self'` refuse a script or a stylesheet
/// from another origin, so the second section lists them with the others, each at its tag: a stylesheet, a
/// `modulepreload`, a `<script src>` (an absolute URL, a protocol-relative one and a `data:` one), a
/// `javascript:` URL, and a load in an `html"…"` fragment.
#[test]
fn the_listing_names_the_loads_from_another_origin() {
    let (ok, stdout, stderr) = run_cross_origin(&[]);
    let stdout = stdout.replace('\\', "/");
    assert!(ok, "the fixture checks clean:\n{stderr}");
    assert!(
        stdout.contains("6 constructs blocked by `csp: computed` in this build"),
        "{stdout}"
    );
    let group = stdout.find("\nt.web.site\n").expect("the service's group");
    let section = &stdout[group..];
    for (place, what) in [
        (
            "embeds/page.html:5:2",
            "a stylesheet loaded from outside the page's origin, `https://fonts.example/app.css`",
        ),
        (
            "embeds/page.html:7:2",
            "a script loaded from outside the page's origin, `//cdn.example/app.mjs`",
        ),
        (
            "embeds/page.html:9:2",
            "a script loaded from outside the page's origin, `https://cdn.example/lib.js`",
        ),
        ("embeds/page.html:14:2", "a `javascript:` URL in `href`"),
        (
            "embeds/page.html:18:2",
            "a script loaded from outside the page's origin, `data:text/javascript,run()`",
        ),
        (
            "src/t/page.bynk:13:2",
            "a script loaded from outside the page's origin, `https://widgets.example/w.js` in an `html\"…\"` fragment",
        ),
    ] {
        let line = section
            .lines()
            .find(|l| l.contains(place))
            .unwrap_or_else(|| panic!("{place} is listed:\n{stdout}"));
        assert!(line.contains(what), "{place}: {line}");
    }
}

/// What a computed policy allows, or has no directive for, is not listed: a stylesheet and a script from
/// the page's own origin, in every relative form; an icon, a link, an image and a script that is data from
/// elsewhere; and the same loads in a service with no computed policy.
#[test]
fn a_load_from_the_pages_own_origin_is_not_listed() {
    let (ok, stdout, stderr) = run_cross_origin(&[]);
    assert!(ok, "{stderr}");
    // A listed URL is quoted whole, so a relative one is looked for quoted (`/w.js` is also the end of
    // the `https://widgets.example/w.js` that is listed).
    for same_origin in [
        "`/static/app.css`",
        "`/static/app.js`",
        "`app.js`",
        "`/w.js`",
        "favicon.ico",
        "elsewhere.example",
        "logo.png",
        "data.json",
        "other.js",
    ] {
        assert!(!stdout.contains(same_origin), "{same_origin}:\n{stdout}");
    }
    assert!(!stdout.contains("t.plain"), "{stdout}");
}

/// The `--format short` form: one `path:line:col: csp-blocked[kind]: …` line per site, the three kinds
/// by their stable words.
#[test]
fn the_loads_have_a_short_form() {
    let (ok, stdout, stderr) = run_cross_origin(&["--format", "short"]);
    assert!(ok, "{stderr}");
    let stdout = stdout.replace('\\', "/");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 6, "{stdout}");
    for (place, kind) in [
        ("embeds/page.html:5:2", "cross_origin_stylesheet"),
        ("embeds/page.html:7:2", "cross_origin_script"),
        ("embeds/page.html:9:2", "cross_origin_script"),
        ("embeds/page.html:14:2", "javascript_url"),
        ("embeds/page.html:18:2", "cross_origin_script"),
        ("src/t/page.bynk:13:2", "cross_origin_script"),
    ] {
        assert!(
            lines
                .iter()
                .any(|l| l.contains(&format!("{place}: csp-blocked[{kind}]: "))
                    && l.ends_with("(t.web.site)")),
            "{place} {kind}:\n{stdout}"
        );
    }
}

/// And in the JSON form, each with its stable `kind`, its file, line and column, and its service.
#[test]
fn the_loads_have_a_json_form() {
    let (ok, stdout, stderr) = run_cross_origin(&["--format", "json"]);
    assert!(ok, "{stderr}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).expect("one JSON document");
    let blocked = doc["csp_blocked"].as_array().expect("a list");
    assert_eq!(blocked.len(), 6, "{stdout}");
    let count = |kind: &str| blocked.iter().filter(|b| b["kind"] == kind).count();
    assert_eq!(count("cross_origin_script"), 4, "{stdout}");
    assert_eq!(count("cross_origin_stylesheet"), 1, "{stdout}");
    assert_eq!(count("javascript_url"), 1, "{stdout}");
    for b in blocked {
        assert_eq!(b["service"], "t.web.site", "{stdout}");
        assert!(b["line"].as_u64().is_some_and(|l| l > 0), "{stdout}");
        assert!(b["column"].as_u64().is_some_and(|c| c > 0), "{stdout}");
        assert!(
            b["file"]
                .as_str()
                .is_some_and(|f| f.ends_with(".html") || f.ends_with(".bynk")),
            "{stdout}"
        );
    }
}
