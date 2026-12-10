//! #2469: the checker records one shortest witness per `(given entry,
//! capability)` and computes the full set of chains on demand. These tests drive
//! `diagnose_project` over one-file projects and inspect
//! `ProjectDiagnostics::capability_paths` — direct, transitive, multi-path and
//! cyclic shapes.

use std::fs;

use bynk_check::capability_paths::{CapabilityGraph, PathStep};
use bynk_ide::diagnose_project;

const PRELUDE: &str = "context shop\n\
    \n\
    capability Files { fn write(name: String) -> Effect[()] }\n\
    provides Files = MemFiles { fn write(name: String) -> Effect[()] { Effect.pure(()) } }\n\
    \n";

/// Analyse `body` (after the prelude) as a one-file project; return the text and
/// the file's capability graph.
fn graph_for(tag: &str, body: &str) -> (String, CapabilityGraph) {
    let text = format!("{PRELUDE}{body}");
    let root = std::env::temp_dir().join(format!("bynk_cappaths_{}_{tag}", std::process::id()));
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("shop.bynk"), &text).unwrap();
    let result = diagnose_project(
        &src,
        &bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(src.clone())),
    );
    let graph = result
        .capability_paths
        .values()
        .next()
        .cloned()
        .unwrap_or_default();
    let _ = fs::remove_dir_all(&root);
    (text, graph)
}

/// Resolve a step's site to the text it covers, for readable assertions.
fn site_text<'a>(text: &'a str, step: &PathStep) -> &'a str {
    let s = step.site();
    &text[s.start..s.end]
}

/// The given entry whose span text is `Files` at the `nth` `given Files`.
fn given_entry(text: &str, nth: usize) -> bynk_syntax::span::Span {
    let at = text
        .match_indices("given Files")
        .nth(nth)
        .unwrap_or_else(|| panic!("no `given Files` #{nth}"))
        .0;
    bynk_syntax::span::Span::new(at + "given ".len(), at + "given Files".len())
}

const CHAIN: &str = "agent Index {\n\
    \x20 key name: String\n\
    \x20 store hits: Cell[Int]\n\
    \x20 on call withdraw(version: String) -> Effect[()] given Files {\n\
    \x20   Files.write(version)\n\
    \x20 }\n\
    }\n\
    \n\
    agent Front {\n\
    \x20 key name: String\n\
    \x20 store hits: Cell[Int]\n\
    \x20 on call go(version: String) -> Effect[()] {\n\
    \x20   let index = Index(self.name)\n\
    \x20   index.withdraw(version)\n\
    \x20 }\n\
    }\n\
    \n";

/// A handler that calls the capability itself: the witness is the one direct
/// call, and there is exactly one path.
#[test]
fn direct_use_is_a_one_step_path() {
    let (text, graph) = graph_for("direct", CHAIN);
    let entry = given_entry(&text, 0);
    let w = graph.witness(entry).expect("a witness for Index.withdraw");
    assert_eq!(w.capability, "Files");
    assert_eq!(w.declaration, "Index.withdraw");
    assert!(w.path.is_direct());
    assert_eq!(site_text(&text, &w.path.steps[0]), "Files.write(version)");
    let (_, paths, truncated) = graph.all_paths(entry).unwrap();
    assert_eq!(paths.len(), 1);
    assert!(!truncated);
}

/// A provider that reaches `Files` only through two agent-handler calls: the
/// witness names each call, then the use.
#[test]
fn transitive_use_walks_the_agent_calls() {
    let body = format!(
        "{CHAIN}capability Takedown {{ fn take(name: String) -> Effect[()] }}\n\
         provides Takedown = BucketTakedown given Files {{\n\
         \x20 fn take(name: String) -> Effect[()] {{\n\
         \x20   Front(name).go(\"1.0.0\")\n\
         \x20 }}\n\
         }}\n"
    );
    let (text, graph) = graph_for("transitive", &body);
    let w = graph
        .witness(given_entry(&text, 1))
        .expect("a witness for the provider's `given Files`");
    assert_eq!(w.declaration, "BucketTakedown");
    let kinds: Vec<String> = w
        .path
        .steps
        .iter()
        .map(|s| match s {
            PathStep::Call { agent, handler, .. } => format!("call {agent}.{handler}"),
            PathStep::Use { .. } => "use".to_string(),
            other => panic!("a one-unit chain has no {other:?}"),
        })
        .collect();
    assert_eq!(kinds, ["call Front.go", "call Index.withdraw", "use"]);
    assert_eq!(site_text(&text, &w.path.steps[0]), "go");
    assert_eq!(site_text(&text, &w.path.steps[2]), "Files.write(version)");
}

