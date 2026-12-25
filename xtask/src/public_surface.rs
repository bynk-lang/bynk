//! What a change does to the names 1.x promises (feature gates track S2, #5626).
//!
//! `design/surface.txt` lists every stable library name, every open gate and every closed one, and a
//! test in `bynk-tests` holds it to the compiler. This module compares two revisions of the list and
//! holds the difference to what the change's own pending files declare. So a new item that forgets
//! its gate is caught as a new `stable` line, whatever its author wrote in `surface:`.
//!
//! It sees names only. New syntax adds none, so for syntax the declaration and its review are all
//! there is.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::Pending;
use crate::stamp::Version;
use crate::surface::{Change, Surface};

/// The list, from the repository's root.
pub const LIST_PATH: &str = "design/surface.txt";

/// The list at one revision.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct List {
    /// Each promised name, and the release (`1.2`) it is promised since.
    pub stable: BTreeMap<String, String>,
    /// Each open gate, and the release that opened it.
    pub experimental: BTreeMap<String, String>,
    /// Each closed gate: `(outcome, release)`.
    pub closed: BTreeMap<String, (String, String)>,
}

/// Read the list. A line that is not one of its three forms is an error, never skipped.
pub fn parse(text: &str) -> Result<List, Vec<String>> {
    let mut list = List::default();
    let mut errors = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let words: Vec<&str> = line.split(' ').collect();
        let fresh = match words[..] {
            ["stable", name, since] => list.stable.insert(name.into(), since.into()).is_none(),
            ["experimental", gate, since] => list
                .experimental
                .insert(gate.into(), since.into())
                .is_none(),
            ["closed", gate, outcome @ ("stable" | "removed"), release] => list
                .closed
                .insert(gate.into(), (outcome.into(), release.into()))
                .is_none(),
            _ => {
                errors.push(format!("{LIST_PATH}: not a line of the list: {line:?}"));
                continue;
            }
        };
        if !fresh {
            errors.push(format!("{LIST_PATH}: listed twice: {line:?}"));
        }
    }
    if errors.is_empty() {
        Ok(list)
    } else {
        Err(errors)
    }
}

/// What `own`, the change's own pending files, fails to declare about the move from `before` to
/// `after`, on a tree at `version`. `covered` holds the gates that a program in the compatibility
/// corpus names.
pub fn problems(
    before: &List,
    after: &List,
    own: &[Pending],
    covered: &BTreeSet<String>,
    version: Version,
) -> Vec<String> {
    let mut out = Vec::new();
    let next = format!("{}.{}", version.major, version.minor);
    let declares = |p: &Pending, tier: Surface| p.surface.contains(&tier);
    let promised = |p: &Pending| {
        [
            Surface::Foundations,
            Surface::StableCore,
            Surface::StablePlatform,
        ]
        .into_iter()
        .any(|tier| declares(p, tier))
    };
    let promotes: BTreeSet<&String> = own.iter().flat_map(|p| &p.stabilises).collect();

    // A name that joins the promise.
    if !own.iter().any(|p| p.ungated.is_some()) && promotes.is_empty() {
        for name in after.stable.keys() {
            if !before.stable.contains_key(name) {
                out.push(format!(
                    "`{name}` is new and has no gate, so 1.x would promise it. Put it behind a \
                     gate, or say in `ungated:` why it needs none"
                ));
            }
        }
    }
    // A name that leaves it. One no release has carried may go.
    for (name, since) in &before.stable {
        let released = *since != next;
        let declared = own.iter().any(|p| p.breaking.is_some() && promised(p));
        if released && !after.stable.contains_key(name) && !declared {
            out.push(format!(
                "`{name}` is promised since {since} and this change withdraws it: that needs \
                 `breaking:`, with the promised tier it belongs to in `surface:`"
            ));
        }
    }

    // A gate that opens.
    for gate in after.experimental.keys() {
        if !before.experimental.contains_key(gate)
            && !own.iter().any(|p| declares(p, Surface::Experimental))
        {
            out.push(format!(
                "the gate `{gate}` is new: that needs `surface: experimental`"
            ));
        }
    }
    // A gate that is no longer open must be remembered, or a project that lists it stops building.
    for (gate, since) in &before.experimental {
        let gone = !after.experimental.contains_key(gate) && !after.closed.contains_key(gate);
        if gone && *since != next {
            out.push(format!(
                "the gate `{gate}` is gone, so every project that lists it would stop building: \
                 add it to `CLOSED_GATES` in `bynk-std/src/lib.rs`"
            ));
        }
    }
    for (gate, (outcome, release)) in &after.closed {
        if before.closed.contains_key(gate) {
            continue;
        }
        if !before.experimental.contains_key(gate) {
            out.push(format!("`{gate}` is closed, but it was not an open gate"));
        }
        if after.experimental.contains_key(gate) {
            out.push(format!("the gate `{gate}` is both open and closed"));
        }
        if *release != next {
            out.push(format!(
                "the gate `{gate}` closes in {next}, the release being built, not in {release}"
            ));
        }
        if outcome == "stable" {
            if !promotes.contains(gate) {
                out.push(format!(
                    "the gate `{gate}` is promoted: that needs `stabilises: {gate}`"
                ));
            }
            if !covered.contains(gate) {
                out.push(format!(
                    "the gate `{gate}` is promoted, and no program in the compatibility corpus \
                     holds the promise: add one to `bynk-tests/compat/sources.toml` with \
                     `stabilises = [\"{gate}\"]`"
                ));
            }
        } else if !own
            .iter()
            .any(|p| p.breaking.is_some() && declares(p, Surface::Experimental))
        {
            out.push(format!(
                "the feature behind `{gate}` is removed: that needs `surface: experimental` and \
                 `breaking:`"
            ));
        }
    }
    for (gate, was) in &before.closed {
        if after.closed.get(gate) != Some(was) {
            out.push(format!(
                "`{gate}` closed in {}: a closed gate keeps its line for good",
                was.1
            ));
        }
    }
    for gate in promotes {
        let closes = after.closed.get(gate).is_some_and(|(o, _)| o == "stable")
            && !before.closed.contains_key(gate);
        if !closes {
            out.push(format!(
                "`stabilises: {gate}` promotes nothing: `CLOSED_GATES` in `bynk-std/src/lib.rs` \
                 does not gain it as stable"
            ));
        }
    }

    // The release a name dates from decides whether it may be withdrawn, so it is never rewritten.
    let dated = [
        (&before.stable, &after.stable),
        (&before.experimental, &after.experimental),
    ];
    for (was, now) in dated {
        for (name, since) in now {
            let expected = was.get(name).unwrap_or(&next);
            if since != expected {
                out.push(format!(
                    "{LIST_PATH} dates `{name}` from {since}, and it is from {expected}"
                ));
            }
        }
    }
    out
}

