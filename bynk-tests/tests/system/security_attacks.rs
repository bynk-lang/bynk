//! Attacks on the security promises, sent as real requests to emitted Workers under Node.
//!
//! One promise often has several implementations: a credential is read by one piece of generated code
//! when a route names a lone actor, by others when it names a sum, a refinement, `ANY` with a
//! pass-through, a raw body or a rate limit, and by another for a WebSocket. A test of one of them says
//! nothing about the rest, so these tests are tables: each attack goes to every place the promise can
//! be kept.
//!
//! * [`every_route_shape_refuses_a_forged_credential`]: for each of `Bearer`, `Oidc`, `SignedCookie`
//!   (stateless and with `sessions = true`), `ApiKey` and `Signature`, the genuine credential is
//!   admitted, and every forgery, replay and cross-site request is refused before the handler runs, on
//!   each shape in [`credential_routes`] and on a WebSocket upgrade for the schemes that have one.
//! * [`a_response_keeps_its_promises_wherever_it_is_written`]: escaping, the computed policy, the
//!   headers the router owns, cookie attributes, refused input, CORS and the hidden session cookie,
//!   with the code in the handler, a function, another file and a commons.
//! * [`mail_that_is_not_authenticated_is_refused`]: forged DMARC verdicts, delivered through the Worker's
//!   `email()` entry to a handler that reads the verdict and to each way of refining `Sender`.
//!
//! **Adding a scheme or a route shape?** Give it a row here. A new way to write a route belongs in
//! `credential_routes` and in the driver's `SHAPES`, which then sends it every attack there is.
//!
//! Like the other tsc-driven tests these skip loudly without a toolchain; `BYNK_REQUIRE_TSC=1` turns
//! the skip into a failure.

use std::fs;

#[path = "../require/mod.rs"]
mod require;
#[path = "../tools/mod.rs"]
mod tools;

use tools::{base_command, skip, tool_exists, tsc_command};

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";
const REQUIRE_NETWORK_ENV: &str = "BYNK_REQUIRE_WORKERD";

const TSCONFIG_JSON: &str = r#"{
  "compilerOptions": {
    "module": "Node16", "moduleResolution": "node16", "target": "ES2022", "strict": true,
    "skipLibCheck": true, "outDir": "js", "rootDir": ".", "lib": ["ES2022", "DOM"]
  },
  "include": ["**/*.ts"],
  "exclude": ["js"]
}"#;

