//! #2466: `bynk mcp` over its real transport — spawn the binary, speak JSON-RPC
//! on stdio, initialise, list the tools, and call each one against a small
//! project on disk. The protocol loop and the renderers have unit tests beside
//! them; this proves the wiring: the subcommand, the workspace boundary, and
//! the answers an agent would actually read.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const MANIFEST: &str =
    "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n";

const APP: &str = r#"context shop

---
An item for sale; the quantity is positive at the boundary.
---
type Item = {
  id:  String,
  qty: Int where Positive,
}

service api from http { limits { maxBody: 1_048_576 }
  on POST("/items") (body: Item) -> Effect[HttpResult[Item]] by Visitor {
    Created(body)
  }
}
"#;

/// A second unit with a deliberate error, so diagnostics have something to say.
/// A unit whose parameter `total` shadows `fn total` in `src/shop.bynk`'s sibling.
const SHADOW: &str = "commons shadow\n\nfn total() -> Int { 1 }\n";
const SHADOWED: &str = "commons shadowed\n\nfn sum(total: Int) -> Int { total }\n";

const BROKEN: &str = "commons broken\n\ntype Bad = {\n  x: Missing,\n}\n";

/// A throwaway project, removed on drop.
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("bynk-mcp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("bynk.toml"), MANIFEST).unwrap();
        std::fs::write(root.join("src/shop.bynk"), APP).unwrap();
        std::fs::write(root.join("src/broken.bynk"), BROKEN).unwrap();
        Self(root.canonicalize().unwrap())
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run `bynk mcp <dir>` with every request on stdin, then close it (which ends
/// the server) and return the replies in order.
fn session(dir: &Path, requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .arg("mcp")
        .arg(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bynk mcp");
    let mut stdin = child.stdin.take().unwrap();
    for r in requests {
        writeln!(stdin, "{r}").unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| {
            serde_json::from_str(l).unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {l}"))
        })
        .collect()
}

fn call(id: u64, tool: &str, args: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":tool,"arguments":args}})
}

/// A tool reply's text and whether it is flagged an error.
fn text(reply: &Value) -> (&str, bool) {
    let r = &reply["result"];
    (
        r["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("no text in {reply}")),
        r["isError"].as_bool().unwrap(),
    )
}

/// #2520: `bynk_describe_symbol` answers from the language server's hover
/// ladder, so a rung the tool once lacked — a handler's header, which no symbol
/// or declaration answers — reads as it does in the editor.
#[test]
fn describe_symbol_shares_the_editors_hover_ladder() {
    let p = Project::new("hover");
    std::fs::write(p.0.join("src/shadow.bynk"), SHADOW).unwrap();
    std::fs::write(p.0.join("src/shadowed.bynk"), SHADOWED).unwrap();
    let replies = session(
        &p.0,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-06-18","capabilities":{},
                "clientInfo":{"name":"test","version":"0"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            call(
                2,
                "bynk_describe_symbol",
                json!({"file":"src/shop.bynk","line":12,"column":6}),
            ),
            // A parameter that shadows a declaration elsewhere hovers as the
            // parameter and names no definition site: not the other `total`.
            call(
                3,
                "bynk_describe_symbol",
                json!({"file":"src/shadowed.bynk","line":3,"column":29}),
            ),
        ],
    );
    let (hover, err) = text(&replies[1]);
    assert!(!err, "{hover}");
    assert!(hover.contains("**Wire contract**"), "{hover}");
    assert!(hover.contains("POST /items"), "{hover}");

    let (shadowed, err) = text(&replies[2]);
    assert!(!err, "{shadowed}");
    assert!(shadowed.contains("total"), "{shadowed}");
    assert!(!shadowed.contains("shadow.bynk"), "{shadowed}");
}

#[test]
fn initialises_lists_and_calls_every_tool() {
    let p = Project::new("tools");
    let replies = session(
        &p.0,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2025-06-18","capabilities":{},
                "clientInfo":{"name":"test","version":"0"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            call(3, "bynk_get_diagnostics", json!({})),
            call(4, "bynk_get_diagnostics", json!({"file":"src/shop.bynk"})),
            call(5, "bynk_check", json!({})),
            call(
                6,
                "bynk_explain_diagnostic",
                json!({"code":"bynk.resolve.unknown_type"}),
            ),
            call(7, "bynk_describe_symbol", json!({"name":"Item"})),
            call(
                8,
                "bynk_describe_symbol",
                json!({"file":"src/shop.bynk","line":6,"name":"Item"}),
            ),
            call(9, "bynk_get_documentation", json!({"file":"src/shop.bynk"})),
            call(10, "bynk_get_architecture", json!({})),
            call(
                11,
                "bynk_get_wire_contract",
                json!({"file":"src/shop.bynk","line":12}),
            ),
            call(12, "bynk_search_book", json!({"query":"refined types"})),
        ],
    );
    // The notification gets no reply: one per request.
    assert_eq!(replies.len(), 12, "{replies:#?}");

    assert_eq!(replies[0]["id"], 1);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "bynk");
    assert!(replies[0]["result"]["capabilities"]["tools"].is_object());

    let names: Vec<&str> = replies[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "bynk_get_diagnostics",
            "bynk_check",
            "bynk_explain_diagnostic",
            "bynk_describe_symbol",
            "bynk_get_documentation",
            "bynk_get_architecture",
            "bynk_search_book",
            "bynk_get_wire_contract",
        ]
    );

    let (diags, err) = text(&replies[2]);
    assert!(!err);
    assert!(
        diags.contains("src/broken.bynk:4:6 error[bynk.resolve.unknown_type]"),
        "{diags}"
    );
    assert!(
        diags.starts_with("1 error(s), 0 warning(s) in the workspace."),
        "{diags}"
    );

    // Narrowed to a clean file.
    assert_eq!(
        text(&replies[3]).0,
        "No Bynk diagnostics in src/shop.bynk.\n"
    );

    let (check, _) = text(&replies[4]);
    assert!(check.contains("src/broken.bynk:4:6"), "{check}");
    assert!(check.contains("from `bynk check`"), "{check}");

    let (explained, _) = text(&replies[5]);
    assert!(
        explained.starts_with("# `bynk.resolve.unknown_type`"),
        "{explained}"
    );
    assert!(explained.contains("Book: https://"), "{explained}");

    for (i, label) in [(6, "by name"), (7, "at a position")] {
        let (sym, err) = text(&replies[i]);
        assert!(!err, "{label}: {sym}");
        assert!(sym.contains("type Item"), "{label}: {sym}");
        assert!(sym.contains("An item for sale"), "{label}: {sym}");
        assert!(
            sym.contains("Defined at: src/shop.bynk:6:6"),
            "{label}: {sym}"
        );
    }

    let (docs, _) = text(&replies[8]);
    assert!(docs.starts_with("# context `shop`"), "{docs}");
    assert!(docs.contains("type `Item` (src/shop.bynk:6:6)"), "{docs}");

    let (arch, _) = text(&replies[9]);
    assert!(arch.contains("## context `shop`"), "{arch}");
    assert!(arch.contains("- service `api`: 1 handler(s)"), "{arch}");

    let (wire, err) = text(&replies[10]);
    assert!(!err, "{wire}");
    assert!(
        wire.contains("service `api` · POST /items (src/shop.bynk:12:3)"),
        "{wire}"
    );
    assert!(wire.contains("Request: `body: Item`."), "{wire}");
    assert!(wire.contains("- 201 `Created`"), "{wire}");
    assert!(wire.contains("`qty`: Int"), "{wire}");

    // The Book is embedded at build time, and a plain `cargo build` has no
    // bundle (the release binaries always do): accept either, but never a
    // silent empty answer.
    let (book, err) = text(&replies[11]);
    if err {
        assert!(
            book.starts_with("No Book is bundled in this build"),
            "{book}"
        );
    } else {
        assert!(book.starts_with("# Bynk Book:"), "{book}");
        assert!(
            book.contains(&format!(
                "Source: the Bynk Book v{}",
                env!("CARGO_PKG_VERSION")
            )),
            "{book}"
        );
        assert!(book.contains("https://bynk-lang.org/book/"), "{book}");
    }
}

#[test]
fn tool_failures_are_results_and_the_workspace_is_a_boundary() {
    let p = Project::new("errors");
    let outside =
        std::env::temp_dir().join(format!("bynk-mcp-outside-{}.bynk", std::process::id()));
    std::fs::write(&outside, "commons outside\n").unwrap();
    let replies = session(
        &p.0,
        &[
            call(
                1,
                "bynk_get_documentation",
                json!({"file": outside.to_str().unwrap()}),
            ),
            call(
                2,
                "bynk_get_documentation",
                json!({"file": "../../etc/passwd"}),
            ),
            call(
                3,
                "bynk_get_documentation",
                json!({"file": "src/nope.bynk"}),
            ),
            call(
                4,
                "bynk_get_wire_contract",
                json!({"file":"src/shop.bynk","line":3}),
            ),
            call(5, "bynk_describe_symbol", json!({})),
            call(
                6,
                "bynk_explain_diagnostic",
                json!({"code":"bynk.not.a.code"}),
            ),
            call(7, "no_such_tool", json!({})),
            json!({"jsonrpc":"2.0","id":8,"method":"resources/list"}),
        ],
    );
    let _ = std::fs::remove_file(&outside);
    for reply in &replies[..3] {
        let (msg, err) = text(reply);
        assert!(err, "{msg}");
    }
    assert!(text(&replies[0]).0.contains("outside this workspace"));
    assert!(text(&replies[2]).0.contains("No file `src/nope.bynk`"));
    assert!(
        text(&replies[3])
            .0
            .contains("No service handler at src/shop.bynk:3")
    );
    assert!(text(&replies[4]).1);
    assert!(text(&replies[5]).0.contains("No extended explanation"));
    assert_eq!(replies[6]["error"]["code"], -32602);
    assert_eq!(replies[7]["error"]["code"], -32601);
}

#[test]
fn nothing_the_tools_do_writes_to_the_project() {
    let p = Project::new("readonly");
    let before = snapshot(&p.0);
    session(
        &p.0,
        &[
            call(1, "bynk_check", json!({})),
            call(2, "bynk_get_documentation", json!({"file":"src/shop.bynk"})),
            call(3, "bynk_get_architecture", json!({})),
        ],
    );
    assert_eq!(before, snapshot(&p.0));
}

/// Every file under `dir` with its contents.
fn snapshot(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push((
                    path.clone(),
                    std::fs::read_to_string(&path).unwrap_or_default(),
                ));
            }
        }
    }
    out.sort();
    out
}

