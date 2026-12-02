//! #3927 (typed HTML, slice 8): `security { csp: computed }` on the emitted Worker entry.
//!
//! The fixture `3927_computed_csp` is compiled for Workers and driven through its `fetch` under Node.
//! The pages are rendered, the text of each inline `<script>` and `<style>` in them is hashed with
//! the platform's own SHA-256 (Node's crypto, not the compiler's), and the `Content-Security-Policy`
//! header must list exactly those hashes: no more (the commons the service does not use, a JSON data
//! block and `speculationrules` are not code a page runs, or are not this service's) and no fewer.
//! A template written with CRLF line endings and a fragment written with `\r\n` hash as their LF
//! twin does, since a browser reads both as LF.

use std::path::PathBuf;

const DRIVER_TS: &str = r#"
import worker from "./workers/t-web/index.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) {
    throw new Error(`assertion failed: ${msg}`);
  }
}

const env = {} as never;

async function sha256(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  let bin = "";
  for (const b of new Uint8Array(digest)) bin += String.fromCharCode(b);
  return `'sha256-${btoa(bin)}'`;
}

// The text of each `<tag>` in `html` that a browser runs or applies. A script is skipped when its type
// says it is data (a JSON block, speculation rules), as a browser does not run it.
function inline(html: string, tag: "script" | "style"): string[] {
  const out: string[] = [];
  const re = new RegExp(`<${tag}([^>]*)>([\\s\\S]*?)</${tag}>`, "gi");
  for (const m of html.matchAll(re)) {
    const attrs = m[1] ?? "";
    if (tag === "script" && /type\s*=\s*"(application\/json|speculationrules)"/i.test(attrs)) continue;
    out.push(m[2] ?? "");
  }
  return out;
}

const sorted = (xs: Iterable<string>): string[] => [...new Set(xs)].sort();

async function main(): Promise<void> {
  const scripts: string[] = [];
  const styles: string[] = [];
  const policies = new Set<string>();
  for (const [path, status] of [["/", 200], ["/crlf", 200], ["/lf", 200], ["/missing", 404]] as const) {
    const r = await worker.fetch(new Request(`https://x.test${path}`), env);
    assert(r.status === status, `GET ${path} is ${status} (got ${r.status})`);
    const body = await r.text();
    policies.add(r.headers.get("content-security-policy") ?? "");
    for (const s of inline(body, "script")) scripts.push(await sha256(s));
    for (const s of inline(body, "style")) styles.push(await sha256(s));
  }
  // Every page of the service is sent one policy.
  assert(policies.size === 1, `one policy for every page (got ${[...policies].join(" | ")})`);
  const [csp] = [...policies];
  const want =
    `script-src 'self' ${sorted(scripts).join(" ")}; ` +
    `style-src 'self' ${sorted(styles).join(" ")}; ` +
    `object-src 'none'; base-uri 'none'; frame-ancestors 'none'`;
  assert(csp === want, `the header lists exactly the page's hashes\n got: ${csp}\nwant: ${want}`);
  // The shell's script, the widget's, and the CRLF and LF fragments (one text, so one hash).
  assert(sorted(scripts).length === 3, `three distinct scripts (got ${sorted(scripts).length})`);
  assert(sorted(styles).length === 2, `two distinct styles (got ${sorted(styles).length})`);

  // The CRLF fragment and the LF one are served the same text, so they are listed once.
  const crlf = await (await worker.fetch(new Request("https://x.test/crlf"), env)).text();
  const lf = await (await worker.fetch(new Request("https://x.test/lf"), env)).text();
  assert(crlf === lf && !crlf.includes("\r"), "a fragment written with CRLF is served as LF");
  const crlfHash = await sha256("let a = 1;\r\nlet b = 2;\r\n");
  assert(!csp.includes(crlfHash), "the policy has no hash of the CRLF text, which no browser sees");

  // The unused commons' script is not in the policy.
  assert(!csp.includes(await sha256("unused();")), "a commons the service does not use is not listed");
  // JSON is not a page.
  const json = await worker.fetch(new Request("https://x.test/json"), env);
  assert(json.headers.get("content-security-policy") === null, "a JSON answer has no policy");

  console.log("ALL OK");
}

