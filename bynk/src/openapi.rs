//! `bynk openapi` (#856) — an OpenAPI 3.1 document for a project's `from http`
//! services, a lossless re-projection of facts the compiler already holds.
//!
//! Nothing here re-derives the boundary. Routes and params come from the
//! retained service declarations; each type's shape comes from the shared
//! wire-contract IR (`bynk_check::wire`, #855 DECISION C) that also drives the
//! emitter's codecs and the editor's wire peek; and each route's response set
//! is the peek's body-walked set (`bynk_ide::wire_contract`, DECISION B), so
//! the spec cannot drift from either.
//!
//! # Decision A: refinements
//!
//! Every predicate a boundary type carries is one the codec re-validates, and
//! every one has a JSON Schema equivalent (`minLength`, `minimum`, `pattern`,
//! …). Cross-field predicates (`implies`) are agent invariants, never wire
//! types, so none reaches this document. Each refined schema still carries the
//! predicates as written in `x-bynk-refinements` and spells them out in its
//! `description`, so a consumer reading only the extension, or only the prose,
//! loses nothing.
//!
//! | Bynk                  | JSON Schema                                        |
//! |-----------------------|----------------------------------------------------|
//! | `NonEmpty`            | `minLength: 1`                                     |
//! | `MinLength(n)`        | `minLength: n`                                     |
//! | `MaxLength(n)`        | `maxLength: n`                                     |
//! | `Length(n)`           | `minLength: n`, `maxLength: n`                     |
//! | `Positive`            | `exclusiveMinimum: 0`                              |
//! | `NonNegative`         | `minimum: 0`                                       |
//! | `InRange(a, b)`       | `minimum: a`, `maximum: b`                         |
//! | `IsoDate`             | `format: date`, `minLength: 10`, `maxLength: 10`    |
//! | `Cron`                | `x-bynk-format: cron`, `minLength: 9`              |
//! | `Matches("p")`        | `pattern: "^(?:p)$"` (the codec anchors the match); a `(?i)` or `(?s)` group is written out, or the pattern is left out and noted |
//!
//! A length predicate on a collection counts elements or entries, never characters, and is
//! written under the collection's own keywords (the unit is named in the `description`):
//!
//! | Bynk                                             | JSON Schema                                      |
//! |--------------------------------------------------|--------------------------------------------------|
//! | `List[T]` (also `NonEmpty`, `MinLength`, `MaxLength`, `Length`) | `minItems`, `maxItems`            |
//! | `Set[T]`                                         | `minItems`, `maxItems`, beside `uniqueItems`     |
//! | `Map[K, V]`, entries form                        | `minItems`, `maxItems` on the outer array        |
//! | `Map[String, V]`, plain-JSON route (object form) | `minProperties`, `maxProperties`                 |
//!
//! A length predicate on a `Bytes` counts octets. The schema is the base64 string, so the keywords
//! are its `minLength` and `maxLength`, derived as `4 * ceil(n / 3)` (necessary, not sufficient: eight
//! characters can encode six octets), with the exact octet bound written in `x-bynk-refinements`:
//!
//! | Bynk                                  | JSON Schema                                                          |
//! |---------------------------------------|----------------------------------------------------------------------|
//! | `Bytes where MaxLength(n)`            | `maxLength: 4 * ceil(n / 3)`, `x-bynk-refinements: ["MaxLength(n)"]` |
//! | `Bytes where MinLength(n)`, `NonEmpty` | `minLength: 4 * ceil(n / 3)`, the predicate in `x-bynk-refinements`  |

use bynk_driver::emsg;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bynk_check::wire::{self, WireBody, WireInst, WireModel, WireRef, WireType};
use bynk_ide::wire_contract::{
    BoundaryKind, IrHttpMethod, ResponseOrigin, WireContractModel, http_result_inner,
    real_context_count, wire_contract_for_service,
};
use bynk_ide::{AnalysisRoots, ContextBoundaryInfo, ProjectDiagnostics, SchemaLock};
use bynk_model::{IrHandlerKind, lower_handler_kind_ir};
use bynk_syntax::ast::{
    ErrorFormat, Handler, HttpVariantPayload, Ident, JsonOptions, ServiceDecl, ServiceProtocol,
    TypeDecl, TypeRef, effective_error_format, effective_json_options, http_variant,
};
use bynk_syntax::error::Severity;
use serde_json::{Map, Value, json};

pub(crate) mod left_out;
mod partial;
mod security;

use bynk_check::json_schema::{self, Defs, Deriver, wire_names};

use crate::cli::OpenapiFormatArg;

/// The OpenAPI version the document declares.
pub const OPENAPI_VERSION: &str = "3.1.0";

/// The component the `400` boundary rejection is described once as.
const BOUNDARY_ERROR: &str = "BynkBoundaryError";
/// #3916: the RFC 9457 body a `format: problem` route answers its errors with.
const PROBLEM_DETAILS: &str = "BynkProblemDetails";

/// What names the document: the project's manifest identity.
#[derive(Debug, Clone)]
pub struct Info {
    pub title: String,
    pub version: String,
}

/// Why a document could not be produced.
#[derive(Debug)]
pub enum Error {
    /// The project has errors; the document would describe a program that does
    /// not compile.
    Invalid(Vec<String>),
    /// `--service` names no `from http` service.
    UnknownService { name: String, known: Vec<String> },
    /// The project has no `from http` service.
    NoHttpService,
    /// Two selected services answer the same method and path.
    DuplicateRoute { method: &'static str, path: String },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Invalid(lines) => {
                writeln!(f, "the project has errors; fix them first (`bynk check`):")?;
                for l in lines {
                    writeln!(f, "  {l}")?;
                }
                Ok(())
            }
            Error::UnknownService { name, known } if known.is_empty() => {
                write!(f, "no `from http` service `{name}`; the project has none")
            }
            Error::UnknownService { name, known } => write!(
                f,
                "no `from http` service `{name}`; the project's are: {}",
                known.join(", ")
            ),
            Error::NoHttpService => write!(f, "the project has no `from http` service"),
            Error::DuplicateRoute { method, path } => write!(
                f,
                "more than one service answers `{method} {path}`; pass `--service` to pick one"
            ),
        }
    }
}

impl std::error::Error for Error {}

// ---------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------

