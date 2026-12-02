//! Queue-batch-handler track (#3882, slice 3): a `[deploy.workers]` group's member carries the
//! batch route.
//!
//! A group's dispatcher hands a batch to the member consuming its queue, and the member's own
//! `queue` entry is the one every Worker has, so an `on batch` member gets the same route a
//! single-context Worker does. The positive corpus pins that route for a single context
//! (`4837_queue_batch_handler`); this builds a group with an `on batch` member and an `on message`
//! member and holds the entries to their shape.

use std::fs;
use std::path::PathBuf;

const MANIFEST: &str = r#"[project]
name = "queue-batch-worker-group"
version = "0.1.0"

[paths]
include = ["src"]

[deploy.workers.queues]
contexts = ["ops.rollup", "ops.mailer"]
"#;

const ROLLUP: &str = r#"context ops.rollup

consumes bynk.cloudflare { Queued, BatchResult }

type PageView = { path: String }

service rollup from queue("page-views") {
  delivery { batchSize: 50, deadLetter: None }

  on batch(items: List[Queued[PageView]]) -> Effect[BatchResult] by Producer {
    BatchResult {}
  }
}
"#;

const MAILER: &str = r#"context ops.mailer

type Mail = { to: String }

service mailer from queue("outbound-mail") {
  delivery { deadLetter: None }

  on message(mail: Mail) -> Effect[QueueResult] by Producer {
    Ack
  }
}
"#;

#[test]
fn a_worker_group_member_carries_the_batch_route_and_the_dispatcher_reaches_it() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("queue-batch-worker-group");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/ops")).unwrap();
    fs::write(root.join("bynk.toml"), MANIFEST).unwrap();
    fs::write(root.join("src/ops/rollup.bynk"), ROLLUP).unwrap();
    fs::write(root.join("src/ops/mailer.bynk"), MAILER).unwrap();
    let out =
        super::e2e::compile_fixture_with(&root, bynk_driver::project::BuildTarget::Workers, None)
            .unwrap_or_else(|f| panic!("the group does not compile: {:?}", f.flatten()));
    let _ = fs::remove_dir_all(&root);
    let text = |name: &str| {
        out.artefacts
            .docs
            .iter()
            .find(|(path, _)| path.ends_with(name))
            .map(|(_, doc)| doc.text())
            .unwrap_or_else(|| panic!("no emitted {name}"))
    };

    // The member that consumes with `on batch`: the phase-1 decode, one handler call over the
    // list, the handles checked against this invocation, and every message settled.
    let member = text("workers/queues/ops-rollup.index.ts");
    for expected in [
        "const __brand = {};",
        "handle: { __brand: __brand, i: __at.length }",
        "if (__items.length === 0) return;",
        "const result = await surface.queue_rollup_0(__items as never);",
        "const __retry = __bynkBatchRetries(result.retry, __brand, __at.length);",
        "if (__retry.size === 0) batch.ackAll();",
        "batch.retryAll();",
    ] {
        assert!(
            member.contains(expected),
            "the batch member lacks `{expected}`:\n{member}"
        );
    }

    // The member that consumes with `on message` keeps its per-message loop.
    let mailer = text("workers/queues/ops-mailer.index.ts");
    assert!(!mailer.contains("__bynkBatchRetries"), "{mailer}");
    assert!(
        mailer.contains("for (const msg of batch.messages)"),
        "{mailer}"
    );

    // The dispatcher routes each queue to the member consuming it, whichever kind of handler.
    let dispatcher = text("workers/queues/index.ts");
    for expected in [
        "case \"page-views\":\n          return __m0.queue(batch as never",
        "case \"outbound-mail\":\n          return __m1.queue(batch as never",
    ] {
        assert!(
            dispatcher.contains(expected),
            "the dispatcher lacks `{expected}`:\n{dispatcher}"
        );
    }
}
