//! #2138: a remote test build (`CompileOptions::remote_tests`).
//!
//! A pipeline test, so it stays in the driver when the test-harness generation moves into
//! `bynk-emit::testgen` (1B.2a, #4028). The test module is inline so that the probes, which
//! scan whole files, skip it as they skipped it in `tests_emit.rs`.

#[cfg(test)]
mod tests {
    use crate::project::{BuildTarget, RemoteTests, compile_files_in_memory_remote};

    const API: &str = "context shop.api\n\nconsumes bynk { Clock }\n\nservice api from http {\n  on GET(\"/n\") () -> Effect[HttpResult[Int]] by Visitor {\n    Ok(1)\n  }\n}\n\nservice tick from cron {\n  on schedule(\"*/5 * * * *\") () -> Effect[Result[(), String]] {\n    Ok(())\n  }\n}\n\nservice inbox from queue(\"q\") {\n  delivery { deadLetter: None }\n  on message(n: Int) -> Effect[QueueResult] by Producer {\n    Ack\n  }\n}\n";

    fn suite(body: &str) -> String {
        format!("suite shop.api as system {{\n  case \"c\" {{\n{body}\n  }}\n}}\n")
    }

    fn build(
        body: &str,
        skip: bool,
    ) -> Result<crate::project::ProjectOutput, crate::project::ProjectFailure> {
        let s = suite(body);
        compile_files_in_memory_remote(
            &[("shop/api.bynk", API), ("tests/api.bynk", &s)],
            BuildTarget::Workers,
            Default::default(),
            true,
            Some(&RemoteTests {
                skip_unsupported: skip,
                ..RemoteTests::default()
            }),
            None,
        )
    }

    fn refusal(body: &str) -> String {
        match build(body, false) {
            Ok(_) => panic!("`{body}` should be refused remotely"),
            Err(f) => f
                .flatten()
                .iter()
                .map(|e| e.category.to_string())
                .collect::<Vec<_>>()
                .join(","),
        }
    }

    #[test]
    fn what_a_remote_run_cannot_honour_is_refused() {
        for (body, code) in [
            (
                "    advance Clock by 1.minute\n    let n <- api.GET(\"/n\") by Visitor\n    expect n is Ok(1)",
                "bynk.test.remote_unsupported_advance",
            ),
            (
                "    let r <- tick.schedule(\"*/5 * * * *\")\n    expect r is Ok(_)",
                "bynk.test.remote_unsupported_schedule",
            ),
            (
                "    let r <- inbox.message(1)\n    expect r is Ack",
                "bynk.test.remote_unsupported_queue",
            ),
        ] {
            assert_eq!(refusal(body), code, "{body}");
        }
    }

    /// #5733: a deployed instance's timers run when they are due, and nothing outside can run one.
    #[test]
    fn a_remote_run_refuses_fire() {
        let api = "context shop.api\n\nagent Basket {\n  key id: String\n  store open: Cell[Bool] = true\n  on timer expire() -> Effect[()] {\n    open := false\n  }\n}\n\nservice api from http {\n  on GET(\"/n\") () -> Effect[HttpResult[Int]] by Visitor {\n    Ok(1)\n  }\n}\n";
        let case = suite("    fire shop.api.Basket(\"b1\").expire()");
        let failure = compile_files_in_memory_remote(
            &[("shop/api.bynk", api), ("tests/api.bynk", &case)],
            BuildTarget::Workers,
            Default::default(),
            true,
            Some(&RemoteTests::default()),
            None,
        );
        let codes: Vec<_> = match failure {
            Ok(_) => panic!("`fire` should be refused remotely"),
            Err(f) => f.flatten().iter().map(|e| e.category.to_string()).collect(),
        };
        assert!(
            codes
                .iter()
                .any(|c| c == "bynk.test.remote_unsupported_fire"),
            "{codes:?}"
        );
    }

