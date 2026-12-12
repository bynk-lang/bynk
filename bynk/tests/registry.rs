//! Registries (packaging slice 4a, #2274), over the real binaries, against
//! static registries built with `bynk registry init`/`add` and read as
//! `file://` indexes — or over a local HTTP test server for auth. No test
//! touches the network. Each test has its own `BYNK_HOME`.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

/// Each request a test server saw: its path, and whether it carried a token.
type Seen = Arc<Mutex<Vec<(String, bool)>>>;

use bynk::registry::protocol::{Config, KeyEntry, SigningKey, rotation_payload};

fn bin(name: &str) -> PathBuf {
    let bynk = PathBuf::from(env!("CARGO_BIN_EXE_bynk"));
    if name == "bynk" {
        bynk
    } else {
        bynk.parent().unwrap().join(name)
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("registry")
        .join(name);
    if dir.exists() {
        writable(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn writable(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            writable(&p);
        } else if let Ok(m) = std::fs::metadata(&p) {
            let mut perms = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(&p, perms);
        }
    }
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

/// `bin <args>` in `cwd` with `BYNK_HOME = home` and `env`.
fn run(name: &str, cwd: &Path, home: &Path, args: &[&str], env: &[(&str, &str)]) -> (i32, String) {
    let mut cmd = Command::new(bin(name));
    cmd.args(args)
        .current_dir(cwd)
        .env("BYNK_HOME", home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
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

fn bynk(cwd: &Path, home: &Path, args: &[&str]) -> (i32, String) {
    run("bynk", cwd, home, args, &[])
}

/// `bynk <args>` with no first-party pin: a malformed `BYNK_TEST_FIRST_PARTY`
/// resolves to "unavailable" (Decision E of #2413), so an unrouted
/// organisation never reaches the live registry from a test.
fn bynk_unpinned(cwd: &Path, home: &Path, args: &[&str]) -> (i32, String) {
    run("bynk", cwd, home, args, &[("BYNK_TEST_FIRST_PARTY", "")])
}

/// `dir` as a `file://` URL TOML and every platform accept.
fn file_url(dir: &Path) -> String {
    let path = dir.display().to_string().replace('\\', "/");
    if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    }
}

/// A registry at `root/registry` (id `acme`), its key at `root/acme.key`.
fn registry(root: &Path) -> (PathBuf, PathBuf, String) {
    let dir = root.join("registry");
    let key = root.join("acme.key");
    let (code, out) = bynk(
        root,
        &root.join("home"),
        &[
            "registry",
            "init",
            dir.to_str().unwrap(),
            "--id",
            "acme",
            "--key-out",
            key.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{out}");
    let pin = out
        .lines()
        .find(|l| l.starts_with("key = "))
        .unwrap()
        .to_string();
    (dir, key, pin)
}

/// Publish `acme/<name>` at `version` with `body` as its `commons <unit>`,
/// and `deps` (TOML lines for `[dependencies]`).
#[allow(clippy::too_many_arguments)]
fn publish(
    root: &Path,
    reg: &Path,
    key: &Path,
    name: &str,
    version: &str,
    unit: &str,
    body: &str,
    deps: &str,
) {
    let pkg = root.join("pkgs").join(format!("{name}-{version}"));
    let mut manifest = format!("[package]\nname = \"acme/{name}\"\nversion = \"{version}\"\n");
    if !deps.is_empty() {
        manifest.push_str(&format!("\n[dependencies]\n{deps}"));
    }
    write(&pkg.join("bynk.toml"), &manifest);
    write(&pkg.join(format!("src/{unit}.bynk")), body);
    let (code, out) = bynk(
        root,
        &root.join("home"),
        &[
            "registry",
            "add",
            reg.to_str().unwrap(),
            pkg.to_str().unwrap(),
            "--key",
            key.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{out}");
}

fn currency(factor: i32) -> String {
    format!("commons currency\n\nfn double(c: Int) -> Int {{\n  c * {factor}\n}}\n")
}

/// A consumer at `root/app` routing `acme` to `index`, depending on
/// `acme/money` at `range`, with a commons using it.
fn app(root: &Path, index: &str, range: &str, extra: &str) -> PathBuf {
    let app = root.join("app");
    write(
        &app.join("bynk.toml"),
        &format!(
            "[project]\nname = \"app\"\n\n[registries.acme-internal]\nindex = \"{index}\"\norganisations = [\"acme\"]\n{extra}\n[dependencies]\nmoney = {{ package = \"acme/money\", version = \"{range}\" }}\n"
        ),
    );
    write(
        &app.join("src/books.bynk"),
        "commons books\n\nuses money.currency\n\nfn total(n: Int) -> Int {\n  double(n)\n}\n",
    );
    app
}

fn lock(app: &Path) -> String {
    std::fs::read_to_string(app.join("bynk.lock")).unwrap_or_default()
}

/// `bynk registry init <root>/<dir> --id <id>`, its key at `<root>/<dir>.key`.
fn init_with_id(root: &Path, dir: &str, id: &str) -> (i32, String, PathBuf) {
    let reg = root.join(dir);
    let key = root.join(format!("{dir}.key"));
    let (code, out) = bynk(
        root,
        &root.join("home"),
        &[
            "registry",
            "init",
            reg.to_str().unwrap(),
            "--id",
            id,
            "--key-out",
            key.to_str().unwrap(),
        ],
    );
    (code, out, reg)
}

#[test]
fn init_accepts_the_first_party_id_bynk() {
    // #4512: a registry's id is not a `[registries]` key, which is what reserves `bynk`.
    let root = scratch("init-bynk");
    let (code, out, reg) = init_with_id(&root, "first-party", "bynk");
    assert_eq!(code, 0, "{out}");
    let config = std::fs::read_to_string(reg.join("config.json")).unwrap();
    assert!(config.contains("\"id\": \"bynk\""), "{config}");
    assert!(root.join("first-party.key").exists());
}

#[test]
fn init_refuses_a_malformed_id_and_names_the_fault() {
    let root = scratch("init-bad-id");
    for (n, (id, fault)) in [
        ("", "is empty"),
        ("1acme", "start with a lowercase letter"),
        ("Acme", "start with a lowercase letter"),
        ("ac me", "can't contain ` `"),
        ("acme_labs", "did you mean `acme-labs`"),
    ]
    .into_iter()
    .enumerate()
    {
        // Each case has its own directory, so "nothing is written" is checked independently.
        let (code, out, reg) = init_with_id(&root, &format!("bad-{n}"), id);
        assert_ne!(code, 0, "`{id}` must be refused: {out}");
        assert!(
            out.contains(&format!("`{id}` isn't a registry id")),
            "{out}"
        );
        assert!(out.contains(fault), "`{id}` should say `{fault}`: {out}");
        assert!(
            !reg.join("config.json").exists(),
            "nothing is written for `{id}`"
        );
    }
}

#[test]
fn a_registry_package_is_selected_verified_locked_and_run() {
    let root = scratch("e2e");
    let (reg, key, _) = registry(&root);
    for (v, f) in [("1.2.0", 2), ("1.4.2", 3), ("2.0.0", 4)] {
        publish(&root, &reg, &key, "money", v, "currency", &currency(f), "");
    }
    let home = root.join("home");
    let app = app(&root, &file_url(&reg), "^1", "");
    write(
        &app.join("tests/books_test.bynk"),
        "suite books\n\ncase \"through the registry\" {\n  expect total(2) == 6\n}\n",
    );
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("trusting registry `acme-internal` (id `acme`)"),
        "{out}"
    );
    let text = lock(&app);
    assert!(
        text.contains("version = \"1.4.2\"\nsource = \"registry+acme-internal\""),
        "{text}"
    );
    assert!(
        text.contains("[[registry]]\nname = \"acme-internal\"\nid = \"acme\"\nkey = \"ed25519-fp:"),
        "{text}"
    );
    let (code, out) = bynk(&app, &home, &["check", "--locked", "--offline"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = bynk(&app, &home, &["test"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("through the registry"), "{out}");
}

#[test]
fn ranges_from_every_requirer_choose_one_version_or_conflict() {
    let root = scratch("select");
    let (reg, key, _) = registry(&root);
    for (v, f) in [("1.2.0", 2), ("1.4.2", 3), ("1.5.0", 5)] {
        publish(&root, &reg, &key, "money", v, "currency", &currency(f), "");
    }
    publish(
        &root,
        &reg,
        &key,
        "ledger",
        "0.1.0",
        "entries",
        "commons entries\n\nfn post(n: Int) -> Int {\n  n\n}\n",
        "money = { package = \"acme/money\", version = \"<1.5\" }\n",
    );
    let home = root.join("home");
    let app = app(&root, &file_url(&reg), "^1.2", "");
    let manifest = std::fs::read_to_string(app.join("bynk.toml")).unwrap();
    write(
        &app.join("bynk.toml"),
        &format!("{manifest}ledger = {{ package = \"acme/ledger\", version = \"^0.1\" }}\n"),
    );
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        lock(&app).contains("name = \"acme/money\"\nversion = \"1.4.2\""),
        "the highest both admit: {}",
        lock(&app)
    );

    // A range no version satisfies alongside the others.
    write(
        &app.join("bynk.toml"),
        &format!("{manifest}ledger = {{ package = \"acme/ledger\", version = \"^0.1\" }}\n")
            .replace("\"^1.2\"", "\"^1.5\""),
    );
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("error[bynk.package.version_conflict]"),
        "{out}"
    );
    assert!(
        out.contains("`^1.5` (from this project)") && out.contains("`<1.5` (from acme/ledger)"),
        "{out}"
    );
}

#[test]
fn a_lock_holds_until_update_and_a_yank_never_breaks_it() {
    let root = scratch("update");
    let (reg, key, _) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.4.2",
        "currency",
        &currency(3),
        "",
    );
    let home = root.join("home");
    let app = app(&root, &file_url(&reg), "^1", "");
    assert_eq!(bynk(&app, &home, &["check"]).0, 0);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.5.0",
        "currency",
        &currency(5),
        "",
    );
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 0, "{out}");
    assert!(lock(&app).contains("version = \"1.4.2\""));
    // Yanking the locked version doesn't break the locked build.
    let (code, out) = bynk(
        &root,
        &home,
        &[
            "registry",
            "yank",
            reg.to_str().unwrap(),
            "acme/money",
            "1.4.2",
        ],
    );
    assert_eq!(code, 0, "{out}");
    let (code, out) = bynk(&app, &home, &["check", "--locked"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = bynk(&app, &home, &["update", "money"]);
    assert_eq!(code, 0, "{out}");
    assert!(lock(&app).contains("version = \"1.5.0\""), "{}", lock(&app));
}

#[test]
fn a_republished_version_cannot_replace_a_locked_tree() {
    let root = scratch("republish");
    let (reg, key, pin) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.4.2",
        "currency",
        &currency(3),
        "",
    );
    let app = app(&root, &file_url(&reg), "^1", &format!("{pin}\n"));
    assert_eq!(bynk(&app, &root.join("home"), &["check"]).0, 0);
    let locked = lock(&app);
    // The registry re-signs 1.4.2 with different contents.
    std::fs::write(reg.join("acme/money"), "").unwrap();
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.4.2",
        "currency",
        &currency(9),
        "",
    );
    // A cold store (a fresh clone, or CI) must not take the new tree.
    let cold = root.join("cold-home");
    for args in [&["check"][..], &["check", "--locked"][..]] {
        let (code, out) = bynk(&app, &cold, args);
        assert_eq!(code, 1, "{args:?}: {out}");
        assert!(
            out.contains("error[bynk.package.checksum_mismatch]"),
            "{out}"
        );
        assert!(
            out.contains("a published version's contents changed"),
            "{out}"
        );
    }
    assert_eq!(lock(&app), locked, "the lock is untouched");
}

#[test]
fn keys_are_pinned_trusted_once_and_rotated_by_chain() {
    let root = scratch("trust");
    let (reg, key, pin) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.4.2",
        "currency",
        &currency(3),
        "",
    );
    let home = root.join("home");
    // A pinned key that isn't the registry's.
    let (stranger, _) = SigningKey::generate().unwrap();
    let app = app(
        &root,
        &file_url(&reg),
        "^1",
        &format!("key = \"{}\"\n", stranger.public()),
    );
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error[bynk.registry.key_mismatch]"), "{out}");
    // The right pin works, with no first-use notice.
    let app = self::app(&root, &file_url(&reg), "^1", &format!("{pin}\n"));
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("on first use"), "{out}");

    // Rotate: a new key signed by the old one. The lock keeps its trust
    // anchor, and lines signed by either key verify.
    let app = self::app(&root, &file_url(&reg), "^1", "");
    std::fs::remove_file(app.join("bynk.lock")).ok();
    assert_eq!(bynk(&app, &home, &["check"]).0, 0);
    let old = SigningKey::from_pkcs8(&std::fs::read(&key).unwrap()).unwrap();
    let (new, new_doc) = SigningKey::generate().unwrap();
    let mut config = Config::parse(&std::fs::read(reg.join("config.json")).unwrap()).unwrap();
    config.keys.push(KeyEntry {
        key: new.public(),
        sig: Some(old.sign(&rotation_payload("acme", &new.public()))),
    });
    std::fs::write(reg.join("config.json"), config.render()).unwrap();
    std::fs::write(&key, new_doc).unwrap();
    let before = lock(&app);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.5.0",
        "currency",
        &currency(5),
        "",
    );
    let (code, out) = bynk(&app, &home, &["update"]);
    assert_eq!(code, 0, "{out}");
    let after = lock(&app);
    assert!(after.contains("version = \"1.5.0\""), "{after}");
    let anchor = |l: &str| {
        l.lines()
            .find(|x| x.starts_with("key = "))
            .map(str::to_owned)
    };
    assert_eq!(
        anchor(&after),
        anchor(&before),
        "the trust anchor is unchanged"
    );

    // A config whose keys don't lead from the trusted key.
    let (rogue, _) = SigningKey::generate().unwrap();
    let mut bad = config.clone();
    bad.keys = vec![KeyEntry {
        key: rogue.public(),
        sig: None,
    }];
    std::fs::write(reg.join("config.json"), bad.render()).unwrap();
    let (code, out) = bynk(&app, &home, &["update"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error[bynk.registry.key_mismatch]"), "{out}");
}

#[test]
fn forged_and_replayed_lines_and_archives_are_refused() {
    let root = scratch("forge");
    let (reg, key, pin) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.4.2",
        "currency",
        &currency(3),
        "",
    );
    publish(
        &root,
        &reg,
        &key,
        "payments",
        "1.0.0",
        "currency",
        &currency(9),
        "",
    );
    let home = root.join("home");
    let app = app(&root, &file_url(&reg), "^1", &format!("{pin}\n"));
    // A line edited after signing.
    let index = reg.join("acme/money");
    let original = std::fs::read_to_string(&index).unwrap();
    std::fs::write(&index, original.replace("1.4.2", "1.4.3")).unwrap();
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error[bynk.registry.bad_signature]"), "{out}");
    // `acme/payments`' signed line served as `acme/money`.
    std::fs::write(
        &index,
        std::fs::read_to_string(reg.join("acme/payments")).unwrap(),
    )
    .unwrap();
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error[bynk.registry.bad_signature]"), "{out}");
    // A rewritten archive.
    std::fs::write(&index, &original).unwrap();
    let archive = std::fs::read_dir(reg.join("dl/sha256"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| std::fs::read(p).unwrap().windows(5).any(|w| w == b"c * 3"))
        .unwrap();
    let bytes = std::fs::read(&archive).unwrap();
    let tampered: Vec<u8> = String::from_utf8(bytes)
        .unwrap()
        .replace("c * 3", "c * 7")
        .into_bytes();
    std::fs::write(&archive, tampered).unwrap();
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("error[bynk.package.checksum_mismatch]"),
        "{out}"
    );
    // A malformed archive (here, one that climbs out of the package).
    std::fs::write(&archive, b"bynk-tree-v1\n../escape\x001\0x").unwrap();
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error[bynk.registry.bad_archive]"), "{out}");
}

#[test]
fn routing_mirrors_and_source_mismatch() {
    let root = scratch("routing");
    let (reg, key, pin) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.4.2",
        "currency",
        &currency(3),
        "",
    );
    let home = root.join("home");
    // An organisation no registry lists.
    let app = root.join("app");
    write(
        &app.join("bynk.toml"),
        "[project]\nname = \"app\"\n\n[dependencies]\nmoney = { package = \"acme/money\", version = \"^1\" }\n",
    );
    write(&app.join("src/books.bynk"), "commons books\n");
    let (code, out) = bynk_unpinned(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error[bynk.registry.unavailable]"), "{out}");
    assert!(
        out.contains("the first-party registry is unavailable: this release of `bynk` has no first-party registry to resolve it on")
            && out.contains("add a `[registries.<name>]` whose `organisations` lists the organisation")
            && !out.contains("isn't live yet"),
        "{out}"
    );

    // A mirror: a copy of the registry, verified against the origin's key.
    let mirror = root.join("mirror");
    copy_dir(&reg, &mirror);
    let app = self::app(
        &root,
        &file_url(&root.join("unreachable")),
        "^1",
        &format!(
            "{pin}\n\n[registries.corp]\nindex = \"{}\"\nmirror-of = \"acme-internal\"\n",
            file_url(&mirror)
        ),
    );
    std::fs::remove_file(app.join("bynk.lock")).ok();
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 0, "{out}");
    // A mirror that forges a line can't pass it off.
    let index = mirror.join("acme/money");
    std::fs::write(
        &index,
        std::fs::read_to_string(&index)
            .unwrap()
            .replace("1.4.2", "1.9.9"),
    )
    .unwrap();
    std::fs::remove_file(app.join("bynk.lock")).ok();
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error[bynk.registry.bad_signature]"), "{out}");

    // A locked package whose organisation is re-routed.
    let app = self::app(&root, &file_url(&reg), "^1", "");
    std::fs::remove_file(app.join("bynk.lock")).ok();
    assert_eq!(bynk(&app, &home, &["check"]).0, 0);
    let manifest = std::fs::read_to_string(app.join("bynk.toml")).unwrap();
    write(
        &app.join("bynk.toml"),
        &manifest.replace("[registries.acme-internal]", "[registries.elsewhere]"),
    );
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("error[bynk.registry.source_mismatch]"),
        "{out}"
    );
}

#[test]
fn a_hostile_config_and_a_mirror_of_the_first_party_registry_are_refused() {
    let root = scratch("config");
    let (reg, key, pin) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.4.2",
        "currency",
        &currency(3),
        "",
    );
    let home = root.join("home");
    // `dl` pointing at the local filesystem from a remote-looking registry, or
    // anywhere else its index doesn't allow.
    let mut config = Config::parse(&std::fs::read(reg.join("config.json")).unwrap()).unwrap();
    config.dl = "https://attacker.example/dl".into();
    std::fs::write(reg.join("config.json"), config.render()).unwrap();
    let app = app(&root, &file_url(&reg), "^1", &format!("{pin}\n"));
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("which its index") && out.contains("doesn't allow"),
        "{out}"
    );

    // A mirror of the first-party registry, in a build with no pin, trusts nothing.
    let app = root.join("app2");
    write(
        &app.join("bynk.toml"),
        &format!(
            "[project]\nname = \"app\"\n\n[registries.corp]\nindex = \"{}\"\nmirror-of = \"bynk\"\n\n[dependencies]\nmoney = {{ package = \"acme/money\", version = \"^1\" }}\n",
            file_url(&reg)
        ),
    );
    write(&app.join("src/books.bynk"), "commons books\n");
    let (code, out) = bynk_unpinned(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("error[bynk.registry.unavailable]") && !out.contains("on first use"),
        "{out}"
    );
}

