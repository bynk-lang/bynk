//! Source-map decode goldens (debugging track, slice 1; ADR 0103).
//!
//! Rather than commit opaque VLQ blobs, these tests compile a fixture, decode
//! the emitted `.ts.map`, and assert the *named* source→generated line pairs the
//! slice-0 spike fixed — the only golden form a reviewer can actually read. The
//! load-bearing claim is ADR 0103 D2 (nearest-enclosing statement): the `?`
//! `Err`-guard and the `match` `case` lines map back to their enclosing
//! statement, so a source-map-aware stepper coalesces the lowered expansion.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

/// Compile a single-commons fixture and return `(generated_ts, source_map_json)`
/// for its `reps.ts`. Each call uses its own temp dir — the tests run in parallel,
/// so a shared dir would race (one test's cleanup deletes another's input).
fn compile_reps(source: &str) -> (String, String) {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("bynk_srcmap_{}_{unique}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("reps.bynk"), source).unwrap();

    let out =
        bynk_driver::project::compile_project(&bynk_testkit::compile_options_single(src.clone()))
            .map_err(bynk_driver::project::ProjectFailure::flatten)
            .unwrap_or_else(|e| panic!("compile failed: {e:?}"));

    let main_path = Path::new("reps.ts");
    let ts = out
        .artefacts
        .docs
        .get(main_path)
        .expect("reps.ts in output")
        .text();
    let map = out
        .artefacts
        .docs
        .get(&bynk_driver::project::sibling_path(main_path, "map"))
        .expect("reps.ts carries a source map")
        .text();
    let _ = std::fs::remove_dir_all(&dir);
    (ts, map)
}

/// #1352: like [`compile_reps`], but with the dev/test contract call-site
/// guard on (`CompileOptions::contracts(true)`, DECISION J — off by default,
/// `compile_options_single`'s own `contracts: false`) — the one real branch
/// `emit_free_fn`'s own source-map fix (#1352) left untested by every other
/// test in this file: `emit_contract_guarded_body` lowers its own body into
/// the SAME `body_text`/`merge` machinery, nested one IIFE deeper.
fn compile_reps_with_contracts(source: &str) -> (String, String) {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "bynk_srcmap_contracts_{}_{unique}",
        std::process::id()
    ));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("reps.bynk"), source).unwrap();

    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(src.clone()).contracts(true),
    )
    .map_err(bynk_driver::project::ProjectFailure::flatten)
    .unwrap_or_else(|e| panic!("compile failed: {e:?}"));

    let main_path = Path::new("reps.ts");
    let ts = out
        .artefacts
        .docs
        .get(main_path)
        .expect("reps.ts in output")
        .text();
    let map = out
        .artefacts
        .docs
        .get(&bynk_driver::project::sibling_path(main_path, "map"))
        .expect("reps.ts carries a source map")
        .text();
    let _ = std::fs::remove_dir_all(&dir);
    (ts, map)
}

/// Decode the `mappings` string into `gen_line0 -> Some(src_line0)`, for the
/// one-segment-per-line maps the builder emits.
fn decode(mappings: &str) -> Vec<Option<i64>> {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let dec = |s: &str| -> Vec<i64> {
        let mut out = Vec::new();
        let (mut shift, mut acc) = (0i64, 0i64);
        for &c in s.as_bytes() {
            let d = B64.iter().position(|&b| b == c).unwrap() as i64;
            acc += (d & 0b11111) << shift;
            if d & 0b100000 != 0 {
                shift += 5;
            } else {
                out.push(if acc & 1 == 1 { -(acc >> 1) } else { acc >> 1 });
                shift = 0;
                acc = 0;
            }
        }
        out
    };
    let mut src_line = 0i64;
    let mut lines = Vec::new();
    for seg in mappings.split(';') {
        if seg.is_empty() {
            lines.push(None);
            continue;
        }
        src_line += dec(seg)[2]; // [genCol, srcIdx, srcLineDelta, srcCol]
        lines.push(Some(src_line));
    }
    lines
}

fn extract_field<'a>(json: &'a str, key: &str) -> &'a str {
    let k = format!("\"{key}\":\"");
    let start = json.find(&k).expect("key present") + k.len();
    let rest = &json[start..];
    &rest[..rest.find('"').unwrap()]
}

/// The generated line (0-based) of the first line containing `needle`.
fn gen_line_of(ts: &str, needle: &str) -> usize {
    ts.lines()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no generated line contains {needle:?}\n{ts}"))
}

/// Every generated line containing `needle` (0-based), in order.
fn gen_lines_of(ts: &str, needle: &str) -> Vec<usize> {
    ts.lines()
        .enumerate()
        .filter(|(_, l)| l.contains(needle))
        .map(|(i, _)| i)
        .collect()
}

const FIXTURE: &str = "commons reps {
  type Reps = Int where InRange(1, 100)

  fn total(warmup: Int, working: Int) -> Result[Int, ValidationError] {
    let w = Reps.of(warmup)?
    let k = Reps.of(working)?
    Ok(w + k)
  }

  fn describe(warmup: Int, working: Int) -> String {
    let outcome = total(warmup, working)
    match outcome {
      Ok(n) => \"valid plan\"
      Err(e) => \"invalid plan\"
    }
  }
}
";

#[test]
fn map_is_valid_v3_with_embedded_source() {
    let (_ts, map) = compile_reps(FIXTURE);
    assert!(map.contains("\"version\":3"), "v3 header: {map}");
    // v0.72: the map `source` is the file's absolute path (forward-slashed), so an
    // editor breakpoint on the real `.bynk` binds — hence a suffix check, not an
    // exact relative match.
    assert!(
        map.contains("/reps.bynk\"]"),
        "sources ends in /reps.bynk: {map}"
    );
    // sourcesContent embeds the .bynk for dev/test fidelity (ADR 0103 D6). The
    // fixture line has no quotes, so it appears verbatim inside the JSON array.
    assert!(
        map.contains("\"sourcesContent\":["),
        "has sourcesContent array"
    );
    assert!(
        map.contains("let w = Reps.of(warmup)?"),
        "sourcesContent embeds the .bynk source"
    );
}

