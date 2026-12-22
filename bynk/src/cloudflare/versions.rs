//! Reading wrangler's answers about versions and deployments (gradual deployments, slice 2,
//! `design/tracks/gradual-deployments.md` §2.1, P8): the output file of `versions upload`, and the
//! JSON of `deployments status`, `deployments list` and `versions list`.
//!
//! Every reader is strict. A shape it does not recognise is an error, never an empty answer: a
//! deployment read as "no versions" or a split read as "one version" would be taken for "no
//! split", which is the one mistake this seam must not make.

use serde_json::Value;

use super::error::CloudflareError;
use crate::deploy::Deployment;

/// The output-file line `versions upload` writes for the version it made.
const UPLOAD_LINE: &str = "version-upload";

/// A shape wrangler's answer does not have.
fn unreadable(what: &str) -> CloudflareError {
    CloudflareError::Other(format!("wrangler's answer is not readable: {what}"))
}

/// The id of the version `versions upload` made, from `WRANGLER_OUTPUT_FILE_PATH` (NDJSON: a
/// `wrangler-session` line, then the `version-upload` line). Each line is parsed and only the
/// `version-upload` lines count; exactly one must, and it must name its `version_id`.
pub(crate) fn upload_version_id(ndjson: &str) -> Result<String, CloudflareError> {
    let mut found: Option<String> = None;
    for (n, line) in ndjson.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line)
            .map_err(|e| unreadable(&format!("output line {} is not JSON ({e})", n + 1)))?;
        if value["type"].as_str() != Some(UPLOAD_LINE) {
            continue;
        }
        let id = value["version_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| unreadable("the `version-upload` line has no `version_id`"))?;
        if found.replace(id.to_string()).is_some() {
            return Err(unreadable("more than one `version-upload` line"));
        }
    }
    found.ok_or_else(|| unreadable("no `version-upload` line in the output file"))
}

/// One deployment, from the JSON object `deployments status --json` prints (and each element of
/// `deployments list --json`): `{id, annotations{workers/triggered_by}, versions[{version_id,
/// percentage}], created_on}`. A deployment holds one or two versions, each at a whole
/// percentage, and they total 100; anything else is unreadable.
pub(crate) fn deployment(value: &Value) -> Result<Deployment, CloudflareError> {
    let text = |key: &str| {
        value[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| unreadable(&format!("a deployment has no `{key}`")))
    };
    let trigger = match &value["annotations"]["workers/triggered_by"] {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
            return Err(unreadable("`workers/triggered_by` is not text"));
        }
    };
    let listed = value["versions"]
        .as_array()
        .ok_or_else(|| unreadable("a deployment has no `versions` list"))?;
    let mut versions = Vec::with_capacity(listed.len());
    for v in listed {
        let id = v["version_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| unreadable("a deployed version has no `version_id`"))?;
        let pct = v["percentage"]
            .as_f64()
            .filter(|p| p.fract() == 0.0 && (0.0..=100.0).contains(p))
            .ok_or_else(|| unreadable(&format!("`{id}` has no whole percentage from 0 to 100")))?;
        versions.push((id.to_string(), pct as u32));
    }
    if !(1..=2).contains(&versions.len()) {
        return Err(unreadable("a deployment holds one or two versions"));
    }
    if versions.len() == 2 && versions[0].0 == versions[1].0 {
        return Err(unreadable("a deployment lists the same version twice"));
    }
    if versions.iter().map(|(_, p)| p).sum::<u32>() != 100 {
        return Err(unreadable("a deployment's percentages do not total 100"));
    }
    Ok(Deployment {
        id: text("id")?,
        created_on: text("created_on")?,
        trigger,
        message: value["annotations"]["workers/message"]
            .as_str()
            .map(str::to_string),
        versions,
    })
}

/// `deployments status --json`: the one current deployment.
pub(crate) fn deployment_status(json: &str) -> Result<Deployment, CloudflareError> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| unreadable(&format!("`deployments status` is not JSON ({e})")))?;
    deployment(&value)
}

/// `deployments list --json`: an array of deployments, in the order wrangler printed them.
#[allow(dead_code)] // read by the reconciliation slices; pinned by the tests below
pub(crate) fn deployment_list(json: &str) -> Result<Vec<Deployment>, CloudflareError> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| unreadable(&format!("`deployments list` is not JSON ({e})")))?;
    value
        .as_array()
        .ok_or_else(|| unreadable("`deployments list` is not an array"))?
        .iter()
        .map(deployment)
        .collect()
}

/// One version, as `versions list --json` describes it.
#[allow(dead_code)] // read by the reconciliation slices; pinned by the tests below
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VersionInfo {
    pub(crate) id: String,
    pub(crate) number: u64,
    /// `annotations["workers/triggered_by"]`.
    pub(crate) trigger: Option<String>,
    /// `annotations["workers/tag"]`.
    pub(crate) tag: Option<String>,
    /// `annotations["workers/message"]`.
    pub(crate) message: Option<String>,
}

