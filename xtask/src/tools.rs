//! The tool pins of `tools.toml` (CI/CD redesign S4.2, #4910; D4 of design/tracks/ci-cd-redesign.md).
//!
//! `tools.toml` holds the version of each tool CI installs that no manifest Dependabot reads holds:
//! nextest, binaryen, zig and cargo-zigbuild (and their digests), cargo-deny and the docs deploy's Wrangler. A bump is an edit to that one
//! file. The installers read it through `scripts/ci/read-pin.sh`, which also answers for
//! `wasm-bindgen-cli` from the `wasm-bindgen` crate's version in `Cargo.lock`: that pair must match,
//! and a second source in `tools.toml` could disagree with the lockfile Dependabot moves.
//!
//! [`drift`] is the half of `cargo xtask sync --check` that keeps it so: every key is present and
//! shaped like a version, no workflow or action names a version for a tool `tools.toml` owns, and no
//! script has gone back to holding a copy.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The file, from the repository root.
pub const TOOLS_FILE: &str = "tools.toml";
/// The script that reads it.
pub const READ_PIN: &str = "scripts/ci/read-pin.sh";
/// The installers that read it.
pub const INSTALL_TOOL: &str = "scripts/ci/install-tool.sh";
pub const INSTALL_BINARYEN: &str = "scripts/ci/install-binaryen.sh";
pub const INSTALL_ZIGBUILD: &str = "scripts/ci/install-zigbuild.sh";
/// The docs deploy, whose Wrangler is `wrangler-deploy`.
pub const DEPLOY_WORKFLOW: &str = ".github/workflows/deploy-site.yml";

/// The keys of `tools.toml`, and no others.
pub const KEYS: [&str; 9] = [
    "binaryen",
    "binaryen-sha256-linux-x64",
    "cargo-deny",
    "cargo-zigbuild",
    "cargo-zigbuild-sha256-linux-x64",
    "nextest",
    "wrangler-deploy",
    "ziglang",
    "ziglang-sha256-linux-x64",
];

/// The `tool:` names an install step may not give a version for, because `tools.toml` (nextest, cargo-deny) or
/// `Cargo.lock` (wasm-bindgen) owns it.
const OWNED_TOOLS: [&str; 5] = [
    "cargo-deny",
    "nextest",
    "cargo-nextest",
    "wasm-bindgen",
    "wasm-bindgen-cli",
];

/// The `key = "value"` lines of `tools.toml` text. Comments and blank lines are skipped; anything
/// else, and a key given twice, is an error. Reads exactly what `scripts/ci/read-pin.sh` reads.
pub fn parse(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        let at = n + 1;
        // The same lines `read-pin.sh` reads: the key at column 0, a quoted value, and an optional
        // trailing `# comment`. An indented line is an error here because the script would not
        // find its key.
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || {
            format!(
                "{TOOLS_FILE} line {at}: expected `key = \"value\"` at the start of the line, with an optional trailing `# comment`: {line}"
            )
        };
        let (key, rest) = line.split_once(" = \"").ok_or_else(bad)?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(bad());
        }
        let (value, after) = rest.split_once('"').ok_or_else(bad)?;
        let after = after.trim();
        if !after.is_empty() && !after.starts_with('#') {
            return Err(bad());
        }
        if out.insert(key.to_string(), value.to_string()).is_some() {
            return Err(format!("{TOOLS_FILE} line {at}: `{key}` is given twice"));
        }
    }
    Ok(out)
}

/// The pins of the repository at `root`.
pub fn load(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let text = fs::read_to_string(root.join(TOOLS_FILE))
        .map_err(|e| format!("cannot read {TOOLS_FILE}: {e}"))?;
    parse(&text)
}

fn numbers(value: &str, parts: std::ops::RangeInclusive<usize>) -> bool {
    let p: Vec<&str> = value.split('.').collect();
    parts.contains(&p.len())
        && p.iter()
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What is wrong with the pins of `map`: a key missing or unknown, or a value that is not what the
/// installer expects of it.
pub fn shape_problems(map: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for key in KEYS {
        if !map.contains_key(key) {
            out.push(format!("{TOOLS_FILE} has no `{key}`"));
        }
    }
    for key in map.keys() {
        if !KEYS.contains(&key.as_str()) {
            out.push(format!(
                "{TOOLS_FILE} has an unknown key `{key}` (a tool it pins is added to `xtask/src/tools.rs` as well)"
            ));
        }
    }
    let shape = |key: &str, ok: &dyn Fn(&str) -> bool, want: &str, out: &mut Vec<String>| {
        if let Some(v) = map.get(key)
            && !ok(v)
        {
            out.push(format!("{TOOLS_FILE}: `{key}` is `{v}`, expected {want}"));
        }
    };
    shape(
        "nextest",
        &|v| numbers(v, 2..=3),
        "a line or a version (`0.9`, `0.9.140`)",
        &mut out,
    );
    shape(
        "binaryen",
        &|v| numbers(v, 1..=1),
        "a release number (`120`)",
        &mut out,
    );
    for key in KEYS.into_iter().filter(|k| k.contains("-sha256-")) {
        shape(
            key,
            &|v| v.len() == 64 && v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "64 lowercase hex digits",
            &mut out,
        );
    }
    for key in ["cargo-zigbuild", "ziglang"] {
        shape(
            key,
            &|v| numbers(v, 3..=3),
            "an exact version (`0.25.1`)",
            &mut out,
        );
    }
    shape(
        "cargo-deny",
        &|v| numbers(v, 3..=3),
        "an exact version (`0.22.2`)",
        &mut out,
    );
    shape(
        "wrangler-deploy",
        &|v| numbers(v, 3..=3),
        "an exact version (`4.112.0`)",
        &mut out,
    );
    out
}

fn read(root: &Path, relative: &str) -> Result<String, String> {
    fs::read_to_string(root.join(relative)).map_err(|e| format!("cannot read {relative}: {e}"))
}

/// `.yml` and `.yaml` files directly under `dir`, as paths relative to `root`.
fn yaml_in(root: &Path, dir: &str) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(root.join(dir))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| {
            matches!(
                e.path().extension().and_then(|x| x.to_str()),
                Some("yml" | "yaml")
            )
        })
        .map(|e| format!("{dir}/{}", e.file_name().to_string_lossy()))
        .collect();
    out.sort();
    out
}

