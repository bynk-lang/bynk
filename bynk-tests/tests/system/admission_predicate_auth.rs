//! The envelope-refinement track (S1): the 401/403/allow trichotomy for an **open admission
//! predicate**, an ordinary expression over `identity` and `claims`
//! (`actor Admin = User where claims.get("role") == Some("admin")`).
//!
//! The standing bypass-class guard for the emitted seam (ADR 0087), parallel to
//! `refinement_auth.rs`, which covers the closed catalogue. A Node driver signs JWTs and drives
//! the emitted compose surface. It asserts that a request is refused, never admitted, in every
//! case that must be refused:
//!
//! - no or invalid token → 401, even when the claims would satisfy the predicate;
//! - a verified token whose predicate is false → 403, for every claim type in the matrix
//!   (`false`, `"yes"`, `1`, `null`, `0`, `""`, `[]`, `["a"]`, `{}` and absent);
//! - a predicate that throws → 403, never allow;
//! - a token failing both the predicate and the identity projection → 401 (the recorded
//!   precedence change: the identity projects before the predicate);
//! - a binder-less handler whose predicate does not read `identity` does not project it.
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

const SOURCE: &str = r#"context api

type UserId = String where NonEmpty
type LongId = String where MinLength(8)

actor User { auth = Bearer(secret = "AUTH_JWT_SECRET"), identity = UserId }
actor Strict { auth = Bearer(secret = "STRICT_JWT_SECRET"), identity = LongId }

actor Admin = User where claims.get("role") == Some("admin")
actor Beta = User where claims.getBool("beta") == Some(true)
actor Staff = User where claims.getList("groups") is Some(gs) && gs.contains("staff")
actor Flagged = User where claims.has("flag")
actor Either = User where claims.get("role") == Some("a") || claims.get("role") == Some("b")
actor NotBanned = User where !(claims.get("status") == Some("banned"))
actor Throws = User where 10 / (if claims.has("zero") { 0 } else { 1 }) == 10
actor StrictAdmin = Strict where claims.get("role") == Some("admin")
actor RootOnly = Strict where identity.length() == 8

service api from http {
  on GET("/admin") () -> Effect[HttpResult[UserId]] by a: Admin { Ok(a.identity) }
  on GET("/beta") () -> Effect[HttpResult[String]] by Beta { Ok("beta") }
  on GET("/staff") () -> Effect[HttpResult[String]] by Staff { Ok("staff") }
  on GET("/flagged") () -> Effect[HttpResult[String]] by Flagged { Ok("flagged") }
  on GET("/either") () -> Effect[HttpResult[String]] by Either { Ok("either") }
  on GET("/notbanned") () -> Effect[HttpResult[String]] by NotBanned { Ok("notbanned") }
  on GET("/throws") () -> Effect[HttpResult[String]] by Throws { Ok("throws") }
  on GET("/strict-admin") () -> Effect[HttpResult[LongId]] by s: StrictAdmin { Ok(s.identity) }
  on GET("/strict-admin-nobinder") () -> Effect[HttpResult[String]] by StrictAdmin { Ok("ok") }
  on GET("/root") () -> Effect[HttpResult[String]] by RootOnly { Ok("root") }
}
"#;

const DRIVER_TS: &str = r#"import { compose } from "./workers/api/compose.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) throw new Error("FAIL: " + msg);
}

const AUTH = "auth-secret";
const STRICT = "strict-secret";
const env: any = { AUTH_JWT_SECRET: AUTH, STRICT_JWT_SECRET: STRICT };
// Each family of actors verifies under its own secret.
const secretOf = (route: string): string => (route.startsWith("strict") || route === "root" ? STRICT : AUTH);
const enc = new TextEncoder();

