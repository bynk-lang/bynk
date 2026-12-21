//! `bynk client` (#3508, BC1): the typed TypeScript client for a project's `from
//! http` services.
//!
//! Goldens pin the generated module for the `shapes` project `bynk openapi`
//! pins (`BYNK_BLESS=1 cargo test -p bynk` re-blesses them) and for `rich`, which
//! adds what a front end meets: `Option` as `T | null`, an opaque id, a generic
//! page, a typed `query` with defaults and a `@name`, `Decimal` and `Instant`.
//! Beside them: the command's surface (`--out`, `--service`, the refusals), a
//! route this version leaves out is named, and the output is byte-identical
//! between runs. Whether the module type-checks and what it does against a real
//! Worker is `bynk-tests`' `system::http_client`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn bynk() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bynk"))
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    manifest_dir().join("tests/fixtures/http_client").join(name)
}

fn shapes() -> PathBuf {
    manifest_dir().join("tests/fixtures/openapi/shapes")
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("http-client-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `bynk client <args>` to (success, stdout, stderr).
fn client(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(bynk())
        .arg("client")
        .args(args)
        .output()
        .expect("run bynk");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn module(path: &Path, extra: &[&str]) -> String {
    let mut args = vec![path.to_str().unwrap()];
    args.extend_from_slice(extra);
    let (ok, stdout, stderr) = client(&args);
    assert!(ok, "bynk client failed: {stderr}");
    versionless(&stdout)
}

/// The header names the compiler's version, which a golden must not pin: it would go
/// stale at every release. Only the version is replaced, so the rest of the header (the
/// reference URL) and the file's line endings stay under the byte-for-byte check, and a
/// header that did not carry the real version would fail to match here.
fn versionless(text: &str) -> String {
    let header = format!("// bynk {}. ", env!("CARGO_PKG_VERSION"));
    assert!(
        text.contains(&header),
        "the header names the compiler's version: {:?}",
        text.lines().nth(1)
    );
    text.replacen(&header, "// bynk <version>. ", 1)
}

fn golden(name: &str, actual: &str) {
    let path = manifest_dir().join("tests/golden").join(name);
    if std::env::var_os("BYNK_BLESS").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!("missing golden {name}; regenerate with BYNK_BLESS=1 cargo test -p bynk")
    });
    assert_eq!(
        expected, actual,
        "golden {name} drifted; re-bless with BYNK_BLESS=1 cargo test -p bynk"
    );
}

#[test]
fn the_shapes_project_client_is_pinned() {
    golden("http_client_shapes.ts", &module(&shapes(), &[]));
}

#[test]
fn the_rich_project_client_is_pinned() {
    golden("http_client_rich.ts", &module(&fixture("rich"), &[]));
}

#[test]
fn the_forms_project_client_is_pinned() {
    golden("http_client_forms.ts", &module(&fixture("forms"), &[]));
}

#[test]
fn the_raw_project_client_is_pinned() {
    golden("http_client_raw.ts", &module(&fixture("raw"), &[]));
}

#[test]
fn the_websocket_project_client_is_pinned() {
    // #3906: a `connect` for each of a Bearer, a SignedCookie and an anonymous service, beside an HTTP route.
    golden("http_client_ws.ts", &module(&fixture("ws"), &[]));
}

#[test]
fn a_websocket_service_is_a_service_of_the_client() {
    let all = module(&fixture("ws"), &[]);
    assert!(
        all.contains("connect: (room: RoomId, credentials: GatewayCredentials"),
        "{all}"
    );
    assert!(
        all.contains("connect: (name: string, connect?: WsConnectOptions<undefined>)"),
        "{all}"
    );
    assert!(
        all.contains("connect: (stream: StreamId, connect?"),
        "{all}"
    );
    // `--service` names one by its name, as for HTTP, and leaves the others out.
    let one = module(&fixture("ws"), &["--service", "gateway"]);
    assert!(one.contains("gateway: {"), "{one}");
    assert!(
        !one.contains("lounge: {") && !one.contains("pipe: {"),
        "{one}"
    );
    assert!(!one.contains("getHealth"), "{one}");
}

#[test]
fn the_output_is_byte_identical_between_runs() {
    let a = module(&fixture("rich"), &[]);
    let b = module(&fixture("rich"), &[]);
    assert_eq!(a, b);
}

#[test]
fn out_writes_the_module_and_stdout_stays_empty() {
    let dir = scratch("out");
    let file = dir.join("api.ts");
    let (ok, stdout, stderr) = client(&[
        fixture("one").to_str().unwrap(),
        "--out",
        file.to_str().unwrap(),
    ]);
    assert!(ok, "{stderr}");
    assert!(stdout.is_empty());
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("// @generated by `bynk client`"));
    assert!(text.contains("export function createClient("));
    assert!(text.contains("getHelloByName"), "{text}");
}

