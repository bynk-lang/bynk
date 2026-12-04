//! #5032: behavioural proof that a field default is the wire form the field's own decoder accepts.
//! A record whose field is an enum or sum with `@name` variants, given a default, must decode a
//! record that LACKS the field to that default: at an HTTP boundary, and in the generated decoder an
//! agent `store` reads its persisted state through (`__deserialise_Order`). Compiles the
//! `5032_enum_default_wire_name` fixture (workers) and drives the real emitted Worker and decoder
//! under Node. Every name in the fixture has a different wire name, so each assertion fails if a
//! default is written with a Bynk name (the variant, a payload field, or a nested record field).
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
import worker from "./workers/orders/index.js";
import { __deserialise_Order, __serialise_Order } from "./workers/orders/handlers.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) {
    throw new Error(`assertion failed: ${msg}`);
  }
}

// A dependency-free `from http` service composes against an empty Env.
const env = {} as never;

// The wire form of an `Order` carrying every default, with every `@name` applied: the variant
// names (`open`, `dot`, `circle`, `a`, `w`), the payload fields (`r_len`, `pick`, `held`) and the
// nested record's field key (`inner_status`).
function defaults(id: string): Record<string, unknown> {
  return {
    id,
    status: { kind: "open" },
    flat: { kind: "dot" },
    round: { kind: "circle", r_len: 3 },
    choice: { kind: "a", pick: { kind: "cancelled" } },
    maybe: { kind: "Some", value: { kind: "cancelled" } },
    many: [{ kind: "open" }, { kind: "cancelled" }],
    wrapped: { kind: "w", held: { kind: "cancelled" } },
    inner: { inner_status: { kind: "open" } },
    given: { inner_status: { kind: "cancelled" } },
    // `@discriminator("type")`, and a payload key and a record key that are not identifiers.
    typed: { type: "tb", "content-type": { kind: "cancelled" } },
    odd: { "content-type": { kind: "open" } },
  };
}

function same(a: unknown, b: unknown): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

async function post(body: string): Promise<Response> {
  const req = new Request("https://x.test/orders", {
    method: "POST",
    body,
    headers: { "content-type": "application/json" },
  });
  return worker.fetch(req, env);
}

async function main(): Promise<void> {
  // 1. The HTTP boundary: a body that lacks every defaulted field is accepted, and the handler's
  //    answer (the wire form of what it decoded) is the defaults.
  let r = await post(`{"id": "h1"}`);
  let text = await r.text();
  assert(r.status === 201, `a body lacking the defaulted fields is 201, got ${r.status}: ${text}`);
  assert(same(JSON.parse(JSON.parse(text)), defaults("h1")), `the body decodes to the defaults: ${text}`);

  // A field that is present wins, spelt with the wire names.
  r = await post(`{"id": "h2", "status": {"kind": "cancelled"}, "round": {"kind": "circle", "r_len": 9}}`);
  text = await r.text();
  assert(r.status === 201, `a body with present fields is 201, got ${r.status}: ${text}`);
  const got = JSON.parse(JSON.parse(text)) as Record<string, unknown>;
  assert(same(got.status, { kind: "cancelled" }), `a present status is read: ${text}`);
  assert(same(got.round, { kind: "circle", r_len: 9 }), `a present payload is read: ${text}`);
  assert(same(got.flat, { kind: "dot" }), `an absent field still defaults: ${text}`);

  // A Bynk name where the wire name is the contract is still refused: the fix is not leniency.
  r = await post(`{"id": "h3", "status": {"kind": "Open"}}`);
  assert(r.status === 400, `a Bynk variant name is still a 400, got ${r.status}`);

  // 2. The store's decoder. An agent `store` rehydrates a persisted record through exactly
  //    `__deserialise_Order`; a record stored before the fields were added lacks them.
  const stored = { id: "s1" } as never;
  const decoded = __deserialise_Order(stored);
  assert(decoded.tag === "Ok", `a stored record lacking the fields rehydrates, got ${JSON.stringify(decoded)}`);
  if (decoded.tag === "Ok") {
    assert(same(__serialise_Order(decoded.value), defaults("s1")), "it rehydrates to the defaults");
  }
  // A record stored with the Bynk-name spelling the old default would have written is refused:
  // there is no second accepted spelling.
  const old = __deserialise_Order({ id: "s2", status: { kind: "Open" } } as never);
  assert(old.tag === "Err", "a Bynk variant name is not a wire value");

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

#[test]
fn a_field_default_decodes_in_its_wire_form_at_a_boundary_and_in_the_store() {
    let runner = match discover_tsc() {
        Some(r) => r,
        None => {
            eprintln!(
                "\n!!! ENUM DEFAULT WIRE NAME VERIFICATION SKIPPED !!!\nno tsc runner on PATH.\n"
            );
            if std::env::var(REQUIRE_ENV).is_ok() {
                panic!("{REQUIRE_ENV} is set but no tsc runner was found");
            }
            return;
        }
    };
    if !tool_exists("node") {
        eprintln!(
            "\n!!! ENUM DEFAULT WIRE NAME VERIFICATION SKIPPED !!!\n`node` is not on PATH.\n"
        );
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("{REQUIRE_ENV} is set but `node` was not found");
        }
        return;
    }

    let fixture: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/positive/5032_enum_default_wire_name/src");
    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(fixture)
            .target(bynk_driver::project::BuildTarget::Workers),
    )
    .map_err(bynk_driver::project::ProjectFailure::flatten)
    .expect("the enum-default fixture must compile");

    let tmp = std::env::temp_dir().join(format!(
        "bynk-enum-default-wire-name-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    for (path, doc) in &out.artefacts.docs {
        if path.to_string_lossy() == "tsconfig.json" {
            continue;
        }
        let target_path = tmp.join(path);
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&target_path, doc.text()).unwrap();
    }
    fs::write(tmp.join("driver.ts"), DRIVER_TS).unwrap();
    fs::write(tmp.join("tsconfig.json"), TSCONFIG_JSON).unwrap();
    fs::write(tmp.join("package.json"), "{ \"type\": \"module\" }").unwrap();

    let (ok, log) = run(&runner.0, &runner.1, &["--project", "tsconfig.json"], &tmp);
    assert!(
        ok,
        "the enum-default driver must type-check + compile:\n{log}"
    );
    let (ran, log) = run("node", &[], &["js/driver.js"], &tmp);
    assert!(
        ran && log.contains("ALL OK"),
        "the enum-default driver must run green:\n{log}"
    );

    let _ = fs::remove_dir_all(&tmp);
}
