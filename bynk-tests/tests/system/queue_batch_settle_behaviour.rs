//! A signed `on batch` consumer's settlement, run: when one `settle` fails part way through the
//! batch, the claims already confirmed stay held and only the rest are released
//! (queue-batch-handler track, #3882, slice 3).
//!
//! A signed consumer keeps a message's id for the replay window by confirming its claim
//! (`settle(true)`) as it acknowledges the message, and releases the claim (`settle(false)`) when
//! the message is not handled, so the platform's redelivery is admitted again. If the settle loop
//! fails after confirming some messages, releasing those claims too would let a replay of them be
//! admitted and handled a second time. This compiles a real signed `on batch` consumer, runs its
//! `queue()` entry under `node` with an admission whose second `settle(true)` throws, and holds
//! the settlements to exactly that.
//!
//! Skips loudly without `node`; `BYNK_REQUIRE_TSC=1` turns the skip into a failure, as the other
//! Node-driven suites do.

#[path = "../require/mod.rs"]
mod require;
#[path = "../tools/mod.rs"]
mod tools;

use std::fs;
use std::process::Command;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

const SOURCE: &str = r#"context ops.rollup

consumes bynk.cloudflare { Queued, BatchResult }

actor Legacy { auth = Foreign(secret = "LEGACY_QUEUE_KEY") }

type PageView = { path: String }

service legacy from queue("legacy-views") {
  delivery { deadLetter: None }

  on batch(items: List[Queued[PageView]]) -> Effect[BatchResult] by Legacy {
    BatchResult {}
  }
}
"#;

/// The runtime's admission is replaced by one the script controls; everything else of the runtime
/// is the real module, so the generated entry runs as it would.
const ADMISSION: &str = r#"import * as real from "./queue_admit.real.js";
export * from "./queue_admit.real.js";
export const __bynkQueueAdmit = async (body) => globalThis.__admit(body);
"#;

const SCRIPT: &str = r#"import assert from "node:assert/strict";
import worker from "./workers/ops-rollup/index.js";

const log = [];
let settles = 0;
// Message `n`'s admission: the body is the message, and its `settle` is logged. The second
// `settle(true)` of the batch fails, as a failed write to the replay window would.
globalThis.__admit = async (body) => ({
  ok: true,
  body: body.view,
  from: "Legacy",
  settle: async (handled) => {
    log.push(`${body.n}:settle(${handled})`);
    if (handled && ++settles === 2) throw new Error("the replay window write failed");
  },
});
const message = (n) => ({
  body: { n, view: { path: `/p${n}` } },
  attempts: 1,
  timestamp: new Date(0),
  ack: () => log.push(`${n}:ack`),
  retry: () => log.push(`${n}:retry`),
});
const batch = {
  queue: "legacy-views",
  messages: [0, 1, 2].map(message),
  retryAll: () => log.push("retryAll"),
  ackAll: () => log.push("ackAll"),
};
const error = console.error;
console.error = () => {};
await worker.queue(batch, {}, { waitUntil: (p) => p.catch(() => {}) });
console.error = error;

// Message 0 was confirmed and acknowledged: its claim is never released. Message 1's confirmation
// failed, so its claim and message 2's, which the loop never reached, are released; the batch is
// then retried, which the acknowledged message does not follow.
assert.deepEqual(log, [
  "0:settle(true)", "0:ack",
  "1:settle(true)",
  "1:settle(false)", "2:settle(false)",
  "retryAll",
]);
console.log("queue batch settle ok");
"#;

#[test]
fn a_failed_settle_releases_only_the_claims_the_loop_had_not_reached() {
    if !tools::tool_exists("node")
        && tools::skip(
            "QUEUE BATCH SETTLE",
            require::is_required(REQUIRE_ENV),
            REQUIRE_ENV,
            "`node` is not on PATH",
        )
    {
        return;
    }
    let tmp = std::env::temp_dir().join(format!("bynk-queue-batch-settle-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj");
    fs::create_dir_all(proj.join("ops")).unwrap();
    fs::write(proj.join("ops/rollup.bynk"), SOURCE).unwrap();

    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(&proj)
            .target(bynk_driver::project::BuildTarget::Workers),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the batch consumer:\n{}",
            bynk_driver::render::render_project_errors(&failure.flatten())
        ),
    };
    let out = bynk_driver::strip::strip_project_to_js(out).expect("the project strips to JS");
    let js = tmp.join("out");
    bynk_driver::write_output(&out, &js).unwrap();

    let runtime = js.join("__bynk_runtime");
    fs::rename(
        runtime.join("queue_admit.js"),
        runtime.join("queue_admit.real.js"),
    )
    .unwrap();
    fs::write(runtime.join("queue_admit.js"), ADMISSION).unwrap();
    fs::write(js.join("check.mjs"), SCRIPT).unwrap();

    let run = Command::new("node")
        .arg("check.mjs")
        .current_dir(&js)
        .output()
        .expect("run node");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        run.status.success() && text.contains("queue batch settle ok"),
        "{text}"
    );
    let _ = fs::remove_dir_all(&tmp);
}
