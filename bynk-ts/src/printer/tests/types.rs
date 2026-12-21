//! TypeScript types.

use crate::printer::print_type;
use crate::program::{TsExpr, TsMappedModifier, TsParam, TsType, TsTypeMember};

/// P7.9 (#1315): `TsType::Array`'s new `readonly` modifier — the shape
/// every `List`/`Query` element type `bynk-emit`'s `ts_type_ref*`/
/// `ts_ty` families build (`readonly T[]`), which `TsType::array`'s own
/// `readonly: false` default cannot represent.
#[test]
fn print_type_renders_a_readonly_array() {
    assert_eq!(
        print_type(&TsType::readonly_array(TsType::named("Order"))),
        "readonly Order[]"
    );
    assert_eq!(
        print_type(&TsType::array(TsType::named("Order"))),
        "Order[]"
    );
}

/// A readonly array, function, union or intersection element is
/// parenthesised before `[]`; a bare `readonly readonly T[][]` is TS1354.
#[test]
fn print_type_parenthesises_a_non_postfix_safe_array_element() {
    let order = || TsType::named("Order");
    assert_eq!(
        print_type(&TsType::readonly_array(TsType::readonly_array(order()))),
        "readonly (readonly Order[])[]"
    );
    assert_eq!(
        print_type(&TsType::readonly_array(TsType::array(order()))),
        "readonly Order[][]"
    );
    assert_eq!(
        print_type(&TsType::readonly_array(TsType::Fn {
            rest: false,
            names: vec![],
            params: vec![order()],
            ret: Box::new(order()),
        })),
        "readonly ((a0: Order) => Order)[]"
    );
    assert_eq!(
        print_type(&TsType::array(TsType::Union {
            members: vec![order(), TsType::named("null")],
            multiline: false,
        })),
        "(Order | null)[]"
    );
    assert_eq!(
        print_type(&TsType::array(TsType::Intersection(vec![
            order(),
            TsType::named("Tagged"),
        ]))),
        "(Order & Tagged)[]"
    );
}

/// The mapped type, with each of its three `readonly` forms.
#[test]
fn print_type_renders_a_mapped_type_with_each_readonly_modifier() {
    let mapped = || {
        TsType::mapped(
            "K",
            TsType::named("S"),
            TsType::indexed(TsType::named("S"), TsType::named("K")),
        )
    };
    assert_eq!(print_type(&mapped()), "{ [K in keyof S]: S[K] }");
    assert_eq!(
        print_type(&mapped().with_mapped_readonly(TsMappedModifier::Remove)),
        "{ -readonly [K in keyof S]: S[K] }"
    );
    assert_eq!(
        print_type(&mapped().with_mapped_readonly(TsMappedModifier::Add)),
        "{ +readonly [K in keyof S]: S[K] }"
    );
}

/// `keyof` binds tighter than a union, so a union operand is parenthesised.
#[test]
fn print_type_parenthesises_a_union_under_keyof() {
    let ty = TsType::mapped(
        "P",
        TsType::union(vec![TsType::named("A"), TsType::named("B")]),
        TsType::named("unknown"),
    );
    assert_eq!(print_type(&ty), "{ [P in keyof (A | B)]: unknown }");
}

/// `typeof x` in type position, bare under `keyof` and parenthesised before an
/// index: the shape the agent rehydration check writes through.
#[test]
fn print_type_renders_typeof_and_indexed_access() {
    let of_s = || TsType::type_of(TsExpr::Ident("s".to_string()));
    assert_eq!(print_type(&of_s()), "typeof s");
    assert_eq!(
        print_type(&TsType::indexed(of_s(), TsType::string_literal("n"))),
        "(typeof s)[\"n\"]"
    );
    assert_eq!(
        print_type(
            &TsType::mapped("K", of_s(), TsType::indexed(of_s(), TsType::named("K")),)
                .with_mapped_readonly(TsMappedModifier::Remove)
        ),
        "{ -readonly [K in keyof typeof s]: (typeof s)[K] }"
    );
    assert_eq!(
        print_type(&TsType::type_of(TsExpr::Member {
            object: Box::new(TsExpr::Ident("a".to_string())),
            property: "b".to_string(),
        })),
        "typeof a.b"
    );
}

