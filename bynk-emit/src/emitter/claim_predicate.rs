//! A refinement actor's admission at the seam, and the claims a test principal presents for it.
//!
//! The scheme is verified first (a failure there is 401); a failed predicate is 403. The predicate
//! is an ordinary expression emitted as one pure function (`emit_admission_fns`) and called through
//! the runtime's fail-closed `__admits`; this module builds that call and the witness claims.

use bynk_ts::TsExpr;

use crate::ts_build::{call, ident, member};

/// An actor's witness claims as an object literal: each claim a quoted key, so a name that is not
/// an identifier reads the same, and `true` or its string value.
pub(crate) fn witness_claims_node(
    witness: &[(String, bynk_check::actors::WitnessValue)],
) -> TsExpr {
    use bynk_check::actors::WitnessValue;
    TsExpr::object_entries(
        witness
            .iter()
            .map(|(name, value)| {
                let value = match value {
                    WitnessValue::True => TsExpr::Lit(bynk_ts::TsLit::Bool(true)),
                    WitnessValue::Str(v) => TsExpr::Lit(bynk_ts::TsLit::Str(v.clone())),
                    WitnessValue::StrList(xs) => TsExpr::array(
                        xs.iter()
                            .map(|x| TsExpr::Lit(bynk_ts::TsLit::Str(x.clone())))
                            .collect(),
                    ),
                };
                bynk_ts::TsObjectEntry::prop(
                    format!("\"{}\"", bynk_ts::escape_ts_literal(name)),
                    value,
                )
            })
            .collect(),
    )
}

/// #3937: the claims a `Bearer` route's call presents: a refinement's witness claims, with the
/// case's `TokenClaims.of` lines spread over them (the lines override), or whichever is given, or
/// none.
pub(crate) fn bearer_claims_node(
    witness: Option<&[(String, bynk_check::actors::WitnessValue)]>,
    presented: Option<TsExpr>,
) -> TsExpr {
    match (witness.map(witness_claims_node), presented) {
        (Some(w), Some(p)) => TsExpr::object_entries(vec![
            bynk_ts::TsObjectEntry::Spread(w),
            bynk_ts::TsObjectEntry::Spread(p),
        ]),
        (Some(only), None) | (None, Some(only)) => only,
        (None, None) => TsExpr::object(vec![]),
    }
}

/// `__admits(() => handlers.__admit_<Actor>(identity, claims))`: the open admission predicate of
/// `admission`, evaluated fail-closed. `claims_var` names the variable holding the verified-token
/// result (`{ tag, value: { sub, claims } }`). The identity argument is `__id.value` when the seam
/// projected it, and a placeholder otherwise (the predicate does not read it).
pub(crate) fn admission_call(
    admission: &bynk_check::actors::OpenAdmission,
    claims_var: &str,
) -> TsExpr {
    let identity = if admission.reads_identity {
        member(ident("__id"), "value")
    } else {
        // Not read by the predicate, so not projected: pass a value of the parameter's type that
        // cannot be used (`undefined as never`).
        TsExpr::Paren(Box::new(TsExpr::As {
            expr: Box::new(ident("undefined")),
            ty: bynk_ts::TsType::named("never"),
        }))
    };
    let claims = call(
        ident("__tokenClaims"),
        vec![member(member(ident(claims_var), "value"), "claims")],
    );
    call(
        ident("__admits"),
        vec![TsExpr::Arrow {
            params: Vec::new(),
            is_async: false,
            generics: Vec::new(),
            return_type: None,
            body: Box::new(bynk_ts::TsArrowBody::Expr(Box::new(call(
                member(
                    ident("handlers"),
                    crate::emitter::ts_ident(&bynk_check::actors::admission_fn_name(
                        &admission.actor,
                    )),
                ),
                vec![identity, claims],
            )))),
        }],
    )
}
