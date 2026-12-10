//! #2534: the hover and the "Show capability path" action when a chain continues into
//! the unit that provides the capability. A three-unit project (`shop.orders` is given
//! `shop.fees`' `Fees`, whose provider is given `shop.rates`' `Rates`), so the links
//! must name the other units' files; and units that consume one another, whose chain
//! is cut at the repeat and says so.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use bynk_lsp::capability_path::{PathView, all_paths, hover_section, show_action};
use tower_lsp::lsp_types::{CodeActionOrCommand, Url};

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

const A: &str = "context shop.a\n\nconsumes shop.b as B\n\nexports capability { Fa }\n\n\
    capability Fa { fn fa() -> Effect[Int] }\n\n\
    provides Fa = FaImpl given B.Fb {\n  fn fa() -> Effect[Int] {\n    B.Fb.fb()\n  }\n}\n";

const B: &str = "context shop.b\n\nconsumes shop.a as A\n\nexports capability { Fb }\n\n\
    capability Fb { fn fb() -> Effect[Int] }\n\n\
    provides Fb = FbImpl given A.Fa {\n  fn fb() -> Effect[Int] {\n    A.Fa.fa()\n  }\n}\n";

const TOP: &str = "context shop.top\n\nconsumes shop.a as A\n\n\
    service go {\n  on call() -> Effect[Int] by Caller given A.Fa {\n    A.Fa.fa()\n  }\n}\n";

struct Project {
    root: PathBuf,
    result: bynk_ide::ProjectDiagnostics,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.root.parent().unwrap());
    }
}

fn project(tag: &str, files: &[(&str, &str)]) -> Project {
    let top = std::env::temp_dir().join(format!("bynk_lsp_capunits_{}_{tag}", std::process::id()));
    let root = top.join("src");
    for (name, text) in files {
        let at = root.join("shop").join(name);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let result = bynk_ide::diagnose_project(&root, &sources);
    Project { root, result }
}

fn snapshots(p: &Project) -> HashMap<PathBuf, String> {
    p.result
        .capability_paths
        .keys()
        .map(|rel| {
            let text = p
                .result
                .files
                .iter()
                .find(|f| f.source_path.ends_with(rel) || rel.ends_with(&f.source_path))
                .map(|f| f.text.clone())
                .unwrap_or_default();
            (rel.clone(), text)
        })
        .collect()
}

fn view<'a>(p: &'a Project, snaps: &'a HashMap<PathBuf, String>, rel: &'a Path) -> PathView<'a> {
    PathView {
        graphs: &p.result.capability_paths,
        snapshots: snaps,
        project_root: &p.root,
        rel,
    }
}

fn rel_of(p: &Project, name: &str) -> PathBuf {
    p.result
        .capability_paths
        .keys()
        .find(|k| k.ends_with(name))
        .unwrap_or_else(|| panic!("{name} has no capability paths"))
        .clone()
}

/// A cursor on the capability named in the `given` of `text`.
fn at_given(text: &str, written: &str) -> usize {
    text.find(&format!("given {written}")).unwrap() + "given ".len() + 1
}

fn chain_project(tag: &str) -> Project {
    project(
        tag,
        &[
            ("rates.bynk", RATES),
            ("fees.bynk", FEES),
            ("orders.bynk", ORDERS),
        ],
    )
}

#[test]
fn hover_names_each_provider_and_links_into_its_own_file() {
    let p = chain_project("hover");
    let snaps = snapshots(&p);
    let rel = rel_of(&p, "orders.bynk");
    let offset = at_given(&snaps[&rel], "Fees.Fees");
    let md = hover_section(&view(&p, &snaps, &rel), offset).expect("a path section");
    assert!(md.contains("`charge.call` needs `Fees` directly"), "{md}");
    assert!(md.contains("provided for `Fees` by [`FlatFees`]"), "{md}");
    assert!(md.contains("provided for `Rates` by [`FlatRates`]"), "{md}");
    // Each hop's link lands in the file of the unit it names.
    let line = |needle: &str| md.lines().find(|l| l.contains(needle)).unwrap().to_string();
    assert!(line("`FlatFees`").contains("fees.bynk#L"), "{md}");
    assert!(line("`FlatRates`").contains("rates.bynk#L"), "{md}");
    assert!(!md.contains("cut"), "a chain that ends is not cut: {md}");
}

#[test]
fn the_action_lists_the_use_then_a_location_in_each_providing_unit() {
    let p = chain_project("action");
    let snaps = snapshots(&p);
    let rel = rel_of(&p, "orders.bynk");
    let offset = at_given(&snaps[&rel], "Fees.Fees");
    let all = all_paths(&view(&p, &snaps, &rel), offset).expect("paths");
    assert_eq!(all.paths, 1);
    assert!(!all.truncated);
    let files: Vec<String> = all.by_path[0]
        .iter()
        .map(|l| l.uri.path().rsplit('/').next().unwrap().to_string())
        .collect();
    assert_eq!(files, ["orders.bynk", "fees.bynk", "rates.bynk"]);
    let uri = Url::from_file_path(p.root.join("shop/orders.bynk")).unwrap();
    let Some(CodeActionOrCommand::CodeAction(action)) =
        show_action(&view(&p, &snaps, &rel), &uri, offset)
    else {
        panic!("an action on the given entry");
    };
    assert_eq!(action.title, "Show capability path for `Fees`");
    let args = action.command.unwrap().arguments.unwrap();
    assert_eq!(args[2].as_array().unwrap().len(), 3, "three peek locations");
}

#[test]
fn units_that_consume_one_another_cut_the_chain_and_say_so() {
    let p = project("cycle", &[("a.bynk", A), ("b.bynk", B), ("top.bynk", TOP)]);
    let snaps = snapshots(&p);
    let rel = rel_of(&p, "top.bynk");
    let offset = at_given(&snaps[&rel], "A.Fa");
    let md = hover_section(&view(&p, &snaps, &rel), offset).expect("a path section");
    assert!(
        md.contains("`FaImpl`") && md.contains("in `shop.a`"),
        "{md}"
    );
    assert!(
        md.contains("`FbImpl`") && md.contains("in `shop.b`"),
        "{md}"
    );
    assert!(
        md.contains("chain cut") && md.contains("`shop.a.Fa` is already on this chain"),
        "{md}"
    );
    // The action lists the same chain, its cut included, as one path.
    let all = all_paths(&view(&p, &snaps, &rel), offset).expect("paths");
    assert_eq!(all.paths, 1);
    assert_eq!(all.by_path[0].len(), 4, "use, two providers, the cut");
}

/// An own-unit capability's hover is as it was: no provider continuation.
#[test]
fn a_capability_the_unit_declares_itself_is_not_continued() {
    let p = project("own", &[("rates.bynk", RATES)]);
    let snaps = snapshots(&p);
    let rel = rel_of(&p, "rates.bynk");
    // `Rates` has no `given` entries of its own, so there is nothing to hover.
    assert!(hover_section(&view(&p, &snaps, &rel), 0).is_none());
}
