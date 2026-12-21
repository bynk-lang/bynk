//! `cargo xtask sync` (CI/CD redesign S4.1, D4): the Wrangler version, written once and copied by
//! the tool instead of by hand.
//!
//! The one source is `bynk-tests/tests/wrangler/package.json`, where Dependabot proposes a bump.
//! The version is in two kinds of place:
//!
//! - Files that carry a copy: `WRANGLER_SPEC` in `bynk-driver/src/tools/pins.rs`, and every
//!   install command the goldens of `bynk doctor` and `bynk dev`'s preflight, the editor-contract
//!   snapshot, three docs pages and the Dev Container feature print. [`plan`] works out their new
//!   text and [`apply`] writes it. A changed feature script ships only with a new feature
//!   `version`, so the same run moves that by one patch.
//! - The workflows' pre-warm steps, which read the version from the manifest through
//!   `scripts/ci/wrangler-spec.sh` and so hold no copy. [`drift`] reports one that does.
//!
//! The feature's `version` also moves with its content, not only with a pin: see
//! [`crate::feature_lock`] (S4.3).
//!
//! `cargo xtask sync --check` fails on any difference. `tests/wrangler_pin_sync.rs` runs the same
//! check over the real tree, and a simulated Dependabot bump (edit the manifest, run [`apply`])
//! leaves nothing else to do by hand.

use crate::feature_lock;
use std::fs;
use std::path::{Path, PathBuf};

/// The manifest Dependabot bumps: the one source of the Wrangler version.
pub const MANIFEST: &str = "bynk-tests/tests/wrangler/package.json";

/// Where the version is a Rust constant, `pub const WRANGLER_SPEC: &str = "wrangler@<v>";`.
pub const PINS_RS: &str = "bynk-driver/src/tools/pins.rs";

/// The Dev Container feature's install script, whose pinned Wrangler ships only with a new feature
/// `version`, and the manifest that holds it.
pub const FEATURE_SCRIPT: &str = "features/src/bynk/install.sh";
pub const FEATURE_JSON: &str = "features/src/bynk/devcontainer-feature.json";
pub use crate::feature_lock::LOCK;

/// The manifest that pins the TypeScript the runtime is type-checked with: the one source of the
/// feature's `TYPESCRIPT_SPEC` (S4.3). Dependabot bumps it; the feature follows within the major
/// `bynk-emit` has tested, and a new major is raised deliberately there.
pub const TYPESCRIPT_MANIFEST: &str = "bynk-emit/runtime/package.json";
pub const TYPESCRIPT_MAJOR_FILE: &str = "bynk-emit/src/lib.rs";

/// The package whose pin in `bynk-emit/runtime/package.json` is copied to `bynk-std` and to the blessed
/// fixtures that print it: a Dependabot bump of it is complete after `cargo xtask sync`.
pub const MYSQL2: &str = "mysql2";

/// Where the first-party npm pins are written (`FIRST_PARTY_NPM`).
pub const FIRST_PARTY_RS: &str = "bynk-std/src/lib.rs";

/// The directory whose `expected/package.json` files print the pin of a package a fixture's
/// emitted project depends on.
pub const FIXTURES: &str = "bynk-tests/tests/fixtures";

/// The files, relative to the repository root, that print the pinned Wrangler in an install
/// command: the goldens of `bynk doctor` and `bynk dev`'s preflight, the editor contract snapshot
/// taken from the doctor golden, the reference and install pages that print one, and the Dev
/// Container feature that installs it. Every `wrangler@<v>` in them is the pin.
pub const PIN_PRINTERS: [&str; 9] = [
    "bynk/tests/golden/dev-preflight.txt",
    "bynk/tests/golden/doctor.json",
    "bynk/tests/golden/doctor.short",
    "bynk-lsp/editor-contract.json",
    "site/src/content/docs/reference/tooling/editor-and-tooling/doctor.md",
    "site/src/content/docs/reference/tooling/bynk-cli.md",
    FEATURE_SCRIPT,
    FEATURE_JSON,
    "site/src/content/docs/book/introduction/install.md",
];

/// The workflows whose pre-warm step names the pinned Wrangler (`registry-canary.yml` does not: it
/// checks the registry service against the newest release, floating on purpose).
pub const PIN_WORKFLOWS: [&str; 3] = ["ci.yml", "release.yml", "release-bootstrap.yml"];

