//! A `[deploy.workers.<key>]` group routes each publishing member's events to its own subscribers'
//! queues (#3562, G3-1; #3898 slice 4b).
//!
//! The build is checked for its files: no member and no group emits a fan-out, and the group's
//! one `wrangler.toml` holds a producer binding per subscriber queue and one routing table keyed by
//! publisher, so an event of one name in two members is two routes. The run is under Node: two members
//! publish an event of the *same name*, each with its own subscriber, and an event is sent only to the
//! queue of the subscriber of the member that published it, signed as that member.
//!
//! The run needs `tsc` and `node`; each skips loudly without it, and
//! `BYNK_REQUIRE_TSC=1` (CI) turns the skip into a failure.

#[path = "../require/mod.rs"]
mod require;
#[path = "../tools/mod.rs"]
mod tools;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

const MANIFEST: &str = "[build]\ntarget = \"workers\"\n\n[deploy.workers.core]\ncontexts = [\"shop.orders\", \"shop.billing\"]\n";

fn publisher(context: &str, service: &str, route: &str) -> String {
    format!(
        "context {context}\n\nexports transparent {{ Placed }}\nconsumes bynk {{ Events }}\n\nevent Placed = {{\n\tn: Int,\n}}\n\nservice {service} from http {{\n\ton GET(\"/{route}/place/:n\") (n: String) -> Effect[HttpResult[String]] by v: Visitor given Events {{\n\t\tmatch Int.parse(n) {{\n\t\t\tSome(i) => {{\n\t\t\t\tlet _ <- Events.emit[Placed](Placed {{ n: i }})\n\t\t\t\tOk(\"placed\")\n\t\t\t}},\n\t\t\tNone => BadRequest(\"not an int\"),\n\t\t}}\n\t}}\n}}\n"
    )
}

fn subscriber(context: &str, publisher: &str) -> String {
    format!(
        "context {context}\n\nconsumes {publisher}\n\nservice OnPlaced from Events(Placed) {{\n\ton event(e: Placed) -> Effect[()] {{\n\t\tEffect.pure(())\n\t}}\n}}\n"
    )
}

fn stage(tag: &str, manifest: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("bynk-group-events-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/shop")).unwrap();
    fs::write(root.join("bynk.toml"), manifest).unwrap();
    for (file, source) in [
        ("orders", publisher("shop.orders", "orders_api", "orders")),
        (
            "billing",
            publisher("shop.billing", "billing_api", "billing"),
        ),
        ("audit", subscriber("shop.audit", "shop.orders")),
        ("ledger", subscriber("shop.ledger", "shop.billing")),
    ] {
        fs::write(root.join(format!("src/shop/{file}.bynk")), source).unwrap();
    }
    root
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn build(root: &Path) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .args(["build", "."])
        .current_dir(root)
        .env("NO_COLOR", "1")
        .output()
        .expect("bynk runs");
    assert!(out.status.success(), "bynk build failed:\n{}", text(&out));
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join("out").join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn exists(root: &Path, rel: &str) -> bool {
    root.join("out").join(rel).is_file()
}

/// The routing table in a Worker's `wrangler.toml` `vars`, parsed.
fn routes(root: &Path, worker: &str) -> serde_json::Value {
    let text = read(root, &format!("workers/{worker}/wrangler.toml"));
    let doc: toml::Table = text.parse().expect("wrangler.toml parses");
    let json = doc["vars"]["__BYNK_EVENT_ROUTES"]
        .as_str()
        .unwrap_or_else(|| panic!("no routing table in vars:\n{text}"));
    serde_json::from_str(json).expect("the routing table is JSON")
}

/// The members publish through one routing table, which the group owns.
#[test]
fn a_group_with_two_publishers_routes_each_publishers_events_to_its_own_queues() {
    let root = stage("files", MANIFEST);
    build(&root);

    // No fan-out anywhere: not the group's, not a member's.
    assert!(!exists(&root, "workers/core/events_fanout.ts"));
    for member in ["shop-orders", "shop-billing"] {
        assert!(
            !exists(&root, &format!("workers/core/{member}.events_fanout.ts")),
            "{member} has no fan-out of its own"
        );
        let entry = read(&root, &format!("workers/core/{member}.index.ts"));
        assert!(!entry.contains("__EventsFanout"), "{entry}");
    }
    let index = read(&root, "workers/core/index.ts");
    assert!(!index.contains("__EventsFanout"), "{index}");
    let toml = read(&root, "workers/core/wrangler.toml");
    assert!(!toml.contains("EventsFanout"), "{toml}");

    // Routed by publisher and type: an event of one name in two members is two routes.
    let table = routes(&root, "core");
    let queue_of = |publisher: &str| -> String {
        let routes = &table[publisher]["Placed"];
        assert_eq!(routes.as_array().unwrap().len(), 1, "{table}");
        routes[0]["queue"].as_str().unwrap().to_string()
    };
    assert!(queue_of("shop.orders").starts_with("bynk-ev-shop-audit-"));
    assert!(queue_of("shop.billing").starts_with("bynk-ev-shop-ledger-"));
    assert_eq!(table["shop.orders"]["Placed"][0]["context"], "shop.audit");
    assert_eq!(table["shop.billing"]["Placed"][0]["context"], "shop.ledger");
    // Each queue has one producer binding, and the group holds no Service Binding to a subscriber.
    assert_eq!(toml.matches("[[queues.producers]]").count(), 2, "{toml}");
    assert!(!toml.contains("binding = \"SHOP_AUDIT\""), "{toml}");
    let _ = fs::remove_dir_all(&root);
}

