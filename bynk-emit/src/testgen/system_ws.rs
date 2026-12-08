//! The WebSocket drivers of a `system` suite's target (#3901).
//!
//! A `system` case drives a `from websocket` service by address (`svc.open(tc, …)`, `svc.message(tc, frame)`,
//! `svc.close(tc)`) through a real upgrade against the participant Worker, so the handshake, the Worker-side
//! authentication, the routing to the Durable Object, the attachment and the frame decoding are all exercised.
//! The client half is the test-runtime fragment `ws_client.ts` (`__bynkWsOpen` and its two siblings); this
//! module emits, per service, the thin drivers that name what is specific to it: the route's parameters, the
//! credential the service's actor reads, and the codecs of its `in` and `out` frames.
//!
//! The credential is presented as the platform expects it, so a case and the client generated for the service
//! (`bynk client`, #3906) cannot disagree: a `Bearer` token as `["bynk.bearer", token]` and an `Oidc` token,
//! minted by the test issuer (#3052), as `["bynk.oidc", token]` in `Sec-WebSocket-Protocol`; a `SignedCookie`
//! session as the `Cookie` of the upgrade (#3430), with the `Origin` a browser sends and the service's `cors`
//! lists (#3904).

use super::*;
use crate::emitter::ctx::SystemWsService;
use crate::emitter::emit::test_scaffold_ns as test_ns;
use bynk_ts::{TsExpr, TsParam, TsStmt, TsType};

/// The drivers of one WebSocket service, and what the test module must hold for them.
pub(super) struct WsDrivers {
    pub(super) code: Vec<TsStmt>,
    pub(super) service: SystemWsService,
    /// The secrets its actors sign with (to be set in the test process).
    pub(super) secrets: Vec<String>,
    /// Whether the secret is a `SignedCookie` session key, which the test process holds a real key for.
    pub(super) session_key: bool,
    /// Whether the drivers mint tokens with the test issuer (`Oidc`), which the module must carry.
    pub(super) oidc: bool,
    /// Whether the actor is a refinement, whose claims the case's address passes (#2019).
    pub(super) refined: bool,
    /// For an actor sum, its primary member: the actor an address with no principal acts as (#2155).
    pub(super) primary: Option<String>,
}

fn is_plain_bytes(t: &bynk_syntax::ast::TypeRef) -> bool {
    matches!(
        t,
        bynk_syntax::ast::TypeRef::Base(bynk_syntax::ast::BaseType::Bytes, _)
    )
}

/// `__sysdrive_ws_<what>_<service>`.
fn driver_name(what: &str, service: &str) -> String {
    ["__sysdrive_ws_", what, "_", service].concat()
}

/// What every `open` driver of one service shares: its parameters, the route values, the `out` frame's
/// decoder, and the Worker the upgrade goes to.
struct OpenShape<'a> {
    sname: &'a str,
    /// `tc` and the route's parameters: what every driver of the service starts with.
    lead: Vec<TsParam>,
    route: TsExpr,
    decode: TsExpr,
    binding: String,
}

/// A driver's `__sub: string`, the identity the case acts as.
fn sub_param() -> TsParam {
    TsParam::new("__sub", Some(TsType::named("string")))
}

/// A trailing driver parameter of type `string` (`__as`, `__bad`, `__arm`).
fn string_param(name: &str) -> TsParam {
    TsParam::new(name, Some(TsType::named("string")))
}

/// `__claims: Record<string, unknown>`: the claims the acting refinement actor presents (#2019).
fn claims_param() -> TsParam {
    TsParam::new(
        "__claims",
        Some(TsType::named_with_args(
            "globalThis.Record",
            vec![TsType::named("string"), TsType::named("unknown")],
        )),
    )
}