#[test]
fn question_propagation_anchors_to_its_let_statement() {
    // ADR 0103 D2: the `?` lowers to temp / Err-guard / unwrap — all three
    // generated lines must map back to the single `let` source line, so stepping
    // sees one source step, not a phantom stop on the guard. (Spike: 8→3.)
    let (ts, map) = compile_reps(FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped"));

    // Source (0-based): line 4 = `let w = Reps.of(warmup)?`, line 5 = `let k`.
    let guards = gen_lines_of(&ts, ".tag === \"Err\") return"); // both `?` guards
    assert_eq!(guards.len(), 2, "two `?` guards");
    assert_eq!(at(guards[0]), 4, "first `?` guard → `let w` source line");
    assert_eq!(at(guards[1]), 5, "second `?` guard → `let k` source line");

    // The unwrap binding shares the same source line as its guard.
    assert_eq!(at(gen_line_of(&ts, "const w = ")), 4);
    assert_eq!(at(gen_line_of(&ts, "const k = ")), 5);

    // The tail `Ok(w + k)` is source line 6. (Needle is specific: `return Ok(`
    // alone also matches the `Reps.of()` constructor's `return Ok(value …)`.)
    assert_eq!(at(gen_line_of(&ts, "return Ok(__bynkIntAdd(w, k))")), 6);
}

#[test]
fn match_arms_anchor_to_their_arm_source_line() {
    // ADR 0103 D2: each `match` arm's `case`/binding/`return` maps to that arm's
    // source line, so stepping a match walks arm-to-arm. (Spike: 13→6.)
    let (ts, map) = compile_reps(FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped"));

    // Source (0-based): 11 = `match outcome {`, 12 = `Ok(n) => …`, 13 = `Err(e) => …`.
    assert_eq!(
        at(gen_line_of(&ts, "switch (outcome.tag)")),
        11,
        "switch → match head"
    );
    assert_eq!(at(gen_line_of(&ts, "case \"Ok\":")), 12, "Ok case → Ok arm");
    assert_eq!(
        at(gen_line_of(&ts, "case \"Err\":")),
        13,
        "Err case → Err arm"
    );
}

#[test]
fn declarations_anchor_to_their_declaration() {
    // Signature lines map to the declaration's span (so a breakpoint on `fn`
    // binds at the function header).
    let (ts, map) = compile_reps(FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped"));

    assert_eq!(
        at(gen_line_of(&ts, "export function total")),
        3,
        "total → `fn total`"
    );
    assert_eq!(
        at(gen_line_of(&ts, "export function describe")),
        9,
        "describe → `fn describe`"
    );
}

const IIFE_FIXTURE: &str = "commons reps {
  fn compute(cond: Bool) -> Int {
    let a = 1
    let r = if cond {
      let y = 2
      y + 1
    } else {
      0
    }
    a + r
  }
}
";

#[test]
fn value_position_if_iife_does_not_corrupt_earlier_checkpoints() {
    // #4 review: `lower_if`'s value-position IIFE builds its `then`/`else`
    // branches into a local buffer (`iife`), spliced into the real output
    // only once fully built. Before `without_source_map`, `record_span` was
    // still called for statements inside that local buffer (e.g. `let y = 2`
    // / `y + 1` / the `else` arm's `0`) with an offset relative to *that*
    // buffer's own (small) length — but `to_v3` resolves every checkpoint's
    // generated line against the *final*, fully-emitted file's line table.
    // A small IIFE-local offset (tens of bytes) resolves there to whatever
    // line actually sits at that byte position in the real file — here, the
    // header comment / import lines, nowhere near the `if`. Confirmed by
    // reverting the fix locally: the header lines (0-4) came back mapped to
    // source lines 5 and 7 (`y + 1` and the `else` arm's `0`) instead of
    // staying unmapped, silently overriding whatever checkpoint correctly
    // belonged to those early lines. With recording suppressed for the
    // duration of the local buffer, they correctly stay unmapped instead.
    let (ts, map) = compile_reps(IIFE_FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));

    let header_end = gen_line_of(&ts, "export function compute");
    for (g, mapped) in lines.iter().enumerate().take(header_end) {
        assert_eq!(
            *mapped, None,
            "gen line {g} (before the function starts) must not be mapped to \
             a source line stolen from inside the IIFE:\n{ts}"
        );
    }

    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped"));
    // Source (0-based): line 2 = `let a = 1`, line 9 = `a + r`.
    assert_eq!(
        at(gen_line_of(&ts, "const a: number = ")),
        2,
        "`let a` keeps its own line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "return __bynkIntAdd(a, r)")),
        9,
        "the tail `a + r` keeps its own line"
    );
}

#[test]
fn value_position_if_iife_statements_map_to_their_own_lines() {
    // 1A.15 (Decision D of #3716): the IIFE's statements are mapped, where
    // before they inherited the `let r` line's checkpoint and a debugger
    // could not step through them one by one.
    let (ts, map) = compile_reps(IIFE_FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |needle: &str| {
        lines[gen_line_of(&ts, needle)].unwrap_or_else(|| panic!("{needle:?} unmapped\n{ts}"))
    };
    // Source (0-based): line 4 = `let y = 2`, line 5 = `y + 1`, line 7 = `0`.
    assert_eq!(at("const y: number = "), 4, "{ts}");
    assert_eq!(at("return __bynkIntAdd(y, 1)"), 5, "{ts}");
    assert_eq!(at("return 0"), 7, "{ts}");
}

const LAMBDA_FIXTURE: &str = "commons reps {
  fn run() -> Int {
    let f = (x: Int) => {
      let y = x * 2
      y + 1
    }
    f(3)
  }
}
";

/// The inspector test of 1A.15 (Decision D of #3716): `bynk test --inspect`
/// steps into a lambda body, because each of its statements maps to its own
/// source line. Before, a lambda body was lowered with its checkpoints
/// suppressed, so every line of it belonged to the statement holding the
/// lambda (source line 2) and a debugger skipped the body in one step.
#[test]
fn a_lambda_body_steps_through_its_own_source_lines() {
    let (ts, map) = compile_reps(LAMBDA_FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |needle: &str| {
        lines[gen_line_of(&ts, needle)].unwrap_or_else(|| panic!("{needle:?} unmapped\n{ts}"))
    };
    // Source (0-based): line 2 = `let f = ...`, line 3 = `let y`, line 4 = `y + 1`,
    // line 6 = `f(3)`.
    assert_eq!(at("const f = "), 2, "{ts}");
    assert_eq!(at("const y = "), 3, "{ts}");
    assert_eq!(at("return __bynkIntAdd(y, 1)"), 4, "{ts}");
    assert_eq!(at("return f(3)"), 6, "{ts}");
}

const LIST_MAP_LAMBDA_FIXTURE: &str = "commons reps {
  fn run(xs: List[Int]) -> List[Int] {
    xs.map((x) => {
      let y = x * 2
      y + 1
    })
  }
}
";

/// 1A.18a (#3719): a lambda passed to a list `.map(...)` stepped as one line
/// while the list dispatcher was text. The call is now a node, so each of the
/// lambda's statements maps to its own Bynk line.
#[test]
fn a_lambda_passed_to_list_map_steps_through_its_own_source_lines() {
    let (ts, map) = compile_reps(LIST_MAP_LAMBDA_FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |needle: &str| {
        lines[gen_line_of(&ts, needle)].unwrap_or_else(|| panic!("{needle:?} unmapped\n{ts}"))
    };
    // Source (0-based): line 3 = `let y`, line 4 = `y + 1`.
    assert_eq!(at("const y = "), 3, "{ts}");
    assert_eq!(at("return __bynkIntAdd(y, 1)"), 4, "{ts}");
}

/// #1359: like [`compile_reps`], but for a `context`-rooted fixture (a
/// `capability`/`provides` pair can't live in a bare `commons` at all —
/// `emit_capability`'s own #1358 test hit the identical constraint) —
/// `compile_options_single` still discovers it fine, the file just needs to
/// be named after the CONTEXT, not a `commons`.
fn compile_reps_context(source: &str) -> (String, String) {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "bynk_srcmap_context_{}_{unique}",
        std::process::id()
    ));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("reps.bynk"), source).unwrap();

    let out =
        bynk_driver::project::compile_project(&bynk_testkit::compile_options_single(src.clone()))
            .map_err(bynk_driver::project::ProjectFailure::flatten)
            .unwrap_or_else(|e| panic!("compile failed: {e:?}"));

    let main_path = Path::new("reps.ts");
    let ts = out
        .artefacts
        .docs
        .get(main_path)
        .expect("reps.ts in output")
        .text();
    let map = out
        .artefacts
        .docs
        .get(&bynk_driver::project::sibling_path(main_path, "map"))
        .expect("reps.ts carries a source map")
        .text();
    let _ = std::fs::remove_dir_all(&dir);
    (ts, map)
}

