//! The dispatch of a route whose actor declares an `envelope` (ADR 1204 and ADR 1206).
//!
//! The router owns one order: verify the signature over the bytes received (`401`), decode the
//! envelope (`400`), then ask each arm's discriminator, and only then does the chosen arm check
//! its own media type, bind its parameters and decode its body. So nothing an unverified sender
//! writes picks a handler, and a delivery no arm takes reaches the catch-all with its body unread.

use super::field_specs::{FieldSpec, field_specs_exprs, record_field_specs};
use super::http::{
    HttpRoute, Sites, final_return, form_media_guards, push_handler_invocation, push_params,
    rate_limit_guards, raw_json_media_guard, response_of, route_condition, route_prelude,
    stamp_rejection,
};
use super::http_body::{
    malformed_body, payload_too_large, push_body_value, push_content_length_guard,
    push_counted_read, push_signature_check,
};
use super::respond::{json_response, set_fault_route, try_catch_stmt};
use super::wire::deserialise_call;
use crate::emitter::RuntimeUse;
use crate::ts_build::{
    as_expr, binary, block, call, const_, ident, if_, let_typed, member, method_call, new,
    not_expr, num_lit, return_, str_lit, strict_eq,
};
use bynk_syntax::ast::{DEFAULT_MAX_BODY, TypeBody, TypeDecl, TypeRef};
use bynk_ts::{TsArrowBody, TsBinaryOp, TsExpr, TsStmt, TsType};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// What the router needs to decode a route's envelope.
#[derive(Debug, Clone)]
pub(super) struct EnvelopeSpec {
    /// The record type the headers are decoded into.
    type_name: String,
    /// Its fields, as the runtime's `headersObject` reads them.
    fields: Vec<FieldSpec>,
    /// Whether the handler's `by` clause binds it, so the wrapper takes it.
    bound: bool,
}

/// The envelope of `h`'s route, when its actor declares one.
pub(super) fn envelope_spec(
    h: &bynk_syntax::ast::Handler,
    actors: &HashMap<String, bynk_syntax::ast::ActorDecl>,
    types: &HashMap<String, Arc<TypeDecl>>,
) -> Option<EnvelopeSpec> {
    let seam = bynk_check::envelope::envelope_seam_for(h, actors)?;
    let TypeBody::Record(record) = &types.get(&seam.type_name)?.body else {
        return None;
    };
    Some(EnvelopeSpec {
        fields: record_field_specs(record, types, false),
        type_name: seam.type_name,
        bound: seam.binder.is_some(),
    })
}

/// The dispatch of one envelope route: its discriminated handlers, then its catch-all, which is
/// the last of `routes`.
pub(super) fn emit_envelope_route_dispatch(
    routes: &[HttpRoute],
    (cors_const, security_const): (Option<&str>, Option<&str>),
    ru: &RuntimeUse,
    consumed_types: &HashSet<String>,
) -> TsStmt {
    let (catch_all, arms) = routes.split_last().expect("a route has a handler");
    let sites: Sites = (cors_const, security_const, catch_all.rejection());
    let mut guarded = route_prelude(catch_all, sites);
    guarded.extend(rate_limit_guards(catch_all, &catch_all.method_key(), sites).0);

    // The signature covers the whole body, so it is read before an arm is known: up to the
    // largest cap of the route's handlers, and the default for one that takes no body.
    let cap = routes
        .iter()
        .map(|r| r.max_body.unwrap_or(DEFAULT_MAX_BODY))
        .max()
        .expect("a route has a handler");
    push_content_length_guard(cap, sites, &mut guarded);
    push_counted_read(cap, sites, &mut guarded);
    let seam = catch_all
        .signature
        .as_ref()
        .expect("only a Signature actor declares an envelope");
    push_signature_check(catch_all, seam, ident("__bytes"), sites, &mut guarded);
    push_envelope_decode(catch_all, sites, ru, &mut guarded);

    for arm in arms {
        let name = arm
            .arm
            .as_deref()
            .expect("a discriminated handler has an arm");
        let mut body = vec![set_fault_route(
            [arm.method.as_str(), " ", &arm.path, " by ", name].concat(),
        )];
        push_arm(
            arm,
            cap,
            (cors_const, security_const),
            ru,
            consumed_types,
            &mut body,
        );
        guarded.push(if_(admits(name), block(body)));
    }
    let mut rest = Vec::new();
    push_arm(
        catch_all,
        cap,
        (cors_const, security_const),
        ru,
        consumed_types,
        &mut rest,
    );
    if arms.is_empty() {
        guarded.extend(rest);
    } else {
        guarded.push(block(rest));
    }

    let (mut inner, condition) = route_condition(catch_all);
    inner.push(if_(condition, block(guarded)));
    block(inner)
}