#[test]
fn a_service_narrows_the_client() {
    let all = module(&fixture("rich"), &[]);
    let one = module(&fixture("rich"), &["--service", "api"]);
    assert_eq!(all, one, "the only service is `api`");
    let by_unit = module(&fixture("rich"), &["--service", "rich.api"]);
    assert_eq!(all, by_unit);
}

#[test]
fn an_unknown_service_is_refused_naming_the_known_ones() {
    let (ok, _, stderr) = client(&[fixture("rich").to_str().unwrap(), "--service", "nope"]);
    assert!(!ok);
    assert!(
        stderr.contains("no `from http` service `nope`") && stderr.contains("api"),
        "{stderr}"
    );
}

#[test]
fn a_project_that_does_not_check_is_refused() {
    let dir = scratch("broken");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"broken\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/broken.bynk"),
        "context broken\n\ntype = oops\n",
    )
    .unwrap();
    let (ok, stdout, stderr) = client(&[dir.to_str().unwrap()]);
    assert!(!ok);
    assert!(stdout.is_empty());
    assert!(stderr.contains("the project has errors"), "{stderr}");
}

#[test]
fn a_route_this_version_cannot_represent_is_named_and_left_out() {
    let (ok, stdout, stderr) = client(&[fixture("skipped").to_str().unwrap()]);
    assert!(ok, "{stderr}");
    // `@form` (BC3) and `@raw` (BC4) bodies are generated, so neither is left out.
    assert!(
        !stderr.contains("/note") && !stderr.contains("/blob"),
        "{stderr}"
    );
    assert!(stdout.contains("postNote") && stdout.contains("postBlob"));
    assert!(stderr.contains("skipped `GET /raw` of `api`: a raw `query: RequestQuery`"));
    assert!(stdout.contains("getPing") && !stdout.contains("getRaw"));
}

#[test]
fn a_project_with_no_http_service_is_refused() {
    let dir = scratch("none");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"none\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/none.bynk"),
        "context none\n\ntype Id = String\n",
    )
    .unwrap();
    let (ok, _, stderr) = client(&[dir.to_str().unwrap()]);
    assert!(!ok);
    assert!(stderr.contains("no `from http` service"), "{stderr}");
}

#[test]
fn a_refinement_violation_message_names_the_declared_type() {
    let text = module(&shapes(), &[]);
    assert!(
        !text.contains("field: \"__Wire_"),
        "a violation names the declared type, not its wire alias"
    );
    assert!(text.contains("field: \"Sku\""));
}

/// A copy of the `one` project in a scratch directory, with `extra` appended to
/// its manifest.
fn project_with(name: &str, extra: &str) -> PathBuf {
    let dir = scratch(name);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let manifest = std::fs::read_to_string(fixture("one").join("bynk.toml")).unwrap();
    std::fs::write(dir.join("bynk.toml"), format!("{manifest}{extra}")).unwrap();
    std::fs::copy(
        fixture("one").join("src/one.bynk"),
        dir.join("src/one.bynk"),
    )
    .unwrap();
    dir
}

