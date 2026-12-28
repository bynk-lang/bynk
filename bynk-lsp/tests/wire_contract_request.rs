//! #855 (Phase 5, plan Part 7 items 1–2): fixtures over the pure
//! `wire_contract_at`/`to_wire` path, driven against real `diagnose_project`
//! output — `examples/rate-limiter` (HTTP, single-context) and a synthetic
//! two-context project (`on call`, a real cross-context contract hash). Item
//! 3 (the anti-drift e2e fixture + `bynk-tests/tests/wire_shape_drift.rs`) is a
//! later phase, per the plan.
//!
//! `bynk-lsp` is a binary crate: this file includes the pure modules
//! directly, the `architecture_request.rs`/`hover_references.rs` convention
//! established for exactly this reason. Excluded from the published crate
//! (`Cargo.toml`) — fixture 1 reads `../examples/rate-limiter`, outside this
//! crate's package.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bynk_check::wire::{Provenance, Revalidation, WireBody};
use bynk_ide::wire_contract::{
    BoundaryKind, Envelope, IrHttpMethod, NoCrossContextReason, ResponseOrigin, real_context_count,
    wire_contract_at,
};
use bynk_lsp::wire_contract_request::{
    WcBody, WcBoundaryKind, WcEnvelope, WcProvenance, WcResponseOrigin, to_wire,
};
use bynk_syntax::ast::PredKind;

fn find_offset(text: &str, needle: &str) -> usize {
    text.find(needle)
        .unwrap_or_else(|| panic!("`{needle}` not found in fixture"))
}

/// A scratch project directory, removed when the guard is dropped. Derefs to
/// its path, so callers use it wherever they need the project root.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for Scratch {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

