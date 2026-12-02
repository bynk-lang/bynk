//! The envelope-refinement track (S2): the deprecation of the closed claim catalogue
//! (`hasClaim`, `claimEquals`), `bynk.actor.claim_predicate_deprecated`.
//!
//! Two guards, both on a security surface (ADR 0087):
//!
//! 1. **The fix is exact or absent** (`claim_fixes_are_exact_or_absent`). Every `claimEquals` shape
//!    rewrites to the exact `claims.get("n") == Some("v")` text, each operand parenthesised, and the
//!    rewritten source compiles with no deprecation left. A predicate containing any `hasClaim` is
//!    never given a fix, not even for its `claimEquals` operands (ruling Q2 = A: no single rewrite
//!    preserves what `hasClaim` admits, and a wrong one widens admission).
//! 2. **The rewrites admit what they claim to** (`claim_rewrites_admit_the_same_tokens`). A Node
//!    driver signs a grid of tokens and drives the emitted compose surface: each rewritten
//!    `claimEquals` shape admits exactly the token set of its catalogue twin, and each
//!    type-specific replacement the diagnostic suggests for `hasClaim` is checked against the claim
//!    matrix (`true`, `false`, `"yes"`, `1`, `null`, `0`, `""`, `[]`, `["a"]`, `{}`, absent), where
//!    every difference from `hasClaim` itself is asserted rather than assumed.
//!
//! Skips loudly without a toolchain; `BYNK_REQUIRE_TSC=1` turns the skip into a failure.

use bynk_driver::project::BuildTarget;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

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
    Command::new(finder)
        .arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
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

const USER: &str = r#"context api

type UserId = String where NonEmpty

actor User { auth = Bearer(secret = "AUTH_JWT_SECRET"), identity = UserId }
"#;

/// `claimEquals` shapes and the exact text each rewrites to (each rewritten operand parenthesised
/// unless it is the whole predicate or already in brackets, so `&&`, `||`, `!` and the author's own
/// brackets stay as written).
const EQUALS_SHAPES: &[(&str, &str)] = &[
    (
        r#"claimEquals("role", "ops")"#,
        r#"claims.get("role") == Some("ops")"#,
    ),
    (
        r#"claimEquals("role", "ops") || claimEquals("role", "admin")"#,
        r#"(claims.get("role") == Some("ops")) || (claims.get("role") == Some("admin"))"#,
    ),
    (
        r#"claimEquals("role", "ops") && claimEquals("tier", "gold")"#,
        r#"(claims.get("role") == Some("ops")) && (claims.get("tier") == Some("gold"))"#,
    ),
    (
        r#"!claimEquals("status", "banned")"#,
        r#"!(claims.get("status") == Some("banned"))"#,
    ),
    (
        r#"(claimEquals("role", "ops"))"#,
        r#"(claims.get("role") == Some("ops"))"#,
    ),
    (
        r#"!(claimEquals("role", "ops") || claimEquals("role", "admin")) && claimEquals("tier", "gold")"#,
        r#"!((claims.get("role") == Some("ops")) || (claims.get("role") == Some("admin"))) && (claims.get("tier") == Some("gold"))"#,
    ),
    (
        r#"claimEquals("role", "ops") && (claimEquals("tier", "gold") || !claimEquals("status", "banned"))"#,
        r#"(claims.get("role") == Some("ops")) && ((claims.get("tier") == Some("gold")) || !(claims.get("status") == Some("banned")))"#,
    ),
    // A name with a space is still a plain string, so it is rewritten.
    (
        r#"claimEquals("org unit", "a b")"#,
        r#"claims.get("org unit") == Some("a b")"#,
    ),
];

/// Predicates that contain a `hasClaim`, and so get **no fix at all**.
const HAS_CLAIM_SHAPES: &[&str] = &[
    r#"hasClaim("admin")"#,
    r#"!hasClaim("banned")"#,
    r#"hasClaim("a") || hasClaim("b")"#,
    // The `claimEquals` operand is exact, but a partial fix would leave source that becomes an
    // error when the catalogue is removed.
    r#"claimEquals("role", "ops") && hasClaim("admin")"#,
    r#"hasClaim("admin") && claimEquals("role", "ops")"#,
    r#"!(claimEquals("role", "ops") || hasClaim("admin"))"#,
];

/// `claimEquals` whose name or value would need escaping: no fix (exact or absent).
const UNESCAPABLE: &[&str] = &[
    r#"claimEquals("a\"b", "v")"#,
    r#"claimEquals("n", "back\\slash")"#,
    r#"claimEquals("n", "cost: ${x}")"#,
];

