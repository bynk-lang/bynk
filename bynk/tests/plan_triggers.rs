//! #3786: `bynk deploy --plan` says, per Worker, which contexts it holds and what makes it run:
//! its crons, routes, custom domains, `workers_dev` setting and queue consumers, as the push will
//! configure them. Offline: a plan reads the build and the manifest, never the account.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("plan_triggers")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

const MANIFEST: &str =
    "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n";

const PING: &str = "service ping {\n\ton call() -> Effect[Int] by Caller {\n\t\t1\n\t}\n}\n";

/// `shop.orders` has a cron service and a queue consumer; `shop.pricing` only a service.
fn write_sources(dir: &Path) {
    write(
        &dir.join("src/shop/orders.bynk"),
        &format!(
            "context shop.orders\n\ntype Job = {{ id: String }}\n\nservice nightly from cron {{\n\ton schedule(\"0 2 * * *\") () -> Effect[Result[(), String]] {{\n\t\tOk(())\n\t}}\n}}\n\nservice intake from queue(\"orders-intake\") {{\n\tdelivery {{ deadLetter: None }}\n\ton message(job: Job) -> Effect[QueueResult] by Producer {{ Ack }}\n}}\n\n{PING}"
        ),
    );
    write(
        &dir.join("src/shop/pricing.bynk"),
        "context shop.pricing\n\nservice quote {\n\ton call() -> Effect[Int] by Caller {\n\t\t2\n\t}\n}\n",
    );
}

fn plan(dir: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bynk"))
        .args(["deploy", "--plan"])
        .args(extra)
        .arg(dir)
        .env("BYNK_NO_INSTALL", "1")
        .env_remove("CLOUDFLARE_API_TOKEN")
        .env_remove("CLOUDFLARE_ACCOUNT_ID")
        .output()
        .expect("runs bynk")
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn json(o: &Output) -> Value {
    let out = String::from_utf8_lossy(&o.stdout);
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}):\n{}", text(o)))
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array()
        .unwrap_or_else(|| panic!("not an array: {v}"))
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect()
}

fn entry<'a>(doc: &'a Value, worker: &str) -> &'a Value {
    doc["contexts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["worker"] == worker)
        .unwrap_or_else(|| panic!("no `{worker}` in {doc}"))
}

#[test]
fn a_worker_on_its_own_reports_its_context_its_cron_and_its_queue_consumer() {
    let dir = scratch("own");
    write(&dir.join("bynk.toml"), MANIFEST);
    write_sources(&dir);
    let out = plan(&dir, &["--format", "json"]);
    assert!(out.status.success(), "{}", text(&out));
    let doc = json(&out);
    let orders = entry(&doc, "shop-orders");
    assert_eq!(strings(&orders["contexts"]), ["shop.orders"]);
    let triggers = &orders["triggers"];
    assert_eq!(strings(&triggers["crons"]), ["0 2 * * *"]);
    assert_eq!(strings(&triggers["queue_consumers"]), ["orders-intake"]);
    assert_eq!(strings(&triggers["routes"]), Vec::<&str>::new());
    assert_eq!(strings(&triggers["custom_domains"]), Vec::<&str>::new());
    let queues = orders["queues"].as_array().unwrap();
    assert_eq!(queues.len(), 1, "{orders}");
    assert_eq!(queues[0]["queue"], "orders-intake");
    assert_eq!(queues[0]["role"], "consume");
}

#[test]
fn a_worker_with_no_triggers_reports_empty_lists() {
    let dir = scratch("none");
    write(&dir.join("bynk.toml"), MANIFEST);
    write_sources(&dir);
    let doc = json(&plan(&dir, &["--format", "json"]));
    let pricing = entry(&doc, "shop-pricing");
    assert_eq!(strings(&pricing["contexts"]), ["shop.pricing"]);
    for key in ["crons", "routes", "custom_domains", "queue_consumers"] {
        assert_eq!(
            strings(&pricing["triggers"][key]),
            Vec::<&str>::new(),
            "{key}"
        );
    }
    // The fields it already had are still there, unchanged.
    for key in [
        "worker",
        "kv",
        "queues",
        "durable_objects",
        "secrets",
        "binds_to",
    ] {
        assert!(
            pricing.get(key).is_some(),
            "{key} is still reported: {pricing}"
        );
    }
}