#[test]
fn a_directory_layout_writes_four_files_that_import_each_other() {
    let dir = scratch("dir").join("api");
    let (ok, stdout, stderr) = client(&[
        fixture("rich").to_str().unwrap(),
        "--layout",
        "dir",
        "--out",
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{stderr}");
    assert!(stdout.is_empty());
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["codecs.ts", "index.ts", "runtime.ts", "types.ts"]);
    let read = |n: &str| versionless(&std::fs::read_to_string(dir.join(n)).unwrap());
    // Each file imports what it uses from the others, types marked as types, and
    // the index re-exports the public surface.
    let index = read("index.ts");
    assert!(index.contains("from \"./runtime.js\";") && index.contains("from \"./codecs.js\";"));
    assert!(index.contains("export * from \"./types.js\";"));
    assert!(index.contains("export function createClient("));
    assert!(read("runtime.ts").contains("export async function __call("));
    assert!(read("types.ts").contains("export interface Order {"));
    assert!(read("codecs.ts").contains("export function __deserialise_Order("));
    assert!(!read("runtime.ts").contains("import "));
    golden("http_client_rich_dir_index.ts", &index);
    golden("http_client_rich_dir_types.ts", &read("types.ts"));
}

#[test]
fn a_directory_layout_without_a_directory_is_refused() {
    let (ok, _, stderr) = client(&[fixture("one").to_str().unwrap(), "--layout", "dir"]);
    assert!(!ok);
    assert!(
        stderr.contains("`--layout dir` writes several files"),
        "{stderr}"
    );
    let dir = scratch("dir-onto-file");
    let file = dir.join("api.ts");
    std::fs::write(&file, "").unwrap();
    let (ok, _, stderr) = client(&[
        fixture("one").to_str().unwrap(),
        "--layout",
        "dir",
        "--out",
        file.to_str().unwrap(),
    ]);
    assert!(!ok);
    assert!(stderr.contains("is a file"), "{stderr}");
}

#[test]
fn check_passes_on_a_current_client_and_fails_on_a_stale_or_missing_one() {
    let dir = scratch("check");
    let file = dir.join("api.ts");
    let path = file.to_str().unwrap();
    let project = fixture("one");
    let project = project.to_str().unwrap();

    // Missing: stale, and nothing is written.
    let (ok, _, stderr) = client(&[project, "--out", path, "--check"]);
    assert!(!ok);
    assert!(
        stderr.contains("client is stale: run `bynk client --out"),
        "{stderr}"
    );
    assert!(stderr.contains("missing"), "{stderr}");
    assert!(!file.exists(), "`--check` writes nothing");

    // Current: passes, whatever the compiler version in the header says and
    // whatever the line endings are.
    let (ok, _, stderr) = client(&[project, "--out", path]);
    assert!(ok, "{stderr}");
    let (ok, _, stderr) = client(&[project, "--out", path, "--check"]);
    assert!(ok, "{stderr}");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replacen("// bynk ", "// bynk 9.9.9 ", 1)
            .replace('\n', "\r\n"),
    )
    .unwrap();
    let (ok, _, stderr) = client(&[project, "--out", path, "--check"]);
    assert!(ok, "a version or line-ending change is not drift: {stderr}");

    // Stale: names the file and the first differing line.
    std::fs::write(&file, text.replace("createClient", "makeClient")).unwrap();
    let (ok, _, stderr) = client(&[project, "--out", path, "--check"]);
    assert!(!ok);
    assert!(stderr.contains("client is stale"), "{stderr}");
    assert!(stderr.contains("differs at line"), "{stderr}");
    assert!(
        stderr.contains("+ expected:") && stderr.contains("- found:"),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        text.replace("createClient", "makeClient")
    );
}

#[test]
fn check_without_a_written_client_to_compare_is_refused() {
    let (ok, _, stderr) = client(&[fixture("one").to_str().unwrap(), "--check"]);
    assert!(!ok);
    assert!(
        stderr.contains("`--check` compares with a written client"),
        "{stderr}"
    );
}

#[test]
fn check_covers_each_file_of_a_directory_layout() {
    let dir = scratch("check-dir").join("api");
    let project = fixture("one");
    let args = |extra: &[&'static str]| {
        let mut a = vec![
            project.to_str().unwrap().to_string(),
            "--layout".to_string(),
            "dir".to_string(),
            "--out".to_string(),
            dir.to_str().unwrap().to_string(),
        ];
        a.extend(extra.iter().map(|s| s.to_string()));
        a
    };
    let run = |extra: &[&'static str]| {
        let a = args(extra);
        client(&a.iter().map(String::as_str).collect::<Vec<_>>())
    };
    assert!(run(&[]).0);
    assert!(run(&["--check"]).0);
    std::fs::write(dir.join("codecs.ts"), "").unwrap();
    std::fs::remove_file(dir.join("runtime.ts")).unwrap();
    let (ok, _, stderr) = run(&["--check"]);
    assert!(!ok);
    assert!(stderr.contains("--layout dir --out"), "{stderr}");
    assert!(
        stderr.contains("codecs.ts differs") && stderr.contains("runtime.ts: missing"),
        "{stderr}"
    );
}

#[test]
fn the_manifest_supplies_what_the_flags_leave_out() {
    let project = project_with(
        "manifest",
        "\n[build.client]\nout = \"web/src/lib/api.ts\"\n",
    );
    let (ok, stdout, stderr) = client(&[project.to_str().unwrap()]);
    assert!(ok, "{stderr}");
    assert!(stdout.is_empty(), "the manifest's `out` replaces stdout");
    let written = project.join("web/src/lib/api.ts");
    assert!(written.is_file());
    // `--check` needs no arguments: CI runs it as it stands.
    let (ok, _, stderr) = client(&[project.to_str().unwrap(), "--check"]);
    assert!(ok, "{stderr}");
    std::fs::write(&written, "// stale\n").unwrap();
    let (ok, _, stderr) = client(&[project.to_str().unwrap(), "--check"]);
    assert!(!ok && stderr.contains("client is stale"), "{stderr}");
}

