//! #5335 (back-half paydown 3.1): the bounded `…With` fan-out lowering (`lower_list/pool.rs`),
//! asserted on the TypeScript expression it returns rather than through a whole-file golden.
//!
//! Each test names the line of `positive/3968_par_options/expected/demo/fan.ts` it duplicates.
//! That golden stays as the end-to-end shape; slice 3.3 decides, by Q6, whether it can be thinned.
//! The lowering needs `consumes bynk { ParOptions }`, which a single-file `bynk-emit` test cannot
//! resolve, so it runs over the driver's in-memory pipeline.

#[path = "../support/emit_pipeline.rs"]
mod emit_pipeline;
use emit_pipeline::emit_project;

/// The emitted `demo/fan.ts` of a context with one service whose `on call` body is `call`.
fn emitted(ret: &str, call: &str) -> String {
    let src = format!(
        "context demo.fan\n\nconsumes bynk {{ ParOptions }}\n\nconst WIDTH: Int = 4\n\n\
         fn check(id: Int) -> Result[Int, String] {{\n\tif id > 2 {{ Err(\"big\") }} else {{ Ok(id) }}\n}}\n\n\
         service s {{\n\ton call(ids: List[Int], width: Int) -> Effect[{ret}] by Caller {{\n\t\t{call}\n\t}}\n}}\n"
    );
    emit_project(
        &[("demo/fan.bynk", &src)],
        bynk_check::project_model::BuildTarget::Bundle,
    )
    .text("demo/fan.ts")
    .to_string()
}

/// `parTraverseWith` is the plain traversal with the pool in place of `__bynkSettleAll`, and the
/// limit read off the options record (fan.ts line 16).
#[test]
fn par_traverse_with_awaits_the_pool_over_a_literal_limit() {
    let ts = emitted(
        "List[Int]",
        "ids.parTraverseWith((id: Int) => Effect.pure(id * 10), ParOptions { limit: 2 })",
    );
    assert!(
        ts.contains("return (async (__xs: readonly number[]) => await __bynkSettlePool(__xs.map((__x: number) => () => (async (id: number) => globalThis.Promise.resolve(__bynkIntMul(id, 10)))(__x)), ({ limit: 2 }).limit))(ids);"),
        "{ts}"
    );
    assert!(
        ts.contains("import { __bynkSettlePool } from \"../__bynk_runtime/settle.js\";"),
        "{ts}"
    );
}

/// A limit that is a constant lowers to its call, read through the same member (fan.ts line 22).
#[test]
fn a_constant_limit_is_read_through_the_same_member() {
    let ts = emitted(
        "List[Int]",
        "ids.parTraverseWith((id: Int) => Effect.pure(id * 10), ParOptions { limit: WIDTH })",
    );
    assert!(ts.contains("({ limit: WIDTH() }).limit))(ids);"), "{ts}");
}

/// `parForEachWith` discards the results: a block that awaits the pool as a statement (fan.ts
/// line 29).
#[test]
fn par_for_each_with_awaits_the_pool_as_a_statement() {
    let ts = emitted(
        "()",
        "ids.parForEachWith((id: Int) => Effect.pure(()), ParOptions { limit: 3 })",
    );
    assert!(
        ts.contains("await __bynkSettlePool(__xs.map((__x: number) => () => (async (id: number) => globalThis.Promise.resolve(undefined))(__x)), ({ limit: 3 }).limit);"),
        "{ts}"
    );
}

/// Only the `Try` form stops on the first `Err`: its pool call alone takes the third `true`
/// argument (fan.ts lines 36 and 43).
#[test]
fn only_the_try_form_asks_the_pool_to_stop_on_err() {
    let try_ts = emitted(
        "Result[List[Int], String]",
        "ids.parTraverseTryWith((id: Int) => Effect.pure(check(id)), ParOptions { limit: width })",
    );
    assert!(
        try_ts.contains("const __rs = await __bynkSettlePool(__xs.map((__x: number) => () => (async (id: number) => globalThis.Promise.resolve(check(id)))(__x)), ({ limit: width }).limit, true);"),
        "{try_ts}"
    );
    let all_ts = emitted(
        "List[Result[Int, String]]",
        "ids.parTraverseAllWith((id: Int) => Effect.pure(check(id)), ParOptions { limit: width })",
    );
    assert!(
        all_ts.contains("({ limit: width }).limit))(ids);"),
        "{all_ts}"
    );
    assert!(!all_ts.contains(".limit, true)"), "{all_ts}");
}