#[test]
fn a_workspace_member_keeps_the_shared_trust_row() {
    let root = scratch("ws");
    let (reg, key, _) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.4.2",
        "currency",
        &currency(3),
        "",
    );
    let home = root.join("home");
    let ws = root.join("ws");
    write(
        &ws.join("bynk.toml"),
        &format!(
            "[workspace]\nmembers = [\"apps/*\"]\n\n[registries.acme-internal]\nindex = \"{}\"\norganisations = [\"acme\"]\n",
            file_url(&reg)
        ),
    );
    write(
        &ws.join("apps/a/bynk.toml"),
        "[project]\nname = \"a\"\n\n[dependencies]\nmoney = { package = \"acme/money\", version = \"^1\" }\n",
    );
    write(
        &ws.join("apps/a/src/books.bynk"),
        "commons books\n\nuses money.currency\n",
    );
    write(&ws.join("apps/b/bynk.toml"), "[project]\nname = \"b\"\n");
    write(&ws.join("apps/b/src/other.bynk"), "commons other\n");
    let (code, out) = bynk(&ws.join("apps/a"), &home, &["check"]);
    assert_eq!(code, 0, "{out}");
    let locked = std::fs::read_to_string(ws.join("bynk.lock")).unwrap();
    assert!(locked.contains("[[registry]]"), "{locked}");
    // From the member with no registry dependency, offline and locked.
    let (code, out) = bynk(
        &ws.join("apps/b"),
        &home,
        &["check", "--locked", "--offline"],
    );
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        std::fs::read_to_string(ws.join("bynk.lock")).unwrap(),
        locked
    );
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

