//! #4671: `--cancel-move` from the move's record, when `bynk.toml` no longer asks for the move.
//!
//! A cancel pushes each receiver without the classes it expects, and a receiver is a whole Worker,
//! built from the manifest. A manifest reverted while a move is open has dissolved the receiver (or
//! given the context back to it), so there is nothing to build the cancel push from, and the move
//! was refused as `move_open` until the manifest was put back. The record says where each context
//! was going (`to_worker`, `to_script`), which is enough to rebuild the manifest the move was
//! started with: the cancel run builds with that text in place of `bynk.toml`'s, in memory, and
//! the rest of the cancel is unchanged. The file on disk is never touched.

use std::collections::BTreeMap;
use std::path::Path;

use super::agent_move::{MOVE_OPEN, is_named};
use super::config::Resources;
use super::ledger::{AgentMoveEntry, AgentMoveRecord, DeployLock};
use super::plan::{DeployOptions, Entry, GroupNames};

/// The manifest a cancel builds with, and the moves it was rebuilt for.
pub(crate) struct Reconstructed {
    pub(crate) text: String,
    /// The moves of the record whose placement the text restores.
    pub(crate) moves: Vec<AgentMoveEntry>,
    pub(crate) note: String,
}

/// The move under way that `--cancel-move` names (#4671), if the run cancels one.
pub(crate) fn cancelled_record<'a>(
    lock: &'a DeployLock,
    opts: &DeployOptions,
) -> Option<&'a AgentMoveRecord> {
    let name = opts.cancel_move.as_ref()?;
    lock.open_moves(&opts.environment).iter().find(|r| {
        r.moves
            .iter()
            .any(|m| is_named(&m.context, std::slice::from_ref(name)))
    })
}

/// The manifest to cancel with, when `--cancel-move` names a move under way whose receiver the
/// manifest on disk no longer builds; `None` when it does (or there is nothing to cancel), which
/// leaves the run exactly as it was.
pub(crate) fn reconstruct(
    project_root: &Path,
    lock: &DeployLock,
    opts: &DeployOptions,
) -> Option<Reconstructed> {
    let record = cancelled_record(lock, opts)?;
    let text = std::fs::read_to_string(project_root.join("bynk.toml")).ok()?;
    let mut doc: toml::Table = text.parse().ok()?;
    let groups = GroupNames::of(project_root);
    let mut restored = Vec::new();
    for m in &record.moves {
        let there =
            groups.dir(&m.context) == m.to_worker && groups.script(&m.to_worker) == m.to_script;
        if there {
            continue;
        }
        place(&mut doc, m);
        restored.push(m.clone());
    }
    if restored.is_empty() {
        return None;
    }
    let contexts: Vec<String> = restored
        .iter()
        .map(|m| format!("`{}`", m.context))
        .collect();
    let note = format!(
        "bynk: note: `bynk.toml` no longer puts {} on the Worker `{}` that the move `{}` under way was sent to, so this cancel is built from the move's record in `bynk.deploy.lock` as if it did; `bynk.toml` itself is not changed.\n",
        contexts.join(", "),
        restored[0].to_script,
        record.move_id
    );
    Some(Reconstructed {
        text: toml::to_string(&doc).ok()?,
        moves: restored,
        note,
    })
}

/// Put `m.context` where the move was sending it: out of every group, then into the group that is
/// the receiver, or left on its own Worker when the receiver is its own.
fn place(doc: &mut toml::Table, m: &AgentMoveEntry) {
    let workers = doc
        .entry("deploy")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .map(|deploy| {
            deploy
                .entry("workers")
                .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        })
        .and_then(toml::Value::as_table_mut);
    let Some(workers) = workers else {
        return;
    };
    for (_, group) in workers.iter_mut() {
        let Some(group) = group.as_table_mut() else {
            continue;
        };
        if let Some(members) = group
            .get_mut("contexts")
            .and_then(toml::Value::as_array_mut)
        {
            members.retain(|c| c.as_str() != Some(m.context.as_str()));
        }
    }
    if m.to_worker == bynk_project::paths::worker_dir_name(&m.context) {
        return;
    }
    let group = workers
        .entry(m.to_worker.clone())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    let Some(group) = group.as_table_mut() else {
        return;
    };
    // The receiver's script is the move's, whatever the manifest named the group since.
    if m.to_script != m.to_worker {
        group.insert("name".into(), toml::Value::String(m.to_script.clone()));
    } else {
        group.remove("name");
    }
    // Appended: the record does not say where in the group the context stood, so the cancel
    // version may list the members in another order than the version the move pushed. Order only
    // matters to the group's entry point, which the cancel pushes forwarding as before.
    let members = group
        .entry("contexts")
        .or_insert_with(|| toml::Value::Array(Vec::new()));
    if let Some(members) = members.as_array_mut() {
        members.push(toml::Value::String(m.context.clone()));
    }
}

