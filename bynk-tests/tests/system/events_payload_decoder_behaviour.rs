//! Events track (spine #936), issues #972 and #973, carried to the event queue (#3898 slice 8).
//!
//! A subscriber's Worker decodes an event payload with a decoder it generates for the event type
//! (`handlers.__deserialise_<Event>`), which its event-queue entry hands to the runtime: a message the
//! decoder refuses is dead-lettered and never reaches the handler. This test runs that decoder, from
//! the emitted JavaScript, on Node:
//!
//! - a well-formed payload decodes and a malformed one (a wrong field type) is a structural mismatch;
//! - the envelope validator the runtime applies to every message refuses a malformed envelope;
//! - a subscriber's own regenerated codec falls back to a consumed event's declared field default when
//!   the key is absent (#972), and a missing field with no default is still a mismatch.
//!
//! It replaced `events_boundary_workerd`, which sent HTTP requests to the legacy `/_bynk/event/` route
//! on a real `workerd`. That route is gone, and a queue message cannot be delivered to `wrangler dev`,
//! so the decoders are driven directly; the verification, claim and dead-letter steps of the queue
//! entry are covered by the runtime's event-queue tests and the `system` tier's event cases.
//!
//! Skips loudly when `node` is unavailable; `BYNK_REQUIRE_TSC=1` turns the skip into a failure.

use bynk_driver::project::BuildTarget;
use std::fs;
use std::process::Command;

#[path = "../require/mod.rs"]
mod require;

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

fn skip(reason: &str) -> bool {
    eprintln!("\n!!! EVENTS PAYLOAD DECODER SKIPPED !!!\n{reason}\n");
    if require::is_required(REQUIRE_ENV) {
        panic!("{REQUIRE_ENV} is set but {reason}");
    }
    true
}

const ORDER_SOURCE: &str = r#"context commerce.order

exports transparent { PaymentConfirmed }

event PaymentConfirmed = {
  orderId: String,
  region: String = "domestic",
}
"#;

const NOTIFICATIONS_SOURCE: &str = r#"context commerce.notifications

consumes commerce.order

service OnPayment from Events(PaymentConfirmed) {
  on event(e: PaymentConfirmed) -> Effect[()] {
    Effect.pure(())
  }
}
"#;

const DRIVER_MJS: &str = r#"import * as handlers from "./workers/commerce-notifications/handlers.js";
import { __deserialiseEventEnvelope } from "./__bynk_runtime/boundary.js";

function assert(cond, msg) {
  if (!cond) throw new Error(`assertion failed: ${msg}`);
}
const decode = (payload) => handlers.__deserialise_PaymentConfirmed(payload, "$.payload");

// A well-formed payload decodes.
const ok = decode({ orderId: "o1", region: "intl" });
assert(ok.tag === "Ok" && ok.value.region === "intl", "a well-formed payload decodes");

// (#972) The wire event's `region` key is absent: the subscriber's own decoder falls back to the default.
const dflt = decode({ orderId: "o1" });
assert(dflt.tag === "Ok" && dflt.value.region === "domestic", "a missing defaulted field takes the declared default");

// A missing field with no default is still a structural mismatch, as before.
const missing = decode({ region: "intl" });
assert(missing.tag === "Err" && missing.error.kind === "StructuralMismatch", "a missing required field is refused");

// A wrong field type is a structural mismatch.
const wrong = decode({ orderId: 123 });
assert(wrong.tag === "Err" && wrong.error.kind === "StructuralMismatch", "a wrong field type is refused");

// The envelope validator the runtime applies to every message.
const goodEnvelope = { eventId: "e1", publisherId: "commerce.order", emittedAt: 1700000000000, schemaVersion: 1 };
assert(__deserialiseEventEnvelope(goodEnvelope, "$.envelope").tag === "Ok", "a well-formed envelope is accepted");
const badEnvelope = __deserialiseEventEnvelope({ ...goodEnvelope, publisherId: 7 }, "$.envelope");
assert(badEnvelope.tag === "Err", "a non-string publisherId is refused");

console.log("ALL OK");
"#;

#[test]
fn a_subscribers_payload_decoder_and_the_envelope_validator_refuse_what_they_must() {
    if which::which("node").is_err() && skip("`node` is not on PATH") {
        return;
    }
    let tmp = std::env::temp_dir().join(format!("bynk-events-decoder-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj");
    fs::create_dir_all(proj.join("commerce")).unwrap();
    fs::write(proj.join("commerce/order.bynk"), ORDER_SOURCE).unwrap();
    fs::write(
        proj.join("commerce/notifications.bynk"),
        NOTIFICATIONS_SOURCE,
    )
    .unwrap();
    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(proj.clone()).target(BuildTarget::Workers),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the project to workers:\n{}",
            bynk_driver::render::render_project_errors(&failure.flatten())
        ),
    };
    let out = bynk_driver::strip::strip_project_to_js(out).expect("the project strips to JS");
    let run_dir = tmp.join("run");
    bynk_driver::write_output(&out, &run_dir).unwrap();
    fs::write(run_dir.join("package.json"), "{ \"type\": \"module\" }").unwrap();
    fs::write(run_dir.join("driver.mjs"), DRIVER_MJS).unwrap();
    let ran = Command::new("node")
        .arg("driver.mjs")
        .current_dir(&run_dir)
        .output()
        .expect("run node");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    let _ = fs::remove_dir_all(&tmp);
    assert!(
        ran.status.success() && log.contains("ALL OK"),
        "the decoder driver must run green:\n{log}"
    );
}