/// A one-thread HTTP server over `dir`: `GET /<path>` serves the file. When
/// `token` is set, a request without `Authorization: Bearer <token>` is 401.
/// `redirect` maps a path to a `Location`. Records each request's path and
/// whether it carried an `Authorization` header.
fn serve(
    dir: PathBuf,
    token: Option<&'static str>,
    redirect: Option<(&'static str, String)>,
) -> (u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
            let mut auth = None;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).is_err() || h.trim().is_empty() {
                    break;
                }
                if let Some(v) = h
                    .strip_prefix("authorization: ")
                    .or_else(|| h.strip_prefix("Authorization: "))
                {
                    auth = Some(v.trim().to_string());
                }
            }
            log.lock().unwrap().push((path.clone(), auth.is_some()));
            let mut out = stream;
            if let Some((from, to)) = &redirect
                && path == *from
            {
                let _ = write!(
                    out,
                    "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                continue;
            }
            if let Some(t) = token
                && auth.as_deref() != Some(&format!("Bearer {t}"))
            {
                let _ = write!(
                    out,
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                continue;
            }
            match std::fs::read(dir.join(path.trim_start_matches('/'))) {
                Ok(body) => {
                    let _ = write!(
                        out,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = out.write_all(&body);
                }
                Err(_) => {
                    let _ = write!(
                        out,
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                }
            }
        }
    });
    (port, seen)
}