impl OpenShape<'_> {
    /// The upgrade, handed to `__bynkWsOpen`: `<binding>.fetch(request)` is the Worker's own `fetch`. `protocols`
    /// is the `Sec-WebSocket-Protocol` offer, and `extra` further upgrade fields (`headers`, `alternates`).
    fn open_call(&self, protocols: TsExpr, extra: Vec<(&str, TsExpr)>) -> TsStmt {
        let mut upgrade = vec![
            ("service".to_string(), str_lit(self.sname.to_string())),
            ("params".to_string(), self.route.clone()),
            ("protocols".to_string(), protocols),
        ];
        upgrade.extend(extra.into_iter().map(|(k, v)| (k.to_string(), v)));
        ret(call(
            ident("__bynkWsOpen"),
            vec![
                ident("tc"),
                TsExpr::Arrow {
                    params: vec![TsParam::new("__req", None)],
                    is_async: false,
                    generics: Vec::new(),
                    return_type: None,
                    body: Box::new(bynk_ts::TsArrowBody::Expr(Box::new(method_call(
                        member(member(ident("__h"), "env"), self.binding.clone()),
                        "fetch",
                        vec![ident("__req")],
                    )))),
                },
                TsExpr::object(upgrade),
                self.decode.clone(),
            ],
        ))
    }

    /// `__sysdrive_ws_<what>_<S>(tc, ...route, __sub)`: the driver that runs `tail` after the harness.
    fn driver(&self, what: &str, tail: Vec<TsStmt>) -> TsStmt {
        self.driver_with(what, vec![sub_param()], tail)
    }

    /// The same driver with `trailing` parameters after the route's: the case's own `__sub` and whatever else the
    /// lowering of its address passes (the claims a refinement presents, the member of an actor sum).
    fn driver_with(&self, what: &str, trailing: Vec<TsParam>, tail: Vec<TsStmt>) -> TsStmt {
        let mut body = vec![harness_const()];
        body.extend(tail);
        let params = self.lead.iter().cloned().chain(trailing).collect();
        async_driver(driver_name(what, self.sname), params, body)
    }

    /// The driver that offers no credential: `by Nobody`, or a public service.
    fn anonymous(&self, what: &str, extra: Vec<(&str, TsExpr)>) -> TsStmt {
        self.driver(what, vec![self.open_call(ident("undefined"), extra)])
    }
}

/// `` `<marker>, ${<token>}` ``: the `Sec-WebSocket-Protocol` offer of a token.
fn protocol_pair(marker: &str, token: TsExpr) -> TsExpr {
    TsExpr::template_lit(vec![[marker, ", "].concat(), String::new()], vec![token])
}

/// The drivers one credential kind adds to a service, and what the test module must hold for them.
#[derive(Default)]
struct Credential {
    code: Vec<TsStmt>,
    variants: Vec<&'static str>,
    secrets: Vec<String>,
    session_key: bool,
    oidc: bool,
    /// The actor is a refinement: the case's address passes the claims it presents (`__claims`).
    refined: bool,
    /// The actor is a sum: the case's address passes the member it acts as (`__as`), and names the member of a bad
    /// credential (`by Forged(Member)`).
    primary: Option<String>,
}