/// Every workflow and composite action: what may name a tool.
fn pipeline_files(root: &Path) -> Vec<String> {
    let mut files = yaml_in(root, ".github/workflows");
    for entry in fs::read_dir(root.join(".github/actions"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let rel = format!(".github/actions/{}", entry.file_name().to_string_lossy());
        files.extend(yaml_in(root, &rel));
    }
    files.sort();
    files
}

/// Every file [`drift`] reads, relative to `root`: for a test that copies them to a scratch tree.
pub fn input_files(root: &Path) -> Vec<String> {
    let mut files = vec![
        TOOLS_FILE.to_string(),
        "Cargo.lock".to_string(),
        READ_PIN.to_string(),
        INSTALL_TOOL.to_string(),
        INSTALL_BINARYEN.to_string(),
        INSTALL_ZIGBUILD.to_string(),
    ];
    files.extend(pipeline_files(root));
    files.sort();
    files.dedup();
    files
}

/// Whether `text` starts with three dot-separated numbers (`4.112.0`, then anything not a digit).
fn is_exact_version_prefix(text: &str) -> bool {
    let mut parts = 0;
    let mut rest = text;
    loop {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return false;
        }
        parts += 1;
        rest = &rest[digits..];
        if parts == 3 {
            return true;
        }
        match rest.strip_prefix('.') {
            Some(after) => rest = after,
            None => return false,
        }
    }
}

/// A `tool: name@version` line, as `(name, version)`, on a non-comment line.
fn tool_with_version(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start().strip_prefix("tool:")?.trim();
    let (name, version) = rest.split_once('@')?;
    Some((name.trim(), version.trim()))
}

