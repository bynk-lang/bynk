//! #5228: the printer a contract guard's failure message prints each argument and `result` with.
//!
//! The guard sits in the unit's own module, and a unit module has no test runtime: `__bynkShow`
//! is spliced into the generated test files only, and a dev build has none. So a module that
//! carries a guard (`contracts` on, a free function or a method (#5320) with a `requires` or `ensures`)
//! defines its own private `__bynkShow` once, above its functions. A deploy build has neither the guard nor this.
//!
//! It prints a value as it is written in Bynk. The format, pinned by
//! `bynk-tests/tests/system/contract_message_readable.rs`:
//!
//! - a string JSON-quoted (`""`, `"o1"`), a number or `bigint` as its digits, `true` / `false`;
//! - a list `[1,2]`, a set `Set.of([1,2])`, a map `Map.of([{ key: k, value: v }])`;
//! - a record `{ field: value, other: value }` (#5438), as the test runtime's `__bynkShow` prints one;
//! - an `Option` `None` / `Some(x)`, as the test runtime prints it;
//! - a `Result` `Ok(x)` / `Err(x)`;
//! - a sum variant without a payload as its bare name (`Declined`), and with one in Bynk's own
//!   syntax with named fields, `Circle(radius: 5)`, a nested value printed the same way;
//! - a `Decimal` as its literal, the scale as written (`1.20d`, `-0.005d`, `5d`, `0.00d`), by a second
//!   private helper, `__bynkShowDecimal`;
//! - a `Bytes` as the constructor call that builds it, `Bytes.fromHex("00ff07")` (`Bytes` has no
//!   literal), as the test runtime prints one.
//!
//! A sum variant is a plain object with a string `tag`. The same detection is the test runtime's
//! (`bynk-emit/runtime/src/testing/expectation.ts`): `Ok` and `Some` are the wrapper only with exactly
//! the one key `value`, `Err` with exactly `error`. A record with a field of its own named `tag` (the
//! checker allows one) cannot be told from a variant, so it prints as one.
//!
//! A `Decimal` is `{ coefficient: bigint, scale: number }`; an `Int` is a `bigint`, so a record whose
//! `scale` field is an `Int` is not mistaken for one.
//!
//! Anything else (a `Secret`, a class instance) falls to `String(v)`, so a `Secret` keeps its
//! `<secret>` marker. It is not the test runtime's `__bynkShow`,
//! which prints the same format (#5228).
//!
//! ```ts
//! function __bynkShow(v: unknown): string {
//!   if (typeof v === "string") return globalThis.JSON.stringify(v);
//!   if (typeof v === "bigint") return globalThis.String(v);
//!   if (globalThis.Array.isArray(v)) return "[" + v.map(__bynkShow).join(",") + "]";
//!   if (v instanceof globalThis.Set) return "Set.of(" + __bynkShow([...v]) + ")";
//!   if (v instanceof globalThis.Map) return "Map.of(" + __bynkShow([...v].map((e) => ({ key: e[0], value: e[1] }))) + ")";
//!   if (v instanceof globalThis.Uint8Array) return "Bytes.fromHex(\"" + globalThis.Array.from(v, (b: number) => b.toString(16).padStart(2, "0")).join("") + "\")";
//!   if (v !== null && typeof v === "object" && globalThis.Object.getPrototypeOf(v) === globalThis.Object.prototype) {
//!     const o = v as Record<string, unknown>;
//!     const keys = globalThis.Object.keys(o);
//!     if (typeof o.coefficient === "bigint" && typeof o.scale === "number" && keys.length === 2) return __bynkShowDecimal(o.coefficient, o.scale);
//!     if (typeof o.tag === "string" && keys.length === 1) return o.tag;
//!     if ((o.tag === "Ok" || o.tag === "Some") && keys.length === 2 && keys.includes("value")) return o.tag + "(" + __bynkShow(o.value) + ")";
//!     if (o.tag === "Err" && keys.length === 2 && keys.includes("error")) return "Err(" + __bynkShow(o.error) + ")";
//!     if (typeof o.tag === "string") return o.tag + "(" + keys.filter((k) => k !== "tag").map((k) => (k === "$tag" ? "tag" : k) + ": " + __bynkShow(o[k])).join(", ") + ")";
//!     if (keys.length === 0) return "{}";
//!     return "{ " + keys.map((k) => k + ": " + __bynkShow(o[k])).join(", ") + " }";
//!   }
//!   return globalThis.String(v);
//! }
//!
//! function __bynkShowDecimal(c: bigint, s: number): string {
//!   const p = (c < 0n ? -c : c).toString().padStart(s + 1, "0");
//!   return (c < 0n ? "-" : "") + (s > 0 ? p.slice(0, p.length - s) + "." + p.slice(p.length - s) : p) + "d";
//! }
//! ```

