//! #3519 (slice 1b): the `bynk.html.rewriter` conformance corpus, on a real `workerd`.
//!
//! `bynk-emit/runtime/test/htmlrewriter_corpus.json` is 25 cases: an input, the steps a rewriter holds,
//! and the exact output lol-html gives. The runtime's own test runs every case on the pinned
//! `html-rewriter-wasm` engine (what `bynk test` rewrites with, since Node has no `HTMLRewriter`);
//! this test runs the same file on workerd's native `HTMLRewriter`, through the same adapter module
//! (`runtime/src/htmlrewrite.ts`), and compares the bytes. Both engines agree with one set of expected
//! outputs, so they agree with each other byte for byte. The pinned package is old and has one
//! maintainer, and never takes a Dependabot update: when workerd's lol-html moves, this test is what
//! fails, not a version bump.
//!
//! The same toolchain skip and `BYNK_REQUIRE_WORKERD` gate as the other workerd tests; see
//! `idempotency_workerd.rs`.

#[path = "../require/mod.rs"]
mod require;
#[path = "../tools/mod.rs"]
mod tools;
#[path = "../wrangler/mod.rs"]
mod wrangler;

use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_WORKERD";

const WORKER: &str = "\
import corpus from \"./corpus.json\";
import { __bynkRewriterEmpty, __bynkRewriterHandle, __bynkRewriterOn } from \"./htmlrewriter.ts\";
import { __bynkRewriteHtml, __bynkTransform } from \"./htmlrewrite.ts\";