/// Two routes to the same use: the witness is the shorter, and the on-demand
/// set lists both, shortest first.
#[test]
fn multi_path_keeps_the_shortest_and_lists_all_on_demand() {
    let body = format!(
        "{CHAIN}capability Takedown {{ fn take(name: String) -> Effect[()] }}\n\
         provides Takedown = BucketTakedown given Files {{\n\
         \x20 fn take(name: String) -> Effect[()] {{\n\
         \x20   let _ <- Front(name).go(\"1.0.0\")\n\
         \x20   Index(name).withdraw(\"1.0.0\")\n\
         \x20 }}\n\
         }}\n"
    );
    let (text, graph) = graph_for("multi", &body);
    let entry = given_entry(&text, 1);
    let w = graph.witness(entry).unwrap();
    assert_eq!(w.path.steps.len(), 2, "direct agent call is the shortest");
    let (cap, paths, truncated) = graph.all_paths(entry).unwrap();
    assert_eq!(cap, "Files");
    assert!(!truncated);
    let lens: Vec<usize> = paths.iter().map(|p| p.steps.len()).collect();
    assert_eq!(lens, [2, 3]);
    assert_eq!(paths[0], w.path, "the witness is the first of the full set");
}

/// A call cycle terminates, and the cycle's own back-edge is not a path.
#[test]
fn call_cycles_terminate() {
    let body = "agent Ping {\n\
        \x20 key name: String\n\
        \x20 store hits: Cell[Int]\n\
        \x20 on call a(v: String) -> Effect[()] given Files {\n\
        \x20   let _ <- Files.write(v)\n\
        \x20   Pong(self.name).b(v)\n\
        \x20 }\n\
        }\n\
        \n\
        agent Pong {\n\
        \x20 key name: String\n\
        \x20 store hits: Cell[Int]\n\
        \x20 on call b(v: String) -> Effect[()] {\n\
        \x20   Ping(self.name).a(v)\n\
        \x20 }\n\
        }\n";
    let (text, graph) = graph_for("cycle", body);
    let (_, paths, _) = graph.all_paths(given_entry(&text, 1 - 1)).unwrap();
    assert_eq!(paths.len(), 1);
    assert!(paths[0].is_direct());
}

/// A `given` the body never reaches has no witness (the entry is unused, which
/// `bynk.given.unused_capability` reports separately).
#[test]
fn an_unused_given_has_no_witness() {
    let body = "agent Idle {\n\
        \x20 key name: String\n\
        \x20 store hits: Cell[Int]\n\
        \x20 on call noop() -> Effect[()] given Files {\n\
        \x20   Effect.pure(())\n\
        \x20 }\n\
        }\n";
    let (text, graph) = graph_for("unused", body);
    let entry = given_entry(&text, 0);
    assert!(graph.witness(entry).is_none());
    let (_, paths, _) = graph.all_paths(entry).unwrap();
    assert!(paths.is_empty());
}

