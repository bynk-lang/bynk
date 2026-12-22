//! `bynk openapi` (#856): the OpenAPI 3.1 export for a project's `from http`
//! services.
//!
//! Three fixtures are pinned as goldens (`BYNK_BLESS=1 cargo test -p bynk`
//! re-blesses them): the rate-limiter example (a path param refined `NonEmpty`,
//! a `200` body and a `429` message body), `shapes` (a request body, a sum and
//! `Option`/`List` fields, every predicate kind, a bodyless `204`), and the
//! `from http` service of a multi-service project. Beside the goldens, a
//! structural check holds every generated document to the parts of the
//! OpenAPI 3.1 schema a consumer's tooling relies on — resolvable `$ref`s,
//! described responses, path templates and `in: path` parameters that agree.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn bynk() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bynk"))
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    manifest_dir().join("tests/fixtures/openapi").join(name)
}

fn rate_limiter() -> PathBuf {
    manifest_dir().join("../examples/rate-limiter")
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("openapi-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

/// `bynk openapi <args>` → (success, stdout, stderr).
fn openapi(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(bynk())
        .arg("openapi")
        .args(args)
        .output()
        .expect("run bynk");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn doc(path: &Path, extra: &[&str]) -> Value {
    let mut args = vec![path.to_str().unwrap()];
    args.extend_from_slice(extra);
    let (ok, stdout, stderr) = openapi(&args);
    assert!(ok, "bynk openapi failed: {stderr}");
    serde_json::from_str(&stdout).expect("stdout is JSON")
}

fn golden(name: &str, actual: &str) {
    let path = manifest_dir().join("tests/golden").join(name);
    if std::env::var_os("BYNK_BLESS").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!("missing golden {name}; regenerate with BYNK_BLESS=1 cargo test -p bynk")
    });
    assert_eq!(
        expected, actual,
        "golden {name} drifted; re-bless with BYNK_BLESS=1 cargo test -p bynk"
    );
}

/// The parts of the OpenAPI 3.1 schema a consumer relies on.
fn assert_valid(doc: &Value) {
    assert_eq!(doc["openapi"], "3.1.0");
    assert!(doc["info"]["title"].is_string() && doc["info"]["version"].is_string());
    let paths = doc["paths"].as_object().expect("paths");
    assert!(!paths.is_empty());
    let mut ids = BTreeSet::new();
    for (path, item) in paths {
        assert!(path.starts_with('/'), "path {path}");
        assert!(!path.contains(':'), "`:seg` left in {path}");
        let templated: BTreeSet<&str> = path
            .split('/')
            .filter_map(|s| s.strip_prefix('{')?.strip_suffix('}'))
            .collect();
        for (method, op) in item.as_object().unwrap() {
            assert!(["get", "put", "post", "delete", "patch"].contains(&method.as_str()));
            assert!(ids.insert(op["operationId"].as_str().unwrap().to_string()));
            let declared: BTreeSet<&str> = op["parameters"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["in"] == "path")
                .map(|p| {
                    assert_eq!(p["required"], true, "a path parameter is required");
                    p["name"].as_str().unwrap()
                })
                .collect();
            assert_eq!(
                declared, templated,
                "{method} {path}: path params vs template"
            );
            let responses = op["responses"].as_object().expect("responses");
            assert!(!responses.is_empty());
            for (code, r) in responses {
                assert!(code.parse::<u16>().is_ok(), "status key {code}");
                assert!(r["description"].is_string(), "{code} needs a description");
            }
        }
    }
    check_refs(doc, doc);
}

fn check_refs(root: &Value, v: &Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if k == "$ref" {
                    let target = x.as_str().unwrap().strip_prefix('#').expect("local ref");
                    let found = root.pointer(target);
                    assert!(
                        found.is_some_and(|t| !t.is_null()),
                        "unresolved or empty $ref {x}"
                    );
                } else {
                    check_refs(root, x);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| check_refs(root, x)),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

fn pretty(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).unwrap();
    s.push('\n');
    s
}

#[test]
fn rate_limiter_matches_the_issue_fixture() {
    let d = doc(&rate_limiter(), &[]);
    assert_valid(&d);
    let get = &d["paths"]["/check/{client}"]["get"];
    // The `client` path param is a `ClientId` (`String where NonEmpty`): the
    // parameter itself carries `minLength: 1`.
    let client = &get["parameters"][0];
    assert_eq!(
        (client["name"].as_str(), client["in"].as_str()),
        (Some("client"), Some("path"))
    );
    assert_eq!(client["schema"]["type"], "string");
    assert_eq!(client["schema"]["minLength"], 1);
    assert_eq!(client["schema"]["x-bynk-refinements"][0], "NonEmpty");
    // 200 → RateView, 429 → the message body, 400 → the boundary's rejection.
    let r = get["responses"].as_object().unwrap();
    assert_eq!(r.keys().collect::<Vec<_>>(), ["200", "400", "429"]);
    assert_eq!(
        r["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/RateView"
    );
    assert_eq!(
        r["429"]["content"]["application/json"]["schema"]["properties"]["error"]["type"],
        "string"
    );
    let rv = &d["components"]["schemas"]["RateView"];
    assert_eq!(rv["properties"]["remaining"]["type"], "integer");
    assert_eq!(rv["required"].as_array().unwrap().len(), 3);
    golden("openapi-rate-limiter.json", &pretty(&d));
}

#[test]
fn shapes_request_body_sum_and_every_predicate() {
    let d = doc(&fixture("shapes"), &[]);
    assert_valid(&d);
    assert_eq!(d["info"]["title"], "shapes");
    assert_eq!(d["info"]["version"], "1.2.3");

    // A request body: a record → object, its refined fields by `$ref`.
    let post = &d["paths"]["/orders"]["post"];
    assert_eq!(
        post["requestBody"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/Order"
    );
    let s = &d["components"]["schemas"];
    assert_eq!(s["Order"]["type"], "object");
    assert_eq!(s["Order"]["properties"]["tags"]["type"], "array");
    // `Option[String]` is the `Some`/`None` pair the codec writes.
    assert_eq!(
        s["Order"]["properties"]["note"]["oneOf"][1]["properties"]["kind"]["const"],
        "None"
    );
    // The body-walked response set: Created + the constructed 422 + the boundary 400 and the body-cap 413,
    // and no 200 — the handler never returns `Ok`.
    assert_eq!(
        post["responses"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["201", "400", "413", "422"]
    );

    // A sum → `oneOf` keyed by `kind`.
    let shape = s["Shape"]["oneOf"].as_array().unwrap();
    assert_eq!(shape.len(), 2);
    assert_eq!(shape[0]["properties"]["kind"]["const"], "Circle");
    assert_eq!(
        shape[1]["required"],
        serde_json::json!(["kind", "width", "height"])
    );

    // Predicates → JSON Schema (Decision A).
    assert_eq!(s["Quantity"]["minimum"], 1);
    assert_eq!(s["Quantity"]["maximum"], 100);
    assert_eq!(s["Weight"]["minimum"], 0.5);
    assert_eq!(s["Weight"]["maximum"], 250);
    assert_eq!(s["Handle"]["minLength"], 2);
    assert_eq!(s["Handle"]["maxLength"], 32);
    // `Matches` is anchored the way the codec anchors it; `Length` is both bounds.
    assert_eq!(s["Sku"]["pattern"], "^(?:[A-Z]{3}[0-9]{2})$");
    assert_eq!(
        (s["Sku"]["minLength"].clone(), s["Sku"]["maxLength"].clone()),
        (5.into(), 5.into())
    );
    assert_eq!(
        s["Sku"]["x-bynk-refinements"],
        serde_json::json!(["Matches(\"[A-Z]{3}[0-9]{2}\")", "Length(5)"])
    );
    assert!(
        s["Sku"]["description"]
            .as_str()
            .unwrap()
            .contains("Re-validated at the boundary")
    );

    // A bodyless 204, and the multi-segment route's two path params.
    let del = &d["paths"]["/orders/{sku}"]["delete"]["responses"];
    assert_eq!(
        del.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["204", "400"]
    );
    assert!(del["204"].get("content").is_none());
    let line = &d["paths"]["/orders/{sku}/lines/{line}"]["get"]["parameters"];
    assert_eq!(line.as_array().unwrap().len(), 2);
    golden("openapi-shapes.json", &pretty(&d));
}

/// #3910: a path parameter keeps its type: an `Int` (refined or not) its `type` and bounds, a
/// `Bool` and a `Decimal` theirs, and an enum a string enumeration of its variant names.
#[test]
fn typed_path_parameters_carry_their_schema() {
    let dir = scratch("typed-path");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"typed\"\nversion = \"0.1.0\"\n",
    );
    write(
        &dir.join("src/typed.bynk"),
        "context typed\n\ntype OrderNo = Int where InRange(1, 100)\ntype Status = enum { Open, Closed }\n\nservice api from http {\n  on GET(\"/orders/:id/:flag/:s/:p\") (id: OrderNo, flag: Bool, s: Status, p: Decimal) -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"x\")\n  }\n}\n",
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let ps = d["paths"]["/orders/{id}/{flag}/{s}/{p}"]["get"]["parameters"]
        .as_array()
        .unwrap()
        .clone();
    let schema = |name: &str| ps.iter().find(|p| p["name"] == name).unwrap()["schema"].clone();
    assert_eq!(schema("id")["type"], "integer");
    assert_eq!(schema("id")["maximum"], 100);
    assert_eq!(schema("flag")["type"], "boolean");
    assert_eq!(schema("s")["type"], "string");
    assert_eq!(schema("s")["enum"], serde_json::json!(["Open", "Closed"]));
    assert_eq!(schema("p")["type"], "string");
}

/// #3975: a body schema names a record's fields by their wire names, a sum's variants by theirs
/// and its discriminator by its `@discriminator`, and a payload field by its own wire name; a path
/// enum is the variants' wire names.
#[test]
fn wire_names_are_the_keys_of_a_schema() {
    let dir = scratch("wire-names");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"typed\"\nversion = \"0.1.0\"\n",
    );
    write(
        &dir.join("src/typed.bynk"),
        "context typed\n\ntype Charge = {\n  id: String,\n  @name(\"amount_captured\") captured: Int,\n  @name(\"x-request-id\") requestId: Option[String],\n}\n\n@discriminator(\"type\")\ntype Hook =\n  | @name(\"charge.succeeded\") ChargeSucceeded(@name(\"object\") data: Charge)\n  | Ping\n\ntype Action = enum { @name(\"opened\") Opened, @name(\"closed\") Closed }\n\nservice api from http {\n  on POST(\"/hook\") (body: Hook) -> Effect[HttpResult[Charge]] by v: Visitor {\n    Ok(Charge { id: \"c\", captured: 1, requestId: None })\n  }\n  on GET(\"/actions/:a\") (a: Action) -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"x\")\n  }\n}\n",
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let schemas = &d["components"]["schemas"];
    let charge = &schemas["Charge"]["properties"];
    assert!(charge.get("amount_captured").is_some(), "{charge}");
    assert!(charge.get("x-request-id").is_some(), "{charge}");
    assert!(charge.get("captured").is_none(), "{charge}");
    assert_eq!(
        schemas["Charge"]["required"],
        serde_json::json!(["id", "amount_captured", "x-request-id"])
    );
    let variants = schemas["Hook"]["oneOf"].as_array().unwrap();
    let succeeded = &variants[0];
    assert_eq!(succeeded["properties"]["type"]["const"], "charge.succeeded");
    assert!(
        succeeded["properties"].get("object").is_some(),
        "{succeeded}"
    );
    assert!(succeeded["properties"].get("kind").is_none(), "{succeeded}");
    assert_eq!(succeeded["required"], serde_json::json!(["type", "object"]));
    assert_eq!(variants[1]["properties"]["type"]["const"], "Ping");
    let ps = d["paths"]["/actions/{a}"]["get"]["parameters"]
        .as_array()
        .unwrap();
    assert_eq!(
        ps[0]["schema"]["enum"],
        serde_json::json!(["opened", "closed"])
    );
}

/// #3911: a typed `headers` record is described as `in: header` parameters, one per field, under
/// each field's wire name; the raw `RequestHeaders` view declares none.
#[test]
fn a_typed_headers_record_is_described_as_header_parameters() {
    let dir = scratch("typed-headers");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"typed\"\nversion = \"0.1.0\"\n",
    );
    write(
        &dir.join("src/typed.bynk"),
        "context typed\n\ntype UploadHeaders = {\n  @name(\"content-length\") length: Int where NonNegative,\n  @name(\"if-match\") ifMatch: Option[String],\n  tags: List[String] = [],\n}\n\nservice api from http {\n  on GET(\"/up\") (headers: UploadHeaders) -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"x\")\n  }\n  on GET(\"/raw\") (headers: RequestHeaders) -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"x\")\n  }\n}\n",
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let ps = d["paths"]["/up"]["get"]["parameters"]
        .as_array()
        .unwrap()
        .clone();
    let by = |name: &str| ps.iter().find(|p| p["name"] == name).unwrap().clone();
    assert_eq!(by("content-length")["in"], "header");
    assert_eq!(by("content-length")["required"], true);
    assert_eq!(by("content-length")["schema"]["type"], "integer");
    assert_eq!(by("if-match")["required"], false);
    assert_eq!(by("tags")["schema"]["type"], "array");
    assert!(d["paths"]["/raw"]["get"].get("parameters").is_none());
}

#[test]
fn yaml_carries_the_same_document() {
    let dir = scratch("yaml");
    let out = dir.join("api.yaml");
    let (ok, stdout, stderr) = openapi(&[
        fixture("shapes").to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{stderr}");
    assert!(stdout.is_empty(), "--out leaves stdout empty");
    // `.yaml` picks the YAML format.
    let yaml = std::fs::read_to_string(&out).unwrap();
    assert!(yaml.starts_with("components:\n"), "{yaml}");
    assert!(yaml.contains("openapi: \"3.1.0\"\n"));
    assert!(yaml.contains("  /orders/{sku}/lines/{line}:\n"));
    assert!(yaml.contains("pattern: \"^(?:[A-Z]{3}[0-9]{2})$\""));
    // And `--format` overrides the extension.
    let json_out = dir.join("api.yaml.json");
    let (ok, _, e) = openapi(&[
        fixture("shapes").to_str().unwrap(),
        "--out",
        json_out.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert!(ok, "{e}");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(json_out).unwrap()).unwrap();
    assert_valid(&v);
}

const TWO_SERVICES: &str = r#"context shop

type Name = String where NonEmpty

service admin from http {
  on GET("/admin/:name") (name: Name) -> Effect[HttpResult[String]] by v: Visitor {
    Ok("found")
  }
}

service public from http {
  on GET("/hello") () -> Effect[HttpResult[String]] by v: Visitor {
    Ok("hi")
  }
}
"#;

fn two_service_project(name: &str) -> PathBuf {
    let dir = scratch(name);
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"shop\"\nversion = \"0.3.0\"\n",
    );
    write(&dir.join("src/shop.bynk"), TWO_SERVICES);
    dir
}

#[test]
fn service_flag_narrows_the_document() {
    let dir = two_service_project("two");
    let all = doc(&dir, &[]);
    assert_valid(&all);
    assert_eq!(all["paths"].as_object().unwrap().len(), 2);
    assert_eq!(all["tags"].as_array().unwrap().len(), 2);

    let only = doc(&dir, &["--service", "public"]);
    assert_valid(&only);
    assert_eq!(
        only["paths"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["/hello"]
    );
    // `unit.Name` is accepted too.
    let qualified = doc(&dir, &["--service", "shop.admin"]);
    assert!(qualified["paths"].get("/admin/{name}").is_some());
    golden("openapi-two-services.json", &pretty(&all));
}

#[test]
fn unknown_service_is_named_with_the_known_ones() {
    let dir = two_service_project("unknown");
    let (ok, _, stderr) = openapi(&[dir.to_str().unwrap(), "--service", "nope"]);
    assert!(!ok);
    assert!(stderr.contains("no `from http` service `nope`"), "{stderr}");
    assert!(stderr.contains("admin, public"), "{stderr}");
}

#[test]
fn a_project_with_no_http_service_says_so() {
    let dir = scratch("none");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    write(&dir.join("src/p.bynk"), "context p\n\ntype X = Int\n");
    let (ok, _, stderr) = openapi(&[dir.to_str().unwrap()]);
    assert!(!ok);
    assert!(stderr.contains("no `from http` service"), "{stderr}");
}

#[test]
fn a_project_with_errors_is_refused_with_them_listed() {
    let dir = scratch("broken");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    write(
        &dir.join("src/p.bynk"),
        "context p\n\nservice s from http {\n  on GET(\"/x\") () -> Effect[HttpResult[Int]] {\n    Ok(1)\n  }\n}\n",
    );
    let (ok, stdout, stderr) = openapi(&[dir.to_str().unwrap()]);
    assert!(!ok);
    assert!(stdout.is_empty(), "no partial document on failure");
    assert!(stderr.contains("fix them first"), "{stderr}");
    assert!(stderr.contains("src/p.bynk:4"), "{stderr}");
}

#[test]
fn no_manifest_is_a_clear_error() {
    let dir = scratch("nomanifest");
    let (ok, _, stderr) = openapi(&[dir.to_str().unwrap()]);
    assert!(!ok);
    assert!(stderr.contains("bynk.toml"), "{stderr}");
}

#[test]
fn a_success_delegated_to_a_helper_keeps_its_200() {
    let dir = scratch("helper");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    write(
        &dir.join("src/p.bynk"),
        r#"context p

type Receipt = {
  id: Int,
}

fn answer(n: Int) -> HttpResult[Receipt] {
  Ok(Receipt { id: n })
}

service api from http {
  on GET("/r") () -> Effect[HttpResult[Receipt]] by v: Visitor {
    answer(1)
  }
}
"#,
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let r = d["paths"]["/r"]["get"]["responses"].as_object().unwrap();
    assert!(r.contains_key("200"), "the helper's Ok is the 200: {r:?}");
}

#[test]
fn templated_paths_differing_only_in_param_names_clash() {
    let dir = scratch("clash");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    // Two contexts, each with its own router (in one context the second route
    // would be `bynk.http.unreachable_route`).
    write(
        &dir.join("src/p.bynk"),
        r#"context p

service a from http {
  on GET("/x/:id") (id: String) -> Effect[HttpResult[String]] by v: Visitor {
    Ok(id)
  }
}
"#,
    );
    write(
        &dir.join("src/q.bynk"),
        r#"context q

service b from http {
  on GET("/x/:key") (key: String) -> Effect[HttpResult[String]] by v: Visitor {
    Ok(key)
  }
}
"#,
    );
    let (ok, _, stderr) = openapi(&[dir.to_str().unwrap()]);
    assert!(!ok);
    assert!(stderr.contains("more than one service answers"), "{stderr}");
    // Narrowed to one service, it is fine.
    assert_valid(&doc(&dir, &["--service", "a"]));
}

#[test]
fn yaml_quotes_keys_a_yaml_1_1_parser_reads_as_booleans() {
    let dir = scratch("yamlkeys");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    write(
        &dir.join("src/p.bynk"),
        r#"context p

type Point = {
  x: Int,
  y: Int,
  No: Int,
}

service api from http {
  on GET("/p") () -> Effect[HttpResult[Point]] by v: Visitor {
    Ok(Point { x: 1, y: 2, No: 3 })
  }
}
"#,
    );
    let (ok, yaml, e) = openapi(&[dir.to_str().unwrap(), "--format", "yaml"]);
    assert!(ok, "{e}");
    assert!(yaml.contains("\"y\":"), "{yaml}");
    assert!(yaml.contains("\"No\":"), "{yaml}");
    assert!(yaml.contains("\n        x:"), "{yaml}");
}

/// #2858: a plain-JSON route's `Option` is nullable (`anyOf [U, null]`), not the
/// tagged object. A type shared with a tagged route renders twice, the plain copy
/// as `<Name>.plain`, so neither route's schema is wrong.
#[test]
fn plain_json_options_are_nullable() {
    let dir = scratch("plain-json");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"plainjson\"\nversion = \"0.1.0\"\n",
    );
    write(
        &dir.join("src/api.bynk"),
        "context api\n\n\
         type Row = { id: String, note: Option[String] }\n\n\
         service plain from http {\n  json { options: plain }\n\n  \
           on GET(\"/plain\") () -> Effect[HttpResult[Row]] by v: Visitor {\n    Ok(Row { id: \"a\", note: None })\n  }\n}\n\n\
         service tagged from http {\n  \
           on GET(\"/tagged\") () -> Effect[HttpResult[Row]] by v: Visitor {\n    Ok(Row { id: \"a\", note: None })\n  }\n}\n",
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let s = &d["components"]["schemas"];
    assert_eq!(
        d["paths"]["/plain"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/Row.plain"
    );
    assert_eq!(
        d["paths"]["/tagged"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/Row"
    );
    let plain_note = &s["Row.plain"]["properties"]["note"];
    assert_eq!(plain_note["anyOf"][1]["type"], "null");
    assert_eq!(plain_note["anyOf"][0]["type"], "string");
    assert!(s["Row"]["properties"]["note"]["oneOf"].is_array());
}

/// #3974: a plain-JSON route writes an enum as a string enum, a `String`-keyed `Map` as an
/// object and an `Instant` as a `date-time` string; the tagged route keeps the tagged shapes.
#[test]
fn plain_json_enum_map_and_instant_shapes() {
    let dir = scratch("plain-json-shapes");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"plainshapes\"\nversion = \"0.1.0\"\n",
    );
    write(
        &dir.join("src/api.bynk"),
        "context api\n\n\
         type Action = enum { Opened, Closed }\n\n\
         type Hook = { action: Action, labels: Map[String, String], at: Instant, tally: Map[Int, String] }\n\n\
         service plain from http {\n  json { options: plain }\n\n  \
           on GET(\"/plain\") () -> Effect[HttpResult[Hook]] by v: Visitor {\n    Ok(Hook { action: Opened, labels: Map.empty(), at: Instant.fromEpochMillis(0), tally: Map.empty() })\n  }\n}\n\n\
         service tagged from http {\n  \
           on GET(\"/tagged\") () -> Effect[HttpResult[Hook]] by v: Visitor {\n    Ok(Hook { action: Opened, labels: Map.empty(), at: Instant.fromEpochMillis(0), tally: Map.empty() })\n  }\n}\n",
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let s = &d["components"]["schemas"];
    let plain = &s["Hook.plain"]["properties"];
    assert_eq!(plain["at"]["format"], "date-time");
    assert_eq!(plain["labels"]["type"], "object");
    assert_eq!(plain["labels"]["additionalProperties"]["type"], "string");
    assert_eq!(plain["tally"]["type"], "array");
    assert_eq!(s["Action.plain"]["enum"][0], "Opened");
    let tagged = &s["Hook"]["properties"];
    assert_eq!(tagged["at"]["type"], "integer");
    assert_eq!(tagged["labels"]["type"], "array");
    assert!(s["Action"]["oneOf"].is_array());
}

/// #3916: a `format: problem` route documents its errors as `application/problem+json`
/// with the shared `BynkProblemDetails` schema; a route with no such section, and a
/// route that overrides it with `@errors(format: bynk)`, keep Bynk's own bodies.
#[test]
fn problem_details_routes_document_problem_json() {
    let dir = scratch("problem-details");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"problems\"\nversion = \"0.1.0\"\n",
    );
    write(
        &dir.join("src/api.bynk"),
        "context api\n\n\
         type Widget = { qty: Int }\n\n\
         service problems from http {\n  errors { format: problem }\n\n  \
           on POST(\"/reserve\") (body: Widget) -> Effect[HttpResult[String]] by v: Visitor {\n    Conflict(\"out of stock\")\n  }\n\n  \
           @errors(format: bynk)\n  \
           on POST(\"/legacy\") (body: Widget) -> Effect[HttpResult[String]] by v: Visitor {\n    Conflict(\"out of stock\")\n  }\n}\n\n\
         service plain from http {\n  \
           on POST(\"/plain\") (body: Widget) -> Effect[HttpResult[String]] by v: Visitor {\n    Conflict(\"out of stock\")\n  }\n}\n",
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let problem = "#/components/schemas/BynkProblemDetails";
    let r =
        |path: &str, status: &str| d["paths"][path]["post"]["responses"][status]["content"].clone();
    assert_eq!(
        r("/reserve", "409")["application/problem+json"]["schema"]["$ref"],
        problem
    );
    assert!(r("/reserve", "409").get("application/json").is_none());
    assert_eq!(
        r("/reserve", "400")["application/problem+json"]["schema"]["$ref"],
        problem
    );
    assert!(
        r("/legacy", "409")
            .get("application/problem+json")
            .is_none()
    );
    assert!(r("/legacy", "409").get("application/json").is_some());
    assert!(r("/plain", "409").get("application/problem+json").is_none());
    let schema = &d["components"]["schemas"]["BynkProblemDetails"];
    assert_eq!(
        schema["required"],
        serde_json::json!(["type", "title", "status"])
    );
}

/// #4434: a `@rateLimit` route can answer `429` before its body is read, whichever key it
/// counts by, so the document lists it with the `Retry-After` header; a route without the
/// annotation lists none, and on a `format: problem` service the refusal is problem details.
#[test]
fn a_rate_limited_route_lists_its_429_and_retry_after() {
    let dir = scratch("rate-limited");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"limits\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.cloudflare.RateLimit\"]\n",
    );
    write(
        &dir.join("src/api.bynk"),
        "context api\n\n\
         consumes bynk.cloudflare { RateLimit }\n\n\
         type UserId = String where NonEmpty\n\n\
         actor Reader { auth = Bearer(secret = \"API_TOKEN_SECRET\"), identity = UserId }\n\n\
         capability SignupLimit = RateLimit @limit(10) @period(60.seconds)\n\
         capability NoteLimit = RateLimit @limit(2) @period(60.seconds)\n\n\
         service api from http {\n  \
           @rateLimit(SignupLimit, key: clientIp)\n  \
           on POST(\"/signup\") (body: String) -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"ok\")\n  }\n\n  \
           @rateLimit(NoteLimit, key: identity)\n  \
           on POST(\"/notes\") (body: String) -> Effect[HttpResult[String]] by r: Reader {\n    Ok(\"noted\")\n  }\n\n  \
           @rateLimit(SignupLimit, key: clientIp)\n  \
           on POST(\"/mixed\") (body: String) -> Effect[HttpResult[String]] by v: Visitor {\n    TooManyRequests(\"slow down\")\n  }\n\n  \
           on GET(\"/health\") () -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"up\")\n  }\n}\n\n\
         service problems from http {\n  errors { format: problem }\n\n  \
           @rateLimit(SignupLimit, key: clientIp)\n  \
           on POST(\"/enrol\") (body: String) -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"ok\")\n  }\n\n  \
           @rateLimit(SignupLimit, key: clientIp)\n  \
           on POST(\"/enrol-mixed\") (body: String) -> Effect[HttpResult[String]] by v: Visitor {\n    TooManyRequests(\"slow down\")\n  }\n}\n",
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let refusal = |path: &str| d["paths"][path]["post"]["responses"]["429"].clone();
    for path in ["/signup", "/notes"] {
        let r = refusal(path);
        assert!(r.is_object(), "{path} lists a 429: {r}");
        assert_eq!(r["headers"]["Retry-After"]["required"], true, "{path}");
        assert_eq!(
            r["headers"]["Retry-After"]["schema"]["type"], "integer",
            "{path}"
        );
        assert_eq!(
            r["content"]["application/json"]["schema"]["properties"]["kind"]["const"],
            "RateLimited",
            "{path}"
        );
    }
    // A route with no `@rateLimit` cannot answer one.
    assert!(
        d["paths"]["/health"]["get"]["responses"]
            .get("429")
            .is_none()
    );
    // On a problem-details service the refusal is `application/problem+json`, still with the header.
    let p = refusal("/enrol");
    assert_eq!(
        p["content"]["application/problem+json"]["schema"]["$ref"],
        "#/components/schemas/BynkProblemDetails"
    );
    assert!(p["content"].get("application/json").is_none());
    assert_eq!(p["headers"]["Retry-After"]["required"], true);
    // Where a handler also answers `429`, one response holds both: two bodies under one media type
    // (`oneOf`) on a plain service, one problem schema on a problem service, and `Retry-After` is
    // no longer required because the handler's own `429` need not carry it.
    let m = refusal("/mixed");
    let one_of = m["content"]["application/json"]["schema"]["oneOf"]
        .as_array()
        .unwrap_or_else(|| panic!("a oneOf of the two bodies: {m}"));
    assert_eq!(one_of.len(), 2, "{m}");
    let kinds: Vec<_> = one_of
        .iter()
        .map(|s| {
            s["properties"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(kinds.contains(&vec!["error".to_string()]), "{kinds:?}");
    assert!(
        kinds.contains(&vec!["details".to_string(), "kind".to_string()]),
        "{kinds:?}"
    );
    assert_eq!(m["headers"]["Retry-After"]["required"], false);
    assert!(
        m["description"]
            .as_str()
            .unwrap()
            .contains("TooManyRequests")
            && m["description"].as_str().unwrap().contains("RateLimited")
    );
    let pm = refusal("/enrol-mixed");
    assert_eq!(
        pm["content"]["application/problem+json"]["schema"]["$ref"],
        "#/components/schemas/BynkProblemDetails"
    );
    assert_eq!(pm["headers"]["Retry-After"]["required"], false);
    // A route the router alone refuses keeps the header required.
    assert_eq!(
        refusal("/signup")["headers"]["Retry-After"]["required"],
        true
    );
    golden("openapi-rate-limited.json", &pretty(&d));
}

/// #2858: a type shared by a plain route's request body and response renders the
/// request tagged (`Row`) and the response nullable (`Row.plain`), whichever
/// renders first.
#[test]
fn plain_route_request_and_response_share_a_type() {
    let dir = scratch("plain-json-body");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"plainbody\"\nversion = \"0.1.0\"\n",
    );
    write(
        &dir.join("src/api.bynk"),
        "context api\n\n\
         type Row = { id: String, note: Option[String] }\n\n\
         service api from http {\n  json { options: plain }\n\n  \
           on POST(\"/rows\") (body: Row) -> Effect[HttpResult[Row]] by v: Visitor {\n    Ok(body)\n  }\n}\n",
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let op = &d["paths"]["/rows"]["post"];
    assert_eq!(
        op["requestBody"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/Row"
    );
    assert_eq!(
        op["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/Row.plain"
    );
    let s = &d["components"]["schemas"];
    assert!(s["Row"]["properties"]["note"]["oneOf"].is_array());
    assert_eq!(
        s["Row.plain"]["properties"]["note"]["anyOf"][1]["type"],
        "null"
    );
}

const QUERY_SERVICE: &str = r#"context shop

type Limit = Int where InRange(1, 500)
type Kind = enum { Push, Issue }

type Filter = {
  ---
  The owner to list.
  ---
  owner: Option[String],
  kind: Option[Kind],
  tag: List[String] = [],
  limit: Limit = 50,
  page: Int,
}

service api from http {
  on GET("/activity") (query: Filter) -> Effect[HttpResult[String]] by v: Visitor {
    Ok("hi")
  }

  on GET("/echo") (query: RequestQuery) -> Effect[HttpResult[String]] by v: Visitor {
    Ok("hi")
  }
}
"#;

/// #2854: a typed `query` is one `in: query` parameter per field, with the
/// field's schema, required unless the field is an `Option` or has a default; a
/// raw `RequestQuery` declares none.
#[test]
fn a_typed_query_is_described_as_query_parameters() {
    let dir = scratch("query");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"shop\"\nversion = \"0.3.0\"\n",
    );
    write(&dir.join("src/shop.bynk"), QUERY_SERVICE);
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let params = d["paths"]["/activity"]["get"]["parameters"]
        .as_array()
        .expect("parameters");
    let by_name = |n: &str| {
        params
            .iter()
            .find(|p| p["name"] == n)
            .unwrap_or_else(|| panic!("no `{n}` parameter in {params:?}"))
    };
    assert_eq!(params.len(), 5, "{params:?}");
    assert!(params.iter().all(|p| p["in"] == "query"));
    assert_eq!(by_name("owner")["required"], false);
    assert_eq!(by_name("owner")["schema"]["type"], "string");
    assert_eq!(by_name("kind")["required"], false);
    assert_eq!(by_name("tag")["required"], false);
    assert_eq!(by_name("tag")["schema"]["type"], "array");
    assert_eq!(by_name("tag")["schema"]["items"]["type"], "string");
    assert_eq!(by_name("limit")["required"], false);
    assert_eq!(by_name("limit")["schema"]["minimum"], 1);
    assert_eq!(by_name("limit")["schema"]["maximum"], 500);
    assert_eq!(by_name("page")["required"], true);
    assert_eq!(by_name("owner")["description"], "The owner to list.");
    assert!(d["paths"]["/echo"]["get"].get("parameters").is_none());
}

/// #3343: a field renamed by `@name` is documented under its wire name, in a
/// `cookie`/`query` parameter and in a form body's properties.
#[test]
fn a_renamed_request_field_is_documented_under_its_wire_name() {
    let dir = scratch("field-names");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    write(
        &dir.join("src/p.bynk"),
        r#"context p

type Session = {
  @name("__Host-sid") sid: Option[String],
}

type Signup = {
  --- where the confirmation goes
  @name("e-mail") email: String,
  @name("remember-me") remember: Bool = false,
}

service api from http {
  on GET("/me") (cookies: Session) -> Effect[HttpResult[String]] by v: Visitor {
    Ok("x")
  }

  @form
  on POST("/signup") (body: Signup) -> Effect[HttpResult[String]] by v: Visitor {
    Ok("x")
  }
}
"#,
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let params = d["paths"]["/me"]["get"]["parameters"].as_array().unwrap();
    assert!(
        params
            .iter()
            .any(|p| p["name"] == "__Host-sid" && p["in"] == "cookie"),
        "the cookie parameter is named by its wire key: {params:?}"
    );
    let schema = &d["paths"]["/signup"]["post"]["requestBody"]["content"]["application/x-www-form-urlencoded"]
        ["schema"];
    let props = schema["properties"]
        .as_object()
        .expect("an inline object schema");
    assert!(
        props.contains_key("e-mail") && props.contains_key("remember-me"),
        "{props:?}"
    );
    assert!(
        !props.contains_key("email"),
        "the field's own name is not the key: {props:?}"
    );
    assert_eq!(
        props["e-mail"]["description"],
        "where the confirmation goes"
    );
    assert_eq!(schema["required"], serde_json::json!(["e-mail"]));
}

/// #3380: a `@raw` route whose `body` is a `Stream[Bytes]` is described exactly as one
/// whose `body` is `Bytes`: binary, under its declared media type. Whether the server
/// reads the body whole is not part of the wire contract.
#[test]
fn a_streamed_raw_body_is_described_like_a_buffered_one() {
    let dir = scratch("streamed-raw");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    write(
        &dir.join("src/p.bynk"),
        r#"context p

service api from http {
  limits { maxBody: 1_000_000 }

  @raw(contentType: "application/zip")
  on PUT("/streamed/:name") (name: String, body: Stream[Bytes]) -> Effect[HttpResult[String]] by v: Visitor {
    Ok(name)
  }

  @raw(contentType: "application/zip")
  on PUT("/buffered/:name") (name: String, body: Bytes) -> Effect[HttpResult[String]] by v: Visitor {
    Ok(name)
  }
}
"#,
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let streamed = &d["paths"]["/streamed/{name}"]["put"]["requestBody"];
    let buffered = &d["paths"]["/buffered/{name}"]["put"]["requestBody"];
    assert_eq!(streamed, buffered, "{streamed:?} vs {buffered:?}");
    assert_eq!(
        streamed["content"]["application/zip"]["schema"]["format"],
        "binary"
    );
}

/// #3386: a route guarded by a `SignedCookie` actor is documented with an `apiKey` security scheme
/// `in: cookie`, named after the cookie, and the seam's refusals: `401` on every such route and
/// `403` (a cross-site request) on a state-changing one.
#[test]
fn a_signed_cookie_route_is_documented_with_its_cookie_scheme() {
    let dir = scratch("signed-cookie");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    write(
        &dir.join("src/p.bynk"),
        r#"context p

type UserId = String where NonEmpty

actor User { auth = SignedCookie(secret = "SESSION_KEY", ttl = 12.hours), identity = UserId }

service api from http {
  cors { origins: ["https://app.example.com"], credentials: true }

  on GET("/me") () -> Effect[HttpResult[String]] by u: User {
    Ok(u.identity)
  }

  on POST("/rename") () -> Effect[HttpResult[()]] by u: User {
    NoContent
  }

  on GET("/open") () -> Effect[HttpResult[String]] by v: Visitor {
    Ok("x")
  }
}
"#,
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let scheme = &d["components"]["securitySchemes"]["User"];
    assert_eq!(scheme["type"], "apiKey");
    assert_eq!(scheme["in"], "cookie");
    assert_eq!(scheme["name"], "__Host-session");
    let me = &d["paths"]["/me"]["get"];
    assert_eq!(me["security"][0]["User"], serde_json::json!([]));
    assert!(me["responses"]["401"].is_object());
    assert!(
        me["responses"].get("403").is_none(),
        "a safe method skips the CSRF check: {me:?}"
    );
    let rename = &d["paths"]["/rename"]["post"];
    assert!(rename["responses"]["401"].is_object() && rename["responses"]["403"].is_object());
    let open = &d["paths"]["/open"]["get"];
    assert!(open.get("security").is_none(), "{open:?}");
}

/// #3936: a route guarded by `by who: User | ApiClient` lists both actors' schemes as alternatives
/// (any one admits), documents the `401`, and on a state-changing method the cookie arm's `403`.
#[test]
fn a_sum_of_a_cookie_and_a_token_actor_lists_both_schemes_as_alternatives() {
    let dir = scratch("sum-cookie-token");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    write(
        &dir.join("src/p.bynk"),
        r#"context p

type UserId = String where NonEmpty

actor User { auth = SignedCookie(secret = "SESSION_KEY", ttl = 12.hours), identity = UserId }
actor ApiClient {
  auth = Oidc(issuer = "https://id.example", audience = "api", jwks = "https://id.example/jwks"),
  identity = UserId
}

service api from http {
  cors { origins: ["https://app.example.com"], credentials: true }

  on GET("/orders") () -> Effect[HttpResult[String]] by who: User | ApiClient {
    match who {
      User(u) => Ok(u)
      ApiClient(c) => Ok(c)
    }
  }

  on POST("/orders") () -> Effect[HttpResult[String]] by who: User | ApiClient {
    match who {
      User(u) => Ok(u)
      ApiClient(c) => Ok(c)
    }
  }
}
"#,
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let schemes = &d["components"]["securitySchemes"];
    assert_eq!(schemes["User"]["in"], "cookie");
    assert_eq!(schemes["ApiClient"]["scheme"], "bearer");
    let post = &d["paths"]["/orders"]["post"];
    assert_eq!(
        post["security"],
        serde_json::json!([{ "User": [] }, { "ApiClient": [] }])
    );
    assert!(post["responses"]["401"].is_object() && post["responses"]["403"].is_object());
    let get = &d["paths"]["/orders"]["get"];
    assert!(get["responses"]["401"].is_object());
    assert!(
        get["responses"].get("403").is_none(),
        "a safe method skips the CSRF check: {get:?}"
    );
}

/// #3939 (slice 4, track §11): an actor sum's `ApiKey` members are more alternatives: an `http`
/// `bearer` scheme naming the key's shape for the default `Authorization` form, and an `apiKey` in its
/// header for one that names a `header`. Pinned as a golden.
#[test]
fn an_api_key_sum_lists_each_key_member_as_an_alternative() {
    let dir = scratch("sum-api-key");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"p\"\n\n[unstable]\nallow = [\"bynk.actor.ApiKey\", \"bynk.cloudflare.RateLimit\"]\n",
    );
    write(
        &dir.join("src/p.bynk"),
        r#"context p

consumes bynk.cloudflare { RateLimit }

type UserId = String where NonEmpty

actor Partner { auth = Bearer(secret = "PARTNER_KEY"), identity = UserId }
actor Client { auth = ApiKey(secret = "CLIENT_KEY_PEPPER", prefix = "acme"), identity = UserId }
actor Robot { auth = ApiKey(secret = "ROBOT_KEY_PEPPER", prefix = "beta", header = "X-Api-Key"), identity = UserId }

capability PerIp = RateLimit @limit(1000) @period(60.seconds)

service api from http {
  @rateLimit(PerIp, key: clientIp)
  on GET("/whoami") () -> Effect[HttpResult[String]] by who: Partner | Client | Robot {
    match who {
      Partner(p) => Ok(p)
      Client(c) => Ok(c)
      Robot(r) => Ok(r)
    }
  }
}
"#,
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let get = &d["paths"]["/whoami"]["get"];
    assert_eq!(
        get["security"],
        serde_json::json!([{ "Partner": [] }, { "Client": [] }, { "Robot": [] }])
    );
    assert!(get["responses"]["401"].is_object());
    golden(
        "openapi-api-key-sum.json",
        &pretty(&d["components"]["securitySchemes"]),
    );
}

/// #3939 (slice 5, track §11): a route guarded by one `ApiKey` actor documents the key as an `http`
/// `bearer` scheme whose `bearerFormat` names the prefix (the default `Authorization` form), or as an
/// `apiKey` in the named header, and lists the `401`. Pinned as a golden.
#[test]
fn an_api_key_route_documents_the_default_and_the_named_header_forms() {
    let dir = scratch("single-api-key");
    write(
        &dir.join("bynk.toml"),
        "[project]\nname = \"p\"\n\n[unstable]\nallow = [\"bynk.actor.ApiKey\", \"bynk.cloudflare.RateLimit\"]\n",
    );
    write(
        &dir.join("src/p.bynk"),
        r#"context p

consumes bynk.cloudflare { RateLimit }

type UserId = String where NonEmpty

actor Client { auth = ApiKey(secret = "CLIENT_KEY_PEPPER", prefix = "acme"), identity = UserId }
actor Robot { auth = ApiKey(secret = "ROBOT_KEY_PEPPER", prefix = "beta", header = "X-Api-Key"), identity = UserId }

capability PerIp = RateLimit @limit(1000) @period(60.seconds)

service api from http {
  @rateLimit(PerIp, key: clientIp)
  on GET("/me") () -> Effect[HttpResult[String]] by Client {
    Ok("ok")
  }

  @rateLimit(PerIp, key: clientIp)
  on GET("/robot") () -> Effect[HttpResult[String]] by Robot {
    Ok("ok")
  }
}
"#,
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let me = &d["paths"]["/me"]["get"];
    assert_eq!(me["security"], serde_json::json!([{ "Client": [] }]));
    assert!(me["responses"]["401"].is_object());
    let robot = &d["paths"]["/robot"]["get"];
    assert_eq!(robot["security"], serde_json::json!([{ "Robot": [] }]));
    assert!(robot["responses"]["401"].is_object());
    let schemes = &d["components"]["securitySchemes"];
    assert_eq!(schemes["Client"]["type"], "http");
    assert_eq!(schemes["Client"]["scheme"], "bearer");
    assert_eq!(schemes["Robot"]["type"], "apiKey");
    assert_eq!(schemes["Robot"]["in"], "header");
    assert_eq!(schemes["Robot"]["name"], "X-Api-Key");
    golden("openapi-api-key.json", &pretty(&d));
}

/// #3936: a sum with an open member (`Visitor`) never refuses, so it documents neither the `401`
/// nor the cookie arm's `403`.
#[test]
fn a_sum_with_an_open_member_documents_no_refusal() {
    let dir = scratch("sum-open-member");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    write(
        &dir.join("src/p.bynk"),
        r#"context p

type UserId = String where NonEmpty

actor User { auth = SignedCookie(secret = "SESSION_KEY", ttl = 12.hours), identity = UserId }

service api from http {
  cors { origins: ["https://app.example.com"], credentials: true }

  on POST("/note") () -> Effect[HttpResult[String]] by who: User | Visitor {
    match who {
      User(u) => Ok(u)
      Visitor => Ok("anonymous")
    }
  }
}
"#,
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let post = &d["paths"]["/note"]["post"];
    assert!(post["responses"].get("401").is_none(), "{post:?}");
    assert!(post["responses"].get("403").is_none(), "{post:?}");
}

/// #3631: a user sum variant spelled like an `HttpResult` variant is the sum's constructor, so it
/// adds no response; a genuine `HttpResult.Found` still documents the `302`.
#[test]
fn a_user_sum_variant_named_like_an_http_variant_adds_no_response() {
    let dir = scratch("sum-variant-found");
    write(&dir.join("bynk.toml"), "[project]\nname = \"p\"\n");
    write(
        &dir.join("src/p.bynk"),
        r#"context p

type Item = { id: Int, name: String }
type Outcome = | Found(item: Item) | Absent

service api from http {
  on GET("/outcome/:id") (id: String) -> Effect[HttpResult[Outcome]] by Visitor {
    Ok(Found(Item { id: 1, name: id }))
  }

  on GET("/moved") () -> Effect[HttpResult[String]] by Visitor {
    Found("/elsewhere")
  }
}
"#,
    );
    let d = doc(&dir, &[]);
    assert_valid(&d);
    let outcome = &d["paths"]["/outcome/{id}"]["get"]["responses"];
    assert!(outcome.get("200").is_some(), "{outcome:?}");
    assert!(
        outcome.get("302").is_none(),
        "the user's `Found` is no redirect: {outcome:?}"
    );
    let moved = &d["paths"]["/moved"]["get"]["responses"];
    assert!(
        moved.get("302").is_some(),
        "a genuine `HttpResult.Found` is still a 302: {moved:?}"
    );
}

/// #3513 (C): `cf: RequestCf` is what Cloudflare derived, not something a caller supplies, so
/// the contract documents the path parameter and nothing for `cf`.
#[test]
fn a_cf_parameter_is_not_documented() {
    let dir = scratch("cf");
    write(
        &dir.join("bynk.toml"),
        r#"[project]
name = "geo"
version = "0.1.0"

[unstable]
allow = ["bynk.cloudflare.RequestCf"]
"#,
    );
    write(
        &dir.join("src/geo.bynk"),
        r#"context geo

consumes bynk.cloudflare { RequestCf }

service api from http {
	on GET("/hello/:name") (name: String, cf: RequestCf) -> Effect[HttpResult[String]] by v: Visitor {
		match cf.country {
			Some(c) => Ok("\(name) from \(c)")
			None => Ok(name)
		}
	}
}
"#,
    );
    let doc = doc(&dir, &[]);
    let op = &doc["paths"]["/hello/{name}"]["get"];
    let params = op["parameters"].as_array().expect("parameters");
    assert_eq!(params.len(), 1, "{params:?}");
    assert_eq!(params[0]["name"], "name");
    assert!(op.get("requestBody").is_none());
    assert!(!doc.to_string().contains("RequestCf"), "{doc}");
}

/// A status a handler reaches only through a helper `fn` is documented on its route, as
/// it is in the generated client.
#[test]
fn a_status_reached_through_a_helper_fn_is_documented() {
    let dir = manifest_dir().join("tests/fixtures/http_client/helpers");
    let d = doc(&dir, &[]);
    let statuses = |path: &str| -> BTreeSet<String> {
        d["paths"][path]["post"]["responses"]
            .as_object()
            .unwrap_or_else(|| panic!("no responses for {path}"))
            .keys()
            .cloned()
            .collect()
    };
    for path in ["/claim/{name}", "/shared/{name}"] {
        let s = statuses(path);
        assert!(s.contains("404") && s.contains("409"), "{path}: {s:?}");
    }
    let nested = statuses("/nested/{name}");
    assert!(
        ["404", "409", "410"].iter().all(|c| nested.contains(*c)),
        "{nested:?}"
    );
}

/// `HttpResult`'s own methods keep their receiver's status, and a call whose body cannot be
/// read keeps its route and warns that the responses may be incomplete.
#[test]
fn http_result_methods_are_documented_and_an_unreadable_call_warns() {
    let dir = manifest_dir().join("tests/fixtures/http_client/kernel");
    let d = doc(&dir, &[]);
    let post = |p: &str| d["paths"][p]["post"]["responses"].clone();
    assert!(post("/cookie/{name}")["401"].is_object());
    assert!(post("/cookie/{name}")["409"].is_object());
    assert!(post("/clear")["401"].is_object());
    assert!(post("/header")["403"].is_object());
    assert!(post("/retry")["429"].is_object());

    let scratch = scratch("unreadable");
    write(
        &scratch.join("bynk.toml"),
        "[project]\nname = \"u\"\nversion = \"0.1.0\"\n",
    );
    write(
        &scratch.join("src/u.bynk"),
        "context u\n\ntype Id = String\n\nfn Id.check(self) -> HttpResult[String] {\n  HttpResult.NotFound\n}\n\n\
         service api from http {\n  on GET(\"/a/:name\") (name: Id) -> Effect[HttpResult[String]] by v: Visitor {\n    name.check()\n  }\n}\n",
    );
    let (ok, stdout, stderr) = openapi(&[scratch.to_str().unwrap()]);
    assert!(ok, "{stderr}");
    assert!(stdout.contains("/a/{name}"));
    assert!(
        stderr.contains("`GET /a/:name` of `api`: it calls `name.check`")
            && stderr.contains("may be incomplete"),
        "{stderr}"
    );
}
