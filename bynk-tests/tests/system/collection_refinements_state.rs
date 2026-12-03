//! #3806, slice 4: a length bound on a stored collection is part of the agent's stored-state schema,
//! read position by position like a string's: adding, tightening or loosening it warns
//! `bynk.agent.refinement_changed` and bumps the state schema version; leaving it alone does neither.
//!
//! Each case drives a scratch project through several `bynk build`s, which read and write
//! `bynk.schema.lock` as a developer's builds do. The compiler still refuses a collection refinement
//! until the lifting PR, so every build opts into the corpus switch,
//! `BYNK_CORPUS_COLLECTION_REFINEMENTS=1`, which only the test build of the compiler honours.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

const CORPUS_SWITCH: &str = "BYNK_CORPUS_COLLECTION_REFINEMENTS";

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("collection-state-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("shop")).unwrap();
        fs::write(
            root.join("bynk.toml"),
            "[project]\nname = \"collection_state\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\".\"]\n",
        )
        .unwrap();
        Project { root }
    }

    /// `bynk build` of `source`, as `(succeeded, output)`.
    fn build(&self, source: &str) -> (bool, String) {
        fs::write(self.root.join("shop/cart.bynk"), source).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
            .env(CORPUS_SWITCH, "1")
            .arg("build")
            .arg(&self.root)
            .arg("--out")
            .arg(self.root.join("out"))
            .output()
            .expect("run bynk build");
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        (out.status.success(), text)
    }

    /// Build `source`, which must succeed; its output.
    fn build_ok(&self, source: &str) -> String {
        let (ok, text) = self.build(source);
        assert!(ok, "expected a clean build:\n{text}");
        text
    }

    fn lock(&self) -> String {
        fs::read_to_string(self.root.join("bynk.schema.lock")).unwrap_or_default()
    }

    /// The agent class's state schema version in the lock.
    fn version(&self) -> String {
        let lock = self.lock();
        let at = lock.find("[agents.\"shop.Cart\"]").expect("a Cart entry");
        lock[at..]
            .lines()
            .find(|l| l.starts_with("version = "))
            .expect("a version line")
            .trim_start_matches("version = ")
            .to_string()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A cart whose stored state holds a named collection `Tags` (bound `tags`), a plain-string `Name`
/// (bound `name`), both as the value of a store `Map`, and a `Prefs` record carrying each as an
/// inline-bounded field. `tags` and `name` are predicates, or empty for none.
fn cart(tags: &str, name: &str) -> String {
    let named = |ty: &str, base: &str, bound: &str| {
        if bound.is_empty() {
            format!("type {ty} = {base}\n")
        } else {
            format!("type {ty} = {base} where {bound}\n")
        }
    };
    let field = |base: &str, bound: &str, default: &str| {
        if bound.is_empty() {
            format!("{base} = {default}")
        } else {
            format!("{base} where {bound} = {default}")
        }
    };
    format!(
        "context shop\n\n{}{}\ntype Prefs = {{ labels: {}, nick: {} }}\n\nagent Cart {{\n  key id: String\n\n  store prefs: Cell[Prefs] = Prefs {{ }}\n  store tagged: Map[String, Tags]\n  store named: Map[String, Name]\n\n  on call ping() -> Effect[Int] {{\n    1\n  }}\n}}\n",
        named("Tags", "List[String]", tags),
        named("Name", "String", name),
        field("List[String]", tags, "[]"),
        field("String", name, "\"\""),
    )
}

#[test]
fn a_collection_bound_that_changes_warns_and_bumps_the_version_as_a_strings_does() {
    let p = Project::new("changes");
    // `Tags` needs a predicate to be a type at all, so the first bound is `MaxLength(10)`.
    let first = p.build_ok(&cart("MaxLength(10)", ""));
    assert!(!first.contains("bynk.agent.refinement_changed"), "{first}");
    assert_eq!(p.version(), "1", "{}", p.lock());

    // Unchanged: no warning, no bump.
    let again = p.build_ok(&cart("MaxLength(10)", ""));
    assert!(!again.contains("bynk.agent.refinement_changed"), "{again}");
    assert_eq!(p.version(), "1");

    // Tightened: warns, once for the named collection and once for the record holding it.
    let tight = p.build_ok(&cart("MaxLength(4)", ""));
    assert!(tight.contains("bynk.agent.refinement_changed"), "{tight}");
    assert!(
        tight.contains("Cart.tagged") && tight.contains("Cart.prefs"),
        "{tight}"
    );
    assert_eq!(p.version(), "2", "{}", p.lock());

    // Loosened: a stored value still satisfies it, but the recorded shape changed, as for a string.
    let loose = p.build_ok(&cart("MaxLength(40)", ""));
    assert!(loose.contains("bynk.agent.refinement_changed"), "{loose}");
    assert_eq!(p.version(), "3", "{}", p.lock());

    // A different predicate on the same collection is a change too.
    let other = p.build_ok(&cart("MaxLength(40) && MinLength(1)", ""));
    assert!(other.contains("bynk.agent.refinement_changed"), "{other}");
    assert_eq!(p.version(), "4", "{}", p.lock());
}

#[test]
fn a_bound_is_read_where_it_sits_and_leaves_the_other_fields_alone() {
    let p = Project::new("positions");
    p.build_ok(&cart("MaxLength(10)", "MaxLength(8)"));
    // Only the collection's bound moves: the string beside it is not reported.
    let warnings = p.build_ok(&cart("MaxLength(5)", "MaxLength(8)"));
    assert!(warnings.contains("Cart.tagged"), "{warnings}");
    assert!(!warnings.contains("Cart.named"), "{warnings}");
    // The lock records the bound at the collection's own position.
    let lock = p.lock();
    assert!(
        lock.contains("refinement = \"List where MaxLength(5)\""),
        "{lock}"
    );
}

#[test]
fn a_bound_added_to_a_stored_inline_collection_field_warns_and_bumps() {
    let p = Project::new("added");
    // The same record, first with an unbounded list field, then with it bounded: written without a
    // named collection (which needs a predicate), so only the record's inline field changes.
    let source = |bound: &str| {
        let b = if bound.is_empty() {
            String::new()
        } else {
            format!(" where {bound}")
        };
        format!(
            "context shop\n\ntype Prefs = {{ labels: List[String]{b} = [] }}\n\nagent Cart {{\n  key id: String\n\n  store prefs: Cell[Prefs] = Prefs {{ }}\n\n  on call ping() -> Effect[Int] {{\n    1\n  }}\n}}\n"
        )
    };
    p.build_ok(&source(""));
    assert_eq!(p.version(), "1");
    let added = p.build_ok(&source("MaxLength(3)"));
    assert!(added.contains("bynk.agent.refinement_changed"), "{added}");
    assert_eq!(p.version(), "2", "{}", p.lock());
    let removed = p.build_ok(&source(""));
    assert!(
        removed.contains("bynk.agent.refinement_changed"),
        "{removed}"
    );
    assert_eq!(p.version(), "3", "{}", p.lock());
}