/// Decode the envelope into `__envelope`, by the decoder and the codec a typed `headers`
/// parameter has, so a missing or refused header is the same `400` naming it.
fn push_envelope_decode(
    route: &HttpRoute,
    (cors_const, security_const, rejected): Sites,
    ru: &RuntimeUse,
    guarded: &mut Vec<TsStmt>,
) {
    let spec = route.envelope.as_ref().expect("an envelope route");
    let refused = |error: TsExpr| {
        return_(Some(stamp_rejection(
            json_response(error, 400),
            cors_const,
            security_const,
            rejected,
        )))
    };
    guarded.push(const_(
        "__envelopeHeaders",
        call(
            ident("__headersObject"),
            vec![
                ident("request"),
                TsExpr::array(field_specs_exprs(&spec.fields)),
            ],
        ),
    ));
    let headers = || ident("__envelopeHeaders");
    guarded.push(if_(
        not_expr(member(headers(), "ok")),
        refused(member(headers(), "error")),
    ));
    let ty = TypeRef::Named(bynk_syntax::ast::Ident {
        name: spec.type_name.clone(),
        span: route.handler.span,
    });
    guarded.push(const_(
        "__r_envelope",
        deserialise_call(&ty, &member(headers(), "value"), "headers", ru),
    ));
    let decoded = || ident("__r_envelope");
    guarded.push(if_(
        strict_eq(member(decoded(), "tag"), str_lit("Err")),
        refused(member(decoded(), "error")),
    ));
    guarded.push(const_("__envelope", member(decoded(), "value")));
}

/// `__admits(() => handlers.__admit_<Actor>(__envelope))`: a discriminator that throws takes
/// nothing, so the delivery falls to the next handler and in the end to the catch-all.
fn admits(actor: &str) -> TsExpr {
    let function = crate::emitter::ts_ident(&bynk_check::actors::admission_fn_name(actor));
    call(
        ident("__admits"),
        vec![TsExpr::Arrow {
            params: Vec::new(),
            is_async: false,
            generics: Vec::new(),
            return_type: None,
            body: Box::new(TsArrowBody::Expr(Box::new(call(
                member(ident("handlers"), function),
                vec![ident("__envelope")],
            )))),
        }],
    )
}

/// One handler of the route, once it is the one chosen: its own cap, media type, parameters and
/// body, then the call and its response.
fn push_arm(
    route: &HttpRoute,
    read_cap: i64,
    (cors_const, security_const): (Option<&str>, Option<&str>),
    ru: &RuntimeUse,
    consumed_types: &HashSet<String>,
    out: &mut Vec<TsStmt>,
) {
    let sites: Sites = (cors_const, security_const, route.rejection());
    let body_param = route.handler.params.iter().find(|p| p.name.name == "body");
    let has_body = body_param.is_some();
    if let Some(cap) = route.max_body.filter(|cap| has_body && *cap < read_cap) {
        out.push(if_(
            binary(
                TsBinaryOp::GreaterThan,
                member(ident("__bytes"), "length"),
                num_lit(cap.to_string()),
            ),
            block(vec![return_(Some(payload_too_large(cap, sites)))]),
        ));
    }
    out.extend(raw_json_media_guard(route, has_body, sites));
    out.extend(form_media_guards(route, has_body, sites));
    let args = push_params(route, sites, ru, consumed_types, out);
    if let Some(body_param) = body_param {
        push_body_source(route, sites, out);
        push_body_value(route, body_param, sites, ru, out);
    }
    let bound = route.envelope.as_ref().is_some_and(|e| e.bound);
    let surface_args = bound
        .then(|| ident("__envelope"))
        .into_iter()
        .chain(args)
        .collect();
    push_handler_invocation(
        route,
        route.method_key(),
        surface_args,
        |cap| payload_too_large(cap, sites),
        out,
    );
    out.extend(final_return(
        route,
        response_of(route, (cors_const, security_const), ru),
    ));
}

/// What `push_body_value` reads, from the bytes the signature covers: the text of a form, the
/// parsed JSON of a typed body, and nothing more for a raw or multipart one.
fn push_body_source(route: &HttpRoute, sites: Sites, out: &mut Vec<TsStmt>) {
    if route.raw.is_some() || route.multipart.is_some() {
        return;
    }
    out.push(const_(
        "__raw",
        method_call(
            new(ident("globalThis.TextDecoder"), vec![]),
            "decode",
            vec![ident("__bytes")],
        ),
    ));
    if route.form_fields.is_some() {
        return;
    }
    out.push(let_typed("__body_json", TsType::named("__JsonValue")));
    out.push(try_catch_stmt(
        vec![TsStmt::assign(
            ident("__body_json"),
            as_expr(
                method_call(ident("globalThis.JSON"), "parse", vec![ident("__raw")]),
                TsType::named("__JsonValue"),
            ),
            None,
        )],
        None,
        vec![return_(Some(malformed_body(sites)))],
    ));
}