    #[test]
    fn a_case_env_that_disagrees_with_the_target_vars_is_refused() {
        let suite = "suite shop.api as system {\n  env { PAYMENTS = \"fake\" }\n  case \"c\" {\n    let n <- api.GET(\"/n\") by Visitor\n    expect n is Ok(1)\n  }\n}\n";
        let build = |vars: &[(&str, &str)]| {
            compile_files_in_memory_remote(
                &[("shop/api.bynk", API), ("tests/api.bynk", suite)],
                BuildTarget::Workers,
                Default::default(),
                true,
                Some(&RemoteTests {
                    vars: vars
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                    ..RemoteTests::default()
                }),
                None,
            )
        };
        assert!(
            build(&[("PAYMENTS", "fake")]).is_ok(),
            "agreeing values run"
        );
        let codes = match build(&[("PAYMENTS", "real")]) {
            Ok(_) => panic!("a target deployed differently is refused"),
            Err(f) => f
                .flatten()
                .iter()
                .map(|e| e.category.to_string())
                .collect::<Vec<_>>(),
        };
        assert_eq!(codes, ["bynk.test.remote_unsupported_env"]);
    }

    #[test]
    fn a_dev_build_groups_cases_by_env_and_builds_one_group() {
        let suite = "suite shop.api as system {\n  env { P = \"a\" }\n  case \"one\" {\n    let n <- api.GET(\"/n\") by Visitor\n    expect n is Ok(1)\n  }\n  case \"two\" {\n    env { P = \"b\" }\n    let n <- api.GET(\"/n\") by Visitor\n    expect n is Ok(1)\n  }\n}\n";
        let build = |only: Option<&str>| {
            let out = compile_files_in_memory_remote(
                &[("shop/api.bynk", API), ("tests/api.bynk", suite)],
                BuildTarget::Workers,
                Default::default(),
                true,
                Some(&RemoteTests {
                    dev: true,
                    only_env: only.map(|v| [("P".to_string(), v.to_string())].into()),
                    ..RemoteTests::default()
                }),
                None,
            )
            .unwrap_or_else(|_| panic!("a dev build applies env rather than refusing it"));
            out.discovered
                .into_iter()
                .find(|s| s.name == "shop.api")
                .expect("the system suite")
        };
        let all = build(None);
        assert_eq!(all.envs.len(), 2, "two distinct env maps");
        assert_eq!(all.cases.len(), 2);
        let b = build(Some("b"));
        assert_eq!(
            b.cases.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["two"],
            "only the group's cases are built"
        );
    }

    /// #2175: the clock warning follows what the run produced. Instants
    /// read from an address's result (a relation, a call on one) stay quiet;
    /// a constant instant warns wherever its `expect` sits — top level, in an
    /// `if` arm, or in the tail a `let … else` makes of the rest of the case.
    #[test]
    fn the_clock_warning_tracks_run_derived_instants_through_the_case() {
        const HOLDS: &str = "context shop.api\n\ntype Hold = { created: Instant, expires: Instant, ms: Int }\n\nservice api from http {\n  on GET(\"/h\") () -> Effect[HttpResult[Hold]] by Visitor {\n    Ok(Hold { created: Instant.fromEpochMillis(0), expires: Instant.fromEpochMillis(1), ms: 2 })\n  }\n}\n";
        let warned = |body: &str| {
            let s = suite(body);
            let out = compile_files_in_memory_remote(
                &[("shop/api.bynk", HOLDS), ("tests/api.bynk", &s)],
                BuildTarget::Workers,
                Default::default(),
                true,
                Some(&RemoteTests::default()),
                None,
            )
            .unwrap_or_else(|f| panic!("`{body}` builds remotely: {:?}", f.flatten()));
            out.warnings
                .iter()
                .any(|w| w.error.category == "bynk.test.remote_clock_dependent")
        };
        let read =
            "    let r <- api.GET(\"/h\") by Visitor\n    let Ok(h) = r else { expect false }\n";
        for quiet in [
            "    expect h.expires > h.created",
            "    expect Instant.fromEpochMillis(h.ms) > h.created",
            "    let later = h.created + 5.minutes\n    expect later > h.expires",
            // #2181: a binder rebinds a constant's name to a run value.
            "    let t = Instant.fromEpochMillis(0)\n    expect match Some(h.expires) { Some(t) => t > h.created, None => true }",
            "    let t = Instant.fromEpochMillis(0)\n    if Some(h.expires) is Some(t) {\n      expect t > h.created\n    } else {\n      expect false\n    }",
            "    let t = Instant.fromEpochMillis(0)\n    expect Some(h.expires) is Some(t) && t > h.created",
            "    let t = Instant.fromEpochMillis(0)\n    expect [h.expires].all((t) => t > h.created)",
            "    let t = Instant.fromEpochMillis(0)\n    match Some(h.expires) {\n      Some(t) => { expect t > h.created }\n      None => { expect false }\n    }",
        ] {
            assert!(!warned(&format!("{read}{quiet}")), "run-derived: {quiet}");
        }
        for loud in [
            // In the tail a `let … else` makes of the rest of the case.
            "    expect h.created > Instant.fromEpochMillis(0)",
            // A `let` bound to a constant.
            "    let epoch = Instant.fromEpochMillis(0)\n    expect h.created >= epoch",
            // In an `if` arm.
            "    if h.ms == 2 {\n      expect h.expires < Instant.fromEpochMillis(5)\n    } else {\n      expect false\n    }",
        ] {
            assert!(warned(&format!("{read}{loud}")), "constant: {loud}");
        }
    }