/// What a pre-warm step runs: the version comes from the manifest, so there is nothing to keep in
/// step. `shell: bash` makes the `$(...)` the same on every runner, and `bash` makes the script's mode not matter.
pub const PREWARM_COMMAND: &str = "npx -y \"$(bash scripts/ci/wrangler-spec.sh)\" --version";

/// The script that prints `wrangler@<version>` from the manifest.
pub const SPEC_SCRIPT: &str = "scripts/ci/wrangler-spec.sh";

/// A file's new text, where it differs from what is on disk.
#[derive(Debug, PartialEq)]
pub struct Edit {
    /// Relative to the repository root.
    pub path: String,
    pub text: String,
}

/// The `wrangler` version `package.json` pins.
pub fn pinned_version(root: &Path) -> Result<String, String> {
    let path = root.join(MANIFEST);
    let text = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let key = "\"wrangler\": \"";
    let at = text
        .find(key)
        .ok_or_else(|| format!("{MANIFEST} has no `wrangler` dependency"))?
        + key.len();
    let version = text[at..].split('"').next().unwrap_or_default().to_string();
    if !is_exact(&version) {
        return Err(format!(
            "{MANIFEST} pins `{version}`: an exact version (`4.169.1`), not a range or a tag"
        ));
    }
    Ok(version)
}

/// The `typescript` version the runtime manifest pins, which must be an exact version inside the
/// major `bynk-emit` has tested (`TYPESCRIPT_MAJOR_TESTED`). A different major is refused, so the
/// feature never installs a TypeScript the compiler has not been verified against.
pub fn typescript_version(root: &Path) -> Result<String, String> {
    let text = read(root, TYPESCRIPT_MANIFEST)?;
    let key = "\"typescript\": \"";
    let at = text
        .find(key)
        .ok_or_else(|| format!("{TYPESCRIPT_MANIFEST} has no `typescript` dependency"))?
        + key.len();
    let version = text[at..].split('"').next().unwrap_or_default().to_string();
    if !is_exact(&version) {
        return Err(format!(
            "{TYPESCRIPT_MANIFEST} pins typescript `{version}`: an exact version (`7.0.2`), not a range or a tag"
        ));
    }
    let lib = read(root, TYPESCRIPT_MAJOR_FILE)?;
    let head = "pub const TYPESCRIPT_MAJOR_TESTED: u32 = ";
    let tested = lib
        .find(head)
        .map(|i| {
            lib[i + head.len()..]
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_string()
        })
        .ok_or_else(|| format!("{TYPESCRIPT_MAJOR_FILE} has no `TYPESCRIPT_MAJOR_TESTED`"))?;
    let major = version.split('.').next().unwrap_or_default();
    if major != tested {
        return Err(format!(
            "{TYPESCRIPT_MANIFEST} pins typescript {version}, but bynk-emit has tested major {tested} \
             (TYPESCRIPT_MAJOR_TESTED in {TYPESCRIPT_MAJOR_FILE}): raise TYPESCRIPT_MAJOR_TESTED \
             deliberately, with the tests that go with it, or keep the manifest on {tested}.x; the \
             Dev Container feature is not rewritten to a major that has not been tested"
        ));
    }
    Ok(version)
}

/// The version the runtime manifest pins `package` at, an exact one.
pub fn runtime_pin(root: &Path, package: &str) -> Result<String, String> {
    let text = read(root, TYPESCRIPT_MANIFEST)?;
    let key = format!("\"{package}\": \"");
    let at = text
        .find(&key)
        .ok_or_else(|| format!("{TYPESCRIPT_MANIFEST} has no `{package}` dependency"))?
        + key.len();
    let version = text[at..].split('"').next().unwrap_or_default().to_string();
    if !is_exact(&version) {
        return Err(format!(
            "{TYPESCRIPT_MANIFEST} pins {package} `{version}`: an exact version, not a range or a tag"
        ));
    }
    Ok(version)
}