#[cfg(unix)]
#[test]
fn analysis_does_not_follow_the_manifest_or_a_symlink_out_of_the_workspace() {
    let p = Project::new("escape");
    let outside = std::env::temp_dir().join(format!("bynk-mcp-elsewhere-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(
        outside.join("secret.bynk"),
        "commons secret\n\ntype Hidden = Int\n",
    )
    .unwrap();
    // A symlinked source directory inside the project, and an include that climbs out.
    std::os::unix::fs::symlink(&outside, p.0.join("src/linked")).unwrap();
    std::fs::write(
        p.0.join("bynk.toml"),
        MANIFEST.replace(
            "[\"src\"]",
            &format!("[\"src\", \"{}\"]", outside.display()),
        ),
    )
    .unwrap();
    let replies = session(
        &p.0,
        &[
            call(1, "bynk_describe_symbol", json!({"name": "Hidden"})),
            call(2, "bynk_get_architecture", json!({})),
        ],
    );
    let _ = std::fs::remove_dir_all(&outside);
    let (sym, _) = text(&replies[0]);
    assert!(sym.starts_with("No Bynk symbol named `Hidden`"), "{sym}");
    assert!(!sym.contains("elsewhere"), "{sym}");
}

/// #3600: events and capability uses, summarised and expanded.
mod architecture_events {
    use super::*;

    const VALUES: &str = "commons ev.values\n\ntype Qty = Int where InRange(1, 100)\n";

    const EMITTER: &str = r#"context ev.emitter

uses ev.values
consumes bynk { Clock, Events }
exports transparent { Pinged }

event Pinged = { n: Qty }

capability Audit {
  fn note() -> Effect[()]
}

provides Audit = Ledger given Clock {
  fn note() -> Effect[()] {
    let _ <- Clock.now()
    Effect.pure(())
  }
}

agent Tally {
  key id: String

  store count: Cell[Int] = 0

  on call note() -> Effect[()] given Events {
    count := 1
    let _ <- Events.emit[Pinged](Pinged { n: 1 })
    ()
  }
}

service api from http by Visitor given Clock, Events {
  on POST("/ping") () -> Effect[HttpResult[String]] {
    let _ <- Clock.now()
    let _ <- Events.emit[Pinged](Pinged { n: 7 })
    Created("sent")
  }

  on GET("/quiet") () -> Effect[HttpResult[String]] given Clock {
    let _ <- Clock.now()
    Created("quiet")
  }
}
"#;

    const LISTENER: &str = r#"context ev.listener

consumes ev.emitter

service OnPing from Events(Pinged) {
  on event(e: Pinged) -> Effect[()] { () }
}
"#;

    const FILTERED: &str = r#"context ev.filtered

consumes ev.emitter

service Seven from Events(Pinged { n: 7, .. }) {
  on event(e: Pinged) -> Effect[()] { () }
}

service Versioned from Events(Pinged) via schema(1) {
  on event(e: Pinged) -> Effect[()] { () }
}

service Both from Events(Pinged { n: 7, .. }) via schema(1) {
  on event(e: Pinged) -> Effect[()] { () }
}
"#;

    const SUITE: &str = r#"suite ev.emitter

stub Clock.now() returns 7

case "ping" {
  expect true
}
"#;

    fn project(name: &str) -> Project {
        let root = std::env::temp_dir().join(format!("bynk-mcp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("ev")).unwrap();
        std::fs::write(
            root.join("bynk.toml"),
            MANIFEST.replace("\"src\"", "\"ev\""),
        )
        .unwrap();
        for (rel, text) in [
            ("values.bynk", VALUES),
            ("emitter.bynk", EMITTER),
            ("listener.bynk", LISTENER),
            ("filtered.bynk", FILTERED),
            ("emitter.test.bynk", SUITE),
        ] {
            std::fs::write(root.join("ev").join(rel), text).unwrap();
        }
        Project(root.canonicalize().unwrap())
    }

    fn architecture(p: &Project, args: Value) -> String {
        let replies = session(
            &p.0,
            &[
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                    "protocolVersion":"2025-06-18","capabilities":{},
                    "clientInfo":{"name":"test","version":"0"}}}),
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                call(2, "bynk_get_architecture", args),
            ],
        );
        text(&replies[1]).0.to_string()
    }

    #[test]
    fn summarises_events_and_uses_by_default() {
        let p = project("arch-ev-sum");
        let out = architecture(&p, json!({}));
        assert!(out.contains("## events"), "{out}");
        assert!(
            out.contains("- event `ev.emitter.Pinged`: 2 emitter(s) [`ev.emitter`], 4 subscriber(s) [`ev.filtered`, `ev.listener`]"),
            "{out}"
        );
        assert!(
            out.contains("- uses 2: `Clock`, `Events` across 4 handler(s); stubbed: `Clock`"),
            "{out}"
        );
        // Summarised: no per-handler or per-subscriber lines.
        assert!(!out.contains("subscribed by"), "{out}");
        assert!(!out.contains("stubbed in"), "{out}");
    }

    #[test]
    fn expands_an_event_with_every_delivery_kind() {
        let p = project("arch-ev-event");
        let out = architecture(&p, json!({"event": "Pinged"}));
        assert!(
            out.contains("emitted by `api.POST /ping` in `ev.emitter`"),
            "{out}"
        );
        assert!(out.contains("emitted by `Tally.note`"), "{out}");
        for kind in [
            "delivery all",
            "delivery pattern ",
            "delivery schema ",
            "delivery pattern + schema",
        ] {
            assert!(out.contains(kind), "{kind}: {out}");
        }
    }

    #[test]
    fn expands_a_context_with_its_stubbed_capability() {
        let p = project("arch-ev-ctx");
        let out = architecture(&p, json!({"context": "ev.emitter"}));
        assert!(out.contains("stubbed in `ev/emitter.test.bynk`"), "{out}");
        assert!(out.contains("from the service's default_given"), "{out}");
        assert!(!out.contains("subscribed by"), "{out}");
    }

    #[test]
    fn an_unmatched_context_or_event_is_an_error() {
        let p = project("arch-ev-miss");
        for (k, v) in [("context", "nope"), ("event", "Nope")] {
            let replies = session(
                &p.0,
                &[
                    json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                        "protocolVersion":"2025-06-18","capabilities":{},
                        "clientInfo":{"name":"test","version":"0"}}}),
                    json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                    call(2, "bynk_get_architecture", json!({ k: v })),
                ],
            );
            let (out, err) = text(&replies[1]);
            assert!(err, "{out}");
            assert!(out.contains("Known:"), "{out}");
        }
    }
}