fn setup_project(test_name: &str, files: &[(&str, &str)]) -> Scratch {
    let root = std::env::temp_dir().join(format!(
        "bynk-lsp-wire-contract-request-test-{test_name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create test root");
    for (rel, contents) in files {
        let p = root.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(&p, contents).expect("write file");
    }
    Scratch(root)
}

/// Fixture 1 — `examples/rate-limiter`'s `GET /check/:client`: the bare
/// envelope, `ClientId`'s `NonEmpty`/`ViaConstructor` revalidation, the
/// declared/constructed/boundary-implicit response set, `RateView`'s fields
/// in declaration order, and `SingleContext` (the project has one context).
#[test]
fn rate_limiter_http_boundary() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/rate-limiter/src");
    // Content-ownership track (#1086) slice 4: bynk-testkit's complete
    // sources map instead of relying on bynk-emit's disk fallback.
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let diag = bynk_ide::diagnose_project(&root, &sources);
    let file = diag
        .files
        .iter()
        .find(|f| f.source_path.to_string_lossy().ends_with("ratelimit.bynk"))
        .expect("ratelimit.bynk analysed");
    let (rel, text) = (file.source_path.clone(), file.text.clone());
    let info = diag
        .boundary_info
        .get("ratelimit")
        .expect("boundary_info entry for ratelimit");
    let expr_types = diag
        .expr_types
        .get(&rel)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let context_count = real_context_count(&diag.boundary_info, &diag.unit_sources);

    let offset = find_offset(&text, "GET(\"/check/:client\")");
    let model = wire_contract_at(
        "ratelimit",
        &text,
        offset,
        info,
        expr_types,
        &diag.ty_intern,
        context_count,
    )
    .expect("a wire contract at the GET handler");

    assert_eq!(
        model.kind,
        BoundaryKind::Http {
            method: IrHttpMethod::Get,
            path: "/check/:client".to_string(),
            arm: None,
        }
    );
    let bare_param = match &model.envelope {
        Envelope::Bare { param, .. } => param.as_str(),
        other => panic!("expected Envelope::Bare (one param), got {other:?}"),
    };
    assert_eq!(bare_param, "client");

    let statuses: Vec<(u16, &str)> = model
        .responses
        .iter()
        .map(|r| (r.status, r.variant.as_str()))
        .collect();
    assert!(
        statuses.contains(&(200, "Ok")),
        "declared success missing: {statuses:?}"
    );
    assert!(
        statuses.contains(&(429, "TooManyRequests")),
        "constructed response missing: {statuses:?}"
    );
    assert!(
        model
            .responses
            .iter()
            .any(|r| r.status == 400 && matches!(r.origin, ResponseOrigin::BoundaryImplicit { .. })),
        "boundary-implicit 400 missing: {statuses:?}"
    );

    let client_id = model
        .boundary
        .types
        .iter()
        .find(|t| t.name == "ClientId")
        .expect("ClientId is a boundary type");
    assert_eq!(client_id.provenance, Provenance::Owned);
    let WireBody::Scalar(scalar) = &client_id.body else {
        panic!("ClientId should be a scalar, got {:?}", client_id.body);
    };
    assert!(
        scalar
            .predicates
            .iter()
            .any(|p| matches!(p, PredKind::NonEmpty)),
        "ClientId's predicates should include NonEmpty: {:?}",
        scalar.predicates
    );
    assert_eq!(scalar.revalidation, Revalidation::ViaConstructor);

    let rate_view = model
        .boundary
        .types
        .iter()
        .find(|t| t.name == "RateView")
        .expect("RateView is a boundary type");
    let WireBody::Record { fields } = &rate_view.body else {
        panic!("RateView should be a record, got {:?}", rate_view.body);
    };
    assert_eq!(
        fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
        vec!["allowed", "remaining", "resetAt"],
        "RateView's fields must stay in declaration order"
    );

    assert_eq!(
        model.no_cross_context,
        Some(NoCrossContextReason::SingleContext)
    );

    // `to_wire`: the JSON shape a real `bynk/wireContract` response carries.
    let snapshots: HashMap<PathBuf, String> = diag
        .files
        .iter()
        .map(|f| (f.source_path.clone(), f.text.clone()))
        .collect();
    let search_order = diag.doc_scope.get("ratelimit").cloned().unwrap_or_default();
    let wire = to_wire(
        &model,
        &root,
        &text,
        &info.types,
        &diag.index,
        &snapshots,
        &search_order,
    );

    match &wire.kind {
        WcBoundaryKind::Http { method, path } => {
            assert_eq!(method, &"GET");
            assert_eq!(path, "/check/:client");
        }
        other => panic!("expected WcBoundaryKind::Http, got {other:?}"),
    }
    match &wire.envelope {
        WcEnvelope::Bare { param, .. } => assert_eq!(param, "client"),
        other => panic!("expected WcEnvelope::Bare, got {other:?}"),
    }
    assert!(
        wire.responses
            .iter()
            .any(|r| r.status == 200 && matches!(r.origin, WcResponseOrigin::DeclaredSuccess)),
        "{:?}",
        wire.responses
    );

    let client_id_wire = wire
        .types
        .iter()
        .find(|t| t.name == "ClientId")
        .expect("ClientId in the wire model");
    assert!(
        client_id_wire.loc.is_some(),
        "ClientId's own declaration site should resolve through the index"
    );
    assert!(matches!(client_id_wire.provenance, WcProvenance::Owned));
    let WcBody::Scalar { predicates, .. } = &client_id_wire.body else {
        panic!("expected a scalar body, got {:?}", client_id_wire.body);
    };
    assert!(predicates.iter().any(|p| p == "NonEmpty"), "{predicates:?}");

    assert_eq!(wire.no_cross_context, Some("SingleContext"));
    assert!(wire.contract.is_none());
}

// -- Fixture 2: a two-context project with a real `on call` cross-context
// -- boundary — the contract form + hash + `Envelope::Keyed` (multi-param)
// -- path, none of which the single-context rate-limiter fixture exercises.
const PROVIDER_SRC: &str = r#"context billing

type Quote = { amount: Int, currency: String }

service Pricing {
  on call(sku: String, qty: Int) -> Effect[Quote] by Caller {
    Quote { amount: qty * 100, currency: "USD" }
  }
}
"#;
const CONSUMER_SRC: &str = r#"context storefront

consumes billing

service checkout {
  on call(sku: String, qty: Int) -> Effect[Int] by Caller {
    let q <- billing.Pricing(sku, qty)
    q.amount
  }
}
"#;