/// `text` (`bynk-std/src/lib.rs`) with the `version` of the `FIRST_PARTY_NPM` entry for `package`
/// made `version`.
pub fn with_first_party_version(
    text: &str,
    package: &str,
    version: &str,
) -> Result<String, String> {
    let head = format!("package: \"{package}\",");
    let at = text.find(&head).ok_or_else(|| {
        format!("{FIRST_PARTY_RS} has no `FIRST_PARTY_NPM` entry for `{package}`")
    })? + head.len();
    let key = "version: \"";
    let from = at
        + text[at..]
            .find(key)
            .ok_or_else(|| format!("{FIRST_PARTY_RS}: the `{package}` entry has no `version`"))?
        + key.len();
    let to = from
        + text[from..]
            .find('"')
            .ok_or_else(|| format!("{FIRST_PARTY_RS}: the `{package}` version is not closed"))?;
    Ok(format!("{}{version}{}", &text[..from], &text[to..]))
}

/// `text` with every `"<package>": "<version>"` made `version`.
pub fn with_dependency_version(text: &str, package: &str, version: &str) -> String {
    let key = format!("\"{package}\": \"");
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(&key) {
        let from = at + key.len();
        out.push_str(&rest[..from]);
        let after = &rest[from..];
        match after.find('"') {
            Some(end) => {
                out.push_str(version);
                rest = &after[end..];
            }
            None => {
                rest = after;
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The blessed fixture manifests (`expected/package.json` under [`FIXTURES`]) that depend on
/// `package`, relative to `root`, sorted.
pub fn fixture_manifests(root: &Path, package: &str) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, key: &str, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, key, out);
            } else if path.file_name().is_some_and(|n| n == "package.json")
                && path
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|n| n == "expected")
                && fs::read_to_string(&path).is_ok_and(|t| t.contains(key))
                && let Ok(relative) = path.strip_prefix(root)
            {
                out.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &root.join(FIXTURES),
        root,
        &format!("\"{package}\": \""),
        &mut out,
    );
    out.sort();
    out
}

/// `script` with the string in `TYPESCRIPT_SPEC="…"` made `spec`.
pub fn with_typescript_spec(script: &str, spec: &str) -> Result<String, String> {
    let head = "TYPESCRIPT_SPEC=\"";
    let from = script
        .find(head)
        .ok_or_else(|| format!("{FEATURE_SCRIPT} has no `TYPESCRIPT_SPEC`"))?
        + head.len();
    let to = from
        + script[from..].find('"').ok_or_else(|| {
            format!("{FEATURE_SCRIPT}: the `TYPESCRIPT_SPEC` string is not closed")
        })?;
    Ok(format!("{}{spec}{}", &script[..from], &script[to..]))
}