/// A reconstructed cancel must push receivers that match the move: each restored context must host
/// exactly the classes the record moved. A source changed since (a class added or removed) would
/// otherwise get a cancel variant that does not match the move it cancels.
pub(crate) fn mismatched(
    restored: &[AgentMoveEntry],
    resources: &BTreeMap<String, Resources>,
) -> Vec<Entry> {
    restored
        .iter()
        .filter_map(|m| {
            let mut built = resources
                .get(&m.to_worker)
                .and_then(|r| r.agent_contexts.get(&m.context))
                .cloned()
                .unwrap_or_default();
            let mut recorded = m.classes.clone();
            built.sort();
            recorded.sort();
            (built != recorded).then(|| {
                Entry::new(
                    MOVE_OPEN,
                    format!(
                        "`bynk.toml` no longer puts `{}` on `{}`, and the context's agents have changed since the move was recorded (it moved {}; the source now has {}), so the cancel cannot be built from the record. Put `bynk.toml` back as it was for the move, or restore the agents, and cancel again.",
                        m.context,
                        m.to_script,
                        list(&recorded),
                        list(&built)
                    ),
                )
                .with("context", m.context.as_str())
                .with("to", m.to_script.as_str())
            })
        })
        .collect()
}

fn list(classes: &[String]) -> String {
    if classes.is_empty() {
        "no agents".to_string()
    } else {
        classes
            .iter()
            .map(|c| format!("`{c}`"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(to_worker: &str, to_script: &str) -> AgentMoveEntry {
        AgentMoveEntry {
            context: "shop.orders".into(),
            classes: vec!["Counter".into()],
            from_worker: "shop-orders".into(),
            from_script: "shop-orders".into(),
            to_worker: to_worker.into(),
            to_script: to_script.into(),
        }
    }

    fn placed(manifest: &str, m: &AgentMoveEntry) -> toml::Table {
        let mut doc: toml::Table = manifest.parse().unwrap();
        place(&mut doc, m);
        doc
    }

    fn group<'a>(doc: &'a toml::Table, key: &str) -> &'a toml::Table {
        doc["deploy"]["workers"][key].as_table().unwrap()
    }

    /// A receiver group the manifest no longer has comes back, with its recorded script as `name`
    /// when that is not its key.
    #[test]
    fn a_dissolved_named_receiver_group_is_restored_with_its_script() {
        let doc = placed("[project]\nname = \"p\"\n", &entry("core", "acme-core"));
        let core = group(&doc, "core");
        assert_eq!(core["name"].as_str(), Some("acme-core"));
        assert_eq!(core["contexts"][0].as_str(), Some("shop.orders"));
    }

    /// A group renamed since the move is built onto the script the move was sent to.
    #[test]
    fn a_renamed_receiver_group_is_built_onto_the_recorded_script() {
        let renamed = "[deploy.workers.core]\nname = \"renamed\"\ncontexts = [\"shop.billing\"]\n";
        let doc = placed(renamed, &entry("core", "acme-core"));
        assert_eq!(group(&doc, "core")["name"].as_str(), Some("acme-core"));
    }

    /// A group given a `name` since the move, whose recorded script was its key, loses it.
    #[test]
    fn a_name_added_since_the_move_is_cleared_when_the_script_was_the_key() {
        let named = "[deploy.workers.core]\nname = \"acme-core\"\ncontexts = [\"shop.billing\"]\n";
        let doc = placed(named, &entry("core", "core"));
        let core = group(&doc, "core");
        assert!(core.get("name").is_none(), "{core:?}");
        assert_eq!(core["contexts"].as_array().unwrap().len(), 2);
    }

    /// A receiver that is the context's own Worker leaves it in no group.
    #[test]
    fn a_standalone_receiver_leaves_the_context_in_no_group() {
        let grouped = "[deploy.workers.core]\ncontexts = [\"shop.orders\", \"shop.billing\"]\n";
        let doc = placed(grouped, &entry("shop-orders", "shop-orders"));
        let members = group(&doc, "core")["contexts"].as_array().unwrap();
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].as_str(), Some("shop.billing"));
    }
}
