//! #854 behavioural test for `bynk test --coverage`. Drives the real `bynk
//! test` CLI against fixture projects and asserts the coverage it reports is
//! attributed to `.bynk` source lines — the exact covered/uncovered sets, the
//! `tsc → node`-only guards (DECISION C), and source-only attribution for a
//! project whose integration suite runs the workers scaffold (DECISION D).
//!
//! Coverage needs the `tsc → node` path specifically (it consumes tsc's
//! `.js.map`s), so — unlike the `tsx`-tolerant runner tests — this skips loudly
//! unless `node` and `tsc`/`npx` are present. `BYNK_REQUIRE_TSC=1` turns the skip
//! into a failure (CI).

use std::path::PathBuf;
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

fn tool_exists(name: &str) -> bool {
    let finder = if cfg!(windows) { "where" } else { "which" };
    Command::new(finder)
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Coverage requires `node` plus a `tsc` (direct or `npx`-provisioned) — the
/// path that produces the `.js.map`s the remap reads. `tsx` alone does not
/// qualify (DECISION C).
fn have_coverage_runner() -> bool {
    tool_exists("node") && (tool_exists("tsc") || tool_exists("npx"))
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/behaviour/{name}"))
}

/// Run `bynk test <fixture> --coverage [--format json]` and return combined
/// stdout+stderr. The runner writes the executed `out-js` tree inside `--output`
/// (#4159), so each run's `.js`/`.js.map`s are private to it.
fn run_coverage(name: &str, out_dir: &str, json: bool) -> String {
    run_coverage_case(name, out_dir, json, None)
}

/// As [`run_coverage`], optionally restricted to one test case (`--case`).
fn run_coverage_case(name: &str, out_dir: &str, json: bool, case: Option<&str>) -> String {
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(out_dir)
        .join("out");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"));
    cmd.arg("test")
        .arg(fixture(name))
        .arg("--output")
        .arg(&out_root)
        .arg("--coverage");
    if json {
        cmd.arg("--format").arg("json");
    }
    if let Some(case) = case {
        cmd.arg("--case").arg(case);
    }
    let out = cmd.output().expect("run bynk test --coverage");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    s
}

fn skip_or_fail() -> bool {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return true;
    }
    if !have_coverage_runner() {
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("no `tsc`+`node` coverage runner on PATH, but {REQUIRE_ENV} is set");
        }
        eprintln!("skipping: no `tsc`+`node` coverage runner on PATH");
        return true;
    }
    false
}

#[test]
fn partial_coverage_reports_the_exact_uncovered_lines() {
    if skip_or_fail() {
        return;
    }
    // `demo.m` declares `double` (tested) and `triple` (never called). Coverage
    // is attributed to `.bynk` lines: `double`'s two lines run, `triple`'s three
    // (its `fn`, `let a`, `a + n`) do not — despite the module body around its
    // `export function triple` running at load, which a naive remap would
    // miscount as covered (#2146: the runner compiles to ES modules).
    let rich = run_coverage("coverage_partial", "cov-partial-rich", false);
    assert!(
        rich.contains("src/demo/m.bynk"),
        "coverage is keyed by the `.bynk` source, got:\n{rich}"
    );
    assert!(
        rich.contains("(2/5 lines)") && rich.contains("40%"),
        "two of five executable lines covered, got:\n{rich}"
    );
    assert!(
        rich.contains("uncovered: 7-9"),
        "the uncalled `triple`'s lines 7-9 are uncovered, got:\n{rich}"
    );

    // The JSON surface carries an equivalent `coverage` block.
    let json = run_coverage("coverage_partial", "cov-partial-json", true);
    assert!(
        json.contains("\"coverage\""),
        "the JSON document carries a coverage block, got:\n{json}"
    );
    assert!(
        json.contains("\"path\": \"src/demo/m.bynk\"")
            && json.contains("\"covered\": 2")
            && json.contains("\"lines\": 5"),
        "the coverage block pins the file and its counts, got:\n{json}"
    );
    for want in ["7", "8", "9"] {
        assert!(
            json.contains(want),
            "uncovered line {want} is present, got:\n{json}"
        );
    }
    // #2104: both line lists, exactly, so an editor can mark covered lines as
    // well as uncovered ones. `double`'s body (lines 3-4) ran; `triple`'s
    // (7-9) did not.
    let start = json.find('{').expect("a JSON document");
    let doc: serde_json::Value = serde_json::Deserializer::from_str(&json[start..])
        .into_iter::<serde_json::Value>()
        .next()
        .expect("one document")
        .expect("valid JSON");
    let file = &doc["coverage"]["files"][0];
    assert_eq!(file["uncovered"], serde_json::json!([7, 8, 9]), "{json}");
    assert_eq!(file["covered_lines"], serde_json::json!([3, 4]), "{json}");
}