    #[test]
    fn an_absolute_instant_in_an_expect_warns_in_a_remote_build() {
        let warned = |body: &str| {
            let out = build(body, false)
                .unwrap_or_else(|_| panic!("a warning doesn't fail the build: {body}"));
            out.warnings
                .iter()
                .any(|w| w.error.category == "bynk.test.remote_clock_dependent")
        };
        assert!(warned(
            "    let n <- api.GET(\"/n\") by Visitor\n    let t = Instant.fromEpochMillis(0)\n    expect t < Instant.fromEpochMillis(1)"
        ));
        assert!(!warned(
            "    let n <- api.GET(\"/n\") by Visitor\n    expect n is Ok(1)"
        ));
    }

    #[test]
    fn an_asset_fetch_is_refused() {
        const WEB: &str = "context t.web\n\nasset style = \"assets/board.css\" at \"/board.css\"\n\nservice api from http {\n  on GET(\"/\") () -> Effect[HttpResult[String]] by Visitor {\n    Ok(\"hi\")\n  }\n}\n";
        const SUITE: &str = "suite t.web as system {\n  case \"the stylesheet is served\" {\n    let css <- api.GET(style)\n    expect css is Raw(_, _)\n  }\n}\n";
        let folder = crate::project::assets::AssetFolder::new(
            std::collections::BTreeSet::from(["assets/board.css".to_string()]),
            std::sync::Arc::new(|_: &str| Ok(b"body {}".to_vec())),
        );
        let refused = compile_files_in_memory_remote(
            &[("t/web.bynk", WEB), ("tests/web.bynk", SUITE)],
            BuildTarget::Workers,
            Default::default(),
            true,
            Some(&RemoteTests::default()),
            Some(&folder),
        );
        let codes = match refused {
            Ok(_) => panic!("an asset fetch should be refused remotely"),
            Err(f) => f
                .flatten()
                .iter()
                .map(|e| e.category.to_string())
                .collect::<Vec<_>>(),
        };
        assert_eq!(codes, ["bynk.test.remote_unsupported_asset"]);
    }

    #[test]
    fn an_on_call_address_is_refused() {
        const PAY: &str = "context shop.pay\n\nservice charge {\n  on call(n: Int) -> Effect[Int] by Caller {\n    n\n  }\n}\n";
        const ORDERS: &str = "context shop.orders\n\nconsumes shop.pay\n\nservice place {\n  on call(n: Int) -> Effect[Int] by Caller {\n    let r <- shop.pay.charge(n)\n    r\n  }\n}\n";
        const SUITE: &str = "suite shop.orders as system {\n  case \"places across the wire\" {\n    let r <- shop.orders.place(1)\n    expect r == 1\n  }\n}\n";
        let refused = compile_files_in_memory_remote(
            &[
                ("shop/pay.bynk", PAY),
                ("shop/orders.bynk", ORDERS),
                ("tests/orders.bynk", SUITE),
            ],
            BuildTarget::Workers,
            Default::default(),
            true,
            Some(&RemoteTests::default()),
            None,
        );
        let codes = match refused {
            Ok(_) => panic!("an `on call` address should be refused remotely"),
            Err(f) => f
                .flatten()
                .iter()
                .map(|e| e.category.to_string())
                .collect::<Vec<_>>(),
        };
        assert_eq!(codes, ["bynk.test.remote_unsupported_call"]);
    }