const enc = new TextEncoder();
const dec = new TextDecoder();
const text = (r: any): string => (r.tag === \"Ok\" ? dec.decode(r.value) : \"ERR \" + JSON.stringify(r.error));

// The callback half of the conformance: the same cases the runtime's own test runs on the WASM engine.
async function callbacks() {
  const seen: unknown[] = [];
  const marked = __bynkRewriterHandle(__bynkRewriterEmpty(), \"a[href]\", (el: any) => {
    seen.push(el);
    return [{ tag: \"SetAttr\", name: \"data-n\", value: String(el.attributes.length) }, { tag: \"AppendText\", text: \"!\" }];
  });
  const markedOut = text(await __bynkTransform(marked, enc.encode('<A HREF=\"/x\" Id=k>go</A><a>no</a><a href=/y>b</a>')));
  let order = __bynkRewriterOn(__bynkRewriterEmpty(), \"p\", [{ tag: \"Append\", markup: \"1\" }]);
  order = __bynkRewriterHandle(order, \"p\", () => [{ tag: \"Append\", markup: \"2\" }]);
  order = __bynkRewriterOn(order, \"p\", [{ tag: \"Append\", markup: \"3\" }]);
  const orderOut = text(await __bynkTransform(order, enc.encode(\"<p>x</p>\")));
  // The snapshot is what a browser reads: attribute values are decoded.
  const decoded: unknown[] = [];
  const peek = __bynkRewriterHandle(__bynkRewriterEmpty(), \"a\", (el: any) => {
    decoded.push(el.attributes);
    return [];
  });
  await __bynkTransform(peek, enc.encode('<a title=\"Tom &amp; Jerry\" href=\"java&Tab;script&colon;alert(1)\" data-n=\"&#106;&#x6A;&lt;&quot;\">x</a>'));
  // What the page decides is a `Refused` result, not a throw: a callback's edit judged against its element,
  // and KeepContent on an element whose content is text (it would write that text into the parent as markup).
  const refusal = async (html: string, selector: string, edit: object, constant = false): Promise<string> => {
    const base = __bynkRewriterEmpty();
    const r = constant ? __bynkRewriterOn(base, selector, [edit as never]) : __bynkRewriterHandle(base, selector, () => [edit as never]);
    const out: any = await __bynkTransform(r, enc.encode(html));
    return out.tag === \"Err\" && out.error.tag === \"Refused\" ? String(out.error.reason) : \"NOT REFUSED \" + JSON.stringify(out);
  };
  const fault = await refusal(\"<script>y</script>\", \"script\", { tag: \"Append\", markup: \"x\" });
  const metaFault = await refusal('<meta http-equiv=\"refresh\" content=\"0\">', \"meta\", { tag: \"SetAttr\", name: \"content\", value: \"x\" });
  const svgFault = await refusal(\"<svg><animate values=x></animate></svg>\", \"animate\", { tag: \"SetAttr\", name: \"values\", value: \"x\" });
  const foreignObjectFault = await refusal(\"<svg><foreignObject></foreignObject></svg>\", \"foreignObject\", { tag: \"RemoveAttr\", name: \"x\" });
  const keepFault = await refusal(\"<script>var s = '<img src=x onerror=alert(1)>'</script>\", \"script\", { tag: \"KeepContent\" }, true);
  const keepTextarea = await refusal(\"<textarea><p>x</p></textarea>\", \"textarea\", { tag: \"KeepContent\" });
  return { markedOut, seen, orderOut, fault, decoded, metaFault, svgFault, foreignObjectFault, keepFault, keepTextarea };
}

export default {
  async fetch(): Promise<Response> {
    const results: { name: string; out: string }[] = [];
    for (const c of corpus as { name: string; input: string; steps: never[] }[]) {
      const out = dec.decode(await __bynkRewriteHtml(c.steps, enc.encode(c.input)));
      results.push({ name: c.name, out });
    }
    return Response.json({ results, callbacks: await callbacks() });
  },
};
";

const WRANGLER: &str = "\
name = \"rewriter-conformance\"
main = \"worker.ts\"
compatibility_date = \"2026-08-11\"
compatibility_flags = [\"global_fetch_strictly_public\", \"nodejs_als\"]
";

fn skip(reason: &str) -> bool {
    if require::is_required(REQUIRE_ENV) {
        panic!("{REQUIRE_ENV} is set but {reason}");
    }
    eprintln!("\n!!! HTML REWRITER CONFORMANCE (WORKERD) SKIPPED !!!\n{reason}\n");
    true
}

/// `GET path` on `port`, as `(status, body bytes)`. The body is kept as bytes until it is whole: a
/// chunk boundary may fall inside a multi-byte character, so nothing is decoded piece by piece.
fn get(port: u16, path: &str) -> Result<(u16, Vec<u8>), String> {
    let addr = format!("127.0.0.1:{port}");
    let mut stream = std::net::TcpStream::connect_timeout(
        &addr.parse().map_err(|e| format!("{e}"))?,
        Duration::from_secs(2),
    )
    .map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .map_err(|e| e.to_string())?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let split = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| {
            format!(
                "unparseable response: {:?}",
                String::from_utf8_lossy(&bytes)
            )
        })?;
    let head = String::from_utf8_lossy(&bytes[..split]).into_owned();
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("unparseable response: {head:?}"))?;
    let body = bytes[split + 4..].to_vec();
    let chunked = head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked");
    Ok((status, if chunked { dechunk(&body) } else { body }))
}

/// The body of a chunked response, joined, on raw bytes.
fn dechunk(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(eol) = rest.windows(2).position(|w| w == b"\r\n") {
        let size = String::from_utf8_lossy(&rest[..eol]);
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else {
            return body.to_vec();
        };
        if n == 0 {
            return out;
        }
        let tail = &rest[eol + 2..];
        let (chunk, after) = tail.split_at(n.min(tail.len()));
        out.extend_from_slice(chunk);
        rest = after.strip_prefix(b"\r\n").unwrap_or(after);
    }
    body.to_vec()
}

fn corpus_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../bynk-emit/runtime/test/htmlrewriter_corpus.json")
}

/// The runtime's `src/<name>.ts`: the rewriter's steps, the runner that applies them, and the `Result` it answers.
fn runtime_path(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../bynk-emit/runtime/src/{name}.ts"))
}

#[test]
fn the_corpus_rewrites_byte_for_byte_on_workerd() {
    if !tools::tool_exists("npx") && skip("`npx` is not on PATH") {
        return;
    }
    let tmp =
        std::env::temp_dir().join(format!("bynk-html-rewriter-workerd-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let dir = tmp.join("worker");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("wrangler.toml"), WRANGLER).unwrap();
    fs::write(dir.join("worker.ts"), WORKER).unwrap();
    fs::copy(corpus_path(), dir.join("corpus.json")).unwrap();
    for name in ["htmlrewriter", "htmlrewrite", "htmlentities", "result"] {
        fs::copy(runtime_path(name), dir.join(format!("{name}.ts"))).unwrap();
    }

    let [port, inspector] = wrangler::ports::free_ports();
    let log_path = tmp.join("wrangler.log");
    let out_log = fs::File::create(&log_path).unwrap();
    let err_log = out_log.try_clone().unwrap();
    let spawned = wrangler::Wrangler::spawn(
        wrangler::npx()
            .args([
                "dev",
                "--port",
                &port.to_string(),
                "--inspector-port",
                &inspector.to_string(),
                "--persist-to",
            ])
            .arg(tmp.join("state"))
            .current_dir(&dir)
            .stdout(Stdio::from(out_log))
            .stderr(Stdio::from(err_log)),
        &tmp.join("registry"),
    );
    let Ok(server) = spawned else {
        skip("could not launch npx");
        return;
    };
    if let Err(why) = wrangler::wait_until_ready(&log_path, port, &|| get(port, "/").is_ok()) {
        let said = fs::read_to_string(&log_path).unwrap_or_default();
        drop(server);
        skip(&format!(
            "{why} (likely no network to provision {})\n--- wrangler log ---\n{said}",
            wrangler::SPEC
        ));
        let _ = fs::remove_dir_all(&tmp);
        return;
    }
    let got = get(port, "/");
    drop(server);
    let log = fs::read_to_string(&log_path).unwrap_or_default();
    let _ = fs::remove_dir_all(&tmp);

    let (status, body) = got.expect("the worker answers");
    assert_eq!(
        status,
        200,
        "{}\n--- wrangler log ---\n{log}",
        String::from_utf8_lossy(&body)
    );
    let answer: serde_json::Value = serde_json::from_slice(&body)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&body)));
    let results: Vec<serde_json::Value> = answer["results"].as_array().cloned().unwrap_or_default();
    let corpus: Vec<serde_json::Value> =
        serde_json::from_str(&fs::read_to_string(corpus_path()).unwrap()).unwrap();
    assert_eq!(corpus.len(), 25, "the corpus is 25 cases");
    assert_eq!(results.len(), corpus.len(), "one result per case");
    let mut failures = Vec::new();
    for (case, result) in corpus.iter().zip(&results) {
        let name = case["name"].as_str().unwrap();
        if result["out"] != case["expected"] {
            failures.push(format!(
                "{name}:\n  workerd  {}\n  expected {}",
                result["out"], case["expected"]
            ));
        }
    }
    // The callback half: a snapshot with lower-cased names, edits applied, steps in order, and the raw-text
    // refusal a fault, on workerd's own engine as on the WASM one.
    let cb = &answer["callbacks"];
    if cb["markedOut"]
        != "<A HREF=\"/x\" Id=k data-n=\"2\">go!</A><a>no</a><a href=/y data-n=\"1\">b!</a>"
    {
        failures.push(format!("callback edits applied: {}", cb["markedOut"]));
    }
    let seen = serde_json::json!([
        { "tagName": "a", "attributes": [{ "name": "href", "value": "/x" }, { "name": "id", "value": "k" }] },
        { "tagName": "a", "attributes": [{ "name": "href", "value": "/y" }] },
    ]);
    if cb["seen"] != seen {
        failures.push(format!("callback snapshot: {}", cb["seen"]));
    }
    if cb["orderOut"] != "<p>x123</p>" {
        failures.push(format!("step order: {}", cb["orderOut"]));
    }
    if !cb["fault"]
        .as_str()
        .unwrap_or_default()
        .contains("raw text")
    {
        failures.push(format!(
            "a content edit inside a script is a fault: {}",
            cb["fault"]
        ));
    }
    let decoded = serde_json::json!([[
        { "name": "title", "value": "Tom & Jerry" },
        { "name": "href", "value": "java\tscript:alert(1)" },
        { "name": "data-n", "value": "jj<\"" },
    ]]);
    if cb["decoded"] != decoded {
        failures.push(format!(
            "the snapshot's values are decoded: {}",
            cb["decoded"]
        ));
    }
    for (key, want) in [
        ("metaFault", "decides how the rest"),
        ("svgFault", "not an HTML element"),
        ("foreignObjectFault", "not an HTML element"),
        ("keepFault", "KeepContent cannot unwrap"),
        ("keepTextarea", "KeepContent cannot unwrap"),
    ] {
        if !cb[key].as_str().unwrap_or_default().contains(want) {
            failures.push(format!("{key} should say `{want}`: {}", cb[key]));
        }
    }
    assert!(
        failures.is_empty(),
        "workerd's HTMLRewriter and the pinned WASM engine disagree on:\n{}",
        failures.join("\n")
    );
}