/// Handlers that all call each other have factorially many simple paths; the
/// witness and an unused entry must not enumerate them. (Unbudgeted, this
/// test does not finish.)
#[test]
fn a_dense_call_cycle_does_not_blow_up() {
    const N: usize = 9;
    let mut body = String::new();
    for i in 0..N {
        let calls: Vec<String> = (0..N)
            .filter(|j| *j != i)
            .map(|j| format!("A{j}(self.name).h{j}(v)"))
            .collect();
        // `Effect` blocks: every call but the last binds with `let _ <-`.
        let (last, rest) = calls.split_last().unwrap();
        let lets: String = rest
            .iter()
            .map(|c| format!("\x20   let _ <- {c}\n"))
            .collect();
        let (given, used) = if i == 0 {
            (" given Files", "\x20   let _ <- Files.write(v)\n")
        } else {
            ("", "")
        };
        body.push_str(&format!(
            "agent A{i} {{\n\x20 key name: String\n\x20 store hits: Cell[Int]\n\
             \x20 on call h{i}(v: String) -> Effect[()]{given} {{\n{used}{lets}\x20   {last}\n\x20 }}\n}}\n\n"
        ));
    }
    // An unused entry on a handler inside the cycle's reach.
    body.push_str(
        "agent Idle {\n\x20 key name: String\n\x20 store hits: Cell[Int]\n\
         \x20 on call noop() -> Effect[()] given Files {\n\x20   A1(self.name).h1(\"x\")\n\x20 }\n}\n",
    );
    let (text, graph) = graph_for("dense", &body);
    // The cycle's first handler uses `Files`: one direct path.
    let (_, paths, _) = graph.all_paths(given_entry(&text, 0)).unwrap();
    assert_eq!(paths.len(), 1);
    // `Idle` reaches it through `A1` in a shortest chain of two calls... and
    // every other route is a distinct simple path, bounded by the cap.
    let idle = given_entry(&text, 1);
    let w = graph.witness(idle).expect("Idle reaches Files via A1");
    assert_eq!(w.path.steps.len(), 3);
    let (_, all, truncated) = graph.all_paths(idle).unwrap();
    assert!(all.len() <= bynk_check::capability_paths::MAX_PATHS);
    assert!(truncated, "dense graph exceeds the path cap");
    assert_eq!(all[0], w.path);
}

// ---- #2534: chains that continue into the unit providing the capability ----

use bynk_check::capability_paths::{CutReason, FileCapabilityPaths};
use std::path::PathBuf;

/// Analyse a multi-unit project laid out as `(relative path, text)`; return the
/// texts by path and every file's graph.
fn units(tag: &str, files: &[(&str, &str)]) -> (Vec<(PathBuf, String)>, FileCapabilityPaths) {
    let root = std::env::temp_dir().join(format!("bynk_cappaths_u_{}_{tag}", std::process::id()));
    let src = root.join("src");
    for (name, text) in files {
        let at = src.join(name);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }
    let result = diagnose_project(
        &src,
        &bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(src.clone())),
    );
    let graphs = result.capability_paths.clone();
    let texts = files
        .iter()
        .map(|(n, t)| (PathBuf::from(n), t.to_string()))
        .collect();
    let _ = fs::remove_dir_all(&root);
    (texts, graphs)
}

/// The graph of the file whose path ends with `name`, and the `given` entry the
/// cursor at the first `needle` in that file's text lands on.
fn entry_in<'a>(
    texts: &'a [(PathBuf, String)],
    graphs: &'a FileCapabilityPaths,
    name: &str,
    needle: &str,
) -> (&'a CapabilityGraph, bynk_syntax::span::Span) {
    let text = &texts.iter().find(|(p, _)| p.ends_with(name)).unwrap().1;
    let at = text.find(needle).unwrap_or_else(|| panic!("no `{needle}`"));
    let graph = graphs
        .iter()
        .find(|(p, _)| p.ends_with(name))
        .map(|(_, g)| g)
        .unwrap_or_else(|| panic!("no graph for {name}"));
    let (entry, _) = graph
        .entry_at(at + 1)
        .unwrap_or_else(|| panic!("no `given` entry at `{needle}`"));
    (graph, entry)
}

const RATES: &str = "context shop.rates\n\
    \n\
    exports capability { Rates }\n\
    \n\
    capability Rates { fn rate() -> Effect[Int] }\n\
    \n\
    provides Rates = FlatRates { fn rate() -> Effect[Int] { 2 } }\n";

