//! The envelope-refinement track (S3): the claims a test principal or `bynk token` must carry to
//! pass a refinement actor's seam, for the predicate shapes the track names.
//!
//! The closed catalogue (`hasClaim`, `claimEquals`) keeps its exact search
//! ([`crate::actors::claim_witness`]); this module adds the **ordinary expressions** that replace it:
//!
//! - `claims.get("n") == Some("v")` (the exact rewrite of `claimEquals`),
//! - `claims.getBool("n") == Some(true)`,
//! - `claims.get("n") is Some(s) && s != ""` (a string that is not empty),
//! - `claims.getList("n") is Some(_)` and `claims.getList("n") is Some(xs) && !xs.isEmpty()`,
//! - `claims.has("n")`,
//!
//! joined by `&&`, `||`, `!` and brackets. Anything else (a predicate over `identity`, a comparison
//! the table does not list, a reader on a computed name) is **unsupported**, and the caller says so
//! and asks for explicit claims. It never guesses.
//!
//! **Fail closed in the tooling, too.** A witness is not derived by case analysis on the shapes; it
//! is *searched* over a small domain of claim values and then **checked** by evaluating the predicate
//! on the candidate under the readers' own rules (`get` reads a JSON string only, `getBool` a boolean
//! only, `getList` an array of strings only, `has` any present value). A claim set is only ever
//! returned when the predicate holds on it, so a witness cannot be a token the seam refuses, and a
//! predicate no candidate satisfies is reported unsatisfiable rather than answered with a guess.

use crate::actors::{WitnessValue, claim_witness, parse_claim_predicate};
use bynk_syntax::ast::{BinOp, Expr, ExprKind, Pattern, PatternBindingKind, UnaryOp};
use std::collections::BTreeSet;

/// What the witness search found for a refinement actor's `where`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Witness {
    /// A claim set the seam admits, in claim-name order.
    Claims(Vec<(String, WitnessValue)>),
    /// The predicate is well formed but no claim set satisfies it (`has("a") && !has("a")`).
    Unsatisfiable,
    /// The predicate is outside the shapes a witness is derived from; the caller must be given
    /// explicit claims.
    Unsupported,
    /// The predicate is in the supported forms but reads so many claims that the search is not run.
    TooLarge,
}

/// The text a tool shows for [`Witness::Unsupported`]: what is supported, and what to do instead.
pub const UNSUPPORTED_HINT: &str = "its predicate is not one of the forms a witness can be derived from (`claims.get(\"n\") == Some(\"v\")`, \
     `claims.getBool(\"n\") == Some(true)`, a non-empty string or list test, `claims.has(\"n\")`, joined by `&&`, `||` and `!`)";

/// The text a tool shows for [`Witness::TooLarge`].
pub const TOO_LARGE_HINT: &str = "its predicate reads too many claims for a witness to be searched";

/// Whether `e` mentions the `claims` value anywhere. A predicate that does not is decided by the
/// identity (the token's `sub`) alone, so the claims a token carries cannot change its outcome.
fn mentions_claims(e: &Expr) -> bool {
    is_claims(e)
        || bynk_syntax::ast::expr_children(e)
            .into_iter()
            .any(mentions_claims)
}

/// The witness for a refinement actor's `where` expression: the closed catalogue by its exact
/// search, any other predicate by the shapes above.
pub fn refinement_witness(predicate: &Expr) -> Witness {
    if let Ok(pred) = parse_claim_predicate(predicate) {
        return match claim_witness(&pred) {
            Some(claims) => Witness::Claims(claims),
            None => Witness::Unsatisfiable,
        };
    }
    // An open predicate that never reads `claims` (`identity.length() == 8`) is decided by `sub`
    // alone: any claim set, including none, gives the same answer, so the empty set is its witness.
    if !mentions_claims(predicate) {
        return Witness::Claims(Vec::new());
    }
    open_witness(predicate)
}