#[test]
fn full_coverage_reports_no_uncovered_lines() {
    if skip_or_fail() {
        return;
    }
    // Every fn in `calc.pure` is exercised, directly or transitively, so the file
    // reports 100% and no `uncovered:` clause at all.
    let rich = run_coverage("coverage_full", "cov-full-rich", false);
    assert!(
        rich.contains("src/calc/pure.bynk") && rich.contains("100%"),
        "the pure commons is fully covered, got:\n{rich}"
    );
    assert!(
        rich.contains("(5/5 lines)"),
        "all five executable lines covered, got:\n{rich}"
    );
    assert!(
        !rich.contains("uncovered:"),
        "a fully-covered file lists no uncovered lines, got:\n{rich}"
    );
}

/// #5283: a contracted function makes the build emit the private `__bynkShow` helpers, which have no
/// `.bynk` source and run only when a contract fails. They used to be source-mapped to the declaration
/// above them (`type Note = {`), which no test can cover, so a passing run reported that line uncovered.
#[test]
fn a_contracts_injected_helpers_do_not_uncover_the_declaration_above_them() {
    if skip_or_fail() {
        return;
    }
    let rich = run_coverage(
        "coverage_contract_helpers",
        "cov-contract-helpers-rich",
        false,
    );
    assert!(
        rich.contains("src/demo/orders.bynk") && rich.contains("100%"),
        "the file is fully covered, got:\n{rich}"
    );
    assert!(
        rich.contains("(3/3 lines)"),
        "the type, the function's header and its body are the three lines, got:\n{rich}"
    );
    assert!(
        !rich.contains("uncovered:"),
        "no line is left uncovered, got:\n{rich}"
    );
}

/// #5281: a route reached only by a `system` case counts as covered. The case runs the Worker in
/// process, so the lines it reaches through the route's handler are attributed to the `.bynk` source,
/// and the route no case reaches stays uncovered. Text and `--format json` both.
#[test]
fn a_route_reached_only_by_a_system_case_is_covered() {
    if skip_or_fail() {
        return;
    }
    let rich = run_coverage("coverage_system_route", "cov-system-route-rich", false);
    assert!(
        rich.contains("1 passed") && rich.contains("src/shop/stock.bynk"),
        "the case runs and the context is listed, got:\n{rich}"
    );
    assert!(
        rich.contains("(4/7 lines)") && rich.contains("uncovered: 9-11"),
        "`GET /stock` (lines 4-6) is covered by the system case, `GET /never` (9-11) is not, got:\n{rich}"
    );
    assert!(
        !rich.contains("note:") && !rich.contains("workers"),
        "the report carries no caveat and no scaffold, got:\n{rich}"
    );
    let json = run_coverage("coverage_system_route", "cov-system-route-json", true);
    let start = json.find('{').expect("a JSON document");
    let doc: serde_json::Value = serde_json::Deserializer::from_str(&json[start..])
        .into_iter::<serde_json::Value>()
        .next()
        .expect("one document")
        .expect("valid JSON");
    let file = &doc["coverage"]["files"][0];
    assert_eq!(file["path"], "src/shop/stock.bynk", "{doc}");
    assert_eq!(file["uncovered"], serde_json::json!([9, 10, 11]), "{doc}");
    assert_eq!(
        file["covered_lines"],
        serde_json::json!([3, 4, 5, 6]),
        "{doc}"
    );
    assert!(doc["coverage"].get("unmeasured").is_none(), "{doc}");
}