main().catch((e: unknown) => {
  console.error(e);
  throw e;
});
"#;

/// Compile `fixture` (a `positive/` directory with a manifest) for Workers and run `driver` on it.
fn run(fixture: &str, driver: &str) {
    let Some(runner) = super::http_limits_behaviour::toolchain() else {
        return;
    };
    let root: PathBuf = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/positive/{fixture}"));
    let paths = bynk_driver::project::try_read_project_paths(&root).expect("well-formed manifest");
    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_split(root, paths)
            .target(bynk_driver::project::BuildTarget::Workers),
    )
    .map_err(bynk_driver::project::ProjectFailure::flatten)
    .expect("the fixture must compile");
    let docs = out
        .artefacts
        .docs
        .iter()
        .map(|(path, doc)| (path.clone(), doc.text().to_string()));
    super::http_limits_behaviour::run_built(fixture, docs, &runner, driver);
}

#[test]
fn computed_csp_lists_exactly_the_hashes_of_the_pages_inline_code() {
    run("3927_computed_csp", DRIVER_TS);
}

/// A service with `csp: computed` that proxies: its own pages (`Respond(Page(…))`, `PageError`) get the
/// computed policy, and a forwarded page the upstream gave no policy gets the framing policy alone, so the
/// proxied site is not broken by hashes of scripts that are not its own. An upstream's own policy is kept.
const FORWARD_DRIVER_TS: &str = r#"
import worker from "./workers/demo/index.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) {
    throw new Error(`assertion failed: ${msg}`);
  }
}

const env = {} as never;

async function sha256(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  let bin = "";
  for (const b of new Uint8Array(digest)) bin += String.fromCharCode(b);
  return `'sha256-${btoa(bin)}'`;
}

// The upstream: an HTML page with no policy of its own, and one with its own.
let upstreamPolicy: string | null = null;
globalThis.fetch = (async () => {
  const headers = new Headers({ "content-type": "text/html; charset=utf-8" });
  if (upstreamPolicy !== null) headers.set("content-security-policy", upstreamPolicy);
  return new Response("<p>upstream</p><script>theirs();</script>", { headers });
}) as typeof fetch;

async function main(): Promise<void> {
  // A forwarded page with no policy of its own: the framing policy, not the computed one.
  let r = await worker.fetch(new Request("https://x.test/blog/post"), env);
  assert(r.status === 200, `GET /blog/post is 200 (got ${r.status})`);
  assert((await r.text()).includes("theirs()"), "the upstream's page is forwarded as it is");
  assert(
    r.headers.get("content-security-policy") === "frame-ancestors 'none'",
    `a forwarded page is given the framing policy alone (got ${r.headers.get("content-security-policy")})`,
  );

  // A forwarded page with a policy of its own keeps it.
  upstreamPolicy = "default-src 'self'";
  r = await worker.fetch(new Request("https://x.test/blog/post"), env);
  assert(
    r.headers.get("content-security-policy") === "default-src 'self'",
    `an upstream's own policy is kept (got ${r.headers.get("content-security-policy")})`,
  );

  // The service's own answer is given the computed policy, listing its own pages' scripts.
  r = await worker.fetch(new Request("https://x.test/closed/x"), env);
  assert(r.status === 200, `GET /closed/x is 200 (got ${r.status})`);
  const csp = r.headers.get("content-security-policy") ?? "";
  for (const own of ["closed();", "down();"]) {
    assert(csp.includes(await sha256(own)), `the computed policy lists ${own} (got ${csp})`);
  }
  assert(!csp.includes(await sha256("theirs();")), "the upstream's script is not listed");
  assert(csp.startsWith("script-src 'self' 'sha256-"), `a computed policy (got ${csp})`);

  console.log("ALL OK");
}

main().catch((e: unknown) => {
  console.error(e);
  throw e;
});
"#;

#[test]
fn computed_csp_on_a_pass_through_service_does_not_reach_a_forwarded_page() {
    run("3927_computed_csp_forward", FORWARD_DRIVER_TS);
}