#[test]
fn the_manifest_may_ask_for_a_directory_outside_the_project() {
    let project = project_with(
        "manifest-dir",
        "\n[build.client]\nout = \"../web/lib/api\"\nlayout = \"dir\"\nservice = [\"api\"]\n",
    );
    let (ok, _, stderr) = client(&[project.to_str().unwrap()]);
    assert!(ok, "{stderr}");
    assert!(project.join("../web/lib/api/index.ts").is_file());
    assert!(project.join("../web/lib/api/runtime.ts").is_file());
}

#[test]
fn a_malformed_client_table_is_refused_naming_the_key() {
    for (table, expected) in [
        ("out = \"api.ts\"\nlayout = \"folder\"", "client.layout"),
        ("layout = \"dir\"", "client.out"),
        ("out = \"/abs/api.ts\"", "client.out"),
        ("out = \"api.ts\"\nservice = \"api\"", "client.service"),
        ("out = \"api.ts\"\nfolder = \"x\"", "folder"),
    ] {
        let project = project_with("manifest-bad", &format!("\n[build.client]\n{table}\n"));
        let (ok, _, stderr) = client(&[project.to_str().unwrap()]);
        assert!(!ok, "{table}");
        assert!(stderr.contains(expected), "{table}: {stderr}");
    }
}

#[test]
fn build_writes_the_client_the_manifest_asks_for_and_otherwise_nothing() {
    let with = project_with("build-with", "\n[build.client]\nout = \"web/api.ts\"\n");
    let out = Command::new(bynk())
        .args(["build", "--target", "workers"])
        .arg(&with)
        .output()
        .expect("run bynk");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(with.join("web/api.ts").is_file());
    assert!(String::from_utf8_lossy(&out.stderr).contains("wrote the client"));

    let without = project_with("build-without", "");
    let out = Command::new(bynk())
        .args(["build", "--target", "workers"])
        .arg(&without)
        .output()
        .expect("run bynk");
    assert!(out.status.success());
    let mut files = Vec::new();
    fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                walk(&e.path(), files);
            } else {
                files.push(e.path());
            }
        }
    }
    walk(&without, &mut files);
    assert!(
        files.iter().all(|f| f.extension().is_none_or(|e| e != "ts")
            || f.strip_prefix(&without)
                .is_ok_and(|rel| rel.starts_with("out"))),
        "a project without `[build.client]` gains no client: {files:?}"
    );
}

#[test]
fn a_file_that_is_not_a_generated_client_is_never_overwritten() {
    // The manifest's `out` may leave the project, so a build must not replace what
    // it did not write.
    let project = project_with("overwrite", "\n[build.client]\nout = \"precious.txt\"\n");
    let precious = project.join("precious.txt");
    std::fs::write(&precious, "my notes\n").unwrap();
    let (ok, _, stderr) = client(&[project.to_str().unwrap()]);
    assert!(!ok);
    assert!(stderr.contains("refusing to overwrite"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&precious).unwrap(), "my notes\n");
    // A client of its own is replaced, and a stale one too.
    std::fs::remove_file(&precious).unwrap();
    assert!(client(&[project.to_str().unwrap()]).0);
    std::fs::write(
        &precious,
        format!("// @generated by `bynk client`\n{}", "stale"),
    )
    .unwrap();
    assert!(client(&[project.to_str().unwrap()]).0);
    assert!(
        std::fs::read_to_string(&precious)
            .unwrap()
            .contains("createClient")
    );
}