fn diagnose(source: &str) -> Vec<bynk_ide::Diagnostic> {
    let proj = std::env::temp_dir().join(format!(
        "bynk-claim-deprecation-diag-{}-{}",
        std::process::id(),
        source.len()
    ));
    let _ = fs::remove_dir_all(&proj);
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("api.bynk"), source).unwrap();
    let overlay =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(proj.clone()));
    let result = bynk_ide::diagnose_project(&proj, &overlay);
    let diags = result
        .files
        .iter()
        .find(|f| f.source_path.to_string_lossy().replace('\\', "/") == "api.bynk")
        .map(|f| f.diagnostics.clone())
        .unwrap_or_default();
    let _ = fs::remove_dir_all(&proj);
    diags
}

fn apply(text: &str, edits: &[(bynk_syntax::span::Span, String)]) -> String {
    let mut edits = edits.to_vec();
    edits.sort_by_key(|(span, _)| span.start);
    let mut out = String::new();
    let mut last = 0;
    for (span, replacement) in &edits {
        out.push_str(&text[last..span.start]);
        out.push_str(replacement);
        last = span.end;
    }
    out.push_str(&text[last..]);
    out
}

fn one_actor(pred: &str) -> String {
    format!("{USER}actor X = User where {pred}\n")
}

/// The deprecation diagnostic of a one-actor source, and the source with its fix applied (`None`
/// when the diagnostic carries no suggestion).
fn fix_of(pred: &str) -> (bynk_ide::Diagnostic, Option<String>) {
    let source = one_actor(pred);
    let diags = diagnose(&source);
    let hits: Vec<_> = diags
        .into_iter()
        .filter(|d| d.error.category == "bynk.actor.claim_predicate_deprecated")
        .collect();
    assert_eq!(hits.len(), 1, "exactly one deprecation for `{pred}`");
    let d = hits.into_iter().next().unwrap();
    assert_eq!(
        d.severity,
        bynk_syntax::error::Severity::Warning,
        "the deprecation is a warning, not an error: `{pred}`"
    );
    let fixed = match d.error.suggestions.as_slice() {
        [] => None,
        [s] => {
            assert_eq!(
                s.applicability,
                bynk_syntax::error::Applicability::MachineApplicable,
                "the only fix offered is machine-applicable: `{pred}`"
            );
            Some(apply(&source, &s.edits))
        }
        many => panic!("more than one fix for `{pred}`: {}", many.len()),
    };
    (d, fixed)
}

/// The claim catalogue over an `Oidc` base is exactly one error, with no deprecation warning and
/// no base-unsupported error beside it: an `Oidc` refinement takes the open predicate only.
#[test]
fn the_catalogue_over_an_oidc_base_is_one_error_and_no_warning() {
    let oidc = r#"context api

type UserId = String where NonEmpty

actor Workload { auth = Oidc(issuer = "https://issuer.test", audience = "api", jwks = "https://issuer.test/jwks"), identity = UserId }
"#;
    for pred in [
        r#"claimEquals("role", "admin")"#,
        r#"hasClaim("admin")"#,
        r#"claimEquals("a", "b") && hasClaim("c")"#,
    ] {
        let diags = diagnose(&format!("{oidc}actor Admin = Workload where {pred}\n"));
        let cats: Vec<&str> = diags.iter().map(|d| d.error.category).collect();
        assert_eq!(
            cats,
            vec!["bynk.actor.refinement_predicate_unsupported"],
            "`{pred}` over an Oidc base"
        );
        assert!(
            diags[0]
                .error
                .notes
                .iter()
                .any(|n| n.contains("claims.get(")),
            "the note points at `claims`: {:?}",
            diags[0].error.notes
        );
    }
    // The open form over the same base is clean.
    let ok = diagnose(&format!(
        "{oidc}actor Admin = Workload where claims.get(\"role\") == Some(\"admin\")\n"
    ));
    assert!(
        ok.is_empty(),
        "the open form is clean: {:?}",
        ok.iter().map(|d| d.error.category).collect::<Vec<_>>()
    );
}

