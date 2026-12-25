//! `bynk publish` and `bynk yank` (packaging slice 4c, #2287, decisions B and
//! F): the client side of the publish API.
//!
//! `publish` checks the package, packs it, uploads it to the registry its
//! organisation routes to, and then reads the new line back through the
//! ordinary verifying client — so a server that signed anything other than
//! what was sent is caught at once.

use std::path::Path;

use bynk_project::manifest::{DependencySource, package_config_from};

use super::archive;
use super::{Client, TokenSource};
use crate::fetch::{FetchError, fail};

pub(crate) const PUBLISH_REFUSED: &str = "bynk.registry.publish_refused";

/// What `publish` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub name: String,
    pub version: String,
    pub checksum: String,
    pub registry: String,
    /// Nothing was uploaded (`--dry-run`).
    pub dry_run: bool,
    /// The files the archive holds, with their sizes in bytes.
    pub files: Vec<(String, u64)>,
    /// #5632: the experimental features the package lists, which a project that
    /// depends on it may need to allow.
    pub gates: Vec<String>,
}

/// Publish the package at `project` (which must already pass `bynk check`).
/// With `expect_checksum`, refuse — before anything is uploaded — unless the
/// tree packs to exactly that checksum (#2472, decision C): what an editor
/// showed in a plan is what gets published, or nothing is.
pub fn publish(
    project: &Path,
    dry_run: bool,
    expect_checksum: Option<&str>,
) -> Result<Published, FetchError> {
    let doc = crate::fetch::read_manifest(project)
        .ok_or_else(|| fail(PUBLISH_REFUSED, "there is no readable `bynk.toml` here"))?;
    let package = doc
        .get("package")
        .and_then(|v| v.as_table())
        .and_then(|t| package_config_from(t).ok())
        .ok_or_else(|| {
            fail(
                PUBLISH_REFUSED,
                "this project isn't a package: `bynk.toml` has no `[package]`",
            )
        })?;
    let version = package.version.clone().ok_or_else(|| {
        fail(
            PUBLISH_REFUSED,
            "`[package]` has no `version`, which publishing needs",
        )
    })?;
    for spec in crate::fetch::specs(&doc, "dependencies") {
        if !matches!(spec.source, DependencySource::Version(_)) {
            return Err(fail(
                PUBLISH_REFUSED,
                format!(
                    "the dependency `{}` is a path or git dependency, which a registry refuses — publish it, and depend on it by `version`",
                    spec.alias
                ),
            ));
        }
    }
    let name = format!("{}/{}", package.org, package.package);
    let archive::Packed {
        bytes,
        checksum,
        files,
    } = archive::pack_listing(project)
        .map_err(|e| fail(PUBLISH_REFUSED, format!("could not pack the package: {e}")))?;
    if let Some(expected) = expect_checksum
        && expected != checksum
    {
        return Err(fail(
            PUBLISH_REFUSED,
            format!(
                "the package changed since it was planned: it packs to {checksum}, not the expected {expected} — plan it again"
            ),
        ));
    }
    let (mut client, registry) = client_for(project, &package.org);
    // A dry run refuses what the real one would.
    client.writable(&registry)?;
    let mut out = Published {
        name: name.clone(),
        version: version.clone(),
        checksum: checksum.clone(),
        registry: registry.clone(),
        dry_run,
        files,
        gates: super::gates::listed(project),
    };
    if dry_run {
        return Ok(out);
    }
    let (status, body) =
        client.api_write(&registry, "PUT", &format!("{name}/{version}"), Some(&bytes))?;
    if status != 201 && status != 200 {
        return Err(refused(&client, &registry, &package.org, status, &body));
    }
    // Read it back as any consumer would.
    client.forget(&registry, &name);
    let lines = client.lines(&registry, &name)?;
    let line = lines.iter().find(|l| l.version == version).ok_or_else(|| {
        fail(
            PUBLISH_REFUSED,
            format!(
                "registry `{registry}` accepted `{name}` {version}, but its index doesn't list it"
            ),
        )
    })?;
    if line.checksum != checksum {
        return Err(fail(
            crate::fetch::CHECKSUM_MISMATCH,
            format!(
                "registry `{registry}` signed `{name}` {version} as the tree {}, but bynk sent {checksum}",
                line.checksum
            ),
        ));
    }
    out.checksum = line.checksum.clone();
    Ok(out)
}