    /// #2138 (track §3.6): a target with a safe and an unsafe route, for the
    /// `--settle` segmentation tests.
    const ORDERS: &str = "context shop.api\n\ntype Pos = Int where Positive\n\ntype Pair = { a: Int, b: Int }\n\nservice api from http {\n  on GET(\"/n\") () -> Effect[HttpResult[Int]] by Visitor {\n    Ok(1)\n  }\n\n  on POST(\"/n\") (body: Int) -> Effect[HttpResult[Int]] by Visitor {\n    Ok(body)\n  }\n\n  on GET(\"/p\") () -> Effect[HttpResult[Pair]] by Visitor {\n    Ok(Pair { a: 1, b: 2 })\n  }\n}\n";

    /// #5270: a remote build over a handler that sends (`detach`) splices both settle helpers, the
    /// in-process one that awaits the collected `waitUntil` promises and the `--against` retry one.
    /// They are two functions with two names; one name for both is TS2393 under tsc.
    #[test]
    fn a_remote_build_over_a_sending_handler_declares_each_settle_helper_once() {
        const TALLY: &str = "context tally\n\nconsumes bynk { Logger }\n\nservice api from http {\n  on GET(\"/\") () -> Effect[HttpResult[String]] by v: Visitor given Logger {\n    do Logger.info(\"hi\").detach()\n    Ok(\"hi\")\n  }\n}\n";
        const SUITE: &str = "suite tally as system {\n  case \"c\" {\n    let r <- api.GET(\"/\")\n    expect r is Ok(_)\n  }\n}\n";
        let out = compile_files_in_memory_remote(
            &[("tally.bynk", TALLY), ("tests/tally.bynk", SUITE)],
            BuildTarget::Workers,
            Default::default(),
            true,
            Some(&RemoteTests::default()),
            None,
        )
        .unwrap_or_else(|f| panic!("builds remotely: {:?}", f.flatten()));
        let (_, doc) = out
            .artefacts
            .docs
            .iter()
            .find(|(p, _)| p.to_string_lossy().ends_with("integration_tally.test.ts"))
            .expect("the system module");
        let ts = doc.text();
        let declared = |name: &str| ts.matches(&format!("function {name}<T>(")).count();
        assert_eq!(declared("__bynkSettle"), 1, "{ts}");
        assert_eq!(declared("__bynkSettleAttempt"), 1, "{ts}");
        assert!(ts.contains("__bynkSettleAttempt(async () => {"), "{ts}");
    }

    /// The system module a remote build emits for `body`.
    fn settle_ts(body: &str) -> String {
        let s = suite(body);
        let out = compile_files_in_memory_remote(
            &[("shop/api.bynk", ORDERS), ("tests/api.bynk", &s)],
            BuildTarget::Workers,
            Default::default(),
            true,
            Some(&RemoteTests::default()),
            None,
        )
        .unwrap_or_else(|f| panic!("`{body}` builds remotely: {:?}", f.flatten()));
        let (_, doc) = out
            .artefacts
            .docs
            .iter()
            .find(|(p, _)| {
                p.to_string_lossy()
                    .ends_with("integration_shop_api.test.ts")
            })
            .expect("the system module");
        doc.text().to_string()
    }

    /// The text of each `__bynkSettleAttempt` attempt in `ts`.
    /// (The case scaffold indents the body, so an attempt ends at the first
    /// line that is only `});`.)
    fn attempts(ts: &str) -> Vec<&str> {
        ts.match_indices("__bynkSettleAttempt(async () => {\n")
            .map(|(at, m)| {
                let body = &ts[at + m.len()..];
                let mut end = 0;
                for line in body.split_inclusive('\n') {
                    if line.trim() == "});" {
                        break;
                    }
                    end += line.len();
                }
                assert!(end < body.len(), "an attempt ends: {body}");
                &body[..end]
            })
            .collect()
    }