#[test]
fn a_directory_layout_notes_files_a_replaced_layout_left_behind() {
    let dir = scratch("extra").join("api");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("old-client.ts"), "// old\n").unwrap();
    let project = fixture("one");
    let (ok, _, stderr) = client(&[
        project.to_str().unwrap(),
        "--layout",
        "dir",
        "--out",
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{stderr}");
    assert!(
        stderr.contains("old-client.ts` is not part of the client"),
        "{stderr}"
    );
    // `--check` says so too, and still passes: it is a note, not drift.
    let (ok, _, stderr) = client(&[
        project.to_str().unwrap(),
        "--layout",
        "dir",
        "--out",
        dir.to_str().unwrap(),
        "--check",
    ]);
    assert!(ok, "{stderr}");
    assert!(
        stderr.contains("old-client.ts` is not part of the client"),
        "{stderr}"
    );
}

/// The hash of `route` in `service` out of a generated client's `API_CONTRACTS`.
fn contract_of(text: &str, route: &str) -> String {
    let block = text
        .split("export const API_CONTRACTS = {")
        .nth(1)
        .and_then(|t| t.split("} as const;").next())
        .expect("a client carries `API_CONTRACTS`");
    block
        .lines()
        .find_map(|l| {
            l.trim()
                .strip_prefix(&format!("{route}: \""))
                .map(|h| h.trim_end_matches("\",").to_string())
        })
        .unwrap_or_else(|| panic!("no `{route}` in {block}"))
}

/// #3508 BC6: a route's hash moves with what a client acts on, route by route, and
/// does not move for anything else.
#[test]
fn a_routes_contract_hash_moves_with_the_contract_and_only_it() {
    let source = "context shop\n\ntype Item = { sku: String, qty: Int }\n\nservice api from http {\n  on POST(\"/items\") (body: Item) -> Effect[HttpResult[Item]] by v: Visitor {\n    Created(body)\n  }\n\n  on GET(\"/ping\") () -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"pong\")\n  }\n}\n";
    let generate = |name: &str, text: &str| {
        let dir = scratch(name);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("bynk.toml"),
            "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("src/shop.bynk"), text).unwrap();
        module(&dir, &[])
    };
    let base = generate("hash-base", source);
    let (post, ping) = (
        contract_of(&base, "postItems"),
        contract_of(&base, "getPing"),
    );
    assert_eq!((post.len(), ping.len()), (16, 16));
    assert_ne!(post, ping);
    // Run again, and with the fields written in the other order: the same.
    assert_eq!(base, generate("hash-again", source));
    let reordered = generate(
        "hash-order",
        &source.replace("{ sku: String, qty: Int }", "{ qty: Int, sku: String }"),
    );
    assert_eq!(post, contract_of(&reordered, "postItems"));
    // A handler's body is not the contract.
    let body = generate(
        "hash-body",
        &source.replace("Ok(\"pong\")", "Ok(\"pong, again\")"),
    );
    assert_eq!(ping, contract_of(&body, "getPing"));
    // A field moves the route that carries it and no other.
    let wider = generate(
        "hash-wider",
        &source.replace(
            "{ sku: String, qty: Int }",
            "{ sku: String, qty: Int, note: Option[String] }",
        ),
    );
    assert_ne!(post, contract_of(&wider, "postItems"));
    assert_eq!(ping, contract_of(&wider, "getPing"));
    // So does a refinement, and a new answer the route can make.
    let refined = generate(
        "hash-refined",
        &source.replace(
            "{ sku: String, qty: Int }",
            "{ sku: String, qty: Int where InRange(1, 9) }",
        ),
    );
    assert_ne!(post, contract_of(&refined, "postItems"));
    let answers = generate(
        "hash-answers",
        &source.replace(
            "Created(body)",
            "if body.qty > 9 { Conflict(\"no\") } else { Created(body) }",
        ),
    );
    assert_ne!(post, contract_of(&answers, "postItems"));
    assert_eq!(ping, contract_of(&answers, "getPing"));
}

/// #3513 (C): `cf: RequestCf` is not a caller's input, so the client's function takes the path
/// parameter and no `cf`.
#[test]
fn a_cf_parameter_is_not_an_argument() {
    let dir = scratch("cf");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        r#"[project]
name = "geo"
version = "0.1.0"

[unstable]
allow = ["bynk.cloudflare.RequestCf"]
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("src/geo.bynk"),
        r#"context geo

consumes bynk.cloudflare { RequestCf }

service api from http {
	on GET("/hello/:name") (name: String, cf: RequestCf) -> Effect[HttpResult[String]] by v: Visitor {
		match cf.country {
			Some(c) => Ok("\(name) from \(c)")
			None => Ok(name)
		}
	}
}
"#,
    )
    .unwrap();
    let text = module(&dir, &[]);
    assert!(
        text.contains("(name: string, init?: globalThis.RequestInit)"),
        "{text}"
    );
    assert!(
        !text.contains("RequestCf") && !text.contains("cf:"),
        "{text}"
    );
}

/// #3916: a route that answers its errors as problem details is typed with a `problem: Problem`
/// reply, decoded from the `problem` body kind; a route that does not keeps `error: string`.
#[test]
fn problem_details_replies_are_typed_as_problem() {
    let dir = scratch("problem-details");
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"problems\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src/api.bynk"),
        "context api\n\n\
         service problems from http {\n  errors { format: problem }\n\n  \
           on GET(\"/reserve\") () -> Effect[HttpResult[String]] by v: Visitor {\n    Conflict(\"out of stock\")\n  }\n}\n\n\
         service plain from http {\n  \
           on GET(\"/plain\") () -> Effect[HttpResult[String]] by v: Visitor {\n    Conflict(\"out of stock\")\n  }\n}\n",
    )
    .unwrap();
    let text = module(&dir, &[]);
    assert!(
        text.contains("export interface Problem {"),
        "the module declares Problem"
    );
    assert!(
        text.contains("readonly problem: Problem"),
        "a problem reply is typed"
    );
    assert!(
        text.contains("body: \"problem\""),
        "and decoded as the problem body kind"
    );
    assert!(
        text.contains("readonly error: string"),
        "a plain route keeps `error: string`"
    );
}