/// An indexed access on a named type is bare, and a string literal type escapes
/// as a string literal does.
#[test]
fn print_type_renders_an_indexed_access_on_a_named_type() {
    assert_eq!(
        print_type(&TsType::indexed(
            TsType::named("S"),
            TsType::string_literal("a\"b"),
        )),
        "S[\"a\\\"b\"]"
    );
    assert_eq!(
        print_type(&TsType::indexed(
            TsType::union(vec![TsType::named("A"), TsType::named("B")]),
            TsType::named("K"),
        )),
        "(A | B)[K]"
    );
}

/// `TsType::Paren` always prints its parentheses, around whatever it holds (the thunk
/// type a `Query` annotation is written as), and an array of it is not parenthesised
/// again.
#[test]
fn print_type_renders_a_parenthesised_type() {
    let thunk = TsType::Fn {
        rest: false,
        names: vec![],
        params: vec![],
        ret: Box::new(TsType::named("T")),
    };
    assert_eq!(print_type(&TsType::paren(thunk.clone())), "(() => T)");
    assert_eq!(
        print_type(&TsType::array(TsType::paren(thunk))),
        "(() => T)[]"
    );
    assert_eq!(print_type(&TsType::paren(TsType::named("A"))), "(A)");
}

/// An integer literal type indexes a tuple type: `Parameters<typeof f>[0]`.
#[test]
fn print_type_renders_a_number_literal_index() {
    assert_eq!(print_type(&TsType::number_literal(7)), "7");
    let params = TsType::named_with_args(
        "Parameters",
        vec![TsType::type_of(TsExpr::Ident("f".to_string()))],
    );
    assert_eq!(
        print_type(&TsType::indexed(params, TsType::number_literal(0))),
        "Parameters<typeof f>[0]"
    );
}

/// P7.9 (#1315): `TsType::Fn`'s zero-`params` form — the query-thunk
/// wrapper shape, `bynk-emit`'s own `(() => readonly T[])`.
#[test]
fn print_type_renders_a_zero_param_function_type() {
    let ty = TsType::Fn {
        rest: false,
        names: vec![],
        params: vec![],
        ret: Box::new(TsType::readonly_array(TsType::named("Order"))),
    };
    assert_eq!(print_type(&ty), "() => readonly Order[]");
}

/// P7.9 (#1315): `TsType::Fn`'s real parametered form — positional
/// `a0`/`a1`/… names, matching `bynk-emit`'s own pre-P7.9 convention
/// exactly (TypeScript requires *some* name in function-type syntax).
#[test]
fn print_type_renders_a_parametered_function_type_with_positional_names() {
    let ty = TsType::Fn {
        rest: false,
        names: vec![],
        params: vec![TsType::named("string"), TsType::named("number")],
        ret: Box::new(TsType::named("void")),
    };
    assert_eq!(print_type(&ty), "(a0: string, a1: number) => void");
}

/// 1A.40c (#3996): `rest` makes the last parameter a rest parameter, `...name: T`, which the
/// agent method table's `(...bynkArgs: unknown[]) => unknown` needs; only the last one takes
/// the `...`, and `rest: false` is every other function type, unchanged.
#[test]
fn print_type_renders_a_rest_parameter_on_the_last_parameter_only() {
    let rest = TsType::Fn {
        rest: true,
        names: vec!["first".to_string(), "bynkArgs".to_string()],
        params: vec![
            TsType::named("string"),
            TsType::array(TsType::named("unknown")),
        ],
        ret: Box::new(TsType::named("unknown")),
    };
    assert_eq!(
        print_type(&rest),
        "(first: string, ...bynkArgs: unknown[]) => unknown"
    );
    let plain = TsType::Fn {
        rest: false,
        names: vec!["first".to_string(), "bynkArgs".to_string()],
        params: vec![
            TsType::named("string"),
            TsType::array(TsType::named("unknown")),
        ],
        ret: Box::new(TsType::named("unknown")),
    };
    assert_eq!(
        print_type(&plain),
        "(first: string, bynkArgs: unknown[]) => unknown"
    );
}

/// `TsType::Union`, added during review of #1315's own implementation —
/// a real gap `bynk-emit`'s `ts_ty` needed for a resolved multi-actor
/// sum (`Ty::ActorSum`), beyond the accepted proposal's own `readonly`/
/// `Fn` gap list. Members print `" | "`-joined, in order.
#[test]
fn print_type_renders_a_union_of_named_types() {
    let ty = TsType::union(vec![
        TsType::named("string"),
        TsType::named("number"),
        TsType::Object(vec![TsTypeMember::prop(
            "tag",
            TsType::named("\"literal\""),
        )]),
    ]);
    assert_eq!(print_type(&ty), "string | number | { tag: \"literal\" }");
}