/// A `Bearer` actor: an HS256 token as the `bynk.bearer` subprotocol (#3900). A refinement of one (#5189,
/// decision C) signs the claims its predicate checks, which the case's address passes as `__claims` (the actor's
/// witness, #2019), exactly as the HTTP driver does.
fn bearer_credential(
    shape: &OpenShape,
    seam: &bynk_check::actors::BearerSeam,
    secret_read_of: &dyn Fn(&str) -> TsExpr,
) -> Credential {
    let refined = seam.admission.is_some();
    let secret_read = secret_read_of(&seam.secret);
    let mint = system_request::BearerMint::of(seam.claims.clone(), secret_read_of);
    let mut claim_entries = Vec::new();
    if refined {
        claim_entries.push(bynk_ts::TsObjectEntry::Spread(ident("__claims")));
    }
    claim_entries.extend([
        bynk_ts::TsObjectEntry::prop("sub", ident("__sub")),
        bynk_ts::TsObjectEntry::prop(
            "exp",
            binary(bynk_ts::TsBinaryOp::Add, now_secs(), num_lit("3600")),
        ),
    ]);
    claim_entries.extend(system_request::bearer_claim_entries(&mint));
    let token = |claims: TsExpr, secret: TsExpr| {
        const_(
            "__token",
            await_expr(call(ident("__bynkSignHs256"), vec![claims, secret])),
        )
    };
    let offer = || shape.open_call(protocol_pair("bynk.bearer", ident("__token")), Vec::new());
    let mut out = Credential {
        secrets: vec![seam.secret.clone()],
        refined,
        ..Credential::default()
    };
    let mut trailing = vec![sub_param()];
    trailing.extend(refined.then(claims_param));
    out.code.push(shape.driver_with(
        "open",
        trailing,
        vec![
            token(TsExpr::object_entries(claim_entries), secret_read.clone()),
            offer(),
        ],
    ));
    // `by Nobody`: no `Sec-WebSocket-Protocol` at all, so the Worker answers `401`.
    out.code.push(shape.anonymous("noauth", Vec::new()));
    out.variants.push("noauth");
    for (name, secret, sign) in system_request::bearer_variants(&secret_read, &seam.claims, true) {
        let claims = system_request::bearer_variant_claims(
            name,
            binary(sign, now_secs(), num_lit("3600")),
            &mint,
        );
        out.code
            .push(shape.driver(name, vec![token(claims, secret), offer()]));
        out.variants.push(name);
    }
    out
}

/// An `Oidc` actor (#5189): a token minted by the test issuer (#3052), offered as `["bynk.oidc", token]`, which is
/// what the generated client (#3906, `http_client_ws.ts`) offers and the Worker's `oidc_stmts` reads. A refinement
/// of one mints the claims its predicate checks into the token, which the case's address passes as `__claims`.
fn oidc_credential(
    shape: &OpenShape,
    seam: &bynk_check::actors::OidcSeam,
    secret_read_of: &dyn Fn(&str) -> TsExpr,
) -> Credential {
    let trust = system_request::oidc_trust(seam, secret_read_of);
    // The token of `kind`, for `sub`: a valid `sub` unless the kind is the one under test.
    let refined = seam.admission.is_some();
    let mint = |kind: &str, sub: TsExpr, claims: TsExpr| {
        system_request::oidc_token_value(
            trust.clone(),
            system_request::object_of(vec![
                ("sub", sub),
                ("claims", claims),
                ("kind", str_lit(kind.to_string())),
            ]),
        )
    };
    let mut out = Credential {
        oidc: true,
        refined,
        ..Credential::default()
    };
    let (claims, trailing) = if refined {
        (ident("__claims"), vec![sub_param(), claims_param()])
    } else {
        (TsExpr::object(Vec::new()), vec![sub_param()])
    };
    out.code.push(shape.driver_with(
        "open",
        trailing,
        vec![
            const_("__token", mint("valid", ident("__sub"), claims)),
            shape.open_call(protocol_pair("bynk.oidc", ident("__token")), Vec::new()),
        ],
    ));
    out.code.push(shape.anonymous("noauth", Vec::new()));
    out.variants.push("noauth");
    // The bad credentials, each presenting the tokens the HTTP driver does: `by WrongAlgorithm` and `by NoSubject`
    // present two, and are refused only when the Worker refuses both.
    for (name, kinds) in [
        ("forged", &["forged"][..]),
        ("expired", &["expired"]),
        ("wrongissuer", &["wrongissuer"]),
        ("wrongaudience", &["wrongaudience"]),
        ("wrongalgorithm", &["algnone", "alghs256"]),
        ("nosubject", &["emptysub", "nosub"]),
    ] {
        let mut body = Vec::new();
        let mut offers = Vec::new();
        // At most two tokens: the offer, and the one `alternates` holds.
        for (kind, var) in kinds.iter().zip(["__token", "__alt"]) {
            body.push(const_(
                var,
                mint(kind, str_lit("bynk-test"), TsExpr::object(Vec::new())),
            ));
            offers.push(protocol_pair("bynk.oidc", ident(var)));
        }
        let first = offers.remove(0);
        let extra = if offers.is_empty() {
            Vec::new()
        } else {
            vec![("alternates", TsExpr::array(offers))]
        };
        body.push(shape.open_call(first, extra));
        out.code.push(shape.driver(name, body));
        out.variants.push(name);
    }
    out
}

