//! The envelope-refinement track (S2): an `Oidc` actor can be refined, and the open admission
//! predicate answers `401` / `403` / allow at the emitted seam.
//!
//! The bypass-class guard (ADR 0087) for the `Oidc` refinement seam. A Node driver stands up an
//! in-process JWKS, signs RS256 tokens and drives the emitted compose surface. It asserts that:
//!
//! - every unverified token is `401` even when its claims satisfy the predicate: none, garbage,
//!   a forged signature (a key the JWKS does not publish), the wrong issuer, the wrong audience,
//!   an expired token;
//! - a verified token whose predicate is false is `403` (distinct from `401`), across the claim
//!   types a string, boolean and list test must refuse;
//! - a predicate that throws is `403`, never an admission;
//! - the identity projects before the predicate, so a token failing both is `401`;
//! - a verified token whose predicate holds runs the body and mints the identity.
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

actor Workload { auth = Oidc(issuer = "https://issuer.test", audience = "my-api", jwks = "https://issuer.test/jwks.json"), identity = UserId }
actor Strict { auth = Oidc(issuer = "https://issuer.test", audience = "my-api", jwks = "https://issuer.test/jwks.json"), identity = LongId }

actor Prod = Workload where claims.get("environment") == Some("prod")
actor Beta = Workload where claims.getBool("beta") == Some(true)
actor Deployer = Workload where claims.getList("roles") is Some(rs) && rs.contains("deploy")
actor Throws = Workload where 10 / (if claims.has("zero") { 0 } else { 1 }) == 10
actor StrictProd = Strict where claims.get("environment") == Some("prod")

service api from http {
  on GET("/prod") () -> Effect[HttpResult[UserId]] by p: Prod { Ok(p.identity) }
  on GET("/beta") () -> Effect[HttpResult[String]] by Beta { Ok("beta") }
  on GET("/deploy") () -> Effect[HttpResult[String]] by Deployer { Ok("deploy") }
  on GET("/throws") () -> Effect[HttpResult[String]] by Throws { Ok("throws") }
  on GET("/strict") () -> Effect[HttpResult[LongId]] by s: StrictProd { Ok(s.identity) }
}
"#;

const DRIVER_TS: &str = r#"import { compose } from "./workers/api/compose.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) throw new Error("FAIL: " + msg);
}

const ISS = "https://issuer.test";
const AUD = "my-api";
const JWKS = "https://issuer.test/jwks.json";
const enc = new TextEncoder();

