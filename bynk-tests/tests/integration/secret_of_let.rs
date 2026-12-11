//! #5399: `bynk.secret.literal_in_source` follows an immutable `let` back to a string literal, a
//! `const`, or text built only of those, so `let token = "ghp_…"` then `Secret.of(token)` is refused
//! like `Secret.of("ghp_…")`. A call, a parameter, a decoded value, a shadowed name and anything
//! effect-bound stays allowed, and so does a test case.

use bynk_check::project_model::BuildTarget;

const CODE: &str = "bynk.secret.literal_in_source";

/// The diagnostics of `context demo.vault` with `body` after its header, or none when it compiles.
fn errors_of(body: &str) -> Vec<(String, String)> {
    let source = format!(
        "context demo.vault\n\nconsumes bynk {{ Secret, Secrets }}\n\nconst TOKEN: String = \"ghs_live\"\n\n{body}\n"
    );
    match bynk_driver::project::compile_files_in_memory(
        &[("demo/vault.bynk", source.as_str())],
        BuildTarget::Bundle,
        Default::default(),
        true,
    ) {
        Ok(_) => Vec::new(),
        Err(failure) => failure
            .flatten()
            .iter()
            .map(|e| (e.category.to_string(), e.message.to_string()))
            .collect(),
    }
}

fn refused(body: &str) -> String {
    let errors = errors_of(body);
    assert_eq!(
        errors.iter().filter(|(c, _)| c == CODE).count(),
        1,
        "expected exactly one {CODE}, got {errors:?}\n{body}"
    );
    errors.into_iter().find(|(c, _)| c == CODE).unwrap().1
}

fn accepted(body: &str) {
    let errors = errors_of(body);
    assert!(errors.is_empty(), "should compile, got {errors:?}\n{body}");
}

#[test]
fn a_let_bound_to_a_literal_is_refused() {
    let said = refused("fn token() -> Secret {\n  let t = \"ghp_live\"\n  Secret.of(t)\n}");
    assert!(
        said.contains("`t`, which is bound to a string literal"),
        "the message names the binding: {said}"
    );
}

#[test]
fn a_let_bound_to_a_const_is_refused() {
    let said = refused("fn token() -> Secret {\n  let t = TOKEN\n  Secret.of(t)\n}");
    assert!(said.contains("the constant `TOKEN`"), "{said}");
}

#[test]
fn a_let_bound_to_text_of_only_literals_and_consts_is_refused() {
    refused("fn token() -> Secret {\n  let t = \"ghp_\\(TOKEN)\"\n  Secret.of(t)\n}");
    refused("fn token() -> Secret {\n  let t = (\"ghp_\")\n  Secret.of(t)\n}");
}

#[test]
fn an_interpolation_through_a_let_is_refused() {
    refused("fn token() -> Secret {\n  let t = \"ghp\"\n  Secret.of(\"\\(t)_live\")\n}");
}

#[test]
fn a_chain_of_lets_is_followed() {
    let said = refused("fn token() -> Secret {\n  let a = \"ghp\"\n  let b = a\n  Secret.of(b)\n}");
    assert!(said.contains("`b`") && said.contains("`a`"), "{said}");
}

#[test]
fn a_let_in_an_enclosing_block_is_followed() {
    refused(
        "fn token(raw: String, on: Bool) -> Secret {\n  let t = \"ghp\"\n  if on {\n    Secret.of(t)\n  } else {\n    Secret.of(raw)\n  }\n}",
    );
}

#[test]
fn a_handler_body_is_checked_like_a_fn() {
    refused(
        "agent Vault {\n  key id: String\n  store n: Cell[Int]\n\n  on call open() -> Effect[Int] {\n    let t = \"ghp\"\n    let s = Secret.of(t)\n    Effect.pure(s.reveal().length())\n  }\n}",
    );
}