#[test]
fn two_context_call_contract_form_and_hash() {
    let root = setup_project(
        "two-context",
        &[
            ("billing.bynk", PROVIDER_SRC),
            ("storefront.bynk", CONSUMER_SRC),
        ],
    );
    // Content-ownership track (#1086) slice 4: bynk-testkit's complete
    // sources map instead of relying on bynk-emit's disk fallback.
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let diag = bynk_ide::diagnose_project(&root, &sources);
    let file = diag
        .files
        .iter()
        .find(|f| f.source_path.to_string_lossy().ends_with("billing.bynk"))
        .expect("billing.bynk analysed");
    let text = file.text.clone();
    let info = diag
        .boundary_info
        .get("billing")
        .expect("boundary_info entry for billing");
    let context_count = real_context_count(&diag.boundary_info, &diag.unit_sources);

    let offset = find_offset(&text, "on call(");
    let model = wire_contract_at(
        "billing",
        &text,
        offset,
        info,
        &[],
        &diag.ty_intern,
        context_count,
    )
    .expect("a wire contract at the `Pricing` handler");

    assert_eq!(model.kind, BoundaryKind::Call);
    let params = match &model.envelope {
        Envelope::Keyed { params } => params,
        other => panic!("expected Envelope::Keyed for a two-param call, got {other:?}"),
    };
    assert_eq!(
        params.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        vec!["sku", "qty"],
        "keyed params stay in declaration order"
    );

    assert!(model.no_cross_context.is_none(), "two contexts + on call");
    let contract = model
        .contract
        .clone()
        .expect("on call gets a contract form");
    // The form *shown* is the form *hashed* — no separate computation path.
    assert_eq!(
        contract.hash,
        bynk_check::contract::contract_hash(&contract.normal_form)
    );

    // Independent re-derivation via the exact projection
    // `own_contract_hashes` (`bynk-emit/src/project.rs`) uses, against the
    // same retained table — the hovered/panelled hash must equal what the
    // emitter would stamp as `X-Bynk-Contract`.
    let svc = bynk_check::resolver::CrossContextService {
        name: "Pricing".to_string(),
        params: vec![
            (
                "sku".to_string(),
                bynk_syntax::ast::TypeRef::Base(
                    bynk_syntax::ast::BaseType::String,
                    bynk_syntax::span::Span::new(0, 0),
                ),
            ),
            (
                "qty".to_string(),
                bynk_syntax::ast::TypeRef::Base(
                    bynk_syntax::ast::BaseType::Int,
                    bynk_syntax::span::Span::new(0, 0),
                ),
            ),
        ],
        return_type: bynk_syntax::ast::TypeRef::Named(bynk_syntax::ast::Ident {
            name: "Quote".to_string(),
            span: bynk_syntax::span::Span::new(0, 0),
        }),
        span: bynk_syntax::span::Span::new(0, 0),
        foreign_callers: Vec::new(),
    };
    let independent_form = bynk_check::contract::service_normal_form(&svc, &info.types);
    assert_eq!(contract.normal_form, independent_form);
    assert_eq!(
        contract.hash,
        bynk_check::contract::contract_hash(&independent_form)
    );

    // `to_wire`: the hash and the keyed-param order both survive the wire
    // conversion untouched.
    let snapshots: HashMap<PathBuf, String> = diag
        .files
        .iter()
        .map(|f| (f.source_path.clone(), f.text.clone()))
        .collect();
    let search_order = diag.doc_scope.get("billing").cloned().unwrap_or_default();
    let wire = to_wire(
        &model,
        &root,
        &text,
        &info.types,
        &diag.index,
        &snapshots,
        &search_order,
    );
    assert!(wire.no_cross_context.is_none());
    let wire_contract = wire.contract.expect("wire model carries the contract form");
    assert_eq!(wire_contract.hash, contract.hash);
    match &wire.envelope {
        WcEnvelope::Keyed { params } => {
            assert_eq!(
                params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
                vec!["sku", "qty"]
            );
        }
        other => panic!("expected WcEnvelope::Keyed, got {other:?}"),
    }
}

// -- #3609: `success` (the `T` of `HttpResult[T]`) and per-response `payload`.

const SUCCESS_SRC: &str = r#"context catalogue

type Item = { id: Int, name: String }
type Page[T] = { items: List[T], total: Int }
type Outcome = | Present(item: Item) | Absent

service api from http {
  on GET("/items/:id") (id: Int) -> Effect[HttpResult[Item]] by Visitor {
    Ok(Item { id: id, name: "widget" })
  }

  on GET("/items") () -> Effect[HttpResult[Page[Item]]] by Visitor {
    Ok(Page { items: [], total: 0 })
  }

  on GET("/outcome/:id") (id: Int) -> Effect[HttpResult[Outcome]] by Visitor {
    if id > 0 { Ok(Present(Item { id: id, name: "widget" })) } else { BadRequest("no such item") }
  }

  on GET("/page") () -> Effect[HttpResult[()]] by Visitor {
    Raw(Bytes.fromUtf8("<p>hi</p>"), "text/html")
  }
}
"#;