use crate::ts_build::{
    and_expr, as_expr, binary, block, block_arrow, call, cond_expr, const_, ident, if_, index,
    member, method_call, or_expr, ret, spread, str_lit, strict_eq, strict_neq, typeof_expr,
};
use bynk_ts::{TsBinaryOp, TsDecl, TsExpr, TsParam, TsStmt, TsType, TsUnaryOp};

/// The name the guard message and the helper share.
pub(super) const SHOW: &str = "__bynkShow";

/// The helper that writes a `Decimal` as its literal.
const SHOW_DECIMAL: &str = "__bynkShowDecimal";

fn show(value: TsExpr) -> TsExpr {
    call(ident(SHOW), vec![value])
}

fn is_typeof(value: TsExpr, ty: &str) -> TsExpr {
    strict_eq(typeof_expr(value), str_lit(ty))
}

fn keys_len(n: usize) -> TsExpr {
    strict_eq(member(ident("keys"), "length"), crate::ts_build::num_lit(n))
}

/// `keys.includes("key")`: the wrapper's one payload key is there.
fn has_key(key: &str) -> TsExpr {
    method_call(ident("keys"), "includes", vec![str_lit(key)])
}

fn has_tag(tag: &str) -> TsExpr {
    strict_eq(member(ident("o"), "tag"), str_lit(tag))
}

/// `if (cond) return value;`.
fn if_return(cond: TsExpr, value: TsExpr) -> TsStmt {
    if_(cond, TsStmt::inline_block(vec![ret(value)], None))
}

/// `"head" + inner + ")"`: how a wrapper variant prints.
fn wrapped(head: TsExpr, inner: TsExpr) -> TsExpr {
    let cat = |l, r| binary(TsBinaryOp::Add, l, r);
    cat(cat(head, show(inner)), str_lit(")"))
}

/// `(b) => b.toString(16).padStart(2, "0")`: one byte as two hex digits.
fn hex_byte() -> TsExpr {
    block_arrow(
        vec![TsParam::new("b".to_string(), Some(TsType::named("number")))],
        false,
        vec![ret(method_call(
            method_call(ident("b"), "toString", vec![crate::ts_build::num_lit(16)]),
            "padStart",
            vec![crate::ts_build::num_lit(2), str_lit("0")],
        ))],
    )
}

/// The module-private printers: `__bynkShow` and the `Decimal` literal writer it calls.
pub(crate) fn contract_show_helpers() -> Vec<TsStmt> {
    vec![contract_show_helper(), decimal_helper()]
}

/// `function __bynkShowDecimal(c: bigint, s: number): string`: a `Decimal` as its literal, the scale
/// as written (`1.20d`, `-0.005d`, `5d`), as the test runtime prints one.
fn decimal_helper() -> TsStmt {
    let cat = |l, r| binary(TsBinaryOp::Add, l, r);
    let neg = || {
        binary(
            TsBinaryOp::LessThan,
            ident("c"),
            TsExpr::Lit(bynk_ts::TsLit::Raw("0n".to_string())),
        )
    };
    let abs = cond_expr(
        neg(),
        TsExpr::Unary {
            op: TsUnaryOp::Neg,
            expr: Box::new(ident("c")),
        },
        ident("c"),
    );
    // `abs.toString().padStart(s + 1, "0")`: at least one integer digit.
    let padded = method_call(
        method_call(crate::ts_build::paren(abs), "toString", vec![]),
        "padStart",
        vec![
            binary(TsBinaryOp::Add, ident("s"), crate::ts_build::num_lit(1)),
            str_lit("0"),
        ],
    );
    let p = || ident("p");
    let cut = || binary(TsBinaryOp::Sub, member(p(), "length"), ident("s"));
    let with_point = cat(
        cat(
            method_call(p(), "slice", vec![crate::ts_build::num_lit(0), cut()]),
            str_lit("."),
        ),
        method_call(p(), "slice", vec![cut()]),
    );
    let digits = cond_expr(
        binary(
            TsBinaryOp::GreaterThan,
            ident("s"),
            crate::ts_build::num_lit(0),
        ),
        with_point,
        p(),
    );
    let text = cat(
        cat(
            cond_expr(neg(), str_lit("-"), str_lit("")),
            crate::ts_build::paren(digits),
        ),
        str_lit("d"),
    );
    TsStmt::decl(
        TsDecl::Function {
            name: SHOW_DECIMAL.to_string(),
            generics: Vec::new(),
            params: vec![
                TsParam::new("c".to_string(), Some(TsType::named("bigint"))),
                TsParam::new("s".to_string(), Some(TsType::named("number"))),
            ],
            return_type: Some(TsType::named("string")),
            body: vec![const_("p", padded), ret(text)],
            is_async: false,
            inline: false,
        },
        None,
    )
    // #5283: no `.bynk` source stands behind this helper, and it runs only when a contract fails.
    .unmapped()
}