/// #4434: a `@rateLimit` route can answer `429` (`RateLimited`) before its body is read, whichever key
/// it counts by, so the client types that outcome for it: a caller that matches on the outcome
/// exhaustively must handle it. A route with no `@rateLimit` cannot answer one and keeps its union.
#[test]
fn a_rate_limited_route_has_a_rate_limited_outcome() {
    let dir = scratch("rate-limited");
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"limits\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.cloudflare.RateLimit\"]\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let template = "context api\n\n\
         consumes bynk.cloudflare { RateLimit }\n\n\
         type UserId = String where NonEmpty\n\n\
         actor Reader { auth = Bearer(secret = \"API_TOKEN_SECRET\"), identity = UserId }\n\n\
         capability SignupLimit = RateLimit @limit(10) @period(60.seconds)\n\
         capability NoteLimit = RateLimit @limit(2) @period(60.seconds)\n\n\
         service api from http {\n  \
           __SIGNUP_RATE_LIMIT__\
           on POST(\"/signup\") (body: String) -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"ok\")\n  }\n\n  \
           @rateLimit(NoteLimit, key: identity)\n  \
           on POST(\"/notes\") (body: String) -> Effect[HttpResult[String]] by r: Reader {\n    Ok(\"noted\")\n  }\n\n  \
           @rateLimit(SignupLimit, key: clientIp)\n  \
           on POST(\"/mixed\") (body: String) -> Effect[HttpResult[String]] by v: Visitor {\n    TooManyRequests(\"slow down\")\n  }\n\n  \
           on GET(\"/health\") () -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"up\")\n  }\n}\n\n\
         service problems from http {\n  errors { format: problem }\n\n  \
           @rateLimit(SignupLimit, key: clientIp)\n  \
           on POST(\"/enrol\") (body: String) -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(\"ok\")\n  }\n\n  \
           @rateLimit(SignupLimit, key: clientIp)\n  \
           on POST(\"/enrol-mixed\") (body: String) -> Effect[HttpResult[String]] by v: Visitor {\n    TooManyRequests(\"slow down\")\n  }\n}\n";
    let limited = "@rateLimit(SignupLimit, key: clientIp)\n  ";
    std::fs::write(
        dir.join("src/api.bynk"),
        template.replace("__SIGNUP_RATE_LIMIT__", limited),
    )
    .unwrap();
    let text = module(&dir, &[]);
    golden("http-client-rate-limited.ts", &text);
    // The outcome is typed on each limited route: the router's `{ kind, details }` body on a plain
    // service, problem details on a problem one. `/health` has none.
    let member = "readonly status: 429; readonly kind: \"RateLimited\"";
    assert_eq!(text.matches(member).count(), 5, "{text}");
    assert!(
        text.contains(&format!(
            "{member}; readonly error: {{ readonly kind: \"RateLimited\"; readonly details: string }}"
        )),
        "a plain route types the refusal's body"
    );
    assert!(
        text.contains(&format!("{member}; readonly problem: Problem")),
        "a problem route types it as problem details"
    );
    // Where a handler also answers `429`, both are members at the one status, and the reply table lists
    // both, the handler's first, so the client tells them apart by the body each writes.
    for (route, handler_body, router_body) in [
        ("postMixed", "message", "boundary"),
        ("postEnrolMixed", "problem", "problem-rejection"),
    ] {
        let at = text
            .find(&format!("What `POST /{}` answers", route_path(route)))
            .unwrap_or_else(|| panic!("no union for {route}: {text}"));
        let union = &text[at..at + 700];
        assert!(
            union.contains("readonly kind: \"TooManyRequests\"")
                && union.contains("readonly kind: \"RateLimited\""),
            "{route} has both members: {union}"
        );
        assert!(
            text.contains(&format!(
                "429: [{{ kind: \"TooManyRequests\", body: \"{handler_body}\" }}, {{ kind: \"RateLimited\", body: \"{router_body}\" }}]"
            )),
            "{route} lists both replies at 429, told apart by body"
        );
    }
    assert!(
        text.contains("429: [{ kind: \"RateLimited\", body: \"boundary\" }]")
            && text.contains("429: [{ kind: \"RateLimited\", body: \"problem-rejection\" }]"),
        "a route with no handler 429 lists the router's alone"
    );
    // The route's contract hash moves when `@rateLimit` is added or removed, and only that route's.
    let plain = dir.join("../http-client-rate-limited-bare");
    let _ = std::fs::remove_dir_all(&plain);
    std::fs::create_dir_all(plain.join("src")).unwrap();
    std::fs::copy(dir.join("bynk.toml"), plain.join("bynk.toml")).unwrap();
    std::fs::write(
        plain.join("src/api.bynk"),
        template.replace("__SIGNUP_RATE_LIMIT__", ""),
    )
    .unwrap();
    let bare = module(&plain, &[]);
    assert_ne!(
        contract_of(&text, "postSignup"),
        contract_of(&bare, "postSignup"),
        "adding @rateLimit moves the route's hash"
    );
    assert_eq!(
        contract_of(&text, "getHealth"),
        contract_of(&bare, "getHealth"),
        "and no other route's"
    );
}

/// `postEnrolMixed` is `POST /enrol-mixed`: the path a generated function name was made from.
fn route_path(function: &str) -> String {
    match function {
        "postMixed" => "mixed".to_string(),
        "postEnrolMixed" => "enrol-mixed".to_string(),
        other => other.to_string(),
    }
}

/// #3939 (slice 5): a route guarded by an `ApiKey` actor carries the actor in its descriptor, so the
/// client sends the key where the seam reads it: `Authorization: Bearer` by default, or the named header.
/// Pinned as a golden, with the descriptors checked by name.
#[test]
fn an_api_key_route_names_its_actor_and_header_in_the_client() {
    let dir = scratch("api-key");
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.actor.ApiKey\", \"bynk.cloudflare.RateLimit\"]\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src/p.bynk"),
        r#"context p

consumes bynk.cloudflare { RateLimit }

type UserId = String where NonEmpty

actor Client { auth = ApiKey(secret = "CLIENT_KEY_PEPPER", prefix = "acme"), identity = UserId }
actor Robot { auth = ApiKey(secret = "ROBOT_KEY_PEPPER", prefix = "beta", header = "X-Api-Key"), identity = UserId }

capability PerIp = RateLimit @limit(1000) @period(60.seconds)

service api from http {
  @rateLimit(PerIp, key: clientIp)
  on GET("/me") () -> Effect[HttpResult[String]] by Client {
    Ok("ok")
  }

  @rateLimit(PerIp, key: clientIp)
  on GET("/robot") () -> Effect[HttpResult[String]] by Robot {
    Ok("ok")
  }
}
"#,
    )
    .unwrap();
    let text = module(&dir, &[]);
    assert!(text.contains("apiKeys: [{ actor: \"Client\" }]"), "{text}");
    assert!(
        text.contains("apiKeys: [{ actor: \"Robot\", header: \"X-Api-Key\" }]"),
        "{text}"
    );
    golden("client-api-key.ts", &text);
}

