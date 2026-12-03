//! #3806, slice 2b: an over-bound collection in a request body is refused with the `400
//! RefinementViolation` of ADR `collection-bounds-on-the-wire`: the existing `ValidationRule`
//! (`MaxLength` and its `limit`) at the collection's own path, a message naming the unit, and the
//! rejected value never echoed. The count is checked before any element is decoded, so an oversized
//! list of invalid elements reports the count, and a list inside its bound reports the element.
//!
//! The fixture is compiled for Workers by the CLI with the corpus switch on (the compiler refuses a
//! collection refinement until the contract and stored-state slices land) and the emitted `fetch`
//! is driven in-process under Node, like `http_problem_details`. It skips loudly without a
//! TypeScript toolchain; `BYNK_REQUIRE_TSC=1` turns the skip into a failure.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";
const CORPUS_SWITCH: &str = "BYNK_CORPUS_COLLECTION_REFINEMENTS";

/// On Windows the TypeScript tools are `.cmd` shims, which only `cmd /C` finds.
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

fn tsc_runner() -> Option<(String, Vec<String>)> {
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
    cmd.args(prefix).args(args).current_dir(cwd);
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

const env = {} as never;
const post = (body: unknown) =>
  worker.fetch(
    new Request("https://x.test/order", {
      method: "POST",
      body: JSON.stringify(body),
      headers: { "content-type": "application/json" },
    }),
    env,
  );

const good = { sku: "ab", qty: 1 };
const bad = { sku: "x", qty: 1 };

async function violation(body: unknown): Promise<Record<string, any>> {
  const r = await post(body);
  assert(r.status === 400, `a refused body is 400 (got ${r.status})`);
  const b = (await r.json()) as Record<string, any>;
  assert(b.kind === "RefinementViolation", `kind (got ${JSON.stringify(b)})`);
  assert(!("value" in (b.violation as object)), "the rejected value is never echoed");
  return b;
}

async function main(): Promise<void> {
  // Inside the bound: handled.
  let r = await post({ id: "o", lines: [good, good], extra: [1] });
  assert(r.status === 200, `a body inside its bounds is 200 (got ${r.status})`);

  // A named collection past its bound: the rule, its limit, the unit, at the collection's path.
  let b = await violation({ id: "o", lines: [good, good, good], extra: [] });
  assert(b.path === "$.lines", `path (got ${b.path})`);
  assert(b.violation.field === "Lines", `field (got ${b.violation.field})`);
  assert(b.violation.rule.kind === "MaxLength" && b.violation.rule.limit === 2, `rule (got ${JSON.stringify(b.violation.rule)})`);
  assert(b.violation.message === "must have at most 2 elements", `message (got ${b.violation.message})`);

  // An inline field bound is the same shape, at the field's path.
  b = await violation({ id: "o", lines: [], extra: [1, 2] });
  assert(b.path === "$.extra", `path (got ${b.path})`);
  assert(b.violation.field === "extra", `field (got ${b.violation.field})`);
  assert(b.violation.rule.kind === "MaxLength" && b.violation.rule.limit === 1, `rule (got ${JSON.stringify(b.violation.rule)})`);

  // The count comes first: three invalid elements report the count, not an element.
  b = await violation({ id: "o", lines: [bad, bad, bad], extra: [] });
  assert(b.path === "$.lines" && b.violation.rule.kind === "MaxLength", `the count is reported (got ${JSON.stringify(b)})`);

  // An element inside the bound still reports its own path.
  b = await violation({ id: "o", lines: [bad], extra: [] });
  assert(b.path === "$.lines[0].sku", `the element's path (got ${b.path})`);

  // A body that is no array is a structural mismatch, not a count.
  r = await post({ id: "o", lines: "many", extra: [] });
  assert(r.status === 400, "a non-array is 400");
  b = (await r.json()) as Record<string, any>;
  assert(b.kind === "StructuralMismatch" && b.path === "$.lines", `a mismatch at the collection (got ${JSON.stringify(b)})`);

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

fn skip(reason: &str) {
    eprintln!("\n!!! COLLECTION REFINEMENTS HTTP VERIFICATION SKIPPED !!!\n{reason}\n");
    if std::env::var(REQUIRE_ENV).is_ok() {
        panic!("{REQUIRE_ENV} is set but {reason}");
    }
}

#[test]
fn an_over_bound_collection_is_a_400_refinement_violation() {
    let Some(runner) = tsc_runner() else {
        return skip("no tsc runner on PATH.");
    };
    if !tool_exists("node") {
        return skip("`node` is not on PATH.");
    }
    let fixture: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/behaviour/collection_refinements_http");
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("collection-refinements-http");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    // The CLI, not an in-process compile: the corpus switch is read from the environment, which a
    // test must not mutate in its own process.
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .env(CORPUS_SWITCH, "1")
        .arg("compile")
        .arg(&fixture)
        .arg("--output")
        .arg(&tmp)
        .arg("--target")
        .arg("workers")
        .output()
        .expect("run bynk compile");
    assert!(
        out.status.success(),
        "the fixture must compile:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    fs::write(tmp.join("driver.ts"), DRIVER_TS).unwrap();
    fs::write(tmp.join("tsconfig.json"), TSCONFIG_JSON).unwrap();

    let (ok, log) = run(&runner.0, &runner.1, &["--project", "tsconfig.json"], &tmp);
    assert!(ok, "the driver must type-check and compile:\n{log}");
    let (ran, log) = run("node", &[], &["js/driver.js"], &tmp);
    assert!(
        ran && log.contains("ALL OK"),
        "the driver must run green:\n{log}"
    );
    let _ = fs::remove_dir_all(&tmp);
}
