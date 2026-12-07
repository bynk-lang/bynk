//! #3793: `field: T replaces old` against `bynk.schema.lock`.
//!
//! Each test drives a scratch project through several builds, reading and writing the lock the way
//! `bynk-driver`'s production callers do, as `agent_state_schema_lock.rs` and
//! `events_schema_registry_behaviour.rs` do. The runtime half (the old key read at load) is pinned
//! in `field_rename_behaviour.rs`.

use bynk_driver::project::BuildTarget;
use bynk_driver::project::SchemaLock;
use std::fs;
use std::path::PathBuf;

/// A scratch project with one `.bynk` source and its lock.
struct Project {
    root: PathBuf,
    file: &'static str,
}

impl Project {
    fn new(name: &str, file: &'static str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "bynk-field-rename-lock-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("shop")).unwrap();
        Project { root, file }
    }

    fn lock(&self) -> String {
        fs::read_to_string(self.root.join("bynk.schema.lock")).unwrap()
    }

    /// Build `source`. On success, write the reconciled lock and return the rendered warnings;
    /// on failure, return the rendered errors and leave the lock alone.
    fn build(&self, source: &str) -> Result<String, String> {
        fs::write(self.root.join(self.file), source).unwrap();
        let existing = bynk_driver::schema_lock::read(&self.root).unwrap();
        let options = bynk_testkit::compile_options_single(&self.root)
            .target(BuildTarget::Bundle)
            .schema_registry(SchemaLock::On { existing });
        match bynk_driver::project::compile_project(&options) {
            Ok(out) => {
                if let Some(content) = &out.schema_lock {
                    bynk_driver::schema_lock::write(&self.root, content).unwrap();
                }
                let warnings: Vec<bynk_syntax::CompileError> =
                    out.warnings.iter().map(|w| w.error.clone()).collect();
                Ok(bynk_driver::render::render_project_errors(&warnings))
            }
            Err(failure) => Err(bynk_driver::render::render_project_errors(
                &failure.flatten(),
            )),
        }
    }

    fn ok(&self, source: &str) -> String {
        self.build(source)
            .unwrap_or_else(|e| panic!("expected a clean build:\n{e}"))
    }

