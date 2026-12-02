//! #3790: `[deploy.environments.<env>] trace_sample`, the fraction of an environment's requests a
//! deployed Worker records a request trace for.
//!
//! ```toml
//! [deploy.environments.staging]
//! trace_sample = 0.01
//! ```
//!
//! Off by default: an environment with no entry, or `0`, builds the Worker exactly as before.
//! `1` traces every request. Only the deploy's build for that environment reads it.

use crate::discovery::read_source;
use crate::paths::{ProjectPathsError, did_you_mean};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// The keys of a `[deploy.environments.<env>]` entry.
pub const ENVIRONMENT_KEYS: &[&str] = &["trace_sample"];

/// A sample rate in parts per million: `1_000_000` traces every request. Whole numbers keep the
/// build's options `Eq`, and a rate beyond a millionth means nothing for a request count.
pub const ALWAYS: u32 = 1_000_000;

fn bad(environment: &str, reason: String) -> ProjectPathsError {
    ProjectPathsError::BadDeployEnvironment {
        environment: environment.to_string(),
        reason,
    }
}

/// The `[deploy]` table's `environments` entries: each environment's `trace_sample`, in parts per
/// million, for those that set one above zero.
pub fn deploy_trace_sample_from(
    deploy: &toml::Table,
) -> Result<BTreeMap<String, u32>, ProjectPathsError> {
    let mut out = BTreeMap::new();
    let Some(value) = deploy.get("environments") else {
        return Ok(out);
    };
    let all = value.as_table().ok_or_else(|| {
        bad(
            "",
            "must be a table of environments, like `[deploy.environments.staging]`".to_string(),
        )
    })?;
    for (environment, value) in all {
        let entry = value
            .as_table()
            .ok_or_else(|| bad(environment, "must be a table".to_string()))?;
        for key in entry.keys() {
            if !ENVIRONMENT_KEYS.contains(&key.as_str()) {
                let hint = did_you_mean(key, ENVIRONMENT_KEYS.iter().copied())
                    .map(|k| format!(" — did you mean `{k}`?"))
                    .unwrap_or_default();
                return Err(bad(
                    environment,
                    format!("has no key named `{key}`{hint} (its key is `trace_sample`)"),
                ));
            }
        }
        let Some(rate) = entry.get("trace_sample") else {
            continue;
        };
        let rate = match rate {
            toml::Value::Float(f) => *f,
            toml::Value::Integer(i) => *i as f64,
            _ => {
                return Err(bad(
                    environment,
                    "`trace_sample` must be a number from 0 to 1, like `0.01`".to_string(),
                ));
            }
        };
        if !(0.0..=1.0).contains(&rate) {
            return Err(bad(
                environment,
                format!("`trace_sample = {rate}` must be from 0 (off) to 1 (every request)"),
            ));
        }
        let ppm = (rate * f64::from(ALWAYS)).round() as u32;
        if ppm > 0 {
            out.insert(environment.clone(), ppm);
        }
    }
    Ok(out)
}

/// `environment`'s `trace_sample` in parts per million from `bynk.toml` (honouring `overlay`),
/// or `None` when it is off: no manifest, no entry, `0`, or a manifest that does not read (the
/// manifest checks report that).
pub fn sample_for(
    project_root: &Path,
    overlay: &HashMap<PathBuf, String>,
    environment: &str,
) -> Option<u32> {
    let manifest = project_root.join("bynk.toml");
    let content = read_source(&manifest, overlay)
        .ok()
        .or_else(|| std::fs::read_to_string(&manifest).ok())?;
    let doc = content.parse::<toml::Table>().ok()?;
    let rates = deploy_trace_sample_from(doc.get("deploy")?.as_table()?).ok()?;
    rates.get(environment).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<BTreeMap<String, u32>, String> {
        let doc: toml::Table = text.parse().unwrap();
        deploy_trace_sample_from(doc["deploy"].as_table().unwrap()).map_err(|e| e.to_string())
    }

    #[test]
    fn a_rate_is_read_in_parts_per_million() {
        let rates = parse("[deploy.environments.staging]\ntrace_sample = 0.01\n[deploy.environments.prod]\ntrace_sample = 1\n").unwrap();
        assert_eq!(rates["staging"], 10_000);
        assert_eq!(rates["prod"], ALWAYS);
    }

    #[test]
    fn zero_and_an_unset_rate_are_off() {
        let rates =
            parse("[deploy.environments.staging]\ntrace_sample = 0\n[deploy.environments.prod]\n")
                .unwrap();
        assert!(rates.is_empty());
    }

    #[test]
    fn a_bad_entry_is_refused_with_the_environment_named() {
        for (text, expect) in [
            (
                "[deploy.environments.staging]\ntrace_sample = 2\n",
                "from 0 (off) to 1",
            ),
            (
                "[deploy.environments.staging]\ntrace_sample = -0.1\n",
                "from 0 (off) to 1",
            ),
            (
                "[deploy.environments.staging]\ntrace_sample = \"1\"\n",
                "must be a number",
            ),
            (
                "[deploy.environments.staging]\ntrace_smaple = 1\n",
                "did you mean `trace_sample`",
            ),
            (
                "[deploy]\nenvironments = 3\n",
                "must be a table of environments",
            ),
        ] {
            let e = parse(text).unwrap_err();
            assert!(e.contains(expect), "{text}: {e}");
        }
    }
}