    /// #2138 review: classification fails closed. An address inside an
    /// effectful statement (an `if` or `match` around a `POST`) ends the
    /// segment, so it is never inside a replayed attempt.
    #[test]
    fn an_address_nested_in_an_effectful_statement_is_never_replayed() {
        for wrapped in [
            "if a is Ok(1) { api.POST(\"/n\", 2) } else { api.GET(\"/n\") }",
            "match a { Ok(_) => api.POST(\"/n\", 2), _ => api.GET(\"/n\") }",
        ] {
            let ts = settle_ts(&format!(
                "    let a <- api.GET(\"/n\") by Visitor\n    let b <- {wrapped} by Visitor\n    let c <- api.GET(\"/n\") by Visitor\n    expect c is Ok(1)"
            ));
            let tries = attempts(&ts);
            assert_eq!(tries.len(), 1, "{ts}");
            assert!(
                tries[0].contains("GET_n"),
                "the later read is retried: {ts}"
            );
            assert!(
                tries.iter().all(|t| !t.contains("POST_n")),
                "the write is not replayed: {ts}"
            );
        }
    }

    /// #2138 review: the attempt returns its bindings by name from the AST,
    /// as emitted — a name the harness already binds (`deps`) is renamed, and
    /// the attempt returns the renamed one.
    #[test]
    fn a_settle_attempt_returns_its_bindings_as_emitted() {
        let ts = settle_ts(
            "    let deps <- api.GET(\"/n\") by Visitor\n    let q = 1\n    expect deps is Ok(_)",
        );
        let tries = attempts(&ts);
        assert_eq!(tries.len(), 1, "{ts}");
        let ret = tries[0]
            .lines()
            .find_map(|l| l.trim().strip_prefix("return { "))
            .and_then(|r| r.strip_suffix(" };"))
            .unwrap_or_else(|| panic!("the attempt returns its bindings: {ts}"));
        let names: Vec<&str> = ret.split(", ").collect();
        assert_eq!(names.len(), 2, "{ts}");
        assert_ne!(names[0], "deps", "the harness's `deps` is renamed: {ts}");
        for n in names {
            assert!(
                tries[0].contains(&format!("const {n} = "))
                    || tries[0].contains(&format!("const {n}: ")),
                "`{n}` is bound in the attempt: {ts}"
            );
        }
    }

    /// #5055: a name an `expect … is P(x)` binds inside a settled segment is returned by the
    /// attempt, so the statements after the segment still see it.
    #[test]
    fn a_settle_attempt_returns_a_name_an_expect_is_binds() {
        let ts = settle_ts(
            "    let a <- api.GET(\"/n\") by Visitor\n    expect a is Ok(b)\n    expect b == 1",
        );
        let tries = attempts(&ts);
        assert_eq!(tries.len(), 1, "{ts}");
        assert!(tries[0].contains("return { a, b };"), "{ts}");
        assert!(
            ts.contains("const { a, b } = await __bynkSettleAttempt("),
            "{ts}"
        );
    }

    /// #5055: what the attempt returns is what the lowering declared for each `is`, not a second
    /// walk of the pattern: a nested pattern binds nothing the attempt could return, a refined
    /// subject is re-bound under a fresh name, and a shadowing binder is the renamed local.
    #[test]
    fn a_settle_attempt_returns_what_an_expect_is_declared() {
        // A nested pattern (ADR 0169: `is` binds flat names only): `s` is not declared.
        let ts = settle_ts(
            "    let a <- api.GET(\"/p\") by Visitor\n    expect a is Ok(Pair { a: s, .. })\n    expect a is Ok(_)",
        );
        let tries = attempts(&ts);
        assert_eq!(tries.len(), 1, "{ts}");
        assert!(!tries[0].contains("return { a, s }"), "{ts}");
        assert!(tries[0].contains("return { a };"), "{ts}");

        // A refined subject is re-bound under a fresh name that the attempt returns.
        let ts = settle_ts(
            "    let a <- api.GET(\"/n\") by Visitor\n    expect a is Ok(_)\n    let n = 3\n    expect n is Pos\n    expect n == 3",
        );
        let tries = attempts(&ts);
        assert_eq!(tries.len(), 1, "{ts}");
        let ret = tries[0]
            .lines()
            .find_map(|l| l.trim().strip_prefix("return { "))
            .and_then(|r| r.strip_suffix(" };"))
            .unwrap_or_else(|| panic!("the attempt returns its bindings: {ts}"));
        let names: Vec<&str> = ret.split(", ").collect();
        for n in &names {
            assert!(
                tries[0].contains(&format!("const {n} = "))
                    || tries[0].contains(&format!("const {n}: ")),
                "`{n}` is declared in the attempt: {ts}"
            );
        }
        assert!(names.len() >= 3, "`a`, `n` and the refined re-bind: {ts}");

        // A shadowing binder is returned as the renamed local.
        let ts = settle_ts(
            "    let b = 1\n    let a <- api.GET(\"/n\") by Visitor\n    expect a is Ok(b)\n    expect b == 1",
        );
        let tries = attempts(&ts);
        assert_eq!(tries.len(), 1, "{ts}");
        let ret = tries[0]
            .lines()
            .find_map(|l| l.trim().strip_prefix("return { "))
            .and_then(|r| r.strip_suffix(" };"))
            .unwrap_or_else(|| panic!("the attempt returns its bindings: {ts}"));
        for n in ret.split(", ") {
            assert!(
                tries[0].contains(&format!("const {n} = "))
                    || tries[0].contains(&format!("const {n}: ")),
                "`{n}` is declared in the attempt: {ts}"
            );
        }
        assert_eq!(
            ret.split(", ").count(),
            3,
            "`b`, `a` and the renamed `b`: {ts}"
        );
    }