#[test]
fn tokens_go_only_to_the_registrys_origin() {
    let root = scratch("auth");
    let (reg, key, pin) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.4.2",
        "currency",
        &currency(3),
        "",
    );
    let mut config = Config::parse(&std::fs::read(reg.join("config.json")).unwrap()).unwrap();
    config.token_auth = true;
    std::fs::write(reg.join("config.json"), config.render()).unwrap();
    let home = root.join("home");
    let (port, _) = serve(reg.clone(), Some("s3cret"), None);
    let index = format!("http://localhost:{port}");
    let app = app(&root, &index, "^1", &format!("{pin}\n"));
    // No token: refused, with how to supply one — and no secret in sight.
    let (code, out) = bynk(&app, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("error[bynk.registry.http_failed]")
            && out.contains("BYNK_REGISTRY_ACME_INTERNAL_TOKEN"),
        "{out}"
    );
    let (code, out) = run(
        "bynk",
        &app,
        &home,
        &["check"],
        &[("BYNK_REGISTRY_ACME_INTERNAL_TOKEN", "s3cret")],
    );
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("s3cret"), "{out}");

    // A redirect to another origin drops the token.
    let (other, other_seen) = serve(reg.clone(), None, None);
    let (port2, _) = serve(
        reg.clone(),
        Some("s3cret"),
        Some((
            "/acme/money",
            format!("http://127.0.0.1:{other}/acme/money"),
        )),
    );
    let app = self::app(
        &root,
        &format!("http://localhost:{port2}"),
        "^1",
        &format!("{pin}\n"),
    );
    std::fs::remove_file(app.join("bynk.lock")).ok();
    let fresh = root.join("home2");
    let _ = run(
        "bynk",
        &app,
        &fresh,
        &["check"],
        &[("BYNK_REGISTRY_ACME_INTERNAL_TOKEN", "s3cret")],
    );
    let hits = other_seen.lock().unwrap().clone();
    assert!(
        hits.iter().any(|(p, _)| p == "/acme/money"),
        "the redirect was followed: {hits:?}"
    );
    assert!(
        hits.iter().all(|(_, auth)| !auth),
        "no token crossed origins: {hits:?}"
    );
}

