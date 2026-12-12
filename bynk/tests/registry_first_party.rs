//! R6.2 (#2413): the first-party registry's identity and trust, over the real
//! binary and `file://` registries. Only the registry named `bynk` may serve
//! the id `bynk`, and only anchored at the pinned key; every refusal below is
//! `bynk.registry.key_mismatch`, and a refused registry resolves nothing.
//!
//! The pin is pointed at a local registry through `BYNK_TEST_FIRST_PARTY`,
//! which only a `test-first-party` build reads (this crate's self
//! dev-dependency turns the feature on for its tests, and never for a release).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PIN_VAR: &str = "BYNK_TEST_FIRST_PARTY";

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("registry-first-party")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn file_url(dir: &Path) -> String {
    let path = dir.display().to_string().replace('\\', "/");
    if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    }
}

/// `bynk <args>` in `cwd`, with an isolated `BYNK_HOME`, and the first-party
/// pin override `pin` (`<index> <key>`) when given.
fn bynk(cwd: &Path, args: &[&str], pin: Option<&str>) -> (i32, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bynk"));
    cmd.args(args)
        .current_dir(cwd)
        .env("BYNK_HOME", cwd.join("home"))
        .env_remove(PIN_VAR)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(pin) = pin {
        cmd.env(PIN_VAR, pin);
    }
    let out = cmd.output().expect("spawn");
    (
        out.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

/// A registry under `root/<dir>` with id `id` publishing `acme/money` 1.0.0.
/// Returns its directory and its `ed25519:` key.
fn registry(root: &Path, dir: &str, id: &str) -> (PathBuf, String) {
    let reg = root.join(dir);
    let key = root.join(format!("{dir}.key"));
    let (code, out) = bynk(
        root,
        &[
            "registry",
            "init",
            reg.to_str().unwrap(),
            "--id",
            id,
            "--key-out",
            key.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(code, 0, "{out}");
    let pin = out
        .lines()
        .find_map(|l| l.strip_prefix("key = \""))
        .and_then(|l| l.strip_suffix('"'))
        .expect("init prints the key")
        .to_string();
    let pkg = root.join(format!("pkgs-{dir}"));
    write(
        &pkg.join("bynk.toml"),
        "[package]\nname = \"acme/money\"\nversion = \"1.0.0\"\n",
    );
    write(
        &pkg.join("src/currency.bynk"),
        "commons currency\n\nfn double(c: Int) -> Int {\n  c * 2\n}\n",
    );
    let (code, out) = bynk(
        root,
        &[
            "registry",
            "add",
            reg.to_str().unwrap(),
            pkg.to_str().unwrap(),
            "--key",
            key.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(code, 0, "{out}");
    (reg, pin)
}

/// A consumer of `acme/money` at `root/app`, with `registries` as extra
/// `bynk.toml` text.
fn app(root: &Path, registries: &str) -> PathBuf {
    let app = root.join("app");
    let _ = std::fs::remove_dir_all(&app);
    write(
        &app.join("bynk.toml"),
        &format!(
            "[project]\nname = \"app\"\n{registries}\n[dependencies]\nmoney = {{ package = \"acme/money\", version = \"^1\" }}\n"
        ),
    );
    write(
        &app.join("src/books.bynk"),
        "commons books\n\nuses money.currency\n\nfn total(n: Int) -> Int {\n  double(n)\n}\n",
    );
    app
}

fn pin_of(reg: &Path, key: &str) -> String {
    format!("{} {key}", file_url(reg))
}

/// The refusal: exit 1, `key_mismatch`, and nothing locked.
fn assert_refused(code: i32, out: &str, app: &Path, needle: &str) {
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error[bynk.registry.key_mismatch]"), "{out}");
    assert!(out.contains(needle), "{out}");
    assert!(
        !app.join("bynk.lock").exists()
            || !std::fs::read_to_string(app.join("bynk.lock"))
                .unwrap()
                .contains("acme/money"),
        "a refused registry must not be locked"
    );
}

#[test]
fn the_pinned_first_party_registry_with_id_bynk_resolves_an_unrouted_organisation() {
    let root = scratch("ok");
    let (reg, key) = registry(&root, "bynk-reg", "bynk");
    let app = app(&root, "");
    let (code, out) = bynk(&app, &["check"], Some(&pin_of(&reg, &key)));
    assert_eq!(code, 0, "{out}");
    let lock = std::fs::read_to_string(app.join("bynk.lock")).unwrap();
    assert!(lock.contains("id = \"bynk\""), "{lock}");
}

#[test]
fn the_first_party_config_must_say_id_bynk() {
    let root = scratch("wrong-id");
    // Anchored at the right key, but the config says another id.
    let (reg, key) = registry(&root, "acme-reg", "acme");
    let app = app(&root, "");
    let (code, out) = bynk(&app, &["check"], Some(&pin_of(&reg, &key)));
    assert_refused(code, &out, &app, "says its id is `acme`, not `bynk`");
}

#[test]
fn a_first_party_config_with_no_id_is_refused() {
    let root = scratch("no-id");
    let (reg, key) = registry(&root, "bynk-reg", "bynk");
    // A valid config with the `id` key removed (not a broken one).
    let mut config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(reg.join("config.json")).unwrap()).unwrap();
    assert!(config.as_object_mut().unwrap().remove("id").is_some());
    std::fs::write(reg.join("config.json"), config.to_string()).unwrap();
    let app = app(&root, "");
    let (code, out) = bynk(&app, &["check"], Some(&pin_of(&reg, &key)));
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error[bynk.registry.unavailable]"), "{out}");
    assert!(
        !app.join("bynk.lock").exists()
            || !std::fs::read_to_string(app.join("bynk.lock"))
                .unwrap()
                .contains("acme/money")
    );
}

#[test]
fn a_mismatched_pinned_key_is_refused() {
    let root = scratch("wrong-key");
    let (reg, _key) = registry(&root, "bynk-reg", "bynk");
    let (_other, other_key) = registry(&root, "other-reg", "bynk");
    let app = app(&root, "");
    // The pin names the other registry's key; this registry's chain can't
    // lead from it.
    let (code, out) = bynk(&app, &["check"], Some(&pin_of(&reg, &other_key)));
    assert_refused(code, &out, &app, "don't lead from the trusted key");
}

#[test]
fn a_configured_registry_cannot_claim_the_id_bynk() {
    let root = scratch("configured");
    let (reg, key) = registry(&root, "squatter", "bynk");
    // Routed by `[registries]`, even with its own key pinned: it gains no
    // trust, and it may not wear the first-party id.
    let app = app(
        &root,
        &format!(
            "\n[registries.corp]\nindex = \"{}\"\norganisations = [\"acme\"]\nkey = \"{key}\"\n",
            file_url(&reg)
        ),
    );
    let (code, out) = bynk(&app, &["check"], None);
    assert_refused(code, &out, &app, "claims the id `bynk`");
    // ... also with the first-party pin pointing elsewhere.
    let (real, real_key) = registry(&root, "real", "bynk");
    let (code, out) = bynk(&app, &["check"], Some(&pin_of(&real, &real_key)));
    assert_refused(code, &out, &app, "claims the id `bynk`");
}

#[test]
fn a_mirror_of_another_registry_cannot_claim_the_id_bynk() {
    let root = scratch("mirror-claim");
    let (origin, key) = registry(&root, "origin", "bynk");
    let mirror = root.join("mirror");
    copy_dir(&origin, &mirror);
    let app = app(
        &root,
        &format!(
            "\n[registries.elsewhere]\nindex = \"{}\"\norganisations = [\"acme\"]\nkey = \"{key}\"\n\n[registries.corp]\nindex = \"{}\"\nmirror-of = \"elsewhere\"\n",
            file_url(&origin),
            file_url(&mirror)
        ),
    );
    let (code, out) = bynk(&app, &["check"], None);
    assert_refused(code, &out, &app, "claims the id `bynk`");
}

#[test]
fn a_mirror_of_bynk_keeps_the_pinned_trust() {
    let root = scratch("mirror-ok");
    let (origin, key) = registry(&root, "origin", "bynk");
    let mirror = root.join("mirror");
    copy_dir(&origin, &mirror);
    let mirrored = |app_dir: &Path| {
        let _ = app_dir;
        format!(
            "\n[registries.corp]\nindex = \"{}\"\nmirror-of = \"bynk\"\n",
            file_url(&mirror)
        )
    };
    // The pin's own index is unreachable: the read goes through the mirror,
    // and is verified against the pinned root.
    let pin = format!("{} {key}", file_url(&root.join("unreachable")));
    let app = app(&root, &mirrored(&root));
    let (code, out) = bynk(&app, &["check"], Some(&pin));
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("on first use"), "{out}");
    // A mirror serving a config under a key the pin doesn't name is refused.
    let (_, other_key) = registry(&root, "other", "bynk");
    let pin = format!("{} {other_key}", file_url(&root.join("unreachable")));
    let app = self::app(&root, &mirrored(&root));
    let (code, out) = bynk(&app, &["check"], Some(&pin));
    assert_refused(code, &out, &app, "don't lead from the trusted key");
    // A mirror of `bynk` whose config says another id is refused.
    let (acme, acme_key) = registry(&root, "acme-reg", "acme");
    let acme_mirror = root.join("acme-mirror");
    copy_dir(&acme, &acme_mirror);
    let pin = format!("{} {acme_key}", file_url(&root.join("unreachable")));
    let app = self::app(
        &root,
        &format!(
            "\n[registries.corp]\nindex = \"{}\"\nmirror-of = \"bynk\"\n",
            file_url(&acme_mirror)
        ),
    );
    let (code, out) = bynk(&app, &["check"], Some(&pin));
    assert_refused(code, &out, &app, "says its id is `acme`, not `bynk`");
}

#[test]
fn a_malformed_override_fails_closed() {
    let root = scratch("malformed");
    let app = app(&root, "");
    for bad in ["", "no-space-here", " ed25519:x", "file:///x "] {
        let (code, out) = bynk(&app, &["check"], Some(bad));
        assert_eq!(code, 1, "{bad:?}: {out}");
        assert!(out.contains("error[bynk.registry.unavailable]"), "{out}");
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        let dest = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &dest)
        } else {
            std::fs::copy(&p, &dest).unwrap();
        }
    }
}

/// The token a `bynk registry token` run printed (stdout), from its merged
/// output.
fn token_in(out: &str) -> &str {
    out.lines()
        .map(str::trim)
        .find(|l| l.starts_with("bynk_"))
        .expect("a minted token")
}

/// `bynk registry serve` over `root/<dir>`, signing with `root/<dir>.key`, on
/// a loopback port: the conformance suite speaks HTTP only.
struct Server {
    child: std::process::Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serve(root: &Path, dir: &str) -> Server {
    use std::io::{BufRead, BufReader};
    // Tokens for `acme` and `globex` (`<org>.token`), for a full run; the
    // server reads the tokens file when it starts.
    for org in ["acme", "globex"] {
        let tokens = root.join("tokens.toml");
        let (code, out) = bynk(
            root,
            &["registry", "token", tokens.to_str().unwrap(), "--org", org],
            None,
        );
        assert_eq!(code, 0, "{out}");
        std::fs::write(root.join(format!("{org}.token")), token_in(&out)).unwrap();
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .args([
            "registry",
            "serve",
            dir,
            "--key",
            &format!("{dir}.key"),
            "--tokens",
            "tokens.toml",
            "--listen",
            "127.0.0.1:0",
        ])
        .current_dir(root)
        .env("BYNK_HOME", root.join("home"))
        .env_remove(PIN_VAR)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let mut port = None;
    for line in lines.by_ref() {
        let line = line.unwrap();
        if let Some(rest) = line.split(" on http://127.0.0.1:").nth(1) {
            port = rest.split_whitespace().next().and_then(|p| p.parse().ok());
            break;
        }
    }
    std::thread::spawn(move || for _ in lines {});
    Server {
        child,
        port: port.expect("the server reported its address"),
    }
}

/// Conformance reads a registry whose id is `bynk` as the pinned first-party
/// registry, so a read-only run against it passes. Before, it opened the URL
/// under its own name and the id check refused it (`config.chain`), so no
/// release could check production.
#[test]
fn conformance_checks_the_first_party_registry_against_the_pin() {
    let root = scratch("conformance");
    let (_reg, key) = registry(&root, "bynk-reg", "bynk");
    let (_other, other_key) = registry(&root, "other-reg", "other");
    let server = serve(&root, "bynk-reg");
    // `127.0.0.1`, not `localhost`: no IPv6 fallback on hosts without it.
    let url = format!("http://127.0.0.1:{}/", server.port);
    let pin = format!("{url} {key}");
    let run = |key_arg: &str, pin: &str| {
        bynk(
            &root,
            &[
                "registry",
                "conformance",
                &url,
                "--read-only",
                "--package",
                "acme/money",
                "--key",
                key_arg,
            ],
            Some(pin),
        )
    };

    let (code, out) = run(&key, &pin);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("pass  config.chain"), "{out}");
    assert!(out.contains("pass  read.lines"), "{out}");

    // A `--key` that isn't the pinned root is refused, not silently ignored.
    let (code, out) = run(&other_key, &pin);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("fail  config.chain")
            && out.contains("isn't the first-party registry's pinned root"),
        "{out}"
    );

    // With no pin, nothing can be the first-party registry.
    let (code, out) = run(&key, "");
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("bynk.registry.unavailable"), "{out}");

    // No `--key`: the pin alone, as the deploy workflow's read check may run it.
    let (code, out) = bynk(
        &root,
        &[
            "registry",
            "conformance",
            &url,
            "--read-only",
            "--package",
            "acme/money",
        ],
        Some(&pin),
    );
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("pass  config.chain"), "{out}");
    assert!(out.contains("pass  read.archive"), "{out}");
}

