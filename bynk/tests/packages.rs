//! Path dependencies (packaging slice 2a, #2223), over the real binary.
//!
//! Pinned here:
//!  - a consumer reaches a dependency's commons as `<alias>.<unit>`, and its
//!    suite runs against the dependency's code (`bynk test`);
//!  - a dependency adapter is consumed, its provider wired and its binding
//!    vendored under `out/deps/<org>/<package>/`;
//!  - the diamond: one package reached through two aliases is one package,
//!    with one type;
//!  - each refusal, with its exact message: a non-exported or unknown unit, an
//!    alias shadowing a unit, a name mismatch, a duplicate source, a cycle, a
//!    dependency's path dependency outside the workspace, git and registry
//!    sources (git dependencies and `[dev-dependencies]` are
//!    `packages_git.rs`'s);
//!  - #2255: a reached dependency adapter's npm `requires` reach the build's
//!    `package.json`; every dependency adapter's reach `bynk.lock`'s `[[npm]]`
//!    rows; conflicts and unpinned ranges across packages are refused;
//!  - an unused dependency changes nothing that is emitted.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn bynk() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bynk"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("packages")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

/// Run `bynk <args>` in `cwd`, capturing (code, stdout, stderr).
fn bynk_in(cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let mut cmd = Command::new(bynk());
    cmd.args(args).current_dir(cwd);
    let out = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `bynk check --format short`'s diagnostic lines, whichever stream they're on.
fn short(cwd: &Path) -> (i32, String) {
    let (code, out, err) = bynk_in(cwd, &["check", "--format", "short"]);
    (code, format!("{out}{err}"))
}

/// A workspace at `root` with `packages/money` (`acme-labs/money`, exporting
/// `currency`) and `apps/shop`, whose `bynk.toml` is `shop_manifest`.
fn money_workspace(root: &Path, shop_manifest: &str) -> PathBuf {
    write(
        &root.join("bynk.toml"),
        "[workspace]\nmembers = [\"packages/*\", \"apps/*\"]\n",
    );
    write(
        &root.join("packages/money/bynk.toml"),
        "[package]\nname = \"acme-labs/money\"\nversion = \"1.0.0\"\nexports = [\"currency\", \"tokens\"]\n",
    );
    write(
        &root.join("packages/money/src/currency.bynk"),
        "commons currency\n\nuses rounding\n\nfn double(c: Int) -> Int {\n  half(c) * 4\n}\n",
    );
    write(
        &root.join("packages/money/src/rounding.bynk"),
        "commons rounding\n\nfn half(n: Int) -> Int {\n  n / 2\n}\n",
    );
    write(
        &root.join("packages/money/src/tokens.bynk"),
        "adapter tokens {\n  binding \"./tokens.binding.ts\"\n\n  exports capability { Jwt }\n\n  capability Jwt {\n    fn sign(sub: String, secret: String) -> Effect[String]\n  }\n\n  provides Jwt = JoseJwt\n}\n",
    );
    write(
        &root.join("packages/money/src/tokens.binding.ts"),
        "import type { Jwt } from \"./tokens.js\";\n\nexport class JoseJwt implements Jwt {\n  async sign(sub: string, secret: string): Promise<string> {\n    return `${sub}.${secret}`;\n  }\n}\n",
    );
    let shop = root.join("apps/shop");
    write(&shop.join("bynk.toml"), shop_manifest);
    shop
}

const SHOP: &str = "[project]\nname = \"shop\"\n\n[dependencies]\nmoney = { package = \"acme-labs/money\", path = \"../../packages/money\" }\n";

#[test]
fn a_dependency_commons_is_reached_by_alias_and_runs() {
    let root = scratch("commons");
    let shop = money_workspace(&root, SHOP);
    write(
        &shop.join("src/pricing.bynk"),
        "commons pricing\n\nuses money.currency\n\nfn total(n: Int) -> Int {\n  double(n)\n}\n",
    );
    write(
        &shop.join("tests/pricing_test.bynk"),
        "suite pricing\n\ncase \"doubles through the dependency\" {\n  expect total(3) == 4\n}\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 0, "{out}");
    let (code, out, err) = bynk_in(&shop, &["test"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("doubles through the dependency"), "{out}");
}

#[test]
fn a_dependency_adapter_is_consumed_and_its_binding_vendored() {
    let root = scratch("adapter");
    let shop = money_workspace(&root, SHOP);
    write(
        &shop.join("src/auth/sessions.bynk"),
        "context auth.sessions\n\nconsumes money.tokens\n\nservice login {\n  on call(secret: String) -> Effect[String] by Caller given money.tokens.Jwt {\n    let token <- money.tokens.Jwt.sign(\"u1\", secret)\n    token\n  }\n}\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 0, "{out}");
    let bynk_bin = bynk();
    let out_dir = shop.join("out");
    let status = Command::new(&bynk_bin)
        .args(["compile", ".", "-o"])
        .arg(&out_dir)
        .current_dir(&shop)
        .status()
        .expect("spawn bynk");
    assert!(status.success());
    for f in [
        "deps/acme-labs/money/tokens.ts",
        "deps/acme-labs/money/tokens.binding.ts",
        "auth/sessions.ts",
    ] {
        assert!(out_dir.join(f).exists(), "missing {f}");
    }
    // A dependency's own unit is never emitted when nothing reaches it.
    assert!(!out_dir.join("deps/acme-labs/money/currency.ts").exists());
    let compose = std::fs::read_to_string(out_dir.join("compose.ts")).unwrap();
    assert!(
        compose.contains("from \"./deps/acme-labs/money/tokens.binding.js\""),
        "{compose}"
    );
}

#[test]
fn the_diamond_is_one_package() {
    let root = scratch("diamond");
    let shop = money_workspace(
        &root,
        "[project]\nname = \"shop\"\n\n[dependencies]\nmoney = { package = \"acme-labs/money\", path = \"../../packages/money\" }\nledger = { package = \"acme/ledger\", path = \"../../packages/ledger\" }\n",
    );
    write(
        &root.join("packages/ledger/bynk.toml"),
        "[package]\nname = \"acme/ledger\"\n\n[dependencies]\nm = { package = \"acme-labs/money\", path = \"../money\" }\n",
    );
    write(
        &root.join("packages/ledger/src/entries.bynk"),
        "commons entries\n\nuses m.currency\n\nfn post(n: Int) -> Int {\n  double(n) + 1\n}\n",
    );
    write(
        &shop.join("src/books.bynk"),
        "commons books\n\nuses money.currency\nuses ledger.entries\n\nfn both(n: Int) -> Int {\n  double(post(n))\n}\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn reaching_past_exports_is_refused() {
    let root = scratch("exports");
    let shop = money_workspace(&root, SHOP);
    write(
        &shop.join("src/pricing.bynk"),
        "commons pricing\n\nuses money.rounding\nuses money.nope\n\nfn total(n: Int) -> Int {\n  n\n}\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 1);
    assert!(out.contains(
        "src/pricing.bynk:3:6: error[bynk.package.unit_not_exported]: `rounding` isn't exported by dependency `acme-labs/money`"
    ), "{out}");
    assert!(out.contains(
        "src/pricing.bynk:4:6: error[bynk.package.unknown_unit]: `money.nope` names no commons or adapter in dependency `acme-labs/money` (alias `money`)"
    ), "{out}");
    // Each clause is reported once, not again as an unknown commons.
    assert!(!out.contains("bynk.uses.unknown_commons"), "{out}");
}

#[test]
fn graph_problems_are_refused_with_their_slice() {
    let root = scratch("graph");
    let shop = money_workspace(
        &root,
        &format!(
            "{SHOP}pricing = {{ package = \"acme-labs/money\", path = \"../../packages/money\" }}\nwrong = {{ package = \"acme/money\", path = \"../../packages/money\" }}\nmissing = {{ package = \"acme/z\", path = \"../nowhere\" }}\n"
        ),
    );
    write(
        &shop.join("src/pricing.bynk"),
        "commons pricing\n\nfn total(n: Int) -> Int {\n  n\n}\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 1);
    for line in [
        "error[bynk.package.name_mismatch]: this project's dependency `wrong` declares `package = \"acme/money\"`, but `../../packages/money` is the package `acme-labs/money`",
        "error[bynk.package.dependency_not_found]: this project's dependency `missing` points at `../nowhere`, which has no readable `bynk.toml`",
        "error[bynk.package.alias_shadows_unit]: the dependency alias `pricing` is also the first segment of one of this project's own units, so `pricing.…` would be ambiguous",
    ] {
        assert!(out.contains(line), "missing {line}\n{out}");
    }
}

#[test]
fn duplicate_sources_and_cycles_are_refused() {
    let root = scratch("cycle");
    let shop = money_workspace(
        &root,
        "[project]\nname = \"shop\"\n\n[dependencies]\nmoney = { package = \"acme-labs/money\", path = \"../../packages/money\" }\ncopy = { package = \"acme-labs/money\", path = \"../../packages/money-copy\" }\na = { package = \"acme/a\", path = \"../../packages/a\" }\n",
    );
    write(
        &root.join("packages/money-copy/bynk.toml"),
        "[package]\nname = \"acme-labs/money\"\n",
    );
    write(
        &root.join("packages/money-copy/src/currency.bynk"),
        "commons currency\n",
    );
    write(
        &root.join("packages/a/bynk.toml"),
        "[package]\nname = \"acme/a\"\n\n[dependencies]\nb = { package = \"acme/b\", path = \"../b\" }\n",
    );
    write(&root.join("packages/a/src/x.bynk"), "commons x\n");
    write(
        &root.join("packages/b/bynk.toml"),
        "[package]\nname = \"acme/b\"\n\n[dependencies]\na = { package = \"acme/a\", path = \"../a\" }\n",
    );
    write(&root.join("packages/b/src/y.bynk"), "commons y\n");
    write(&shop.join("src/books.bynk"), "commons books\n");
    let (code, out) = short(&shop);
    assert_eq!(code, 1);
    assert!(out.contains("error[bynk.package.duplicate_source]: the package `acme-labs/money` is reached from two directories"), "{out}");
    assert!(out.contains("error[bynk.package.dependency_cycle]: the package graph has a cycle: `acme/a` → `acme/b` → `acme/a`"), "{out}");
}

#[test]
fn a_dependency_path_outside_the_workspace_is_refused() {
    let root = scratch("confine");
    let shop = money_workspace(
        &root,
        "[project]\nname = \"shop\"\n\n[dependencies]\nleaky = { package = \"acme/leaky\", path = \"../../packages/leaky\" }\n",
    );
    write(
        &root.join("packages/leaky/bynk.toml"),
        "[package]\nname = \"acme/leaky\"\n\n[dependencies]\nout = { package = \"acme/outside\", path = \"../../../outside\" }\n",
    );
    write(&root.join("packages/leaky/src/l.bynk"), "commons l\n");
    write(&shop.join("src/books.bynk"), "commons books\n");
    let (code, out) = short(&shop);
    assert_eq!(code, 1);
    assert!(out.contains(
        "error[bynk.dependency.path_outside_root]: dependency `acme/leaky` declares the path dependency `out` (`../../../outside`), which is outside the workspace"
    ), "{out}");
}

/// `tokens` requiring `jose` at `range`.
fn tokens_requiring(root: &Path, range: &str) {
    write(
        &root.join("packages/money/src/tokens.bynk"),
        &format!(
            "adapter tokens {{\n  binding \"./tokens.binding.ts\" requires {{ \"jose\": \"{range}\" }}\n\n  exports capability {{ Jwt }}\n\n  capability Jwt {{\n    fn sign(sub: String, secret: String) -> Effect[String]\n  }}\n\n  provides Jwt = JoseJwt\n}}\n"
        ),
    );
}

const SESSIONS: &str = "context auth.sessions\n\nconsumes money.tokens\n\nservice login {\n  on call(secret: String) -> Effect[String] by Caller given money.tokens.Jwt {\n    let token <- money.tokens.Jwt.sign(\"u1\", secret)\n    token\n  }\n}\n";

/// `bynk compile .` of `dir` into `out`; the emitted `package.json`.
fn compiled_package_json(dir: &Path, out: &Path) -> Option<String> {
    let bynk_bin = bynk();
    let status = Command::new(&bynk_bin)
        .args(["compile", ".", "-o"])
        .arg(out)
        .current_dir(dir)
        .stdout(Stdio::null())
        .status()
        .expect("spawn bynk");
    assert!(status.success());
    Some(std::fs::read_to_string(out.join("package.json")).unwrap())
}

#[test]
fn a_dependency_adapters_npm_requires_reach_the_build_and_the_lock() {
    let root = scratch("npm");
    let shop = money_workspace(&root, SHOP);
    tokens_requiring(&root, "^5.2.0");
    write(&shop.join("src/auth/sessions.bynk"), SESSIONS);
    let (code, out) = short(&shop);
    assert_eq!(code, 0, "{out}");
    // The lock records what the dependency may bring in, and who requires it.
    let lock = std::fs::read_to_string(root.join("bynk.lock")).unwrap();
    assert!(
        lock.contains("[[npm]]\npackage = \"jose\"\nrange = \"^5.2.0\"\nrequired-by = [\"acme-labs/money:tokens\"]\n"),
        "{lock}"
    );
    // #2296: a path package is the author's own, so its row needs no
    // approval and none is written — a lock from before approvals existed
    // still satisfies `--locked`.
    assert!(!lock.contains("approved"), "{lock}");
    let (code, out, err) = bynk_in(&shop, &["check", "--locked"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(root.join("bynk.lock")).unwrap(),
        lock,
        "the lock is untouched"
    );
    if let Some(pkg) = compiled_package_json(&shop, &root.join("out")) {
        assert!(pkg.contains("\"jose\": \"^5.2.0\""), "{pkg}");
    }
}

#[test]
fn an_unreached_dependency_adapter_installs_nothing_but_is_still_locked() {
    let root = scratch("npm-unreached");
    let shop = money_workspace(&root, SHOP);
    tokens_requiring(&root, "^5.2.0");
    write(
        &shop.join("src/pricing.bynk"),
        "commons pricing\n\nuses money.currency\n\nfn total(n: Int) -> Int {\n  double(n)\n}\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 0, "{out}");
    let lock = std::fs::read_to_string(root.join("bynk.lock")).unwrap();
    assert!(lock.contains("package = \"jose\""), "{lock}");
    if let Some(pkg) = compiled_package_json(&shop, &root.join("out")) {
        assert!(!pkg.contains("jose"), "{pkg}");
    }
}

#[test]
fn conflicting_and_unpinned_ranges_across_packages_are_refused() {
    let root = scratch("npm-conflict");
    let shop = money_workspace(&root, SHOP);
    tokens_requiring(&root, "^5.2.0");
    write(&shop.join("src/auth/sessions.bynk"), SESSIONS);
    write(
        &shop.join("src/sign.bynk"),
        "adapter sign {\n  binding \"./sign.binding.ts\" requires { \"jose\": \"^4.0.0\" }\n\n  exports capability { Signer }\n\n  capability Signer {\n    fn go() -> Effect[String]\n  }\n\n  provides Signer = JoseSigner\n}\n",
    );
    write(
        &shop.join("src/sign.binding.ts"),
        "export class JoseSigner {\n  async go(): Promise<string> {\n    return \"\";\n  }\n}\n",
    );
    write(
        &shop.join("src/use_sign.bynk"),
        "context use_sign\n\nconsumes sign\n\nservice s {\n  on call() -> Effect[String] by Caller given sign.Signer {\n    let x <- sign.Signer.go()\n    x\n  }\n}\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("error[bynk.requires.conflicting_range]"),
        "{out}"
    );
    assert!(out.contains("acme-labs/money:tokens"), "{out}");

    std::fs::remove_file(shop.join("src/use_sign.bynk")).unwrap();
    std::fs::remove_file(shop.join("src/sign.bynk")).unwrap();
    tokens_requiring(&root, "latest");
    let (code, out) = short(&shop);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("error[bynk.requires.unpinned_dependency]"),
        "{out}"
    );
}

/// ADR 0799 C: a project that uses a built-in binding backed by an npm package
/// (here inbound email, `postal-mime`) gets that package in `bynk.lock` as a
/// first-party row: pinned exactly, required by `bynk-std`, never approved and
/// never awaiting approval. A project that does not, gets none.
#[test]
fn a_first_party_npm_package_is_a_lock_row_that_needs_no_approval() {
    let root = scratch("npm-first-party");
    let manifest = format!("{SHOP}\n[unstable]\nallow = [\"bynk.email\"]\n");
    let shop = money_workspace(&root, &manifest);
    let (code, out) = short(&shop);
    assert_eq!(code, 0, "{out}");
    assert!(
        !std::fs::read_to_string(root.join("bynk.lock"))
            .unwrap()
            .contains("[[npm]]")
    );
    // Words in a comment or a string reach nothing: no email service, no row.
    write(
        &shop.join("src/shop/notes.bynk"),
        "// a `from email(\"x@y.example\")` service would need postal-mime\ncontext shop.notes\n\nconst WORDS: String = \"from email(\\\"a@b.example\\\")\"\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 0, "{out}");
    assert!(
        !std::fs::read_to_string(root.join("bynk.lock"))
            .unwrap()
            .contains("postal-mime")
    );
    write(
        &shop.join("src/shop/mail.bynk"),
        "context shop.mail\n\nconsumes bynk.cloudflare { InboundEmail, EmailVerdict }\n\nservice support from email(\"help@shop.example\") {\n  on message(mail: InboundEmail) -> Effect[EmailVerdict] by Sender {\n    Accept\n  }\n}\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 0, "{out}");
    let lock = std::fs::read_to_string(root.join("bynk.lock")).unwrap();
    assert!(
        lock.contains("[[npm]]\npackage = \"postal-mime\"\nrange = \"4.2.1\"\nrequired-by = [\"bynk-std\"]\nfirst-party = true\n"),
        "{lock}"
    );
    assert!(!lock.contains("approved"), "{lock}");
    let (code, out, err) = bynk_in(&shop, &["approve", "--list"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(format!("{out}{err}").contains("built-in"), "{out}{err}");
}

#[test]
fn a_dependency_adding_an_npm_requirement_changes_the_lock() {
    let root = scratch("npm-locked");
    let shop = money_workspace(&root, SHOP);
    write(&shop.join("src/auth/sessions.bynk"), SESSIONS);
    let (code, out) = short(&shop);
    assert_eq!(code, 0, "{out}");
    assert!(
        !std::fs::read_to_string(root.join("bynk.lock"))
            .unwrap()
            .contains("[[npm]]")
    );
    // The dependency starts requiring an npm package: `--locked` refuses.
    tokens_requiring(&root, "^5.2.0");
    let (code, out, err) = bynk_in(&shop, &["check", "--locked"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        format!("{out}{err}").contains("bynk.package.lock_out_of_date"),
        "{out}{err}"
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 0, "{out}");
    assert!(
        std::fs::read_to_string(root.join("bynk.lock"))
            .unwrap()
            .contains("[[npm]]")
    );
}

#[test]
fn an_unused_dependency_changes_nothing_emitted() {
    let bynk_bin = bynk();
    let root = scratch("unused");
    let shop = money_workspace(&root, SHOP);
    write(
        &shop.join("src/books.bynk"),
        "commons books\n\nfn twice(n: Int) -> Int {\n  n + n\n}\n",
    );
    let compile = |dir: &Path, out: &Path| {
        let status = Command::new(&bynk_bin)
            .args(["compile", ".", "-o"])
            .arg(out)
            .current_dir(dir)
            .stdout(Stdio::null())
            .status()
            .expect("spawn bynk");
        assert!(status.success());
    };
    let with = root.join("out-with");
    compile(&shop, &with);
    write(&shop.join("bynk.toml"), "[project]\nname = \"shop\"\n");
    let without = root.join("out-without");
    compile(&shop, &without);
    let files = |dir: &Path| {
        let mut v: Vec<(PathBuf, Vec<u8>)> = walk(dir)
            .into_iter()
            .map(|p| {
                (
                    p.strip_prefix(dir).unwrap().to_path_buf(),
                    std::fs::read(&p).unwrap(),
                )
            })
            .collect();
        v.sort();
        v
    };
    assert!(
        files(&with) == files(&without),
        "an unused dependency changed the output"
    );
}

/// #5616: an invalid manifest is not one with no dependencies. No command touches `bynk.lock` while
/// the project's manifest or a path dependency's can't be read, and the commands that exist to change
/// the lock fail with the reason.
#[test]
fn an_invalid_manifest_leaves_the_lock_alone_and_fails_fetch() {
    let root = scratch("invalid-manifest");
    let shop = money_workspace(&root, SHOP);
    write(
        &shop.join("src/books.bynk"),
        "commons books\n\nfn one() -> Int {\n  1\n}\n",
    );
    let (code, _, err) = bynk_in(&shop, &["fetch"]);
    assert_eq!(code, 0, "{err}");
    let lock = root.join("bynk.lock");
    let locked = std::fs::read_to_string(&lock).unwrap();
    assert!(locked.contains("acme-labs/money"), "{locked}");

    let money = root.join("packages/money/bynk.toml");
    let money_manifest = std::fs::read_to_string(&money).unwrap();
    let bad_version = "bad = { package = \"acme/bad\", version = \"not a version\" }\n";
    let elsewhere = SHOP.replace("packages/money", "packages/nowhere");
    // The shop's manifest, the money package's, and what the reason names.
    for (own, dependency, reason) in [
        (
            format!("{SHOP}{bad_version}"),
            money_manifest.clone(),
            "`bad`",
        ),
        (
            format!("{SHOP}[oops\n"),
            money_manifest.clone(),
            "not valid TOML",
        ),
        (elsewhere, money_manifest.clone(), "no readable `bynk.toml`"),
        (
            SHOP.to_string(),
            format!("{money_manifest}\n[dependencies]\n{bad_version}"),
            "`bad`",
        ),
    ] {
        write(&shop.join("bynk.toml"), &own);
        write(&money, &dependency);
        for args in [
            &["fetch"][..],
            &["fetch", "--locked"],
            &["fetch", "--format", "json"],
            &["update"],
            &["check"],
        ] {
            let (code, out, err) = bynk_in(&shop, args);
            assert_ne!(code, 0, "{args:?} with {reason}: {out}{err}");
            assert_eq!(out, "", "{args:?} with {reason}");
            assert!(err.contains(reason), "{args:?} names {reason}: {err}");
            assert_eq!(
                std::fs::read_to_string(&lock).unwrap(),
                locked,
                "{args:?} with {reason} left the lock alone"
            );
        }
    }
    // `deps` lists what the manifest says, so it can't answer from an invalid table.
    write(&shop.join("bynk.toml"), &format!("{SHOP}{bad_version}"));
    let (code, out, err) = bynk_in(&shop, &["deps"]);
    assert_eq!((code, out.as_str()), (1, ""), "{err}");
    assert!(err.contains("`bad`"), "{err}");
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[test]
fn a_dependency_asset_is_still_refused() {
    let root = scratch("asset");
    let shop = money_workspace(&root, SHOP);
    write(
        &root.join("packages/money/src/currency.bynk"),
        "commons currency\n\nasset logo = \"assets/logo.svg\"\n\nfn double(c: Int) -> Int {\n  c * 2\n}\n",
    );
    write(
        &shop.join("src/pricing.bynk"),
        "commons pricing\n\nuses money.currency\n\nfn total(n: Int) -> Int {\n  double(n)\n}\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("error[bynk.package.unsupported_in_dependency]: dependency `acme-labs/money` declares an `asset`"),
        "{out}"
    );
}

#[test]
fn a_dependency_embed_is_refused() {
    let root = scratch("embed");
    let shop = money_workspace(&root, SHOP);
    write(
        &root.join("packages/money/src/currency.bynk"),
        "commons currency\n\nembed logo = \"embeds/logo.svg\"\n\nfn double(c: Int) -> Int {\n  c * 2\n}\n",
    );
    write(
        &shop.join("src/pricing.bynk"),
        "commons pricing\n\nuses money.currency\n\nfn total(n: Int) -> Int {\n  double(n)\n}\n",
    );
    let (code, out) = short(&shop);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("error[bynk.package.unsupported_in_dependency]: dependency `acme-labs/money` declares an `embed`"),
        "{out}"
    );
}

/// #5632: `apps/site` depends on `acme/page`, whose `page` unit is `source` and
/// whose own manifest allows typed HTML and R2.
fn gated_workspace(root: &Path, source: &str, unstable: &str) -> PathBuf {
    write(
        &root.join("bynk.toml"),
        "[workspace]\nmembers = [\"packages/*\", \"apps/*\"]\n",
    );
    write(
        &root.join("packages/page/bynk.toml"),
        "[package]\nname = \"acme/page\"\nversion = \"1.0.0\"\n\n[unstable]\nallow = [\"bynk.html.typed\", \"bynk.cloudflare.R2\"]\n",
    );
    write(&root.join("packages/page/src/page.bynk"), source);
    let site = root.join("apps/site");
    write(
        &site.join("bynk.toml"),
        &format!(
            "[project]\nname = \"site\"\n\n[dependencies]\npage = {{ package = \"acme/page\", path = \"../../packages/page\" }}\n{unstable}"
        ),
    );
    write(
        &site.join("src/home.bynk"),
        "commons home\n\nuses page.page\n\nfn total(n: Int) -> Int {\n  n\n}\n",
    );
    site
}

/// `n` functions that each use typed HTML once.
fn html_uses(n: usize) -> String {
    (0..n).fold(
        "commons page\n\nuses bynk.html\n".to_string(),
        |source, i| {
            format!(
                "{source}\nfn f{i}(name: String) -> Html {{\n  html\"\"\"\n  <p>\\(name)</p>\n  \"\"\"\n}}\n"
            )
        },
    )
}

#[test]
fn a_packages_gate_is_one_error_at_the_projects_own_entry() {
    let root = scratch("gate");
    let site = gated_workspace(&root, &html_uses(5), "");
    let (code, out) = short(&site);
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        out.matches("bynk.stability.experimental").count(),
        1,
        "{out}"
    );
    assert!(
        out.contains("bynk.toml:5:1: error[bynk.stability.experimental]: the package `acme/page` uses `bynk.html.typed`"),
        "{out}"
    );

    let (_, out, err) = bynk_in(&site, &["check"]);
    let text = format!("{out}{err}");
    assert_eq!(text.matches("is used here").count(), 3, "{text}");
    assert!(text.contains("uses it in 2 more places"), "{text}");
    assert!(
        text.contains(
            "add \"bynk.html.typed\" to `[unstable] allow` in this project's `bynk.toml`"
        ),
        "{text}"
    );

    // The package's own opt-in does not count; the project's does.
    let root = scratch("gate-allowed");
    let site = gated_workspace(
        &root,
        &html_uses(1),
        "\n[unstable]\nallow = [\"bynk.html.typed\"]\n",
    );
    let (code, out) = short(&site);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_gate_needed_through_another_package_names_the_route() {
    let root = scratch("gate-route");
    let site = gated_workspace(&root, &html_uses(1), "");
    write(
        &root.join("packages/kit/bynk.toml"),
        "[package]\nname = \"acme/kit\"\nversion = \"1.0.0\"\n\n[dependencies]\npage = { package = \"acme/page\", path = \"../page\" }\n\n[unstable]\nallow = [\"bynk.html.typed\"]\n",
    );
    write(
        &root.join("packages/kit/src/kit.bynk"),
        "commons kit\n\nuses page.page\n\nfn same(n: Int) -> Int {\n  n\n}\n",
    );
    write(
        &site.join("bynk.toml"),
        "[project]\nname = \"site\"\n\n[dependencies.kit]\npackage = \"acme/kit\"\npath = \"../../packages/kit\"\n",
    );
    write(
        &site.join("src/home.bynk"),
        "commons home\n\nuses kit.kit\n\nfn total(n: Int) -> Int {\n  same(n)\n}\n",
    );
    let (code, out, err) = bynk_in(&site, &["check"]);
    let text = format!("{out}{err}");
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("the package `acme/page` uses"), "{text}");
    assert!(text.contains("bynk.toml:4:15"), "{text}");
    assert!(text.contains("`acme/kit` depends on `acme/page`"), "{text}");
}

#[test]
fn a_package_with_two_gates_is_two_errors_and_the_projects_own_use_is_unchanged() {
    let root = scratch("gate-two");
    let source = html_uses(1).replace(
        "uses bynk.html\n",
        "uses bynk.html\nconsumes bynk.cloudflare { R2Object }\n",
    );
    let site = gated_workspace(&root, &source, "");
    write(
        &site.join("src/own.bynk"),
        &html_uses(1).replace("commons page", "commons own"),
    );
    let (code, out) = short(&site);
    assert_eq!(code, 1, "{out}");
    let at_entry = |gate: &str| format!("the package `acme/page` uses `{gate}`");
    assert_eq!(
        out.matches(&at_entry("bynk.html.typed")).count(),
        1,
        "{out}"
    );
    assert_eq!(
        out.matches(&at_entry("bynk.cloudflare.R2")).count(),
        1,
        "{out}"
    );
    assert!(
        out.contains("own.bynk:5:") && out.contains("`bynk.html.Html` is experimental"),
        "{out}"
    );
}