/// [`problems`] for the tree at `root` against the revision `base`. Nothing is asked before the
/// promise is in force, or of the change that adds the list.
pub fn check_against(root: &Path, base: &str) -> Result<(), Vec<String>> {
    let Some(change) = Change::read(root, base)? else {
        return Ok(());
    };
    let Some(before) = change.before(LIST_PATH)? else {
        return Ok(());
    };
    let (before, after) = (parse(&before)?, parse(&change.after(LIST_PATH)?)?);
    let mut own = Vec::new();
    for (name, text) in &change.own {
        own.push(crate::validate(name, text)?);
    }
    let covered = crate::compat::sources(root)
        .map_err(|e| vec![e])?
        .into_iter()
        .flat_map(|source| source.stabilises)
        .collect();
    let found = problems(&before, &after, &own, &covered, change.version);
    if found.is_empty() {
        return Ok(());
    }
    let mut errors = vec![format!(
        "{LIST_PATH} changed since {base} in ways this change's own pending file does not declare \
         (design/pending/README.md):"
    )];
    errors.extend(found.into_iter().map(|p| format!("  {p}")));
    Err(errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "# A comment.\n\
                        stable bynk.List.map 1.0\n\
                        stable bynk.List.fresh 1.2\n\
                        experimental bynk.sql.typed 1.0\n\
                        experimental bynk.fresh 1.2\n\
                        closed bynk.old stable 1.1\n";

    /// The problems when `from` becomes `to` in the list, declared by a pending file with `front`.
    fn change(from: &str, to: &str, front: &str) -> Vec<String> {
        assert!(BASE.contains(from), "{from:?}");
        let after = parse(&BASE.replace(from, to)).unwrap();
        let text = format!("---\nchangelog: x\n{front}---\n");
        let own = crate::validate("x.md", &text).unwrap_or_else(|e| panic!("{front:?}: {e:?}"));
        problems(
            &parse(BASE).unwrap(),
            &after,
            &[own],
            &BTreeSet::from(["bynk.sql.typed".to_string()]),
            Version::parse("1.2.0-dev").unwrap(),
        )
    }

    /// `front` declares the change, and `without` leaves out what it needs: one problem, saying
    /// `needs`.
    fn needs(from: &str, to: &str, without: &str, front: &str, needs: &str) {
        let found = change(from, to, without);
        assert!(found.len() == 1 && found[0].contains(needs), "{found:?}");
        assert_eq!(change(from, to, front), Vec::<String>::new());
    }

    const ANCHOR: &str = "# A comment.\n";

    #[test]
    fn a_new_stable_name_needs_a_reason_whatever_the_change_calls_itself() {
        needs(
            ANCHOR,
            "stable bynk.List.chunk 1.2\n",
            "level: patch\nsurface: internal\n",
            "level: minor\nsurface: stable-core\nungated: one meaning\n",
            "`bynk.List.chunk` is new and has no gate",
        );
    }

    #[test]
    fn a_withdrawn_name_is_a_break_once_released() {
        needs(
            "stable bynk.List.map 1.0\n",
            "",
            "level: minor\nsurface: internal\nbreaking: gone\n",
            "level: patch\nsurface: stable-core\nbreaking: gone\nsoundness: x\n",
            "promised since 1.0",
        );
        let unreleased = "stable bynk.List.fresh 1.2\n";
        let quiet = "level: patch\nsurface: internal\n";
        assert!(change(unreleased, "", quiet).is_empty());
    }

    #[test]
    fn a_new_gate_is_experimental() {
        needs(
            ANCHOR,
            "experimental bynk.new 1.2\n",
            "level: minor\nsurface: tooling\n",
            "level: minor\nsurface: experimental\n",
            "the gate `bynk.new` is new",
        );
    }

    #[test]
    fn a_gate_never_just_disappears() {
        let front = "level: minor\nsurface: experimental\nbreaking: gone\n";
        let gone = change("experimental bynk.sql.typed 1.0\n", "", front);
        assert!(
            gone.len() == 1 && gone[0].contains("CLOSED_GATES"),
            "{gone:?}"
        );
        assert!(change("experimental bynk.fresh 1.2\n", "", front).is_empty());
        for to in [
            "",
            "closed bynk.old removed 1.1\n",
            "closed bynk.old stable 1.2\n",
        ] {
            let found = change("closed bynk.old stable 1.1\n", to, front);
            assert!(
                found.len() == 1 && found[0].contains("keeps its line"),
                "{found:?}"
            );
        }
    }

    #[test]
    fn a_promotion_names_its_gate() {
        needs(
            "experimental bynk.sql.typed 1.0\n",
            "closed bynk.sql.typed stable 1.2\nstable bynk.Sql 1.2\n",
            "level: minor\nsurface: stable-core\nungated: x\n",
            "level: minor\nsurface: stable-core\nstabilises: bynk.sql.typed\n",
            "needs `stabilises: bynk.sql.typed`",
        );
        let nothing = change(
            ANCHOR,
            "",
            "level: minor\nsurface: stable-core\nstabilises: bynk.sql.typed\n",
        );
        assert!(nothing[0].contains("promotes nothing"), "{nothing:?}");
    }

    #[test]
    fn a_promotion_needs_a_program_in_the_corpus() {
        // `bynk.fresh` is not in the corpus the helper passes.
        let found = change(
            "experimental bynk.fresh 1.2\n",
            "closed bynk.fresh stable 1.2\n",
            "level: minor\nsurface: foundations\nstabilises: bynk.fresh\n",
        );
        assert!(
            found.len() == 1 && found[0].contains("sources.toml"),
            "{found:?}"
        );
    }

    #[test]
    fn a_removed_feature_is_a_break() {
        needs(
            "experimental bynk.sql.typed 1.0\n",
            "closed bynk.sql.typed removed 1.2\n",
            "level: minor\nsurface: experimental\n",
            "level: minor\nsurface: experimental\nbreaking: `sql` is gone\n",
            "is removed",
        );
    }

    #[test]
    fn a_gate_closes_once_and_in_the_release_being_built() {
        let front = "level: minor\nsurface: experimental\nbreaking: x\n";
        for (from, to, says) in [
            (
                "experimental bynk.sql.typed 1.0\n",
                "closed bynk.sql.typed removed 1.1\n",
                "closes in 1.2",
            ),
            (
                "experimental bynk.sql.typed 1.0\n",
                "experimental bynk.sql.typed 1.0\nclosed bynk.sql.typed removed 1.2\n",
                "both open and closed",
            ),
            (
                ANCHOR,
                "closed bynk.never removed 1.2\n",
                "was not an open gate",
            ),
        ] {
            let found = change(from, to, front);
            assert!(found.len() == 1 && found[0].contains(says), "{found:?}");
        }
    }

    #[test]
    fn a_names_release_is_not_rewritten() {
        let front = "level: minor\nsurface: stable-core\nungated: x\n";
        for (from, to) in [
            ("stable bynk.List.map 1.0\n", "stable bynk.List.map 1.2\n"),
            (ANCHOR, "stable bynk.List.chunk 1.0\n"),
            (
                "experimental bynk.sql.typed 1.0\n",
                "experimental bynk.sql.typed 1.2\n",
            ),
        ] {
            let found = change(from, to, front);
            assert!(found.len() == 1 && found[0].contains("dates"), "{found:?}");
        }
    }

    #[test]
    fn a_line_that_is_not_of_the_list_is_an_error() {
        for bad in [
            "stable bynk.List.map",
            "promised bynk.List.map 1.0",
            "closed bynk.old withdrawn 1.1",
            "stable a 1.0\nstable a 1.0",
        ] {
            assert_eq!(parse(bad).unwrap_err().len(), 1, "{bad}");
        }
    }
}