/// The `bynk/wireContract` JSON for the handler whose header contains `needle`.
fn wire_json_at(test_name: &str, needle: &str) -> serde_json::Value {
    let root = setup_project(test_name, &[("catalogue.bynk", SUCCESS_SRC)]);
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let diag = bynk_ide::diagnose_project(&root, &sources);
    let file = diag
        .files
        .iter()
        .find(|f| f.source_path.to_string_lossy().ends_with("catalogue.bynk"))
        .expect("catalogue.bynk analysed");
    let (rel, text) = (file.source_path.clone(), file.text.clone());
    let info = &diag.boundary_info["catalogue"];
    let expr_types = diag
        .expr_types
        .get(&rel)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let model = wire_contract_at(
        "catalogue",
        &text,
        find_offset(&text, needle),
        info,
        expr_types,
        &diag.ty_intern,
        real_context_count(&diag.boundary_info, &diag.unit_sources),
    )
    .expect("a wire contract at the handler");
    let snapshots: HashMap<PathBuf, String> = diag
        .files
        .iter()
        .map(|f| (f.source_path.clone(), f.text.clone()))
        .collect();
    let search_order = diag.doc_scope.get("catalogue").cloned().unwrap_or_default();
    let wire = to_wire(
        &model,
        &root,
        &text,
        &info.types,
        &diag.index,
        &snapshots,
        &search_order,
    );
    serde_json::to_value(&wire).expect("the model serialises")
}

fn response<'a>(wire: &'a serde_json::Value, variant: &str) -> &'a serde_json::Value {
    wire["responses"]
        .as_array()
        .and_then(|rs| rs.iter().find(|r| r["variant"] == variant))
        .unwrap_or_else(|| panic!("no `{variant}` response in {}", wire["responses"]))
}

fn has_type(wire: &serde_json::Value, name: &str) -> bool {
    wire["types"]
        .as_array()
        .is_some_and(|ts| ts.iter().any(|t| t["name"] == name))
}

