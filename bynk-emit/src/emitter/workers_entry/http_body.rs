//! The body of an HTTP route, as the router reads it: the cap, the signature over the bytes, and
//! the value the handler takes. Shared by an ordinary route's dispatch (`http`) and an envelope
//! route's (`envelope_route`).

use super::field_specs::field_specs_exprs;
use super::http::{HttpRoute, Sites, challenged, stamp_rejection};
use super::respond::{json_error_kind, json_response, null_response, try_catch_stmt};
use super::wire::deserialise_call;
use crate::emitter::RuntimeUse;
use crate::ts_build::{
    and_expr, as_expr, await_expr, binary, block, call, cond_expr, const_, ident, if_, index,
    let_typed, member, method_call, null_lit, num_lit, return_, str_lit, strict_eq, strict_neq,
};
use bynk_syntax::ast::TypeRef;
use bynk_ts::{TsExpr, TsStmt, TsType, TsTypeMember};

/// The `413` a body over the route's cap is answered.
pub(super) fn payload_too_large(cap: i64, (cors_const, security_const, rejected): Sites) -> TsExpr {
    stamp_rejection(
        json_response(
            json_error_kind(
                "PayloadTooLarge",
                vec![(
                    "details".to_string(),
                    str_lit(format!(
                        "request body exceeds {cap} bytes; `@limit(maxBody: …)` raises it"
                    )),
                )],
            ),
            413,
        ),
        cors_const,
        security_const,
        rejected,
    )
}

/// The `400` a body that cannot be read, or is not JSON, is answered.
pub(super) fn malformed_body((cors_const, security_const, rejected): Sites) -> TsExpr {
    stamp_rejection(
        json_response(
            json_error_kind(
                "MalformedJson",
                vec![("details".to_string(), str_lit("Invalid request body"))],
            ),
            400,
        ),
        cors_const,
        security_const,
        rejected,
    )
}

/// Refuse a body whose declared `Content-Length` is over `cap`, before it is read.
pub(super) fn push_content_length_guard(cap: i64, sites: Sites, guarded: &mut Vec<TsStmt>) {
    guarded.push(const_(
        "__contentLength",
        method_call(
            member(ident("request"), "headers"),
            "get",
            vec![str_lit("content-length")],
        ),
    ));
    guarded.push(if_(
        and_expr(
            strict_neq(ident("__contentLength"), null_lit()),
            binary(
                bynk_ts::TsBinaryOp::GreaterThan,
                call(ident("globalThis.Number"), vec![ident("__contentLength")]),
                num_lit(cap.to_string()),
            ),
        ),
        block(vec![return_(Some(payload_too_large(cap, sites)))]),
    ));
}

/// Read the body into `__bytes` through the counting reader, which cuts it off at `cap`.
pub(super) fn push_counted_read(cap: i64, sites: Sites, guarded: &mut Vec<TsStmt>) {
    guarded.push(let_typed(
        "__bytes",
        TsType::named("globalThis.Uint8Array | undefined"),
    ));
    guarded.push(try_catch_stmt(
        vec![TsStmt::assign(
            ident("__bytes"),
            await_expr(call(
                ident("__readBodyCapped"),
                vec![ident("request"), num_lit(cap.to_string())],
            )),
            None,
        )],
        None,
        vec![return_(Some(malformed_body(sites)))],
    ));
    guarded.push(if_(
        strict_eq(ident("__bytes"), ident("undefined")),
        block(vec![return_(Some(payload_too_large(cap, sites)))]),
    ));
}