/// #5368: a `system` case over a member of a `[deploy.workers]` group runs the group's Worker, whose
/// members' handlers live in `<member>.handlers` files beside the group's `index`. A route reached
/// through it counts as covered, and a route of the same group no case reaches (in the same file, and
/// in the other member's) stays uncovered.
#[test]
fn a_route_reached_through_a_worker_group_is_covered() {
    if skip_or_fail() {
        return;
    }
    let rich = run_coverage("coverage_system_group", "cov-system-group-rich", false);
    assert!(
        rich.contains("1 passed")
            && rich.contains("src/shop/stock.bynk")
            && rich.contains("src/shop/pricing.bynk"),
        "the case runs and both members are listed, got:\n{rich}"
    );
    assert!(
        rich.contains("(4/7 lines)") && rich.contains("uncovered: 9-11"),
        "`GET /stock` (lines 4-6) is covered through the group's Worker, `GET /never` (9-11) is not, got:\n{rich}"
    );
    assert!(
        rich.contains("(1/4 lines)") && rich.contains("uncovered: 4-6"),
        "the other member's `GET /rate` (4-6) is reached by no case, got:\n{rich}"
    );
    assert!(
        !rich.contains("note:") && !rich.contains("workers"),
        "the report carries no caveat and no scaffold, got:\n{rich}"
    );
    let json = run_coverage("coverage_system_group", "cov-system-group-json", true);
    let start = json.find('{').expect("a JSON document");
    let doc: serde_json::Value = serde_json::Deserializer::from_str(&json[start..])
        .into_iter::<serde_json::Value>()
        .next()
        .expect("one document")
        .expect("valid JSON");
    let files = doc["coverage"]["files"].as_array().expect("files");
    let of = |path: &str| {
        files
            .iter()
            .find(|f| f["path"] == path)
            .unwrap_or_else(|| panic!("`{path}` is reported: {doc}"))
    };
    assert_eq!(
        of("src/shop/stock.bynk")["uncovered"],
        serde_json::json!([9, 10, 11]),
        "{doc}"
    );
    assert_eq!(
        of("src/shop/pricing.bynk")["uncovered"],
        serde_json::json!([4, 5, 6]),
        "{doc}"
    );
    assert!(doc["coverage"].get("unmeasured").is_none(), "{doc}");
}

/// #5281: a context split across files (#1820) runs each file's own handlers module in the
/// Worker, and a route reached only by a `system` case in one file is covered there while the
/// other file's route is not.
#[test]
fn a_split_contexts_routes_are_covered_per_file() {
    if skip_or_fail() {
        return;
    }
    let rich = run_coverage(
        "coverage_system_split_route",
        "cov-system-split-rich",
        false,
    );
    let row = |file: &str| {
        rich.lines()
            .find(|l| l.contains(file))
            .unwrap_or_else(|| panic!("`{file}` is measured, got:\n{rich}"))
            .to_string()
    };
    let api = row("src/shop/stock/api.bynk");
    assert!(api.contains("100%") && api.contains("(4/4 lines)"), "{api}");
    let extra = row("src/shop/stock/extra.bynk");
    assert!(
        extra.contains("(1/4 lines)") && extra.contains("uncovered: 4-6"),
        "{extra}"
    );
}