/// S1 (#4995): `bynk_search_book` takes exactly one of `query` and `section`, with
/// `detail` and `releases` beside `query`; a titles search's id fetches its section.
#[test]
fn search_book_takes_a_query_or_a_section_and_round_trips_an_id() {
    let p = Project::new("book-args");
    let replies = session(
        &p.0,
        &[
            call(1, "bynk_search_book", json!({})),
            call(
                2,
                "bynk_search_book",
                json!({"query":"refined types","section":"reference/types#refined-types"}),
            ),
            call(
                3,
                "bynk_search_book",
                json!({"query":"refined types","detail":"summary"}),
            ),
            call(
                4,
                "bynk_search_book",
                json!({"query":"refined types","releases":"yes"}),
            ),
            call(
                5,
                "bynk_search_book",
                json!({"query":"refined types","detail":"titles"}),
            ),
            call(
                6,
                "bynk_search_book",
                json!({"section":"no/such/page#nothing"}),
            ),
            call(
                7,
                "bynk_search_book",
                json!({"section":"a/b#c","detail":"titles"}),
            ),
        ],
    );
    for (i, needle) in [
        (0, "`query`"),
        (1, "not both"),
        (2, "`detail` must be"),
        (3, "`releases` must be"),
        (6, "go with `query`"),
    ] {
        let (msg, err) = text(&replies[i]);
        assert!(err && msg.contains(needle), "{i}: {msg}");
    }
    let (titles, err) = text(&replies[4]);
    if err {
        // A build without the bundle says so for every form (the unknown-id
        // reply is then the same message).
        assert!(
            titles.starts_with("No Book is bundled in this build"),
            "{titles}"
        );
        return;
    }
    assert!(
        titles.contains("title(s) for \"refined types\""),
        "{titles}"
    );
    let id = titles
        .lines()
        .find(|l| l.starts_with("1. "))
        .and_then(|l| l.split('`').nth(1))
        .unwrap_or_else(|| panic!("a numbered title line: {titles}"))
        .to_string();
    let (unknown, err) = text(&replies[5]);
    assert!(err && unknown.contains("titles"), "{unknown}");

    let fetched = session(
        &p.0,
        &[call(1, "bynk_search_book", json!({ "section": id }))],
    );
    let (section, err) = text(&fetched[0]);
    assert!(!err, "{section}");
    assert!(section.starts_with("# Bynk Book: "), "{section}");
    assert!(section.contains(&id), "{section}");
}