/// What is out of step: the one line each, naming the file.
pub fn drift(root: &Path) -> Result<Vec<String>, String> {
    let map = load(root)?;
    let mut out = shape_problems(&map);

    for file in pipeline_files(root) {
        let text = read(root, &file)?;
        for (n, line) in text.lines().enumerate() {
            let at = n + 1;
            if line.trim_start().starts_with('#') {
                continue;
            }
            if let Some((name, _)) = tool_with_version(line)
                && OWNED_TOOLS.contains(&name)
            {
                out.push(format!(
                    "{file}:{at} names a version for `{name}`: it is `tools.toml`'s (nextest, cargo-deny) or Cargo.lock's (wasm-bindgen), so install it as `tool: {name}`"
                ));
            }
            // The container action's toolchain install broke on rust-toolchain.toml (1.98.0): cargo-deny
            // is installed through install-tool and run on the runner.
            if line.contains("EmbarkStudios/cargo-deny-action") {
                out.push(format!(
                    "{file}:{at} uses EmbarkStudios/cargo-deny-action: install it as `tool: cargo-deny` (pinned in tools.toml) and run `cargo deny` on the runner"
                ));
            }
            // An exact version (`wrangler@4.112.0`). A floating line such as the registry canary's
            // `wrangler@4` is on purpose: it checks the service against the newest release.
            if line.split("wrangler@").skip(1).any(is_exact_version_prefix) {
                out.push(format!(
                    "{file}:{at} hard-codes a Wrangler version: the docs deploy's is `wrangler-deploy` in tools.toml, the product's is the manifest `cargo xtask sync` copies"
                ));
            }
        }
    }

    // Assigned to a variable first: a failing command substitution inside an `echo` argument does
    // not stop `bash -e`, and the deploy would then run the newest Wrangler (review of #4918).
    if !read(root, DEPLOY_WORKFLOW)?.contains("=\"$(bash scripts/ci/read-pin.sh wrangler-deploy)\"")
    {
        out.push(format!(
            "{DEPLOY_WORKFLOW} does not read its Wrangler into a variable with `version=\"$(bash scripts/ci/read-pin.sh wrangler-deploy)\"`, which is what makes a failed read stop the step"
        ));
    }
    // And only a full x.y.z may reach npx (the maintainer's ruling on #4918).
    if !read(root, DEPLOY_WORKFLOW)?.contains("=~ ^[0-9]+\\.[0-9]+\\.[0-9]+$ ]]") {
        out.push(format!(
            "{DEPLOY_WORKFLOW} does not refuse a Wrangler version that is not a full x.y.z before it reaches npx"
        ));
    }
    for (script, tool) in [
        (INSTALL_BINARYEN, "binaryen"),
        (INSTALL_ZIGBUILD, "zig or cargo-zigbuild"),
    ] {
        let text = read(root, script)?;
        for (n, line) in text.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with('#') {
                continue;
            }
            let holds_version = code.split_once('=').is_some_and(|(name, v)| {
                matches!(name, "VERSION" | "ZIG" | "ZIGBUILD")
                    && v.starts_with(|c: char| c.is_ascii_digit())
            });
            let holds_digest = code
                .split(|c: char| !c.is_ascii_hexdigit())
                .any(|w| w.len() == 64);
            if holds_version || holds_digest {
                out.push(format!(
                    "{script}:{} holds a {tool} version or digest of its own: both are read from tools.toml",
                    n + 1
                ));
            }
        }
        if !text.contains("read-pin.sh") {
            out.push(format!("{script} does not read tools.toml"));
        }
    }
    if !read(root, INSTALL_TOOL)?.contains("read-pin.sh") {
        out.push(format!(
            "{INSTALL_TOOL} does not read the pins with read-pin.sh"
        ));
    }
    if !root.join(READ_PIN).is_file() {
        out.push(format!("{READ_PIN} is missing"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_parses_to_its_keys_and_skips_comments() {
        let map = parse("# c\n\nnextest = \"0.9\"\nbinaryen = \"120\"\n").unwrap();
        assert_eq!(map["nextest"], "0.9");
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn a_malformed_or_repeated_line_is_an_error() {
        assert!(parse("nextest 0.9\n").is_err());
        assert!(parse("nextest = 0.9\n").is_err());
        assert!(parse("nextest = \"0.9\"\nnextest = \"0.8\"\n").is_err());
        assert!(parse("a = \"b\"c\"\n").is_err());
        // What read-pin.sh could not find is an error here too: an indented key, a key with a
        // character the script's pattern does not take, text after the value.
        assert!(parse("  nextest = \"0.9\"\n").is_err());
        assert!(parse("a.b = \"1\"\n").is_err());
        assert!(parse("nextest = \"0.9\" extra\n").is_err());
        // And what it reads is read here: a trailing comment.
        assert_eq!(
            parse("nextest = \"0.9\" # the line\n").unwrap()["nextest"],
            "0.9"
        );
    }

    #[test]
    fn a_key_is_present_known_and_shaped() {
        let good = parse(&format!(
            "nextest = \"0.9\"\nbinaryen = \"120\"\nbinaryen-sha256-linux-x64 = \"{d}\"\ncargo-deny = \"0.22.2\"\nwrangler-deploy = \"4.112.0\"\ncargo-zigbuild = \"0.25.1\"\ncargo-zigbuild-sha256-linux-x64 = \"{d}\"\nziglang = \"0.17.1\"\nziglang-sha256-linux-x64 = \"{d}\"\n",
            d = "ddb097af51d1bdb17300d986b0de7d97422f1933dedb4c9eda3510e0bf4076cc"
        ))
        .unwrap();
        assert_eq!(shape_problems(&good), Vec::<String>::new());
        let mut bad = good.clone();
        bad.remove("nextest");
        bad.insert("extra".into(), "1".into());
        bad.insert("binaryen".into(), "v120".into());
        bad.insert("wrangler-deploy".into(), "4".into());
        bad.insert("cargo-deny".into(), "0.22".into());
        bad.insert("binaryen-sha256-linux-x64".into(), "ABC".into());
        bad.insert("ziglang".into(), "0.17".into());
        bad.insert("cargo-zigbuild-sha256-linux-x64".into(), "ABC".into());
        let p = shape_problems(&bad);
        assert_eq!(p.len(), 8, "{p:?}");
    }

    #[test]
    fn an_exact_wrangler_version_is_told_from_a_floating_line() {
        assert!(is_exact_version_prefix("4.112.0 pages deploy"));
        assert!(is_exact_version_prefix("4.1.0\""));
        assert!(!is_exact_version_prefix("4 --version"));
        assert!(!is_exact_version_prefix("4.112 pages"));
        assert!(!is_exact_version_prefix("latest"));
    }

    #[test]
    fn a_tool_line_with_a_version_is_read() {
        assert_eq!(
            tool_with_version("          tool: nextest@0.9"),
            Some(("nextest", "0.9"))
        );
        assert_eq!(tool_with_version("          tool: nextest"), None);
        assert_eq!(tool_with_version("    # tool: nextest@0.9"), None);
    }
}