/// `bynk openapi`: analyse the project at `root`, write the document.
pub fn run(
    root: &Path,
    service: Option<&str>,
    out: Option<&Path>,
    format: Option<OpenapiFormatArg>,
) -> ExitCode {
    let analysis = analyse(root);
    let doc = match document(&manifest_info(root), &analysis, service) {
        Ok(d) => d,
        Err(e) => {
            emsg!("bynk: error: {e}");
            return ExitCode::FAILURE;
        }
    };
    left_out::warn(&analysis, service);
    warn_incomplete(&analysis, service);
    let format = format.unwrap_or_else(|| match out.and_then(|p| p.extension()) {
        Some(e) if e == "yaml" || e == "yml" => OpenapiFormatArg::Yaml,
        _ => OpenapiFormatArg::Json,
    });
    let text = match format {
        OpenapiFormatArg::Json => {
            let mut s = serde_json::to_string_pretty(&doc).expect("a Value serialises");
            s.push('\n');
            s
        }
        OpenapiFormatArg::Yaml => to_yaml(&doc),
    };
    match out {
        None => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Some(path) => match std::fs::write(path, text) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                emsg!("bynk: error: cannot write {}: {e}", path.display());
                ExitCode::FAILURE
            }
        },
    }
}

/// #2685: the statuses each `from http` route of the project at `root` can
/// answer — the response set `bynk openapi` documents, boundary-implicit
/// statuses included — keyed `<context> <service> <METHOD> <path>`, the key the
/// smoke runner's typed call names its route by. Empty when the project does
/// not check: a smoke run then has nothing to compare an answer against, and
/// says nothing.
pub fn declared_statuses(root: &Path) -> BTreeMap<String, Vec<u16>> {
    let analysis = analyse(root);
    let mut out = BTreeMap::new();
    if !errors_of(&analysis).is_empty() {
        return out;
    }
    let context_count = real_context_count(&analysis.boundary_info, &analysis.unit_sources);
    for (unit, ctx) in &analysis.boundary_info {
        if !analysis.unit_sources.contains_key(unit) {
            continue;
        }
        let expr_types = unit_expr_types(&analysis, unit);
        for svc in ctx.services.values() {
            // M-1's domain clause (ADR 0735, #2999 DECISION A): the project is
            // certified, but `ProjectDiagnostics` carries no `TypedCommons`, so this
            // consumer doesn't hold `bynk_model::lower_protocol_ir`'s input.
            if !matches!(svc.protocol, ServiceProtocol::Http) {
                continue;
            }
            for h in &svc.handlers {
                if !matches!(lower_handler_kind_ir(&h.kind), IrHandlerKind::Http { .. }) {
                    continue;
                }
                let Some(model) = wire_contract_for_service(
                    unit,
                    "",
                    &svc.name.name,
                    h,
                    ctx,
                    &expr_types,
                    &analysis.ty_intern,
                    context_count,
                ) else {
                    continue;
                };
                let BoundaryKind::Http { method, path, .. } = &model.kind else {
                    continue;
                };
                let mut statuses: Vec<u16> = model.responses.iter().map(|r| r.status).collect();
                statuses.sort_unstable();
                statuses.dedup();
                // The key names the context, so a union happens only within one
                // context (two services of one name, method and path), where it is
                // the conservative set.
                let key = format!("{unit} {} {} {path}", svc.name.name, method.as_str());
                let entry: &mut Vec<u16> = out.entry(key).or_default();
                entry.extend(statuses);
                entry.sort_unstable();
                entry.dedup();
            }
        }
    }
    out
}

/// The project's analysis from the files on disk — the round `bynk check` and
/// the language server run.
pub(crate) fn analyse(root: &Path) -> ProjectDiagnostics {
    let roots = AnalysisRoots::Project(root.to_path_buf());
    let mut content: HashMap<PathBuf, String> = HashMap::new();
    let manifest = root.join("bynk.toml");
    if let Ok(text) = std::fs::read_to_string(&manifest) {
        content.insert(manifest, text);
    }
    for path in bynk_ide::discover_files(&roots, &content) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            content.insert(path, text);
        }
    }
    let lock = match std::fs::read_to_string(root.join("bynk.schema.lock")) {
        Ok(text) => SchemaLock::On {
            existing: Some(text),
        },
        Err(_) => SchemaLock::Off,
    };
    bynk_ide::diagnose_project_with(&roots, &content, &lock)
}

/// The document's `info` from `bynk.toml`'s `[project]` / `[package]`, falling
/// back to the directory's name.
fn manifest_info(root: &Path) -> Info {
    let table: Option<toml::Table> = std::fs::read_to_string(root.join("bynk.toml"))
        .ok()
        .and_then(|t| t.parse().ok());
    let field = |key: &str| {
        let t = table.as_ref()?;
        ["project", "package"]
            .iter()
            .find_map(|s| t.get(*s)?.get(key)?.as_str().map(str::to_string))
    };
    Info {
        title: field("name").unwrap_or_else(|| {
            root.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "bynk".to_string())
        }),
        version: field("version").unwrap_or_else(|| "0.0.0".to_string()),
    }
}

// ---------------------------------------------------------------------
// The document
// ---------------------------------------------------------------------

/// One `from http` service selected for the document.
pub(crate) struct Selected<'a> {
    pub unit: &'a str,
    pub service: &'a ServiceDecl,
    pub info: &'a ContextBoundaryInfo,
}

/// The services of `analysis` that `accepts`, named by `want` (`Name` or
/// `unit.Name`), every one when `want` is empty, ordered by unit and name. The
/// selection `bynk openapi` and `bynk client` share.
pub(crate) fn select_services<'a>(
    analysis: &'a ProjectDiagnostics,
    want: &[&str],
    accepts: fn(&ServiceProtocol) -> bool, // `bynk client` also takes the `from websocket` ones (#3906)
) -> Result<Vec<Selected<'a>>, Error> {
    let mut all: Vec<Selected> = Vec::new();
    for (unit, ctx) in &analysis.boundary_info {
        // A synthetic unit (the `bynk` capability surface) has no source.
        if !analysis.unit_sources.contains_key(unit) {
            continue;
        }
        for svc in ctx.services.values() {
            // M-1's domain clause (ADR 0735, #2999 DECISION A): no `TypedCommons`
            // here to lower the protocol from (see `declared_statuses`).
            if accepts(&svc.protocol) {
                all.push(Selected {
                    unit,
                    service: svc,
                    info: ctx,
                });
            }
        }
    }
    all.sort_by(|a, b| (a.unit, &a.service.name.name).cmp(&(b.unit, &b.service.name.name)));
    let known: Vec<String> = all.iter().map(|s| s.service.name.name.clone()).collect();
    let matches = |s: &Selected, name: &str| {
        s.service.name.name == name || format!("{}.{}", s.unit, s.service.name.name) == name
    };
    for name in want {
        if !all.iter().any(|s| matches(s, name)) {
            return Err(Error::UnknownService {
                name: name.to_string(),
                known,
            });
        }
    }
    if all.is_empty() {
        return Err(Error::NoHttpService);
    }
    Ok(all
        .into_iter()
        .filter(|s| want.is_empty() || want.iter().any(|n| matches(s, n)))
        .collect())
}