/// A `SignedCookie` actor (#5189): the session cookie the HTTP driver mints (#3386, #3938), as the `Cookie` of the
/// upgrade, and the `Origin` a browser sends from a listed page. A WebSocket is not bound by the same-origin policy,
/// so the Worker refuses an upgrade whose `Origin` is not one of the service's `cors` origins before it reads the
/// cookie (#3904); the case therefore presents the first listed one.
fn cookie_credential(
    shape: &OpenShape,
    seam: &bynk_check::actors::SignedCookieSeam,
    (ns, origins): (&str, &[String]),
    secret_read_of: &dyn Fn(&str) -> TsExpr,
) -> Credential {
    use super::session_driver::SessionDriver;
    let session = SessionDriver::of(
        seam,
        ns,
        TsExpr::object(vec![("secret".to_string(), secret_read_of(&seam.secret))]),
    );
    let origin = || {
        origins
            .first()
            .map(|o| ("origin".to_string(), str_lit(o.clone())))
    };
    // `headers: [["cookie", <pair>], ["origin", <origin>]]`; the pair is `name=value`.
    let headers = |cookie: Option<TsExpr>| {
        let entries: Vec<TsExpr> = cookie
            .map(|c| ("cookie".to_string(), c))
            .into_iter()
            .chain(origin())
            .map(|(name, value)| TsExpr::array(vec![str_lit(name), value]))
            .collect();
        ("headers", TsExpr::array(entries))
    };
    let mut out = Credential {
        secrets: vec![seam.secret.clone()],
        session_key: true,
        ..Credential::default()
    };
    out.code.push(shape.driver(
        "open",
        vec![shape.open_call(
            ident("undefined"),
            vec![headers(Some(
                session.principal_pair(ident("__sub"), now_secs()),
            ))],
        )],
    ));
    // `by Nobody`: no cookie, from a listed origin, so the Worker answers `401`.
    out.code
        .push(shape.anonymous("noauth", vec![headers(None)]));
    out.variants.push("noauth");
    for name in ["forged", "expired", "revoked"] {
        let Some(bad) = session.bad_cookie(name) else {
            continue;
        };
        let mut body = vec![const_("__cookie", bad.cookie)];
        body.extend(bad.after);
        body.push(shape.open_call(ident("undefined"), vec![headers(Some(ident("__cookie")))]));
        out.code.push(shape.driver(name, body));
        out.variants.push(name);
    }
    out
}