    fn err(&self, source: &str) -> String {
        match self.build(source) {
            Ok(_) => panic!("expected the build to be refused"),
            Err(e) => e,
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

// ---- events ---------------------------------------------------------------

/// An event `Paid` with `fields`, and a service that emits it with `values` (one per
/// non-defaulted field).
fn event(fields: &str, values: &str) -> String {
    format!(
        "context shop\n\nconsumes bynk {{ Events }}\n\nevent Paid = {{\n{fields}\n}}\n\nservice pay {{\n  on call(id: String) -> Effect[()] by Caller given Events {{\n    Events.emit[Paid](Paid {{ {values} }})\n  }}\n}}\n"
    )
}

fn event_project(name: &str) -> Project {
    Project::new(name, "shop/pay.bynk")
}

/// The `schema = N` of the lock's only event.
fn schema(lock: &str) -> &str {
    lock.lines()
        .find(|l| l.starts_with("schema = "))
        .expect("an event entry")
        .trim_start_matches("schema = ")
}

#[test]
fn a_renamed_event_field_is_additive_and_recorded() {
    let p = event_project("event-additive");
    p.ok(&event("  id: String,\n  amount: Int,", "id: id, amount: 1"));
    assert_eq!(schema(&p.lock()), "1");

    // Emitting needs the new name; the rename is `amount` to `total`.
    p.ok(&event(
        "  id: String,\n  total: Int replaces amount,",
        "id: id, total: 1",
    ));
    let lock = p.lock();
    assert_eq!(schema(&lock), "2", "a rename is a step: {lock}");
    assert!(lock.contains("renamed_from = [\"amount\"]"), "{lock}");
    assert!(
        !lock.contains("name = \"amount\""),
        "the old name is no longer a field: {lock}"
    );

    // The clause stays in source: nothing changes.
    p.ok(&event(
        "  id: String,\n  total: Int replaces amount,",
        "id: id, total: 1",
    ));
    assert_eq!(schema(&p.lock()), "2");

    // The clause is deleted: the recorded history stays, and nothing is a change.
    p.ok(&event("  id: String,\n  total: Int,", "id: id, total: 1"));
    let lock = p.lock();
    assert_eq!(schema(&lock), "2", "{lock}");
    assert!(lock.contains("renamed_from = [\"amount\"]"), "{lock}");
}

#[test]
fn a_rename_beside_a_retype_is_still_refused() {
    let p = event_project("event-retype");
    p.ok(&event("  id: String,\n  amount: Int,", "id: id, amount: 1"));
    let before = p.lock();
    let err = p.err(&event(
        "  id: String,\n  total: String replaces amount,",
        "id: id, total: \"x\"",
    ));
    assert!(
        err.contains("bynk.event.non_additive_schema_change"),
        "{err}"
    );
    assert!(err.contains("retyped"), "{err}");
    assert_eq!(p.lock(), before, "a refused build must not touch the lock");
}

#[test]
fn an_event_rename_beside_a_defaulted_addition_is_additive() {
    let p = event_project("event-and-added");
    p.ok(&event("  id: String,\n  amount: Int,", "id: id, amount: 1"));
    p.ok(&event(
        "  id: String,\n  total: Int replaces amount,\n  region: String = \"EU\",",
        "id: id, total: 1",
    ));
    assert_eq!(schema(&p.lock()), "2");
}

#[test]
fn an_event_field_replacing_an_unrecorded_name_is_refused() {
    let p = event_project("event-unknown");
    p.ok(&event("  id: String,\n  amount: Int,", "id: id, amount: 1"));
    let err = p.err(&event(
        "  id: String,\n  total: Int replaces amout,",
        "id: id, total: 1",
    ));
    assert!(err.contains("bynk.field.replaces_unknown"), "{err}");
    assert!(err.contains("records no field `amout`"), "{err}");
}

#[test]
fn an_event_rename_onto_a_recorded_field_is_refused() {
    let p = event_project("event-both");
    p.ok(&event(
        "  id: String,\n  amount: Int,\n  total: Int,",
        "id: id, amount: 1, total: 1",
    ));
    let err = p.err(&event(
        "  id: String,\n  total: Int replaces amount,",
        "id: id, total: 1",
    ));
    assert!(err.contains("bynk.field.replaces_conflict"), "{err}");
    assert!(err.contains("records both"), "{err}");
}

// ---- agent state ------------------------------------------------------------

fn cart(fields: &str) -> String {
    format!(
        "context shop\n\nagent Cart {{\n  key id: String\n\n{fields}\n\n  on call ping() -> Effect[Int] {{\n    1\n  }}\n}}\n"
    )
}

fn agent_project(name: &str) -> Project {
    Project::new(name, "shop/cart.bynk")
}

fn agent_version(lock: &str) -> &str {
    let at = lock.find("[agents.\"shop.Cart\"]").expect("a Cart entry");
    lock[at..]
        .lines()
        .find(|l| l.starts_with("version = "))
        .expect("a version line")
        .trim_start_matches("version = ")
}

#[test]
fn a_renamed_store_field_is_additive_and_recorded() {
    let p = agent_project("store-additive");
    p.ok(&cart("  store customer: Cell[String]"));
    assert_eq!(agent_version(&p.lock()), "1");

    p.ok(&cart("  store owner: Cell[String] replaces customer"));
    let lock = p.lock();
    assert_eq!(agent_version(&lock), "2", "a rename is a step: {lock}");
    assert!(lock.contains("renamed_from = [\"customer\"]"), "{lock}");
    // Version 1 still records the old name: a record at it is read through the clause.
    assert!(lock.contains("name = \"customer\""), "{lock}");

    // The clause stays: no change.
    p.ok(&cart("  store owner: Cell[String] replaces customer"));
    assert_eq!(agent_version(&p.lock()), "2");
}

#[test]
fn a_store_rename_beside_a_retype_is_still_refused() {
    let p = agent_project("store-retype");
    p.ok(&cart("  store customer: Cell[String]"));
    let before = p.lock();
    let err = p.err(&cart("  store owner: Cell[Int] replaces customer"));
    assert!(
        err.contains("bynk.agent.non_additive_state_change"),
        "{err}"
    );
    assert_eq!(p.lock(), before, "a refused build must not touch the lock");
}

#[test]
fn deleting_the_clause_while_an_older_version_is_held_is_refused() {
    let p = agent_project("store-needed");
    p.ok(&cart("  store customer: Cell[String]"));
    p.ok(&cart("  store owner: Cell[String] replaces customer"));
    let before = p.lock();
    let err = p.err(&cart("  store owner: Cell[String]"));
    assert!(err.contains("bynk.field.replaces_needed"), "{err}");
    assert!(err.contains("still holds"), "{err}");
    assert_eq!(p.lock(), before, "a refused build must not touch the lock");
}

#[test]
fn a_clause_no_held_version_needs_warns_that_it_can_go() {
    let p = agent_project("store-settled");
    p.ok(&cart("  store customer: Cell[String]"));
    p.ok(&cart("  store owner: Cell[String] replaces customer"));

    // `bynk migrate` raises the floor past version 1, the only version that held `customer`.
    let mut lock =
        bynk_project::schema_registry::parse(Some(&p.lock()), &p.root).expect("the lock parses");
    lock.raise_floor("shop.Cart", 2).unwrap();
    bynk_driver::schema_lock::write(&p.root, &bynk_project::schema_registry::serialize(&lock))
        .unwrap();

    let warnings = p.ok(&cart("  store owner: Cell[String] replaces customer"));
    assert!(
        warnings.contains("bynk.field.replaces_settled"),
        "{warnings}"
    );
    assert!(warnings.contains("delete `replaces`"), "{warnings}");

    // And deleting it now is accepted.
    p.ok(&cart("  store owner: Cell[String]"));
}

#[test]
fn a_store_field_replacing_an_unrecorded_name_is_refused() {
    let p = agent_project("store-unknown");
    p.ok(&cart("  store customer: Cell[String]"));
    let err = p.err(&cart("  store owner: Cell[String] replaces custmer"));
    assert!(err.contains("bynk.field.replaces_unknown"), "{err}");
}

#[test]
fn a_store_rename_onto_a_recorded_field_is_refused() {
    let p = agent_project("store-both");
    p.ok(&cart(
        "  store customer: Cell[String]\n  store owner: Cell[String]",
    ));
    let err = p.err(&cart("  store owner: Cell[String] replaces customer"));
    assert!(err.contains("bynk.field.replaces_conflict"), "{err}");
}

#[test]
fn a_map_and_a_set_are_renamed_with_replaces() {
    let p = agent_project("store-collection");
    p.ok(&cart(
        "  store seen: Map[String, Int]\n  store tags: Set[String]",
    ));
    assert_eq!(agent_version(&p.lock()), "1");
    p.ok(&cart(
        "  store visited: Map[String, Int] replaces seen\n  store labels: Set[String] replaces tags",
    ));
    let lock = p.lock();
    assert_eq!(agent_version(&lock), "2", "a rename is a step: {lock}");
    assert!(lock.contains("renamed_from = [\"seen\"]"), "{lock}");
    assert!(lock.contains("renamed_from = [\"tags\"]"), "{lock}");
    // The clause stays: no change.
    p.ok(&cart(
        "  store visited: Map[String, Int] replaces seen\n  store labels: Set[String] replaces tags",
    ));
    assert_eq!(agent_version(&p.lock()), "2");
}

#[test]
fn a_cache_a_log_and_an_indexed_map_are_renamed_with_replaces() {
    // #4482 (part B): every collection kind, including an index and a `Cache`'s expiries.
    let p = agent_project("store-collection-all");
    let before = [
        "  store sessions: Cache[String, Int] @ttl(5.minutes)",
        "  store trail: Log[Int]",
        "  store orders: Map[String, Order] @indexed(by: customer)",
        "  store accounts: Map[String, Order] @unique(by: customer)",
    ];
    let after = [
        "  store live: Cache[String, Int] @ttl(5.minutes) replaces sessions",
        "  store journal: Log[Int] replaces trail",
        "  store purchases: Map[String, Order] @indexed(by: customer) replaces orders",
        "  store holders: Map[String, Order] @unique(by: customer) replaces accounts",
    ];
    let with_order = |fields: &[&str]| {
        cart(&fields.join("\n")).replace(
            "agent Cart",
            "type Order = { customer: String, total: Int }\n\nagent Cart",
        )
    };
    p.ok(&with_order(&before));
    assert_eq!(agent_version(&p.lock()), "1");
    p.ok(&with_order(&after));
    let lock = p.lock();
    assert_eq!(agent_version(&lock), "2", "a rename is a step: {lock}");
    for old in ["sessions", "trail", "orders", "accounts"] {
        assert!(
            lock.contains(&format!("renamed_from = [\"{old}\"]")),
            "{lock}"
        );
    }
    // The clause stays: no change.
    p.ok(&with_order(&after));
    assert_eq!(agent_version(&p.lock()), "2");
}

#[test]
fn the_non_additive_refusal_names_replaces_for_a_cell() {
    let p = agent_project("store-hint");
    p.ok(&cart("  store owner: Cell[String]"));
    let err = p.err(&cart("  store ownerName: Cell[String]"));
    assert!(err.contains("replaces owner"), "{err}");
}

// ---- wire names (#3975) -----------------------------------------------------

#[test]
fn an_event_field_is_recorded_under_its_wire_name() {
    let p = event_project("wire-name-recorded");
    p.ok(&event(
        "  id: String,\n  @name(\"amount_captured\") captured: Int,",
        "id: id, captured: 1",
    ));
    let lock = p.lock();
    assert!(lock.contains("name = \"amount_captured\""), "{lock}");
    assert!(
        !lock.contains("name = \"captured\""),
        "the Bynk name is not the recorded key: {lock}"
    );
}

#[test]
fn changing_an_event_fields_wire_name_is_a_rename_to_declare() {
    let p = event_project("wire-name-change");
    p.ok(&event(
        "  id: String,\n  captured: Int,",
        "id: id, captured: 1",
    ));
    let before = p.lock();

    // The Bynk name is unchanged, but the key a payload carries is not: that is a removal and an
    // addition without a default, as for any rename.
    let refused = p.err(&event(
        "  id: String,\n  @name(\"amount_captured\") captured: Int,",
        "id: id, captured: 1",
    ));
    assert!(
        refused.contains("bynk.event.non_additive_schema_change"),
        "{refused}"
    );
    assert_eq!(p.lock(), before, "a refused build leaves the lock alone");

    // Declared with `replaces`, which names the previous key, it is a recorded step.
    p.ok(&event(
        "  id: String,\n  @name(\"amount_captured\") captured: Int replaces captured,",
        "id: id, captured: 1",
    ));
    let lock = p.lock();
    assert_eq!(schema(&lock), "2", "{lock}");
    assert!(lock.contains("renamed_from = [\"captured\"]"), "{lock}");
    assert!(lock.contains("name = \"amount_captured\""), "{lock}");
}

#[test]
fn a_clause_naming_the_fields_own_wire_name_is_refused() {
    let p = event_project("wire-name-self");
    let refused = p.err(&event(
        "  id: String,\n  @name(\"amount_captured\") captured: Int replaces amount_captured,",
        "id: id, captured: 1",
    ));
    assert!(refused.contains("replaces itself"), "{refused}");
}

#[test]
fn a_wire_name_inside_a_stored_record_is_a_change_to_the_stored_shape() {
    let p = agent_project("wire-name-store");
    let source = |field: &str| {
        format!(
            "context shop\n\ntype Prefs = {{\n  {field}\n}}\n\nagent Cart {{\n  key id: String\n  store prefs: Cell[Prefs]\n\n  on call ping() -> Effect[Int] {{\n    1\n  }}\n}}\n"
        )
    };
    p.ok(&source("size: Int = 1,"));
    let before = p.lock();
    // The stored value's key moves from `size` to `sz`: the lock sees the path go, as for a rename
    // inside a stored record, and wants a `migrate` step.
    let refused = p.err(&source("@name(\"sz\") size: Int = 1,"));
    assert!(refused.contains("non_additive"), "{refused}");
    assert_eq!(p.lock(), before);
}

// ---- a record field inside a stored value (#4483) ---------------------------

/// A `Prefs` record with `width_field`, stored in a `Cell` and in a `Map` value.
fn prefs_cart(width_field: &str) -> String {
    format!(
        "context shop\n\ntype Prefs = {{ {width_field} }}\n\nagent Cart {{\n  key id: String\n\n  store prefs: Cell[Prefs]\n  store by_name: Map[String, Prefs]\n\n  on call ping() -> Effect[Int] {{\n    1\n  }}\n}}\n"
    )
}

#[test]
fn a_record_field_renamed_inside_a_stored_value_needs_no_migration() {
    let p = agent_project("nested-rename");
    p.ok(&prefs_cart("width: Int"));
    assert_eq!(agent_version(&p.lock()), "1");

    // No `migrate from`: the stored `{ width }` decodes through the clause.
    p.ok(&prefs_cart("size: Int replaces width"));
    let lock = p.lock();
    assert_eq!(agent_version(&lock), "2", "a rename is a step: {lock}");
    assert!(lock.contains("renamed_from = \"width\""), "{lock}");

    // The clause stays in source: nothing changes.
    p.ok(&prefs_cart("size: Int replaces width"));
    assert_eq!(agent_version(&p.lock()), "2");
}

#[test]
fn a_nested_rename_beside_a_retype_or_without_a_clause_is_still_refused() {
    let p = agent_project("nested-refused");
    p.ok(&prefs_cart("width: Int"));
    let before = p.lock();
    // A rename that also retypes is a retype.
    let err = p.err(&prefs_cart("size: String replaces width"));
    assert!(
        err.contains("bynk.agent.non_additive_state_change"),
        "{err}"
    );
    // No clause: still a removal and an addition.
    let err = p.err(&prefs_cart("size: Int"));
    assert!(
        err.contains("bynk.agent.non_additive_state_change"),
        "{err}"
    );
    assert_eq!(p.lock(), before, "a refused build must not touch the lock");
}

#[test]
fn deleting_a_nested_clause_while_an_older_version_is_held_is_refused() {
    // #4483: the guard `replaces_needed` gives a `Cell`, for a record field inside a stored value.
    let p = agent_project("nested-needed");
    p.ok(&prefs_cart("width: Int"));
    p.ok(&prefs_cart("size: Int replaces width"));
    let before = p.lock();
    let err = p.err(&prefs_cart("size: Int"));
    assert!(err.contains("bynk.field.replaces_needed"), "{err}");
    assert!(err.contains("renamed from `width`"), "{err}");
    assert_eq!(p.lock(), before, "a refused build must not touch the lock");
}

#[test]
fn a_nested_clause_no_held_version_needs_can_go_without_a_hint() {
    let p = agent_project("nested-settled");
    p.ok(&prefs_cart("width: Int"));
    p.ok(&prefs_cart("size: Int replaces width"));

    // `bynk migrate` raises the floor past version 1, the only version that held `width`.
    let mut lock =
        bynk_project::schema_registry::parse(Some(&p.lock()), &p.root).expect("the lock parses");
    lock.raise_floor("shop.Cart", 2).unwrap();
    bynk_driver::schema_lock::write(&p.root, &bynk_project::schema_registry::serialize(&lock))
        .unwrap();

    // The clause also serves a wire client, which the lock cannot see, so it is never called
    // unneeded.
    let kept = p.ok(&prefs_cart("size: Int replaces width"));
    assert!(!kept.contains("replaces_settled"), "{kept}");
    // And deleting it now is accepted.
    p.ok(&prefs_cart("size: Int"));
}

/// A `Prefs` stored in a `Cell` named `cell`, with `width_field`.
fn named_prefs_cart(cell: &str, cell_clause: &str, width_field: &str) -> String {
    format!(
        "context shop\n\ntype Prefs = {{ {width_field} }}\n\nagent Cart {{\n  key id: String\n\n  store {cell}: Cell[Prefs]{cell_clause}\n\n  on call ping() -> Effect[Int] {{\n    1\n  }}\n}}\n"
    )
}

#[test]
fn a_nested_clause_is_judged_under_the_names_its_store_field_has_had() {
    // The store field and the record field are renamed in one build: version 1 records the value
    // under `p.width`, and the guard must look there, not under `prefs.width` alone.
    let p = agent_project("nested-both");
    p.ok(&named_prefs_cart("p", "", "width: Int"));
    p.ok(&named_prefs_cart(
        "prefs",
        " replaces p",
        "size: Int replaces width",
    ));
    let before = p.lock();
    let err = p.err(&named_prefs_cart("prefs", " replaces p", "size: Int"));
    assert!(err.contains("bynk.field.replaces_needed"), "{err}");
    assert_eq!(p.lock(), before, "a refused build must not touch the lock");
}

/// An agent holding `Prefs` at a key position (`kind`, such as `Set[Prefs]` or `Map[Prefs, Int]`).
fn keyed_cart(kind: &str, width_field: &str) -> String {
    format!(
        "context shop\n\ntype Prefs = {{ {width_field} }}\n\nagent Cart {{\n  key id: String\n\n  store keyed: {kind}\n\n  on call ping() -> Effect[Int] {{\n    1\n  }}\n}}\n"
    )
}

#[test]
fn a_rename_beneath_a_key_is_refused_as_an_added_field_is() {
    // A key's canonical encoding names the field, so renaming it would strand every stored key.
    for kind in ["Set[Prefs]", "Map[Prefs, Int]"] {
        let p = agent_project(&format!("nested-key-{}", kind.split('[').next().unwrap()));
        p.ok(&keyed_cart(kind, "width: Int"));
        let before = p.lock();
        let err = p.err(&keyed_cart(kind, "size: Int replaces width"));
        assert!(
            err.contains("bynk.agent.non_additive_state_change"),
            "{kind}: {err}"
        );
        assert!(err.contains("beneath a key"), "{kind}: {err}");
        assert_eq!(p.lock(), before, "a refused build must not touch the lock");
    }
}

// ---- a record inside an event payload (#4523) ------------------------------

/// An event `Paid` carrying a `Money` record with `money`'s fields, emitted with `values` for them.
fn paid(money: &str, values: &str) -> String {
    format!(
        "context shop\n\nconsumes bynk {{ Events }}\n\ntype Money = {{\n{money}\n}}\n\nevent Paid = {{\n  id: String,\n  amount: Money,\n}}\n\nservice pay {{\n  on call(id: String) -> Effect[()] by Caller given Events {{\n    Events.emit[Paid](Paid {{ id: id, amount: Money {{ {values} }} }})\n  }}\n}}\n"
    )
}

const MONEY: &str = "  value: Int,\n  currency: String,";
const MONEY_VALUES: &str = "value: 1, currency: \"GBP\"";

fn refused(err: &str) {
    assert!(
        err.contains("bynk.event.non_additive_schema_change"),
        "{err}"
    );
}

#[test]
fn a_nested_field_removed_or_retyped_in_an_event_payload_is_refused() {
    let p = event_project("payload-removed");
    p.ok(&paid(MONEY, MONEY_VALUES));
    let before = p.lock();
    assert!(
        before.contains("amount.currency"),
        "paths are recorded: {before}"
    );
    // Removed.
    let err = p.err(&paid("  value: Int,", "value: 1"));
    refused(&err);
    assert!(err.contains("amount.currency removed"), "{err}");
    // Retyped.
    let err = p.err(&paid(
        "  value: Int,\n  currency: Int,",
        "value: 1, currency: 2",
    ));
    refused(&err);
    assert!(err.contains("amount.currency retyped"), "{err}");
    assert_eq!(p.lock(), before, "a refused build must not touch the lock");
}

/// #5062: a nested field added without a default is reported as added, not retyped.
#[test]
fn a_nested_field_added_without_a_default_in_an_event_payload_is_not_called_retyped() {
    let p = event_project("payload-added");
    p.ok(&paid(MONEY, MONEY_VALUES));
    let err = p.err(&paid(
        "  value: Int,\n  currency: String,\n  tax: Int,",
        "value: 1, currency: \"GBP\", tax: 0",
    ));
    refused(&err);
    assert!(
        err.contains("field(s) added without a default: amount (amount.tax)"),
        "{err}"
    );
    assert!(!err.contains("retyped"), "{err}");
}

#[test]
fn a_nested_wire_name_change_is_refused_unless_replaces_names_the_old_key() {
    let p = event_project("payload-wire");
    p.ok(&paid(MONEY, MONEY_VALUES));
    // The payload key moves from `currency` to `cur`: an older envelope no longer decodes.
    let renamed = "  value: Int,\n  @name(\"cur\") currency: String,";
    refused(&p.err(&paid(renamed, MONEY_VALUES)));
    // `replaces currency` keeps the old key readable.
    p.ok(&paid(
        "  value: Int,\n  @name(\"cur\") currency: String replaces currency,",
        MONEY_VALUES,
    ));
    let lock = p.lock();
    assert_eq!(schema(&lock), "2", "a nested rename is a step: {lock}");
    assert!(lock.contains("renamed_from = \"currency\""), "{lock}");
}

#[test]
fn a_nested_replaces_in_an_event_payload_is_honoured() {
    let p = event_project("payload-replaces");
    p.ok(&paid(MONEY, MONEY_VALUES));
    // Without the clause it is a removal and an addition.
    refused(&p.err(&paid(
        "  value: Int,\n  code: String,",
        "value: 1, code: \"GBP\"",
    )));
    p.ok(&paid(
        "  value: Int,\n  code: String replaces currency,",
        "value: 1, code: \"GBP\"",
    ));
    assert_eq!(schema(&p.lock()), "2");
    // The clause stays: no change.
    p.ok(&paid(
        "  value: Int,\n  code: String replaces currency,",
        "value: 1, code: \"GBP\"",
    ));
    assert_eq!(schema(&p.lock()), "2");
}

#[test]
fn a_nested_additive_change_in_an_event_payload_stays_additive() {
    let p = event_project("payload-additive");
    p.ok(&paid(MONEY, MONEY_VALUES));
    // A new field with a default.
    p.ok(&paid(
        "  value: Int,\n  currency: String,\n  note: String = \"\",",
        MONEY_VALUES,
    ));
    assert_eq!(schema(&p.lock()), "2");
    // A new field without one is not.
    refused(&p.err(&paid(
        "  value: Int,\n  currency: String,\n  note: String = \"\",\n  scale: Int,",
        "value: 1, currency: \"GBP\", scale: 2",
    )));
}

#[test]
fn a_renamed_record_type_with_the_same_fields_is_not_a_retype() {
    // The wire carries the record's fields, not its name, so the type's name is no part of an
    // event's compatibility.
    let p = event_project("payload-type-name");
    p.ok(&paid(MONEY, MONEY_VALUES));
    let renamed = paid(MONEY, MONEY_VALUES).replace("Money", "Cash");
    p.ok(&renamed);
    // And it is no step either: the schema number stays, so an explicit `@schema(1)` still holds.
    assert_eq!(schema(&p.lock()), "1");
}

#[test]
fn a_field_that_stops_reaching_a_record_is_a_retype() {
    // The lock holds the record's positions; a type of the same name that is now a plain value
    // has lost every one of them.
    let p = event_project("payload-flattened");
    p.ok(&paid(MONEY, MONEY_VALUES));
    let flat = "context shop\n\nconsumes bynk { Events }\n\ntype Money = Int\n\nevent Paid = {\n  id: String,\n  amount: Money,\n}\n\nservice pay {\n  on call(id: String) -> Effect[()] by Caller given Events {\n    Events.emit[Paid](Paid { id: id, amount: 1 })\n  }\n}\n";
    refused(&p.err(flat));
}

#[test]
fn an_event_lock_with_no_recorded_paths_reconciles_unchanged_and_gains_them() {
    let p = event_project("payload-backfill");
    p.ok(&paid(MONEY, MONEY_VALUES));
    let with_paths = p.lock();
    // A lock written before paths were recorded: the field has its type name alone.
    let old: String = with_paths
        .split("\n[[")
        .map(|block| block.to_string())
        .filter(|block| !block.contains("paths"))
        .collect::<Vec<_>>()
        .join("\n[[");
    assert!(!old.contains("paths"), "{old}");
    std::fs::write(p.root.join("bynk.schema.lock"), &old).unwrap();
    // The same source: no change, so the schema number stays.
    p.ok(&paid(MONEY, MONEY_VALUES));
    let after = p.lock();
    assert_eq!(schema(&after), schema(&old), "unchanged: {after}");
    assert_eq!(after, with_paths, "the paths are backfilled");
    // And a change inside the record is now seen.
    refused(&p.err(&paid("  value: Int,", "value: 1")));
}

#[test]
fn a_recursive_payload_type_is_locked_with_the_same_cut_off() {
    let tree = |extra: &str, extra_value: &str| {
        format!(
            "context shop\n\nconsumes bynk {{ Events }}\n\ntype Tree = {{\n  label: String,\n  kids: List[Tree],{extra}\n}}\n\nevent Grown = {{\n  tree: Tree,\n}}\n\nservice grow {{\n  on call(label: String) -> Effect[()] by Caller given Events {{\n    Events.emit[Grown](Grown {{ tree: Tree {{ label: label, kids: []{extra_value} }} }})\n  }}\n}}\n"
        )
    };
    let p = event_project("payload-recursive");
    p.ok(&tree("", ""));
    // A new field with a default, anywhere in the recursion, is additive.
    p.ok(&tree("\n  weight: Int = 0,", ""));
    // One without is not.
    refused(&p.err(&tree("\n  weight: Int = 0,\n  depth: Int,", ", depth: 1")));
}