/// Names each documented route that calls something answering an `HttpResult` the generator
/// cannot read, so the statuses listed for it may be incomplete.
fn warn_incomplete(analysis: &ProjectDiagnostics, service: Option<&str>) {
    let want: Vec<&str> = service.into_iter().collect();
    let Ok(selected) = select_services(analysis, &want, |p| matches!(p, ServiceProtocol::Http))
    else {
        return;
    };
    let context_count = real_context_count(&analysis.boundary_info, &analysis.unit_sources);
    for sel in &selected {
        let expr_types = unit_expr_types(analysis, sel.unit);
        for h in &sel.service.handlers {
            if left_out::not_described(sel.service, h) {
                continue;
            }
            let Some(m) = wire_contract_for_service(
                sel.unit,
                "",
                &sel.service.name.name,
                h,
                sel.info,
                &expr_types,
                &analysis.ty_intern,
                context_count,
            ) else {
                continue;
            };
            if let (Some(call), BoundaryKind::Http { method, path, .. }) =
                (m.unresolved_calls.first(), &m.kind)
            {
                emsg!(
                    "bynk: warning: `{} {path}` of `{}`: it calls `{call}`, which answers an \
                     `HttpResult` the generator cannot read, so the responses listed for it may be \
                     incomplete",
                    method.as_str(),
                    sel.service.name.name
                );
            }
        }
    }
}

/// Build the OpenAPI document for `analysis`' `from http` services — every
/// one, or only `service` (matched as `Name` or `unit.Name`).
pub fn document(
    info: &Info,
    analysis: &ProjectDiagnostics,
    service: Option<&str>,
) -> Result<Value, Error> {
    let service: Vec<&str> = service.into_iter().collect();
    let errors = errors_of(analysis);
    if !errors.is_empty() {
        return Err(Error::Invalid(errors));
    }

    let selected = select_services(analysis, &service, |p| matches!(p, ServiceProtocol::Http))?;

    let context_count = real_context_count(&analysis.boundary_info, &analysis.unit_sources);
    let mut models: Vec<(&Selected, &Handler, WireContractModel)> = Vec::new();
    for sel in &selected {
        let expr_types = unit_expr_types(analysis, sel.unit);
        for h in &sel.service.handlers {
            if left_out::not_described(sel.service, h) {
                continue;
            }
            if let Some(m) = wire_contract_for_service(
                sel.unit,
                "",
                &sel.service.name.name,
                h,
                sel.info,
                &expr_types,
                &analysis.ty_intern,
                context_count,
            ) {
                models.push((sel, h, m));
            }
        }
    }

    let names = SchemaNames::new(&models);
    let mut components = Components::default();
    let mut paths: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    let mut routes: BTreeSet<(String, String)> = BTreeSet::new();

    for (sel, handler, model) in &models {
        let BoundaryKind::Http { method, path, .. } = &model.kind else {
            continue;
        };
        let r = Renderer {
            unit: sel.unit,
            types: &sel.info.types,
            model: &model.boundary,
            names: &names,
            plain: effective_json_options(sel.service.json.as_ref(), handler) == JsonOptions::Plain,
            problem: effective_error_format(sel.service.errors.as_ref(), handler)
                == ErrorFormat::Problem,
        };
        let op = operation(&r, &mut components, sel, handler, model, *method, path);
        // OpenAPI treats templated paths that differ only in parameter names
        // (`/a/{id}`, `/a/{key}`) as the same path.
        let shape = openapi_path(path)
            .split('/')
            .map(|s| if s.starts_with('{') { "{}" } else { s })
            .collect::<Vec<_>>()
            .join("/");
        let item = paths.entry(openapi_path(path)).or_default();
        let key = method.as_str().to_lowercase();
        if !routes.insert((key.clone(), shape)) || item.insert(key, op).is_some() {
            return Err(Error::DuplicateRoute {
                method: method.as_str(),
                path: path.clone(),
            });
        }
    }

    let tags: Vec<Value> = selected
        .iter()
        .map(|s| {
            let mut t = Map::new();
            t.insert("name".into(), json!(s.service.name.name));
            if let Some(d) = &s.service.documentation {
                t.insert("description".into(), json!(d.text.trim()));
            }
            Value::Object(t)
        })
        .collect();

    let mut doc = Map::new();
    doc.insert("openapi".into(), json!(OPENAPI_VERSION));
    doc.insert(
        "info".into(),
        json!({ "title": info.title, "version": info.version }),
    );
    doc.insert("tags".into(), Value::Array(tags));
    doc.insert(
        "paths".into(),
        Value::Object(
            paths
                .into_iter()
                .map(|(p, item)| (p, Value::Object(item)))
                .collect(),
        ),
    );
    if !components.schemas.is_empty() || !components.security.is_empty() {
        let mut c = Map::new();
        if !components.schemas.is_empty() {
            c.insert(
                "schemas".into(),
                Value::Object(components.schemas.into_iter().collect()),
            );
        }
        if !components.security.is_empty() {
            c.insert(
                "securitySchemes".into(),
                Value::Object(components.security.into_iter().collect()),
            );
        }
        doc.insert("components".into(), Value::Object(c));
    }
    Ok(sorted(Value::Object(doc)))
}

/// Rebuild `v` with every object's keys in sorted order. `serde_json`'s map is
/// key-sorted unless some crate in the build enables `preserve_order` (none in
/// this workspace does), and the document must not depend on which crates
/// were built beside this one.
fn sorted(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut entries: Vec<(String, Value)> = m.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sorted).collect()),
        other @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => other,
    }
}

