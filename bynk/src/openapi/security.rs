//! #3386, #3936, #3939: the security schemes of a route's actor: a `SignedCookie` actor's cookie,
//! and an actor sum's members as alternative requirements, with the refusals their seams answer.

use bynk_model::IrHttpMethod;
use serde_json::{Map, Value, json};

use super::Components;

/// The `apiKey` scheme of a `SignedCookie` actor, in the cookie the seam reads.
fn cookie_scheme(seam: &bynk_check::actors::SignedCookieSeam) -> Value {
    json!({
        "type": "apiKey",
        "in": "cookie",
        "name": seam.cookie,
        "description": format!(
            "A session cookie the `{}` actor issues and verifies. It is signed, not encrypted, and \
             expires after {} seconds.",
            seam.actor, seam.ttl_secs
        ),
    })
}

/// #3939 (track §11): the scheme of an `ApiKey` actor's key. In the default `Authorization: Bearer`
/// form, an `http` `bearer` scheme whose `bearerFormat` names the key's shape; with `header`, an
/// `apiKey` in that header.
fn api_key_scheme(seam: &bynk_check::api_key::ApiKeySeam) -> Value {
    let description = format!(
        "An API key the `{}` actor issues and verifies, of the form `{}_<id>_<secret><checksum>`.",
        seam.actor, seam.prefix
    );
    match &seam.header {
        None => json!({
            "type": "http",
            "scheme": "bearer",
            "bearerFormat": format!("{}_…", seam.prefix),
            "description": description,
        }),
        Some(header) => json!({
            "type": "apiKey",
            "in": "header",
            "name": header,
            "description": description,
        }),
    }
}

/// #3939 (slice 5): a route guarded by a single `ApiKey` actor needs that actor's key: its scheme
/// ([`api_key_scheme`], so a single route and a sum member describe the key alike), with the one
/// refusal the seam answers: `401`, whatever was wrong with the key.
pub(super) fn api_key_security(
    op: &mut Map<String, Value>,
    responses: &mut Value,
    components: &mut Components,
    seam: &bynk_check::api_key::ApiKeySeam,
) {
    components
        .security
        .entry(seam.actor.clone())
        .or_insert_with(|| api_key_scheme(seam));
    op.insert("security".into(), json!([{ (seam.actor.clone()): [] }]));
    if let Value::Object(map) = responses {
        map.entry("401".to_string()).or_insert_with(|| {
            json!({ "description": "No API key, or one that is malformed, unknown, revoked or expired." })
        });
    }
}

/// The `403` a `SignedCookie` arm answers a cross-site state-changing request with.
const CROSS_SITE_REFUSAL: &str = "A cross-site request: its `Sec-Fetch-Site` is not `same-origin` and its `Origin` is not one of the service's credentialed CORS origins.";

/// #3386: a route guarded by a `SignedCookie` actor needs that actor's cookie: an `apiKey` security
/// scheme `in: cookie`, named after the cookie, with the seam's refusals documented: `401` for a
/// missing, forged or expired cookie and, on a state-changing method, `403` for a cross-site request.
pub(super) fn signed_cookie_security(
    op: &mut Map<String, Value>,
    responses: &mut Value,
    components: &mut Components,
    seam: &bynk_check::actors::SignedCookieSeam,
    method: IrHttpMethod,
) {
    components
        .security
        .entry(seam.actor.clone())
        .or_insert_with(|| cookie_scheme(seam));
    op.insert("security".into(), json!([{ (seam.actor.clone()): [] }]));
    let mut refusals = vec![(
        "401",
        "No session cookie, or one that is forged, expired or for another actor.",
    )];
    if !matches!(method, IrHttpMethod::Get) {
        refusals.push(("403", CROSS_SITE_REFUSAL));
    }
    if let Value::Object(map) = responses {
        for (status, description) in refusals {
            map.entry(status.to_string())
                .or_insert_with(|| json!({ "description": description }));
        }
    }
}

/// #3936: a route guarded by an actor sum accepts any one of its members, so its `security` lists
/// each as an alternative (a `Visitor` member is the empty requirement `{}`: the route is open). A
/// `Bearer` or `Oidc` member is an `http` `bearer` JWT scheme, a `Signature` member an `apiKey`
/// in its header, and (#3939) an `ApiKey` member its key's scheme ([`api_key_scheme`]). The `401` is documented unless a member is open; the `403` of the cookie arm's
/// CSRF check is, on a state-changing method, when the sum has one.
pub(super) fn sum_security(
    op: &mut Map<String, Value>,
    responses: &mut Value,
    components: &mut Components,
    members: &[bynk_check::actors::SumMember],
    method: IrHttpMethod,
) {
    use bynk_check::actors::SumMemberSeam;
    let mut alternatives: Vec<Value> = Vec::new();
    let mut open = false;
    let mut has_cookie_arm = false;
    for m in members {
        let scheme = match &m.seam {
            SumMemberSeam::None => {
                open = true;
                alternatives.push(json!({}));
                continue;
            }
            SumMemberSeam::Bearer { .. } => json!({
                "type": "http",
                "scheme": "bearer",
                "bearerFormat": "JWT",
                "description": format!("An HS256 bearer token the `{}` actor verifies.", m.actor_name),
            }),
            SumMemberSeam::Oidc(seam) => json!({
                "type": "http",
                "scheme": "bearer",
                "bearerFormat": "JWT",
                "description": format!(
                    "An OIDC token issued by {} for the audience `{}`, verified against its JWKS.",
                    seam.issuer, seam.audience
                ),
            }),
            SumMemberSeam::Signature(seam) => json!({
                "type": "apiKey",
                "in": "header",
                "name": seam.header,
                "description": format!("An HMAC signature over the body, verified by the `{}` actor.", m.actor_name),
            }),
            SumMemberSeam::SignedCookie(seam) => {
                has_cookie_arm = !matches!(method, IrHttpMethod::Get);
                cookie_scheme(seam)
            }
            // #3939 (slice 4): one more alternative, the key in its header.
            SumMemberSeam::ApiKey(seam) => api_key_scheme(seam),
        };
        components
            .security
            .entry(m.actor_name.clone())
            .or_insert(scheme);
        alternatives.push(json!({ (m.actor_name.clone()): [] }));
    }
    op.insert("security".into(), Value::Array(alternatives));
    let mut refusals: Vec<(&str, &str)> = Vec::new();
    if !open {
        refusals.push((
            "401",
            "No credential that any of the route's actors accepts.",
        ));
    }
    // With an open member nothing is refused, so there is no `403` to document either.
    if has_cookie_arm && !open {
        refusals.push((
            "403",
            "A cross-site request whose only credential is the session cookie: the cookie arm's CSRF check refuses it. A request that presents another member's credential instead is admitted by that member.",
        ));
    }
    if let Value::Object(map) = responses {
        for (status, description) in refusals {
            map.entry(status.to_string())
                .or_insert_with(|| json!({ "description": description }));
        }
    }
}