#[test]
fn a_let_bound_to_a_call_is_allowed() {
    accepted(
        "fn raw() -> String { \"x\" }\n\nfn token() -> Secret {\n  let t = raw()\n  Secret.of(t)\n}",
    );
}

#[test]
fn a_parameter_is_allowed() {
    accepted("fn token(raw: String) -> Secret {\n  Secret.of(raw)\n}");
}

#[test]
fn text_with_a_computed_part_is_allowed() {
    accepted("fn token(raw: String) -> Secret {\n  let t = \"ghp_\\(raw)\"\n  Secret.of(t)\n}");
}

#[test]
fn a_value_read_with_an_effect_bind_is_allowed() {
    accepted(
        "fn token() -> Effect[Option[Secret]] given Secrets {\n  let found <- Secrets.get(\"VAULT_TOKEN\")\n  Effect.pure(found)\n}\n\nfn wrapped(raw: String) -> Effect[Secret] {\n  let t <- Effect.pure(raw)\n  Effect.pure(Secret.of(t))\n}",
    );
}

#[test]
fn a_later_let_that_shadows_a_literal_is_not_followed() {
    accepted(
        "fn token(raw: String) -> Secret {\n  let t = \"ghp\"\n  let t = raw\n  Secret.of(t)\n}",
    );
}

#[test]
fn a_literal_let_that_shadows_a_computed_one_is_followed() {
    refused(
        "fn token(raw: String) -> Secret {\n  let t = raw\n  let t = \"ghp\"\n  Secret.of(t)\n}",
    );
}

#[test]
fn a_parameter_that_shadows_a_literal_let_is_not_followed() {
    accepted(
        "fn token(raw: String) -> Secret {\n  let t = \"ghp\"\n  let make = (t: String) => Secret.of(t)\n  make(raw)\n}",
    );
}

#[test]
fn an_inner_let_does_not_leak_out_of_its_block() {
    accepted(
        "fn token(raw: String, on: Bool) -> Secret {\n  let t = raw\n  let u = if on {\n    let t = \"ghp\"\n    t\n  } else {\n    raw\n  }\n  Secret.of(t)\n}",
    );
}

#[test]
fn a_literal_let_in_a_test_case_is_allowed() {
    let context = "context demo.vault\n\nconsumes bynk { Secret }\n\nfn token(raw: String) -> Secret {\n  Secret.of(raw)\n}\n";
    let suite = "suite demo.vault\n\ncase \"a test may write a secret\" {\n  let t = \"ghp_test\"\n  let s = Secret.of(t)\n  expect s.reveal() == \"ghp_test\"\n}\n";
    let result = bynk_driver::project::compile_files_in_memory(
        &[("demo/vault.bynk", context), ("tests/vault.bynk", suite)],
        BuildTarget::Bundle,
        Default::default(),
        true,
    );
    if let Err(failure) = result {
        let errors: Vec<String> = failure
            .flatten()
            .iter()
            .map(|e| format!("{}: {}", e.category, e.message))
            .collect();
        assert!(
            !errors.iter().any(|e| e.starts_with(CODE)),
            "a test case may write a secret: {errors:?}"
        );
    }
}

#[test]
fn a_let_that_shadows_a_const_is_the_local() {
    // The local is a literal: one refusal, naming the binding and not the constant.
    let said = refused("fn token() -> Secret {\n  let TOKEN = \"ghp\"\n  Secret.of(TOKEN)\n}");
    assert!(
        said.contains("`TOKEN`, which is bound to a string literal"),
        "{said}"
    );
    // The local is computed: the name is no longer the constant, so it is allowed.
    accepted("fn token(raw: String) -> Secret {\n  let TOKEN = raw\n  Secret.of(TOKEN)\n}");
}

#[test]
fn a_const_and_a_direct_literal_are_still_refused() {
    refused("fn token() -> Secret {\n  Secret.of(TOKEN)\n}");
    refused("fn token() -> Secret {\n  Secret.of(\"ghp\")\n}");
}