/// `path:line: message` for each error the analysis holds, cheapest first.
pub(crate) fn errors_of(analysis: &ProjectDiagnostics) -> Vec<String> {
    let mut out = Vec::new();
    for f in &analysis.files {
        for d in &f.diagnostics {
            if d.severity == Severity::Error {
                let line = f
                    .text
                    .get(..d.error.span.start)
                    .unwrap_or("")
                    .matches('\n')
                    .count()
                    + 1;
                out.push(format!(
                    "{}:{line}: {}",
                    f.source_path.to_string_lossy().replace('\\', "/"),
                    d.error.message
                ));
            }
        }
    }
    for d in &analysis.unattributed {
        if d.severity == Severity::Error {
            out.push(d.error.message.clone());
        }
    }
    out
}

/// Every file of `unit`'s checked expression types — the response walk
/// filters by the handler's own file id, so the union is safe.
fn unit_expr_types(
    analysis: &ProjectDiagnostics,
    unit: &str,
) -> Vec<(bynk_syntax::span::Span, bynk_check::checker::TyId)> {
    analysis
        .unit_sources
        .get(unit)
        .into_iter()
        .flatten()
        .filter_map(|p| analysis.expr_types.get(p))
        .flatten()
        .cloned()
        .collect()
}

/// `/check/:client` → `/check/{client}`.
fn openapi_path(path: &str) -> String {
    path.split('/')
        .map(|seg| match seg.strip_prefix(':') {
            Some(name) => format!("{{{name}}}"),
            None => seg.to_string(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

// ---------------------------------------------------------------------
// Operations
// ---------------------------------------------------------------------

fn operation(
    r: &Renderer,
    components: &mut Components,
    sel: &Selected,
    handler: &Handler,
    model: &WireContractModel,
    method: IrHttpMethod,
    path: &str,
) -> Value {
    let mut op = Map::new();
    op.insert("tags".into(), json!([sel.service.name.name]));
    op.insert(
        "operationId".into(),
        json!(operation_id(&sel.service.name.name, method, path)),
    );
    if let Some(d) = &handler.documentation {
        let text = d.text.trim();
        if let Some(first) = text.lines().next() {
            op.insert("summary".into(), json!(first.trim()));
        }
        op.insert("description".into(), json!(text));
    }

    let in_path: BTreeSet<&str> = path
        .split('/')
        .filter_map(|s| s.strip_prefix(':'))
        .collect();
    let mut parameters = Vec::new();
    let mut request_body = None;
    // #2858: plain JSON is a property of the response body only. A request is
    // decoded by the lenient decoder whichever mode the route answers in, so its
    // schemas stay the tagged ones.
    let request = Renderer { plain: false, ..*r };
    let r_resp = r;
    let r = &request;
    for p in &handler.params {
        let name = p.name.name.as_str();
        if name == "body" {
            request_body = Some(request_body_of(r, components, handler, &p.type_ref));
        } else if in_path.contains(name) {
            parameters.push(json!({
                "name": name,
                "in": "path",
                "required": true,
                "schema": path_parameter_schema(r, components, &p.type_ref),
            }));
        } else if name == "query" {
            // #2854: a typed `query` record is one `in: query` parameter per
            // field; the raw `RequestQuery` view declares none.
            parameters.extend(query_parameters(r, components, &p.type_ref, "query"));
        } else if name == "cookies" {
            // #3277: a typed `cookies` record is one `in: cookie` parameter per field.
            parameters.extend(query_parameters(r, components, &p.type_ref, "cookie"));
        } else if name == "headers" {
            // #3911: a typed `headers` record is one `in: header` parameter per field; the raw
            // `RequestHeaders` view declares none.
            parameters.extend(query_parameters(r, components, &p.type_ref, "header"));
        }
        // Any other param is the raw `RequestHeaders` view (read-only and untyped here); the
        // checker admits no other.
    }
    // The headers the route's actor names in its `envelope`, less any the handler also takes.
    if let Some(seam) = bynk_check::envelope::envelope_seam_for(handler, &sel.info.actors) {
        let ty = TypeRef::Named(Ident {
            name: seam.type_name,
            span: handler.span,
        });
        for p in query_parameters(r, components, &ty, "header") {
            let same = |q: &Value| {
                let name = |v: &Value| v["name"].as_str().map(str::to_ascii_lowercase);
                q["in"] == "header" && name(q) == name(&p)
            };
            if !parameters.iter().any(same) {
                parameters.push(p);
            }
        }
    }
    if !parameters.is_empty() {
        op.insert("parameters".into(), Value::Array(parameters));
    }
    if let Some(b) = request_body {
        op.insert("requestBody".into(), b);
    }

    let mut responses = responses_of(r_resp, components, handler, model);
    if let Some(seam) = bynk_check::actors::signed_cookie_seam_for(handler, &sel.info.actors) {
        security::signed_cookie_security(&mut op, &mut responses, components, &seam, method);
    } else if let Some(members) = bynk_check::actors::sum_members_for(handler, &sel.info.actors) {
        security::sum_security(&mut op, &mut responses, components, &members, method);
    } else if let Some(seam) = bynk_check::api_key::api_key_seam_for(handler, &sel.info.actors) {
        security::api_key_security(&mut op, &mut responses, components, &seam);
    }
    op.insert("responses".into(), responses);
    Value::Object(op)
}

/// #2854: the `in: query` parameters of a handler's typed `query` record, one per
/// field. A field is required unless it is an `Option` or carries a default; a
/// `List` field is an array whose items repeat the key (`?tag=a&tag=b`, OpenAPI's
/// default `form` style with `explode`). Refinements reach the schema as they do
/// for a path parameter. The raw `RequestQuery` view is not a record, so it
/// declares none.
fn query_parameters(
    r: &Renderer,
    components: &mut Components,
    ty: &TypeRef,
    location: &str,
) -> Vec<Value> {
    let TypeRef::Named(id) = ty else {
        return Vec::new();
    };
    let Some(bynk_syntax::ast::TypeBody::Record(record)) = r.types.get(&id.name).map(|t| &t.body)
    else {
        return Vec::new();
    };
    record
        .fields
        .iter()
        .map(|f| {
            let (inner, list, optional) = if let TypeRef::List(inner, _) = &f.type_ref {
                (inner.as_ref(), true, false)
            } else if let TypeRef::Option(inner, _) = &f.type_ref {
                (inner.as_ref(), false, true)
            } else {
                (&f.type_ref, false, false)
            };
            let item = r.parameter_schema(components, inner);
            let schema = if list {
                json!({ "type": "array", "items": item })
            } else {
                item
            };
            let mut param = Map::new();
            // #3343: a field renamed by `@name` is documented under its wire name.
            let name = f.wire_name().unwrap_or_else(|| f.name.name.clone());
            param.insert("name".into(), json!(name));
            param.insert("in".into(), json!(location));
            param.insert("required".into(), json!(!optional && f.init.is_none()));
            if let Some(d) = &f.documentation {
                param.insert("description".into(), json!(d.text.trim()));
            }
            param.insert("schema".into(), schema);
            Value::Object(param)
        })
        .collect()
}

/// #3910: a path parameter's schema. An enum is read off the segment by variant name, so it is a
/// string enumeration of the names, not the tagged object its body form is; everything else is
/// the type's own schema (a refined or opaque type carries its `type`, `format` and bounds).
fn path_parameter_schema(r: &Renderer, components: &mut Components, ty: &TypeRef) -> Value {
    if let TypeRef::Named(id) = ty
        && let Some(bynk_syntax::ast::TypeBody::Sum(sum)) = r.types.get(&id.name).map(|t| &t.body)
        && sum.variants.iter().all(|v| v.payload.is_empty())
    {
        return json!({ "type": "string", "enum": wire_names::path_enum_names(sum) });
    }
    r.parameter_schema(components, ty)
}

/// `api` + `GET` + `/check/:client` → `api_get_check_client`.
fn operation_id(service: &str, method: IrHttpMethod, path: &str) -> String {
    let mut id = format!("{service}_{}", method.as_str().to_lowercase());
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        id.push('_');
        id.extend(
            seg.trim_start_matches(':')
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }),
        );
    }
    id
}

fn request_body_of(
    r: &Renderer,
    components: &mut Components,
    handler: &Handler,
    ty: &TypeRef,
) -> Value {
    let raw_types = handler.raw_content_types();
    if !raw_types.is_empty() {
        // #3912: one media-type entry per accepted type.
        let content: serde_json::Map<String, Value> = raw_types
            .into_iter()
            .map(|ct| {
                (
                    ct.to_string(),
                    json!({ "schema": { "type": "string", "format": "binary" } }),
                )
            })
            .collect();
        return json!({ "required": true, "content": content });
    }
    let shape = wire::wire_ref(ty, r.types);
    // #3276: a `@form` route's body is the same record under the form media type.
    let media = if handler
        .annotations
        .iter()
        .any(|a| a.name.name == "multipart")
    {
        "multipart/form-data"
    } else if handler.annotations.iter().any(|a| a.name.name == "form") {
        "application/x-www-form-urlencoded"
    } else {
        "application/json"
    };
    // #3343: a form body with a field renamed by `@name` documents the wire keys, so
    // the schema is written out rather than referencing the record's own component.
    let schema = if media == "application/json" {
        None
    } else {
        renamed_form_schema(r, components, ty)
    }
    .unwrap_or_else(|| r.ref_schema(components, &shape));
    json!({
        "required": true,
        "content": { media: { "schema": schema } },
    })
}

/// #3343: the object schema of a form or multipart body record keyed by each field's
/// wire name, when at least one field is renamed by `@name`; `None` otherwise.
fn renamed_form_schema(r: &Renderer, components: &mut Components, ty: &TypeRef) -> Option<Value> {
    let TypeRef::Named(id) = ty else {
        return None;
    };
    let bynk_syntax::ast::TypeBody::Record(record) = &r.types.get(&id.name)?.body else {
        return None;
    };
    if record.fields.iter().all(|f| f.wire_name().is_none()) {
        return None;
    }
    let mut properties = Map::new();
    let mut required = Vec::new();
    for f in &record.fields {
        let (inner, list, optional) = if let TypeRef::List(inner, _) = &f.type_ref {
            (inner.as_ref(), true, false)
        } else if let TypeRef::Option(inner, _) = &f.type_ref {
            (inner.as_ref(), false, true)
        } else {
            (&f.type_ref, false, false)
        };
        let item = if let TypeRef::Named(n) = inner
            && n.name == "File"
        {
            json!({ "type": "string", "format": "binary" })
        } else {
            r.parameter_schema(components, inner)
        };
        let mut schema = if list {
            json!({ "type": "array", "items": item })
        } else {
            item
        };
        // The component schema carries a field's doc as its description; so does this.
        if let (Some(d), Some(o)) = (&f.documentation, schema.as_object_mut()) {
            o.insert("description".into(), json!(d.text.trim()));
        }
        let name = f.wire_name().unwrap_or_else(|| f.name.name.clone());
        if !optional && !list && f.init.is_none() {
            required.push(json!(name));
        }
        properties.insert(name, schema);
    }
    let mut schema = Map::new();
    schema.insert("type".into(), json!("object"));
    schema.insert("properties".into(), Value::Object(properties));
    if !required.is_empty() {
        schema.insert("required".into(), Value::Array(required));
    }
    Some(Value::Object(schema))
}

/// The media type of a problem-details body (#3916).
const PROBLEM_MEDIA: &str = "application/problem+json";

fn problem_ref() -> Value {
    json!({ "$ref": format!("#/components/schemas/{PROBLEM_DETAILS}") })
}

fn responses_of(
    r: &Renderer,
    components: &mut Components,
    handler: &Handler,
    model: &WireContractModel,
) -> Value {
    let success = http_result_inner(&handler.return_type);
    /// One status's accumulated descriptions, bodies and headers.
    #[derive(Default)]
    struct Entry {
        descriptions: Vec<String>,
        /// `(media type, schema)`, deduplicated.
        bodies: Vec<(String, Value)>,
        headers: Map<String, Value>,
    }
    let mut by_status: BTreeMap<u16, Entry> = BTreeMap::new();
    for resp in &model.responses {
        // The declared success is listed whether or not the body returns it; the
        // document lists only what the handler can answer (Decision B).
        if resp.origin == ResponseOrigin::DeclaredSuccess && !model.ok_reachable {
            continue;
        }
        let e = by_status.entry(resp.status).or_default();
        let mut describe = |d: String| {
            if !e.descriptions.contains(&d) {
                e.descriptions.push(d);
            }
        };
        let body = |media: &str, schema: Value, e: &mut Entry| {
            if !e.bodies.iter().any(|(m, s)| m == media && *s == schema) {
                e.bodies.push((media.to_string(), schema));
            }
        };
        if let ResponseOrigin::BoundaryImplicit { why } = &resp.origin {
            describe(format!("{} — {why}", resp.variant));
            // #4434: a rate-limited refusal says when to try again, whichever way it is written.
            if resp.variant == "RateLimited" {
                e.headers.insert(
                    "Retry-After".into(),
                    json!({
                        "description": "Seconds until the limiter's window lets the caller try again.",
                        "required": true,
                        "schema": { "type": "integer", "minimum": 1 },
                    }),
                );
            }
            if r.problem
                && matches!(
                    resp.variant.as_str(),
                    "StructuralMismatch"
                        | "PayloadTooLarge"
                        | "UnsupportedMediaType"
                        | "RateLimited"
                )
            {
                components.problem_details();
                body(PROBLEM_MEDIA, problem_ref(), e);
                continue;
            }
            match resp.variant.as_str() {
                "StructuralMismatch" => {
                    components.boundary_error();
                    body(
                        "application/json",
                        json!({ "$ref": format!("#/components/schemas/{BOUNDARY_ERROR}") }),
                        e,
                    );
                }
                "PayloadTooLarge" | "UnsupportedMediaType" | "RateLimited" => body(
                    "application/json",
                    json!({
                        "type": "object",
                        "required": ["kind", "details"],
                        "properties": {
                            "kind": { "const": resp.variant },
                            "details": { "type": "string" },
                        },
                    }),
                    e,
                ),
                _ => {}
            }
            continue;
        }
        describe(resp.variant.clone());
        let Some(v) = http_variant(&resp.variant) else {
            continue;
        };
        match v.payload {
            HttpVariantPayload::Value => {
                if let Some(t) = success
                    && !matches!(t, TypeRef::Unit(_))
                {
                    let shape = wire::wire_ref(t, r.types);
                    body("application/json", r.ref_schema(components, &shape), e);
                }
            }
            HttpVariantPayload::Message if r.problem => {
                components.problem_details();
                body(PROBLEM_MEDIA, problem_ref(), e);
            }
            HttpVariantPayload::Message => body(
                "application/json",
                json!({
                    "type": "object",
                    "required": ["error"],
                    "properties": { "error": { "type": "string" } },
                }),
                e,
            ),
            HttpVariantPayload::Location => {
                e.headers.insert(
                    "Location".into(),
                    json!({ "required": true, "schema": { "type": "string" } }),
                );
            }
            HttpVariantPayload::Streamed => {
                body("text/event-stream", json!({ "type": "string" }), e);
            }
            HttpVariantPayload::Raw
            | HttpVariantPayload::RawTagged
            | HttpVariantPayload::RawStreamed
            | HttpVariantPayload::Partial
            | HttpVariantPayload::RawError => {
                // Author-owned bytes under an author-chosen media type; no codec.
                body("*/*", json!({ "type": "string", "format": "binary" }), e);
                if v.payload == HttpVariantPayload::Partial {
                    e.headers
                        .insert("Content-Range".into(), partial::content_range_header());
                }
                if v.payload == HttpVariantPayload::RawTagged {
                    e.headers.insert(
                        "ETag".into(),
                        json!({ "required": true, "schema": { "type": "string" } }),
                    );
                }
            }
            // #3927: a page is markup, always `text/html; charset=utf-8`.
            HttpVariantPayload::Page | HttpVariantPayload::PageError => {
                body("text/html", json!({ "type": "string" }), e);
            }
            HttpVariantPayload::None => {}
        }
    }

    let mut out = Map::new();
    for (status, mut e) in by_status {
        // #4434: the router's `429` always says when to try again, but a handler's own `429` at the
        // same status need not (`TooManyRequests` carries `Retry-After` only if it asks for one), so
        // the header is required only where the router's refusal is the one answer.
        if e.descriptions.iter().any(|d| !d.starts_with("RateLimited"))
            && let Some(h) = e
                .headers
                .get_mut("Retry-After")
                .and_then(Value::as_object_mut)
        {
            h.insert("required".into(), json!(false));
        }
        let mut resp = Map::new();
        resp.insert("description".into(), json!(e.descriptions.join("; ")));
        if !e.headers.is_empty() {
            resp.insert("headers".into(), Value::Object(e.headers));
        }
        if !e.bodies.is_empty() {
            let mut by_media: BTreeMap<String, Vec<Value>> = BTreeMap::new();
            for (m, s) in e.bodies {
                by_media.entry(m).or_default().push(s);
            }
            let content: Map<String, Value> = by_media
                .into_iter()
                .map(|(m, mut schemas)| {
                    let schema = if schemas.len() == 1 {
                        schemas.remove(0)
                    } else {
                        json!({ "oneOf": schemas })
                    };
                    (m, json!({ "schema": schema }))
                })
                .collect();
            resp.insert("content".into(), Value::Object(content));
        }
        out.insert(status.to_string(), Value::Object(resp));
    }
    Value::Object(out)
}

// ---------------------------------------------------------------------
// Schemas
// ---------------------------------------------------------------------

/// The `components/schemas` collected while rendering.
#[derive(Default)]
struct Components {
    schemas: BTreeMap<String, Value>,
    /// #3386: the `components/securitySchemes`, by actor name.
    security: BTreeMap<String, Value>,
}

impl Components {
    /// Insert once: a second request for the same name is the same type.
    fn put(&mut self, name: String, make: impl FnOnce() -> Value) {
        self.schemas.entry(name).or_insert_with(make);
    }

    /// #3916: the RFC 9457 problem details a `format: problem` route answers an error
    /// with (`runtime/http.ts`'s `problemResponse`).
    fn problem_details(&mut self) {
        self.put(PROBLEM_DETAILS.to_string(), || {
            json!({
                "description": "An error as RFC 9457 problem details. An error variant has \
                                `type` `about:blank`; a router rejection has a \
                                `https://bynk-lang.org/problems/<kind>` type and its own \
                                members (`kind`, `path`, `expected`, `actual`, `violation`).",
                "type": "object",
                "required": ["type", "title", "status"],
                "properties": {
                    "type": { "type": "string" },
                    "title": { "type": "string" },
                    "status": { "type": "integer" },
                    "detail": { "type": "string" },
                    "kind": { "type": "string" },
                    "path": { "type": "string" },
                    "expected": { "type": "string" },
                    "actual": { "type": "string" },
                    "violation": {
                        "type": "object",
                        "required": ["field", "message", "rule"],
                        "properties": {
                            "field": { "type": "string" },
                            "message": { "type": "string" },
                            "rule": { "type": "object" },
                        },
                    },
                },
            })
        });
    }

    /// The `400` body the boundary answers a malformed or invalid request with
    /// (`runtime/boundary.ts`'s `BoundaryError`, minus the caller-side
    /// `Transport`).
    fn boundary_error(&mut self) {
        self.put(BOUNDARY_ERROR.to_string(), || {
            json!({
                "description": "A request the boundary rejected: malformed JSON, a value of the \
                                wrong shape, or one that violates a refinement.",
                "oneOf": [
                    {
                        "type": "object",
                        "required": ["kind", "details"],
                        "properties": {
                            "kind": { "const": "MalformedJson" },
                            "details": { "type": "string" },
                        },
                    },
                    {
                        "type": "object",
                        "required": ["kind", "path", "expected", "actual"],
                        "properties": {
                            "kind": { "const": "StructuralMismatch" },
                            "path": { "type": "string" },
                            "expected": { "type": "string" },
                            "actual": { "type": "string" },
                        },
                    },
                    {
                        "type": "object",
                        "required": ["kind", "path", "violation"],
                        "properties": {
                            "kind": { "const": "RefinementViolation" },
                            "path": { "type": "string" },
                            "violation": { "$ref": "#/components/schemas/ValidationViolation" },
                        },
                    },
                ],
            })
        });
        self.validation_violation();
    }

    /// #3952: the `violation` of a `RefinementViolation`: the field, the message
    /// and the rule that failed. The offending value is never part of it.
    fn validation_violation(&mut self) {
        self.put("ValidationViolation".to_string(), || {
            json!({
                "description": "The refinement a value broke. The offending value is never echoed.",
                "type": "object",
                "required": ["field", "message", "rule"],
                "properties": {
                    "field": { "type": "string" },
                    "message": { "type": "string" },
                    "rule": { "$ref": "#/components/schemas/ValidationRule" },
                },
            })
        });
        self.put("ValidationBound".to_string(), || {
            let bound = |kind: &str, value: Value| {
                json!({
                    "type": "object",
                    "required": ["kind", "value"],
                    "properties": { "kind": { "const": kind }, "value": value },
                })
            };
            json!({
                "description": "A numeric argument of a rule, of the refined type's own base. \
                                A `Decimal` is its canonical text and a `Duration` its milliseconds.",
                "oneOf": [
                    bound("IntBound", json!({ "type": "integer" })),
                    bound("FloatBound", json!({ "type": "number" })),
                    bound("DecimalBound", json!({ "type": "string" })),
                    bound("DurationBound", json!({ "type": "integer" })),
                ],
            })
        });
        self.put("ValidationRule".to_string(), || {
            let rule = |kind: &str, fields: &[(&str, Value)]| {
                let mut properties = serde_json::Map::new();
                properties.insert("kind".to_string(), json!({ "const": kind }));
                let mut required = vec![json!("kind")];
                for (name, schema) in fields {
                    properties.insert((*name).to_string(), schema.clone());
                    required.push(json!(name));
                }
                json!({ "type": "object", "required": required, "properties": properties })
            };
            let bound = json!({ "$ref": "#/components/schemas/ValidationBound" });
            let limit = json!({ "type": "integer" });
            json!({
                "description": "The predicate a refinement enforces, with its argument. `WellFormed` is \
                                a value that is not a valid member of its base type at all.",
                "oneOf": [
                    rule("NonNegative", &[]),
                    rule("Positive", &[]),
                    rule("InRange", &[("lo", bound.clone()), ("hi", bound.clone())]),
                    rule("AtLeast", &[("bound", bound.clone())]),
                    rule("AtMost", &[("bound", bound)]),
                    rule("NonEmpty", &[]),
                    rule("MinLength", &[("limit", limit.clone())]),
                    rule("MaxLength", &[("limit", limit.clone())]),
                    rule("Length", &[("limit", limit)]),
                    rule("Matches", &[("pattern", json!({ "type": "string" }))]),
                    rule("IsoDate", &[]),
                    rule("Cron", &[]),
                    rule("WellFormed", &[]),
                ],
            })
        });
    }
}

/// The component name each `(unit, type)` renders under: the bare name, unless
/// two units declare *different* types of that name, in which case both are
/// qualified by their unit (`orders.Money`, `billing.Money`).
struct SchemaNames {
    colliding: BTreeSet<String>,
    /// #2858: names rendered by both a tagged and a plain-JSON route. A plain
    /// route's copy writes its `Option`s as nullable, so it is a distinct
    /// component, suffixed `.plain`; the tagged copy keeps the bare name.
    both_modes: BTreeSet<String>,
}

impl SchemaNames {
    fn new(models: &[(&Selected, &Handler, WireContractModel)]) -> Self {
        // component name → the distinct declarations carrying it. A generic
        // instantiation's name is its codec key (`Page_Item`), and its identity
        // is the generic's declaration plus each argument's.
        let mut seen: HashMap<String, BTreeSet<String>> = HashMap::new();
        let mut modes: HashMap<String, BTreeSet<bool>> = HashMap::new();
        for (sel, h, model) in models {
            let plain = effective_json_options(sel.service.json.as_ref(), h) == JsonOptions::Plain;
            for n in model
                .boundary
                .types
                .iter()
                .map(|t| t.name.clone())
                .chain(model.boundary.instantiations.iter().map(|i| i.ts_name()))
            {
                let m = modes.entry(n).or_default();
                m.insert(plain);
                // A plain route's request body is rendered tagged, so a type it
                // shares between request and response needs both renderings.
                if plain && h.params.iter().any(|p| p.name.name == "body") {
                    m.insert(false);
                }
            }
            let decl_id = |name: &str| {
                sel.info
                    .types
                    .get(name)
                    .map(|d| format!("{}:{}", d.span.file.0, d.span.start))
                    .unwrap_or_default()
            };
            for t in &model.boundary.types {
                seen.entry(t.name.clone())
                    .or_default()
                    .insert(decl_id(&t.name));
            }
            for i in &model.boundary.instantiations {
                if let WireInst::RecordInst { name, args } | WireInst::SumInst { name, args } = i {
                    let mut id = decl_id(name);
                    for a in args {
                        id.push('|');
                        id.push_str(&wire::codec_suffix(a));
                        if let TypeRef::Named(n) = a {
                            id.push('@');
                            id.push_str(&decl_id(&n.name));
                        }
                    }
                    seen.entry(i.ts_name()).or_default().insert(id);
                }
            }
        }
        SchemaNames {
            colliding: seen
                .into_iter()
                .filter(|(_, decls)| decls.len() > 1)
                .map(|(n, _)| n)
                .collect(),
            both_modes: modes
                .into_iter()
                .filter(|(_, m)| m.len() > 1)
                .map(|(n, _)| n)
                .collect(),
        }
    }

    fn of(&self, unit: &str, name: &str, plain: bool) -> String {
        let base = if self.colliding.contains(name) {
            format!("{unit}.{name}")
        } else {
            name.to_string()
        };
        if plain && self.both_modes.contains(name) {
            format!("{base}.plain")
        } else {
            base
        }
    }
}

/// Renders one handler's boundary types as JSON Schema.
#[derive(Clone, Copy)]
struct Renderer<'a> {
    unit: &'a str,
    types: &'a HashMap<String, std::sync::Arc<TypeDecl>>,
    model: &'a WireModel,
    names: &'a SchemaNames,
    /// #2858: the route renders its `Option`s as plain JSON (`U` or `null`).
    plain: bool,
    /// #3916: the route answers its errors as RFC 9457 problem details.
    problem: bool,
}