#[test]
fn a_group_reports_its_members_and_its_attachments() {
    let dir = scratch("group");
    write(
        &dir.join("bynk.toml"),
        &format!(
            "{MANIFEST}\n[deploy.workers.core]\ncontexts = [\"shop.orders\", \"shop.pricing\"]\nroutes = [\"shop.example.com/api/*\"]\ncustom_domains = [\"api.example.com\"]\n"
        ),
    );
    write_sources(&dir);
    // Distinct service names, since a group's services share one Worker.
    let doc = json(&plan(&dir, &["--format", "json"]));
    let core = entry(&doc, "core");
    assert_eq!(strings(&core["contexts"]), ["shop.orders", "shop.pricing"]);
    let triggers = &core["triggers"];
    assert_eq!(strings(&triggers["crons"]), ["0 2 * * *"]);
    assert_eq!(strings(&triggers["routes"]), ["shop.example.com/api/*"]);
    assert_eq!(strings(&triggers["custom_domains"]), ["api.example.com"]);
    assert_eq!(strings(&triggers["queue_consumers"]), ["orders-intake"]);
}

#[test]
fn a_named_environment_reports_the_queue_under_its_account_name() {
    let dir = scratch("staging");
    write(&dir.join("bynk.toml"), MANIFEST);
    write_sources(&dir);
    let doc = json(&plan(&dir, &["--format", "json", "--env", "staging"]));
    let orders = entry(&doc, "shop-orders-staging");
    assert_eq!(
        strings(&orders["triggers"]["queue_consumers"]),
        ["orders-intake-staging"]
    );
}

/// #5678: the domain is production's, and Cloudflare gives it to whichever Worker claimed it last.
#[test]
fn a_named_environment_claims_no_route_or_custom_domain_and_the_plan_says_so() {
    let dir = scratch("staging-attachments");
    write(
        &dir.join("bynk.toml"),
        &format!(
            "{MANIFEST}\n[deploy.workers.core]\ncontexts = [\"shop.orders\", \"shop.pricing\"]\nroutes = [\"shop.example.com/api/*\"]\ncustom_domains = [\"api.example.com\"]\n"
        ),
    );
    write_sources(&dir);
    let doc = json(&plan(&dir, &["--format", "json", "--env", "staging"]));
    let triggers = &entry(&doc, "core-staging")["triggers"];
    assert_eq!(strings(&triggers["routes"]), Vec::<&str>::new());
    assert_eq!(strings(&triggers["custom_domains"]), Vec::<&str>::new());
    let human = text(&plan(&dir, &["--env", "staging"]));
    assert!(
        human.contains(
            "trigger routes and custom domains: none (they are the default environment's"
        ),
        "{human}"
    );
    let default = text(&plan(&dir, &[]));
    assert!(!default.contains("custom domains: none"), "{default}");
}

#[test]
fn the_human_plan_lists_the_contexts_and_triggers_before_the_push() {
    let dir = scratch("human");
    write(
        &dir.join("bynk.toml"),
        &format!(
            "{MANIFEST}\n[deploy.workers.core]\ncontexts = [\"shop.orders\", \"shop.pricing\"]\nroutes = [\"shop.example.com/api/*\"]\ncustom_domains = [\"api.example.com\"]\n"
        ),
    );
    write_sources(&dir);
    let out = plan(&dir, &[]);
    assert!(out.status.success(), "{}", text(&out));
    let human = text(&out);
    for line in [
        "contexts shop.orders, shop.pricing (core)\n",
        "trigger cron 0 2 * * *\n",
        "trigger route shop.example.com/api/*\n",
        "trigger custom domain api.example.com\n",
        "trigger queue consumer orders-intake\n",
    ] {
        assert!(human.contains(line), "missing {line:?} in:\n{human}");
    }
    assert!(
        human.contains("deploy core\n") || human.contains("redeploy core\n"),
        "{human}"
    );
}

#[test]
fn workers_dev_is_reported_when_the_manifest_sets_it() {
    let dir = scratch("workers-dev");
    write(
        &dir.join("bynk.toml"),
        &format!("{MANIFEST}\n[workers]\nworkers_dev = false\n"),
    );
    write_sources(&dir);
    let doc = json(&plan(&dir, &["--format", "json"]));
    assert_eq!(entry(&doc, "shop-orders")["triggers"]["workers_dev"], false);
    let unset = scratch("workers-dev-unset");
    write(&unset.join("bynk.toml"), MANIFEST);
    write_sources(&unset);
    let doc = json(&plan(&unset, &["--format", "json"]));
    assert!(
        entry(&doc, "shop-orders")["triggers"]
            .get("workers_dev")
            .is_none(),
        "an unset `workers_dev` is left out, not guessed"
    );
}