#[test]
fn claim_fixes_are_exact_or_absent() {
    // Every `claimEquals` shape rewrites to the exact text, and the result compiles clean.
    for (pred, want) in EQUALS_SHAPES {
        let (_, fixed) = fix_of(pred);
        let fixed = fixed.unwrap_or_else(|| panic!("`{pred}` must carry a fix"));
        assert_eq!(fixed, one_actor(want), "the exact rewrite of `{pred}`");
        let left = diagnose(&fixed);
        assert!(
            left.is_empty(),
            "the rewrite of `{pred}` leaves diagnostics: {:?}",
            left.iter().map(|d| d.error.category).collect::<Vec<_>>()
        );
    }

    // A predicate with any `hasClaim` gets NO fix: it is never fixed automatically.
    for pred in HAS_CLAIM_SHAPES {
        let (d, fixed) = fix_of(pred);
        assert!(
            fixed.is_none() && d.error.suggestions.is_empty(),
            "`{pred}` contains a `hasClaim` and must carry no fix, got {:?}",
            d.error.suggestions
        );
        // It names the replacement for each JSON type instead, and warns off the wrong guess.
        let notes = d.error.notes.join("\n");
        for needle in [
            "claims.getBool(",
            "claims.getList(",
            "claims.has(",
            "no single rewrite",
            "widens admission",
        ] {
            assert!(
                notes.contains(needle),
                "`{pred}`: the guidance must mention `{needle}`, got:\n{notes}"
            );
        }
    }

    // The guidance names every distinct `hasClaim`, not only the first.
    let (d, _) = fix_of(r#"hasClaim("a") || hasClaim("b") || hasClaim("a")"#);
    let notes = d.error.notes.join("\n");
    assert!(
        notes.contains("`hasClaim(\"a\")`") && notes.contains("`hasClaim(\"b\")`"),
        "every distinct hasClaim is named: {notes}"
    );

    // A name or value that would need escaping: exact or absent, so absent.
    for pred in UNESCAPABLE {
        let (_, fixed) = fix_of(pred);
        assert!(fixed.is_none(), "`{pred}` needs escaping, so it has no fix");
    }

    // Each replacement the diagnostic suggests for `hasClaim` is itself a well-formed, clean
    // admission predicate (what each admits is the driver's matrix, below).
    for suggested in [
        r#"claims.getBool("v") == Some(true)"#,
        r#"claims.get("v") is Some(s) && s != """#,
        r#"claims.getList("v") is Some(_)"#,
        r#"claims.getList("v") is Some(xs) && !xs.isEmpty()"#,
        r#"claims.has("v")"#,
    ] {
        let left = diagnose(&one_actor(suggested));
        assert!(
            left.is_empty(),
            "the suggested `{suggested}` must compile clean, got {:?}",
            left.iter().map(|d| d.error.category).collect::<Vec<_>>()
        );
    }
}

/// The catalogue actors (`C<i>`) and the same predicates fixed by the compiler (`N<i>`), one route
/// each, plus the `hasClaim` replacements.
fn project_source() -> String {
    let mut src = String::from(USER);
    for (i, (pred, _)) in EQUALS_SHAPES.iter().enumerate() {
        src.push_str(&format!("actor C{i} = User where {pred}\n"));
        src.push_str(&format!("actor N{i} = User where {pred}\n"));
    }
    src.push_str("actor HCat = User where hasClaim(\"v\")\n");
    src.push_str("actor HBool = User where claims.getBool(\"v\") == Some(true)\n");
    src.push_str("actor HStr = User where claims.get(\"v\") is Some(s) && s != \"\"\n");
    src.push_str("actor HListAny = User where claims.getList(\"v\") is Some(_)\n");
    src.push_str("actor HListNE = User where claims.getList(\"v\") is Some(xs) && !xs.isEmpty()\n");
    src.push_str("actor HPres = User where claims.has(\"v\")\n\nservice api from http {\n");
    for i in 0..EQUALS_SHAPES.len() {
        for p in ["c", "n"] {
            let actor = p.to_uppercase();
            src.push_str(&format!(
                "  on GET(\"/{p}{i}\") () -> Effect[HttpResult[String]] by {actor}{i} {{ Ok(\"{p}{i}\") }}\n"
            ));
        }
    }
    for (route, actor) in [
        ("h_cat", "HCat"),
        ("h_bool", "HBool"),
        ("h_str", "HStr"),
        ("h_list_any", "HListAny"),
        ("h_list_ne", "HListNE"),
        ("h_pres", "HPres"),
    ] {
        src.push_str(&format!(
            "  on GET(\"/{route}\") () -> Effect[HttpResult[String]] by {actor} {{ Ok(\"{route}\") }}\n"
        ));
    }
    src.push_str("}\n");
    src
}

/// Apply the compiler's own fix to every `N<i>` actor (and to none of the others), returning the
/// source to drive.
fn fix_the_n_actors(source: &str) -> String {
    let mut edits = Vec::new();
    for d in diagnose(source) {
        if d.error.category == "bynk.actor.claim_predicate_deprecated"
            && d.error.message.contains("of `N")
        {
            let s = d
                .error
                .suggestions
                .first()
                .unwrap_or_else(|| panic!("`{}` must carry a fix", d.error.message));
            edits.extend(s.edits.clone());
        }
    }
    assert!(!edits.is_empty(), "the N actors must be fixable");
    apply(source, &edits)
}

const DRIVER_TS: &str = r#"import { compose } from "./workers/api/compose.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) throw new Error("FAIL: " + msg);
}