/// ADR 0637: this test pins the tool's input schema. `bynk_search_book` takes the
/// optional `query`, `section`, `detail` and `releases`, and requires none of them
/// (the call itself needs exactly one of `query` and `section`). The VS Code
/// language-model tool needs matching fields (a vscode-bynk follow-up).
#[test]
fn search_book_input_schema_is_pinned() {
    let p = Project::new("book-schema");
    let replies = session(
        &p.0,
        &[json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})],
    );
    let tools = replies[0]["result"]["tools"].as_array().unwrap();
    let tool = tools
        .iter()
        .find(|t| t["name"] == "bynk_search_book")
        .expect("the tool is listed");
    let schema = &tool["inputSchema"];
    let props = schema["properties"].as_object().unwrap();
    let mut names: Vec<&str> = props.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["detail", "query", "releases", "section"]);
    assert_eq!(props["query"]["type"], "string");
    assert_eq!(props["section"]["type"], "string");
    assert_eq!(props["detail"]["type"], "string");
    assert_eq!(props["detail"]["enum"], json!(["full", "titles"]));
    assert_eq!(props["releases"]["type"], "boolean");
    assert_eq!(schema["required"], json!([]));
}

/// The tools `bynk mcp` lists that the VS Code extension does not register as language-model
/// tools. Empty today: every tool is shared, so every one is pinned in the editor contract.
const MCP_ONLY_TOOLS: &[&str] = &[];