const FEES: &str = "context shop.fees\n\
    \n\
    consumes shop.rates as Rates\n\
    \n\
    exports capability { Fees }\n\
    \n\
    capability Fees { fn fee() -> Effect[Int] }\n\
    \n\
    provides Fees = FlatFees given Rates.Rates {\n\
    \x20 fn fee() -> Effect[Int] {\n\
    \x20   let r <- Rates.Rates.rate()\n\
    \x20   Effect.pure(10 * r)\n\
    \x20 }\n\
    }\n";

const ORDERS: &str = "context shop.orders\n\
    \n\
    consumes shop.fees as Fees\n\
    \n\
    service charge {\n\
    \x20 on call() -> Effect[Int] by Caller given Fees.Fees {\n\
    \x20   Fees.Fees.fee()\n\
    \x20 }\n\
    }\n";

fn step_kinds(steps: &[PathStep]) -> Vec<String> {
    steps
        .iter()
        .map(|s| match s {
            PathStep::Call { agent, handler, .. } => format!("call {agent}.{handler}"),
            PathStep::Use { .. } => "use".to_string(),
            PathStep::Provided { unit, provider, .. } => format!("{provider}@{unit}"),
            PathStep::Cut {
                unit,
                capability,
                reason,
                ..
            } => {
                format!("cut {unit}.{capability} {reason:?}")
            }
        })
        .collect()
}

/// A handler `given` another unit's capability: the witness is the use, then the
/// provider in `shop.fees`, then the provider `shop.fees` is itself `given`, in
/// `shop.rates`. The checker's own witness (one unit) is unchanged.
#[test]
fn a_chain_continues_into_the_units_that_provide_the_capability() {
    let (texts, graphs) = units(
        "chain",
        &[
            ("shop/rates.bynk", RATES),
            ("shop/fees.bynk", FEES),
            ("shop/orders.bynk", ORDERS),
        ],
    );
    let (graph, entry) = entry_in(&texts, &graphs, "orders.bynk", "Fees.Fees {");
    let own = graph.witness(entry).expect("the unit's own witness");
    assert_eq!(
        step_kinds(&own.path.steps),
        ["use"],
        "within the unit it ends at the use"
    );
    let w = graph
        .witness_across(entry, &graphs)
        .expect("a continued witness");
    assert_eq!(
        step_kinds(&w.path.steps),
        ["use", "FlatFees@shop.fees", "FlatRates@shop.rates"]
    );
    // Each hop's site is the provider's name, in the other unit's file.
    let fees = &texts
        .iter()
        .find(|(p, _)| p.ends_with("fees.bynk"))
        .unwrap()
        .1;
    let s = w.path.steps[1].site();
    assert_eq!(&fees[s.start..s.end], "FlatFees");
    let (_, paths, truncated) = graph.all_paths_across(entry, &graphs).unwrap();
    assert!(!truncated);
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0], w.path);
}

/// A capability of the unit's own has no continuation: the entry is as before.
#[test]
fn a_units_own_capability_is_not_continued() {
    let (text, graph) = graph_for("own_cap", CHAIN);
    let entry = given_entry(&text, 0);
    assert!(graph.provided_by(entry).is_none());
    let project = FileCapabilityPaths::new();
    assert_eq!(
        graph.witness_across(entry, &project).unwrap(),
        graph.witness(entry).unwrap().clone()
    );
    assert_eq!(
        graph.all_paths_across(entry, &project),
        graph.all_paths(entry)
    );
}