/// Verify a `Signature` route's HMAC over `signed`, fail-closed: any refusal is the route's `401`.
pub(super) fn push_signature_check(
    route: &HttpRoute,
    seam: &bynk_check::actors::SignatureSeam,
    signed: TsExpr,
    (cors_const, security_const, rejected): Sites,
    guarded: &mut Vec<TsStmt>,
) {
    let unauthorized_401 = || {
        stamp_rejection(
            challenged(route, null_response(401)),
            cors_const,
            security_const,
            rejected,
        )
    };
    guarded.push(const_("__secret", {
        let explicit = index(
            as_expr(
                as_expr(ident("env"), TsType::named("unknown")),
                TsType::named_with_args(
                    "globalThis.Record",
                    vec![TsType::named("string"), TsType::named("unknown")],
                ),
            ),
            str_lit(seam.secret.clone()),
        );
        let global_probe = TsExpr::OptionalIndex {
            object: Box::new(TsExpr::OptionalMember {
                object: Box::new(member(
                    as_expr(
                        ident("globalThis"),
                        TsType::Object(vec![TsTypeMember::optional_prop(
                            "process",
                            TsType::Object(vec![TsTypeMember::optional_prop(
                                "env",
                                TsType::named_with_args(
                                    "globalThis.Record",
                                    vec![TsType::named("string"), TsType::named("unknown")],
                                ),
                            )]),
                        )]),
                    ),
                    "process",
                )),
                property: "env".to_string(),
            }),
            index: Box::new(str_lit(seam.secret.clone())),
        };
        binary(
            bynk_ts::TsBinaryOp::NullishCoalescing,
            explicit,
            global_probe,
        )
    }));
    guarded.push(if_(
        strict_neq(
            TsExpr::Unary {
                op: bynk_ts::TsUnaryOp::Typeof,
                expr: Box::new(ident("__secret")),
            },
            str_lit("string"),
        ),
        return_(Some(unauthorized_401())),
    ));
    // Timestamp (when bound): must be present; passed to the verifier.
    let ts_expr: TsExpr = match &seam.timestamp_header {
        Some(th) => {
            guarded.push(const_(
                "__ts",
                method_call(
                    member(ident("request"), "headers"),
                    "get",
                    vec![str_lit(th.clone())],
                ),
            ));
            guarded.push(if_(
                strict_eq(ident("__ts"), null_lit()),
                return_(Some(unauthorized_401())),
            ));
            ident("__ts")
        }
        None => null_lit(),
    };
    let tol_expr = match seam.tolerance_secs {
        Some(n) => num_lit(n.to_string()),
        None => null_lit(),
    };
    guarded.push(const_(
        "__ok",
        await_expr(call(
            ident("__verifySignatureHmacSha256"),
            vec![
                signed.clone(),
                ident("__secret"),
                method_call(
                    member(ident("request"), "headers"),
                    "get",
                    vec![str_lit(seam.header.clone())],
                ),
                ts_expr,
                tol_expr,
            ],
        )),
    ));
    guarded.push(if_(
        TsExpr::Unary {
            op: bynk_ts::TsUnaryOp::Not,
            expr: Box::new(ident("__ok")),
        },
        return_(Some(unauthorized_401())),
    ));
}