/// Yank (or, with `undo`, un-yank) `package` `version` through its
/// registry's API, and confirm it by reading the index back.
pub fn yank(
    project: &Path,
    package: &str,
    version: &str,
    undo: bool,
) -> Result<String, FetchError> {
    let org = package.split('/').next().unwrap_or_default();
    let (mut client, registry) = client_for(project, org);
    let verb = if undo { "unyank" } else { "yank" };
    let (status, body) = client.api_write(
        &registry,
        "POST",
        &format!("{package}/{version}/{verb}"),
        None,
    )?;
    if !(200..300).contains(&status) {
        return Err(refused(&client, &registry, org, status, &body));
    }
    client.forget(&registry, package);
    let lines = client.lines(&registry, package)?;
    match lines.iter().find(|l| l.version == version) {
        Some(l) if l.yanked == undo => Err(fail(
            PUBLISH_REFUSED,
            format!("registry `{registry}` accepted the {verb}, but its index doesn't show it"),
        )),
        Some(_) => Ok(registry),
        None => Err(fail(
            PUBLISH_REFUSED,
            format!("registry `{registry}` has no `{package}` {version}"),
        )),
    }
}

/// A client over the project's (or workspace's) `[registries]` and lock,
/// acting for `org` (R3.2, #2383), and the registry `org` routes to.
fn client_for(project: &Path, org: &str) -> (Client, String) {
    let root = bynk_project::lock::lock_root(project);
    let lock = std::fs::read_to_string(root.join(bynk_project::lock::LOCK_FILE))
        .ok()
        .and_then(|t| bynk_project::lock::parse_lock(&t).ok());
    let client = Client::new(super::commands::registries_of(&root), lock.as_ref()).acting_for(org);
    let registry = client.route(org);
    (client, registry)
}

/// A refusal from the API, with its JSON `error` and `message` when present,
/// and — R3.2 (#2383, E) — where the refused token came from.
fn refused(client: &Client, registry: &str, org: &str, status: u16, body: &[u8]) -> FetchError {
    let parsed: Option<(String, String)> = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            Some((
                v.get("error")?.as_str()?.to_owned(),
                v.get("message")?.as_str()?.to_owned(),
            ))
        });
    let source = client.token_source(registry);
    let hint = token_hint(registry, org, status, source);
    let why = match parsed {
        Some((code, message)) => {
            format!("registry `{registry}` refused it (HTTP {status}, `{code}`): {message}")
        }
        None if status == 401 => format!("registry `{registry}` needs a publish token (HTTP 401)"),
        None => format!("registry `{registry}` refused it (HTTP {status})"),
    };
    fail(PUBLISH_REFUSED, format!("{why}{hint}"))
}

/// What to do about a `401` or `403`: where the token came from, and how to
/// give `org` its own.
fn token_hint(registry: &str, org: &str, status: u16, source: Option<&TokenSource>) -> String {
    let save = format!("save one for `{org}` with `bynk org token mint {org} --save`");
    match (status, source) {
        (401, None) => format!(
            "\n  = note: no token was found: set `{}`, or {save}",
            bynk_project::manifest::registry_token_var(registry)
        ),
        (401, Some(source @ TokenSource::Organisation { .. })) => format!(
            "\n  = note: the token came from {source}; if it expired or was revoked, replace it with `bynk org token mint {org} --save --force`"
        ),
        (403, Some(source @ TokenSource::Organisation { .. })) => {
            format!("\n  = note: the token came from {source}")
        }
        (401 | 403, Some(source @ TokenSource::Var(_))) => format!(
            "\n  = note: the token came from {source}, which is used instead of any saved token"
        ),
        (401 | 403, Some(source @ TokenSource::Registry(_))) => {
            format!("\n  = note: the token came from {source}; {save}")
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_token_s_source_is_named() {
        let var = TokenSource::Var("BYNK_REGISTRY_BYNK_TOKEN".into());
        let wide = TokenSource::Registry("bynk".into());
        let own = TokenSource::Organisation {
            registry: "bynk".into(),
            org: "acme".into(),
        };
        assert_eq!(
            token_hint("bynk", "acme", 401, None),
            "\n  = note: no token was found: set `BYNK_REGISTRY_BYNK_TOKEN`, or save one for `acme` with `bynk org token mint acme --save`"
        );
        assert_eq!(
            token_hint("bynk", "acme", 403, Some(&wide)),
            "\n  = note: the token came from `[registries.bynk] token`; save one for `acme` with `bynk org token mint acme --save`"
        );
        assert_eq!(
            token_hint("bynk", "acme", 403, Some(&own)),
            "\n  = note: the token came from `[registries.bynk.organisations.acme] token`"
        );
        assert!(token_hint("bynk", "acme", 401, Some(&var)).contains("instead of any saved token"));
        assert!(
            token_hint("bynk", "acme", 401, Some(&own))
                .ends_with("`bynk org token mint acme --save --force`")
        );
        assert_eq!(token_hint("bynk", "acme", 409, Some(&own)), "");
    }
}
