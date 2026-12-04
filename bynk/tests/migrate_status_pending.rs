//! #4985: `bynk migrate status` lists a class with a pending non-additive state change, and the
//! project's other errors, instead of refusing a project that has errors.

use std::path::{Path, PathBuf};
use std::process::Command;

const LOCK: &str = "version = 2\n\n[events]\n\n\
    [agents.\"shop.cart.Cart\"]\nversion = 4\nfloor = 4\n\n\
    [[agents.\"shop.cart.Cart\".shapes]]\nversion = 4\nadditive = false\n\n\
    [[agents.\"shop.cart.Cart\".shapes.fields]]\n\
    name = \"owner\"\nkind = \"Cell\"\ntype = \"String\"\nrefinement = \"String\"\n";

const RENAMED: &str = "context shop.cart\n\nagent Cart {\n  key id: String\n\n  store ownerName: Cell[String]\n\n  on call ping() -> Effect[Int] {\n    1\n  }\n}\n";

fn project(name: &str, source: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("migrate_status_pending")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    write(&dir.join("bynk.toml"), "[project]\nname = \"shop\"\n");
    write(&dir.join("src/shop/cart.bynk"), source);
    write(&dir.join("bynk.schema.lock"), LOCK);
    dir
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn status(root: &Path, extra: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .args(["migrate", "status"])
        .arg(root)
        .args(extra)
        .output()
        .expect("spawn bynk");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_pending_state_change_is_listed_not_refused() {
    let root = project("pending", RENAMED);
    let (code, out, err) = status(&root, &[]);
    assert_eq!(
        code, 1,
        "a pending change still blocks the build: {out}{err}"
    );
    assert!(out.contains("shop.cart.Cart  version 4, floor 4"), "{out}");
    assert!(
        out.contains("PENDING: stored state changed since version 4 (removed: owner); no `migrate from 4` step yet"),
        "{out}"
    );
    assert!(
        out.contains("`owner` may have been renamed to `ownerName`"),
        "{out}"
    );
    assert!(
        !out.contains("errors:"),
        "the pending change is not a second error: {out}"
    );
    assert!(!err.contains("fix them first"), "{err}");

    let (code, out, _) = status(&root, &["--format", "json"]);
    assert_eq!(code, 1);
    let doc: serde_json::Value = serde_json::from_str(&out).expect("one JSON document");
    let class = &doc["classes"][0];
    assert_eq!(class["class"], "shop.cart.Cart");
    assert_eq!(class["pending"]["locked_version"], 4);
    assert_eq!(class["pending"]["removed"][0]["name"], "owner");
    assert_eq!(class["pending"]["rename_hints"][0]["to"], "ownerName");
    assert_eq!(class["pending"]["step_exists"], false);
    assert!(class["pending"]["removed"][0].get("type").is_some());
    assert_eq!(doc["errors"], serde_json::json!([]));
}

#[test]
fn another_error_is_listed_beside_the_classes_and_fails_the_command() {
    // The shape is unchanged (so nothing is pending); the handler does not type-check.
    let source = "context shop.cart\n\nagent Cart {\n  key id: String\n\n  store owner: Cell[String]\n\n  on call ping() -> Effect[Int] {\n    \"one\"\n  }\n}\n";
    let root = project("other", source);
    let (code, out, _) = status(&root, &[]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("shop.cart.Cart  version 4, floor 4"), "{out}");
    assert!(!out.contains("PENDING"), "{out}");
    assert!(out.contains("errors:\n  "), "{out}");
    assert!(out.contains("cart.bynk:"), "{out}");

    let (_, out, _) = status(&root, &["--format", "json"]);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(doc["classes"][0]["pending"].is_null(), "{out}");
    assert_eq!(doc["errors"].as_array().unwrap().len(), 1, "{out}");
    assert!(doc["errors"][0]["code"].is_string());
    assert!(
        doc["errors"][0]["location"]
            .as_str()
            .unwrap()
            .contains("cart.bynk:")
    );
}

#[test]
fn a_pending_change_and_another_error_are_reported_together() {
    let source = RENAMED.replace("    1\n", "    \"one\"\n");
    let root = project("both", &source);
    let (code, out, _) = status(&root, &["--format", "json"]);
    assert_eq!(code, 1, "{out}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["classes"][0]["pending"]["locked_version"], 4, "{out}");
    assert_eq!(doc["errors"].as_array().unwrap().len(), 1, "{out}");
}

#[test]
fn a_broken_step_is_an_error_and_covers_nothing() {
    // `CartV4`'s `owner` is an Int, but the lock records a String: the step fails its check.
    let source = RENAMED.replace(
        "  on call ping",
        "  migrate from 4 (old: CartV4) {\n    ownerName := \"x\"\n  }\n\n  on call ping",
    );
    let source = source.replace("agent Cart", "type CartV4 = { owner: Int }\n\nagent Cart");
    let root = project("broken", &source);
    let (code, out, _) = status(&root, &["--format", "json"]);
    assert_eq!(code, 1, "{out}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    let codes: Vec<&str> = doc["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["code"].as_str().unwrap())
        .collect();
    assert!(
        codes.contains(&"bynk.agent.migrate_shape_mismatch"),
        "{out}"
    );
    assert_eq!(doc["classes"][0]["steps"], serde_json::json!([]), "{out}");
    // A declared step suppresses the pending-change error, so the broken step's own errors
    // are the whole story: the class is not pending, and the step is not listed as valid.
    assert!(doc["classes"][0]["pending"].is_null(), "{out}");
}

#[test]
fn a_clean_project_exits_zero_with_a_null_pending() {
    let source = RENAMED.replace("ownerName", "owner");
    let root = project("clean", &source);
    let (code, out, err) = status(&root, &["--format", "json"]);
    assert_eq!(code, 0, "{out}{err}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(doc["classes"][0]["pending"].is_null());
    assert_eq!(doc["errors"], serde_json::json!([]));
}

#[test]
fn an_unreadable_lock_still_refuses() {
    let root = project("badlock", RENAMED);
    write(&root.join("bynk.schema.lock"), "not = [valid");
    let (code, out, err) = status(&root, &[]);
    assert_eq!(code, 1);
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("bynk migrate status: error"), "{err}");
}

/// A declaration that fails to parse is dropped by recovery, so the reconcile sees the recorded class
/// as undeclared. `status` must not present it as removed or pending: the parse error is the story.
#[test]
fn an_agent_that_fails_to_parse_is_not_reported_removed_or_pending() {
    let source = RENAMED.replace(
        "store ownerName: Cell[String]",
        "store ownerName Cell[String]",
    );
    let root = project("unparsable", &source);
    let (_, out, _) = status(&root, &["--format", "json"]);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(doc["classes"][0]["pending"].is_null(), "{out}");
    let codes: Vec<&str> = doc["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["code"].as_str().unwrap())
        .collect();
    assert!(codes.iter().any(|c| c.starts_with("bynk.parse.")), "{out}");
    assert!(!codes.contains(&"bynk.agent.class_removed"), "{out}");
}

/// #4987's predicate narrows the rule: a class that really was removed is still reported when an
/// unrelated file fails to parse. (`an_agent_that_fails_to_parse_…` above is the attributed side.)
#[test]
fn a_real_removal_beside_an_unrelated_parse_error_is_still_reported() {
    let root = project("removal_beside_parse_error", "context shop.cart\n");
    write(
        &root.join("src/shop/other.bynk"),
        "context shop.other\n\nagent Broken {\n  key id: String\n\n  store x Cell[String]\n}\n",
    );
    let (code, out, _) = status(&root, &["--format", "json"]);
    assert_eq!(code, 1, "{out}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    let codes: Vec<&str> = doc["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["code"].as_str().unwrap())
        .collect();
    assert!(codes.iter().any(|c| c.starts_with("bynk.parse.")), "{out}");
    assert!(
        codes.contains(&"bynk.agent.class_removed"),
        "the removal of shop.cart.Cart is real and must be reported: {out}"
    );
}

/// The path route: the declaring file's `context` header does not parse, so it yields no unit. By the
/// layout rule `shop/cart.bynk` could declare `shop.cart`, so the recorded class is unknown, not removed.
#[test]
fn a_class_whose_file_has_a_broken_unit_header_is_not_reported_removed() {
    let source = RENAMED.replacen("context shop.cart", "context shop.", 1);
    let root = project("broken_header", &source);
    let (_, out, _) = status(&root, &["--format", "json"]);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    let codes: Vec<&str> = doc["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["code"].as_str().unwrap())
        .collect();
    assert!(codes.iter().any(|c| c.starts_with("bynk.parse.")), "{out}");
    assert!(!codes.contains(&"bynk.agent.class_removed"), "{out}");
    assert!(doc["classes"][0]["pending"].is_null(), "{out}");
}
