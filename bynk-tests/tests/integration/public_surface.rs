//! `design/surface.txt` lists what 1.x promises by name, and every gate, exactly as the compiler has
//! them (feature gates track S2, #5626). `cargo xtask check-pending --base` compares two revisions
//! of the file, so a public name that forgets its gate shows up as a new `stable` line.
//!
//! Regenerate with:
//!
//!     BYNK_BLESS=1 cargo test -p bynk-tests --test it public_surface::

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use bynk_check::kernel_methods::{ALL_METHODS, ENUM_RECEIVER_TABLE, ORD_RECEIVER_TABLE};
use bynk_check::kernel_op::{ALL_STATICS, ALL_STORE_OPS};
use bynk_std::{GateOutcome, Stability, Unit, UnitKind};
use bynk_syntax::ast::{Commons, CommonsItem, FnName, HTTP_VARIANTS, QUEUE_VARIANTS, SourceUnit};

const HEADER: &str = "\
# What Bynk 1.x promises by name, and every gate. Generated: do not edit by hand.
#
#   stable NAME SINCE          under the promise since release SINCE
#   experimental GATE SINCE    needs GATE in `[unstable] allow`
#   closed GATE OUTCOME IN     a gate that was `stable` or `removed` in release IN
#
# Regenerate with: BYNK_BLESS=1 cargo test -p bynk-tests --test it public_surface::
# `cargo xtask check-pending --base REV` compares it with REV (design/pending/README.md). It holds
# library names only: new syntax adds no line here.
";

fn page() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../design/surface.txt")
}

/// The public names of a first-party unit: the unit, what it exports, each capability's operations
/// and each type's own functions.
fn unit_names(unit: &Unit) -> BTreeSet<String> {
    let tokens = bynk_syntax::lexer::tokenize(unit.source).unwrap();
    let items = match bynk_syntax::parser::parse_unit(&tokens, unit.source).unwrap() {
        SourceUnit::Adapter(adapter) => adapter.items,
        SourceUnit::Commons(Commons { items, .. }) => items,
        _ => panic!("`{}` is neither an adapter nor a commons", unit.name),
    };
    let exported = bynk_std::exported_names(unit);
    let mut out = BTreeSet::from([unit.name.to_string()]);
    let mut add = |item: &str, member: Option<&str>| {
        // A commons exports all it declares. An adapter's helper stays its own.
        if unit.kind == UnitKind::Commons || exported.contains(&item) {
            let member = member.map(|m| format!(".{m}")).unwrap_or_default();
            out.insert(format!("{}.{item}{member}", unit.name));
        }
    };
    for item in &items {
        match item {
            CommonsItem::Type(t) => add(&t.name.name, None),
            CommonsItem::Capability(c) => {
                add(&c.name.name, None);
                for op in &c.ops {
                    add(&c.name.name, Some(&op.name.name));
                }
            }
            CommonsItem::Fn(f) => match &f.name {
                FnName::Free(name) => add(&name.name, None),
                FnName::Method {
                    type_name,
                    method_name,
                } => add(&type_name.name, Some(&method_name.name)),
            },
            // A class behind a capability, which no program names.
            CommonsItem::Provider(_) => {}
            other => panic!(
                "`{}` declares a kind of item this list does not know: say here whether a program \
                 can name it\n{other:?}",
                unit.name
            ),
        }
    }
    out
}

/// The names the language provides with no unit to declare them, spelt under `bynk`.
fn built_in_names() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let ord_and_enum = [("Ord", ORD_RECEIVER_TABLE), ("Enum", ENUM_RECEIVER_TABLE)];
    for (receiver, table) in ALL_METHODS.iter().chain(ALL_STATICS).chain(&ord_and_enum) {
        let receiver = match *receiver {
            // The one built-in type an importable commons owns.
            "HtmlRewriter" => "html.rewriter.HtmlRewriter".to_string(),
            other => other.replace(' ', ""),
        };
        out.extend(table.iter().map(|m| format!("bynk.{receiver}.{}", m.name)));
    }
    for (kind, table) in ALL_STORE_OPS {
        out.extend(
            table
                .iter()
                .map(|m| format!("bynk.store.{kind}.{}", m.name)),
        );
    }
    out.extend(
        HTTP_VARIANTS
            .iter()
            .map(|v| format!("bynk.HttpResult.{}", v.name)),
    );
    out.extend(
        QUEUE_VARIANTS
            .iter()
            .map(|v| format!("bynk.QueueResult.{}", v.name)),
    );
    out
}

/// `(state, name)` to the rest of the line, except a `SINCE`, which the code does not know.
fn shipped() -> BTreeMap<(&'static str, String), Option<String>> {
    let mut out = BTreeMap::new();
    let units = bynk_std::UNITS.iter().flat_map(unit_names);
    for name in units.chain(built_in_names()) {
        if bynk_std::stability_of(&name) != Some(Stability::Experimental) {
            out.insert(("stable", name), None);
        }
    }
    for gate in bynk_std::experimental_items() {
        out.insert(("experimental", gate), None);
    }
    for gate in bynk_std::CLOSED_GATES {
        let outcome = match gate.outcome {
            GateOutcome::Stable => "stable",
            GateOutcome::Removed => "removed",
        };
        out.insert(
            ("closed", gate.name.to_string()),
            Some(format!("{outcome} {}", gate.release)),
        );
    }
    out
}

#[test]
fn the_list_of_public_names_matches_the_compiler() {
    let committed = std::fs::read_to_string(page()).unwrap_or_default();
    let mut listed: BTreeMap<(&str, String), String> = BTreeMap::new();
    for line in committed.lines().filter(|l| !l.starts_with('#')) {
        let mut words = line.splitn(3, ' ');
        let (Some(state), Some(name), Some(rest)) = (words.next(), words.next(), words.next())
        else {
            panic!("design/surface.txt: not a line of the list: {line:?}");
        };
        listed.insert((state, name.to_string()), rest.to_string());
    }
    // A new name is in the release `main` is building.
    let mut version = env!("CARGO_PKG_VERSION").split('.');
    let next = format!("{}.{}", version.next().unwrap(), version.next().unwrap());
    let mut text = HEADER.to_string();
    for ((state, name), rest) in shipped() {
        let rest = rest
            .or_else(|| listed.get(&(state, name.clone())).cloned())
            .unwrap_or_else(|| next.clone());
        text.push_str(&format!("{state} {name} {rest}\n"));
    }
    if std::env::var_os("BYNK_BLESS").is_some() {
        std::fs::write(page(), text).unwrap();
        return;
    }
    let lines = |t: &str| t.lines().map(str::to_string).collect::<BTreeSet<_>>();
    let (want, have) = (lines(&text), lines(&committed));
    assert!(
        text == committed,
        "design/surface.txt does not match the compiler\n  missing: {:#?}\n  stale: {:#?}\n\
         Regenerate with: BYNK_BLESS=1 cargo test -p bynk-tests --test it public_surface::\n\
         A new `stable` line is a promise for all of 1.x. If the feature is new, give it a gate \
         (design/pending/README.md).",
        want.difference(&have).collect::<Vec<_>>(),
        have.difference(&want).collect::<Vec<_>>(),
    );
}
