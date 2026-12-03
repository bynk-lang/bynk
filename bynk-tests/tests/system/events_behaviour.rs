//! Events track, slice 0 (spine #936) — behavioural (runtime) tests for the
//! emit/subscribe loop on the Bundle/node target.
//!
//! The e2e goldens and `tsc --strict` prove the emitted shape is *type-safe*;
//! neither proves a publisher's `Events.emit` actually *reaches* a subscriber's
//! `on event` handler at runtime, nor that release-at-commit (the retired events track's §3.0)
//! really does suppress delivery when the emitting handler throws. This file
//! composes a real two-context project and runs it under node, observing the
//! subscriber's own side effect (a `Logger.info` call, captured via stdout)
//! as the only honest way to tell "was this actually delivered."
//!
//! Two scenarios in one driver:
//! - `markPaid`, a plain service, emits and completes normally — the
//!   subscriber must run exactly once.
//! - `bumpLedger` calls an agent (`Ledger`) whose handler emits *then* writes
//!   a `Cell` that violates a declared invariant — `commitState` throws before
//!   the flush is ever reached, so the subscriber must **not** run for that
//!   call. This is the edge the design explicitly promises (the retired events track's §3.0 in `design/archive/retired-tracks.md`,
//!   "an aborted handler emits nothing") and the one a golden diff or a type
//!   check cannot tell apart from a bug that flushes unconditionally.
//!
//! Skips loudly without `tsc`+`node`; `BYNK_REQUIRE_TSC=1` turns the skip into
//! a failure (CI), matching every other toolchain-driving test in this suite.

use bynk_driver::project::BuildTarget;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

const REQUIRE_ENV: &str = "BYNK_REQUIRE_TSC";

fn base_command(program: &str) -> Command {
    if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(program);
        c
    } else {
        Command::new(program)
    }
}

fn tool_exists(name: &str) -> bool {
    let finder = if cfg!(windows) { "where" } else { "which" };
    Command::new(finder)
        .arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn discover_tsc() -> Option<(String, Vec<String>)> {
    if tool_exists("tsc") {
        return Some(("tsc".to_string(), vec![]));
    }
    if tool_exists("npx") {
        return Some((
            "npx".to_string(),
            vec![
                "--yes".to_string(),
                "-p".to_string(),
                format!("typescript@{}", bynk_emit::TYPESCRIPT_MAJOR_TESTED),
                "tsc".to_string(),
            ],
        ));
    }
    None
}

fn run(program: &str, prefix: &[String], args: &[&str], cwd: &Path) -> (bool, String) {
    let mut cmd = base_command(program);
    for p in prefix {
        cmd.arg(p);
    }
    for a in args {
        cmd.arg(a);
    }
    cmd.current_dir(cwd);
    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) => return (false, format!("could not launch {program}: {e}")),
    };
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

const TSCONFIG_JSON: &str = r#"{
  "compilerOptions": {
    "target": "ES2022",
    "module": "NodeNext",
    "moduleResolution": "NodeNext",
    "strict": true,
    "skipLibCheck": true,
    "outDir": "js",
    "rootDir": ".",
    "lib": ["ES2022", "DOM"]
  },
  "include": ["**/*.ts"]
}
"#;

// The publisher: a plain service (`markPaid`, the smallest shape from #939's
// own worked example) and an agent (`Ledger`) reached through a wrapping
// service (`bumpLedger`) — the transitive case, where the *handler* that
// emits is the agent's, not the caller's.
const SOURCE_ORDER: &str = r#"context commerce.order

exports transparent { PaymentConfirmed }
consumes bynk { Events }

event PaymentConfirmed = {
  orderId: String,
}

service markPaid {
  on call(orderId: String) -> Effect[()] by Caller given Events {
    Events.emit[PaymentConfirmed](PaymentConfirmed { orderId: orderId })
  }
}

agent Ledger {
  key id: String
  store total: Cell[Int] = 0

  invariant total_stays_small:
    total < 10

  on call bump(amount: Int) -> Effect[()] given Events {
    let _ <- total.update((n) => n + amount)
    do Events.emit[PaymentConfirmed](PaymentConfirmed { orderId: "ledger-event" })
  }
}