/// `TsType::Fn` with names (1A.18b, #3719): `(acc: A, x: T) => A`; without
/// them the positional `a0, a1` form is unchanged, and a short list names
/// the leading parameters and numbers the rest.
#[test]
fn a_function_type_prints_its_names_when_it_has_them() {
    let named = TsType::Fn {
        rest: false,
        params: vec![TsType::named("A"), TsType::named("T")],
        names: vec!["acc".to_string(), "x".to_string()],
        ret: Box::new(TsType::named("A")),
    };
    assert_eq!(print_type(&named), "(acc: A, x: T) => A");
    let positional = TsType::Fn {
        rest: false,
        params: vec![TsType::named("A"), TsType::named("T")],
        names: vec![],
        ret: Box::new(TsType::named("A")),
    };
    assert_eq!(print_type(&positional), "(a0: A, a1: T) => A");
    assert_eq!(
        print_type(&TsType::readonly_array(named)),
        "readonly ((acc: A, x: T) => A)[]"
    );
}

#[test]
fn print_type_renders_an_optional_object_field() {
    let ty = TsType::Object(vec![
        TsTypeMember::optional_prop("env", TsType::named("unknown")),
        TsTypeMember::prop("name", TsType::named("string")),
    ]);
    assert_eq!(print_type(&ty), "{ env?: unknown; name: string }");
}

/// #1323's own real gap: a `Method` member of a type-position object
/// literal (no body), alongside a `readonly` property.
#[test]
fn print_type_renders_a_readonly_field_and_a_method_signature() {
    let ty = TsType::Object(vec![
        TsTypeMember::readonly_prop("cron", TsType::named("string")),
        TsTypeMember::method("ack", vec![], TsType::named("void")),
        TsTypeMember::method(
            "waitUntil",
            vec![TsParam::new(
                "promise".to_string(),
                Some(TsType::named_with_args(
                    "Promise",
                    vec![TsType::named("unknown")],
                )),
            )],
            TsType::named("void"),
        ),
    ]);
    assert_eq!(
        print_type(&ty),
        "{ readonly cron: string; ack(): void; waitUntil(promise: Promise<unknown>): void }"
    );
}

/// #1323's own real gap: `TsTypeMember::Index` — `workers_entry.rs`'s
/// own `args as { [k: string]: JsonValue }`, textually distinct from
/// the semantically-equivalent `Record<string, JsonValue>`.
#[test]
fn print_type_renders_an_index_signature() {
    let ty = TsType::Object(vec![TsTypeMember::index(
        "k",
        TsType::named("string"),
        TsType::named("JsonValue"),
    )]);
    assert_eq!(print_type(&ty), "{ [k: string]: JsonValue }");
}

/// #1339's own real gap: `emit_refined_type`'s own branded-type alias,
/// `{base} & { readonly __brand: "..." }`, has no representation among
/// `Named`/`Array`/`Object`/`Fn`/`Union` — mirrors `Union`'s own single-
/// line, ` & `-joined shape exactly.
#[test]
fn print_type_renders_an_intersection() {
    let ty = TsType::intersection(vec![
        TsType::named("string"),
        TsType::Object(vec![TsTypeMember::readonly_prop(
            "__brand",
            TsType::named("\"Order\""),
        )]),
    ]);
    assert_eq!(print_type(&ty), "string & { readonly __brand: \"Order\" }");
}

/// #1339's own real gap: `emit_sum_type`'s own multi-line discriminated
/// union — a leading `|` on every line except the first (which gets
/// equivalent spacing instead, matching the pre-conversion `writeln!`
/// code's own `let pipe = if i == 0 { " " } else { "|" };` exactly), no
/// trailing newline or `;` of its own (the caller, `TsDecl::TypeAlias`'s
/// own render arm, owns both).
#[test]
fn print_type_renders_a_multiline_union() {
    let ty = TsType::multiline_union(vec![
        TsType::Object(vec![TsTypeMember::readonly_prop(
            "tag",
            TsType::named("\"a\""),
        )]),
        TsType::Object(vec![
            TsTypeMember::readonly_prop("tag", TsType::named("\"b\"")),
            TsTypeMember::readonly_prop("value", TsType::named("number")),
        ]),
    ]);
    assert_eq!(
        print_type(&ty),
        "    { readonly tag: \"a\" }\n  | { readonly tag: \"b\"; readonly value: number }"
    );
}