/// #3939 (slice 5): a route guarded by a sum lists only its `ApiKey` members in `apiKeys`, in declared
/// order, with each one's header; a `Bearer` member is not one.
#[test]
fn a_sum_route_lists_only_its_api_key_members_in_declared_order() {
    let dir = scratch("api-key-sum");
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"p\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.actor.ApiKey\", \"bynk.cloudflare.RateLimit\"]\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src/p.bynk"),
        r#"context p

consumes bynk.cloudflare { RateLimit }

type UserId = String where NonEmpty

actor Account { auth = Bearer(secret = "ACCOUNT_JWT"), identity = UserId }
actor Client { auth = ApiKey(secret = "CLIENT_KEY_PEPPER", prefix = "acme"), identity = UserId }
actor Robot { auth = ApiKey(secret = "ROBOT_KEY_PEPPER", prefix = "beta", header = "X-Api-Key"), identity = UserId }

capability PerIp = RateLimit @limit(1000) @period(60.seconds)

service api from http {
  @rateLimit(PerIp, key: clientIp)
  on GET("/whoami") () -> Effect[HttpResult[String]] by who: Account | Robot | Client {
    match who {
      Account(a) => Ok(a)
      Robot(r) => Ok(r)
      Client(c) => Ok(c)
    }
  }
}
"#,
    )
    .unwrap();
    let text = module(&dir, &[]);
    let robot = text
        .find("apiKeys: [{ actor: \"Robot\", header: \"X-Api-Key\" }, { actor: \"Client\" }]")
        .unwrap_or_else(|| panic!("the sum's ApiKey members, in order: {text}"));
    assert!(!text[robot..].starts_with("apiKeys: [{ actor: \"Account\""));
    assert!(
        !text.contains("actor: \"Account\""),
        "a Bearer member is not an ApiKey"
    );
}