service bumpLedger {
  on call(id: String, amount: Int) -> Effect[()] by Caller {
    let ledger = Ledger(id)
    let _ <- ledger.bump(amount)
  }
}
"#;

// The subscriber: a pattern-less `from Events(E)` service (slice 0 — pattern
// refinement is slice 1) whose one observable effect is `Logger.info`, so the
// driver can tell delivery happened from the process's own stdout.
const SOURCE_NOTIFICATIONS: &str = r#"context commerce.notifications

consumes commerce.order
consumes bynk { Logger }

service OnPayment from Events(PaymentConfirmed) {
  on event(e: PaymentConfirmed) -> Effect[()] given Logger {
    Logger.info(e.orderId)
  }
}
"#;

// A second, sibling subscriber of the *same* event whose handler always
// throws (a local agent invariant, tripped unconditionally) — proving
// subscriber failure isolation (ADR 0284), not merely asserting it from
// reading the code: `discover_event_subscribers` dispatches subscribers in
// sorted order, and "commerce.audit" sorts before "commerce.notifications",
// so this throw fires *before* the sibling below it in the same generated
// switch-case — if the fix regressed to a bare `await` chain, this would
// abort `notifications`'s delivery too, and the driver's own top-level
// `markPaid` call (uncaught anywhere) would crash the whole process.
const SOURCE_AUDIT: &str = r#"context commerce.audit

consumes commerce.order
consumes bynk { Logger }

agent Breaker {
  key id: String
  store total: Cell[Int] = 0

  invariant always_zero:
    total == 0

  on call trip() -> Effect[()] {
    do total.update((n) => n + 1)
  }
}

service OnPaymentAudit from Events(PaymentConfirmed) {
  on event(e: PaymentConfirmed) -> Effect[()] given Logger {
    let _ <- Logger.info("audit-received")
    let b = Breaker("x")
    let _ <- b.trip()
    ()
  }
}
"#;

const DRIVER_TS: &str = r#"import { composeApp } from "./compose.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) throw new Error("FAIL: " + msg);
}

const app: any = composeApp();

// One emission from a plain service must reach the subscriber exactly once.
await app.order.markPaid("order-123");

// Same event type, emitted from an agent handler reached through a wrapping
// service — the transitive `__eventsDispatch` propagation case.
await app.order.bumpLedger("ledger-key", 3);

// This call violates the agent's invariant (0 + 3 + 15 = 18, not < 10):
// `commitState` throws before the flush is ever reached, so this must add
// no further delivery beyond the two above.
let threw = false;
try {
  await app.order.bumpLedger("ledger-key", 15);
} catch (e) {
  threw = true;
}
assert(threw, "the invariant-violating bump must throw");

console.log("ALL OK");
"#;

/// Compile `sources` (`(file under commerce/, text)`) to a bundle, type-check it and run `driver`
/// under node. `None` when no toolchain is available (a loud skip, or a failure under
/// `BYNK_REQUIRE_TSC`); otherwise node's combined output, after asserting that it printed `ALL OK`.
pub(super) fn run_bundle(
    label: &str,
    sources: &[(&str, &str)],
    driver: &str,
) -> Option<(String, std::path::PathBuf)> {
    let runner = match discover_tsc() {
        Some(r) => r,
        None => {
            eprintln!("\n!!! EVENTS BEHAVIOUR VERIFICATION SKIPPED !!!\nno tsc runner.\n");
            if std::env::var(REQUIRE_ENV).is_ok() {
                panic!("{REQUIRE_ENV} is set but no tsc runner was found");
            }
            return None;
        }
    };
    if !tool_exists("node") {
        eprintln!("\n!!! EVENTS BEHAVIOUR VERIFICATION SKIPPED !!!\n`node` not on PATH.\n");
        if std::env::var(REQUIRE_ENV).is_ok() {
            panic!("{REQUIRE_ENV} is set but `node` was not found");
        }
        return None;
    }

    let tmp = std::env::temp_dir().join(format!("bynk-events-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj/commerce");
    fs::create_dir_all(&proj).unwrap();
    for (file, text) in sources {
        fs::write(proj.join(file), text).unwrap();
    }

    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(tmp.join("proj")).target(BuildTarget::Bundle),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the events project to a bundle:\n{}",
            bynk_driver::render::render_project_errors(&failure.flatten())
        ),
    };

    let run_dir = tmp.join("run");
    for (path, doc) in &out.artefacts.docs {
        let target = run_dir.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, doc.text()).unwrap();
    }
    bynk_testkit::write_runtime_modules(&run_dir).unwrap();
    fs::write(run_dir.join("driver.ts"), driver).unwrap();
    fs::write(run_dir.join("tsconfig.json"), TSCONFIG_JSON).unwrap();
    fs::write(run_dir.join("package.json"), "{ \"type\": \"module\" }").unwrap();

    let (program, prefix) = &runner;
    let (ok, msg) = run(program, prefix, &["-p", "tsconfig.json"], &run_dir);
    assert!(ok, "tsc failed on the events-behaviour bundle:\n{msg}");

    let (ok, msg) = run("node", &[], &["js/driver.js"], &run_dir);
    assert!(
        ok && msg.contains("ALL OK"),
        "events-behaviour driver did not pass:\n{msg}"
    );
    Some((msg, tmp))
}

