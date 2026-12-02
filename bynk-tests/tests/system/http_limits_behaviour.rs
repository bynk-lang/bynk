//! v0.142 (ADR 0165): behavioural proof that request body-size limits work when a
//! `from http` service is *run* — dispatched through the emitted Workers `fetch`
//! in-process (there is no separate bundle-mode router, ADR 0159 D9). Compiles
//! the `300_http_limits` fixture, then a Node driver drives real `Request`s and
//! asserts the wire behaviour:
//!   - a `POST` whose `Content-Length` exceeds the effective cap is rejected with
//!     a `413` `{ kind: "PayloadTooLarge" }` and the body is *not* processed (an
//!     oversized malformed body still yields `413`, never `400`);
//!   - a `POST` within the cap succeeds normally;
//!   - the `@limit` route uses its own (larger) cap, not the service default — a
//!     body the service default would reject is accepted there;
//!   - a cross-origin oversized `POST`'s `413` still carries
//!     `Access-Control-Allow-Origin` (CORS-stamped so the browser can read it);
//!   - the capless `GET` is unaffected.
//!
//! Like the tsc-verification stage, this skips loudly when no TypeScript
//! toolchain is available; `BYNK_REQUIRE_TSC=1` turns the skip into a failure.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

fn base_command(program: &str) -> Command {
    if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(program);
        c
    } else {
        Command::new(program)
    }
}

fn tool_exists(name: &str) -> bool {
    let finder = if cfg!(windows) { "where" } else { "which" };
    base_command(finder)
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn discover_tsc() -> Option<(String, Vec<String>)> {
    if tool_exists("tsc") {
        return Some(("tsc".to_string(), vec![]));
    }
    if tool_exists("npx") {
        return Some((
            "npx".to_string(),
            vec![
                "--yes".to_string(),
                "-p".to_string(),
                format!("typescript@{}", bynk_emit::TYPESCRIPT_MAJOR_TESTED),
                "tsc".to_string(),
            ],
        ));
    }
    None
}

fn run(program: &str, prefix: &[String], args: &[&str], cwd: &Path) -> (bool, String) {
    let mut cmd = base_command(program);
    for p in prefix {
        cmd.arg(p);
    }
    for a in args {
        cmd.arg(a);
    }
    cmd.current_dir(cwd);
    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) => return (false, format!("could not launch {program}: {e}")),
    };
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

const DRIVER_TS: &str = r#"
import worker from "./workers/api/index.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) {
    throw new Error(`assertion failed: ${msg}`);
  }
}

// A dependency-free `from http` service composes against an empty Env.
const env = {} as never;
const ORIGIN = "https://app.example.com";

// The service default cap is 1 MiB (1_048_576); the `@limit` route on `/bulk`
// overrides it to 25 MiB (26_214_400). A declared Content-Length of 2 MiB sits
// between the two: the service default rejects it, the override accepts it. The
// guard reads the *declared* `Content-Length` (exactly what a client sends), so
// the test sets that header explicitly rather than allocating a real 2 MiB body.
const OVER_DEFAULT_CL = "2000000"; // 2_000_000: > 1 MiB, < 25 MiB.
const WITHIN = "hello";

// A POST with an explicit `content-length` header and a JSON string body. The
// declared length drives the ceiling guard; the body drives the handler.
function post(
  path: string,
  bodyStr: string,
  contentLength: string,
  headers?: Record<string, string>,
): Request {
  return new Request(`https://x.test${path}`, {
    method: "POST",
    body: JSON.stringify(bodyStr),
    headers: {
      "content-type": "application/json",
      "content-length": contentLength,
      ...(headers ?? {}),
    },
  });
}

async function main(): Promise<void> {
  // --- A POST within the service default cap succeeds normally. ---
  let r = await worker.fetch(post("/upload", WITHIN, "100"), env);
  assert(r.status === 201, `POST /upload within the cap is 201 (got ${r.status})`);
  assert((await r.json()) === WITHIN, "POST /upload echoes the accepted body");

  // --- A POST whose Content-Length exceeds the service default cap is 413. ---
  const big = await worker.fetch(post("/upload", WITHIN, OVER_DEFAULT_CL), env);
  assert(big.status === 413, `an oversized POST /upload is 413 (got ${big.status})`);
  const payload = (await big.json()) as { kind?: string };
  assert(payload.kind === "PayloadTooLarge", "the 413 body is `{ kind: PayloadTooLarge }`");

  // --- The body is NOT processed: an oversized *malformed* body still 413s.
  //     Were the guard not ahead of the read, request.json() would 400. ---
  const malformed = new Request("https://x.test/upload", {
    method: "POST",
    body: "not json", // would 400 if the handler ever read it.
    headers: { "content-type": "application/json", "content-length": OVER_DEFAULT_CL },
  });
  r = await worker.fetch(malformed, env);
  assert(
    r.status === 413,
    `an oversized malformed body is 413, not 400 — the body is never read (got ${r.status})`,
  );

  // --- The @limit route uses its own (larger) cap, not the service default:
  //     the same declared length the default rejects is accepted on /bulk. ---
  r = await worker.fetch(post("/bulk", WITHIN, OVER_DEFAULT_CL), env);
  assert(
    r.status === 201,
    `POST /bulk accepts a length over the service default via its @limit override (got ${r.status})`,
  );

  // --- A cross-origin oversized 413 still carries Access-Control-Allow-Origin. ---
  r = await worker.fetch(post("/upload", WITHIN, OVER_DEFAULT_CL, { origin: ORIGIN }), env);
  assert(r.status === 413, "the cross-origin oversized POST is 413");
  assert(
    r.headers.get("access-control-allow-origin") === ORIGIN,
    "the 413 is CORS-stamped so the browser can read it",
  );

  // --- The capless GET is unaffected (no Content-Length guard at all). ---
  r = await worker.fetch(new Request("https://x.test/status", { method: "GET" }), env);
  assert(r.status === 200, `GET /status is 200 (got ${r.status})`);
  assert((await r.json()) === "ok", "GET /status carries its body");

  console.log("ALL OK");
}