/// A chain that passes more providers than the bound is cut there, and says so.
#[test]
fn a_chain_past_the_depth_bound_is_cut() {
    // u0 provides C0 given u1.C1, ... u{n-1} provides C{n-1}: three more providers than the bound.
    let n = bynk_check::capability_paths::MAX_PROVIDER_DEPTH + 3;
    let mut files: Vec<(String, String)> = Vec::new();
    for i in 0..n {
        let consumes = if i + 1 < n {
            format!("consumes shop.u{} as N\n\n", i + 1)
        } else {
            String::new()
        };
        let given = if i + 1 < n {
            format!(" given N.C{}", i + 1)
        } else {
            String::new()
        };
        let uses_body = if i + 1 < n {
            format!("let r <- N.C{}.op()\n    Effect.pure(r)", i + 1)
        } else {
            "Effect.pure(1)".to_string()
        };
        files.push((
            format!("shop/u{i}.bynk"),
            format!(
                "context shop.u{i}\n\n{consumes}exports capability {{ C{i} }}\n\n\
                 capability C{i} {{ fn op() -> Effect[Int] }}\n\n\
                 provides C{i} = P{i}{given} {{\n  fn op() -> Effect[Int] {{\n    {uses_body}\n  }}\n}}\n"
            ),
        ));
    }
    files.push((
        "shop/top.bynk".to_string(),
        "context shop.top\n\nconsumes shop.u0 as U\n\n\
         service go {\n  on call() -> Effect[Int] by Caller given U.C0 {\n    U.C0.op()\n  }\n}\n"
            .to_string(),
    ));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (texts, graphs) = units("depth", &refs);
    let (graph, entry) = entry_in(&texts, &graphs, "top.bynk", "U.C0 {");
    let w = graph.witness_across(entry, &graphs).expect("a witness");
    let kinds = step_kinds(&w.path.steps);
    assert_eq!(kinds[0], "use");
    let last = kinds.last().unwrap();
    assert!(
        last.starts_with("cut ") && last.ends_with("Depth"),
        "{kinds:?}"
    );
    let providers = kinds.iter().filter(|k| k.contains('@')).count();
    assert_eq!(
        providers,
        bynk_check::capability_paths::MAX_PROVIDER_DEPTH,
        "{kinds:?}"
    );
    assert!(matches!(
        w.path.steps.last(),
        Some(PathStep::Cut {
            reason: CutReason::Depth,
            ..
        })
    ));
}

/// Units that consume one another (which the checker reports as
/// `bynk.context.consumes_cycle`) must not make the walk loop: the chain stops where
/// a capability repeats, and the step says it was a cycle.
#[test]
fn mutual_consumes_cut_the_chain_at_the_repeat() {
    let a = "context shop.a\n\nconsumes shop.b as B\n\nexports capability { Fa }\n\n\
             capability Fa { fn fa() -> Effect[Int] }\n\n\
             provides Fa = FaImpl given B.Fb {\n  fn fa() -> Effect[Int] {\n    B.Fb.fb()\n  }\n}\n";
    let b = "context shop.b\n\nconsumes shop.a as A\n\nexports capability { Fb }\n\n\
             capability Fb { fn fb() -> Effect[Int] }\n\n\
             provides Fb = FbImpl given A.Fa {\n  fn fb() -> Effect[Int] {\n    A.Fa.fa()\n  }\n}\n";
    let top = "context shop.top\n\nconsumes shop.a as A\n\n\
               service go {\n  on call() -> Effect[Int] by Caller given A.Fa {\n    A.Fa.fa()\n  }\n}\n";
    let (texts, graphs) = units(
        "cycle_units",
        &[
            ("shop/a.bynk", a),
            ("shop/b.bynk", b),
            ("shop/top.bynk", top),
        ],
    );
    let (graph, entry) = entry_in(&texts, &graphs, "top.bynk", "A.Fa {");
    let w = graph.witness_across(entry, &graphs).expect("a witness");
    assert_eq!(
        step_kinds(&w.path.steps),
        [
            "use",
            "FaImpl@shop.a",
            "FbImpl@shop.b",
            "cut shop.a.Fa Cycle"
        ]
    );
    let (_, paths, truncated) = graph.all_paths_across(entry, &graphs).unwrap();
    assert_eq!(paths.len(), 1);
    assert!(!truncated);
}

/// A capability `consumes shop.fees { Fees }` flattens to its bare name is continued
/// like an aliased one.
#[test]
fn a_flattened_capability_continues_into_its_provider() {
    let orders = "context shop.orders\n\nconsumes shop.fees { Fees }\n\n\
                  service charge {\n  on call() -> Effect[Int] by Caller given Fees {\n    Fees.fee()\n  }\n}\n";
    let (texts, graphs) = units(
        "flat",
        &[
            ("shop/rates.bynk", RATES),
            ("shop/fees.bynk", FEES),
            ("shop/orders.bynk", orders),
        ],
    );
    let (graph, entry) = entry_in(&texts, &graphs, "orders.bynk", "Fees {");
    let w = graph.witness_across(entry, &graphs).expect("a witness");
    assert_eq!(
        step_kinds(&w.path.steps),
        ["use", "FlatFees@shop.fees", "FlatRates@shop.rates"]
    );
}