/// A full run (publish, consume, yank) against a registry whose id is `bynk`:
/// the publishing path and the fresh consumer open it as the pinned
/// first-party registry too.
#[test]
fn a_full_conformance_run_passes_against_the_first_party_registry() {
    let root = scratch("conformance-full");
    let (_reg, key) = registry(&root, "bynk-reg", "bynk");
    let server = serve(&root, "bynk-reg");
    let full = std::fs::read_to_string(root.join("acme.token")).unwrap();
    let narrow = std::fs::read_to_string(root.join("globex.token")).unwrap();
    let url = format!("http://127.0.0.1:{}/", server.port);
    let out = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .args([
            "registry",
            "conformance",
            &url,
            "--org",
            "acme",
            "--narrow-token-env",
            "NARROW",
        ])
        .current_dir(&root)
        .env("BYNK_HOME", root.join("home"))
        .env(PIN_VAR, format!("{url} {key}"))
        .env("BYNK_REGISTRY_CONFORMANCE_TOKEN", &full)
        .env("NARROW", &narrow)
        .output()
        .expect("spawn");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(0), "{text}");
    for id in [
        "config.chain",
        "publish.created",
        "consume.resolve",
        "yank.unyank",
    ] {
        assert!(
            text.lines().any(|l| l.contains("pass") && l.contains(id)),
            "{id}: {text}"
        );
    }
}