    /// #2138 review: a `let … else` desugars into a hidden binding and a
    /// `match` tail; after a segment, the hidden binding and the pattern's
    /// own binding stay outside the attempt and read its returned names.
    #[test]
    fn a_let_else_and_a_pattern_binding_after_a_segment_see_its_bindings() {
        let ts = settle_ts(
            "    let a <- api.GET(\"/p\") by Visitor\n    let q = 1\n    expect a is Ok(_)\n    let Ok(p) = a else { expect false }\n    expect p.a == q",
        );
        let tries = attempts(&ts);
        assert_eq!(tries.len(), 1, "{ts}");
        assert!(tries[0].contains("return { a, q };"), "{ts}");
        assert!(
            ts.contains("const { a, q } = await __bynkSettleAttempt("),
            "{ts}"
        );
        assert!(!tries[0].contains("__letElse"), "{ts}");

        let ts = settle_ts(
            "    let r <- api.POST(\"/n\", 2) by Visitor\n    let a <- api.GET(\"/n\") by Visitor\n    expect a is Ok(1)\n    let Ok(n) <- api.GET(\"/n\") by Visitor else { expect false }\n    expect n == 1",
        );
        let tries = attempts(&ts);
        assert_eq!(tries.len(), 1, "{ts}");
        assert!(tries[0].contains("return { a };"), "{ts}");
        assert!(
            !tries[0].contains("POST_n") && !tries[0].contains("__letElse"),
            "{ts}"
        );
    }

    #[test]
    fn an_http_case_is_driven_at_the_target_url_with_the_environment_s_secrets() {
        let out = build(
            "    let n <- api.GET(\"/n\") by Visitor\n    expect n is Ok(1)",
            false,
        )
        .unwrap_or_else(|_| panic!("an http-only case builds remotely"));
        let (_, doc) = out
            .artefacts
            .docs
            .iter()
            .find(|(p, _)| {
                p.to_string_lossy()
                    .ends_with("integration_shop_api.test.ts")
            })
            .expect("the system module");
        let ts = doc.text();
        assert!(
            ts.contains("rootEnv.SHOP_API = __bynkRemoteBinding(\"shop-api\");"),
            "{ts}"
        );
        assert!(ts.contains("BYNK_TEST_TARGETS"), "{ts}");
        assert!(
            !ts.contains("__makeIntegrationDoNamespace("),
            "no in-process Worker: {ts}"
        );
        assert!(
            !ts.contains("\"__bynk_test_secret\""),
            "no fixed test secret: {ts}"
        );
    }

    #[test]
    fn skip_unsupported_drops_the_case_and_says_why() {
        let out = build("    let r <- inbox.message(1)\n    expect r is Ack", true)
            .unwrap_or_else(|_| panic!("a skipped case does not fail the build"));
        let suite = out
            .discovered
            .iter()
            .find(|s| s.name == "shop.api")
            .expect("the system suite");
        assert!(suite.cases.is_empty(), "the case is not run");
        assert_eq!(suite.skipped.len(), 1);
        assert_eq!(suite.skipped[0].code, "bynk.test.remote_unsupported_queue");
        assert!(suite.skipped[0].reason.contains("delivers a queue message"));
    }

