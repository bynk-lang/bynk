//! `[faults]`: where the project's copy of Bynk Faults is, for `bynk faults`.

use std::fs;
use std::path::Path;

use crate::paths::ProjectPathsError;

/// `[faults] url` of the project at `project_root`: `None` when it isn't set, or there is no
/// manifest.
pub fn try_read_faults_url(project_root: &Path) -> Result<Option<String>, ProjectPathsError> {
    let content = match fs::read_to_string(project_root.join("bynk.toml")) {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(ProjectPathsError::BadFaults {
                reason: format!("can't be read, because `bynk.toml` can't be: {e}"),
            });
        }
    };
    let doc = content
        .parse::<toml::Table>()
        .map_err(|_| ProjectPathsError::Malformed)?;
    match doc.get("faults").and_then(|v| v.as_table()) {
        Some(table) => faults_url_from(table),
        None => Ok(None),
    }
}

pub(crate) fn faults_url_from(table: &toml::Table) -> Result<Option<String>, ProjectPathsError> {
    let bad = |reason: String| ProjectPathsError::BadFaults { reason };
    match table.get("url") {
        None => Ok(None),
        Some(toml::Value::String(url)) => faults_origin(url).map(Some).map_err(bad),
        Some(_) => Err(bad(
            "must be a string, such as \"https://faults.example.com\"".to_string(),
        )),
    }
}

/// `url` without a trailing slash, when it is only a scheme and a host: `https`, or `http` for
/// this machine. The read key is sent there, so nothing else is accepted.
pub fn faults_origin(url: &str) -> Result<String, String> {
    let origin = url.strip_suffix('/').unwrap_or(url);
    let host = match origin.split_once("://") {
        Some(("https", host)) => host,
        Some(("http", host))
            if matches!(host.split(':').next(), Some("localhost" | "127.0.0.1")) =>
        {
            host
        }
        _ => {
            return Err(format!(
                "must start with `https://` (`{url}` doesn't); `http://` is only for `localhost` or `127.0.0.1`"
            ));
        }
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':');
    if host.is_empty() || !host.chars().all(plain) {
        return Err(format!(
            "must be only a scheme and a host, such as \"https://faults.example.com\", not `{url}`"
        ));
    }
    Ok(origin.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_is_a_scheme_and_a_host() {
        for (url, origin) in [
            ("https://faults.example.com", "https://faults.example.com"),
            ("https://faults.example.com/", "https://faults.example.com"),
            ("http://localhost:8787", "http://localhost:8787"),
        ] {
            assert_eq!(faults_origin(url).as_deref(), Ok(origin));
        }
        for url in [
            "",
            "https://",
            "faults.example.com",
            "http://faults.example.com",
            "http://localhost.example.com",
            "http://localhost:1@example.com",
            "https://me@faults.example.com",
            "https://faults.example.com/api",
            "https://faults.example.com?x=1",
        ] {
            assert!(faults_origin(url).is_err(), "{url}");
        }
    }

    #[test]
    fn the_table_is_read_and_checked() {
        let read = |text: &str| faults_url_from(&text.parse::<toml::Table>().unwrap());
        assert_eq!(read("").unwrap(), None);
        assert_eq!(
            read("url = \"https://f.example.com/\"").unwrap().as_deref(),
            Some("https://f.example.com")
        );
        let error = read("url = 1").unwrap_err().to_string();
        assert!(
            error.starts_with("`[faults]` `url` must be a string"),
            "{error}"
        );
    }
}