impl json_schema::Names for Renderer<'_> {
    fn of(&self, wire_name: &str) -> String {
        self.names.of(self.unit, wire_name, self.plain)
    }
}

impl Defs for Components {
    fn contains(&self, name: &str) -> bool {
        self.schemas.contains_key(name)
    }

    fn set(&mut self, name: String, schema: Value) {
        self.schemas.insert(name, schema);
    }
}

impl Renderer<'_> {
    /// The shared derivation, publishing under `#/components/schemas/`.
    fn deriver(&self) -> Deriver<'_> {
        Deriver {
            types: self.types,
            model: self.model,
            names: self,
            ref_prefix: "#/components/schemas/",
            plain: self.plain,
            flavour: json_schema::Flavour::Published,
        }
    }

    fn ref_schema(&self, components: &mut Components, r: &WireRef) -> Value {
        self.deriver().ref_schema(components, r)
    }

    fn type_schema(&self, components: &mut Components, t: &WireType) -> Value {
        self.deriver().type_schema(components, t)
    }

    /// A path parameter's schema. A refined scalar is inlined so the
    /// parameter itself carries its constraints (`minLength: 1`), not only a
    /// reference to a component that does.
    fn parameter_schema(&self, components: &mut Components, ty: &TypeRef) -> Value {
        let shape = wire::wire_ref(ty, self.types);
        if let WireRef::Named { name } = &shape
            && let Some(t) = self.model.types.iter().find(|t| &t.name == name)
            && matches!(t.body, WireBody::Scalar(_))
        {
            // Still register the component, so the document names the type.
            self.ref_schema(components, &shape);
            return self.type_schema(components, t);
        }
        self.ref_schema(components, &shape)
    }
}