/// One test a predicate makes of one claim.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Leaf {
    /// `claims.get(n) == Some(v)`.
    Str(String, String),
    /// `claims.getBool(n) == Some(true)`.
    True(String),
    /// `claims.get(n) is Some(s) && s != ""`.
    NonEmptyStr(String),
    /// `claims.getList(n) is Some(_)`.
    List(String),
    /// `claims.getList(n) is Some(xs) && !xs.isEmpty()`.
    NonEmptyList(String),
    /// `claims.has(n)`.
    Has(String),
}

impl Leaf {
    fn name(&self) -> &str {
        match self {
            Leaf::Str(n, _)
            | Leaf::True(n)
            | Leaf::NonEmptyStr(n)
            | Leaf::List(n)
            | Leaf::NonEmptyList(n)
            | Leaf::Has(n) => n,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tree {
    Leaf(Leaf),
    And(Box<Tree>, Box<Tree>),
    Or(Box<Tree>, Box<Tree>),
    Not(Box<Tree>),
}

/// A claim's value as the readers see it. `Absent` is no entry at all.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Absent,
    True,
    Str(String),
    List(Vec<String>),
}

fn holds(t: &Tree, claims: &[(&str, &Value)]) -> bool {
    let value_of = |name: &str| {
        claims
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(&Value::Absent, |(_, v)| *v)
    };
    match t {
        Tree::And(l, r) => holds(l, claims) && holds(r, claims),
        Tree::Or(l, r) => holds(l, claims) || holds(r, claims),
        Tree::Not(i) => !holds(i, claims),
        Tree::Leaf(leaf) => {
            let v = value_of(leaf.name());
            match leaf {
                Leaf::Str(_, want) => matches!(v, Value::Str(s) if s == want),
                Leaf::True(_) => *v == Value::True,
                Leaf::NonEmptyStr(_) => matches!(v, Value::Str(s) if !s.is_empty()),
                Leaf::List(_) => matches!(v, Value::List(_)),
                Leaf::NonEmptyList(_) => matches!(v, Value::List(xs) if !xs.is_empty()),
                Leaf::Has(_) => *v != Value::Absent,
            }
        }
    }
}

fn str_arg(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::StrLit(s) => Some(s.as_str()),
        _ => None,
    }
}

fn is_claims(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Ident(id) if id.name == "claims")
}

/// `claims.<reader>("n")`: the claim name when `e` is exactly that call.
fn reader<'a>(e: &'a Expr, method: &str) -> Option<&'a str> {
    match &e.kind {
        ExprKind::MethodCall {
            receiver,
            method: m,
            type_args,
            args,
            ..
        } if m.name == method && type_args.is_empty() && is_claims(receiver) => {
            match args.as_slice() {
                [a] => str_arg(a),
                _ => None,
            }
        }
        _ => None,
    }
}

fn some_arg(e: &Expr) -> Option<&Expr> {
    match &e.kind {
        ExprKind::Paren(inner) => some_arg(inner),
        ExprKind::Some(inner) => Some(inner),
        _ => None,
    }
}

/// `Some(<binding>)` as the right of an `is`: `Some(_)` gives `Some(None)`, `Some(x)` gives
/// `Some(Some("x"))`, anything else `None`.
fn some_pattern(p: &Pattern) -> Option<Option<&str>> {
    let Pattern::Variant {
        type_name: None,
        variant,
        bindings,
        ..
    } = p
    else {
        return None;
    };
    if variant.name != "Some" {
        return None;
    }
    let [b] = bindings.as_slice() else {
        return None;
    };
    let PatternBindingKind::Positional { pattern } = &b.kind else {
        return None;
    };
    match pattern {
        Pattern::Wildcard(_) => Some(None),
        Pattern::Binding(id) => Some(Some(id.name.as_str())),
        _ => None,
    }
}

/// `<reader>(n) is Some(binding)`: the claim name and the binding.
fn is_some<'a>(e: &'a Expr, method: &str) -> Option<(&'a str, Option<&'a str>)> {
    let ExprKind::Is { value, pattern } = &e.kind else {
        return None;
    };
    Some((reader(value, method)?, some_pattern(pattern)?))
}