/// `versions list --json`: `[{id, number, metadata, annotations{…}}]`.
#[allow(dead_code)] // read by the reconciliation slices; pinned by the tests below
pub(crate) fn version_list(json: &str) -> Result<Vec<VersionInfo>, CloudflareError> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| unreadable(&format!("`versions list` is not JSON ({e})")))?;
    let note = |v: &Value, key: &str| match &v["annotations"][key] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
            Err(unreadable(&format!("`{key}` is not text")))
        }
    };
    value
        .as_array()
        .ok_or_else(|| unreadable("`versions list` is not an array"))?
        .iter()
        .map(|v| {
            Ok(VersionInfo {
                id: v["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| unreadable("a version has no `id`"))?
                    .to_string(),
                number: v["number"]
                    .as_u64()
                    .ok_or_else(|| unreadable("a version has no `number`"))?,
                trigger: note(v, "workers/triggered_by")?,
                tag: note(v, "workers/tag")?,
                message: note(v, "workers/message")?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = r#"{"version":1,"type":"wrangler-session","wrangler_version":"4.171.0","command_line_args":["versions","upload"],"log_file_path":"/x.log"}"#;
    const UPLOAD: &str = r#"{"version":1,"type":"version-upload","worker_name":"shop","worker_tag":"t1","version_id":"4e7a"}"#;

    #[test]
    fn the_upload_line_is_found_among_the_others() {
        let out = format!("{SESSION}\n{UPLOAD}\n");
        assert_eq!(upload_version_id(&out).unwrap(), "4e7a");
        // Order and blank lines do not matter.
        let out = format!("\n{UPLOAD}\n\n{SESSION}");
        assert_eq!(upload_version_id(&out).unwrap(), "4e7a");
    }

    #[test]
    fn a_malformed_upload_output_is_an_error() {
        for bad in [
            "",
            SESSION,
            "not json\n",
            &format!("{SESSION}\n{{\"type\":\"version-upload\"}}"),
            &format!("{SESSION}\n{{\"type\":\"version-upload\",\"version_id\":\"\"}}"),
            &format!("{SESSION}\n{{\"type\":\"version-upload\",\"version_id\":7}}"),
            &format!("{UPLOAD}\n{UPLOAD}"),
            &format!("{UPLOAD}\n{{ truncated"),
        ] {
            assert!(upload_version_id(bad).is_err(), "{bad:?}");
        }
    }

    const STATUS: &str = r#"{"id":"d3f","source":"wrangler","strategy":"percentage",
        "annotations":{"workers/message":"bynk split","workers/triggered_by":"deployment"},
        "versions":[{"version_id":"9b1c","percentage":90},{"version_id":"4e7a","percentage":10}],
        "created_on":"2026-12-07T10:00:00.000000Z"}"#;

    #[test]
    fn a_deployment_status_reads_into_a_deployment() {
        assert_eq!(
            deployment_status(STATUS).unwrap(),
            Deployment {
                id: "d3f".into(),
                created_on: "2026-12-07T10:00:00.000000Z".into(),
                trigger: Some("deployment".into()),
                message: Some("bynk split".into()),
                versions: vec![("9b1c".into(), 90), ("4e7a".into(), 10)],
            }
        );
        let one =
            r#"{"id":"d1","created_on":"t","versions":[{"version_id":"a","percentage":100}]}"#;
        let d = deployment_status(one).unwrap();
        assert_eq!(d.trigger, None);
        assert_eq!(d.versions, vec![("a".to_string(), 100)]);
    }

    #[test]
    fn a_malformed_deployment_is_an_error_never_no_split() {
        let one =
            |versions: &str| format!(r#"{{"id":"d","created_on":"t","versions":{versions}}}"#);
        for bad in [
            "".to_string(),
            "null".into(),
            "[]".into(),
            "{}".into(),
            r#"{"id":"d","created_on":"t"}"#.into(),
            r#"{"id":"d","created_on":"t","versions":"a"}"#.into(),
            one("[]"),
            one(r#"[{"version_id":"a"}]"#),
            one(r#"[{"percentage":100}]"#),
            one(r#"[{"version_id":"a","percentage":"100"}]"#),
            one(r#"[{"version_id":"a","percentage":99.5},{"version_id":"b","percentage":0.5}]"#),
            one(r#"[{"version_id":"a","percentage":90}]"#),
            one(r#"[{"version_id":"a","percentage":-10},{"version_id":"b","percentage":110}]"#),
            one(r#"[{"version_id":"a","percentage":50},{"version_id":"a","percentage":50}]"#),
            one(
                r#"[{"version_id":"a","percentage":50},{"version_id":"b","percentage":25},{"version_id":"c","percentage":25}]"#,
            ),
            r#"{"id":"","created_on":"t","versions":[{"version_id":"a","percentage":100}]}"#.into(),
            r#"{"id":"d","versions":[{"version_id":"a","percentage":100}]}"#.into(),
            r#"{"id":"d","created_on":"t","annotations":{"workers/triggered_by":3},"versions":[{"version_id":"a","percentage":100}]}"#.into(),
        ] {
            assert!(deployment_status(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_deployment_list_is_all_or_nothing() {
        let list = format!("[{STATUS},{STATUS}]");
        assert_eq!(deployment_list(&list).unwrap().len(), 2);
        assert_eq!(deployment_list("[]").unwrap(), vec![]);
        for bad in [STATUS, "{}", "nope", &format!("[{STATUS},{{}}]")] {
            assert!(deployment_list(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_version_list_reads_numbers_tags_and_messages() {
        let json = r#"[{"id":"4e7a","number":2,"metadata":{},"annotations":{"workers/triggered_by":"version_upload","workers/tag":"bynk-b2","workers/message":"bynk split"}},
                       {"id":"9b1c","number":1,"annotations":{}}]"#;
        let v = version_list(json).unwrap();
        assert_eq!(v[0].number, 2);
        assert_eq!(v[0].tag.as_deref(), Some("bynk-b2"));
        assert_eq!(v[0].message.as_deref(), Some("bynk split"));
        assert_eq!(v[0].trigger.as_deref(), Some("version_upload"));
        assert_eq!(v[1].tag, None);
        for bad in [
            "{}",
            "x",
            r#"[{"number":1}]"#,
            r#"[{"id":"a"}]"#,
            r#"[{"id":"a","number":1,"annotations":{"workers/tag":4}}]"#,
        ] {
            assert!(version_list(bad).is_err(), "{bad}");
        }
    }
}