/// An actor sum (#5189, decision B): the `open` driver takes the member the case acts as (`__as`, as the HTTP driver's
/// sum drivers do, #2155) and offers that member's credential, so `by Staff("ann")` presents the `Bearer` member's
/// token and `by Visitor` offers none. A sum's peers differ in scheme, and a WebSocket admits only `Bearer` and
/// anonymous ones (`ws_client_credential`), so a WebSocket sum is one `Bearer` member and the anonymous ones: the
/// only credential there is. A sum with no `Bearer` member offers nothing, and one with any other member is no sum
/// this driver presents, `None`.
///
/// An anonymous member resolves any upgrade whose token is missing or bad, so the checker refuses `by Nobody` and a
/// bad credential on such a sum (`bynk.test.nobody_needs_secured_route`): there is no refusing driver to emit.
fn sum_credential(
    shape: &OpenShape,
    members: &[bynk_check::actors::SumMember],
    secret_read_of: &dyn Fn(&str) -> TsExpr,
) -> Option<Credential> {
    use bynk_check::actors::SumMemberSeam;
    let mut bearer = None;
    for m in members {
        match &m.seam {
            SumMemberSeam::None => {}
            SumMemberSeam::Bearer { secret, claims, .. } if bearer.is_none() => {
                bearer = Some((
                    m.actor_name.as_str(),
                    secret.clone(),
                    system_request::BearerMint::of(claims.clone(), secret_read_of),
                ));
            }
            SumMemberSeam::Bearer { .. }
            | SumMemberSeam::Signature(_)
            | SumMemberSeam::Oidc(_)
            | SumMemberSeam::SignedCookie(_)
            | SumMemberSeam::ApiKey(_) => return None,
        }
    }
    let (name, secret, mint) = bearer?;
    let mut entries = vec![
        bynk_ts::TsObjectEntry::prop("sub", ident("__sub")),
        bynk_ts::TsObjectEntry::prop(
            "exp",
            binary(bynk_ts::TsBinaryOp::Add, now_secs(), num_lit("3600")),
        ),
    ];
    entries.extend(system_request::bearer_claim_entries(&mint));
    let token = await_expr(call(
        ident("__bynkSignHs256"),
        vec![TsExpr::object_entries(entries), secret_read_of(&secret)],
    ));
    // `__as === "<member>" ? "bynk.bearer, <token>" : undefined`: the member's own offer, or none.
    let protocols = crate::ts_build::cond_expr(
        crate::ts_build::strict_eq(ident("__as"), str_lit(name.to_string())),
        protocol_pair("bynk.bearer", token),
        ident("undefined"),
    );
    let mut out = Credential {
        secrets: vec![secret],
        ..Credential::default()
    };
    out.code.push(shape.driver_with(
        "open",
        vec![sub_param(), string_param("__as")],
        vec![
            const_("__protocols", protocols),
            shape.open_call(ident("__protocols"), Vec::new()),
        ],
    ));
    Some(out)
}

/// The `open` driver of an actor no `system` driver presents: it fails the case saying so, never sending an upgrade
/// the Worker would refuse for the wrong reason. The checker admits only the actors above on a WebSocket `on open`, so
/// this is a guard against one it comes to admit that this driver does not know.
fn unsupported_credential(shape: &OpenShape) -> Credential {
    let message = [
        "`",
        shape.sname,
        ".open` at `system`: this service's actor is not one a `system` case can present; drive it at `unit` or `integration`",
    ]
    .concat();
    let fail = TsStmt::throw_stmt(
        TsExpr::New {
            callee: Box::new(ident("globalThis.Error")),
            args: vec![str_lit(message)],
        },
        None,
    );
    Credential {
        code: vec![async_driver(
            driver_name("open", shape.sname),
            shape.lead.iter().cloned().chain([sub_param()]).collect(),
            vec![fail],
        )],
        ..Credential::default()
    }
}

/// The credential `open`'s actor is presented with: an actor sum's members (#5189, B), a lone `Bearer`, `Oidc` or
/// `SignedCookie` actor, a refinement of the first two with the claims its predicate needs (C), nothing for a public
/// service, and, for an actor no `system` driver can present, the driver that fails the case saying so.
fn credential_for(
    shape: &OpenShape,
    (open, decl): (&bynk_syntax::ast::Handler, &bynk_syntax::ast::ServiceDecl),
    (table, ns): (&UnitTable, &str),
    secret_read_of: &dyn Fn(&str) -> TsExpr,
) -> Credential {
    use bynk_check::actors::{WsClientCredential, ws_client_credential};
    let public = || Credential {
        code: vec![shape.anonymous("open", Vec::new())],
        ..Credential::default()
    };
    let anonymous = matches!(
        ws_client_credential(open, &table.actors),
        WsClientCredential::None
    );
    if let Some(by) = open.by_clause.as_ref().filter(|by| by.is_sum()) {
        let members = bynk_check::actors::sum_members_for(open, &table.actors).unwrap_or_default();
        return match sum_credential(shape, &members, secret_read_of) {
            Some(sum) => Credential {
                primary: Some(by.primary().name.clone()),
                ..sum
            },
            None if anonymous => public(),
            None => unsupported_credential(shape),
        };
    }
    if let Some(seam) = bynk_check::actors::bearer_seam_for(open, &table.actors) {
        bearer_credential(shape, &seam, secret_read_of)
    } else if let Some(seam) = bynk_check::actors::oidc_seam_for(open, &table.actors) {
        oidc_credential(shape, &seam, secret_read_of)
    } else if let Some(seam) = bynk_check::actors::signed_cookie_seam_for(open, &table.actors) {
        let origins = crate::emitter::workers::csrf_origins(decl);
        cookie_credential(shape, &seam, (ns, &origins), secret_read_of)
    } else if anonymous {
        // A public service: the upgrade offers no credential.
        public()
    } else {
        unsupported_credential(shape)
    }
}

