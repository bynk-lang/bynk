//! A refinement actor's claim predicate, as a TypeScript boolean expression tree.
//!
//! The scheme is verified first (a failure there is 401); a failed predicate is 403, checked
//! against the verified claims. The predicate itself is `bynk_check::actors::ClaimPredicate`;
//! this module builds the tree, which `bynk-check` cannot (it does not depend on `bynk-ts`).

use bynk_check::actors::ClaimPredicate;
use bynk_ts::TsExpr;

use crate::ts_build::{
    and_expr, call, ident, index, member, not_expr, or_expr, paren, str_lit, strict_eq,
};

/// The expression `pred` lowers to over `claims`, the verified claims object
/// (`Record<string, unknown>`): `globalThis.Boolean(claims["n"])` for `hasClaim`,
/// `(claims["n"] === "v")` for `claimEquals`, and a parenthesised `&&`, `||` or `!` over the
/// operands otherwise. The brackets are explicit [`TsExpr::Paren`]s, so the text does not depend
/// on the printer's own operand rules.
pub(crate) fn claim_predicate_node(pred: &ClaimPredicate, claims: &TsExpr) -> TsExpr {
    let claim = |name: &str| index(claims.clone(), str_lit(name));
    match pred {
        ClaimPredicate::HasClaim(name) => {
            call(member(ident("globalThis"), "Boolean"), vec![claim(name)])
        }
        ClaimPredicate::ClaimEquals(name, value) => {
            paren(strict_eq(claim(name), str_lit(value.as_str())))
        }
        ClaimPredicate::And(l, r) => paren(and_expr(
            claim_predicate_node(l, claims),
            claim_predicate_node(r, claims),
        )),
        ClaimPredicate::Or(l, r) => paren(or_expr(
            claim_predicate_node(l, claims),
            claim_predicate_node(r, claims),
        )),
        ClaimPredicate::Not(inner) => paren(not_expr(claim_predicate_node(inner, claims))),
    }
}

/// `!(<predicate>)`: the guard a refinement actor's 403 branch tests.
pub(crate) fn claim_predicate_denied(pred: &ClaimPredicate) -> TsExpr {
    let claims = member(member(ident("__claims"), "value"), "claims");
    not_expr(paren(claim_predicate_node(pred, &claims)))
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use bynk_ts::print_expr;

    fn has(n: &str) -> Box<ClaimPredicate> {
        Box::new(ClaimPredicate::HasClaim(n.to_string()))
    }

    #[test]
    fn every_predicate_form_prints_with_its_brackets() {
        let pred = ClaimPredicate::And(
            Box::new(ClaimPredicate::ClaimEquals("role".into(), "admin".into())),
            Box::new(ClaimPredicate::Or(
                has("a"),
                Box::new(ClaimPredicate::Not(has("b"))),
            )),
        );
        assert_eq!(
            print_expr(&claim_predicate_denied(&pred)),
            "!(((__claims.value.claims[\"role\"] === \"admin\") && (globalThis.Boolean(__claims.value.claims[\"a\"]) || (!globalThis.Boolean(__claims.value.claims[\"b\"])))))"
        );
    }

    #[test]
    fn a_quote_and_a_backslash_in_a_claim_are_escaped() {
        let pred = ClaimPredicate::ClaimEquals("a\"b".into(), "c\\d".into());
        assert_eq!(
            print_expr(&claim_predicate_denied(&pred)),
            "!((__claims.value.claims[\"a\\\"b\"] === \"c\\\\d\"))"
        );
    }
}
