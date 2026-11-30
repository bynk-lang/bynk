//! #3927 (typed HTML, closing audit): a real browser against a page served under `csp: computed`.
//!
//! The `computed_csp` tests hash the page's inline code with the platform's SHA-256 and compare it with
//! the header. This proves what only a browser can: that Chromium, given that header, **runs** the
//! hashed inline script and fragment script and applies the hashed style, and **refuses** what the
//! policy does not list: a static `style="…"` attribute, a static `onclick`, and a `<script>` inside
//! `Html.unsafe` markup. The test rewrites the template with CRLF line endings, as a user's file on
//! Windows may have, so the page runs only if the hashes are the LF ones a browser computes.
//!
//! Skips loudly when there is no `tsc`, `node` or Playwright, and `BYNK_REQUIRE_BROWSER=1` (set in
//! CI) turns the skip into a failure, as `sse_browser` does. Playwright finds its Chromium through
//! `PLAYWRIGHT_BROWSERS_PATH`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_BROWSER";

const TSCONFIG_JSON: &str = r#"{
  "compilerOptions": {
    "module": "Node16",
    "moduleResolution": "node16",
    "target": "ES2022",
    "strict": true,
    "skipLibCheck": true,
    "outDir": "js",
    "rootDir": ".",
    "lib": ["ES2022", "DOM"]
  },
  "include": ["**/*.ts"],
  "exclude": ["js"]
}
"#;

/// Serves the built worker over HTTP and loads two of its pages in Chromium, printing one JSON line of
/// what each page did and which policy violations the browser reported.
const DRIVER_MJS: &str = r##"
import http from "node:http";
import { createRequire } from "node:module";
import worker from "./js/workers/t-web/index.js";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright");