/// #5281, DECISION D: the project runs a `system` suite across the real Worker boundary *and* a
/// plain unit suite over the `shop.util` commons. Coverage is attributed to `.bynk` source only: the
/// workers scaffold (`index.js`, `compose.js`) and the generated `.ts`/`.js` never appear, but the
/// contexts the system case runs through their Workers do, since their handler code is the project's own.
#[test]
fn integration_suite_attributes_to_source_including_its_workers() {
    if skip_or_fail() {
        return;
    }
    let rich = run_coverage("coverage_integration", "cov-integration-rich", false);
    assert!(
        rich.contains("2 passed"),
        "the unit case and the integration case both run, got:\n{rich}"
    );
    assert!(
        rich.contains("src/shop/util.bynk") && rich.contains("uncovered: 7-9"),
        "coverage lands on the unit-tested commons, got:\n{rich}"
    );
    // The system case places an order and authorises the payment through the Workers: both
    // contexts are counted as run, in full.
    for context in ["src/shop/orders.bynk", "src/shop/payment.bynk"] {
        let row = rich
            .lines()
            .find(|l| l.contains(context))
            .unwrap_or_else(|| panic!("`{context}` is measured, got:\n{rich}"));
        assert!(row.contains("100%"), "{context} is fully covered: {row}");
    }
    // Source-only: nothing from the workers scaffold or the generated code is attributed.
    for forbidden in ["workers", ".ts", ".js"] {
        assert!(
            !rich.contains(forbidden),
            "coverage must not attribute to `{forbidden}`, got:\n{rich}"
        );
    }
}

/// #5281, the control: a project of unit cases alone reports what it did before, and a run that
/// selects only the unit case leaves the contexts' handlers, which it never runs, uncovered.
#[test]
fn unit_coverage_is_unchanged_by_counting_system_cases() {
    if skip_or_fail() {
        return;
    }
    let plain = run_coverage("coverage_full", "cov-system-control-full", false);
    assert!(
        plain.contains("src/calc/pure.bynk") && plain.contains("(5/5 lines)"),
        "a unit-only project reports as before, got:\n{plain}"
    );
    assert!(
        !plain.contains("note:") && !plain.contains("workers"),
        "{plain}"
    );
    let partial = run_coverage("coverage_partial", "cov-system-control-partial", false);
    assert!(
        partial.contains("(2/5 lines)") && partial.contains("uncovered: 7-9"),
        "{partial}"
    );
    let unit_only = run_coverage_case(
        "coverage_integration",
        "cov-system-control-unit-case",
        false,
        Some("ten percent"),
    );
    let util = unit_only
        .lines()
        .find(|l| l.contains("src/shop/util.bynk"))
        .unwrap_or_else(|| panic!("util is measured, got:\n{unit_only}"));
    assert!(util.contains("(2/5 lines)"), "{util}");
    let orders = unit_only
        .lines()
        .find(|l| l.contains("src/shop/orders.bynk"))
        .unwrap_or_else(|| panic!("orders is listed, got:\n{unit_only}"));
    assert!(
        !orders.contains("100%"),
        "the system case did not run, so the handler is not covered: {orders}"
    );
}

#[test]
fn coverage_rejects_inspect_and_no_run() {
    if skip_or_fail() {
        return;
    }
    // DECISION C: `--coverage` requires the `tsc → node` run; `--inspect` and
    // `--no-run` are rejected with an actionable message rather than silently
    // producing nothing.
    let out_root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cov-guard/out");

    // `--coverage --inspect` — the two run models are exclusive.
    let inspect = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .args(["test"])
        .arg(fixture("coverage_partial"))
        .arg("--output")
        .arg(&out_root)
        .args(["--coverage", "--inspect"])
        .output()
        .expect("run");
    assert!(!inspect.status.success(), "coverage + inspect fails");
    let msg = String::from_utf8_lossy(&inspect.stderr);
    assert!(
        msg.contains("--inspect"),
        "the error names the offending flag, got:\n{msg}"
    );

    // `--coverage --no-run` — there is no run to measure. A distinct early-return
    // with its own message, so exercise it separately.
    let no_run = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
        .args(["test"])
        .arg(fixture("coverage_partial"))
        .arg("--output")
        .arg(&out_root)
        .args(["--coverage", "--no-run"])
        .output()
        .expect("run");
    assert!(!no_run.status.success(), "coverage + no-run fails");
    let msg = String::from_utf8_lossy(&no_run.stderr);
    assert!(
        msg.contains("--no-run"),
        "the error names the offending flag, got:\n{msg}"
    );
}