// ---------------------------------------------------------------------
// YAML
// ---------------------------------------------------------------------

/// Render `v` as block-style YAML. Strings are always double-quoted with
/// JSON's escapes (a YAML double-quoted scalar), so nothing a schema holds —
/// `"true"`, `"1.0"`, a regex — is read back as another type.
pub fn to_yaml(v: &Value) -> String {
    let mut out = String::new();
    match v {
        Value::Object(m) if !m.is_empty() => yaml_map(m, 0, &mut out),
        Value::Array(a) if !a.is_empty() => yaml_seq(a, 0, &mut out),
        other @ (Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Array(_)
        | Value::Object(_)) => {
            out.push_str(&yaml_scalar(other));
            out.push('\n');
        }
    }
    out
}

fn yaml_scalar(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).expect("a string serialises"),
        Value::Array(_) => "[]".into(),
        Value::Object(_) => "{}".into(),
    }
}

fn yaml_key(k: &str) -> String {
    let plain = !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '{' | '}'))
        && !k.starts_with(['-', '{', '.'])
        // YAML 1.1 reads these (any case) as booleans or null.
        && !matches!(
            k.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "y" | "n"
        )
        && k.parse::<f64>().is_err();
    if plain {
        k.to_string()
    } else {
        serde_json::to_string(k).expect("a string serialises")
    }
}