fn unparen(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Paren(inner) => unparen(inner),
        _ => e,
    }
}

/// `s != ""`, with `s` the named binding.
fn is_not_empty_string(e: &Expr, binding: &str) -> bool {
    matches!(
        &unparen(e).kind,
        ExprKind::BinOp(BinOp::NotEq, l, r)
            if matches!(&l.kind, ExprKind::Ident(id) if id.name == binding)
                && str_arg(r) == Some("")
    )
}

/// `!xs.isEmpty()`, with `xs` the named binding.
fn is_not_empty_list(e: &Expr, binding: &str) -> bool {
    let ExprKind::UnaryOp(UnaryOp::Not, inner) = &unparen(e).kind else {
        return false;
    };
    matches!(
        &inner.kind,
        ExprKind::MethodCall { receiver, method, args, type_args, .. }
            if method.name == "isEmpty" && args.is_empty() && type_args.is_empty()
                && matches!(&receiver.kind, ExprKind::Ident(id) if id.name == binding)
    )
}

/// A `claims.get(n) == Some(v)` / `claims.getBool(n) == Some(true)` comparison.
fn equals_leaf(l: &Expr, r: &Expr) -> Option<Leaf> {
    let arg = some_arg(r)?;
    if let Some(n) = reader(l, "get") {
        return Some(Leaf::Str(n.to_string(), str_arg(arg)?.to_string()));
    }
    let n = reader(l, "getBool")?;
    matches!(arg.kind, ExprKind::BoolLit(true)).then(|| Leaf::True(n.to_string()))
}

/// The two-part tests, `<is Some(x)> && <check on x>`.
fn pair_leaf(l: &Expr, r: &Expr) -> Option<Leaf> {
    let l = unparen(l);
    if let Some((n, Some(b))) = is_some(l, "get")
        && is_not_empty_string(r, b)
    {
        return Some(Leaf::NonEmptyStr(n.to_string()));
    }
    if let Some((n, Some(b))) = is_some(l, "getList")
        && is_not_empty_list(r, b)
    {
        return Some(Leaf::NonEmptyList(n.to_string()));
    }
    None
}

fn parse(e: &Expr) -> Option<Tree> {
    let bx = |t| Some(Box::new(t));
    match &e.kind {
        ExprKind::Paren(inner) => parse(inner),
        ExprKind::BinOp(BinOp::And, l, r) => match pair_leaf(l, r) {
            Some(leaf) => Some(Tree::Leaf(leaf)),
            None => Some(Tree::And(bx(parse(l)?)?, bx(parse(r)?)?)),
        },
        ExprKind::BinOp(BinOp::Or, l, r) => Some(Tree::Or(bx(parse(l)?)?, bx(parse(r)?)?)),
        ExprKind::UnaryOp(UnaryOp::Not, inner) => Some(Tree::Not(bx(parse(inner)?)?)),
        ExprKind::BinOp(BinOp::Eq, l, r) => equals_leaf(l, r).map(Tree::Leaf),
        ExprKind::Is { .. } => match is_some(e, "getList")? {
            (n, None) => Some(Tree::Leaf(Leaf::List(n.to_string()))),
            _ => None,
        },
        ExprKind::MethodCall { .. } => {
            reader(e, "has").map(|n| Tree::Leaf(Leaf::Has(n.to_string())))
        }
        _ => None,
    }
}

fn collect<'a>(t: &'a Tree, out: &mut Vec<&'a Leaf>) {
    match t {
        Tree::Leaf(l) => out.push(l),
        Tree::And(a, b) | Tree::Or(a, b) => {
            collect(a, out);
            collect(b, out);
        }
        Tree::Not(i) => collect(i, out),
    }
}

/// The most candidate claim sets the search will try. Predicates are a handful of claims, so this
/// is not reached by one a person wrote; it bounds a pathological one, which is reported as too large.
const MAX_CANDIDATES: usize = 500_000;