/// Three numbers and no range: `4.169.1`, never `4`, `^4.169.1` or `latest`.
pub fn is_exact(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// `text` with every `wrangler@<version>` made `spec`, where a version is numbers joined by single
/// dots (`4`, `4.1.0`). A full stop after it stays (`wrangler@4.1.0.` ends a sentence), and an
/// `@` followed by anything else (`wrangler@latest`) is left alone.
pub fn with_spec_tokens(text: &str, spec: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("wrangler@") {
        out.push_str(&rest[..at]);
        let after = &rest[at + "wrangler@".len()..];
        let bytes = after.as_bytes();
        let mut len = 0;
        while len < bytes.len() && bytes[len].is_ascii_digit() {
            len += 1;
        }
        // A dot belongs to the version only when a digit follows it.
        while len > 0
            && bytes.get(len) == Some(&b'.')
            && bytes.get(len + 1).is_some_and(u8::is_ascii_digit)
        {
            len += 1;
            while len < bytes.len() && bytes[len].is_ascii_digit() {
                len += 1;
            }
        }
        if len == 0 {
            out.push_str("wrangler@");
        } else {
            out.push_str(spec);
        }
        rest = &after[len..];
    }
    out.push_str(rest);
    out
}

/// `text` with the string in `pub const WRANGLER_SPEC: &str = "…";` made `spec`.
pub fn with_spec_constant(text: &str, spec: &str) -> Result<String, String> {
    let head = "pub const WRANGLER_SPEC: &str = \"";
    let from = text
        .find(head)
        .ok_or_else(|| format!("{PINS_RS} has no `WRANGLER_SPEC` constant"))?
        + head.len();
    let to = from
        + text[from..]
            .find('"')
            .ok_or_else(|| format!("{PINS_RS}: the `WRANGLER_SPEC` string is not closed"))?;
    Ok(format!("{}{spec}{}", &text[..from], &text[to..]))
}

/// `manifest` with the patch number of its `"version": "x.y.z"` raised by one.
pub fn with_bumped_patch(manifest: &str) -> Result<String, String> {
    let key = "\"version\": \"";
    let at = manifest
        .find(key)
        .ok_or_else(|| format!("{FEATURE_JSON} has no `version`"))?
        + key.len();
    let end = at
        + manifest[at..]
            .find('"')
            .ok_or_else(|| format!("{FEATURE_JSON}: the `version` string is not closed"))?;
    let mut parts = manifest[at..end]
        .split('.')
        .map(|n| {
            n.parse::<u64>()
                .map_err(|_| format!("{FEATURE_JSON}: `{n}` is not a number"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    *parts
        .last_mut()
        .ok_or("the feature version has no patch number")? += 1;
    let bumped: Vec<String> = parts.iter().map(u64::to_string).collect();
    Ok(format!(
        "{}{}{}",
        &manifest[..at],
        bumped.join("."),
        &manifest[end..]
    ))
}

fn read(root: &Path, relative: &str) -> Result<String, String> {
    let path = root.join(relative);
    fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))
}

/// The files whose text is not what the manifest's version makes it, with the text it should be.
pub fn plan(root: &Path) -> Result<Vec<Edit>, String> {
    let want = format!("wrangler@{}", pinned_version(root)?);
    let mut edits = Vec::new();
    let mut push = |path: &str, before: &str, after: String| {
        if before != after {
            edits.push(Edit {
                path: path.to_string(),
                text: after,
            });
        }
    };

    let pins = read(root, PINS_RS)?;
    push(PINS_RS, &pins, with_spec_constant(&pins, &want)?);

    for relative in PIN_PRINTERS {
        let text = read(root, relative)?;
        if !text.contains("wrangler@") {
            return Err(format!(
                "{relative} names no Wrangler to sync: drop it from PIN_PRINTERS"
            ));
        }
        push(relative, &text, with_spec_tokens(&text, &want));
    }

    // `mysql2`'s pin follows the runtime manifest into `bynk-std` and the blessed fixtures that print it.
    let mysql = runtime_pin(root, MYSQL2)?;
    let first_party = read(root, FIRST_PARTY_RS)?;
    push(
        FIRST_PARTY_RS,
        &first_party,
        with_first_party_version(&first_party, MYSQL2, &mysql)?,
    );
    for relative in fixture_manifests(root, MYSQL2) {
        let text = read(root, &relative)?;
        push(
            &relative,
            &text,
            with_dependency_version(&text, MYSQL2, &mysql),
        );
    }

    // The feature's TypeScript follows the runtime manifest, within the tested major (S4.3).
    let typescript = format!("typescript@{}", typescript_version(root)?);
    let script = text_after(root, &edits, FEATURE_SCRIPT)?;
    let followed = with_typescript_spec(&script, &typescript)?;
    if followed != script {
        edits.retain(|e| e.path != FEATURE_SCRIPT);
        edits.push(Edit {
            path: FEATURE_SCRIPT.to_string(),
            text: followed,
        });
    }

    // The feature publishes only a version GHCR does not have yet, so a changed install script
    // with the same `version` would reach nobody: the version moves with the script.
    if edits.iter().any(|e| e.path == FEATURE_SCRIPT) {
        let json = read(root, FEATURE_JSON)?;
        // The manifest itself prints the pin too, so the version bump goes on its synced text.
        let synced = edits
            .iter()
            .position(|e| e.path == FEATURE_JSON)
            .map(|i| edits.remove(i).text)
            .unwrap_or(json);
        edits.push(Edit {
            path: FEATURE_JSON.to_string(),
            text: with_bumped_patch(&synced)?,
        });
    }
    // S4.3 (#4945): the feature's version moves with its content, not only with a pin. Against the
    // pair `features/bynk.lock` records, a script or manifest a person edited by hand gets its
    // patch raised here too, and the lock is written with the pair that results.
    let script = text_after(root, &edits, FEATURE_SCRIPT)?;
    let manifest = text_after(root, &edits, FEATURE_JSON)?;
    let lock_text = read_lock(root)?;
    let lock = lock_text.as_deref().map(feature_lock::parse).transpose()?;
    let (settled, recorded) = feature_lock::settle(&script, &manifest, lock.as_ref())?;
    if settled != manifest {
        edits.retain(|e| e.path != FEATURE_JSON);
        edits.push(Edit {
            path: FEATURE_JSON.to_string(),
            text: settled,
        });
    }
    let recorded_text = feature_lock::render(&recorded);
    if lock_text.as_deref() != Some(recorded_text.as_str()) {
        edits.push(Edit {
            path: LOCK.to_string(),
            text: recorded_text,
        });
    }
    Ok(edits)
}

/// A file's text once `edits` are applied: the edit's, or what is on disk.
fn text_after(root: &Path, edits: &[Edit], relative: &str) -> Result<String, String> {
    match edits.iter().find(|e| e.path == relative) {
        Some(e) => Ok(e.text.clone()),
        None => read(root, relative),
    }
}

/// The lock's text, or `None` when there is no lock. Only a missing file is no lock: a lock that cannot
/// be read is an error, not a licence to record whatever is there as published.
fn read_lock(root: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(root.join(LOCK)) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("read {LOCK}: {e}")),
    }
}

/// Where the feature on disk stands against its lock (S4.3).
pub fn feature_state(root: &Path) -> Result<feature_lock::State, String> {
    let lock = read_lock(root)?
        .map(|text| feature_lock::parse(&text))
        .transpose()?;
    feature_lock::state(
        &read(root, FEATURE_SCRIPT)?,
        &read(root, FEATURE_JSON)?,
        lock.as_ref(),
    )
}

/// Every file `cargo xtask sync` reads (`plan`, `drift` and the tool-pin check they run), relative to
/// `root`, sorted. Two tests build on it, so a new read added to `plan` or `drift` is listed here,
/// next to them, and nowhere else: the scratch copy `wrangler_pin_sync` tries a bump on, and the
/// `ci.yml` filter check (`sync_ci_filter`, #5150) that a change to any of these starts the Rust test
/// job. A file read and not listed here is a file whose change CI would not run the check for (#5110).
pub fn input_files(root: &Path) -> Vec<String> {
    let mut files: Vec<String> = [
        MANIFEST,
        PINS_RS,
        SPEC_SCRIPT,
        FEATURE_SCRIPT,
        FEATURE_JSON,
        // The feature follows TypeScript's manifest within the tested major, and records its
        // version and digest in the lock (S4.3).
        TYPESCRIPT_MANIFEST,
        TYPESCRIPT_MAJOR_FILE,
        LOCK,
        FIRST_PARTY_RS,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    files.extend(fixture_manifests(root, MYSQL2));
    files.extend(PIN_PRINTERS.iter().map(|s| s.to_string()));
    files.extend(
        PIN_WORKFLOWS
            .iter()
            .map(|name| format!(".github/workflows/{name}")),
    );
    // `drift` also checks the other tool pins (S4.2), which read these.
    files.extend(crate::tools::input_files(root));
    files.sort();
    files.dedup();
    files
}

/// What is out of step with the manifest, one line each: a file [`plan`] would change, and a
/// workflow whose pre-warm step is not the one that reads the manifest.
pub fn drift(root: &Path) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = plan(root)?
        .iter()
        .filter(|e| e.path != LOCK)
        .map(|e| format!("{} is not what the manifest's version makes it", e.path))
        .collect();
    if let Some(reason) = feature_state(root)?.reason() {
        out.push(format!("{LOCK}: {reason}"));
    }
    for name in PIN_WORKFLOWS {
        let yaml = read(root, &format!(".github/workflows/{name}"))?;
        if !yaml.contains(&format!("run: {PREWARM_COMMAND}")) {
            out.push(format!(
                "{name} has no pre-warm step `run: {PREWARM_COMMAND}`: a workflow reads the \
                 version from the manifest and does not write it"
            ));
        }
        if let Some(line) = yaml
            .lines()
            .find(|l| l.trim_start().starts_with("run:") && l.contains("npx -y wrangler@"))
        {
            out.push(format!(
                "{name} hard-codes a Wrangler version: `{}`",
                line.trim()
            ));
        }
    }
    if !root.join(SPEC_SCRIPT).is_file() {
        out.push(format!("{SPEC_SCRIPT} is missing"));
    }
    // The other tool pins (S4.2): `tools.toml` and the files that read it.
    out.extend(crate::tools::drift(root)?);
    Ok(out)
}

/// Write every file [`plan`] changes; the paths written, in order.
pub fn apply(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut written = Vec::new();
    for edit in plan(root)? {
        let path = root.join(edit.path);
        fs::write(&path, edit.text).map_err(|e| format!("write {}: {e}", path.display()))?;
        written.push(path);
    }
    Ok(written)
}