function b64url(s: string): string {
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
function bytesB64url(bytes: Uint8Array): string {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
async function rsaKeypair(kid: string): Promise<{ priv: CryptoKey; jwk: JsonWebKey }> {
  const kp = (await crypto.subtle.generateKey(
    { name: "RSASSA-PKCS1-v1_5", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: "SHA-256" },
    true,
    ["sign", "verify"],
  )) as CryptoKeyPair;
  const jwk = await crypto.subtle.exportKey("jwk", kp.publicKey);
  return { priv: kp.privateKey, jwk: { ...jwk, kid, alg: "RS256", use: "sig" } as JsonWebKey };
}
async function sign(payload: Record<string, unknown>, priv: CryptoKey): Promise<string> {
  const h = b64url(JSON.stringify({ alg: "RS256", typ: "JWT", kid: "k1" }));
  const p = b64url(JSON.stringify(payload));
  const sig = await crypto.subtle.sign("RSASSA-PKCS1-v1_5", priv, enc.encode(`${h}.${p}`) as BufferSource);
  return `${h}.${p}.${bytesB64url(new Uint8Array(sig))}`;
}

const now = Math.floor(Date.now() / 1000);
const signer = await rsaKeypair("k1");
const attacker = await rsaKeypair("k1"); // same kid, a key the JWKS does not publish

globalThis.fetch = (async (input: RequestInfo | URL): Promise<Response> => {
  const url = typeof input === "string" ? input : input instanceof URL ? input.href : (input as Request).url;
  if (url === JWKS) return new Response(JSON.stringify({ keys: [signer.jwk] }), { status: 200 });
  return new Response("not found", { status: 404 });
}) as typeof fetch;

const surface: any = compose({});

type Overrides = { sub?: string; iss?: string; aud?: string; exp?: number; key?: CryptoKey };
async function call(route: string, claims: Record<string, unknown> | null, o: Overrides = {}, raw?: string): Promise<string> {
  const headers: Record<string, string> = {};
  if (raw !== undefined) headers["Authorization"] = raw;
  else if (claims !== null) {
    const payload = { sub: o.sub ?? "workload-1", iss: o.iss ?? ISS, aud: o.aud ?? AUD, exp: o.exp ?? now + 3600, ...claims };
    headers["Authorization"] = "Bearer " + (await sign(payload, o.key ?? signer.priv));
  }
  const r = await surface["http_GET_" + route](new Request("https://x/" + route, { method: "GET", headers }));
  return r.tag;
}
async function expectTag(what: string, route: string, claims: Record<string, unknown> | null, tag: string, o: Overrides = {}, raw?: string): Promise<void> {
  const got = await call(route, claims, o, raw);
  assert(got === tag, `${what}: expected ${tag}, got ${got}`);
}

const prod = { environment: "prod" };

// 1. Unverified is 401, even with claims that satisfy the predicate.
await expectTag("no token", "prod", null, "Unauthorized");
await expectTag("garbage token", "prod", null, "Unauthorized", {}, "Bearer not.a.jwt");
await expectTag("not a bearer header", "prod", null, "Unauthorized", {}, "Basic abc");
await expectTag("forged signature", "prod", prod, "Unauthorized", { key: attacker.priv });
await expectTag("wrong issuer", "prod", prod, "Unauthorized", { iss: "https://evil.test" });
await expectTag("wrong audience", "prod", prod, "Unauthorized", { aud: "other-api" });
await expectTag("expired", "prod", prod, "Unauthorized", { exp: now - 3600 });
for (const route of ["beta", "deploy", "throws", "strict"]) {
  await expectTag("no token on /" + route, route, null, "Unauthorized");
}

// 2. Verified, predicate false: 403.
await expectTag("no environment", "prod", {}, "Forbidden");
await expectTag("other environment", "prod", { environment: "staging" }, "Forbidden");
await expectTag("environment in a different case", "prod", { environment: "PROD" }, "Forbidden");
await expectTag("environment is a list", "prod", { environment: ["prod"] }, "Forbidden");
await expectTag("environment is true", "prod", { environment: true }, "Forbidden");
for (const v of [false, "true", "yes", 1, 0, null, "", [], ["a"], {}]) {
  await expectTag("beta = " + JSON.stringify(v), "beta", { beta: v }, "Forbidden");
}
await expectTag("beta absent", "beta", {}, "Forbidden");
for (const v of [[], ["a"], "deploy", ["deploy", 1], [1], {}, null, true]) {
  await expectTag("roles = " + JSON.stringify(v), "deploy", { roles: v }, "Forbidden");
}
await expectTag("roles absent", "deploy", {}, "Forbidden");

// 3. Verified, predicate true: the body runs.
await expectTag("beta true", "beta", { beta: true }, "Ok");
await expectTag("deployer", "deploy", { roles: ["a", "deploy"] }, "Ok");
{
  const token = await sign({ sub: "workload-1", iss: ISS, aud: AUD, exp: now + 3600, ...prod }, signer.priv);
  const r = await surface.http_GET_prod(new Request("https://x/prod", { headers: { Authorization: "Bearer " + token } }));
  assert(r.tag === "Ok" && r.value === "workload-1", "prod workload runs the body with the identity from sub");
}

// 4. A predicate that throws is 403, never an admission (`10 / 0` traps).
await expectTag("predicate throws", "throws", { zero: true }, "Forbidden");
await expectTag("predicate does not throw", "throws", {}, "Ok");

// 5. Precedence: the identity projects before the predicate. `sub` "short" fails `LongId`
//    (MinLength(8)), so the binder route is 401 whether or not the predicate holds.
await expectTag("strict: fails predicate and projection", "strict", {}, "Unauthorized", { sub: "short" });
await expectTag("strict: passes predicate, fails projection", "strict", prod, "Unauthorized", { sub: "short" });
await expectTag("strict: passes projection, fails predicate", "strict", {}, "Forbidden", { sub: "workload-long" });
{
  const token = await sign({ sub: "workload-long", iss: ISS, aud: AUD, exp: now + 3600, ...prod }, signer.priv);
  const r = await surface.http_GET_strict(new Request("https://x/strict", { headers: { Authorization: "Bearer " + token } }));
  assert(r.tag === "Ok" && r.value === "workload-long", "strict: passes both, the body runs");
}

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
fn oidc_refinement_enforces_401_403_allow() {
    let runner = match discover_tsc() {
        Some(r) => r,
        None => {
            eprintln!("\n!!! OIDC REFINEMENT VERIFICATION SKIPPED !!!\nno tsc runner on PATH.\n");
            if std::env::var(REQUIRE_ENV).is_ok() {
                panic!("{REQUIRE_ENV} is set but no tsc runner was found");
            }
            return;
        }
    };
    if !tool_exists("node") {
        eprintln!("\n!!! OIDC REFINEMENT VERIFICATION SKIPPED !!!\n`node` is not on PATH.\n");
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("{REQUIRE_ENV} is set but `node` was not found");
        }
        return;
    }

    let tmp = std::env::temp_dir().join(format!("bynk-oidc-refinement-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("api.bynk"), SOURCE).unwrap();

    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(&proj).target(BuildTarget::Workers),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the Oidc refinement project to Workers:\n{}",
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
    assert!(ok, "tsc failed on the Oidc refinement worker:\n{msg}");

    let (ok, msg) = run("node", &[], &["js/driver.js"], &run_dir);
    assert!(
        ok && msg.contains("ALL OK"),
        "Oidc refinement driver did not pass:\n{msg}"
    );
    let _ = fs::remove_dir_all(&tmp);
}
