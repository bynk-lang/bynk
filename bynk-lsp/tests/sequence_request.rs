//! #846: `bynk/sequenceModel` — the handler-location and wire-conversion
//! logic in `bynk_lsp::sequence_request`, driven directly (not through a
//! JSON-RPC round trip — `Backend`'s own committed-round gating is exercised
//! by the existing `committed_analysis_serves_the_stale_round_without_refreshing`
//! test in-crate; this file covers the two things that live in
//! `sequence_request` itself: locating the enclosing handler at an arbitrary
//! cursor offset, and the CodeLens site list). Goes through `bynk_ide`, not
//! `Backend`, for the same reason `project_model.rs` does — a hermetic,
//! scratch-project fixture rather than a live server session.

use std::path::PathBuf;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(tag: &str, files: &[(&str, &str)]) -> Scratch {
    let dir = std::env::temp_dir().join(format!(
        "bynk_lsp_sequence_request_{tag}_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for (rel, body) in files {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
    }
    Scratch(dir)
}

const RATELIMIT_SRC: &str = r#"context ratelimit

consumes bynk { Clock }

type ClientId = String where NonEmpty

type RateView = {
  allowed:   Bool,
  remaining: Int,
  resetAt:   Int,
}

agent Limiter {
  key client: ClientId

  store count: Cell[Int]

  on call hit(now: Int, client: ClientId) -> Effect[RateView] {
    let _ <- count.update((c) => c + 1)
    RateView { allowed: count < 10, remaining: 10 - count, resetAt: now }
  }
}

service api from http {
  on GET("/check/:client") (client: ClientId) -> Effect[HttpResult[RateView]] by Visitor given Clock {
    let now  <- Clock.now()
    let view <- Limiter(client).hit(now.toEpochMillis(), client)
    if view.allowed {
      Ok(view)
    } else {
      TooManyRequests("rate limit exceeded")
    }
  }
}

service direct_reply {
  on call(client: ClientId) -> Effect[RateView] by Visitor {
    Limiter(client).hit(1, client)
  }
}
"#;

/// The enclosing-handler lookup must resolve for a cursor anywhere in the
/// body — not just at the handler's opening keyword — since that is where a
/// real "Show Sequence" invocation lands (the CodeLens command carries the
/// range's *start*, but a future cursor-driven trigger would not).
#[test]
fn sequence_model_at_resolves_for_a_cursor_anywhere_in_the_handler_body() {
    let root = scratch("cursor_anywhere", &[("ratelimit.bynk", RATELIMIT_SRC)]);
    // Content-ownership track (#1086) slice 4: bynk-testkit's complete
    // sources map instead of relying on bynk-emit's disk fallback.
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag
        .sequence_info
        .get("ratelimit")
        .expect("sequence_info entry for ratelimit");

    // A cursor on `Limiter` — deep inside the handler body, nowhere near the
    // `on GET(...)` keyword the handler's span starts at.
    let offset = RATELIMIT_SRC
        .find("Limiter(client)")
        .expect("fixture shape");

    let model = bynk_lsp::sequence_request::sequence_model_at(RATELIMIT_SRC, offset, Some(info))
        .expect("a handler encloses this offset");
    // The `by Visitor` principal is the leftmost participant, ahead of the
    // entry, so: Visitor + Entry + Clock + Limiter.
    assert_eq!(
        model.participants.len(),
        4,
        "Actor + Entry + Clock + Limiter"
    );

    // Confirm the LSP-side wire conversion round-trips the span data too — and
    // that the new `Actor` kind and per-branch `reply` cross the wire.
    let wire = bynk_lsp::sequence_request::to_wire(&model, RATELIMIT_SRC, |_| None);
    assert_eq!(wire.participants.len(), 4);
    assert_eq!(wire.participants[0].kind, "Actor");
    assert!(
        wire.participants[0].range.is_some(),
        "the actor participant carries the `by` clause span"
    );
    // request + Clock Call/Return + Limiter Call/Return + a reply-to-actor per branch.
    assert_eq!(wire.messages.len(), 7);
    assert_eq!(wire.blocks.len(), 1);
    let args = wire.messages[3]
        .args
        .as_ref()
        .expect("agent call arguments");
    assert_eq!(
        args.iter()
            .map(|arg| (arg.text.as_str(), arg.param.as_deref(), arg.simple))
            .collect::<Vec<_>>(),
        [
            ("now.toEpochMillis()", Some("now"), false),
            ("client", Some("client"), true),
        ]
    );
    assert_eq!(wire.messages[3].head.as_deref(), Some("hit"));
    assert_eq!(wire.messages[3].label, "hit(now.toEpochMillis(), client)");
}

const RAW_REPLY_SRC: &str = r#"context raw_reply

service api from http {
  on GET("/") () -> Effect[HttpResult[()]] by Visitor {
    Raw(Bytes.fromUtf8("ok"), "text/plain")
  }
}
"#;

#[test]
fn nested_constructor_reply_has_named_structured_arguments() {
    let root = scratch("raw_reply", &[("raw_reply.bynk", RAW_REPLY_SRC)]);
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag
        .sequence_info
        .get("raw_reply")
        .expect("sequence_info")
        .clone();
    let offset = RAW_REPLY_SRC.find("Raw(").expect("fixture shape");
    let model = bynk_lsp::sequence_request::sequence_model_at(RAW_REPLY_SRC, offset, Some(&info))
        .expect("handler lookup");
    let wire = bynk_lsp::sequence_request::to_wire(&model, RAW_REPLY_SRC, |_| None);
    let reply = wire
        .messages
        .iter()
        .find(|message| message.kind == "Return")
        .expect("reply to the actor");
    assert_eq!(reply.head.as_deref(), Some("Raw"));
    assert_eq!(reply.label, "Raw(Bytes.fromUtf8(\"ok\"), \"text/plain\")");
    let args = reply.args.as_ref().expect("reply arguments");
    assert_eq!(args[0].text, "Bytes.fromUtf8(\"ok\")");
    assert_eq!(args[0].param.as_deref(), Some("body"));
    assert!(!args[0].simple);
    assert_eq!(args[1].param.as_deref(), Some("contentType"));
    assert!(args[1].simple);

    let mut unresolved = info;
    unresolved.argument_names.clear();
    let model =
        bynk_lsp::sequence_request::sequence_model_at(RAW_REPLY_SRC, offset, Some(&unresolved))
            .expect("handler lookup without signatures");
    let wire = bynk_lsp::sequence_request::to_wire(&model, RAW_REPLY_SRC, |_| None);
    let reply = wire
        .messages
        .iter()
        .find(|message| message.kind == "Return")
        .expect("reply to the actor");
    assert_eq!(
        reply.args.as_ref().unwrap()[0].param,
        None,
        "unresolved names are represented as null"
    );
    let json = serde_json::to_value(reply).expect("message serializes");
    assert!(json["args"][0]["param"].is_null());
}

/// #2194: an agent's own handler carries its state writes across the wire as
/// `StateWrite` messages from the entry to itself — `Limiter.hit`'s
/// `count.update(…)`, with the write's own range for click-to-code.
#[test]
fn an_agent_handlers_state_write_crosses_the_wire() {
    let root = scratch("state_write", &[("ratelimit.bynk", RATELIMIT_SRC)]);
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag.sequence_info.get("ratelimit").expect("sequence_info");
    let offset = RATELIMIT_SRC.find("count.update").expect("fixture shape");

    let model = bynk_lsp::sequence_request::sequence_model_at(RATELIMIT_SRC, offset, Some(info))
        .expect("the agent handler encloses this offset");
    let wire = bynk_lsp::sequence_request::to_wire(&model, RATELIMIT_SRC, |_| None);
    assert_eq!(wire.messages.len(), 1);
    let w = &wire.messages[0];
    assert_eq!(
        (w.kind, w.label.as_str()),
        ("StateWrite", "count.update(…)")
    );
    assert_eq!((w.from, w.to), (0, 0));
    let json = serde_json::to_value(w).expect("message serializes");
    assert!(json.get("head").is_none());
    assert!(json.get("args").is_none());
    // The range is the write's own line, so a click lands on `count.update`.
    let line = RATELIMIT_SRC[..offset].matches('\n').count() as u32;
    assert_eq!(w.range.start.line, line);
}

const CONSTRUCTOR_SRC: &str = r#"context constructors

capability Notifier {
  fn send(to: String, body: String) -> Effect[()]
}

type Outcome = | OrderAccepted(orderId: String, count: Int) | Failed(reason: String)
type Summary = { title: String, count: Int }
type LeftOutcome = | Shared(leftValue: String)
type RightOutcome = | Shared(rightValue: Int)
type CustomBadRequest = | BadRequest(details: String)
type PendingOutcome = | Pending

service create {
  on call() -> Effect[Outcome] by Visitor given Notifier {
    let _ <- Notifier.send("ops", "queued")
    OrderAccepted("order-1", 1)
  }
}

service summary {
  on call() -> Effect[Summary] by Visitor {
    Summary { title: "today", count: 1 }
  }
}

service left {
  on call() -> Effect[LeftOutcome] by Visitor {
    Shared("left")
  }
}

service right {
  on call() -> Effect[RightOutcome] by Visitor {
    Shared(1)
  }
}

service http_bad_request {
  on call() -> Effect[HttpResult[()]] by Visitor {
    BadRequest("http")
  }
}

service custom_bad_request {
  on call() -> Effect[CustomBadRequest] by Visitor {
    BadRequest("custom")
  }
}

service pending {
  on call() -> Effect[PendingOutcome] by Visitor {
    Pending
  }
}

"#;

#[test]
fn sum_and_record_constructors_expose_parameter_names() {
    let root = scratch("constructors", &[("constructors.bynk", CONSTRUCTOR_SRC)]);
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag
        .sequence_info
        .get("constructors")
        .expect("sequence_info");

    for (needle, head, expected) in [
        (
            "OrderAccepted(\"order-1\"",
            "OrderAccepted",
            &["orderId", "count"][..],
        ),
        ("Summary { title", "Summary", &["title", "count"][..]),
    ] {
        let offset = CONSTRUCTOR_SRC.find(needle).expect("fixture shape");
        let model =
            bynk_lsp::sequence_request::sequence_model_at(CONSTRUCTOR_SRC, offset, Some(info))
                .expect("handler lookup");
        let wire = bynk_lsp::sequence_request::to_wire(&model, CONSTRUCTOR_SRC, |_| None);
        let reply = wire
            .messages
            .iter()
            .find(|message| message.head.as_deref() == Some(head))
            .expect("reply to actor");
        assert_eq!(reply.head.as_deref(), Some(head));
        assert_eq!(
            reply
                .args
                .as_ref()
                .unwrap()
                .iter()
                .map(|arg| arg.param.as_deref())
                .collect::<Vec<_>>(),
            expected.iter().map(|name| Some(*name)).collect::<Vec<_>>(),
            "{head} arguments"
        );
    }

    let offset = CONSTRUCTOR_SRC
        .find("Notifier.send")
        .expect("fixture shape");
    let model = bynk_lsp::sequence_request::sequence_model_at(CONSTRUCTOR_SRC, offset, Some(info))
        .expect("handler lookup");
    let wire = bynk_lsp::sequence_request::to_wire(&model, CONSTRUCTOR_SRC, |_| None);
    let call = wire
        .messages
        .iter()
        .find(|message| message.head.as_deref() == Some("send"))
        .expect("capability call");
    assert_eq!(
        call.args
            .as_ref()
            .unwrap()
            .iter()
            .map(|arg| arg.param.as_deref())
            .collect::<Vec<_>>(),
        [Some("to"), Some("body")]
    );
}

#[test]
fn variant_signatures_are_type_qualified_and_nullary_variants_are_structured() {
    let root = scratch(
        "variant_signatures",
        &[("constructors.bynk", CONSTRUCTOR_SRC)],
    );
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag
        .sequence_info
        .get("constructors")
        .expect("sequence_info");
    assert!(!info.argument_names.contains_key("variant:Shared"));
    assert!(!info.argument_names.contains_key("variant:BadRequest"));

    for (needle, variant, expected_param) in [
        ("Shared(\"left\")", "Shared", "leftValue"),
        ("Shared(1)", "Shared", "rightValue"),
        ("BadRequest(\"http\")", "BadRequest", "message"),
        ("BadRequest(\"custom\")", "BadRequest", "details"),
    ] {
        let offset = CONSTRUCTOR_SRC.find(needle).expect("fixture shape");
        let model =
            bynk_lsp::sequence_request::sequence_model_at(CONSTRUCTOR_SRC, offset, Some(info))
                .expect("handler lookup");
        let wire = bynk_lsp::sequence_request::to_wire(&model, CONSTRUCTOR_SRC, |_| None);
        let reply = wire
            .messages
            .iter()
            .find(|message| message.kind == "Return" && message.head.as_deref() == Some(variant))
            .expect("structured reply");
        assert_eq!(
            reply.args.as_ref().unwrap()[0].param.as_deref(),
            Some(expected_param),
            "{needle}"
        );
    }

    let offset = CONSTRUCTOR_SRC
        .find("    Pending\n")
        .expect("fixture shape");
    let model = bynk_lsp::sequence_request::sequence_model_at(CONSTRUCTOR_SRC, offset, Some(info))
        .expect("handler lookup");
    let wire = bynk_lsp::sequence_request::to_wire(&model, CONSTRUCTOR_SRC, |_| None);
    let reply = wire
        .messages
        .iter()
        .find(|message| message.kind == "Return" && message.head.as_deref() == Some("Pending"))
        .expect("nullary reply");
    assert!(reply.args.as_ref().unwrap().is_empty());
}

#[test]
fn agent_method_reply_uses_the_declared_parameter_names() {
    let root = scratch("agent_reply", &[("ratelimit.bynk", RATELIMIT_SRC)]);
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag.sequence_info.get("ratelimit").expect("sequence_info");
    let offset = RATELIMIT_SRC
        .match_indices("Limiter(client).hit")
        .nth(1)
        .map(|(offset, _)| offset)
        .expect("direct reply fixture");
    let model = bynk_lsp::sequence_request::sequence_model_at(RATELIMIT_SRC, offset, Some(info))
        .expect("handler lookup");
    let wire = bynk_lsp::sequence_request::to_wire(&model, RATELIMIT_SRC, |_| None);
    let reply = wire
        .messages
        .iter()
        .find(|message| {
            message.kind == "Return" && message.head.as_deref() == Some("hit") && message.to == 1
        })
        .expect("structured reply to actor");
    assert_eq!(
        reply
            .args
            .as_ref()
            .unwrap()
            .iter()
            .map(|arg| arg.param.as_deref())
            .collect::<Vec<_>>(),
        [Some("now"), Some("client")]
    );
}

#[test]
fn derived_capability_argument_names_follow_consumed_and_chained_bases() {
    const SRC: &str = r#"context derived_cache

consumes bynk.cloudflare { Kv }

capability Store = Kv
capability FastStore = Store

service cache {
  on call(key: String) -> Effect[Option[String]] by Visitor given FastStore {
    FastStore.get(key)
  }
}
"#;
    let root = scratch("derived_capability_args", &[("derived_cache.bynk", SRC)]);
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag
        .sequence_info
        .get("derived_cache")
        .expect("sequence_info");
    let offset = SRC.find("FastStore.get").expect("fixture shape");
    let model = bynk_lsp::sequence_request::sequence_model_at(SRC, offset, Some(info))
        .expect("handler lookup");
    let wire = bynk_lsp::sequence_request::to_wire(&model, SRC, |_| None);
    let call = wire
        .messages
        .iter()
        .find(|message| message.head.as_deref() == Some("get"))
        .expect("derived capability call");
    assert_eq!(call.args.as_ref().unwrap()[0].param.as_deref(), Some("key"));
}

#[test]
fn consumed_service_call_uses_the_callee_parameter_names() {
    const PLATFORM: &str = r#"context platform

service Pinger {
  on call(n: Int, label: String) -> Effect[Int] by Caller {
    n
  }
}
"#;
    const CONSUMER: &str = r#"context consumer

consumes platform

service api {
  on call() -> Effect[Int] by Visitor {
    let reply <- platform.Pinger(1, "check")
    reply
  }
}

service direct_api {
  on call() -> Effect[Int] by Visitor {
    platform.Pinger(1, "check")
  }
}
"#;
    let root = scratch(
        "consumed_service_args",
        &[("platform.bynk", PLATFORM), ("consumer.bynk", CONSUMER)],
    );
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag
        .sequence_info
        .get("consumer")
        .expect("consumer sequence_info");
    let offset = CONSUMER.find("platform.Pinger").expect("fixture shape");
    let model = bynk_lsp::sequence_request::sequence_model_at(CONSUMER, offset, Some(info))
        .expect("handler lookup");
    let wire = bynk_lsp::sequence_request::to_wire(&model, CONSUMER, |_| None);
    let call = wire
        .messages
        .iter()
        .find(|message| message.head.as_deref() == Some("Pinger"))
        .expect("consumed service call");
    assert_eq!(
        call.args
            .as_ref()
            .unwrap()
            .iter()
            .map(|arg| arg.param.as_deref())
            .collect::<Vec<_>>(),
        [Some("n"), Some("label")]
    );

    let offset = CONSUMER
        .match_indices("platform.Pinger")
        .nth(1)
        .map(|(offset, _)| offset)
        .expect("direct reply fixture");
    let model = bynk_lsp::sequence_request::sequence_model_at(CONSUMER, offset, Some(info))
        .expect("handler lookup");
    let wire = bynk_lsp::sequence_request::to_wire(&model, CONSUMER, |_| None);
    let reply = wire
        .messages
        .iter()
        .find(|message| message.kind == "Return" && message.head.as_deref() == Some("Pinger"))
        .expect("structured reply to actor");
    assert_eq!(
        reply
            .args
            .as_ref()
            .unwrap()
            .iter()
            .map(|arg| arg.param.as_deref())
            .collect::<Vec<_>>(),
        [Some("n"), Some("label")]
    );
}

const BARE_REPLY_SRC: &str = r#"context bare_reply

type View = { title: String }

service api {
  on call(view: View) -> Effect[View] by Visitor {
    view
  }
}
"#;

#[test]
fn non_call_reply_omits_structured_argument_fields() {
    let root = scratch("bare_reply", &[("bare_reply.bynk", BARE_REPLY_SRC)]);
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag.sequence_info.get("bare_reply").expect("sequence_info");
    let model = bynk_lsp::sequence_request::sequence_model_at(
        BARE_REPLY_SRC,
        BARE_REPLY_SRC.find("view\n").expect("fixture shape"),
        Some(info),
    )
    .expect("handler lookup");
    let wire = bynk_lsp::sequence_request::to_wire(&model, BARE_REPLY_SRC, |_| None);
    let reply = wire
        .messages
        .iter()
        .find(|message| message.kind == "Return")
        .expect("reply to actor");
    assert_eq!(reply.head, None);
    assert!(reply.args.is_none());
    let json = serde_json::to_value(reply).expect("message serializes");
    assert!(json.get("head").is_none());
    assert!(json.get("args").is_none());
}

/// Outside any handler body (in the leading `consumes`/`type` declarations)
/// there is nothing to diagram.
#[test]
fn sequence_model_at_is_none_outside_any_handler() {
    let offset = RATELIMIT_SRC.find("consumes bynk").unwrap();
    assert!(bynk_lsp::sequence_request::sequence_model_at(RATELIMIT_SRC, offset, None).is_none());
}

/// The CodeLens site list covers both handler kinds this fixture has — an
/// agent's `on call` and a service's `on GET` — which is the regression this
/// function exists for (`index_queries::code_lenses` only sees the former).
#[test]
fn handler_lens_sites_covers_both_agent_and_service_handlers() {
    let sites = bynk_lsp::sequence_request::handler_lens_sites(RATELIMIT_SRC);
    assert_eq!(sites.len(), 3, "one agent handler + two service handlers");
}

/// #847: the params must deserialize from the **camelCase** wire shape the
/// client sends (`textDocument`/`position`), not the Rust field names. The
/// in-crate tests above drive `sequence_model_at` directly and never round-trip
/// these params, so this mismatch shipped latent in #846 until the doc-view
/// work surfaced the same class of bug — pinned here so it cannot regress.
#[test]
fn params_deserialize_from_the_camelcase_wire_shape() {
    let wire = r#"{"textDocument":{"uri":"file:///x.bynk"},"position":{"line":3,"character":5}}"#;
    let params: bynk_lsp::sequence_request::SequenceModelParams =
        serde_json::from_str(wire).expect("camelCase textDocument/position must deserialize");
    assert_eq!(params.text_document.uri.as_str(), "file:///x.bynk");
    assert_eq!(params.position.line, 3);
    assert_eq!(params.position.character, 5);
}

const TARGETS_SRC: &str = r#"context uptime

consumes bynk { Logger }

type Target = { name: String, url: String }

service checks {
  on call(targets: List[Target]) -> Effect[()] given Logger {
    do Logger.info("start")
    do targets.forEach((t: Target) => Logger.info(t.name))
    Effect.pure(())
  }
}
"#;

/// #3791: a call in a `forEach` closure crosses the wire marked `repeated` — kind, the collection
/// as written and the traversal's own range — inside a `Loop` block; a call beside it carries
/// `null`.
#[test]
fn a_call_in_a_traversal_closure_crosses_the_wire_as_repeated_inside_a_loop() {
    let root = scratch("repeated", &[("uptime.bynk", TARGETS_SRC)]);
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag.sequence_info.get("uptime").expect("sequence_info");
    let offset = TARGETS_SRC.find("targets.forEach").expect("fixture shape");

    let model = bynk_lsp::sequence_request::sequence_model_at(TARGETS_SRC, offset, Some(info))
        .expect("the handler encloses this offset");
    let wire = bynk_lsp::sequence_request::to_wire(&model, TARGETS_SRC, |_| None);
    let json = serde_json::to_value(&wire).expect("serializes");

    let calls: Vec<&serde_json::Value> = json["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["kind"] == "Call")
        .collect();
    assert_eq!(calls.len(), 2);
    assert!(calls[0]["repeated"].is_null() && calls[0]["block"].is_null());
    let repeated = &calls[1]["repeated"];
    assert_eq!(repeated["kind"], "loop");
    assert_eq!(repeated["over"], "targets");
    let line = TARGETS_SRC[..offset].matches('\n').count() as u64;
    assert_eq!(repeated["range"]["start"]["line"], line);
    let block = &json["blocks"][calls[1]["block"].as_u64().unwrap() as usize];
    assert_eq!(block["kind"], "Loop");
    assert_eq!(block["branches"][0]["label"], "each of targets");
}

const AUDIT_TOML: &str = "[project]\nname = \"audit\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n\n[unstable]\nallow = [\"bynk.given.parameters\"]\n";

const AUDIT_SRC: &str = r#"commons lib.audit

consumes bynk { Logger }

fn noteit(msg: String) -> Effect[()] given Logger {
  Logger.info(msg)
}
"#;

const AUDITED_SRC: &str = r#"context audited

uses lib.audit
consumes bynk { Logger }

service api {
  on call(key: String) -> Effect[()] by Caller given Logger {
    do Logger.info("start")
    do noteit(key)
    Effect.pure(())
  }
}
"#;

/// #4768: a call made inside a helper function crosses the wire in a `Call` block naming the
/// helper, with its own `range` in the helper's file and a `source` naming that file; the
/// handler's own messages have no `source`.
#[test]
fn a_call_inside_a_helper_crosses_the_wire_in_a_frame_with_its_own_file() {
    let root = scratch(
        "helper_frame",
        &[
            ("bynk.toml", AUDIT_TOML),
            ("src/lib/audit.bynk", AUDIT_SRC),
            ("src/audited.bynk", AUDITED_SRC),
        ],
    );
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag.sequence_info.get("audited").expect("sequence_info");
    let offset = AUDITED_SRC.find("do noteit").expect("fixture shape");

    let model = bynk_lsp::sequence_request::sequence_model_at(AUDITED_SRC, offset, Some(info))
        .expect("the handler encloses this offset");
    let base = root.0.clone();
    let wire = bynk_lsp::sequence_request::to_wire_with_sources(
        &model,
        AUDITED_SRC,
        |_| None,
        |rel| {
            let abs = base.join(rel);
            Some((
                tower_lsp::lsp_types::Url::from_file_path(&abs).ok()?,
                std::fs::read_to_string(&abs).ok()?,
            ))
        },
    );
    let json = serde_json::to_value(&wire).expect("serializes");

    let block = &json["blocks"][0];
    assert_eq!(block["kind"], "Call");
    assert_eq!(block["helper"]["name"], "noteit");
    assert_eq!(block["helper"]["unit"], "lib.audit");
    assert!(
        block["helper"]["location"]["uri"]
            .as_str()
            .unwrap()
            .ends_with("src/lib/audit.bynk"),
        "{block}"
    );
    // The frame's own range is the call, in the handler's file.
    assert!(block.get("source").is_none());
    let call_line = AUDITED_SRC[..offset].matches('\n').count() as u64;
    assert_eq!(block["range"]["start"]["line"], call_line);

    let calls: Vec<&serde_json::Value> = json["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["kind"] == "Call" && m["head"] == "info")
        .collect();
    assert_eq!(calls.len(), 2, "the handler's own and the helper's");
    assert!(
        calls[0].get("source").is_none(),
        "the handler's own: no source"
    );
    assert_eq!(calls[0]["block"], serde_json::Value::Null);
    let inner = calls[1];
    assert!(
        inner["source"]
            .as_str()
            .unwrap()
            .ends_with("src/lib/audit.bynk")
    );
    let helper_line = AUDIT_SRC
        .lines()
        .position(|l| l.contains("Logger.info(msg)"))
        .unwrap() as u64;
    assert_eq!(inner["range"]["start"]["line"], helper_line);
    assert_eq!(inner["block"], 0);
}

const TALLIED_TOML: &str = "[project]\nname = \"tallied\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n\n[unstable]\nallow = [\"bynk.given.agents\"]\n";

const TALLIED_SRC: &str = r#"context tallied

agent Tally {
  key id: String

  store n: Cell[Int] = 0

  on call read() -> Effect[Int] {
    n
  }
}

fn total(id: String) -> Effect[Int] given Tally {
  Tally(id).read()
}

service api {
  on call(id: String) -> Effect[Int] by Caller {
    total(id)
  }
}
"#;

/// #5698: an agent called by a function is a participant of the handler's diagram, and the call
/// sits in the function's frame.
#[test]
fn an_agent_called_by_a_function_is_drawn_in_the_functions_frame() {
    let root = scratch(
        "fn_agent",
        &[
            ("bynk.toml", TALLIED_TOML),
            ("src/tallied.bynk", TALLIED_SRC),
        ],
    );
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag.sequence_info.get("tallied").expect("sequence_info");
    let offset = TALLIED_SRC.find("    total(id)").expect("fixture shape") + 4;

    let model = bynk_lsp::sequence_request::sequence_model_at(TALLIED_SRC, offset, Some(info))
        .expect("the handler encloses this offset");
    let wire =
        bynk_lsp::sequence_request::to_wire_with_sources(&model, TALLIED_SRC, |_| None, |_| None);
    let json = serde_json::to_value(&wire).expect("serializes");

    assert_eq!(json["blocks"][0]["helper"]["name"], "total", "{json:#}");
    let call = json["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["kind"] == "Call" && m["head"] == "read")
        .unwrap_or_else(|| panic!("the agent call is drawn: {json:#}"));
    assert_eq!(call["block"], 0);
}

const CONCURRENCY_TOML: &str =
    "[project]\nname = \"concurrency\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n";

const CONCURRENCY_SRC: &str = r#"context shop.product

consumes bynk

capability Stock {
  fn level(sku: Int) -> Effect[Int]
}

capability Prices {
  fn get(region: String, sku: Int) -> Effect[Int]
}

capability Couriers {
  fn estimate(sku: Int) -> Effect[Int]
}

provides Stock = FixedStock {
  fn level(sku: Int) -> Effect[Int] { sku }
}

provides Prices = FixedPrices {
  fn get(region: String, sku: Int) -> Effect[Int] { sku }
}

provides Couriers = FixedCouriers {
  fn estimate(sku: Int) -> Effect[Int] { sku }
}

const EstimateBudget: Duration = 2.seconds

fn fastestPrice(sku: Int) -> Effect[Int] given Prices {
  Prices.get("east", sku).race(Prices.get("west", sku))
}

fn deliveryNote(sku: Int) -> Effect[String] given Couriers {
  let r <- Couriers.estimate(sku).within(EstimateBudget)
  Effect.pure("estimated")
}

service page {
  on call(sku: Int) -> Effect[String] by Caller given Stock, Prices, Couriers {
    par {
      let stock <- Stock.level(sku)
      let price <- fastestPrice(sku)
      let delivery <- deliveryNote(sku)
    }
    Effect.pure("done")
  }
}
"#;

/// #5540: a `par` statement and a `.race(…)` cross the wire as blocks of kind `Par` and `Race`,
/// one branch per binding or operand labelled by its text, and the calls in the operands of an
/// effect method are lifeline calls.
#[test]
fn par_and_race_cross_the_wire_as_blocks_with_a_branch_each() {
    let root = scratch(
        "concurrency",
        &[
            ("bynk.toml", CONCURRENCY_TOML),
            ("src/shop/product.bynk", CONCURRENCY_SRC),
        ],
    );
    let roots = bynk_ide::AnalysisRoots::SingleTree(root.0.clone());
    let sources = bynk_testkit::read_project_sources(&roots);
    let diag = bynk_ide::diagnose_project_with(&roots, &sources, &bynk_ide::SchemaLock::Off);
    let info = diag
        .sequence_info
        .get("shop.product")
        .expect("sequence_info");
    let offset = CONCURRENCY_SRC.find("par {").expect("fixture shape");

    let model = bynk_lsp::sequence_request::sequence_model_at(CONCURRENCY_SRC, offset, Some(info))
        .expect("the handler encloses this offset");
    let wire = bynk_lsp::sequence_request::to_wire(&model, CONCURRENCY_SRC, |_| None);
    let json = serde_json::to_value(&wire).expect("serializes");

    let participants: Vec<&str> = json["participants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    for want in ["Stock", "Prices", "Couriers"] {
        assert!(participants.contains(&want), "{want} in {participants:?}");
    }

    let blocks = json["blocks"].as_array().unwrap();
    let labels = |kind: &str| -> Vec<Vec<&str>> {
        blocks
            .iter()
            .filter(|b| b["kind"] == kind)
            .map(|b| {
                b["branches"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|br| br["label"].as_str().unwrap())
                    .collect()
            })
            .collect()
    };
    assert_eq!(
        labels("Par"),
        [[
            "let stock <- Stock.level(sku)",
            "let price <- fastestPrice(sku)",
            "let delivery <- deliveryNote(sku)",
        ]]
    );
    assert_eq!(
        labels("Race"),
        [["Prices.get(\"east\", sku)", "Prices.get(\"west\", sku)"]]
    );
    assert_eq!(labels("Call").len(), 2, "one frame per helper");
}
