//! The compiler's security refusals, asked for from every place the refused code can be written.
//!
//! The fixtures under `fixtures/negative/` show each refusal once, usually in a handler. A refusal that
//! reads only the handler's own text would pass them and miss the same code in a function, behind a type
//! parameter, inside a record or in another file. So this is a table: each row writes one forbidden thing
//! in one of those places, and names the diagnostic that must refuse it. The program around it is sound,
//! which [`the_programs_are_sound_without_the_attack`] checks, and a row fails when it reports any other
//! error, so no row can pass for the wrong reason.

use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};

use bynk_check::project_model::BuildTarget;

const MANIFEST: &str = "[project]
name = \"refusals\"
version = \"0.1.0\"

[unstable]
allow = [\"bynk.html.typed\"]
";

type Files = Vec<(&'static str, String)>;

/// The categories of the errors `files` is refused with, sorted, each once. The project is built from a
/// directory, because typed pages are experimental and need a manifest that allows them.
fn refusals(files: &Files) -> Vec<String> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let root = std::env::temp_dir().join(format!(
        "bynk-security-refusals-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    for (path, text) in files {
        let path = root.join("src").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fs::write(root.join("bynk.toml"), MANIFEST).unwrap();
    let paths = bynk_driver::project::try_read_project_paths(&root).expect("a sound manifest");
    let options = bynk_testkit::compile_options_split(root.clone(), paths);
    let built = bynk_driver::project::compile_project(&options.target(BuildTarget::Workers));
    let _ = fs::remove_dir_all(&root);
    let mut found: Vec<String> = match built {
        Ok(_) => Vec::new(),
        Err(failure) => failure
            .flatten()
            .iter()
            .filter(|e| bynk_syntax::Severity::for_error(e) == bynk_syntax::Severity::Error)
            .map(|e| e.category.to_string())
            .collect(),
    };
    found.sort();
    found.dedup();
    found
}

/// `rows` is `(where the attack is written, the category that refuses it, the program)`.
fn assert_refused(rows: Vec<(&str, &str, Files)>) {
    let wrong: Vec<String> = rows
        .iter()
        .filter_map(|(place, want, files)| {
            let got = refusals(files);
            (got != [*want]).then(|| format!("{place}: refused with {got:?}, want `{want}`"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A context that can read a `Secret`, beside a commons of generic functions. `items` go at the top
/// level and `body` in a handler that holds the secret `s`.
fn secret(items: &str, body: &str) -> Files {
    let api = format!(
        r#"context shop.api

consumes bynk {{ Secret, Secrets }}
uses shop.lib

type Login = {{ token: Secret, attempts: Int }}
type Box[T] = {{ value: T }}

fn encode[T: Codable](value: T) -> String {{ Json.encode(value) }}
fn same[T: Eq](a: T, b: T) -> Bool {{ a == b }}

{items}

service web from http {{
	on POST("/x") () -> Effect[HttpResult[String]] by Visitor given Secrets {{
		let Some(s) <- Secrets.get("K") else {{ NotFound }}
		{body}
	}}
}}
"#
    );
    let lib = "commons shop.lib

fn libraryEncode[T: Codable](value: T) -> String { Json.encode(value) }
";
    vec![("shop/api.bynk", api), ("shop/lib.bynk", lib.to_string())]
}

/// `pay` owns the opaque `Token`; `shop` consumes it. `items` go at the top level of `shop` and `body`
/// in a handler that is given the text `raw`.
fn opaque(items: &str, body: &str) -> Files {
    let pay = r#"context pay

exports opaque { Token }
exports transparent { Receipt }

type Token = opaque String where Matches("T-[0-9]+")
type Receipt = { token: Token }

service issue {
	on call() -> Effect[Token] by Caller { Token.unsafe("T-1") }
}
"#;
    let shop = format!(
        r#"context shop

consumes pay
uses lib

type Mine = {{ token: Token }}

fn decode[T: Codable](raw: String) -> Result[T, DecodeError] {{ Json.decode[T](raw) }}
fn again[T: Codable](raw: String) -> Result[T, DecodeError] {{ decode[T](raw) }}

{items}

service take {{
	on call(raw: String) -> Effect[Bool] by Caller {{ {body} }}
}}
"#
    );
    let lib = "commons lib

fn libraryDecode[T: Codable](raw: String) -> Result[T, DecodeError] { Json.decode[T](raw) }
";
    vec![
        ("pay.bynk", pay.to_string()),
        ("shop.bynk", shop),
        ("lib.bynk", lib.to_string()),
    ]
}

/// A page made by the function `page`, whose body is `body`.
fn page(body: &str) -> Files {
    let shop = format!(
        r#"context shop

uses bynk.html

fn page(text: String) -> Html {{
	{body}
}}

service web from http {{
	on GET("/x/:text") (text: String) -> Effect[HttpResult[()]] by Visitor {{ Page(page(text)) }}
}}
"#
    );
    vec![("shop.bynk", shop)]
}

/// A `scope: public` route whose actor is `header` on the service or `by` on the handler.
fn cached(header: &str, by: &str, body: &str) -> Files {
    let shop = format!(
        r#"context shop

type UserId = String where NonEmpty

actor User {{ auth = Bearer(secret = "S"), identity = UserId }}
actor Admin = User where claims.get("role") == Some("admin")

service web from http{header} {{
	@cache(maxAge: 1.hour, scope: public)
	on GET("/x") () -> Effect[HttpResult[String]]{by} {{ {body} }}
}}
"#
    );
    vec![("shop.bynk", shop)]
}

#[test]
fn the_programs_are_sound_without_the_attack() {
    for (what, files) in [
        (
            "secret",
            secret("", r#"if s.matches("x") { Ok("a") } else { Ok("b") }"#),
        ),
        (
            "secret, generic",
            secret("", r#"Ok(encode(Box { value: 1 }))"#),
        ),
        ("opaque", opaque("", "again[Int](raw).isOk()")),
        ("page", page(r#"html"<p title=\"\(text)\">\(text)</p>""#)),
        ("cached", cached("", " by Visitor", r#"Ok("x")"#)),
    ] {
        assert_eq!(refusals(&files), Vec::<String>::new(), "{what}");
    }
}

#[test]
fn a_secret_leaves_by_no_route() {
    const CODABLE: &str = "bynk.types.not_codable";
    const TEXT: &str = "bynk.types.interpolation_non_scalar";
    const EQUAL: &str = "bynk.types.secret_not_comparable";
    const BOUNDARY: &str = "bynk.types.secret_at_boundary";
    let agent = |store: &str, params: &str| {
        format!(
            "agent Desk {{\n\tkey id: String\n\tstore held: {store}\n\n\ton call f({params}) -> Effect[Int] {{ 1 }}\n}}"
        )
    };
    let ok = r#"Ok("x")"#;
    assert_refused(vec![
        (
            "encoded by a generic function",
            CODABLE,
            secret("", "Ok(encode(s))"),
        ),
        (
            "in a record, encoded by a generic function",
            CODABLE,
            secret("", "Ok(encode(Login { token: s, attempts: 1 }))"),
        ),
        (
            "in a generic record, encoded by a generic function",
            CODABLE,
            secret("", "Ok(encode(Box { value: s }))"),
        ),
        (
            "encoded by another file's generic function",
            CODABLE,
            secret("", "Ok(libraryEncode(Login { token: s, attempts: 1 }))"),
        ),
        ("in text", TEXT, secret("", r#"Ok("\(s)")"#)),
        (
            "in text, read from a record",
            TEXT,
            secret(
                "",
                "let login = Login { token: s, attempts: 1 }\n\t\tOk(\"\\(login.token)\")",
            ),
        ),
        (
            "in text, in a function",
            TEXT,
            secret(r#"fn show(s: Secret) -> String { "\(s)" }"#, "Ok(show(s))"),
        ),
        (
            "compared by a generic function",
            EQUAL,
            secret("", r#"Ok("\(same(s, s))")"#),
        ),
        (
            "compared inside a record",
            EQUAL,
            secret("fn eq(a: Login, b: Login) -> Bool { a == b }", ok),
        ),
        (
            "compared by a list",
            EQUAL,
            secret("", r#"Ok("\([s].contains(s))")"#),
        ),
        (
            "stored inside a record",
            BOUNDARY,
            secret(&agent("Cell[Option[Login]] = None", ""), ok),
        ),
        (
            "stored inside a generic record",
            BOUNDARY,
            secret(&agent("Cell[Option[Box[Secret]]] = None", ""), ok),
        ),
        (
            "sent to an agent inside a record",
            BOUNDARY,
            secret(&agent("Cell[Int] = 0", "login: Login"), ok),
        ),
        (
            "in an event, inside a record",
            BOUNDARY,
            secret("event Tried = { login: Login }", ok),
        ),
        (
            "returned as an error, inside a record",
            BOUNDARY,
            secret(
                "service other {\n\ton call() -> Effect[Result[Int, Login]] by Caller { Ok(1) }\n}",
                ok,
            ),
        ),
        (
            "answered inside a generic record",
            BOUNDARY,
            secret(
                "service other from http {\n\ton POST(\"/y\") () -> Effect[HttpResult[Box[Secret]]] by Visitor { NotFound }\n}",
                ok,
            ),
        ),
    ]);
}

#[test]
fn an_opaque_value_is_made_by_its_owner_only() {
    const CONSTRUCT: &str = "bynk.context.external_construction";
    const DECODE: &str = "bynk.context.external_decode";
    let input = |types: &str, attribute: &str, route: &str, params: &str| {
        opaque(
            &format!(
                "{types}\n\nservice web from http {{\n{attribute}\ton {route} ({params}) -> Effect[HttpResult[String]] by Visitor {{ Ok(\"x\") }}\n}}"
            ),
            "true",
        )
    };
    let named = "type Named = { @name(\"x-token\") token: Token }";
    assert_refused(vec![
        (
            "`unsafe`",
            "bynk.types.opaque_unsafe_outside",
            opaque("", "Token.unsafe(raw) == Token.unsafe(raw)"),
        ),
        (
            "`of` in a function",
            CONSTRUCT,
            opaque(
                "fn make(raw: String) -> Result[Token, ValidationError] { Token.of(raw) }",
                "true",
            ),
        ),
        (
            "`of` in a lambda",
            CONSTRUCT,
            opaque("", "[raw].map((s) => Token.of(s)).isEmpty()"),
        ),
        (
            "decoded inside the owner's record",
            DECODE,
            opaque("", "Json.decode[Receipt](raw).isOk()"),
        ),
        (
            "decoded by a generic function",
            DECODE,
            opaque("", "decode[Mine](raw).isOk()"),
        ),
        (
            "decoded by a generic function through another",
            DECODE,
            opaque("", "again[Mine](raw).isOk()"),
        ),
        (
            "decoded by another file's generic function",
            DECODE,
            opaque("", "libraryDecode[Mine](raw).isOk()"),
        ),
        (
            "decoded from YAML",
            DECODE,
            opaque("", "Yaml.decode[Mine](raw).isOk()"),
        ),
        (
            "a body",
            DECODE,
            input("", "", "POST(\"/x\")", "body: List[Token]"),
        ),
        (
            "a form",
            DECODE,
            input("", "\t@form\n", "POST(\"/x\")", "body: Mine"),
        ),
        (
            "a query",
            DECODE,
            input("", "", "GET(\"/x\")", "query: Mine"),
        ),
        (
            "a path",
            DECODE,
            input("", "", "GET(\"/x/:t\")", "t: Token"),
        ),
        (
            "a header",
            DECODE,
            input(named, "", "GET(\"/x\")", "headers: Named"),
        ),
        (
            "a cookie",
            DECODE,
            input("", "", "GET(\"/x\")", "cookies: Mine"),
        ),
        (
            "an actor's identity",
            "bynk.actor.identity_not_sealed",
            opaque(
                "actor User { auth = Bearer(secret = \"S\"), identity = Token }",
                "true",
            ),
        ),
    ]);
}

#[test]
fn a_page_built_in_a_function_takes_no_text_as_code() {
    const CODE: &str = "bynk.template.placeholder_in_code_attribute";
    assert_refused(vec![
        (
            "a link",
            "bynk.template.context_type",
            page(r#"html"<a href=\"\(text)\">x</a>""#),
        ),
        (
            "an event handler",
            CODE,
            page(r#"html"<a onclick=\"\(text)\">x</a>""#),
        ),
        (
            "`srcdoc`",
            CODE,
            page(r#"html"<iframe srcdoc=\"\(text)\"></iframe>""#),
        ),
        (
            "a script",
            "bynk.template.placeholder_in_script",
            page(r#"html"<script>var a = \(text)</script>""#),
        ),
        (
            "a style sheet",
            "bynk.template.placeholder_in_style",
            page(r#"html"<style>\(text)</style>""#),
        ),
        (
            "a tag name",
            "bynk.template.placeholder_position",
            page(r#"html"<\(text)>x""#),
        ),
        (
            "an attribute with no quotes",
            "bynk.template.unquoted_attribute",
            page(r#"html"<a title=\(text)>x</a>""#),
        ),
        (
            "`Html.of`",
            "bynk.html.no_constructor",
            page("Html.of(text)"),
        ),
        (
            "`Html.unsafe` with a reason that is not written there",
            "bynk.html.unsafe_reason_not_literal",
            page("Html.unsafe(text, text)"),
        ),
    ]);
}

#[test]
fn an_answer_to_one_caller_is_never_cached_for_all() {
    const PUBLIC: &str = "bynk.http.cache_public_authenticated";
    let ok = r#"Ok("x")"#;
    let either = "match who { User(_) => Ok(\"x\"), Visitor => Ok(\"y\") }";
    assert_refused(vec![
        (
            "an actor on the handler",
            PUBLIC,
            cached("", " by User", ok),
        ),
        (
            "an actor on the service",
            PUBLIC,
            cached(" by User", "", ok),
        ),
        ("a refined actor", PUBLIC, cached("", " by Admin", ok)),
        (
            "a sum with `Visitor`",
            PUBLIC,
            cached("", " by who: User | Visitor", either),
        ),
        (
            "a sum on the service",
            PUBLIC,
            cached(" by who: User | Visitor", "", either),
        ),
    ]);
}
