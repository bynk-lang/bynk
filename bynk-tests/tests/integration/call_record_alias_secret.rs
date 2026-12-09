//! #5259: the TypeScript alias of an operation's call record (`__Cap_op_Call`) leaves a `Secret` out
//! exactly as the checker's record does, whether or not the unit also consumes `Secrets` (which brings
//! the `bynk` type names into the alias's scope).

use bynk_check::project_model::BuildTarget;

const CONTEXT: &str = r#"context demo.shop

consumes bynk { Secret, Secrets }

capability Vault {
  fn open(token: Secret) -> Effect[()]
  fn charge(amount: Int, token: Secret, note: String) -> Effect[()]
}

fn probe() -> Effect[Bool] given Secrets {
  let found <- Secrets.get("VAULT_TOKEN")
  match found {
    Some(_) => Effect.pure(true)
    None => Effect.pure(false)
  }
}
"#;

const SUITE: &str = r#"suite demo.shop

case "the record leaves the secret out" {
  expect Vault.open called 0 times with true
  expect Vault.charge called 0 times with amount == 7 && note == "gift"
}
"#;

#[test]
fn the_alias_omits_a_secret_when_the_unit_also_consumes_secrets() {
    let out = match bynk_driver::project::compile_files_in_memory(
        &[("demo/shop.bynk", CONTEXT), ("tests/shop.bynk", SUITE)],
        BuildTarget::Bundle,
        Default::default(),
        true,
    ) {
        Ok(out) => out,
        Err(failure) => panic!(
            "should compile, got:\n{}",
            failure
                .flatten()
                .iter()
                .map(|e| format!("{}: {}\n", e.category, e.message))
                .collect::<String>()
        ),
    };
    let text = out
        .artefacts
        .docs
        .values()
        .map(|d| d.text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains("type __Vault_open_Call = {};"),
        "a secret-only operation's record is empty:\n{text}"
    );
    assert!(
        text.contains("type __Vault_charge_Call = { amount: number; note: string };"),
        "the record keeps every argument but the secret:\n{text}"
    );
}