#[test]
fn success_of_a_plain_http_result_names_the_item_type() {
    let wire = wire_json_at("success-plain", "GET(\"/items/:id\")");
    assert_eq!(
        wire["success"],
        serde_json::json!({ "kind": "Named", "name": "Item" })
    );
    assert!(
        has_type(&wire, "Item"),
        "`success` must resolve against `types`"
    );
    assert_eq!(response(&wire, "Ok")["payload"], wire["success"]);
    // A boundary-implicit response carries no handler payload.
    let bad = wire["responses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["status"] == 400);
    assert!(bad.is_some_and(|r| r["payload"].is_null()));
}

#[test]
fn success_of_a_generic_payload_resolves_through_instantiations() {
    let wire = wire_json_at("success-generic", "GET(\"/items\")");
    let key = wire["success"]["key"].as_str().expect("an Inst ref");
    assert_eq!(wire["success"]["kind"], "Inst");
    let insts = wire["instantiations"].as_array().expect("instantiations");
    assert!(
        insts.iter().any(|i| i["key"] == key),
        "`success` key `{key}` must name an instantiation: {insts:?}"
    );
}

#[test]
fn success_of_a_sum_payload_names_the_sum_and_messages_are_not_a_bare_string() {
    let wire = wire_json_at("success-sum", "GET(\"/outcome/:id\")");
    assert_eq!(
        wire["success"],
        serde_json::json!({ "kind": "Named", "name": "Outcome" })
    );
    assert!(has_type(&wire, "Outcome"));
    let message = response(&wire, "BadRequest");
    // A message body is `{ "error": String }`, not a bare string, and has no ref
    // into `types`: it is `null` rather than wrong.
    assert!(message["payload"].is_null());
}

#[test]
fn success_of_a_raw_handler_is_null_and_so_is_its_raw_payload() {
    let wire = wire_json_at("success-raw", "GET(\"/page\")");
    assert!(
        wire["success"].is_null(),
        "raw handler: {}",
        wire["success"]
    );
    assert!(response(&wire, "Ok")["payload"].is_null());
    if let Some(raw) = wire["responses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["variant"] == "Raw")
    {
        assert!(raw["payload"].is_null());
    }
}

// -- #3632: the `body` descriptor.

const BODY_SRC: &str = r#"context bodies

type Item = { id: Int, name: String }

service api from http {
  on GET("/value/:id") (id: String) -> Effect[HttpResult[Item]] by Visitor {
    if id == "1" { Ok(Item { id: 1, name: "widget" }) } else { BadRequest("no") }
  }

  on GET("/moved") () -> Effect[HttpResult[Item]] by Visitor {
    SeeOther("/value/1")
  }

  on GET("/page") () -> Effect[HttpResult[()]] by Visitor {
    Raw(Bytes.fromUtf8("<p>hi</p>"), "text/html")
  }

  on GET("/events") () -> Effect[HttpResult[()]] by Visitor {
    Streaming(Stream.of(["a"]).take(1))
  }

  on GET("/gone") () -> Effect[HttpResult[()]] by Visitor {
    NoContent
  }
}
"#;

fn body_json(handler: &str) -> serde_json::Value {
    // Each call gets its own project directory: the tests calling this run in
    // parallel in one process, and `setup_project` deletes and recreates its
    // directory, so a shared name lets one test remove another's project
    // mid-analysis. Handlers repeat across tests, hence the counter.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let slug: String = handler
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let root = setup_project(
        &format!("body-descriptor-{slug}-{call}"),
        &[("bodies.bynk", BODY_SRC)],
    );
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let diag = bynk_ide::diagnose_project(&root, &sources);
    let file = diag
        .files
        .iter()
        .find(|f| f.source_path.to_string_lossy().ends_with("bodies.bynk"))
        .expect("bodies.bynk analysed");
    let (rel, text) = (file.source_path.clone(), file.text.clone());
    let info = &diag.boundary_info["bodies"];
    let expr_types = diag
        .expr_types
        .get(&rel)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let model = wire_contract_at(
        "bodies",
        &text,
        find_offset(&text, handler),
        info,
        expr_types,
        &diag.ty_intern,
        real_context_count(&diag.boundary_info, &diag.unit_sources),
    )
    .expect("a wire contract at the handler");
    let snapshots: HashMap<PathBuf, String> = diag
        .files
        .iter()
        .map(|f| (f.source_path.clone(), f.text.clone()))
        .collect();
    let search_order = diag.doc_scope.get("bodies").cloned().unwrap_or_default();
    let wire = to_wire(
        &model,
        &root,
        &text,
        &info.types,
        &diag.index,
        &snapshots,
        &search_order,
    );
    serde_json::to_value(&wire).expect("the model serialises")
}

#[test]
fn a_value_body_carries_the_same_ref_as_payload() {
    let wire = body_json("GET(\"/value/:id\")");
    let ok = response(&wire, "Ok");
    assert_eq!(ok["body"]["kind"], "Value");
    assert_eq!(ok["body"]["ref"], ok["payload"]);
}

#[test]
fn a_message_body_is_the_error_object() {
    let wire = body_json("GET(\"/value/:id\")");
    let bad = response(&wire, "BadRequest");
    assert_eq!(bad["body"], serde_json::json!({ "kind": "Message" }));
    assert!(bad["payload"].is_null());
}

#[test]
fn a_redirect_has_no_body_and_names_its_header() {
    let wire = body_json("GET(\"/moved\")");
    assert_eq!(
        response(&wire, "SeeOther")["body"],
        serde_json::json!({ "kind": "Redirect", "header": "Location" })
    );
}

#[test]
fn raw_and_stream_bodies_are_opaque_and_unit_ones_are_null() {
    assert_eq!(
        response(&body_json("GET(\"/page\")"), "Raw")["body"],
        serde_json::json!({ "kind": "Raw" })
    );
    assert_eq!(
        response(&body_json("GET(\"/events\")"), "Streaming")["body"],
        serde_json::json!({ "kind": "Stream" })
    );
    let gone = body_json("GET(\"/gone\")");
    assert!(response(&gone, "NoContent")["body"].is_null());
    // A boundary-implicit response has no handler-described body.
    let value = body_json("GET(\"/value/:id\")");
    let implicit = value["responses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["origin"]["kind"] == "BoundaryImplicit")
        .expect("a boundary-implicit response");
    assert!(implicit["body"].is_null());
}

// -- #3687: `success` for an `on call` handler with a cross-context form.

const CALL_SUCCESS_SRC: &str = r#"context billing

type Quote = { amount: Int, currency: String }
type Page[T] = { items: List[T], total: Int }

service Pricing {
  on call(sku: String, qty: Int) -> Effect[Quote] by Caller {
    Quote { amount: qty * 100, currency: "USD" }
  }
}

service Checked {
  on call(sku: String) -> Effect[Result[Quote, String]] by Caller {
    Effect.pure(Ok(Quote { amount: 1, currency: "USD" }))
  }
}

service Listing {
  on call(page: Int) -> Effect[Page[Quote]] by Caller {
    Page { items: [], total: page }
  }
}

service Ping {
  on call(n: Int) -> Effect[()] by Caller {
    Effect.pure(())
  }
}

service api from http {
  on GET("/quote") () -> Effect[HttpResult[Quote]] by Visitor {
    Ok(Quote { amount: 1, currency: "USD" })
  }
}
"#;

/// The `bynk/wireContract` JSON for the `billing` handler whose header contains `needle`, in a
/// project of `contexts` real contexts (`2` adds a consumer, so `on call` has a cross-context form).
fn call_wire_json_at(test_name: &str, needle: &str, contexts: usize) -> serde_json::Value {
    let mut files = vec![("billing.bynk", CALL_SUCCESS_SRC)];
    if contexts > 1 {
        files.push(("storefront.bynk", CONSUMER_SRC));
    }
    let root = setup_project(test_name, &files);
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let diag = bynk_ide::diagnose_project(&root, &sources);
    let file = diag
        .files
        .iter()
        .find(|f| f.source_path.to_string_lossy().ends_with("billing.bynk"))
        .expect("billing.bynk analysed");
    let (rel, text) = (file.source_path.clone(), file.text.clone());
    let info = &diag.boundary_info["billing"];
    let expr_types = diag
        .expr_types
        .get(&rel)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let model = wire_contract_at(
        "billing",
        &text,
        find_offset(&text, needle),
        info,
        expr_types,
        &diag.ty_intern,
        real_context_count(&diag.boundary_info, &diag.unit_sources),
    )
    .expect("a wire contract at the handler");
    let snapshots: HashMap<PathBuf, String> = diag
        .files
        .iter()
        .map(|f| (f.source_path.clone(), f.text.clone()))
        .collect();
    let search_order = diag.doc_scope.get("billing").cloned().unwrap_or_default();
    let wire = to_wire(
        &model,
        &root,
        &text,
        &info.types,
        &diag.index,
        &snapshots,
        &search_order,
    );
    serde_json::to_value(&wire).expect("the model serialises")
}

#[test]
fn an_on_call_success_is_its_record_return_type() {
    let wire = call_wire_json_at("call-success-record", "on call(sku: String, qty", 2);
    assert_eq!(
        wire["success"],
        serde_json::json!({ "kind": "Named", "name": "Quote" })
    );
    assert!(
        has_type(&wire, "Quote"),
        "`success` must resolve against `types`"
    );
}

#[test]
fn an_on_call_result_return_is_kept_whole() {
    let wire = call_wire_json_at(
        "call-success-result",
        "on call(sku: String) -> Effect[Result",
        2,
    );
    // `Result[T, E]` is part of the contract: the caller decodes both arms, so `success` is the
    // whole `Result`, not its `Ok` payload.
    let key = wire["success"]["key"].as_str().expect("an Inst ref");
    assert_eq!(wire["success"]["kind"], "Inst", "{}", wire["success"]);
    assert!(key.starts_with("Result"), "{key}");
    let insts = wire["instantiations"].as_array().expect("instantiations");
    assert!(insts.iter().any(|i| i["key"] == key), "{key} in {insts:?}");
}

#[test]
fn an_on_call_generic_return_resolves_through_instantiations() {
    let wire = call_wire_json_at("call-success-generic", "on call(page: Int", 2);
    let key = wire["success"]["key"].as_str().expect("an Inst ref");
    assert_eq!(wire["success"]["kind"], "Inst");
    let insts = wire["instantiations"].as_array().expect("instantiations");
    assert!(insts.iter().any(|i| i["key"] == key), "{key} in {insts:?}");
}

#[test]
fn an_on_call_unit_return_has_no_success() {
    let wire = call_wire_json_at("call-success-unit", "on call(n: Int", 2);
    assert!(wire["success"].is_null(), "{}", wire["success"]);
}

#[test]
fn a_handler_with_no_cross_context_form_has_no_success() {
    // One context: `on call` has nobody to be called by, so there is no cross-context form.
    let single = call_wire_json_at("call-success-single", "on call(sku: String, qty", 1);
    assert_eq!(single["noCrossContext"], "SingleContext");
    assert!(single["success"].is_null(), "{}", single["success"]);
}

#[test]
fn an_http_handlers_success_is_still_the_type_inside_its_http_result() {
    let wire = call_wire_json_at("call-success-http", "GET(\"/quote\")", 2);
    assert_eq!(
        wire["success"],
        serde_json::json!({ "kind": "Named", "name": "Quote" })
    );
}