#[test]
fn bundle_events_publish_subscribe_and_abort_suppresses_delivery() {
    let Some((msg, tmp)) = run_bundle(
        "behaviour",
        &[
            ("order.bynk", SOURCE_ORDER),
            ("notifications.bynk", SOURCE_NOTIFICATIONS),
            ("audit.bynk", SOURCE_AUDIT),
        ],
        DRIVER_TS,
    ) else {
        return;
    };

    // The subscriber's one observable effect (`Logger.info(e.orderId)`,
    // logged via `console.log`) must appear exactly twice: once for
    // `markPaid`'s emission, once for the *successful* `bumpLedger` call —
    // and must NOT appear a third time for the invariant-violating call,
    // which is the actual assertion this test exists to make. This also
    // proves subscriber failure isolation: `commerce.audit`'s sibling
    // subscriber (dispatched first, sorted before "commerce.notifications")
    // throws on *every* delivery, so `notifications` only ever logs at all
    // if that throw was caught rather than aborting the whole dispatch.
    let delivered = msg.matches("order-123").count();
    assert_eq!(
        delivered, 1,
        "markPaid's emission must be delivered exactly once, despite the \
         throwing sibling subscriber dispatched before it:\n{msg}"
    );
    let ledger_delivered = msg.matches("ledger-event").count();
    assert_eq!(
        ledger_delivered, 1,
        "exactly one of the two bumpLedger calls must deliver (the successful one, not the \
         invariant-violating one that aborts before the flush):\n{msg}"
    );
    // The throwing subscriber must still have actually run (and thrown) for
    // every delivered emission — two (markPaid + the one successful
    // bumpLedger, nothing from the aborted bumpLedger) — otherwise the
    // isolation proof above is vacuous (it would also pass if `commerce.
    // audit` were simply never wired at all). #3898 (slice 7, D7): in process a faulting
    // subscriber is run again, up to its `retries` (3 when it sets none), so each of the two
    // deliveries runs it four times.
    let audit_ran = msg.matches("audit-received").count();
    assert_eq!(
        audit_ran, 8,
        "the throwing sibling subscriber must run, with its three retries, for every delivered \
         emission (its own throw must not stop it from starting on later deliveries either):\n{msg}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

// #3898 (slice 7, D7): two subscribers of one event that always fault, one with `delivery { retries: 2 }`
// and one with none (3 retries, the Workers default). Each handler logs a line first, so the
// output counts its runs.
const SOURCE_RETRY_ORDER: &str = r#"context commerce.order

exports transparent { Placed }
consumes bynk { Events }

event Placed = { id: String }

service place {
  on call(id: String) -> Effect[()] by Caller given Events {
    Events.emit[Placed](Placed { id: id })
  }
}
"#;

const SOURCE_RETRY_SUBSCRIBERS: &str = r#"context commerce.subscribers

consumes commerce.order
consumes bynk { Logger }

agent Breaker {
  key id: String
  store total: Cell[Int] = 0

  invariant always_zero:
    total == 0

  on call trip() -> Effect[()] {
    do total.update((n) => n + 1)
  }
}

service OnPlacedTuned from Events(Placed) {
  delivery { retries: 2 }
  on event(e: Placed) -> Effect[()] given Logger {
    let _ <- Logger.info("tuned-run")
    let _ <- Breaker("x").trip()
    ()
  }
}

service OnPlacedDefault from Events(Placed) {
  on event(e: Placed) -> Effect[()] given Logger {
    let _ <- Logger.info("default-run")
    let _ <- Breaker("y").trip()
    ()
  }
}
"#;

const RETRY_DRIVER_TS: &str = r#"import { composeApp } from "./compose.js";

const app: any = composeApp();
await app.order.place("p1");
console.log("ALL OK");
"#;

#[test]
fn bundle_retries_a_faulting_subscriber_then_logs_it_dead_lettered() {
    let Some((msg, tmp)) = run_bundle(
        "retries",
        &[
            ("order.bynk", SOURCE_RETRY_ORDER),
            ("subscribers.bynk", SOURCE_RETRY_SUBSCRIBERS),
        ],
        RETRY_DRIVER_TS,
    ) else {
        return;
    };
    assert_eq!(
        msg.matches("tuned-run").count(),
        3,
        "`retries: 2` is one run and two retries:\n{msg}"
    );
    assert_eq!(
        msg.matches("default-run").count(),
        4,
        "no `delivery` section is three retries, as on Workers:\n{msg}"
    );
    assert_eq!(
        msg.matches("EventDelivery dead-lettered").count(),
        2,
        "each subscriber that kept faulting is logged as dead-lettered, once:\n{msg}"
    );
    assert_eq!(
        msg.matches("EventDelivery faulted").count(),
        7,
        "every faulting run is logged (3 + 4):\n{msg}"
    );
    let _ = fs::remove_dir_all(&tmp);
}

// #4905: an event's field bounds hold on publish. `Placed` bounds an `Int` and a `String` field; `id`
// is plain otherwise.
const SOURCE_BOUNDED_ORDER: &str = r#"context commerce.order

exports transparent { Placed, Quoted, Listed }
consumes bynk { Events }

event Placed = { id: String, qty: Int where Positive, note: String where MaxLength(3) }

service place {
  on call(id: String, qty: Int, note: String) -> Effect[()] by Caller given Events {
    Events.emit[Placed](Placed { id: id, qty: qty, note: note })
  }
}

// An in-bound emission and then an out-of-bound one in the same handler: the handler faults at the
// second, so the first is not released either.
service placeTwo {
  on call() -> Effect[()] by Caller given Events {
    do Events.emit[Placed](Placed { id: "pair-first", qty: 1, note: "abc" })
    Events.emit[Placed](Placed { id: "pair-second", qty: 1 - 1, note: "abc" })
  }
}

type Sku = String where MinLength(2)

// The edge cases: a field named `p` (clear of the payload local), a `Decimal`, a `Matches`
// pattern with a backslash, and a named refined type with an inline bound on top of its own.
event Quoted = {
  p: Int where Positive,
  price: Decimal where Positive,
  code: String where Matches("[A-Z]+\\d"),
  sku: Sku where MaxLength(4),
}

// #3806: a length bound on a collection field holds on publish, counted before the event is encoded.
event Listed = { items: List[Int] where MaxLength(2) }

service listItems {
  on call(items: List[Int]) -> Effect[()] by Caller given Events {
    Events.emit[Listed](Listed { items: items })
  }
}

service quoteOk {
  on call() -> Effect[()] by Caller given Events {
    Events.emit[Quoted](Quoted { p: 1, price: 1.00d, code: "AB1", sku: "abcd" })
  }
}

service quoteBadP {
  on call() -> Effect[()] by Caller given Events {
    Events.emit[Quoted](Quoted { p: 1 - 1, price: 1.00d, code: "AB1", sku: "abcd" })
  }
}

service quoteBadPrice {
  on call() -> Effect[()] by Caller given Events {
    Events.emit[Quoted](Quoted { p: 1, price: 0.00d - 1.00d, code: "AB1", sku: "abcd" })
  }
}

service quoteBadCode {
  on call() -> Effect[()] by Caller given Events {
    Events.emit[Quoted](Quoted { p: 1, price: 1.00d, code: "\("ab")1", sku: "abcd" })
  }
}

service quoteBadSku {
  on call(sku: Sku) -> Effect[()] by Caller given Events {
    Events.emit[Quoted](Quoted { p: 1, price: 1.00d, code: "AB1", sku: sku })
  }
}
"#;

const SOURCE_BOUNDED_SUBSCRIBER: &str = r#"context commerce.subscribers

consumes commerce.order
consumes bynk { Logger }

service OnPlaced from Events(Placed) {
  on event(e: Placed) -> Effect[()] given Logger {
    Logger.info("got:\(e.id)")
  }
}

service OnListed from Events(Listed) {
  on event(e: Listed) -> Effect[()] given Logger {
    Logger.info("listed:\(e.items.length())")
  }
}

service OnQuoted from Events(Quoted) {
  on event(e: Quoted) -> Effect[()] given Logger {
    Logger.info("quoted:\(e.code)")
  }
}
"#;

const BOUNDED_DRIVER_TS: &str = r#"import { composeApp } from "./compose.js";

function assert(cond: boolean, msg: string): void {
  if (!cond) throw new Error("FAIL: " + msg);
}

const app: any = composeApp();

// Inside both bounds: published and delivered.
await app.order.place("ok", 1, "abc");

// Outside a bound: the publishing handler throws a RefinementViolation, and nothing is delivered.
async function refused(id: string, qty: number, note: string): Promise<any> {
  try {
    await app.order.place(id, qty, note);
  } catch (e) {
    return e;
  }
  return null;
}

const zero: any = await refused("bad-qty", 0, "abc");
assert(zero !== null, "a non-positive qty must refuse the publish");
assert(zero.kind === "RefinementViolation", "the fault carries the decode's kind");
assert(zero.violation.field === "qty", "the fault names the field");
assert(zero.violation.rule.tag === "Positive", "the fault carries the rule tag");
assert(zero.violation.value === 0, "the fault carries the offending value");

const long: any = await refused("bad-note", 1, "abcd");
assert(long !== null, "an over-long note must refuse the publish");
assert(long.violation.field === "note", "the fault names the field");

// Two emissions in one handler, the second out of bound: the handler faults and neither is released.
const pair: any = await (async () => {
  try {
    await app.order.placeTwo();
  } catch (e) {
    return e;
  }
  return null;
})();
assert(pair !== null, "the second, out-of-bound emission must fault the handler");
assert(pair.violation.field === "qty", "the pair's fault names the field");

// The edge cases: each bad emission is refused with the right field and rule; the good one passes.
async function quote(name: string, ...args: any[]): Promise<any> {
  try {
    await app.order[name](...args);
  } catch (e) {
    return e;
  }
  return null;
}
assert((await quote("quoteOk")) === null, "an in-bound Quoted must be published");
const badP: any = await quote("quoteBadP");
assert(badP !== null && badP.violation.field === "p", "a field named `p` is checked, not shadowed");
const badPrice: any = await quote("quoteBadPrice");
assert(badPrice !== null && badPrice.violation.field === "price", "a negative Decimal is refused");
assert(typeof badPrice.violation.value === "string", "a Decimal violation reports its canonical text");
const badCode: any = await quote("quoteBadCode");
assert(badCode !== null && badCode.violation.field === "code", "a Matches miss is refused");
assert(badCode.message.includes("must match /[A-Z]+\\d/"), "the message is escaped once: " + badCode.message);
const badSku: any = await quote("quoteBadSku", "abcde");
assert(badSku !== null && badSku.violation.field === "sku", "an inline bound on a named refined type is checked");

// A collection field's length bound: two items publish, three are refused with the count's rule.
assert((await quote("listItems", [1, 2])) === null, "a list inside its bound is published");
const bigList: any = await quote("listItems", [1, 2, 3]);
assert(bigList !== null && bigList.violation.field === "items", "a list past its bound is refused");
assert(bigList.violation.rule.tag === "MaxLength", "the fault carries the length rule");
assert(bigList.message.includes("at most 2 elements"), "the message says what was counted: " + bigList.message);

console.log("ALL OK");
"#;

#[test]
fn bundle_an_event_field_bound_holds_on_publish() {
    let Some((msg, tmp)) = run_bundle(
        "bounded",
        &[
            ("order.bynk", SOURCE_BOUNDED_ORDER),
            ("subscribers.bynk", SOURCE_BOUNDED_SUBSCRIBER),
        ],
        BOUNDED_DRIVER_TS,
    ) else {
        return;
    };
    assert_eq!(
        msg.matches("got:ok").count(),
        1,
        "the in-bound event is delivered once:\n{msg}"
    );
    assert_eq!(
        msg.matches("got:pair").count(),
        0,
        "an in-bound emission followed by an out-of-bound one in the same handler publishes \
         neither (release at commit):\n{msg}"
    );
    assert_eq!(
        msg.matches("quoted:").count(),
        1,
        "only the in-bound Quoted is delivered:\n{msg}"
    );
    assert_eq!(
        msg.matches("listed:2").count(),
        1,
        "only the in-bound Listed is delivered:\n{msg}"
    );
    assert_eq!(
        msg.matches("listed:3").count(),
        0,
        "an over-bound Listed is never delivered:\n{msg}"
    );
    assert_eq!(
        msg.matches("got:bad").count(),
        0,
        "an out-of-bound event is never delivered, so an in-process subscriber does not see it:\n{msg}"
    );
    let _ = fs::remove_dir_all(&tmp);
}

/// On Workers the same check runs before the payload is encoded for the fan-out, so a bad event
/// never reaches the Durable Object. This reads the emitted publisher: in the one `__events.push`
/// the check precedes the serialiser call.
#[test]
fn workers_the_publisher_checks_the_bounds_before_encoding() {
    let tmp = std::env::temp_dir().join(format!(
        "bynk-events-bounded-workers-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    let proj = tmp.join("proj/commerce");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("order.bynk"), SOURCE_BOUNDED_ORDER).unwrap();
    fs::write(proj.join("subscribers.bynk"), SOURCE_BOUNDED_SUBSCRIBER).unwrap();
    let out = match bynk_driver::project::compile_project(
        &bynk_testkit::compile_options_single(tmp.join("proj")).target(BuildTarget::Workers),
    ) {
        Ok(o) => o,
        Err(failure) => panic!(
            "compile the bounded events project to workers:\n{}",
            bynk_driver::render::render_project_errors(&failure.flatten())
        ),
    };
    let publisher = out
        .artefacts
        .docs
        .iter()
        .find(|(path, _)| path.ends_with("commerce-order/handlers.ts"))
        .map(|(_, doc)| doc.text().to_string())
        .unwrap_or_else(|| panic!("no commerce-order handlers.ts in the workers output"));
    let push = publisher
        .find("__events.push")
        .expect("the publisher buffers the event");
    // The serialiser's argument is the checked payload: `__serialise_Placed((() => { … return
    // __p; })())`, so the check runs first and a bad event is never encoded.
    let encode = publisher[push..]
        .find("__serialise_Placed((() => {")
        .map(|i| i + push)
        .expect("the encoded payload is the checked one");
    let check = publisher[encode..]
        .find("globalThis.Object.assign")
        .map(|i| i + encode)
        .expect("the bound check is the encoder's argument");
    let returned = publisher[check..]
        .find("return __p;")
        .map(|i| i + check)
        .expect("the checked payload is what is returned");
    let envelope = publisher[push..]
        .find("envelope:")
        .map(|i| i + push)
        .unwrap();
    assert!(
        encode < check && check < returned && returned < envelope,
        "the bound check must run inside the encoder's argument:\n{publisher}"
    );
    assert!(publisher.contains("must be positive"), "{publisher}");
    // An event built inline is labelled as an event, as one built elsewhere and emitted is (#4921).
    assert!(
        publisher.contains("bynk: event Placed: field `qty`"),
        "{publisher}"
    );
    let _ = fs::remove_dir_all(&tmp);
}
