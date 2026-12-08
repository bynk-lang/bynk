//! #5191: a build that reads no lock (`SchemaLock::Off`: standard input, in-memory and fixture builds)
//! checks a typed seed against the agent as it is declared now, and emits it exactly as a build with a
//! lock does: a variant tagged under its discriminator, a `store Map` as the object of its entries.

use bynk_check::project_model::BuildTarget;

const CONTEXT: &str = r#"context shop

@discriminator("type")
type Status =
  | Active
  | Paid(amount: Int)

agent Cart {
  key id: String

  store status: Cell[Status] = Active
  store qty: Map[String, Int]

  on call ping() -> Effect[Int] {
    1
  }
}
"#;

const SUITE: &str = r#"suite shop

case "seeded without a lock" {
  seed Cart("a") at 1 {
    status: Paid { amount: 3 },
    qty: Map.of([{ key: "x", value: 2 }])
  }
  seed Cart("b") at 1 {
    status: Active,
    qty: Map.empty()
  }
  expect true
}
"#;

fn emitted() -> String {
    let out = match bynk_driver::project::compile_files_in_memory(
        &[("shop.bynk", CONTEXT), ("tests/shop.bynk", SUITE)],
        BuildTarget::Bundle,
        Default::default(),
        true,
    ) {
        Ok(out) => out,
        Err(failure) => panic!(
            "a typed seed in a build with no lock should compile, got:\n{}",
            failure
                .flatten()
                .iter()
                .map(|e| format!("{}: {}\n", e.category, e.message))
                .collect::<String>()
        ),
    };
    out.artefacts
        .docs
        .values()
        .map(|d| d.text())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_seed_in_a_build_with_no_lock_is_emitted_as_the_stored_json() {
    let text = emitted();
    assert!(
        text.contains(r#"status: { type: "Paid", amount: 3 }"#),
        "a variant is tagged under the sum's discriminator:\n{text}"
    );
    assert!(
        text.contains(r#"status: { type: "Active" }"#),
        "a bare variant is tagged too:\n{text}"
    );
    assert!(
        text.contains("qty: { x: 2 }"),
        "a `store Map` is the object of its entries:\n{text}"
    );
}