    /// #5271: a context whose route an `Oidc` actor guards, and a suite that signs in to it.
    const OIDC: &str = "context ci.api\n\ntype WorkloadId = String where NonEmpty\n\nactor Workload {\n  auth = Oidc(issuer = \"https://issuer.example.com\", audience = \"bynk-registry\", jwks = \"https://issuer.example.com/.well-known/jwks.json\"),\n  identity = WorkloadId\n}\n\nactor Admin = Workload where claims.getBool(\"admin\") == Some(true)\n\nservice api from http {\n  on GET(\"/who\") () -> Effect[HttpResult[String]] by w: Workload {\n    Ok(\"\\(w.identity)\")\n  }\n\n  on GET(\"/admin\") () -> Effect[HttpResult[String]] by a: Admin {\n    Ok(\"\\(a.identity)\")\n  }\n\n  on GET(\"/open\") () -> Effect[HttpResult[Int]] by Visitor {\n    Ok(1)\n  }\n}\n";
    const OIDC_SUITE: &str = "suite ci.api as system {\n  case \"staff sign in with the identity provider\" {\n    let r <- api.GET(\"/who\") by Workload(\"wid\")\n    expect r is Ok(\"wid\")\n  }\n\n  case \"a forged token is refused by the identity provider's route\" {\n    let r <- api.GET(\"/who\") by Forged\n    expect r is Rejected(Unauthorized)\n  }\n\n  case \"an admin signs in through a refinement of the actor\" {\n    let r <- api.GET(\"/admin\") by Admin(\"wid\", TokenClaims.of([\"admin: true\"]))\n    expect r is Ok(\"wid\")\n  }\n\n  case \"an open route needs no token\" {\n    let r <- api.GET(\"/open\") by Visitor\n    expect r is Ok(1)\n  }\n}\n";

    fn oidc_build(
        remote: &RemoteTests,
    ) -> Result<crate::project::ProjectOutput, crate::project::ProjectFailure> {
        compile_files_in_memory_remote(
            &[("ci/api.bynk", OIDC), ("tests/api.bynk", OIDC_SUITE)],
            BuildTarget::Workers,
            Default::default(),
            true,
            Some(remote),
            None,
        )
    }

    #[test]
    fn a_case_that_signs_in_through_an_oidc_route_is_refused_naming_the_target() {
        let refused = oidc_build(&RemoteTests {
            target: "staging".to_string(),
            ..RemoteTests::default()
        });
        let errors = match refused {
            Ok(_) => panic!("an `Oidc` case should be refused remotely"),
            Err(f) => f.flatten(),
        };
        // The route decides, not the principal: a signed-in actor, a forged token and a refinement of
        // the actor are each refused; the open route's case is not.
        assert_eq!(
            errors.len(),
            3,
            "only the `Oidc` cases are refused: {errors:?}"
        );
        for e in &errors {
            assert_eq!(e.category, "bynk.test.remote_unsupported_oidc", "{e:?}");
            assert!(e.message.contains("the target `staging`"), "{}", e.message);
            assert!(
                !e.message.contains("in-process"),
                "a remote refusal never talks of an in-process Worker: {}",
                e.message
            );
        }
        let message = errors
            .iter()
            .find(|e| e.message.contains("staff sign in"))
            .map(|e| e.message.clone())
            .expect("the sign-in case is refused");
        assert!(
            message.contains(
                "drives the route `GET /who`, which the `Oidc` actor `Workload` guards; a run against the target `staging` can't honour it"
            ),
            "{message}"
        );
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("`GET /admin`") && e.message.contains("`Admin`")),
            "the refinement's route is named: {errors:?}"
        );
    }

    #[test]
    fn skip_unsupported_skips_an_oidc_case_and_keeps_the_open_one() {
        let out = oidc_build(&RemoteTests {
            target: "staging".to_string(),
            skip_unsupported: true,
            ..RemoteTests::default()
        })
        .unwrap_or_else(|_| panic!("a skipped case does not fail the build"));
        let suite = out
            .discovered
            .iter()
            .find(|s| s.name == "ci.api")
            .expect("the system suite");
        assert_eq!(suite.cases.len(), 1, "the open route's case still runs");
        assert_eq!(suite.skipped.len(), 3);
        assert_eq!(suite.skipped[0].code, "bynk.test.remote_unsupported_oidc");
        assert!(suite.skipped[0].reason.contains("the target `staging`"));
    }
}