/// The drivers of the `from websocket` service `sname`, or `None` when it has no `on open` handler.
///
/// - `__sysdrive_ws_open_<S>(tc, ...route, sub)` performs the upgrade with a valid credential.
/// - `__sysdrive_ws_<variant>_<S>(tc, ...route, sub)` performs it with the bad one `variant` names; `noauth`
///   offers none.
/// - `__sysdrive_ws_message_<S>(tc, frame)` (only when the service has `on message`, #5116) and
///   `__sysdrive_ws_close_<S>(tc, info)` write on the open connection.
///
/// An actor this driver cannot present gets an `open` driver that fails the case with a message saying so, never an
/// upgrade the Worker would refuse for the wrong reason.
pub(super) fn ws_service_drivers(
    sname: &str,
    decl: &bynk_syntax::ast::ServiceDecl,
    target: &str,
    table: &UnitTable,
    runtime_use: &crate::emitter::RuntimeUse,
    secret_read_of: &dyn Fn(&str) -> TsExpr,
) -> Option<WsDrivers> {
    use bynk_model::{IrHandlerKind, lower_handler_kind_ir};
    let bynk_syntax::ast::ServiceProtocol::WebSocket { in_type, out_type } = &decl.protocol else {
        return None;
    };
    let open = decl
        .handlers
        .iter()
        .find(|h| matches!(lower_handler_kind_ir(&h.kind), IrHandlerKind::Open))?;
    let ns = test_ns(target);
    let type_ns = ns_qualifier(&ns);
    let mut code: Vec<TsStmt> = Vec::new();

    let lead: Vec<TsParam> = std::iter::once(TsParam::new("tc", Some(any_type())))
        .chain(open.params.iter().map(|p| {
            TsParam::new(
                crate::emitter::ts_ident(&p.name.name),
                Some(driver_param_type(&p.type_ref)),
            )
        }))
        .collect();
    // `[["roomId", roomId], …]`: the route values by the parameter names the Worker reads from the query.
    let route = TsExpr::array(
        open.params
            .iter()
            .map(|p| {
                TsExpr::array(vec![
                    str_lit(p.name.name.clone()),
                    ident(crate::emitter::ts_ident(&p.name.name)),
                ])
            })
            .collect(),
    );
    let decode: TsExpr = if is_plain_bytes(out_type) {
        TsExpr::Arrow {
            params: vec![TsParam::new("w", Some(TsType::named("unknown")))],
            is_async: false,
            generics: Vec::new(),
            return_type: None,
            body: Box::new(bynk_ts::TsArrowBody::Expr(Box::new(TsExpr::Paren(
                Box::new(TsExpr::object(vec![
                    ("tag".to_string(), str_lit("Ok")),
                    (
                        "value".to_string(),
                        TsExpr::As {
                            expr: Box::new(ident("w")),
                            ty: TsType::named("never"),
                        },
                    ),
                ])),
            )))),
        }
    } else {
        crate::emitter::serialisation::deserialise_ref_via(out_type, &type_ns, runtime_use)
    };
    let shape = OpenShape {
        sname,
        lead,
        route,
        decode,
        binding: crate::emitter::bindings::service_binding(target).name,
    };

    let credential = credential_for(&shape, (open, decl), (table, &ns), secret_read_of);
    code.extend(credential.code);
    let service = SystemWsService {
        variants: credential.variants,
    };
    let primary = credential.primary;
    let (secrets, session_key, oidc, refined) = (
        credential.secrets,
        credential.session_key,
        credential.oidc,
        credential.refined,
    );

    // #5116: `on message` is the one optional lifecycle handler (`on open` is what makes the service
    // driven at all, and the checker requires an `on close` beside the `connection` it hands over). The
    // `in` frame's codec is a boundary type only through that handler's parameter, so a service without
    // one has no encoder to call, and no handler for a `message` address to reach.
    let has_message = decl
        .handlers
        .iter()
        .any(|h| matches!(lower_handler_kind_ir(&h.kind), IrHandlerKind::Message));
    if has_message {
        let frame_in = if is_plain_bytes(in_type) {
            ident("frame")
        } else {
            crate::emitter::serialisation::serialise_expr_via(
                in_type,
                &TsExpr::Ident("frame".to_string()),
                &type_ns,
                runtime_use,
            )
        };
        code.push(async_driver(
            driver_name("message", sname),
            vec![
                TsParam::new("tc", Some(any_type())),
                TsParam::new("frame", Some(any_type())),
            ],
            vec![ret(call(
                ident("__bynkWsMessage"),
                vec![ident("tc"), str_lit(sname.to_string()), frame_in],
            ))],
        ));
    }
    code.push(async_driver(
        driver_name("close", sname),
        vec![
            TsParam::new("tc", Some(any_type())),
            TsParam::new("info", Some(any_type())),
        ],
        vec![ret(call(
            ident("__bynkWsClose"),
            vec![ident("tc"), str_lit(sname.to_string()), ident("info")],
        ))],
    ));
    Some(WsDrivers {
        code,
        service,
        secrets,
        session_key,
        oidc,
        refined,
        primary,
    })
}