/// A prefix that is the consumed context's qualified name, not an alias.
#[test]
fn a_qualified_prefix_continues_into_its_provider() {
    let orders = "context shop.orders\n\nconsumes shop.fees\n\n\
                  service charge {\n  on call() -> Effect[Int] by Caller given shop.fees.Fees {\n    shop.fees.Fees.fee()\n  }\n}\n";
    let (texts, graphs) = units(
        "qualified",
        &[
            ("shop/rates.bynk", RATES),
            ("shop/fees.bynk", FEES),
            ("shop/orders.bynk", orders),
        ],
    );
    let (graph, entry) = entry_in(&texts, &graphs, "orders.bynk", "shop.fees.Fees {");
    let w = graph.witness_across(entry, &graphs).expect("a witness");
    assert_eq!(
        step_kinds(&w.path.steps),
        ["use", "FlatFees@shop.fees", "FlatRates@shop.rates"]
    );
}

const SURCHARGE_BASE: &str = "context shop.base\n\n\
    exports capability { Base }\n\ncapability Base { fn base() -> Effect[Int] }\n\n\
    provides Base = OneBase { fn base() -> Effect[Int] { 1 } }\n";

const SURCHARGE: &str = "context shop.surcharge\n\nconsumes shop.base as Base\n\n\
    exports capability { Surcharge }\n\ncapability Surcharge { fn extra() -> Effect[Int] }\n\n\
    provides Surcharge = FlatSurcharge given Base.Base {\n  fn extra() -> Effect[Int] {\n    Base.Base.base()\n  }\n}\n";

/// A provider that is `given` two capabilities of other units has a chain for each:
/// the witness is the shorter, the full set lists both, shortest first.
#[test]
fn a_provider_given_two_capabilities_has_a_chain_for_each() {
    let fees = "context shop.fees\n\nconsumes shop.rates as Rates\nconsumes shop.surcharge as Sur\n\n\
        exports capability { Fees }\n\ncapability Fees { fn fee() -> Effect[Int] }\n\n\
        provides Fees = TwoFees given Rates.Rates, Sur.Surcharge {\n  fn fee() -> Effect[Int] {\n\
        \x20   let r <- Rates.Rates.rate()\n    let s <- Sur.Surcharge.extra()\n    Effect.pure(r + s)\n  }\n}\n";
    let (texts, graphs) = units(
        "two",
        &[
            ("shop/rates.bynk", RATES),
            ("shop/base.bynk", SURCHARGE_BASE),
            ("shop/surcharge.bynk", SURCHARGE),
            ("shop/fees.bynk", fees),
            ("shop/orders.bynk", ORDERS),
        ],
    );
    let (graph, entry) = entry_in(&texts, &graphs, "orders.bynk", "Fees.Fees {");
    let w = graph.witness_across(entry, &graphs).expect("a witness");
    assert_eq!(
        step_kinds(&w.path.steps),
        ["use", "TwoFees@shop.fees", "FlatRates@shop.rates"],
        "the shorter chain is the witness"
    );
    let (_, paths, truncated) = graph.all_paths_across(entry, &graphs).unwrap();
    assert!(!truncated);
    let all: Vec<Vec<String>> = paths.iter().map(|p| step_kinds(&p.steps)).collect();
    assert_eq!(
        all,
        [
            vec!["use", "TwoFees@shop.fees", "FlatRates@shop.rates"],
            vec![
                "use",
                "TwoFees@shop.fees",
                "FlatSurcharge@shop.surcharge",
                "OneBase@shop.base"
            ],
        ]
    );
}

