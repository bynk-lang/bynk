//! #3926: `@rateLimit(Limiter, key: …)` on an `on http` route: the router asks a
//! rate limiter before it reads the request body, so a flood of large bodies
//! costs a counter and a `429`, not a full read and decode.
//!
//! The annotation names a `RateLimit` instance the route's context declares
//! (`capability SignupLimit = RateLimit @limit(10) @period(60.seconds)`) and
//! the key it counts by. This module is the checker half: the shape of the
//! annotation and what it names. The router's step is `bynk-emit`'s.
//!
//! Two keys. `clientIp`, the request's `CF-Connecting-IP`, is checked ahead of every
//! other router step, so it also protects the authentication step. `identity`, the
//! verified caller (`sub`), is checked after the route's actor has been verified and
//! before anything else is read: the router verifies the credential first (an
//! unverified caller gets the `401`/`403` it always did and never touches the
//! limiter), asks the limiter, then reads the body. `identity` needs a single actor
//! that carries an identity: a `Bearer`, `Oidc` or `SignedCookie` actor.

use bynk_syntax::ast::{Annotation, ExprKind, Handler, HandlerKind};
use bynk_syntax::error::CompileError;

use crate::symbols::{DerivedInstance, UnitTable};

/// What the router needs of a valid `@rateLimit`: the limiter's binding and
/// window, and the key it counts by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateLimitRoute {
    /// The limiter's name as the context declares it (`SignupLimit`).
    pub limiter: String,
    /// The limiter's Worker binding (`RATELIMIT_SIGNUP_LIMIT`).
    pub binding: String,
    /// The limiter's window in seconds: the `Retry-After` of a `429`.
    pub period_secs: i64,
    pub key: RateLimitKey,
}

/// What a limit counts by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLimitKey {
    /// The request's `CF-Connecting-IP`, checked before the actor.
    ClientIp,
    /// The verified caller's `sub`, checked after the actor and before the body.
    Identity,
}

/// A route's valid `@rateLimit`s: at most one counted before authentication (`clientIp`) and one
/// after it (`identity`), #4614. The checker has reported anything invalid, so what does not read
/// here is left unlimited.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteRateLimits {
    /// The limit counted by address, asked before anything else.
    pub client_ip: Option<RateLimitRoute>,
    /// The limit counted by verified caller, asked after the actor is verified.
    pub identity: Option<RateLimitRoute>,
}

/// The route's valid `@rateLimit`s, one per key kind. A second of a kind is
/// `bynk.http.rate_limit_duplicate` and is not read: the first is the route's.
pub fn route_rate_limits(handler: &Handler, table: &UnitTable) -> RouteRateLimits {
    let mut out = RouteRateLimits::default();
    for ann in handler
        .annotations
        .iter()
        .filter(|a| a.name.name == "rateLimit")
    {
        let Some(limit) = read_limit(ann, table) else {
            continue;
        };
        let slot = match limit.key {
            RateLimitKey::ClientIp => &mut out.client_ip,
            RateLimitKey::Identity => &mut out.identity,
        };
        slot.get_or_insert(limit);
    }
    out
}

/// One valid `@rateLimit` annotation, or `None` if it is malformed or names no limiter.
fn read_limit(ann: &Annotation, table: &UnitTable) -> Option<RateLimitRoute> {
    let (limiter, key) = parse_args(ann).ok()?;
    let instance = limiter_instance(table, &limiter)?;
    Some(RateLimitRoute {
        binding: instance.binding.clone(),
        period_secs: instance.number("period").unwrap_or(60),
        limiter,
        key: match key.as_str() {
            "clientIp" => RateLimitKey::ClientIp,
            "identity" => RateLimitKey::Identity,
            _ => return None,
        },
    })
}

/// Whether the route's `by` is a single actor that verifies a credential and carries an
/// identity (`sub`): a `Bearer`, `Oidc`, `SignedCookie` or (#3939, slice 2) `ApiKey` actor, not
/// an actor sum.
fn has_identity_seam(handler: &Handler, table: &UnitTable) -> bool {
    use crate::actors;
    actors::sum_members_for(handler, &table.actors).is_none()
        && (actors::bearer_seam_for(handler, &table.actors).is_some()
            || actors::oidc_seam_for(handler, &table.actors).is_some()
            || actors::signed_cookie_seam_for(handler, &table.actors).is_some()
            || crate::api_key::api_key_seam_for(handler, &table.actors).is_some())
}

/// The `RateLimit` instance `name` the context declares.
fn limiter_instance<'a>(table: &'a UnitTable, name: &str) -> Option<&'a DerivedInstance> {
    table.derived.get(name).filter(|d| d.is_ratelimit())
}