function b64url(s: string): string {
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
function bytesB64url(bytes: Uint8Array): string {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
async function signJwt(payload: Record<string, unknown>, secret: string): Promise<string> {
  const h = b64url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const p = b64url(JSON.stringify(payload));
  const key = await crypto.subtle.importKey(
    "raw", enc.encode(secret) as BufferSource,
    { name: "HMAC", hash: "SHA-256" }, false, ["sign"],
  );
  const sig = await crypto.subtle.sign("HMAC", key, enc.encode(`${h}.${p}`) as BufferSource);
  return `${h}.${p}.${bytesB64url(new Uint8Array(sig))}`;
}

const surface: any = compose(env);
const now = Math.floor(Date.now() / 1000);

// One request to `route` (`admin` → `http_GET_admin`) with a token carrying `claims`, signed with
// `secret` (or sent raw as `rawAuth`), answered by its HttpResult tag.
async function call(route: string, claims: Record<string, unknown> | null, secret = secretOf(route), rawAuth?: string): Promise<any> {
  const fn = surface["http_GET_" + route.replace(/-/g, "_")];
  const headers: Record<string, string> = {};
  if (rawAuth !== undefined) headers["Authorization"] = rawAuth;
  else if (claims !== null) {
    headers["Authorization"] = "Bearer " + await signJwt({ sub: "user-1", exp: now + 3600, ...claims }, secret);
  }
  return await fn(new Request("https://x/" + route, { method: "GET", headers }));
}
async function expectTag(what: string, route: string, claims: Record<string, unknown> | null, tag: string, secret = secretOf(route), rawAuth?: string): Promise<void> {
  const r = await call(route, claims, secret, rawAuth);
  assert(r.tag === tag, `${what}: expected ${tag}, got ${r.tag}`);
}

// 1. Unauthenticated: 401 whatever the claims would have said. A satisfying predicate cannot
//    stand in for verification.
await expectTag("no token", "admin", null, "Unauthorized");
await expectTag("garbage token", "admin", null, "Unauthorized", AUTH, "Bearer not.a.jwt");
await expectTag("not a bearer header", "admin", null, "Unauthorized", AUTH, "Basic abc");
await expectTag("satisfying claims, wrong secret", "admin", { role: "admin" }, "Unauthorized", "other-secret");
await expectTag("satisfying claims, expired", "admin", { role: "admin", exp: now - 3600 }, "Unauthorized");
for (const route of ["beta", "staff", "flagged", "either", "notbanned", "throws", "strict-admin", "root"]) {
  await expectTag("no token on /" + route, route, null, "Unauthorized");
}

// 2. Verified, predicate false: 403, distinct from 401.
await expectTag("no role", "admin", {}, "Forbidden");
await expectTag("other role", "admin", { role: "user" }, "Forbidden");
await expectTag("role is not a string", "admin", { role: ["admin"] }, "Forbidden");
await expectTag("role is true", "admin", { role: true }, "Forbidden");
await expectTag("role null", "admin", { role: null }, "Forbidden");
await expectTag("role in a different case", "admin", { role: "Admin" }, "Forbidden");

// 3. Verified, predicate true: the body runs and the identity is minted from `sub`.
let r = await call("admin", { role: "admin" });
assert(r.tag === "Ok" && r.value === "user-1", "admin role → body runs with the identity");

// 4. A boolean claim: only a JSON `true` admits. `false`, a string, a number, null, an empty
//    string, an array, an object and an absent claim are all refused (the type matrix).
await expectTag("beta true", "beta", { beta: true }, "Ok");
for (const [what, v] of [
  ["false", false], ["\"yes\"", "yes"], ["\"true\"", "true"], ["1", 1], ["null", null], ["0", 0],
  ["\"\"", ""], ["[]", []], ["[\"a\"]", ["a"]], ["[true]", [true]], ["{}", {}],
] as [string, unknown][]) {
  await expectTag("beta " + what, "beta", { beta: v }, "Forbidden");
}
await expectTag("beta absent", "beta", {}, "Forbidden");

// 5. A list claim: `Some` only for an array of strings, `[]` included, and the predicate tests
//    membership. An empty array, an array without the member, a string, a mixed array, an object
//    and an absent claim are refused; the retired catalogue's truthiness is not inherited.
await expectTag("groups with staff", "staff", { groups: ["a", "staff"] }, "Ok");
for (const [what, v] of [
  ["[]", []], ["[\"a\"]", ["a"]], ["\"staff\"", "staff"], ["[\"staff\", 1]", ["staff", 1]],
  ["[1]", [1]], ["{}", {}], ["null", null], ["true", true], ["0", 0],
] as [string, unknown][]) {
  await expectTag("groups " + what, "staff", { groups: v }, "Forbidden");
}
await expectTag("groups absent", "staff", {}, "Forbidden");

// 6. `has` is presence of any type, as documented: it admits `false`, `0`, `""` and `null`, and
//    refuses only an absent claim. (This is why it was never the automatic rewrite of the retired truthiness test.)
for (const v of [false, 0, "", null, "x", [], {}]) {
  await expectTag("flag " + JSON.stringify(v), "flagged", { flag: v }, "Ok");
}
await expectTag("flag absent", "flagged", {}, "Forbidden");

// 7. `||` and `!`.
await expectTag("either a", "either", { role: "a" }, "Ok");
await expectTag("either b", "either", { role: "b" }, "Ok");
await expectTag("either c", "either", { role: "c" }, "Forbidden");
await expectTag("either absent", "either", {}, "Forbidden");
await expectTag("not banned, absent", "notbanned", {}, "Ok");
await expectTag("not banned, ok", "notbanned", { status: "active" }, "Ok");
await expectTag("not banned, banned", "notbanned", { status: "banned" }, "Forbidden");

// 8. A predicate that throws is a refusal (403), never an admission. Here `10 / 0` traps.
await expectTag("predicate throws", "throws", { zero: true }, "Forbidden");
await expectTag("predicate does not throw, true", "throws", {}, "Ok");

// 9. Precedence: the identity projects before the predicate. `sub` "user-1" is too short for
//    `LongId` (MinLength(8)), so a binder route is 401 whether or not the predicate holds.
const longSub = (claims: Record<string, unknown>) => ({ sub: "user-12345", ...claims });
await expectTag("strict: fails predicate and projection", "strict-admin", {}, "Unauthorized");
await expectTag("strict: passes predicate, fails projection", "strict-admin", { role: "admin" }, "Unauthorized");
await expectTag("strict: passes projection, fails predicate", "strict-admin", longSub({}), "Forbidden");
r = await call("strict-admin", longSub({ role: "admin" }));
assert(r.tag === "Ok" && r.value === "user-12345", "strict: passes both → body runs");

// 10. A binder-less handler whose predicate does not read `identity` does not project it: the
//     short `sub` that fails `LongId` is not refused, and the predicate alone decides.
await expectTag("no binder, no identity read: admin", "strict-admin-nobinder", { role: "admin" }, "Ok");
await expectTag("no binder, no identity read: not admin", "strict-admin-nobinder", {}, "Forbidden");

// 11. A predicate that reads `identity` projects it even with no binder, so a `sub` that does not
//     satisfy the identity type is 401 and one that does is judged by the predicate. `RootOnly`
//     admits an identity of exactly eight characters.
await expectTag("identity read: sub fails the type", "root", {}, "Unauthorized");
await expectTag("identity read: sub passes, predicate false", "root", longSub({}), "Forbidden");
r = await call("root", { sub: "rootroot" });
assert(r.tag === "Ok", "identity read: sub of length 8 → admitted");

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
fn open_admission_predicate_enforces_401_403_allow_trichotomy() {
    let runner = match discover_tsc() {
        Some(r) => r,
        None => {
            eprintln!(
                "\n!!! ADMISSION PREDICATE VERIFICATION SKIPPED !!!\nno tsc runner on PATH.\n"
            );
            if std::env::var(REQUIRE_ENV).is_ok() {
                panic!("{REQUIRE_ENV} is set but no tsc runner was found");
            }
            return;
        }
    };
    if !tool_exists("node") {
        eprintln!("\n!!! ADMISSION PREDICATE VERIFICATION SKIPPED !!!\n`node` is not on PATH.\n");
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("{REQUIRE_ENV} is set but `node` was not found");
        }
        return;
    }

    let tmp = std::env::temp_dir().join(format!("bynk-admission-predicate-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("api.bynk"), SOURCE).unwrap();

    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(&proj).target(BuildTarget::Workers),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the refinement project to Workers:\n{}",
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
    fs::write(run_dir.join("driver.ts"), DRIVER_TS).unwrap();
    fs::write(run_dir.join("tsconfig.json"), TSCONFIG_JSON).unwrap();
    fs::write(run_dir.join("package.json"), "{ \"type\": \"module\" }").unwrap();

    let (program, prefix) = &runner;
    let (ok, msg) = run(program, prefix, &["-p", "tsconfig.json"], &run_dir);
    assert!(ok, "tsc failed on the refinement-auth worker:\n{msg}");

    let (ok, msg) = run("node", &[], &["js/driver.js"], &run_dir);
    assert!(
        ok && msg.contains("ALL OK"),
        "refinement-auth driver did not pass:\n{msg}"
    );
    let _ = fs::remove_dir_all(&tmp);
}