/// Two `given` entries that need no further provider of the project's end the same
/// chain: it is listed once.
#[test]
fn chains_that_end_at_the_same_provider_are_listed_once() {
    let fees = "context shop.fees\n\nconsumes bynk { Clock, Logger }\n\n\
        exports capability { Fees }\n\ncapability Fees { fn fee() -> Effect[Int] }\n\n\
        provides Fees = LoggedFees given Clock, Logger {\n  fn fee() -> Effect[Int] {\n\
        \x20   let _ <- Logger.info(\"fee\")\n    let _ <- Clock.now()\n    Effect.pure(1)\n  }\n}\n";
    let (texts, graphs) = units(
        "dedupe",
        &[("shop/fees.bynk", fees), ("shop/orders.bynk", ORDERS)],
    );
    let (graph, entry) = entry_in(&texts, &graphs, "orders.bynk", "Fees.Fees {");
    let (_, paths, _) = graph.all_paths_across(entry, &graphs).unwrap();
    assert_eq!(
        paths.len(),
        1,
        "{:?}",
        paths
            .iter()
            .map(|p| step_kinds(&p.steps))
            .collect::<Vec<_>>()
    );
    assert_eq!(step_kinds(&paths[0].steps), ["use", "LoggedFees@shop.fees"]);
}

/// A chain of exactly the bound's providers whose last needs nothing of the project's
/// ends there: it is not cut.
#[test]
fn a_chain_that_ends_at_the_depth_bound_is_not_cut() {
    let n = bynk_check::capability_paths::MAX_PROVIDER_DEPTH;
    let mut files: Vec<(String, String)> = Vec::new();
    for i in 0..n {
        let last = i + 1 == n;
        let consumes = if last {
            "consumes bynk { Clock }\n\n".to_string()
        } else {
            format!("consumes shop.u{} as N\n\n", i + 1)
        };
        let given = if last {
            " given Clock".to_string()
        } else {
            format!(" given N.C{}", i + 1)
        };
        let body = if last {
            "let _ <- Clock.now()\n    Effect.pure(1)".to_string()
        } else {
            format!("let r <- N.C{}.op()\n    Effect.pure(r)", i + 1)
        };
        files.push((
            format!("shop/u{i}.bynk"),
            format!(
                "context shop.u{i}\n\n{consumes}exports capability {{ C{i} }}\n\n\
                 capability C{i} {{ fn op() -> Effect[Int] }}\n\n\
                 provides C{i} = P{i}{given} {{\n  fn op() -> Effect[Int] {{\n    {body}\n  }}\n}}\n"
            ),
        ));
    }
    files.push((
        "shop/top.bynk".to_string(),
        "context shop.top\n\nconsumes shop.u0 as U\n\n\
         service go {\n  on call() -> Effect[Int] by Caller given U.C0 {\n    U.C0.op()\n  }\n}\n"
            .to_string(),
    ));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (texts, graphs) = units("depth_exact", &refs);
    let (graph, entry) = entry_in(&texts, &graphs, "top.bynk", "U.C0 {");
    let w = graph.witness_across(entry, &graphs).expect("a witness");
    let kinds = step_kinds(&w.path.steps);
    assert!(!kinds.iter().any(|k| k.starts_with("cut")), "{kinds:?}");
    assert_eq!(
        kinds.iter().filter(|k| k.contains('@')).count(),
        n,
        "{kinds:?}"
    );
}

/// A call to an operation the capability does not have is not a reason for the `given`.
#[test]
fn a_call_to_an_unknown_operation_is_not_a_reason() {
    let orders = "context shop.orders\n\nconsumes shop.fees as Fees\n\n\
                  service charge {\n  on call() -> Effect[Int] by Caller given Fees.Fees {\n    Fees.Fees.nope()\n  }\n}\n";
    let (texts, graphs) = units(
        "unknown_op",
        &[
            ("shop/rates.bynk", RATES),
            ("shop/fees.bynk", FEES),
            ("shop/orders.bynk", orders),
        ],
    );
    let (graph, entry) = entry_in(&texts, &graphs, "orders.bynk", "Fees.Fees {");
    assert!(graph.witness(entry).is_none());
}