const PROVIDER_FIXTURE: &str = "context reps {
  capability Calc {
    fn double(n: Int) -> Int
    fn triple(n: Int) -> Effect[Int]
  }

  provides Calc = SimpleCalc {
    fn double(n: Int) -> Int {
      let doubled = n * 2
      doubled
    }

    fn triple(n: Int) -> Effect[Int] {
      let tripled = n * 3
      tripled
    }
  }
}
";

#[test]
fn provider_op_body_keeps_its_own_statement_lines() {
    // #1359: emit_provider's own per-op method bodies now go through the
    // same local-sub-builder-then-merge pattern #1352/#1353 established for
    // emit_free_fn/emit_contract_guarded_body -- applied once per method
    // instead of once per function, since the whole class's own wrapper
    // stays hand-written but each method is a real, individually-printed
    // TsClassMethod fragment. Regressing to a direct-into-out (or a
    // wrongly-based local buffer) lowering would collapse `double`'s own
    // body statements toward whatever offset the buffer's own length
    // happened to land on -- the same failure mode
    // `value_position_if_iife_does_not_corrupt_earlier_checkpoints`/
    // `contract_guarded_body_keeps_its_own_statement_lines` already pin for
    // the sibling cases.
    //
    // Review of #1360, finding 2: a SECOND op (`triple`, effectful, so
    // `is_async: true` gets a project-form assertion too) is the real edge
    // -- a single-op fixture can't catch a `base` that was hoisted or went
    // stale across loop iterations (each method's own `base` must be
    // recomputed from `out.len()` fresh, not reused from the first one),
    // since with only one method the class header already precedes the
    // body in `out` regardless.
    let (ts, map) = compile_reps_context(PROVIDER_FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped\n{ts}"));

    // Source (0-based): line 0 = `context reps {`, line 6 = `provides Calc = SimpleCalc {`,
    // line 8 = `let doubled = n * 2`, line 9 = `doubled`,
    // line 12 = `fn triple(n: Int) -> Effect[Int] {`,
    // line 13 = `let tripled = n * 3`, line 14 = `tripled`.
    assert_eq!(
        at(gen_line_of(&ts, "class SimpleCalc")),
        6,
        "the class header -> `provides Calc = SimpleCalc` source line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "const doubled = ")),
        8,
        "`let doubled` keeps its own line, not collapsed toward the class header"
    );
    assert_eq!(
        at(gen_line_of(&ts, "return doubled;")),
        9,
        "the tail `doubled` keeps its own line"
    );
    // #2280: each op's header anchors to its own `fn` line (7 and 12), not to
    // the class header or the previous op's last body line.
    assert_eq!(
        at(gen_line_of(&ts, "  double(n: number): number {")),
        7,
        "the first op's header -> its own `fn double` line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "async triple(")),
        12,
        "the second op's header -> its own `fn triple` line, not the first op's tail"
    );
    assert_eq!(
        at(gen_line_of(&ts, "const tripled = ")),
        13,
        "the second method's own `let tripled` keeps its own line, not the first method's `base`"
    );
    assert_eq!(
        at(gen_line_of(&ts, "return tripled;")),
        14,
        "the second method's own tail keeps its own line"
    );
    // #2280: the class's closing brace and the provider registration anchor to
    // the `provides` line, not the last op's final body line.
    assert_eq!(
        at(gen_line_of(&ts, "export const __SimpleCalcProvider")),
        6,
        "the registration -> the `provides` line"
    );
}

const SERVICE_FIXTURE: &str = "context reps {
  consumes bynk { Events }

  event Pinged = {
    n: Int,
  }

  service pinger {
    on call(n: Int) -> Effect[()] by Caller given Events {
      let doubled = n * 2
      Events.emit[Pinged](Pinged { n: doubled })
    }
  }

  service tripler {
    on call(n: Int) -> Effect[Int] by Caller {
      let tripled = n * 3
      tripled
    }
  }
}
";

const CLAIM_FIXTURE: &str = "context reps {
  consumes bynk { Idempotency, Claim }

  service ledger {
    on call(id: String) -> Effect[Result[String, String]] by Caller given Idempotency {
      let Claim.Claimed <- Idempotency.claim(id, 1.hour) else { Ok(\"duplicate\") }
      let tagged = \"\\(id)!\"
      if id == \"bad\" { Err(tagged) } else { Ok(tagged) }
    }
  }
}
";

/// 1A.15 review (#3757): a handler that claims runs its body inside the
/// claim-scope wrapper's `try { __r = await (async () => { … })(); }`, two
/// expression levels deep (`Assign` → `Await` → `Call` → `Arrow`). Its
/// checkpoints survive only through the printer's map threading into arrow
/// bodies, so each statement inside that closure must map to its own line.
#[test]
fn claim_scoped_handler_body_keeps_its_own_statement_lines() {
    let (ts, map) = compile_reps_context(CLAIM_FIXTURE);
    assert!(ts.contains("__r = await (async () => {"), "{ts}");
    let lines = decode(extract_field(&map, "mappings"));
    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped\n{ts}"));
    // Source (0-based): line 5 = the claim `let … else`, line 6 = `let tagged`,
    // line 7 = the `if`.
    assert_eq!(
        at(gen_line_of(&ts, "Idempotency.claim(__k")),
        5,
        "the claim call inside the closure keeps its own line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "const tagged = ")),
        6,
        "`let tagged` inside the claim closure keeps its own line"
    );
}

#[test]
fn service_handler_body_keeps_its_own_statement_lines_inside_the_events_iife() {
    // #1361: emit_service's own per-handler bodies were already using the
    // local-sub-builder-then-merge pattern correctly (unlike #1352/#1353's
    // own bugs) -- but converting the handler's own header/params to a real
    // TsObjectEntry::Method meant the body could no longer be spliced
    // directly; it's now captured as one opaque Raw blob NESTED inside the
    // events-emit IIFE wrapper (`const __result = await (async () => {
    // <body> })();`), needing a two-level offset (fragment-level, then
    // blob-internal) instead of the single-level one #1352/#1359/#1360
    // established. `pinger` specifically exercises `body_emits_directly`
    // (a real `Events.emit` call), the one real shape where the body's own
    // offset within the printed method is NOT simply "right after the
    // opening brace" -- it sits after the `const __events`/`const __result
    // = await (async () => {` prologue lines too. `tripler` (review of
    // #1362, finding 3) exercises the OTHER, more common branch --
    // `body_emits_directly == false`, `body_out_offset_in_raw == 0` -- which
    // had no direct source-map coverage: a regression there is silent (the
    // `if let` chain just stops matching and the mapping is dropped) rather
    // than loud, so it needs its own assertion, not just the emitting one.
    let (ts, map) = compile_reps_context(SERVICE_FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped\n{ts}"));

    // Source (0-based): line 0 = `context reps {`, line 8 = `on call(...)`,
    // line 9 = `let doubled = n * 2`, line 10 = `Events.emit[...]`.
    assert_eq!(
        at(gen_line_of(&ts, "const doubled = ")),
        9,
        "`let doubled` keeps its own line, not collapsed toward the events-IIFE prologue"
    );
    assert_eq!(
        at(gen_line_of(&ts, "__events.push(")),
        10,
        "the emit call's own lowered push keeps its own line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "const tripled = ")),
        16,
        "`tripler`'s own plain (non-emitting) handler body keeps its own line, not collapsed toward the method header"
    );

    // #2280: a handler's header and prologue anchor to its own `on call` line
    // (8 and 15, 0-based), not to the service declaration or the previous body.
    for (needle, line) in [
        ("async call(n: number, deps: { __events", 8),
        ("async call(n: number, deps: {}", 15),
    ] {
        let header = gen_line_of(&ts, needle);
        assert_eq!(
            at(header),
            line,
            "`{needle}` header maps to its own `on call` line"
        );
    }
    assert_eq!(
        at(gen_line_of(&ts, "const __events")),
        8,
        "`pinger`'s events prologue maps to its own `on call` line"
    );
    // What follows the last handler belongs to the service (`service tripler`,
    // line 14), not to `tripler`'s last body line.
    assert_eq!(
        at(gen_line_of(&ts, "export interface __RepsDeps")),
        14,
        "code after the last handler anchors to the service declaration"
    );
}

const CONTRACT_FIXTURE: &str = "commons reps {
  fn scale(n: Int) -> Int
  requires positive: n > 0
  ensures small: result < 1000
  {
    let doubled = n * 2
    doubled
  }
}
";

#[test]
fn contract_guarded_body_keeps_its_own_statement_lines() {
    // #1352: emit_contract_guarded_body's own body -- the branch emit_free_fn's
    // source-map fix must also cover -- lowers through the SAME body_smb/merge
    // machinery as the ordinary (unguarded) path, one IIFE deeper. Regressing
    // to the pre-#1352 direct-into-out lowering collapses every statement
    // inside `scale`'s own body toward whatever offset the isolated buffer's
    // own (small) length happened to land on in the real file -- exactly the
    // failure mode `value_position_if_iife_does_not_corrupt_earlier_checkpoints`
    // above already pins for the unguarded IIFE case, here for the guarded one.
    let (ts, map) = compile_reps_with_contracts(CONTRACT_FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped\n{ts}"));

    // Source (0-based): line 0 = `commons reps {`, line 1 = `fn scale(...)`,
    // line 5 = `let doubled = n * 2`, line 6 = `doubled`.
    assert_eq!(
        at(gen_line_of(&ts, "contract violated: precondition")),
        1,
        "precondition guard -> `fn scale` header line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "const doubled = ")),
        5,
        "`let doubled` keeps its own line, not collapsed toward the module header"
    );
    assert_eq!(
        at(gen_line_of(&ts, "return doubled;")),
        6,
        "the tail `doubled` keeps its own line"
    );
}

/// #5283: a contract guard's `__bynkShow` and `__bynkShowDecimal` are compiler-injected: no `.bynk` source
/// stands behind them and they run only when a contract fails. Their lines map to nothing, so a coverage
/// report does not count them against the declaration that precedes them (`type Note`), which no test can
/// cover.
#[test]
fn a_contract_guards_injected_helpers_map_to_no_source_line() {
    let src = "commons reps {
  type Note = { text: String }

  fn double(n: Int) -> Int
    ensures doubles: result == n * 2
  {
    n * 2
  }
}
";
    let (ts, map) = compile_reps_with_contracts(src);
    let lines = decode(extract_field(&map, "mappings"));
    let first = gen_line_of(&ts, "function __bynkShow(");
    let after = gen_line_of(&ts, "function double(");
    assert!(first < after, "the helpers come before the function\n{ts}");
    for (g, text) in ts.lines().enumerate().take(after).skip(first) {
        // The blank line before `double` belongs to no statement; every helper line is unmapped.
        if !text.trim().is_empty() {
            assert_eq!(lines[g], None, "helper line {g} maps to no source\n{ts}");
        }
    }
    // The declaration above them keeps its own line, and the function its own.
    let note = gen_line_of(&ts, "Note");
    assert_eq!(
        lines[note],
        Some(1),
        "`type Note` maps to its own line\n{ts}"
    );
    assert_eq!(
        lines[after],
        Some(3),
        "`fn double` still maps to its own header\n{ts}"
    );
}

/// #5283: the codec helpers a `Json.encode` target needs (`emit_json_codec_helpers`) are compiler-injected
/// too: they map to nothing, and the declaration above them keeps its own line.
#[test]
fn a_json_encode_targets_codec_helpers_map_to_no_source_line() {
    let src = "commons reps {
  type Note = { text: String }

  fn render(n: Note) -> String {
    Json.encode(n)
  }
}
";
    let (ts, map) = compile_reps(src);
    let lines = decode(extract_field(&map, "mappings"));
    let render = gen_line_of(&ts, "function render(");
    let first = gen_line_of(&ts, "function __serialise_Note(");
    assert!(render < first, "the codec helpers follow `render`\n{ts}");
    for (g, text) in ts.lines().enumerate().skip(first) {
        // Every line of a helper to the end of the module is unmapped; blank separators carry no mapping.
        if !text.trim().is_empty() {
            assert_eq!(
                lines[g], None,
                "codec helper line {g} maps to no source\n{ts}"
            );
        }
    }
    assert_eq!(
        lines[gen_line_of(&ts, "Note")],
        Some(1),
        "`type Note` keeps its own line\n{ts}"
    );
    assert_eq!(
        lines[render],
        Some(3),
        "`fn render` keeps its own header\n{ts}"
    );
}

/// #5283: an agent's `store` field is rehydrated by deserialisers `emit_boundary_helpers` injects (on the
/// bundle target as much as on Workers): they map to nothing, and the declaration above keeps its line.
#[test]
fn an_agent_store_fields_rehydration_helpers_map_to_no_source_line() {
    let src = "context reps

type Note = { text: String }

agent Shelf {
  key id: String
  store notes: Cell[Note] = Note { text: \"\" }

  on call put(n: Note) -> Effect[Note] {
    let _ <- notes.update((_) => n)
    n
  }
}
";
    let (ts, map) = compile_reps_context(src);
    let lines = decode(extract_field(&map, "mappings"));
    let helper = ts
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("function __") && l.contains("Note"))
        .map(|(i, _)| i)
        .unwrap_or_else(|| panic!("no Note codec helper\n{ts}"));
    let mapped_helpers: Vec<usize> = ts
        .lines()
        .enumerate()
        .filter(|(g, l)| *g >= helper && l.contains("function __") && l.contains("Note"))
        .map(|(g, _)| g)
        .collect();
    assert!(!mapped_helpers.is_empty());
    for g in mapped_helpers {
        assert_eq!(
            lines[g], None,
            "helper header line {g} maps to no source\n{ts}"
        );
    }
    assert_eq!(
        lines[gen_line_of(&ts, "Note")],
        Some(2),
        "`type Note` keeps its own line\n{ts}"
    );
}

/// Like [`compile_reps_context`], but compiled for the Workers target (only
/// mode `emit_ws_do_method`'s call site is reachable from at all — bundle
/// mode never hosts a `from websocket` `on open`'s connection in a DO), and
/// returning the workers-mode `handlers.ts` doc instead of a bundle's own
/// `<name>.ts`.
fn compile_chat_workers(source: &str) -> (String, String) {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "bynk_srcmap_ws_context_{}_{unique}",
        std::process::id()
    ));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("chat.bynk"), source).unwrap();

    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(src.clone())
            .target(bynk_driver::project::BuildTarget::Workers),
    )
    .map_err(bynk_driver::project::ProjectFailure::flatten)
    .unwrap_or_else(|e| panic!("compile failed: {e:?}"));

    let main_path = out
        .artefacts
        .docs
        .keys()
        .find(|p| {
            p.to_string_lossy()
                .replace('\\', "/")
                .ends_with("handlers.ts")
        })
        .unwrap_or_else(|| panic!("no handlers.ts in output"))
        .clone();
    let ts = out.artefacts.docs[&main_path].text();
    let map = out
        .artefacts
        .docs
        .get(&bynk_driver::project::sibling_path(&main_path, "map"))
        .expect("handlers.ts carries a source map")
        .text();
    let _ = std::fs::remove_dir_all(&dir);
    (ts, map)
}