/// The drivers of every WebSocket service of the target, appended to `routes`, and the secrets their actors
/// sign with added to `secrets` (and to `session_secrets`, for a `SignedCookie` session key); `oidc` is set
/// when a driver mints tokens with the test issuer. The services driven are returned, for the lowering of a
/// case's address.
pub(super) fn emit_ws_drivers(
    (target, table): (&str, &UnitTable),
    runtime_use: &crate::emitter::RuntimeUse,
    secret_read_of: &dyn Fn(&str) -> TsExpr,
    (secrets, session_secrets, routes): (
        &mut std::collections::BTreeSet<String>,
        &mut std::collections::BTreeSet<String>,
        &mut Vec<TsStmt>,
    ),
    (oidc, claims): (&mut bool, &mut crate::emitter::ctx::SystemHttpClaims),
) -> HashMap<String, SystemWsService> {
    let mut driven = HashMap::new();
    let mut names: Vec<&String> = table.services.keys().collect();
    names.sort();
    for sname in names {
        let Some(drivers) = ws_service_drivers(
            sname,
            &table.services[sname],
            target,
            table,
            runtime_use,
            secret_read_of,
        ) else {
            continue;
        };
        if drivers.session_key {
            session_secrets.extend(drivers.secrets.iter().cloned());
        }
        secrets.extend(drivers.secrets);
        *oidc |= drivers.oidc;
        // #2019, #2155: the claims a refinement presents and the member a sum acts as are passed by the case's
        // address, which finds the service in the same tables the HTTP routes are in.
        let route = SystemWsService::route(sname);
        if drivers.refined {
            claims.routes.insert(route.clone());
            if drivers.oidc {
                claims.oidc_routes.insert(route.clone());
            }
        }
        if let Some(primary) = drivers.primary {
            claims.sum_routes.insert(route, primary);
        }
        routes.extend(drivers.code);
        driven.insert(sname.clone(), drivers.service);
    }
    driven
}

/// The client half of a WebSocket address (`ws_client.ts`), for a target with a service to drive.
pub(super) fn ws_client_splice(driven: &HashMap<String, SystemWsService>) -> Option<TsStmt> {
    if driven.is_empty() {
        return None;
    }
    let mut client = TestRuntimeModule::WsClient.splice();
    client.no_blank_before = true;
    Some(client)
}