main().catch((e: unknown) => {
  console.error(e);
  throw e;
});
"#;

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

/// Compiles `fixture` (a `positive/` directory) for Workers, then type-checks and runs
/// `driver` against its entry under Node.
pub(super) fn run_driver(fixture_dir: &str, driver: &str) {
    let runner = match discover_tsc() {
        Some(r) => r,
        None => {
            eprintln!(
                "\n!!! HTTP LIMITS BEHAVIOUR VERIFICATION SKIPPED !!!\nno tsc runner on PATH.\n"
            );
            if std::env::var(REQUIRE_ENV).is_ok() {
                panic!("{REQUIRE_ENV} is set but no tsc runner was found");
            }
            return;
        }
    };
    if !tool_exists("node") {
        eprintln!("\n!!! HTTP LIMITS BEHAVIOUR VERIFICATION SKIPPED !!!\n`node` is not on PATH.\n");
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("{REQUIRE_ENV} is set but `node` was not found");
        }
        return;
    }

    // Compile the limits fixture (workers) in-process.
    let fixture_root: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/positive/{fixture_dir}"));
    // A fixture with a `bynk.toml` (an `[unstable] allow`) is compiled as a one-tree project
    // with the manifest at its root, so the opt-in is read as a real build reads it.
    let staged = fixture_root.join("bynk.toml").is_file().then(|| {
        let stage = std::env::temp_dir().join(format!(
            "bynk-http-stage-{fixture_dir}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&stage);
        copy_tree(&fixture_root.join("src"), &stage);
        let manifest = fs::read_to_string(fixture_root.join("bynk.toml")).unwrap();
        fs::write(
            stage.join("bynk.toml"),
            format!("{manifest}\n[paths]\ninclude = [\".\"]\n"),
        )
        .unwrap();
        stage
    });
    let fixture = staged.clone().unwrap_or_else(|| fixture_root.join("src"));
    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(fixture)
            .target(bynk_driver::project::BuildTarget::Workers),
    )
    .map_err(bynk_driver::project::ProjectFailure::flatten)
    .expect("the limits fixture must compile");

    let docs = out
        .artefacts
        .docs
        .iter()
        .map(|(path, doc)| (path.clone(), doc.text().to_string()));
    run_built(fixture_dir, docs, &runner, driver);

    if let Some(stage) = staged {
        let _ = fs::remove_dir_all(stage);
    }
}

/// The tail of [`run_driver`], for a caller that builds its own project: writes `docs` (a build's
/// files) under a scratch directory with `driver.ts`, type-checks the tree with `runner` and runs the
/// driver under Node, which must print `ALL OK`.
pub(super) fn run_built(
    tag: &str,
    docs: impl Iterator<Item = (PathBuf, String)>,
    runner: &(String, Vec<String>),
    driver: &str,
) {
    let tmp = std::env::temp_dir().join(format!("bynk-http-limits-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    for (path, text) in docs {
        if path.to_string_lossy() == "tsconfig.json" {
            continue;
        }
        let target_path = tmp.join(path);
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&target_path, text).unwrap();
    }
    fs::write(tmp.join("driver.ts"), driver).unwrap();
    fs::write(tmp.join("tsconfig.json"), TSCONFIG_JSON).unwrap();

    // Type-check + compile the whole tree, then run the driver under Node.
    let (ok, log) = run(&runner.0, &runner.1, &["--project", "tsconfig.json"], &tmp);
    assert!(ok, "the limits driver must type-check + compile:\n{log}");
    let (ran, log) = run("node", &[], &["js/driver.js"], &tmp);
    assert!(
        ran && log.contains("ALL OK"),
        "the limits driver must run green:\n{log}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

/// The TypeScript runner, or `None` (loudly, or a panic under `BYNK_REQUIRE_TSC`) when there is no
/// toolchain to run a driver with.
pub(super) fn toolchain() -> Option<(String, Vec<String>)> {
    let runner = discover_tsc();
    if runner.is_none() || !tool_exists("node") {
        eprintln!(
            "\n!!! HTTP BEHAVIOUR VERIFICATION SKIPPED !!!\nno tsc runner or `node` on PATH.\n"
        );
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("{REQUIRE_ENV} is set but no tsc runner and `node` were found");
        }
        return None;
    }
    runner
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
fn http_limits_contract_runs_on_workers_entry() {
    run_driver("300_http_limits", DRIVER_TS);
}

/// #3921: no `limits { }` and no `@limit` still means a 1 MiB cap.
const DEFAULT_CAP_DRIVER_TS: &str = r#"
import worker from "./workers/api/index.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) {
    throw new Error(`assertion failed: ${msg}`);
  }
}