/// The module-private printer, as one declaration.
fn contract_show_helper() -> TsStmt {
    let cat = |l, r| binary(TsBinaryOp::Add, l, r);
    let num = |n: usize| crate::ts_build::num_lit(n);
    let v = || ident("v");
    let o = || ident("o");
    let json = |x: TsExpr| method_call(ident("globalThis.JSON"), "stringify", vec![x]);
    let joined = |items: TsExpr| method_call(items, "join", vec![str_lit(",")]);

    // `[...v].map((e) => ({ key: e[0], value: e[1] }))`: a map's entries as records.
    let entry = block_arrow(
        vec![TsParam::new(
            "e".to_string(),
            Some(TsType::named("readonly unknown[]")),
        )],
        false,
        vec![ret(TsExpr::object(vec![
            ("key".to_string(), index(ident("e"), num(0))),
            ("value".to_string(), index(ident("e"), num(1))),
        ]))],
    );
    let map_entries = method_call(TsExpr::array(vec![spread(v())]), "map", vec![entry]);

    // `keys.map((k) => k + ": " + __bynkShow(o[k]))`: a record's fields.
    let field = block_arrow(
        vec![TsParam::new("k".to_string(), Some(TsType::named("string")))],
        false,
        vec![ret(cat(
            cat(ident("k"), str_lit(": ")),
            show(index(o(), ident("k"))),
        ))],
    );
    let record = cat(
        cat(
            str_lit("{ "),
            method_call(
                method_call(ident("keys"), "map", vec![field]),
                "join",
                vec![str_lit(", ")],
            ),
        ),
        str_lit(" }"),
    );

    // `o.tag + "(" + keys.filter((k) => k !== "tag").map((k) => k + ": " + __bynkShow(o[k])).join(", ") + ")"`:
    // a variant with a payload, in Bynk's own syntax.
    let not_tag = block_arrow(
        vec![TsParam::new("k".to_string(), Some(TsType::named("string")))],
        false,
        vec![ret(strict_neq(ident("k"), str_lit("tag")))],
    );
    let named = block_arrow(
        vec![TsParam::new("k".to_string(), Some(TsType::named("string")))],
        false,
        vec![ret(cat(
            cat(
                // A payload field named `tag` lives under `$tag` in memory (#1653).
                cond_expr(
                    strict_eq(ident("k"), str_lit("$tag")),
                    str_lit("tag"),
                    ident("k"),
                ),
                str_lit(": "),
            ),
            show(index(o(), ident("k"))),
        ))],
    );
    let payload = method_call(
        method_call(
            method_call(ident("keys"), "filter", vec![not_tag]),
            "map",
            vec![named],
        ),
        "join",
        vec![str_lit(", ")],
    );
    let variant = cat(
        cat(cat(member(o(), "tag"), str_lit("(")), payload),
        str_lit(")"),
    );

    let object_branch = block(vec![
        const_("o", as_expr(v(), TsType::named("Record<string, unknown>"))),
        const_(
            "keys",
            method_call(ident("globalThis.Object"), "keys", vec![o()]),
        ),
        // A `Decimal` is `{ coefficient: bigint, scale: number }` (an `Int` is a `bigint`, so a record
        // with an `Int` field named `scale` is not one).
        if_return(
            and_expr(
                and_expr(
                    is_typeof(member(o(), "coefficient"), "bigint"),
                    is_typeof(member(o(), "scale"), "number"),
                ),
                keys_len(2),
            ),
            call(
                ident(SHOW_DECIMAL),
                vec![member(o(), "coefficient"), member(o(), "scale")],
            ),
        ),
        if_return(
            and_expr(is_typeof(member(o(), "tag"), "string"), keys_len(1)),
            member(o(), "tag"),
        ),
        if_return(
            and_expr(
                and_expr(or_expr(has_tag("Ok"), has_tag("Some")), keys_len(2)),
                has_key("value"),
            ),
            wrapped(cat(member(o(), "tag"), str_lit("(")), member(o(), "value")),
        ),
        if_return(
            and_expr(and_expr(has_tag("Err"), keys_len(2)), has_key("error")),
            wrapped(str_lit("Err("), member(o(), "error")),
        ),
        if_return(is_typeof(member(o(), "tag"), "string"), variant),
        if_return(keys_len(0), str_lit("{}")),
        ret(record),
    ]);

    let body = vec![
        if_return(is_typeof(v(), "string"), json(v())),
        if_return(
            is_typeof(v(), "bigint"),
            call(ident("globalThis.String"), vec![v()]),
        ),
        if_return(
            method_call(ident("globalThis.Array"), "isArray", vec![v()]),
            cat(
                cat(
                    str_lit("["),
                    joined(method_call(v(), "map", vec![ident(SHOW)])),
                ),
                str_lit("]"),
            ),
        ),
        if_return(
            binary(TsBinaryOp::InstanceOf, v(), ident("globalThis.Set")),
            cat(
                cat(str_lit("Set.of("), show(TsExpr::array(vec![spread(v())]))),
                str_lit(")"),
            ),
        ),
        if_return(
            binary(TsBinaryOp::InstanceOf, v(), ident("globalThis.Map")),
            cat(cat(str_lit("Map.of("), show(map_entries)), str_lit(")")),
        ),
        // `Bytes` as the constructor call that builds it, as the test runtime prints one.
        if_return(
            binary(TsBinaryOp::InstanceOf, v(), ident("globalThis.Uint8Array")),
            cat(
                cat(
                    str_lit("Bytes.fromHex(\""),
                    method_call(
                        method_call(ident("globalThis.Array"), "from", vec![v(), hex_byte()]),
                        "join",
                        vec![str_lit("")],
                    ),
                ),
                str_lit("\")"),
            ),
        ),
        // A plain object only: a class instance (a `Secret`) falls through to `String(v)`,
        // which is its own `toString` (`<secret>`), as the test runtime's printer does.
        if_(
            and_expr(
                and_expr(
                    strict_neq(v(), crate::ts_build::null_lit()),
                    is_typeof(v(), "object"),
                ),
                strict_eq(
                    method_call(ident("globalThis.Object"), "getPrototypeOf", vec![v()]),
                    member(ident("globalThis.Object"), "prototype"),
                ),
            ),
            object_branch,
        ),
        ret(call(ident("globalThis.String"), vec![v()])),
    ];
    TsStmt::decl(
        TsDecl::Function {
            name: SHOW.to_string(),
            generics: Vec::new(),
            params: vec![TsParam::new(
                "v".to_string(),
                Some(TsType::named("unknown")),
            )],
            return_type: Some(TsType::named("string")),
            body,
            is_async: false,
            inline: false,
        },
        None,
    )
    // #5283: no `.bynk` source stands behind this helper, and it runs only when a contract fails.
    .unmapped()
}