const AUTH = "auth-secret";
const env: any = { AUTH_JWT_SECRET: AUTH };
const enc = new TextEncoder();

function b64url(s: string): string {
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
function bytesB64url(bytes: Uint8Array): string {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
const keyP = crypto.subtle.importKey("raw", enc.encode(AUTH) as BufferSource, { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
async function signJwt(payload: Record<string, unknown>): Promise<string> {
  const h = b64url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const p = b64url(JSON.stringify(payload));
  const sig = await crypto.subtle.sign("HMAC", await keyP, enc.encode(`${h}.${p}`) as BufferSource);
  return `${h}.${p}.${bytesB64url(new Uint8Array(sig))}`;
}

const surface: any = compose(env);
const now = Math.floor(Date.now() / 1000);

async function tag(route: string, claims: Record<string, unknown>): Promise<string> {
  const token = await signJwt({ sub: "user-1", exp: now + 3600, ...claims });
  const r = await surface["http_GET_" + route](
    new Request("https://x/" + route, { method: "GET", headers: { Authorization: "Bearer " + token } }),
  );
  return r.tag;
}

// 1. Every rewritten `claimEquals` shape admits exactly the token set of its catalogue twin, over a
//    grid of claim values of every JSON type, including near misses (a different case, an array
//    holding the value, a number, a boolean, null, an object, absent).
const SHAPES = __SHAPES__;
const roles: unknown[] = [undefined, "ops", "admin", "user", "OPS", 1, true, null, ["ops"], {}, ""];
const tiers: unknown[] = [undefined, "gold", "silver", 0];
const statuses: unknown[] = [undefined, "banned", "ok", 1];
let admitted = 0;
let refused = 0;
for (let i = 0; i < SHAPES; i++) {
  for (const role of roles) for (const tier of tiers) for (const status of statuses) {
    const claims: Record<string, unknown> = {};
    if (role !== undefined) claims.role = role;
    if (tier !== undefined) claims.tier = tier;
    if (status !== undefined) claims.status = status;
    claims["org unit"] = role === "ops" ? "a b" : undefined;
    const a = await tag("c" + i, claims);
    const b = await tag("n" + i, claims);
    assert(a === b, `shape ${i}, claims ${JSON.stringify(claims)}: catalogue ${a}, rewrite ${b}`);
    assert(a === "Ok" || a === "Forbidden", `shape ${i}: ${a}`);
    if (a === "Ok") admitted++; else refused++;
  }
}
assert(admitted > 50 && refused > 50, `the grid must exercise both outcomes (${admitted} admitted, ${refused} refused)`);
// An unverified token is 401 on a rewritten route, whatever its claims.
const bad = await surface.http_GET_n0(new Request("https://x/n0", { headers: { Authorization: "Bearer not.a.jwt" } }));
assert(bad.tag === "Unauthorized", "an invalid token is 401 on a rewritten route");

// 2. The type-specific replacements the diagnostic suggests for `hasClaim`, across the claim matrix.
//    What each admits is asserted, including every way it differs from `hasClaim` itself.
const MATRIX: [string, unknown, boolean][] = [
  // [label, claim value (undefined = absent), "hasClaim truthiness"]
  ["true", true, true],
  ["false", false, false],
  ['"yes"', "yes", true],
  ["1", 1, true],
  ["null", null, false],
  ["0", 0, false],
  ['""', "", false],
  ["[]", [], true],
  ['["a"]', ["a"], true],
  ["{}", {}, true],
  ["absent", undefined, false],
];
const ADMITS: Record<string, string[]> = {
  // `hasClaim` itself: JavaScript truthiness over any value, `[]` and `{}` included.
  h_cat: ["true", '"yes"', "1", "[]", '["a"]', "{}"],
  // A boolean test is narrower: it locks out a string, a number, an array and an object.
  h_bool: ["true"],
  // A non-empty string.
  h_str: ['"yes"'],
  // Any array of strings, empty included, as `hasClaim` admits `[]`.
  h_list_any: ["[]", '["a"]'],
  // A non-empty array of strings.
  h_list_ne: ['["a"]'],
  // Presence alone is wider: it also admits false, 0, "" and null (which `hasClaim` refuses).
  h_pres: ["true", "false", '"yes"', "1", "null", "0", '""', "[]", '["a"]', "{}"],
};
for (const [route, want] of Object.entries(ADMITS)) {
  for (const [label, value, truthy] of MATRIX) {
    const claims: Record<string, unknown> = {};
    if (value !== undefined) claims.v = value;
    const got = await tag(route, claims);
    const expected = want.includes(label) ? "Ok" : "Forbidden";
    assert(got === expected, `${route}, v = ${label}: expected ${expected}, got ${got}`);
    if (route === "h_cat") assert((got === "Ok") === truthy, `hasClaim is truthiness: v = ${label}`);
  }
}
// The differences from `hasClaim` are real, which is why no rewrite is applied for you.
const cat = new Set(ADMITS.h_cat);
assert(ADMITS.h_bool.every((l) => cat.has(l)) && ADMITS.h_bool.length < cat.size, "a boolean test is strictly narrower than hasClaim");
assert(ADMITS.h_pres.some((l) => !cat.has(l)), "presence alone admits what hasClaim refuses");

console.log("ALL OK");
"#;

const TSCONFIG_JSON: &str = r#"{
  "compilerOptions": {
    "target": "ES2022",
    "module": "NodeNext",
    "moduleResolution": "NodeNext",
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
fn claim_rewrites_admit_the_same_tokens() {
    let runner = match discover_tsc() {
        Some(r) => r,
        None => {
            eprintln!(
                "\n!!! CLAIM CATALOGUE DEPRECATION VERIFICATION SKIPPED !!!\nno tsc runner on PATH.\n"
            );
            if std::env::var(REQUIRE_ENV).is_ok() {
                panic!("{REQUIRE_ENV} is set but no tsc runner was found");
            }
            return;
        }
    };
    if !tool_exists("node") {
        eprintln!(
            "\n!!! CLAIM CATALOGUE DEPRECATION VERIFICATION SKIPPED !!!\n`node` is not on PATH.\n"
        );
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("{REQUIRE_ENV} is set but `node` was not found");
        }
        return;
    }

    let fixed = fix_the_n_actors(&project_source());
    // The fix removed every deprecation from the N actors and left the C and H actors alone.
    let warnings: Vec<String> = diagnose(&fixed)
        .into_iter()
        .filter(|d| d.error.category == "bynk.actor.claim_predicate_deprecated")
        .map(|d| d.error.message)
        .collect();
    assert!(
        warnings.iter().all(|m| !m.contains("of `N")),
        "a fixed actor still warns: {warnings:?}"
    );
    assert_eq!(
        warnings.len(),
        EQUALS_SHAPES.len() + 1,
        "the C actors and HCat still warn: {warnings:?}"
    );

    let tmp = std::env::temp_dir().join(format!("bynk-claim-deprecation-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("api.bynk"), &fixed).unwrap();

    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(&proj).target(BuildTarget::Workers),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the project to Workers:\n{}",
            bynk_driver::render::render_project_errors(&failure.flatten())
        ),
    };

    let run_dir = tmp.join("run");
    for (path, doc) in &out.artefacts.docs {
        let target = run_dir.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, doc.text()).unwrap();
    }
    bynk_testkit::write_runtime_modules(&run_dir).unwrap();
    fs::write(
        run_dir.join("driver.ts"),
        DRIVER_TS.replace("__SHAPES__", &EQUALS_SHAPES.len().to_string()),
    )
    .unwrap();
    fs::write(run_dir.join("tsconfig.json"), TSCONFIG_JSON).unwrap();
    fs::write(run_dir.join("package.json"), "{ \"type\": \"module\" }").unwrap();

    let (program, prefix) = &runner;
    let (ok, msg) = run(program, prefix, &["-p", "tsconfig.json"], &run_dir);
    assert!(ok, "tsc failed on the worker:\n{msg}");

    let (ok, msg) = run("node", &[], &["js/driver.js"], &run_dir);
    assert!(
        ok && msg.contains("ALL OK"),
        "claim-deprecation driver did not pass:\n{msg}"
    );
    let _ = fs::remove_dir_all(&tmp);
}
