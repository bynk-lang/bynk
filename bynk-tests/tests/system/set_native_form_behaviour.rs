//! #5230: a `Set` decoder also reads the native `Set` an agent stored before a stored `Set` was written as an
//! array, so state already in the old form still loads, through the same checks as the array form. Compiles
//! the `5230_set_in_state` fixture in-process, then drives its `__deserialise_Set_*` decoders with `tsc` +
//! `node`: a native `Set` of strings, enum variants and records decodes (records to a keyed set, whose `has`
//! is value equality); an element that fails its check (a wrong type, a variant that no longer exists, a
//! record of the wrong shape, a null) is an `Err`, which rehydration reports as a `RehydrationViolation`; an
//! array still decodes and a repeated array element is still refused.
//!
//! Like the tsc-verification stage, this skips loudly when no TypeScript
//! toolchain is available; `BYNK_REQUIRE_TSC=1` turns the skip into a
//! failure (CI).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

/// Build a `Command` for `program`, routing through `cmd /C` on Windows so
/// npm's `.cmd` shims (`tsc.cmd`, `npx.cmd`) resolve — Rust's CreateProcess
/// deliberately refuses to run batch scripts directly (the BatBadBut
/// hardening), so a bare `Command::new("npx")` fails there.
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
    // `where` is the Windows counterpart of `which`.
    let finder = if cfg!(windows) { "where" } else { "which" };
    Command::new(finder)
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
import {
  __deserialise_Set_String,
  __deserialise_Set_Colour,
  __deserialise_Set_Item,
  __serialise_Set_String,
} from "./shop.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) {
    throw new Error(`assertion failed: ${msg}`);
  }
}

// The legacy form: what a `Cell[Set[T]]` held before a stored `Set` was written as an array is a native `Set`
// of values already decoded. It is read through the same checks as the array form.

// 1) Strings.
const native = __deserialise_Set_String(new Set(["a", "b"]) as never);
assert(native.tag === "Ok", "a native Set of strings decodes");
if (native.tag === "Ok") {
  assert(native.value.size === 2 && native.value.has("a") && native.value.has("b"), "its elements survive");
  assert(JSON.stringify(__serialise_Set_String(native.value)) === '["a","b"]', "it is then written as an array");
}

// 2) Enum variants, which are not their wire form (`{ tag: "Red" }` against `"Red"`).
const colours = __deserialise_Set_Colour(new Set([{ tag: "Red" }, { tag: "Green" }]) as never);
assert(colours.tag === "Ok" && colours.value.size === 2, "a native Set of enum variants decodes");
if (colours.tag === "Ok") {
  assert(colours.value.has({ tag: "Red" } as never), "a variant equal by value is found");
}

// 3) Records decode to a keyed set: `has` is value equality.
const items = __deserialise_Set_Item(new Set([{ sku: "x", qty: 1 }]) as never);
assert(items.tag === "Ok", "a native Set of records decodes");
if (items.tag === "Ok") {
  assert(items.value.has({ sku: "x", qty: 1 } as never), "a record equal by value is found");
  assert(!items.value.has({ sku: "x", qty: 2 } as never), "a record differing by value is not");
}

// 4) An element that fails its check is refused, not loaded: a wrong type, a variant that no longer exists, a
//    record of the wrong shape, and a value the encoder cannot read at all.
assert(__deserialise_Set_String(new Set(["a", 1]) as never).tag === "Err", "a wrong-type element is refused");
assert(__deserialise_Set_Colour(new Set([{ tag: "Gone" }]) as never).tag === "Err", "a variant that no longer exists is refused");
assert(__deserialise_Set_Item(new Set([{ sku: "x", qty: "many" }]) as never).tag === "Err", "a record of the wrong shape is refused");
assert(__deserialise_Set_Colour(new Set([null]) as never).tag === "Err", "a null element is refused, not thrown");

// 5) The array form still decodes, and a repeated element is still refused.
const array = __deserialise_Set_String(["a", "b"]);
assert(array.tag === "Ok" && array.value.size === 2, "an array still decodes");
const repeated = __deserialise_Set_String(["a", "a"]);
assert(repeated.tag === "Err", "a repeated array element is refused");

console.log("ALL OK");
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
  "include": ["**/*.ts"]
}
"#;

#[test]
fn a_set_decoder_reads_a_native_set_as_well_as_an_array() {
    let runner = match discover_tsc() {
        Some(r) => r,
        None => {
            eprintln!(
                "\n!!! SET-DECODER VERIFICATION SKIPPED !!!\nneither `tsc` nor `npx` is on PATH.\n"
            );
            if std::env::var(REQUIRE_ENV).is_ok() {
                panic!("{REQUIRE_ENV} is set but no tsc runner was found");
            }
            return;
        }
    };
    if !tool_exists("node") {
        eprintln!("\n!!! SET-DECODER VERIFICATION SKIPPED !!!\n`node` is not on PATH.\n");
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("{REQUIRE_ENV} is set but `node` was not found");
        }
        return;
    }

    let fixture: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/locked_behaviour/5230_set_in_state/src");
    let out = bynk_driver::project::compile_project(&bynk_testkit::compile_options_single(fixture))
        .map_err(bynk_driver::project::ProjectFailure::flatten)
        .expect("the set fixture must compile");

    let tmp = std::env::temp_dir().join(format!("bynk-set-native-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    for (path, doc) in &out.artefacts.docs {
        let target_path = tmp.join(path);
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&target_path, doc.text()).unwrap();
    }
    assert!(
        tmp.join("shop.ts").exists(),
        "fixture layout changed: update this test's import path"
    );

    fs::write(tmp.join("driver.ts"), DRIVER_TS).unwrap();
    fs::write(tmp.join("tsconfig.json"), TSCONFIG_JSON).unwrap();
    fs::write(tmp.join("package.json"), "{ \"type\": \"module\" }").unwrap();

    let (program, prefix) = &runner;
    let (ok, out_text) = run(program, prefix, &["-p", "tsconfig.json"], &tmp);
    assert!(ok, "tsc failed on the set-decoder driver:\n{out_text}");

    let (ok, out_text) = run("node", &[], &["js/driver.js"], &tmp);
    assert!(
        ok && out_text.contains("ALL OK"),
        "set-decoder driver did not pass:\n{out_text}"
    );
    let _ = fs::remove_dir_all(&tmp);
}