/// #5007: the editor contract's `languageModelTools` section records the inputs of every tool
/// shared with the VS Code language-model tools; the MCP tool schemas must say the same, both
/// ways: a field and its whole schema (bar `description`), and what is required.
#[test]
fn tool_schemas_match_the_editor_contract() {
    let p = Project::new("tools-contract");
    let replies = session(
        &p.0,
        &[json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})],
    );
    let tools = replies[0]["result"]["tools"].as_array().unwrap();
    let contract: Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../bynk-lsp/editor-contract.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let pinned = contract["languageModelTools"].as_object().unwrap();
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        assert!(
            pinned.contains_key(name) || MCP_ONLY_TOOLS.contains(&name),
            "`{name}` is listed by `bynk mcp` but not pinned in the editor contract"
        );
    }
    for (name, want) in pinned {
        let tool = tools
            .iter()
            .find(|t| t["name"] == name.as_str())
            .unwrap_or_else(|| {
                panic!("`{name}` is in the contract but `bynk mcp` does not list it")
            });
        let schema = &tool["inputSchema"];
        let props = schema["properties"].as_object().unwrap();
        let want_props = want["properties"].as_object().unwrap();
        for (field, shape) in want_props {
            let got = props
                .get(field)
                .unwrap_or_else(|| panic!("{name}: `{field}` is in the contract, not the tool"));
            // The whole property, bar its prose: a keyword on either side the other lacks
            // (`pattern`, `maxLength`, `items`, `format`, ...) is drift, not an omission.
            let mut got = got.clone();
            got.as_object_mut().unwrap().remove("description");
            assert_eq!(&got, shape, "{name}.{field}");
        }
        for field in props.keys() {
            assert!(
                want_props.contains_key(field),
                "{name}: the tool has `{field}`, which the contract lacks"
            );
        }
        assert_eq!(schema["required"], want["required"], "{name} required");
        // `oneOf` alternatives name fields the tool has.
        for alt in want
            .get("oneOf")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for field in alt.as_array().unwrap() {
                assert!(
                    props.contains_key(field.as_str().unwrap()),
                    "{name}: oneOf `{field}`"
                );
            }
        }
    }
}