/// Without a group a publisher holds its own table, keyed by itself.
#[test]
fn without_a_group_each_publisher_keeps_its_own_routes() {
    let root = stage("ungrouped", "[build]\ntarget = \"workers\"\n");
    build(&root);
    for (member, other) in [
        ("shop-orders", "shop.billing"),
        ("shop-billing", "shop.orders"),
    ] {
        let table = routes(&root, member);
        assert!(table.get(other).is_none(), "{table}");
        assert!(!exists(
            &root,
            &format!("workers/{member}/events_fanout.ts")
        ));
    }
    let _ = fs::remove_dir_all(&root);
}

const SCRIPT: &str = r#"import worker from "./out/out-js/workers/core/index.js";
import { readFileSync } from "node:fs";
const sent = [];
const producer = (name) => ({
  send: async (body) => { sent.push({ to: name, body }); },
  sendBatch: async (messages) => { for (const m of messages) sent.push({ to: name, body: m.body }); },
});
const routes = readFileSync("routes.json", "utf8");
const env = { __BYNK_EVENT_ROUTES: routes };
const KEY = "edge-key";
for (const c of ["SHOP__ORDERS", "SHOP__BILLING", "SHOP__AUDIT", "SHOP__LEDGER"]) {
  env["BYNK_CALL_TO_" + c] = KEY;
  env["BYNK_CALL_FROM_" + c] = KEY;
}
for (const byEvent of Object.values(JSON.parse(routes))) {
  for (const list of Object.values(byEvent)) for (const r of list) env[r.binding] = producer(r.queue);
}
const pending = [];
const ctx = { waitUntil(p) { pending.push(p); } };
const results = [];
for (const path of ["/orders/place/5", "/billing/place/7", "/orders/place/9"]) {
  sent.length = 0;
  const r = await worker.fetch(new Request("http://x" + path), env, ctx);
  await Promise.allSettled(pending.splice(0));
  results.push({ path, status: r.status, body: await r.text(), sent: sent.map((s) => ({ queue: s.to, from: s.body.bynk.from, id: s.body.bynk.id, sig: s.body.bynk.sig.length, type: s.body.body.type, eventId: s.body.body.envelope.eventId })) });
}
console.log(JSON.stringify(results));
"#;

fn run_group(root: &Path) -> Option<Vec<serde_json::Value>> {
    let Some(mut tsc) = tools::tsc_command() else {
        tools::skip(
            "WORKER GROUP EVENTS (tsc)",
            require::is_required(REQUIRE_ENV),
            REQUIRE_ENV,
            "no TypeScript toolchain (`tsc` or `npx`) is on PATH",
        );
        return None;
    };
    if !tools::tool_exists("node") {
        tools::skip(
            "WORKER GROUP EVENTS (node)",
            require::is_required(REQUIRE_ENV),
            REQUIRE_ENV,
            "`node` is not on PATH",
        );
        return None;
    }
    build(root);
    let emitted = tsc
        .arg("-p")
        .arg(root.join("out/tsconfig.json"))
        .current_dir(root)
        .output()
        .expect("run tsc");
    assert!(emitted.status.success(), "tsc failed:\n{}", text(&emitted));
    fs::write(
        root.join("out/out-js/package.json"),
        "{\"type\":\"module\"}",
    )
    .unwrap();
    fs::write(root.join("run.mjs"), SCRIPT).unwrap();
    fs::write(
        root.join("routes.json"),
        serde_json::to_string(&routes(root, "core")).unwrap(),
    )
    .unwrap();
    let ran = Command::new("node")
        .arg("run.mjs")
        .current_dir(root)
        .output()
        .expect("run node");
    assert!(ran.status.success(), "node failed:\n{}", text(&ran));
    let line = String::from_utf8_lossy(&ran.stdout).trim().to_string();
    Some(serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}")))
}

/// Two members publish an event of one name; each is sent only to its own subscriber's queue,
/// signed as the member that published it, with the event's id as the message id.
#[test]
fn an_event_is_sent_to_the_queue_of_the_member_that_published_it() {
    let root = stage("run", MANIFEST);
    let Some(results) = run_group(&root) else {
        let _ = fs::remove_dir_all(&root);
        return;
    };
    for (path, queue_prefix, from) in [
        ("/orders/place/5", "bynk-ev-shop-audit-", "shop.orders"),
        ("/billing/place/7", "bynk-ev-shop-ledger-", "shop.billing"),
        ("/orders/place/9", "bynk-ev-shop-audit-", "shop.orders"),
    ] {
        let result = results.iter().find(|r| r["path"] == path).unwrap();
        assert_eq!(result["status"], 200, "{result}");
        let sent = result["sent"].as_array().unwrap();
        assert_eq!(sent.len(), 1, "{path}: {result}");
        let message = &sent[0];
        assert!(
            message["queue"].as_str().unwrap().starts_with(queue_prefix),
            "{path}: {result}"
        );
        assert_eq!(message["from"], from, "{path}: {result}");
        assert_eq!(message["type"], "Placed", "{path}: {result}");
        assert_eq!(message["id"], message["eventId"], "{path}: {result}");
        assert_eq!(message["sig"], 64, "{path}: {result}");
    }
    let _ = fs::remove_dir_all(&root);
}