/// A claim set that satisfies `e`, or why none was found. See the module documentation.
pub fn open_witness(e: &Expr) -> Witness {
    let Some(tree) = parse(e) else {
        return Witness::Unsupported;
    };
    let mut leaves = Vec::new();
    collect(&tree, &mut leaves);
    let names: Vec<&str> = leaves
        .iter()
        .map(|l| l.name())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    // Per claim: absent first, then each value the predicate names for it, then one value of each
    // kind a reader distinguishes.
    let domains: Vec<Vec<Value>> = names
        .iter()
        .map(|n| {
            let mut d = vec![Value::Absent, Value::True];
            for l in &leaves {
                if let Leaf::Str(name, v) = l
                    && name == n
                {
                    d.push(Value::Str(v.clone()));
                }
            }
            // A string no `==` in the predicate names, so a test of "present and not that value"
            // is never starved of a candidate.
            let mut fresh = "w".to_string();
            while d.contains(&Value::Str(fresh.clone())) {
                fresh.push('w');
            }
            d.push(Value::Str(fresh));
            d.push(Value::List(vec!["w".to_string()]));
            d.push(Value::List(Vec::new()));
            let mut seen = Vec::new();
            d.retain(|v| {
                let fresh = !seen.contains(v);
                seen.push(v.clone());
                fresh
            });
            d
        })
        .collect();
    let mut total: usize = 1;
    for d in &domains {
        total = match total.checked_mul(d.len()) {
            Some(t) if t <= MAX_CANDIDATES => t,
            _ => return Witness::TooLarge,
        };
    }
    // The fewest claims present, then the first in domain order: a minimal, stable witness.
    let mut best: Option<(usize, Vec<usize>)> = None;
    let mut pick = vec![0usize; names.len()];
    for _ in 0..total {
        let candidate: Vec<(&str, &Value)> = names
            .iter()
            .zip(&pick)
            .zip(&domains)
            .map(|((n, i), d)| (*n, &d[*i]))
            .collect();
        if holds(&tree, &candidate) {
            let present = candidate
                .iter()
                .filter(|(_, v)| **v != Value::Absent)
                .count();
            if best.as_ref().is_none_or(|(p, _)| present < *p) {
                best = Some((present, pick.clone()));
            }
        }
        // Advance the odometer, last claim fastest.
        for k in (0..pick.len()).rev() {
            pick[k] += 1;
            if pick[k] < domains[k].len() {
                break;
            }
            pick[k] = 0;
        }
    }
    let Some((_, chosen)) = best else {
        return Witness::Unsatisfiable;
    };
    Witness::Claims(
        names
            .iter()
            .zip(chosen)
            .zip(&domains)
            .filter_map(|((n, i), d)| {
                let value = match &d[i] {
                    Value::Absent => return None,
                    Value::True => WitnessValue::True,
                    Value::Str(s) => WitnessValue::Str(s.clone()),
                    Value::List(xs) => WitnessValue::StrList(xs.clone()),
                };
                Some((n.to_string(), value))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bynk_syntax::ast::{CommonsItem, SourceUnit};

    /// The `where` expression of `actor A = U where <src>`, parsed as the compiler does.
    fn expr(src: &str) -> Expr {
        let text = format!(
            "context t\n\ntype Id = String where NonEmpty\n\nactor U {{ auth = Bearer(secret = \"S\"), identity = Id }}\n\nactor A = U where {src}\n"
        );
        let tokens = bynk_syntax::lexer::tokenize(&text).expect("lex");
        let SourceUnit::Context(c) =
            bynk_syntax::parser::parse_unit(&tokens, &text).expect("parse")
        else {
            panic!("a context");
        };
        c.items
            .into_iter()
            .find_map(|i| match i {
                CommonsItem::Actor(a) if a.name.name == "A" => a.refinement.map(|r| r.predicate),
                _ => None,
            })
            .expect("the refinement")
    }

    fn claims(src: &str) -> Vec<(String, WitnessValue)> {
        match open_witness(&expr(src)) {
            Witness::Claims(c) => c,
            other => panic!("{src}: {other:?}"),
        }
    }

    #[test]
    fn each_shape_is_witnessed_by_the_value_its_reader_accepts() {
        use WitnessValue::*;
        let s = |n: &str, v: WitnessValue| vec![(n.to_string(), v)];
        assert_eq!(
            claims("claims.get(\"role\") == Some(\"ops\")"),
            s("role", Str("ops".into()))
        );
        assert_eq!(
            claims("claims.getBool(\"admin\") == Some(true)"),
            s("admin", True)
        );
        assert_eq!(
            claims("claims.get(\"r\") is Some(s) && s != \"\""),
            s("r", Str("w".into()))
        );
        assert_eq!(
            claims("claims.getList(\"g\") is Some(_)"),
            s("g", StrList(vec!["w".into()])),
            "any array of strings admits; the signed one is non-empty, so it also passes the stricter test"
        );
        assert_eq!(
            claims("claims.getList(\"g\") is Some(xs) && !xs.isEmpty()"),
            s("g", StrList(vec!["w".into()]))
        );
        assert_eq!(claims("claims.has(\"n\")"), s("n", True));
    }

    #[test]
    fn combinators_pick_the_fewest_claims() {
        assert_eq!(
            claims("claims.has(\"a\") || claims.has(\"b\")").len(),
            1,
            "one arm is enough"
        );
        assert_eq!(
            claims("claims.has(\"a\") && !claims.has(\"b\")"),
            vec![("a".to_string(), WitnessValue::True)],
            "a negated test signs nothing"
        );
    }

    #[test]
    fn contradictions_are_unsatisfiable_not_guessed() {
        let w = open_witness(&expr("claims.has(\"a\") && !claims.has(\"a\")"));
        assert_eq!(w, Witness::Unsatisfiable);
        let w = open_witness(&expr(
            "claims.get(\"r\") == Some(\"x\") && claims.get(\"r\") == Some(\"y\")",
        ));
        assert_eq!(w, Witness::Unsatisfiable);
    }

    #[test]
    fn a_different_type_on_one_claim_is_found_when_the_shapes_need_it() {
        // A present claim that is not the boolean `true`: a string.
        let c = claims("claims.has(\"a\") && !(claims.getBool(\"a\") == Some(true))");
        assert_eq!(c, vec![("a".to_string(), WitnessValue::Str("w".into()))]);
    }

    #[test]
    fn a_fresh_string_is_never_one_the_predicate_names() {
        // The only non-empty string left once "w" is excluded is a longer one.
        let c = claims(
            "claims.get(\"r\") is Some(s) && s != \"\" && !(claims.get(\"r\") == Some(\"w\"))",
        );
        assert_eq!(c, vec![("r".to_string(), WitnessValue::Str("ww".into()))]);
    }

    #[test]
    fn a_predicate_that_never_reads_claims_needs_none() {
        assert_eq!(
            refinement_witness(&expr("identity.length() == 8")),
            Witness::Claims(Vec::new())
        );
        // One that reads both stays unsupported: the identity cannot be derived.
        assert_eq!(
            refinement_witness(&expr("claims.has(\"a\") && identity.length() == 8")),
            Witness::Unsupported
        );
    }

    #[test]
    fn too_many_claims_is_reported_as_too_large_not_unsupported() {
        let src = (0..9)
            .map(|i| format!("claims.has(\"c{i}\")"))
            .collect::<Vec<_>>()
            .join(" && ");
        assert_eq!(open_witness(&expr(&src)), Witness::TooLarge);
    }

    #[test]
    fn anything_else_is_unsupported() {
        for src in [
            "identity == \"root\"",
            "claims.getBool(\"a\") == Some(false)",
            "claims.get(\"a\") != Some(\"b\")",
            "claims.get(\"a\") is Some(s) && s == \"b\"",
            "claims.getList(\"a\") is Some(xs) && xs.length() > 2",
            "claims.has(\"a\") && identity == \"x\"",
        ] {
            assert_eq!(open_witness(&expr(src)), Witness::Unsupported, "{src}");
        }
    }
}
