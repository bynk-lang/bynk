//! #3517 (slice 1c): the Tail Worker consumers of `bynk.toml`.
//!
//! A Worker names the Worker that receives its trace events in its `wrangler.toml`
//! (`[[tail_consumers]] service = "…"`). Bynk sets that from the manifest:
//!
//! ```toml
//! [deploy]
//! tail_consumers = ["ops.logs"]                  # every Worker's consumers
//!
//! [deploy.workers.payments]
//! contexts = ["shop.payment"]
//! tail_consumers = ["ops.logs", "foreign(\"audit-sink\")"]   # replaces the project's for this Worker
//! ```
//!
//! An entry names the context whose `from tail` service consumes, or `foreign("<script>")`
//! for a Worker outside the build (a Tail Worker some other project deploys). A group's list
//! **replaces** the project's for that Worker, and an empty list turns the project's off for
//! it. This module reads the shape. Whether an entry names a context the project declares,
//! whether it has a `from tail` service, and whether a Worker would consume itself or two
//! Workers each other, need the project's units, so the checker reads them
//! (`bynk-check/src/tail_wiring.rs`).

use crate::discovery::read_source;
use crate::paths::ProjectPathsError;
use crate::worker_groups::{is_qualified_name, is_worker_name};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The manifest key, in `[deploy]` and in a `[deploy.workers.<key>]` group.
pub const KEY: &str = "tail_consumers";

/// One Tail Worker consumer.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TailConsumer {
    /// A context of the project, by its qualified name; its Worker's script name is the consumer.
    Context(String),
    /// A Worker outside the build, by its script name. Nothing about it is checked: Bynk cannot
    /// see its source, so it may not consume at all, or may consume the Worker naming it.
    Foreign(String),
}

impl TailConsumer {
    /// The entry as written in the manifest.
    pub fn written(&self) -> String {
        match self {
            TailConsumer::Context(name) => name.clone(),
            TailConsumer::Foreign(script) => format!("foreign(\"{script}\")"),
        }
    }
}

fn bad(reason: String) -> ProjectPathsError {
    ProjectPathsError::BadTailConsumers { reason }
}

/// One entry: a qualified context name, or `foreign("<script>")`.
pub fn parse_entry(text: &str) -> Result<TailConsumer, String> {
    if let Some(inner) = text
        .strip_prefix("foreign(\"")
        .and_then(|rest| rest.strip_suffix("\")"))
    {
        return if is_worker_name(inner) {
            Ok(TailConsumer::Foreign(inner.to_string()))
        } else {
            Err(format!(
                "`{text}` is not a Worker name: 1 to 63 lowercase letters, digits and `-`, not starting or ending with `-`"
            ))
        };
    }
    if is_qualified_name(text) {
        Ok(TailConsumer::Context(text.to_string()))
    } else {
        Err(format!(
            "`{text}` is neither a context name (like `ops.logs`) nor `foreign(\"<worker>\")`"
        ))
    }
}

/// The list a `tail_consumers` key holds. An empty list is allowed: for a group it turns the
/// project's consumers off.
pub fn from_value(value: &toml::Value) -> Result<Vec<TailConsumer>, ProjectPathsError> {
    let array = value.as_array().ok_or_else(|| {
        bad("`tail_consumers` must be a list, like `tail_consumers = [\"ops.logs\"]`".to_string())
    })?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in array {
        let text = item
            .as_str()
            .ok_or_else(|| bad("`tail_consumers` entries must be strings".to_string()))?;
        let consumer = parse_entry(text).map_err(bad)?;
        if !seen.insert(consumer.clone()) {
            return Err(bad(format!("`{text}` is listed twice")));
        }
        out.push(consumer);
    }
    Ok(out)
}

/// The `[deploy]` table's own `tail_consumers`; `None` when it sets none.
pub fn deploy_tail_consumers_from(
    deploy: &toml::Table,
) -> Result<Option<Vec<TailConsumer>>, ProjectPathsError> {
    deploy.get(KEY).map(from_value).transpose()
}

/// Read `bynk.toml`'s `[deploy] tail_consumers`, honouring `overlay`. No manifest, or none of the
/// key, is empty.
pub fn try_read_tail_consumers_with(
    project_root: &Path,
    overlay: &HashMap<PathBuf, String>,
) -> Result<Vec<TailConsumer>, ProjectPathsError> {
    let manifest = project_root.join("bynk.toml");
    let content = match read_source(&manifest, overlay) {
        Ok(text) => text,
        Err(_) => match std::fs::read_to_string(&manifest) {
            Ok(text) => text,
            Err(_) => return Ok(Vec::new()),
        },
    };
    let doc = content
        .parse::<toml::Table>()
        .map_err(|_| ProjectPathsError::Malformed)?;
    match doc.get("deploy").and_then(|v| v.as_table()) {
        Some(t) => Ok(deploy_tail_consumers_from(t)?.unwrap_or_default()),
        None => Ok(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Vec<TailConsumer>, ProjectPathsError> {
        let doc = text.parse::<toml::Table>().unwrap();
        Ok(deploy_tail_consumers_from(&doc)?.unwrap_or_default())
    }

    #[test]
    fn a_context_and_a_foreign_worker_are_read() {
        assert_eq!(
            read("tail_consumers = [\"ops.logs\", \"foreign(\\\"audit-sink\\\")\"]").unwrap(),
            vec![
                TailConsumer::Context("ops.logs".to_string()),
                TailConsumer::Foreign("audit-sink".to_string())
            ]
        );
    }

    #[test]
    fn an_entry_reads_back_as_written() {
        for text in ["ops.logs", "foreign(\"audit-sink\")"] {
            assert_eq!(parse_entry(text).unwrap().written(), text);
        }
    }

    #[test]
    fn no_key_is_no_consumers_and_an_empty_list_is_allowed() {
        assert_eq!(read("").unwrap(), Vec::new());
        assert_eq!(read("tail_consumers = []").unwrap(), Vec::new());
    }

    #[test]
    fn a_malformed_list_says_why() {
        for (text, needle) in [
            ("tail_consumers = \"ops.logs\"", "must be a list"),
            ("tail_consumers = [1]", "must be strings"),
            (
                "tail_consumers = [\"not a name\"]",
                "neither a context name",
            ),
            (
                "tail_consumers = [\"foreign(\\\"Bad Name\\\")\"]",
                "not a Worker name",
            ),
            (
                "tail_consumers = [\"ops.logs\", \"ops.logs\"]",
                "listed twice",
            ),
        ] {
            let err = read(text).unwrap_err().to_string();
            assert!(err.contains(needle), "{text}: {err}");
        }
    }
}