fn is_block(v: &Value) -> bool {
    matches!(v, Value::Object(m) if !m.is_empty()) || matches!(v, Value::Array(a) if !a.is_empty())
}

fn yaml_map(m: &Map<String, Value>, indent: usize, out: &mut String) {
    let pad = " ".repeat(indent);
    for (k, v) in m {
        out.push_str(&pad);
        out.push_str(&yaml_key(k));
        out.push(':');
        yaml_value(v, indent, out);
    }
}

fn yaml_seq(a: &[Value], indent: usize, out: &mut String) {
    let pad = " ".repeat(indent);
    for v in a {
        out.push_str(&pad);
        out.push('-');
        match v {
            Value::Object(m) if !m.is_empty() => {
                // First key on the dash's line, the rest aligned under it.
                let mut inner = String::new();
                yaml_map(m, indent + 2, &mut inner);
                out.push(' ');
                out.push_str(inner.trim_start());
            }
            Value::Array(inner) if !inner.is_empty() => {
                out.push('\n');
                yaml_seq(inner, indent + 2, out);
            }
            other @ (Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_)
            | Value::Object(_)) => {
                out.push(' ');
                out.push_str(&yaml_scalar(other));
                out.push('\n');
            }
        }
    }
}

fn yaml_value(v: &Value, indent: usize, out: &mut String) {
    if is_block(v) {
        out.push('\n');
        match v {
            Value::Object(m) => yaml_map(m, indent + 2, out),
            Value::Array(a) => yaml_seq(a, indent + 2, out),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => unreachable!(),
        }
    } else {
        out.push(' ');
        out.push_str(&yaml_scalar(v));
        out.push('\n');
    }
}