const WS_DO_FIXTURE: &str = "context chat

type RoomId = opaque String
type UserId = opaque String
type ServerFrame = { text: String }
type ClientFrame = { text: String }

actor Participant { auth = Bearer(secret = \"AUTH_SECRET\"), identity = UserId }

service ChatGateway from websocket(in: ClientFrame, out: ServerFrame) {
  on open (roomId: RoomId) -> Effect[()] by user: Participant {
    let _ <- connection.send(ServerFrame { text: \"welcome\" })
    let _ <- Room(roomId).join(user.identity, connection)
    ()
  }

  on message (roomId: RoomId, frame: ClientFrame) -> Effect[()] by user: Participant {
    let _ <- Room(roomId).post(user.identity, frame.text)
    ()
  }

  on close (roomId: RoomId) -> Effect[()] by user: Participant {
    let _ <- Room(roomId).leave(user.identity)
    ()
  }
}

agent Room {
  key id: RoomId
  store members: Set[UserId]
  store conns: Map[UserId, Connection[ServerFrame]]

  on call join(u: UserId, conn: Connection[ServerFrame]) -> Effect[()] {
    let _ <- members.add(u)
    let _ <- conns.put(u, conn)
    ()
  }

  on call leave(u: UserId) -> Effect[()] {
    let _ <- members.remove(u)
    let _ <- conns.remove(u)
    ()
  }

  on call post(sender: UserId, text: String) -> Effect[()] {
    let _ <- conns.parForEach((c: Connection[ServerFrame]) => c.send(ServerFrame { text: text }))
    ()
  }
}
";

#[test]
fn ws_do_method_body_keeps_its_own_statement_lines() {
    // #1380/#1381 review finding 1: `emit_ws_do_method` (Arc C slice 25) is
    // the first `print_class_method` merge site in `emit.rs` to convert
    // without a dedicated source-map test — every existing check
    // (`238_websocket_inbound_workers`'s own zero-diff fixture, `tsc_verify`,
    // `cargo xtask ci`) only observes the emitted TEXT, which this slice
    // deliberately left byte-identical, so a regression in the merge
    // arithmetic itself (the `if let` guard simply not firing) would be
    // silent: zero diff, tsc green, CI green, every breakpoint inside a
    // hosted `on message` body mapping nowhere. `open`'s own body (two
    // statements) exercises the DO's `__wsOpen_*` method; `message` (one
    // statement, review of #1362/#1376's own "exercise a second real
    // fixture shape, not the same branch twice" precedent) exercises
    // `__wsMessage_*` — both go through the identical single-level shape
    // `emit_provider`'s own #1359 ops already established, now shared via
    // `emit_class_method_and_merge_source_map` (review finding 2's own
    // extraction).
    let (ts, map) = compile_chat_workers(WS_DO_FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped\n{ts}"));

    // Source (0-based): line 11 = `connection.send(...)`, line 12 =
    // `Room(roomId).join(...)`, line 17 = `Room(roomId).post(...)`.
    assert_eq!(
        at(gen_line_of(&ts, "\"welcome\"")),
        11,
        "the hosted `on open`'s own first statement keeps its own line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "this.join(")),
        12,
        "the hosted `on open`'s own second statement keeps its own line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "this.post(")),
        17,
        "the hosted `on message`'s own statement keeps its own line"
    );

    // #2280: each hosted lifecycle method's header anchors to its own handler
    // line (`on open` = 10, `on message` = 16), and the dispatch methods that
    // follow anchor to the agent (`agent Room` = 27), not to the last hosted
    // body's final line.
    assert_eq!(
        at(gen_line_of(&ts, "async __wsOpen_ChatGateway(")),
        10,
        "the hosted `on open` method header -> its own handler line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "async __wsMessage_ChatGateway(")),
        16,
        "the hosted `on message` method header -> its own handler line"
    );
    // #2300: `on close` (line 21) is the last hosted method, so the dispatch
    // code after it must still reset to the agent declaration (`agent Room` =
    // 27), not inherit the close body's final line.
    assert_eq!(
        at(gen_line_of(&ts, "async __wsClose_ChatGateway(")),
        21,
        "the hosted `on close` method header -> its own handler line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "this.leave(")),
        22,
        "the hosted `on close`'s own statement keeps its own line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "async fetch(")),
        27,
        "the dispatch `fetch` after the last hosted method -> the agent declaration"
    );
}

const AGENT_FIXTURE: &str = "context reps {
  consumes bynk { Events }

  event Pinged = {
    n: Int,
  }

  agent Counter {
    key id: String

    store count: Cell[Int]

    on call bump(n: Int) -> Effect[Int] given Events {
      let doubled = n * 2
      let next = count + doubled
      count := next
      let _ <- Events.emit[Pinged](Pinged { n: doubled })
      next
    }

    on call ping(n: Int) -> Effect[Int] given Events {
      let tripled = n * 3
      let _ <- Events.emit[Pinged](Pinged { n: tripled })
      tripled
    }
  }
}
";

#[test]
fn agent_handler_body_keeps_its_own_statement_lines_inside_the_commit_and_events_wrappers() {
    // #1375: emit_agent's own per-handler bodies now use the identical
    // "whole prologue+body+epilogue as one opaque Raw, two-level offset"
    // shape #1361 (emit_service) already established -- but an agent
    // handler has a THIRD wrapper dimension `emit_service` never needed:
    // `writes_state` (the implicit-commit closure, `const __state = { ...
    // }; ... await this.commitState(__state);`), which can combine with
    // `body_emits_directly` (the events-IIFE) at the same time. `bump` here
    // exercises exactly that combination -- both wrappers present at once,
    // the deepest real nesting `body_out_offset_in_raw` can reach in this
    // conversion -- not just one or the other in isolation the way the
    // service-side test (#1361/#1362) only needed to. `ping` (review of
    // #1376) covers the OTHER reachable prologue shape `is_store_agent ==
    // true` reaches: `body_emits_directly == true` with `writes_state ==
    // false` -- `body_out_offset_in_raw` is assigned independently in that
    // branch too, right after its own (shorter) prologue, so a wrong
    // capture point there would silently shift every mapping for a
    // non-writing, emitting handler with nothing in the zero-diff fixture
    // check (which compares emitted TEXT only) or in `bump`'s own assertions
    // above (a different branch entirely) to catch it.
    let (ts, map) = compile_reps_context(AGENT_FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped\n{ts}"));

    assert_eq!(
        at(gen_line_of(&ts, "const doubled = ")),
        13,
        "`let doubled` keeps its own line, not collapsed toward the commit/events prologue"
    );
    assert_eq!(
        at(gen_line_of(&ts, "__state.count = ")),
        15,
        "the `:=` write's own lowered assignment keeps its own line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "__events.push(")),
        16,
        "the emit call's own lowered push keeps its own line"
    );
    assert_eq!(
        at(gen_line_of(&ts, "const tripled = ")),
        21,
        "`ping`'s own non-writing, emitting handler keeps `let tripled` on its own line"
    );

    // #2270: a handler's header and prologue anchor to its own `on call` line,
    // not to the previous handler's last body line.
    for (needle, line) in [("async bump(", 12), ("async ping(", 20)] {
        let header = gen_line_of(&ts, needle);
        assert_eq!(
            at(header),
            line,
            "`{needle}` header maps to its own `on call` line"
        );
        assert_eq!(
            at(header + 1),
            line,
            "`{needle}` prologue maps to its own `on call` line"
        );
    }
}

const CRON_QUEUE_FIXTURE: &str = "context reps {
  agent Counter {
    key id: String
    store n: Cell[Int]

    on call bump(amount: Int) -> Effect[Int] {
      let _ <- n.update((x) => x + amount)
      n
    }
  }

  service sweeper from cron {
    on schedule(\"*/5 * * * *\") (at: Instant) -> Effect[Result[(), String]] {
      let _ <- Counter(\"c\").bump(1)
      Ok(())
    }

    on schedule(\"0 * * * *\") (at: Instant) -> Effect[Result[(), String]] {
      let _ <- Counter(\"d\").bump(2)
      Ok(())
    }
  }

  type Delivery = { id: String, qty: Int }

  service deliveries from queue(\"deliveries\") {
    on message(d: Delivery) -> Effect[QueueResult] by Producer {
      let _ <- Counter(\"q\").bump(d.qty)
      Ack
    }
  }
}
";

#[test]
fn cron_and_queue_handler_headers_anchor_to_their_own_line() {
    // #2280: `cron` and `queue` handlers are service handlers, so they take
    // the same per-handler checkpoint as `from http`/`on call` ones. Pinned
    // separately so a refactor of the service loop cannot regress them quietly.
    let (ts, map) = compile_reps_context(CRON_QUEUE_FIXTURE);
    let lines = decode(extract_field(&map, "mappings"));
    let at = |g: usize| lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped\n{ts}"));

    // Source (0-based): line 12 and 17 = the two `on schedule` headers, line 26 =
    // `on message`, line 11 / 25 = `service sweeper` / `service deliveries`.
    for (needle, line) in [
        ("async cron_sweeper_0(", 12),
        ("async cron_sweeper_1(", 17),
        ("async queue_deliveries_0(", 26),
    ] {
        assert_eq!(
            at(gen_line_of(&ts, needle)),
            line,
            "`{needle}` header maps to its own handler line"
        );
    }
    assert_eq!(
        at(gen_line_of(&ts, "export const deliveries")),
        25,
        "the service object opens on its declaration line"
    );
}

/// Compile a multi-file `chat` context for the Workers target (which splits it
/// into one `handlers/<file>.ts` per source file) and return `(ts, map)` for each
/// emitted file whose path ends with one of `suffixes`, in the same order.
fn compile_split_chat(files: &[(&str, &str)], suffixes: &[&str]) -> Vec<(String, String)> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("bynk_srcmap_split_{}_{unique}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(src.join("chat")).unwrap();
    for (name, text) in files {
        std::fs::write(src.join("chat").join(name), text).unwrap();
    }
    let out = bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(src.clone())
            .target(bynk_driver::project::BuildTarget::Workers),
    )
    .map_err(bynk_driver::project::ProjectFailure::flatten)
    .unwrap_or_else(|e| panic!("compile failed: {e:?}"));
    let found = suffixes
        .iter()
        .map(|suffix| {
            let path = out
                .artefacts
                .docs
                .keys()
                .find(|p| p.to_string_lossy().replace('\\', "/").ends_with(suffix))
                .unwrap_or_else(|| panic!("no {suffix} in output"))
                .clone();
            let ts = out.artefacts.docs[&path].text().to_string();
            let map = out
                .artefacts
                .docs
                .get(&bynk_driver::project::sibling_path(&path, "map"))
                .unwrap_or_else(|| panic!("{suffix} carries a source map"))
                .text()
                .to_string();
            (ts, map)
        })
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    found
}

#[test]
fn split_context_files_map_to_their_own_source_file() {
    // #2301: a multi-file context compiles to one `handlers/<file>.ts` per source
    // file, and each is emitted from that file alone. Every checkpoint -- the
    // per-handler and per-declaration anchors added for #2280 included -- is
    // therefore recorded against the file being emitted, so source id 0 is
    // always the right file. Pinned here so a change to the split (a class
    // emitted into a file other than the one declaring it) fails loudly instead
    // of mapping a span from one file onto another's text.
    //
    // The service and the agent it transfers the connection to share a file
    // (`room.bynk`): a transfer across files is rejected on Workers (#2306).
    let types = "context chat

type RoomId = opaque String
type UserId = opaque String
type ServerFrame = { text: String }
type ClientFrame = { text: String }

actor Participant { auth = Bearer(secret = \"AUTH_SECRET\"), identity = UserId }
";
    let room = "context chat

service ChatGateway from websocket(in: ClientFrame, out: ServerFrame) {
  on open (roomId: RoomId) -> Effect[()] by user: Participant {
    let _ <- Room(roomId).join(user.identity, connection)
    ()
  }

  on close (roomId: RoomId) -> Effect[()] by user: Participant {
    ()
  }
}

agent Room {
  key id: RoomId
  store conns: Map[UserId, Connection[ServerFrame]]

  on call join(u: UserId, conn: Connection[ServerFrame]) -> Effect[()] {
    let _ <- conns.put(u, conn)
    ()
  }
}
";
    let docs = compile_split_chat(
        &[("types.bynk", types), ("room.bynk", room)],
        &["handlers/types.ts", "handlers/room.ts"],
    );
    let (types_ts, types_map) = &docs[0];
    let (room_ts, room_map) = &docs[1];

    // Each map names exactly its own source file.
    let sources = |map: &str| -> String {
        let start = map.find("\"sources\":[").expect("sources present");
        let rest = &map[start..];
        rest[..rest.find(']').unwrap()].to_string()
    };
    assert!(
        sources(room_map).contains("room.bynk") && !sources(room_map).contains("types.bynk"),
        "room.ts.map names room.bynk only: {}",
        sources(room_map)
    );
    assert!(
        sources(types_map).contains("types.bynk") && !sources(types_map).contains("room.bynk"),
        "types.ts.map names types.bynk only: {}",
        sources(types_map)
    );

    // Source (0-based) in room.bynk: line 3 = `on open`, line 13 = `agent Room`,
    // line 17 = `on call join`. In types.bynk: line 2 = `type RoomId`.
    let room_lines = decode(extract_field(room_map, "mappings"));
    let at_room =
        |g: usize| room_lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped\n{room_ts}"));
    assert_eq!(at_room(gen_line_of(room_ts, "export class Room")), 13);
    assert_eq!(
        at_room(gen_line_of(room_ts, "async join(")),
        17,
        "the agent handler header maps to its own `on call` line in room.bynk"
    );
    assert_eq!(
        at_room(gen_line_of(room_ts, "async __wsOpen_ChatGateway(")),
        3,
        "the hosted `on open` header maps to its own handler line in room.bynk"
    );
    let types_lines = decode(extract_field(types_map, "mappings"));
    let at_types =
        |g: usize| types_lines[g].unwrap_or_else(|| panic!("gen line {g} unmapped\n{types_ts}"));
    assert_eq!(
        at_types(gen_line_of(types_ts, "export const RoomId")),
        2,
        "a type maps to its declaration in types.bynk"
    );
}

/// 1A.11 (#3712, Decision C/D): an `if` tail nested two deep, with a `let` and a
/// `?` in each branch, lowers its statements to nodes, and the checkpoint of each
/// nested statement still lands on its own generated line. `NESTED_IF_MAPPINGS`
/// is the `mappings` string the compiler produced **before** the slice, when this
/// `if` was text lines, so the test is a before/after equality: the generated
/// text and the map are byte-identical.
const NESTED_IF: &str = "commons reps {
  fn pick(a: Bool, b: Bool, r: Result[Int, String]) -> Result[Int, String] {
    if a {
      let x = r?
      if b {
        let y = r?
        Ok(x + y)
      } else {
        let z = r?
        Ok(x + z)
      }
    } else {
      let w = r?
      Ok(w)
    }
  }
}
";

const NESTED_IF_TS_BODY: &str = r#"export function pick(a: boolean, b: boolean, r: Result<number, string>): Result<number, string> {
  if (a) {
    const __r0 = r;
    if (__r0.tag === "Err") return __r0;
    const x = __r0.value;
    if (b) {
      const __r1 = r;
      if (__r1.tag === "Err") return __r1;
      const y = __r1.value;
      return Ok(__bynkIntAdd(x, y));
    } else {
      const __r2 = r;
      if (__r2.tag === "Err") return __r2;
      const z = __r2.value;
      return Ok(__bynkIntAdd(x, z));
    }
  } else {
    const __r3 = r;
    if (__r3.tag === "Err") return __r3;
    const w = __r3.value;
    return Ok(w);
  }
}
"#;
// 1A.36b-1: one `;` fewer than it was pinned with. The module no longer imports `ValidationError`
// (it uses none), so every statement sits one generated line higher; each still maps to the same
// source position.
const NESTED_IF_MAPPINGS: &str = ";;;;;;AACE;AACE;AACE;AAAA;AAAA;AACA;AACE;AAAA;AAAA;AACA;AAAA;AAEA;AAAA;AAAA;AACA;AAAA;AAAA;AAGF;AAAA;AAAA;AACA;AAAA;AAAA;AAAA";

#[test]
fn a_nested_if_tail_maps_as_it_did_when_it_was_text() {
    let (ts, map) = compile_reps(NESTED_IF);
    let mappings = extract_field(&map, "mappings");
    let at = ts.find("export function pick").expect("pick");
    let body = &ts[at..];
    let body = &body[..body.find("\n}\n").unwrap() + 3];
    assert_eq!(body, NESTED_IF_TS_BODY);
    assert_eq!(mappings, NESTED_IF_MAPPINGS);
    // And, readably: each statement of every branch maps to its own source line
    // (0-based: `let x` 3, `let y` 5, `Ok(x + y)` 6, `let z` 8, `Ok(x + z)` 9,
    // `let w` 12, `Ok(w)` 13).
    let lines = decode(mappings);
    let src_of = |needle: &str| lines[gen_line_of(&ts, needle)].expect("mapped");
    assert_eq!(src_of("const x = "), 3);
    assert_eq!(src_of("const y = "), 5);
    assert_eq!(src_of("return Ok(__bynkIntAdd(x, y))"), 6);
    assert_eq!(src_of("const z = "), 8);
    assert_eq!(src_of("return Ok(__bynkIntAdd(x, z))"), 9);
    assert_eq!(src_of("const w = "), 12);
    assert_eq!(src_of("return Ok(w)"), 13);
}