/// The annotation's two arguments: the limiter's name and the key word. `Err`
/// carries the diagnostic's text.
fn parse_args(ann: &Annotation) -> Result<(String, String), &'static str> {
    const SHAPE: &str =
        "`@rateLimit` takes a limiter and a key: `@rateLimit(SignupLimit, key: clientIp)`";
    let [first, second] = ann.args.as_slice() else {
        return Err(SHAPE);
    };
    let limiter = match (&first.label, &first.value.kind) {
        (None, ExprKind::Ident(id)) => id.name.clone(),
        _ => return Err(SHAPE),
    };
    let key = match (&second.label, &second.value.kind) {
        (Some(label), ExprKind::Ident(id)) if label.name == "key" => id.name.clone(),
        _ => return Err(SHAPE),
    };
    Ok((limiter, key))
}

/// Validate every `@rateLimit` of the context's services and agents (an agent's handler is
/// never `on http`, so one there is `bynk.http.rate_limit_not_http`, not ignored).
pub(crate) fn validate_rate_limits(table: &UnitTable, errors: &mut Vec<CompileError>) {
    let service_handlers = table.services.values().flat_map(|s| s.handlers.iter());
    let agent_handlers = table.agents.values().flat_map(|a| a.handlers.iter());
    for handler in service_handlers.chain(agent_handlers) {
        validate_handler(handler, table, errors);
        // #3939 (D3 F): the flooding defence of an `ApiKey` route is on by default.
        errors.extend(crate::api_key::unlimited_warning(handler, table));
    }
}

fn validate_handler(handler: &Handler, table: &UnitTable, errors: &mut Vec<CompileError>) {
    // #4614: a route carries one limit counted before authentication (`clientIp`) and one counted
    // after it (`identity`); a second of either kind is a duplicate, and is not read further.
    let mut seen: Vec<String> = Vec::new();
    for ann in handler
        .annotations
        .iter()
        .filter(|a| a.name.name == "rateLimit")
    {
        if let Ok((_, key)) = parse_args(ann) {
            if matches!(key.as_str(), "clientIp" | "identity") && seen.contains(&key) {
                errors.push(CompileError::new(
                    "bynk.http.rate_limit_duplicate",
                    ann.span,
                    format!("a route carries at most one `@rateLimit` with `key: {key}`"),
                ).with_note("a route may carry two, one counted before authentication (`key: clientIp`) and one after it (`key: identity`); a shared limiter counts across every route that names it, by key, so name a different limiter on another route instead"));
                continue;
            }
            seen.push(key);
        }
        validate_annotation(ann, handler, table, errors);
    }
}

/// The checks of one `@rateLimit`: that it is on an `on http` route, its shape, the limiter it
/// names, and its key.
fn validate_annotation(
    ann: &Annotation,
    handler: &Handler,
    table: &UnitTable,
    errors: &mut Vec<CompileError>,
) {
    if !matches!(handler.kind, HandlerKind::Http { .. }) {
        errors.push(
            CompileError::new(
                "bynk.http.rate_limit_not_http",
                ann.span,
                "`@rateLimit` is only valid on an `on http` route",
            )
            .with_note("it is the router that asks the limiter, before the request body is read"),
        );
        return;
    }
    let (limiter, key) = match parse_args(ann) {
        Ok(args) => args,
        Err(shape) => {
            errors.push(CompileError::new(
                "bynk.http.rate_limit_bad_args",
                ann.span,
                shape,
            ));
            return;
        }
    };
    if limiter_instance(table, &limiter).is_none() {
        let declared: Vec<&str> = {
            let mut v: Vec<&str> = table
                .derived
                .iter()
                .filter(|(_, d)| d.is_ratelimit())
                .map(|(n, _)| n.as_str())
                .collect();
            v.sort_unstable();
            v
        };
        let mut err = CompileError::new(
            "bynk.http.rate_limit_unknown_limiter",
            ann.args[0].value.span,
            format!("`{limiter}` is not a `RateLimit` capability this context declares"),
        );
        err = if declared.is_empty() {
            err.with_note("declare one in the context: `capability SignupLimit = RateLimit @limit(10) @period(60.seconds)`")
        } else {
            err.with_note(format!("the context declares: {}", declared.join(", ")))
        };
        errors.push(err);
    }
    match key.as_str() {
        "clientIp" => {}
        "identity" => {
            if !has_identity_seam(handler, table) {
                errors.push(
                    CompileError::new(
                        "bynk.http.rate_limit_key_unavailable",
                        ann.args[1].value.span,
                        "`key: identity` needs a route whose actor carries an identity",
                    )
                    .with_note(
                        "`identity` counts by the verified caller: the route's `by` must be a single `Bearer`, `Oidc`, `SignedCookie` or `ApiKey` actor. A `Visitor`, a `Signature` sender and an actor sum have no one identity to count by; use `key: clientIp`, or call the limiter's `allow(key)` in the handler",
                    ),
                );
            }
        }
        other => errors.push(
            CompileError::new(
                "bynk.http.rate_limit_bad_args",
                ann.args[1].value.span,
                format!("`{other}` is not a `@rateLimit` key"),
            )
            .with_note("the keys are `clientIp` and `identity`"),
        ),
    }
}