/// #2270: an agent's called handler stays covered, and its uncalled neighbour's
/// own `on call` line stays uncovered, whichever subset of cases runs. The
/// uncalled `never` handler's header used to map onto `size`'s last body line
/// and, with the attribution keyed to V8's block splitting, flipped it.
#[test]
fn agent_handler_coverage_does_not_depend_on_which_cases_ran() {
    if skip_or_fail() {
        return;
    }
    let lines = |case: Option<&str>, out_dir: &str| -> (Vec<u64>, Vec<u64>) {
        let json = run_coverage_case("coverage_handler_order", out_dir, true, case);
        let start = json.find('{').expect("a JSON document");
        let doc: serde_json::Value = serde_json::Deserializer::from_str(&json[start..])
            .into_iter::<serde_json::Value>()
            .next()
            .expect("one document")
            .expect("valid JSON");
        let file = &doc["coverage"]["files"][0];
        let list = |k: &str| {
            file[k]
                .as_array()
                .unwrap_or_else(|| panic!("{k} in {json}"))
                .iter()
                .map(|v| v.as_u64().unwrap())
                .collect::<Vec<_>>()
        };
        (list("covered_lines"), list("uncovered"))
    };
    // `size` is lines 15-17 and `never` (called by no case) is 20-22.
    for (case, dir) in [
        (None, "cov-order-all"),
        (Some("bump then size"), "cov-order-bump"),
        (Some("size alone"), "cov-order-size"),
    ] {
        let (covered, uncovered) = lines(case, dir);
        for l in [15, 16, 17] {
            assert!(
                covered.contains(&l),
                "{case:?}: line {l} covered: {covered:?}"
            );
        }
        for l in [20, 21, 22] {
            assert!(
                uncovered.contains(&l),
                "{case:?}: line {l} uncovered: {uncovered:?}"
            );
        }
    }
}

/// #2280: the service-handler equivalent. The uncalled `/triple` handler's
/// header and body (lines 13-15) stay uncovered, and the called `/double`
/// handler (lines 8-10) stays covered, for the whole run and a single case.
#[test]
fn service_handler_coverage_does_not_depend_on_which_cases_ran() {
    if skip_or_fail() {
        return;
    }
    for (case, dir) in [(None, "cov-svc-all"), (Some("doubles"), "cov-svc-doubles")] {
        let json = run_coverage_case("coverage_service_handler_order", dir, true, case);
        let start = json.find('{').expect("a JSON document");
        let doc: serde_json::Value = serde_json::Deserializer::from_str(&json[start..])
            .into_iter::<serde_json::Value>()
            .next()
            .expect("one document")
            .expect("valid JSON");
        let file = &doc["coverage"]["files"][0];
        let list = |k: &str| -> Vec<u64> {
            file[k]
                .as_array()
                .unwrap_or_else(|| panic!("{k} in {json}"))
                .iter()
                .map(|v| v.as_u64().unwrap())
                .collect()
        };
        let (covered, uncovered) = (list("covered_lines"), list("uncovered"));
        for l in [8, 9, 10] {
            assert!(
                covered.contains(&l),
                "{case:?}: line {l} covered: {covered:?}"
            );
        }
        for l in [13, 14, 15] {
            assert!(
                uncovered.contains(&l),
                "{case:?}: line {l} uncovered: {uncovered:?}"
            );
        }
    }
}