#[test]
fn bynk_add_writes_the_dependency_and_keeps_comments() {
    let root = scratch("add");
    let (reg, key, pin) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.4.2",
        "currency",
        &currency(3),
        "",
    );
    let home = root.join("home");
    let app = root.join("app");
    write(
        &app.join("bynk.toml"),
        &format!(
            "# the shop\n[project]\nname = \"app\"  # display only\n\n[registries.acme-internal]\nindex = \"{}\"\norganisations = [\"acme\"]\n{pin}\n",
            file_url(&reg)
        ),
    );
    write(&app.join("src/books.bynk"), "commons books\n");
    let (code, out) = bynk(&app, &home, &["add", "acme/money"]);
    assert_eq!(code, 0, "{out}");
    let manifest = std::fs::read_to_string(app.join("bynk.toml")).unwrap();
    assert!(
        manifest.contains("# the shop") && manifest.contains("# display only"),
        "{manifest}"
    );
    assert!(
        manifest.contains("money = { package = \"acme/money\", version = \"^1.4.2\" }"),
        "{manifest}"
    );
    assert!(lock(&app).contains("version = \"1.4.2\""));
    let (code, out) = bynk(&app, &home, &["add", "acme/money"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("already has `money`"), "{out}");
}

#[test]
fn adding_an_identical_package_again_changes_nothing() {
    // #2311 (D10): the same tree at the same version is a retry, not a
    // conflict; a different tree is still refused.
    let root = scratch("identical");
    let (reg, key, _) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.0.0",
        "currency",
        &currency(2),
        "",
    );
    let before = std::fs::read_to_string(reg.join("acme/money")).unwrap();
    let pkg = root.join("pkgs").join("money-1.0.0");
    let (code, out) = bynk(
        &root,
        &root.join("home"),
        &[
            "registry",
            "add",
            reg.to_str().unwrap(),
            pkg.to_str().unwrap(),
            "--key",
            key.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("already present, identical"), "{out}");
    assert_eq!(
        std::fs::read_to_string(reg.join("acme/money")).unwrap(),
        before
    );
    write(&pkg.join("src/currency.bynk"), &currency(3));
    let (code, out) = bynk(
        &root,
        &root.join("home"),
        &[
            "registry",
            "add",
            reg.to_str().unwrap(),
            pkg.to_str().unwrap(),
            "--key",
            key.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("with a different tree"), "{out}");
    assert_eq!(
        std::fs::read_to_string(reg.join("acme/money")).unwrap(),
        before
    );

    // A retry after the version was yanked is still the identical tree: it
    // changes nothing, and the line stays yanked.
    write(&pkg.join("src/currency.bynk"), &currency(2));
    let (code, out) = bynk(
        &root,
        &root.join("home"),
        &[
            "registry",
            "yank",
            reg.to_str().unwrap(),
            "acme/money",
            "1.0.0",
        ],
    );
    assert_eq!(code, 0, "{out}");
    let yanked = std::fs::read_to_string(reg.join("acme/money")).unwrap();
    assert!(yanked.contains("\"yanked\":true"), "{yanked}");
    let (code, out) = bynk(
        &root,
        &root.join("home"),
        &[
            "registry",
            "add",
            reg.to_str().unwrap(),
            pkg.to_str().unwrap(),
            "--key",
            key.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("already present, identical"), "{out}");
    assert_eq!(
        std::fs::read_to_string(reg.join("acme/money")).unwrap(),
        yanked
    );
}

/// Publish `acme/money` at `version` with `[package] toolchain = "<minimum>"`.
fn publish_needing(root: &Path, reg: &Path, key: &Path, version: &str, minimum: &str) {
    let pkg = root.join("pkgs").join(format!("money-{version}"));
    write(
        &pkg.join("bynk.toml"),
        &format!(
            "[package]\nname = \"acme/money\"\nversion = \"{version}\"\ntoolchain = \"{minimum}\"\n"
        ),
    );
    write(&pkg.join("src/currency.bynk"), &currency(2));
    let (code, out) = bynk(
        root,
        &root.join("home"),
        &[
            "registry",
            "add",
            reg.to_str().unwrap(),
            pkg.to_str().unwrap(),
            "--key",
            key.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{out}");
}

/// S5 (#5351): the manifest's `toolchain` reaches the index line, selection skips a version that
/// needs a newer `bynk`, and when nothing else fits, fetch and `bynk add` name the minimum under
/// `bynk.package.toolchain_too_old`, not `version_conflict`.
#[test]
fn a_toolchain_minimum_reaches_the_index_and_selection() {
    let root = scratch("toolchain");
    let (reg, key, pin) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.0.0",
        "currency",
        &currency(3),
        "",
    );
    publish_needing(&root, &reg, &key, "1.1.0", "99.0.0");
    publish_needing(&root, &reg, &key, "2.0.0", "99.1.0");
    publish_needing(&root, &reg, &key, "2.1.0", "99.0.0");

    let index = std::fs::read_to_string(reg.join("acme/money")).unwrap();
    assert!(index.contains("\"toolchain\":\"99.0.0\""), "{index}");
    assert!(index.contains("\"toolchain\":null"), "{index}");

    // `^1` skips 1.1.0, which needs bynk 99, and takes 1.0.0.
    let home = root.join("home");
    let a = app(&root, &file_url(&reg), "^1", "");
    let (code, out) = bynk(&a, &home, &["check"]);
    assert_eq!(code, 0, "{out}");
    assert!(lock(&a).contains("version = \"1.0.0\""), "{}", lock(&a));

    // `^2`: every version needs a newer bynk. The least upgrade that helps is named.
    let a = app(&root, &file_url(&reg), "^2", "");
    let (code, out) = bynk(&a, &home, &["check"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("error[bynk.package.toolchain_too_old]")
            && out.contains("needs bynk 99.0.0 or newer; this is bynk "),
        "{out}"
    );
    assert!(!out.contains("version_conflict"), "{out}");

    // `bynk add` says why, where it used to drop the reason.
    let b = root.join("add_app");
    write(
        &b.join("bynk.toml"),
        &format!(
            "[project]\nname = \"app\"\n\n[registries.acme-internal]\nindex = \"{}\"\norganisations = [\"acme\"]\n{pin}\n",
            file_url(&reg)
        ),
    );
    write(&b.join("src/books.bynk"), "commons books\n");
    let (code, out) = bynk(&b, &home, &["add", "acme/money@^2"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("needs bynk 99.0.0 or newer")
            && out.contains("bynk.package.toolchain_too_old"),
        "{out}"
    );
}

/// S5 (#5351): a lock written by a newer `bynk` can pin a version that needs it. Under `--locked`
/// and `--offline`, from the store, an older `bynk` refuses the package with
/// `bynk.package.toolchain_too_old` and does not load it: selection skips the check for a locked
/// version, so the graph check is what catches it.
#[test]
fn a_locked_registry_package_that_needs_a_newer_bynk_is_refused_from_the_store() {
    let root = scratch("toolchain_locked");
    let (reg, key, pin) = registry(&root);
    publish(
        &root,
        &reg,
        &key,
        "money",
        "1.0.0",
        "currency",
        &currency(3),
        "",
    );
    let home = root.join("home");
    let a = app(&root, &file_url(&reg), "^1", &format!("{pin}\n"));
    let (code, out) = bynk(&a, &home, &["check"]);
    assert_eq!(code, 0, "{out}");
    let plain = lock(&a);

    // A newer bynk locked 1.1.0, which needs bynk 99.
    publish_needing(&root, &reg, &key, "1.1.0", "99.0.0");
    let index = std::fs::read_to_string(reg.join("acme/money")).unwrap();
    let line = index
        .lines()
        .find(|l| l.contains("\"version\":\"1.1.0\""))
        .expect("the 1.1.0 line");
    let checksum = line
        .split("\"checksum\":\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .expect("its checksum");
    let old_checksum = plain
        .lines()
        .find_map(|l| l.strip_prefix("checksum = \""))
        .and_then(|r| r.strip_suffix('"'))
        .unwrap()
        .to_string();
    write(
        &a.join("bynk.lock"),
        &plain
            .replace("version = \"1.0.0\"", "version = \"1.1.0\"")
            .replace(&old_checksum, checksum),
    );

    let expect_refused = |home: &Path, args: &[&str]| {
        let (code, out) = bynk(&a, home, args);
        assert_eq!(code, 1, "{args:?}: {out}");
        assert!(
            out.contains("error[bynk.package.toolchain_too_old]: `acme/money` 1.1.0 needs bynk 99.0.0 or newer; this is bynk "),
            "{args:?}: {out}"
        );
        // Not loaded: nothing else is reported about the package or its unit.
        assert_eq!(out.matches("error[").count(), 1, "{args:?}: {out}");
    };
    // A cold store fetches the locked tree, then the graph check refuses it.
    let cold = root.join("cold-home");
    expect_refused(&cold, &["check", "--locked"]);
    // Now the tree is in the store: no network, and still refused.
    expect_refused(&cold, &["check", "--locked", "--offline"]);
}