const WAIT_MS = 90000;
const server = http.createServer(async (req, res) => {
  const origin = `http://${req.headers.host}`;
  const response = await worker.fetch(new Request(origin + req.url, { method: req.method, headers: req.headers }), {});
  res.writeHead(response.status, Object.fromEntries(response.headers));
  res.end(Buffer.from(await response.arrayBuffer()));
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const base = `http://127.0.0.1:${server.address().port}`;

const browser = await chromium.launch({ timeout: WAIT_MS });
try {
  const context = await browser.newContext();
  // Every policy violation the page reports, recorded from the first script on.
  await context.addInitScript(() => {
    window.__violations = [];
    document.addEventListener("securitypolicyviolation", (e) => {
      window.__violations.push(e.effectiveDirective);
    });
  });

  const visit = async (path, interact) => {
    const tab = await context.newPage();
    const consoleErrors = [];
    tab.on("console", (m) => { if (m.type() === "error") consoleErrors.push(m.text()); });
    const response = await tab.goto(base + path, { timeout: WAIT_MS, waitUntil: "load" });
    const header = response.headers()["content-security-policy"] ?? null;
    if (interact) await interact(tab);
    // A violation is dispatched as a task of its own: let them all arrive.
    await tab.waitForTimeout(500);
    const seen = await tab.evaluate(() => ({
      ran: document.documentElement.dataset.ran ?? null,
      fragment: document.documentElement.dataset.fragment ?? null,
      clicked: document.documentElement.dataset.clicked ?? null,
      pwned: window.__pwned ?? null,
      styledColor: document.getElementById("styled")?.style ? getComputedStyle(document.getElementById("styled")).color : null,
      attrColor: document.getElementById("attr") ? getComputedStyle(document.getElementById("attr")).color : null,
      violations: window.__violations.slice().sort(),
    }));
    await tab.close();
    return { header, consoleErrors, ...seen };
  };

  const home = await visit("/", (tab) => tab.click("#handler"));
  const unsafe = await visit("/unsafe");
  console.log("RESULT " + JSON.stringify({ home, unsafe }));
} finally {
  await browser.close();
  server.close();
}
process.exit(0);
"##;

fn tool_exists(name: &str) -> bool {
    let finder = if cfg!(windows) { "where" } else { "which" };
    Command::new(finder)
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn skip(why: &str) {
    eprintln!("\n!!! COMPUTED CSP BROWSER VERIFICATION SKIPPED !!!\n{why}\n");
    if std::env::var(REQUIRE_ENV).is_ok() {
        panic!("{REQUIRE_ENV} is set but {why}");
    }
}

fn run(program: &str, args: &[&str], cwd: &Path) -> (bool, String) {
    let output = match Command::new(program).args(args).current_dir(cwd).output() {
        Ok(o) => o,
        Err(e) => return (false, format!("could not launch {program}: {e}")),
    };
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn a_browser_runs_what_a_computed_policy_lists_and_refuses_the_rest() {
    if !tool_exists("node") {
        return skip("`node` is not on PATH");
    }
    if !tool_exists("tsc") {
        return skip("no `tsc` on PATH");
    }
    let (has_playwright, _) = run(
        "node",
        &["-e", "require('playwright').chromium"],
        Path::new("."),
    );
    if !has_playwright {
        return skip("Playwright is not installed (set NODE_PATH to its node_modules)");
    }

    let tmp = std::env::temp_dir().join(format!("bynk-csp-browser-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let project = tmp.join("project");
    let fixture: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/3927_computed_csp_browser");
    copy_tree(&fixture, &project);
    // The repository stores the template with LF (`.gitattributes`), so rewrite it to CRLF here, as a
    // user's file on Windows may be. The policy hashes what a browser reads, which is the LF text, so
    // the page must still run.
    let page = project.join("embeds/page.html");
    let lf = fs::read_to_string(&page).unwrap();
    assert!(!lf.contains('\r'), "the fixture is stored with LF endings");
    fs::write(&page, lf.replace('\n', "\r\n")).unwrap();

    let paths =
        bynk_driver::project::try_read_project_paths(&project).expect("well-formed manifest");
    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_split(project, paths)
            .target(bynk_driver::project::BuildTarget::Workers),
    )
    .map_err(bynk_driver::project::ProjectFailure::flatten)
    .expect("the computed-CSP browser fixture must compile");
    let built = tmp.join("built");
    for (path, doc) in &out.artefacts.docs {
        if path.to_string_lossy() == "tsconfig.json" {
            continue;
        }
        let target = built.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, doc.text()).unwrap();
    }
    fs::write(built.join("tsconfig.json"), TSCONFIG_JSON).unwrap();
    fs::write(built.join("driver.mjs"), DRIVER_MJS).unwrap();
    fs::write(built.join("package.json"), r#"{"type":"module"}"#).unwrap();

    let (ok, log) = run("tsc", &["--project", "tsconfig.json"], &built);
    assert!(ok, "the built worker must compile:\n{log}");
    let (ran, log) = run("node", &["driver.mjs"], &built);
    assert!(ran, "the browser driver must run:\n{log}");
    let line = log
        .lines()
        .find_map(|l| l.strip_prefix("RESULT "))
        .unwrap_or_else(|| panic!("the driver printed no result:\n{log}"));
    let seen: serde_json::Value = serde_json::from_str(line).unwrap();
    let home = &seen["home"];
    let unsafe_page = &seen["unsafe"];

    // The policy the browser was given is the computed one.
    let header = home["header"].as_str().expect("the page has a policy");
    assert!(header.starts_with("script-src 'self' 'sha256-"), "{header}");
    assert!(header.contains("style-src 'self' 'sha256-"), "{header}");

    // What the policy lists runs: the template's inline script (read from a CRLF file), the fragment's
    // script, and the template's inline style.
    assert_eq!(home["ran"], "yes", "the hashed inline script runs: {log}");
    assert_eq!(
        home["fragment"], "yes",
        "the hashed fragment script runs: {log}"
    );
    assert_eq!(
        home["styledColor"], "rgb(0, 128, 0)",
        "the hashed inline style applies: {log}"
    );

    // What it does not list is refused: the `onclick` did not run, the `style` attribute did not apply,
    // and the browser said so, with nothing refused among the hashed code.
    assert_eq!(
        home["clicked"],
        serde_json::Value::Null,
        "the handler is blocked: {log}"
    );
    assert_ne!(
        home["attrColor"], "rgb(255, 0, 0)",
        "the style attribute is blocked: {log}"
    );
    assert_eq!(
        home["violations"],
        serde_json::json!(["script-src-attr", "style-src-attr"]),
        "exactly the handler and the attribute are refused, and no hashed script or style is: {log}"
    );
    // Only CSP refusals count: an unrelated console error (a favicon 404, say) is not this test's.
    let refusals = home["consoleErrors"]
        .as_array()
        .map(|errors| {
            errors
                .iter()
                .filter(|e| {
                    e.as_str()
                        .is_some_and(|m| m.contains("Content Security Policy"))
                })
                .count()
        })
        .unwrap_or(0);
    assert_eq!(refusals, 2, "the console reports the two refusals: {log}");

    // Markup passed to `Html.unsafe` carries a script with no hash, so it does not run.
    assert_eq!(
        unsafe_page["pwned"],
        serde_json::Value::Null,
        "an Html.unsafe script is blocked: {log}"
    );
    assert_eq!(
        unsafe_page["violations"],
        serde_json::json!(["script-src-elem"]),
        "the browser refuses the unlisted script: {log}"
    );
    let _ = fs::remove_dir_all(&tmp);
}