/// Compile the project of `sources` (`(path under src, text)`) for Workers, with `allow` as its
/// `[unstable] allow`, then type-check `driver` against the output and run it.
fn attack(name: &str, allow: &[&str], sources: &[(&str, &str)], driver: &str) {
    let required = require::is_required(REQUIRE_ENV);
    let Some(mut tsc) = tsc_command() else {
        skip(name, required, REQUIRE_ENV, "no tsc runner was found");
        return;
    };
    if !tool_exists("node") {
        skip(name, required, REQUIRE_ENV, "`node` was not found");
        return;
    }

    let root = std::env::temp_dir().join(format!("bynk-attack-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let project = root.join("project");
    for (path, text) in sources {
        let path = project.join("src").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fs::write(
        project.join("bynk.toml"),
        format!(
            "[project]\nname = \"{name}\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = {allow:?}\n"
        ),
    )
    .unwrap();
    let paths = bynk_driver::project::try_read_project_paths(&project).expect("a sound manifest");
    let options = bynk_testkit::compile_options_split(project, paths);
    let out = bynk_driver::project::compile_project(
        &options.target(bynk_check::project_model::BuildTarget::Workers),
    )
    .unwrap_or_else(|failure| {
        let errors: Vec<String> = failure
            .flatten()
            .iter()
            .map(|e| format!("{}: {}", e.category, e.message))
            .collect();
        panic!("{name} must compile:\n{}", errors.join("\n"))
    });

    let emitted = root.join("out");
    for (path, doc) in &out.artefacts.docs {
        let path = emitted.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, doc.text()).unwrap();
    }
    fs::write(emitted.join("driver.ts"), driver).unwrap();
    fs::write(emitted.join("tsconfig.json"), TSCONFIG_JSON).unwrap();
    // A project with an email service has a `package.json` of its own: its Worker imports `postal-mime`.
    let manifest = emitted.join("package.json");
    if manifest.exists() {
        let npm = base_command("npm")
            .args([
                "install",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                "--silent",
            ])
            .current_dir(&emitted)
            .output();
        if !npm.is_ok_and(|o| o.status.success()) {
            // The Linux job that may use the network requires it, as for the workerd smokes.
            let required = require::is_required(REQUIRE_NETWORK_ENV);
            skip(name, required, REQUIRE_NETWORK_ENV, "npm install failed");
            return;
        }
    } else {
        fs::write(manifest, "{ \"type\": \"module\" }").unwrap();
    }

    let typed = tsc
        .args(["--project", "tsconfig.json"])
        .current_dir(&emitted)
        .output()
        .expect("tsc starts");
    assert!(
        typed.status.success(),
        "the {name} driver must type-check:\n{}",
        String::from_utf8_lossy(&typed.stdout)
    );
    let ran = base_command("node")
        .arg("js/driver.js")
        .current_dir(&emitted)
        .output()
        .expect("node starts");
    let log = String::from_utf8_lossy(&ran.stdout);
    assert!(
        ran.status.success() && log.contains("ALL OK"),
        "{name}: an attack was not refused as promised:\n{log}\n{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let _ = fs::remove_dir_all(&root);
}

/// The routes of one scheme, `/<scheme>/<shape>`: every way a route can name `actor`. `other` is the
/// second member of the sums; no attack carries its credential.
fn credential_routes(scheme: &str, actor: &str, other: &str, refined: Option<&str>) -> String {
    let signature = actor == "Hook";
    let methods: &[&str] = if signature {
        &["POST"]
    } else {
        &["GET", "POST"]
    };
    let body = if signature { "body: Float" } else { "" };
    let returns = "-> Effect[HttpResult[String]]";
    let lone = |method: &str, shape: &str, params: &str, by: &str| {
        format!(
            "\ton {method}(\"/{scheme}/{shape}\") ({params}) {returns}{by} {{\n\t\tOk(\"reached\")\n\t}}\n\n"
        )
    };
    let sum = |method: &str, shape: &str, params: &str, by: &str| {
        let arm = |a: &str| match a {
            "Hook" => "\t\t\tHook => Ok(\"reached\"),\n".to_string(),
            _ => format!("\t\t\t{a}(_) => Ok(\"reached\"),\n"),
        };
        format!(
            "\ton {method}(\"/{scheme}/{shape}\") ({params}) {returns}{by} {{\n\t\tmatch who {{\n{}{}\t\t}}\n\t}}\n\n",
            arm(actor),
            arm(other)
        )
    };
    let raw = "\t@raw(contentType: \"*/*\")\n\t@limit(maxBody: 1000)\n";
    let service = |suffix: &str, by: &str, routes: &str| {
        format!("service {scheme}{suffix} from http{by} {{\n{routes}}}\n\n")
    };

    let bound = if signature {
        format!(" by {actor}")
    } else {
        format!(" by u: {actor}")
    };
    let (mut routes, mut header, mut header_sum) = (String::new(), String::new(), String::new());
    for m in methods {
        routes += &lone(m, "lone", body, &format!(" by {actor}"));
        routes += &lone(m, "bound", body, &bound);
        routes += &sum(m, "first", body, &format!(" by who: {actor} | {other}"));
        routes += &sum(m, "second", body, &format!(" by who: {other} | {actor}"));
        if signature {
            routes += raw;
            routes += &lone(m, "raw", "body: Bytes", &format!(" by {actor}"));
            routes += raw;
            routes += &sum(
                m,
                "rawsum",
                "body: Bytes",
                &format!(" by who: {actor} | {other}"),
            );
        } else {
            routes += "\t@rateLimit(PerCaller, key: identity)\n";
            routes += &lone(m, "limited", "", &format!(" by {actor}"));
        }
        if let Some(refined) = refined {
            routes += &lone(m, "refined", "", &format!(" by {refined}"));
        }
        header += &lone(m, "header", body, "");
        header_sum += &sum(m, "headersum", body, "");
    }
    let mut out = service("", "", &routes);
    out += &service("Header", &format!(" by {actor}"), &header);
    out += &service(
        "HeaderSum",
        &format!(" by who: {actor} | {other}"),
        &header_sum,
    );
    if !signature {
        let any = |shape: &str, by: &str| {
            format!(
                "\ton ANY(\"/{scheme}/{shape}/*path\") (path: String, request: InboundRequest)\n\t\t-> Effect[PassThrough]\n\t\t{by}\n\t\tgiven Pages\n\t{{\n\t\tlet got <- Pages.forward(request, path)\n\t\tanswer(got)\n\t}}\n\n"
            )
        };
        let routes = any("any", &format!("by {actor}"))
            + &any("anysum", &format!("by who: {other} | {actor}"));
        out += &service("Any", "", &routes);
    }
    out
}

/// A context whose WebSocket admits `admitted`, one of `actors`.
fn websocket(context: &str, actors: &str, admitted: &str) -> String {
    format!(
        r#"context {context}

type UserId = String where NonEmpty && MaxLength(20)
type Room = String where NonEmpty
type Frame = {{ text: String }}

{actors}

service chat from websocket(in: Frame, out: Frame) {{
	on open (room: Room) -> Effect[()] by u: {admitted} {{
		let _ <- Rooms(room).join(u.identity, connection)
	}}

	on message (room: Room, frame: Frame) -> Effect[()] by u: {admitted} {{
		()
	}}

	on close (room: Room) -> Effect[()] by u: {admitted} {{
		()
	}}
}}

agent Rooms {{
	key id: Room
	store conns: Map[UserId, Connection[Frame]]

	on call join(u: UserId, conn: Connection[Frame]) -> Effect[()] {{
		let _ <- conns.put(u, conn)
	}}
}}
"#
    )
}

#[test]
fn every_route_shape_refuses_a_forged_credential() {
    let api = [
        include_str!("data/attacks/credentials.bynk"),
        &credential_routes("token", "Token", "Partner", Some("Staff")),
        &credential_routes("workload", "Workload", "Partner", Some("Prod")),
        &credential_routes("member", "Member", "Spare", None),
        &credential_routes("live", "Live", "Spare", None),
        &credential_routes("client", "Client", "Spare", None),
        &credential_routes("hook", "Hook", "Spare", None),
    ]
    .join("\n");
    let token = r#"actor Token {
	auth = Bearer(secret = "TOKEN_SECRET", issuer = "web", audience = "api"),
	identity = UserId
}"#;
    let staff = format!(
        r#"{token}
actor Staff = Token where claims.get("role") == Some("staff")"#
    );
    let workload = r#"actor Workload {
	auth = Oidc(issuer = "https://id.example", audience = "api", jwks = "https://id.example/jwks"),
	identity = UserId
}"#;
    attack(
        "credentials",
        &[
            "bynk.actor.ApiKey",
            "bynk.http.rest",
            "bynk.http.ANY",
            "bynk.Upstream",
            "bynk.InboundRequest",
            "bynk.Forwarded",
            "bynk.PassThrough",
            "bynk.UpstreamError",
            "bynk.cloudflare.RateLimit",
        ],
        &[
            ("shop/api.bynk", &api),
            (
                "shop/tokens.bynk",
                &websocket("shop.tokens", token, "Token"),
            ),
            ("shop/staff.bynk", &websocket("shop.staff", &staff, "Staff")),
            (
                "shop/workloads.bynk",
                &websocket("shop.workloads", workload, "Workload"),
            ),
        ],
        include_str!("data/attacks/credentials.ts"),
    );
}

#[test]
fn a_response_keeps_its_promises_wherever_it_is_written() {
    attack(
        "responses",
        &["bynk.html.typed"],
        &[
            (
                "shop/pages.bynk",
                include_str!("data/attacks/responses_library.bynk"),
            ),
            (
                "shop/web/parts.bynk",
                include_str!("data/attacks/responses_parts.bynk"),
            ),
            (
                "shop/web/web.bynk",
                include_str!("data/attacks/responses.bynk"),
            ),
        ],
        include_str!("data/attacks/responses.ts"),
    );
}

#[test]
fn mail_that_is_not_authenticated_is_refused() {
    attack(
        "email",
        &["bynk.email"],
        &[("shop/post.bynk", include_str!("data/attacks/email.bynk"))],
        include_str!("data/attacks/email.ts"),
    );
}