const env = {} as never;
const MIB = 1_048_576;

// A JSON string body of exactly `total` bytes: the two quotes plus the text.
const json = (total: number): string => JSON.stringify("a".repeat(total - 2));
const form = (total: number): string => "text=" + "a".repeat(total - 5);

// A request that declares its length, as a client does.
function declared(path: string, body: string, type: string): Request {
  return new Request(`https://x.test${path}`, {
    method: "POST",
    body,
    headers: { "content-type": type, "content-length": String(body.length) },
  });
}

// A request with no `Content-Length`: the body arrives in chunks.
function chunked(path: string, body: string, type: string): Request {
  const bytes = new TextEncoder().encode(body);
  const stream = new ReadableStream<Uint8Array>({
    start(c) {
      for (let i = 0; i < bytes.length; i += 65536) c.enqueue(bytes.slice(i, i + 65536));
      c.close();
    },
  });
  return new Request(`https://x.test${path}`, {
    method: "POST",
    body: stream,
    headers: { "content-type": type },
    duplex: "half",
  } as RequestInit);
}

async function main(): Promise<void> {
  const JSON_T = "application/json";
  const FORM_T = "application/x-www-form-urlencoded";

  // JSON: exactly 1 MiB is accepted; one byte more is 413, declared or chunked.
  let r = await worker.fetch(declared("/notes", json(MIB), JSON_T), env);
  assert(r.status === 201, `1 MiB JSON is accepted (got ${r.status})`);
  r = await worker.fetch(declared("/notes", json(MIB + 1), JSON_T), env);
  assert(r.status === 413, `1 MiB + 1 JSON, declared, is 413 (got ${r.status})`);
  const payload = (await r.json()) as { kind?: string; details?: string };
  assert(payload.kind === "PayloadTooLarge", "the 413 names its kind");
  assert(
    (payload.details ?? "").includes(`${MIB} bytes`) && (payload.details ?? "").includes("@limit(maxBody"),
    `the 413 names the cap and how to raise it (got ${payload.details})`,
  );
  r = await worker.fetch(chunked("/notes", json(MIB), JSON_T), env);
  assert(r.status === 201, `1 MiB JSON, chunked, is accepted (got ${r.status})`);
  r = await worker.fetch(chunked("/notes", json(MIB + 1), JSON_T), env);
  assert(r.status === 413, `1 MiB + 1 JSON, chunked, is 413 (got ${r.status})`);

  // @form behaves the same.
  r = await worker.fetch(declared("/signup", form(MIB), FORM_T), env);
  assert(r.status === 201, `1 MiB form is accepted (got ${r.status})`);
  r = await worker.fetch(declared("/signup", form(MIB + 1), FORM_T), env);
  assert(r.status === 413, `1 MiB + 1 form, declared, is 413 (got ${r.status})`);
  r = await worker.fetch(chunked("/signup", form(MIB + 1), FORM_T), env);
  assert(r.status === 413, `1 MiB + 1 form, chunked, is 413 (got ${r.status})`);

  // @limit raises the cap for its own route.
  r = await worker.fetch(declared("/imports", json(2 * MIB), JSON_T), env);
  assert(r.status === 201, `/imports takes 2 MiB under its @limit (got ${r.status})`);
  r = await worker.fetch(declared("/imports", json(4 * MIB + 1), JSON_T), env);
  assert(r.status === 413, `/imports refuses past its own cap (got ${r.status})`);

  // A GET has no body and no cap.
  r = await worker.fetch(new Request("https://x.test/status"), env);
  assert(r.status === 200, `GET /status is 200 (got ${r.status})`);

  console.log("ALL OK");
}

main().catch((e: unknown) => {
  console.error(e);
  throw e;
});
"#;

#[test]
fn http_default_body_cap_runs_on_workers_entry() {
    run_driver("3921_http_default_body_cap", DEFAULT_CAP_DRIVER_TS);
}