/// The union of one route's replies, from the `What <route> answers` doc comment on.
fn replies_of_route<'a>(module: &'a str, route: &str) -> &'a str {
    let at = module
        .find(&format!("What `{route}` answers"))
        .unwrap_or_else(|| panic!("no reply type for {route}"));
    let rest = &module[at..];
    let end = rest.find(";\n").expect("the union ends");
    &rest[..end]
}

/// A status a handler reaches only through a `fn` that answers an `HttpResult` is one of
/// the route's replies: in its response union, and in the `replies` table the client reads
/// a response through, so a caller never sees it as `Unexpected`.
#[test]
fn a_status_reached_through_a_helper_fn_is_a_reply_of_the_route() {
    let text = module(&fixture("helpers"), &[]);
    let kinds = |route: &str| {
        let union = replies_of_route(&text, route);
        ["NotFound", "Conflict", "Gone"]
            .into_iter()
            .filter(|k| union.contains(&format!("kind: \"{k}\"")))
            .collect::<Vec<_>>()
    };
    // One call to a helper.
    assert_eq!(kinds("POST /claim/:name"), ["NotFound", "Conflict"]);
    // A helper that calls a helper: its own 410, and the inner one's 404 and 409.
    assert_eq!(
        kinds("POST /nested/:name"),
        ["NotFound", "Conflict", "Gone"]
    );
    // The same helper from a second route.
    assert_eq!(kinds("POST /shared/:name"), ["NotFound", "Conflict"]);
    // A route that calls none has none of them.
    assert!(kinds("GET /plain/:name").is_empty());
    // The table the client reads a response through lists them too.
    for status in ["404", "409", "410"] {
        assert!(
            text.contains(&format!("{status}: [")),
            "the replies table lists {status}:\n{text}"
        );
    }
}

/// A call the generator cannot read the body of (a method) keeps its route, with the
/// statuses the walk can see, and warns that the set may be incomplete.
#[test]
fn a_route_calling_an_unreadable_http_result_fn_is_kept_with_a_warning() {
    let dir = scratch("unreadable");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::copy(fixture("one").join("bynk.toml"), dir.join("bynk.toml")).unwrap();
    std::fs::write(
        dir.join("src/one.bynk"),
        "context one\n\ntype Id = String\n\nfn Id.check(self) -> HttpResult[String] {\n  HttpResult.NotFound\n}\n\n\
         service api from http {\n  on GET(\"/a/:name\") (name: Id) -> Effect[HttpResult[String]] by v: Visitor {\n    name.check()\n  }\n\n  \
         on GET(\"/b/:name\") (name: String) -> Effect[HttpResult[String]] by v: Visitor {\n    Ok(name)\n  }\n}\n",
    )
    .unwrap();
    let (ok, stdout, stderr) = client(&[dir.to_str().unwrap()]);
    assert!(ok, "{stderr}");
    assert!(
        stderr.contains("`GET /a/:name` of `api`: it calls `name.check`")
            && stderr.contains("may be incomplete")
            && !stderr.contains("skipped"),
        "{stderr}"
    );
    assert!(stdout.contains("getA") && stdout.contains("getB"));
    assert!(!stderr.contains("/b/:name"), "{stderr}");
}

/// `HttpResult`'s own methods (`withCookie`, `clearCookie`, `withHeader`, `retryAfter`, `at`)
/// answer their receiver's status; none is an unreadable call. A route that uses one
/// beside a helper `fn` is kept with the status of both and no warning.
#[test]
fn the_methods_of_an_http_result_keep_their_receivers_status() {
    let (ok, stdout, stderr) = client(&[fixture("kernel").to_str().unwrap()]);
    assert!(ok, "{stderr}");
    assert!(!stderr.contains("warning"), "{stderr}");
    let kinds = |route: &str, kind: &str| {
        replies_of_route(&stdout, route).contains(&format!("kind: \"{kind}\""))
    };
    assert!(kinds("POST /cookie/:name", "Unauthorized"));
    assert!(kinds("POST /cookie/:name", "NotFound") && kinds("POST /cookie/:name", "Conflict"));
    assert!(kinds("POST /clear", "Unauthorized"));
    assert!(kinds("POST /header", "Forbidden"));
    assert!(kinds("POST /retry", "TooManyRequests"));
    assert!(kinds("POST /at", "Created"));
}