/// #2280: a provider's ops anchor to their own `fn` lines. The called `double`
/// (lines 9-11) is covered, and the uncalled `triple` (lines 14-16), header
/// included, is uncovered, for the whole run and a single case.
#[test]
fn provider_op_coverage_does_not_depend_on_which_cases_ran() {
    if skip_or_fail() {
        return;
    }
    for (case, dir) in [(None, "cov-prov-all"), (Some("runs"), "cov-prov-runs")] {
        let json = run_coverage_case("coverage_provider_op_order", dir, true, case);
        let start = json.find('{').expect("a JSON document");
        let doc: serde_json::Value = serde_json::Deserializer::from_str(&json[start..])
            .into_iter::<serde_json::Value>()
            .next()
            .expect("one document")
            .expect("valid JSON");
        let file = &doc["coverage"]["files"][0];
        let list = |k: &str| -> Vec<u64> {
            file[k]
                .as_array()
                .unwrap_or_else(|| panic!("{k} in {json}"))
                .iter()
                .map(|v| v.as_u64().unwrap())
                .collect()
        };
        let (covered, uncovered) = (list("covered_lines"), list("uncovered"));
        for l in [9, 10, 11] {
            assert!(
                covered.contains(&l),
                "{case:?}: line {l} covered: {covered:?}"
            );
        }
        for l in [14, 15, 16] {
            assert!(
                uncovered.contains(&l),
                "{case:?}: line {l} uncovered: {uncovered:?}"
            );
        }
    }
}

/// #5268: a project that consumes a standard-library unit (`bynk.cloudflare`) has that unit's
/// emitted code run, but its source is the library's, not the project's: the report and its total
/// measure only the project's own files, in the human report and in the JSON.
#[test]
fn the_standard_librarys_sources_are_left_out_of_coverage() {
    if skip_or_fail() {
        return;
    }
    let own = ["src/cache/store.bynk", "src/cache/util.bynk"];

    let rich = run_coverage("coverage_stdlib", "cov-stdlib-rich", false);
    // The premise: the library's unit was emitted and its map names a source that is not a file
    // on disk. Without it the exclusion below would hold for the wrong reason (a library that
    // stopped loading), so the test fails here instead.
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("cov-stdlib-rich")
        .join("out");
    let map = std::fs::read_to_string(out.join("bynk/cloudflare.ts.map"))
        .expect("the library's `bynk.cloudflare` was emitted with a source map");
    let map: serde_json::Value = serde_json::from_str(&map).expect("a source map");
    let sources: Vec<&str> = map["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    assert!(
        sources
            .iter()
            .any(|s| !std::path::Path::new(s).is_absolute()),
        "the library's map names an embedded, non-absolute source: {sources:?}"
    );
    for path in own {
        assert!(rich.contains(path), "{path} is listed:\n{rich}");
    }
    for library in ["cloudflare.bynk", "bynk.bynk", "types.bynk"] {
        assert!(
            !rich.contains(library),
            "the library's {library} is not listed:\n{rich}"
        );
    }

    let json = run_coverage("coverage_stdlib", "cov-stdlib-json", true);
    let start = json.find('{').expect("a JSON document");
    let doc: serde_json::Value = serde_json::Deserializer::from_str(&json[start..])
        .into_iter::<serde_json::Value>()
        .next()
        .expect("one document")
        .expect("valid JSON");
    let files = doc["coverage"]["files"].as_array().expect("files");
    let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, own, "only the project's own files: {json}");
    // The total is the sum of those files, nothing from the library.
    // The `store` suite's case calls the library's `Kv`, so the unit that consumes it ran.
    let store = files
        .iter()
        .find(|f| f["path"] == "src/cache/store.bynk")
        .expect("store.bynk is listed");
    assert!(
        store["covered"].as_u64().unwrap() > 0,
        "the case's `Kv` call ran through the unit: {json}"
    );
    let sum = |key: &str| -> u64 { files.iter().map(|f| f[key].as_u64().unwrap()).sum() };
    let total = &doc["coverage"];
    assert_eq!(total["covered"].as_u64(), Some(sum("covered")), "{json}");
    assert_eq!(total["lines"].as_u64(), Some(sum("lines")), "{json}");
}