/// Bind `body` to the value the handler takes, from what the route read: `__bytes` (a raw or
/// multipart body), `__raw` (a form's text) or `__body_json`.
pub(super) fn push_body_value(
    route: &HttpRoute,
    body_param: &bynk_syntax::ast::Param,
    (cors_const, security_const, rejected): Sites,
    ru: &RuntimeUse,
    guarded: &mut Vec<TsStmt>,
) {
    let form = route.form_fields.as_ref();
    let multipart = route.multipart.as_ref();
    if streamed_body(route) {
        guarded.push(streamed_body_binding(route));
    } else if route.raw.is_some() {
        // The octets, untouched: no JSON, no base64.
        guarded.push(const_("body", ident("__bytes")));
    } else {
        // #3276: a form body is read into the JSON object the record's codec
        // takes, naming `body.<field>` in its rejections.
        let (source, root) = if let Some(mp) = multipart {
            let spec: Vec<TsExpr> = field_specs_exprs(&mp.fields);
            let limits = TsExpr::object(vec![
                (
                    "maxFile".to_string(),
                    match mp.max_file {
                        Some(n) => num_lit(n.to_string()),
                        None => null_lit(),
                    },
                ),
                ("maxParts".to_string(), num_lit(mp.max_parts.to_string())),
            ]);
            guarded.push(const_(
                "__f",
                await_expr(call(
                    ident("__multipartObject"),
                    vec![
                        ident("__bytes"),
                        binary(
                            bynk_ts::TsBinaryOp::NullishCoalescing,
                            method_call(
                                member(ident("request"), "headers"),
                                "get",
                                vec![str_lit("content-type")],
                            ),
                            str_lit(""),
                        ),
                        TsExpr::array(spec),
                        limits,
                    ],
                )),
            ));
            // A `413` (too many parts, a file over its cap) or a `400` (not a
            // multipart body, or a part that is not its field's shape).
            let reject = |status: i64| {
                stamp_rejection(
                    json_response(member(ident("__f"), "error"), status),
                    cors_const,
                    security_const,
                    rejected,
                )
            };
            guarded.push(if_(
                TsExpr::Unary {
                    op: bynk_ts::TsUnaryOp::Not,
                    expr: Box::new(member(ident("__f"), "ok")),
                },
                block(vec![return_(Some(cond_expr(
                    strict_eq(member(ident("__f"), "status"), num_lit("413")),
                    reject(413),
                    reject(400),
                )))]),
            ));
            (member(ident("__f"), "value"), "body")
        } else if let Some(fields) = form {
            let spec: Vec<TsExpr> = field_specs_exprs(fields);
            guarded.push(const_(
                "__f",
                call(
                    ident("__formObject"),
                    vec![ident("__raw"), TsExpr::array(spec)],
                ),
            ));
            guarded.push(if_(
                TsExpr::Unary {
                    op: bynk_ts::TsUnaryOp::Not,
                    expr: Box::new(member(ident("__f"), "ok")),
                },
                return_(Some(stamp_rejection(
                    json_response(member(ident("__f"), "error"), 400),
                    cors_const,
                    security_const,
                    rejected,
                ))),
            ));
            (member(ident("__f"), "value"), "body")
        } else {
            (ident("__body_json"), "$")
        };
        let dser = deserialise_call(&body_param.type_ref, &source, root, ru);
        guarded.push(const_("__r_body", dser));
        // The body-deser `400` reflects the offending input into its JSON body, so
        // stamping it (#659) matters most here — `nosniff` on a reflected value.
        let body_reject = stamp_rejection(
            json_response(member(ident("__r_body"), "error"), 400),
            cors_const,
            security_const,
            rejected,
        );
        guarded.push(if_(
            strict_eq(member(ident("__r_body"), "tag"), str_lit("Err")),
            return_(Some(body_reject)),
        ));
        if multipart.is_some_and(|mp| mp.has_files) {
            // The `File` values, laid over the decoded record's placeholders.
            guarded.push(const_(
                "body",
                call(
                    ident("globalThis.Object.assign"),
                    vec![
                        TsExpr::object(vec![]),
                        member(ident("__r_body"), "value"),
                        member(ident("__f"), "files"),
                    ],
                ),
            ));
        } else {
            guarded.push(const_("body", member(ident("__r_body"), "value")));
        }
    }
}

/// #3380: `const body = requestBodyStream(request, cap)`: the octets as they
/// arrive, counted against the cap as the handler pulls them. The checker
/// requires a cap on every `@raw` route.
pub(super) fn streamed_body_binding(route: &HttpRoute) -> TsStmt {
    let cap = route
        .max_body
        .expect("a streamed `@raw` route has a cap (bynk.http.raw_body_unbounded)");
    const_(
        "body",
        call(
            ident("__requestBodyStream"),
            vec![ident("request"), num_lit(cap.to_string())],
        ),
    )
}

/// #3380: whether `route`'s `body` is a streamed one: a `@raw` route whose `body`
/// is a `Stream[Bytes]`, handed to the handler as the request body arrives rather
/// than read whole first.
pub(super) fn streamed_body(route: &HttpRoute) -> bool {
    route.raw.is_some()
        && route
            .handler
            .params
            .iter()
            .any(|p| p.name.name == "body" && matches!(p.type_ref, TypeRef::Stream(..)))
}