#[cfg(test)]
mod tests {
    use super::contract_show_helpers;

    fn printed() -> String {
        let mut program = bynk_ts::TsProgram::new();
        for stmt in contract_show_helpers() {
            program.push(stmt);
        }
        bynk_ts::print(&program, "t.bynk", "", "t.ts").text
    }

    /// #1653: a payload field named `tag` lives under `$tag` in memory and prints as `tag`.
    #[test]
    fn a_payload_field_named_tag_prints_under_its_bynk_name() {
        let ts = printed();
        assert!(ts.contains("k === \"$tag\" ? \"tag\" : k"), "{ts}");
    }

    /// #5228 (the #5233 review nit): the wrapper variants need exactly their one payload key, as the
    /// test runtime's printer requires, so `Ok` with some other key prints as a variant with fields.
    #[test]
    fn ok_some_and_err_need_their_one_payload_key() {
        let ts = printed();
        assert!(
            ts.contains(
                "(o.tag === \"Ok\" || o.tag === \"Some\") && keys.length === 2 && keys.includes(\"value\")"
            ),
            "{ts}"
        );
        assert!(
            ts.contains("o.tag === \"Err\" && keys.length === 2 && keys.includes(\"error\")"),
            "{ts}"
        );
    }

    /// #5228: a `Decimal` prints as its literal and a `Bytes` as the constructor call that builds it,
    /// not as `{"coefficient":120,"scale":2}` and `0,255,7`.
    #[test]
    fn a_decimal_and_a_bytes_print_as_bynk_writes_them() {
        let ts = printed();
        assert!(
            ts.contains("typeof o.coefficient === \"bigint\" && typeof o.scale === \"number\" && keys.length === 2"),
            "{ts}"
        );
        assert!(
            ts.contains("return __bynkShowDecimal(o.coefficient, o.scale);"),
            "{ts}"
        );
        assert!(
            ts.contains("function __bynkShowDecimal(c: bigint, s: number): string"),
            "{ts}"
        );
        assert!(ts.contains("v instanceof globalThis.Uint8Array"), "{ts}");
        assert!(ts.contains("\"Bytes.fromHex(\\\"\""), "{ts}");
    }
}
