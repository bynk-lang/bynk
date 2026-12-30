//! v0.121 (ADR 0156): the editor-currency coverage test.
//!
//! Every lowercase-initial `bynk-syntax::keywords::KEYWORDS` entry must have
//! a completion doc *and* a hover path. This is the tooth that would have
//! caught the testing-track keywords (`requires`/`ensures`/`transition`/
//! `expect`/…) landing with no hover coverage — a new keyword with no hover
//! path now fails a test, not a silent gap. The semantic-token legend clause
//! of ADR 0156 is already covered by `legend_drift.rs`; not duplicated here.

// bynk-lsp is a binary crate: include the pure modules directly (the pattern
// `legend_drift.rs` established). `symbols` satisfies completion's one
// `crate::symbols` reference.

use bynk_lsp::{completion, symbols};
use bynk_syntax::keywords::{CONTEXTUAL_KEYWORDS, KEYWORDS};

fn lowercase_keywords() -> impl Iterator<Item = &'static str> {
    KEYWORDS
        .iter()
        .map(|k| k.word)
        .filter(|w| w.chars().next().is_some_and(char::is_lowercase))
}

#[test]
fn every_lowercase_keyword_has_a_completion_doc() {
    for word in lowercase_keywords() {
        assert!(
            completion::keyword_doc(word).is_some(),
            "{word}: no completion doc in the `keywords` registry"
        );
    }
}

#[test]
fn every_lowercase_keyword_has_a_hover_path() {
    for word in lowercase_keywords() {
        // A minimal fixture with the keyword as a bare token — enough to
        // exercise `describe_keyword_at`'s lexical fallback without needing a
        // syntactically valid surrounding construct (hover works mid-edit).
        let source = format!("context Scaffold\n\n{word}");
        let offset = source.rfind(word).expect("word is in the fixture");
        assert!(
            symbols::describe_keyword_at(&source, offset).is_some(),
            "{word}: no hover path — describe_keyword_at returned None"
        );
    }
}

/// v0.137.0 (ADR 0161): the same floor over the *contextual* keywords
/// (`key`/`store`) — lexed as identifiers, so absent from `KEYWORDS` and unseen
/// by `describe_keyword_at`. Each must resolve to a hover in the one construct
/// that makes it a keyword (an `agent` body). This is the tooth that would have
/// caught #476, where `key`/`store` fell through every hover path.
#[test]
fn every_contextual_keyword_has_a_hover_path() {
    // A minimal agent exercising both contextual keywords in the same body.
    // State-migrations S2 (#2224): `migrate` and `drop` are keywords only in
    // an agent's migration step.
    // State-migrations S3 (#2248): `replaces` after an agent's name, and
    // `removed` before `agent` at item position.
    let source = "context Scaffold\n\nagent A replaces Z {\n  key id: String\n  store items: Cell[Int] = 0\n  migrate from 1 {\n    drop gone\n  }\n  on call read() -> Effect[Int] {\n    Effect.pure(0)\n  }\n}\n\nremoved agent Y\n";
    // #2137: `advance` is a keyword only in a test case's statement position.
    let case = "suite Scaffold {\n  case \"t\" {\n    advance Clock by 1.minute\n  }\n}\n";
    for kw in CONTEXTUAL_KEYWORDS.iter().filter(|k| k.word == "advance") {
        let offset = case.find(kw.word).expect("`advance` is in the fixture");
        assert!(
            symbols::describe_advance_at(case, offset).is_some(),
            "advance: no hover path — describe_advance_at returned None"
        );
    }
    // #5157: `seed` and `raw` are keywords only in a test case's `seed <instance> raw <json>`.
    let seed = "suite Scaffold {\n  case \"t\" {\n    seed Cart(\"a\") raw \"{}\"\n  }\n}\n";
    let typed =
        "suite Scaffold {\n  case \"t\" {\n    seed Cart(\"a\") at 1 { owner: \"ann\" }\n  }\n}\n";
    for (word, source) in [("seed", seed), ("raw", seed), ("at", typed)] {
        assert!(
            CONTEXTUAL_KEYWORDS.iter().any(|k| k.word == word),
            "`{word}` is a contextual keyword"
        );
        let offset = source.find(word).expect("the word is in the fixture");
        assert!(
            symbols::describe_seed_at(source, offset).is_some(),
            "{word}: no hover path — describe_seed_at returned None"
        );
    }
    // #5733: `fire` is a keyword only in a test case's `fire <instance>.<timer>(…)`.
    let fire = "suite Scaffold {\n  case \"t\" {\n    fire Cart(\"a\").expire()\n  }\n}\n";
    for kw in CONTEXTUAL_KEYWORDS.iter().filter(|k| k.word == "fire") {
        let offset = fire.find(kw.word).expect("`fire` is in the fixture");
        assert!(
            bynk_ide::agent_timers::describe_timer_at(fire, offset).is_some(),
            "fire: no hover path — describe_timer_at returned None"
        );
    }
    // #3191: `by` is a keyword only in its clause positions.
    let by = "context Scaffold\n\nservice s from http {\n  on GET(\"/\") () -> Effect[HttpResult[String]] by who: Visitor {\n    Ok(\"x\")\n  }\n}\n";
    assert!(
        CONTEXTUAL_KEYWORDS.iter().any(|k| k.word == "by"),
        "`by` is a contextual keyword"
    );
    {
        let offset = by.find(" by ").expect("`by` is in the fixture") + 1;
        assert!(
            symbols::describe_by_at(by, offset).is_some(),
            "by: no hover path — describe_by_at returned None"
        );
        // …and an ordinary name `by` keeps its own hover.
        let name = "context Scaffold\n\nfn f(by: Int) -> Int { by }\n";
        assert!(symbols::describe_by_at(name, name.find("by").unwrap()).is_none());
        assert!(symbols::describe_by_at(name, name.rfind("by").unwrap()).is_none());
    }
    // #2640: `par` is a keyword only before `{` of a `par { … }` block.
    let block = "context Scaffold\n\nservice s {\n  on call() -> Effect[Int] by Caller {\n    par {\n      let a <- f()\n      let b <- g()\n    }\n    Effect.pure(a + b)\n  }\n}\n";
    for kw in CONTEXTUAL_KEYWORDS.iter().filter(|k| k.word == "par") {
        let offset = block.find(kw.word).expect("`par` is in the fixture");
        assert!(
            symbols::describe_par_at(block, offset).is_some(),
            "par: no hover path — describe_par_at returned None"
        );
    }
    // #2618: `private` is a keyword only before a declaration keyword.
    let modifier = "commons Scaffold\n\nprivate fn f() -> Int { 0 }\n";
    for kw in CONTEXTUAL_KEYWORDS.iter().filter(|k| k.word == "private") {
        let offset = modifier.find(kw.word).expect("`private` is in the fixture");
        assert!(
            symbols::describe_private_at(modifier, offset).is_some(),
            "private: no hover path — describe_private_at returned None"
        );
    }
    // #2841: `fixture` is a keyword only at the head of a suite `fixture` declaration.
    let fixture = "suite Scaffold {\n  fixture note = \"fixtures/note.txt\"\n}\n";
    for kw in CONTEXTUAL_KEYWORDS.iter().filter(|k| k.word == "fixture") {
        let offset = fixture.find(kw.word).expect("`fixture` is in the fixture");
        assert!(
            symbols::describe_fixture_at(fixture, offset).is_some(),
            "fixture: no hover path — describe_fixture_at returned None"
        );
    }
    // #3927: `template` is a keyword only at the head of a `template` declaration.
    let template =
        "commons Scaffold\n\nuses bynk.html\n\ntemplate shell: Fields = \"embeds/page.html\"\n";
    for kw in CONTEXTUAL_KEYWORDS.iter().filter(|k| k.word == "template") {
        let offset = template
            .find(kw.word)
            .expect("`template` is in the fixture");
        assert!(
            symbols::describe_template_at(template, offset).is_some(),
            "template: no hover path — describe_template_at returned None"
        );
        // …and an ordinary name `template` keeps its own hover.
        let name = "commons Scaffold\n\nfn f(template: Int) -> Int { template }\n";
        assert!(symbols::describe_template_at(name, name.find("template").unwrap()).is_none());
    }
    // #3984: `tests` is a keyword only after `for` in a commons header.
    let marker = "commons Scaffold for tests\n\nconst Start: Int = 1\n";
    for kw in CONTEXTUAL_KEYWORDS.iter().filter(|k| k.word == "tests") {
        let offset = marker.find(kw.word).expect("`tests` is in the fixture");
        assert!(
            symbols::describe_test_only_at(marker, offset).is_some(),
            "tests: no hover path — describe_test_only_at returned None"
        );
    }
    // Constrained generics slice 1: `derives` is a keyword only in a type
    // declaration's trailing `derives Ord` clause.
    let derives = "context Scaffold\n\ntype Priority = enum { Low, High } derives Ord\n";
    for kw in CONTEXTUAL_KEYWORDS.iter().filter(|k| k.word == "derives") {
        let offset = derives.find(kw.word).expect("`derives` is in the fixture");
        assert!(
            symbols::describe_derives_at(derives, offset).is_some(),
            "derives: no hover path — describe_derives_at returned None"
        );
    }
    for kw in CONTEXTUAL_KEYWORDS.iter().filter(|k| {
        !matches!(
            k.word,
            "advance"
                | "by"
                | "par"
                | "derives"
                | "private"
                | "fixture"
                | "template"
                | "tests"
                | "seed"
                | "fire"
                | "raw"
                | "at"
        )
    }) {
        let offset = source
            .find(kw.word)
            .expect("contextual keyword is in the fixture");
        assert!(
            symbols::describe_agent_state_at(source, offset).is_some(),
            "{}: no hover path — describe_agent_state_at returned None",
            kw.word
        );
    }
}

/// Queue-batch-handler track (#3882, slice 6): the handler kinds are covered one by one, so a new
/// kind cannot land without its editor surface being decided. `batch` is a contextual word (lexed
/// as an identifier, like `message`), so it is held here, not in the keyword tests above: it has a
/// hover, a `keyword` semantic token and a completion after `on` in a queue service, and it is not
/// offered where no queue consumer can take it.
#[test]
fn every_handler_kind_has_its_editor_surface_decided() {
    use bynk_syntax::ast::HandlerKind;

    /// The word after `on`, for the kinds that are a contextual word; `None` for the kinds
    /// whose header the wire-contract and sequence hovers answer (`handler_kind_snapshots.rs`).
    fn contextual_word(kind: &HandlerKind) -> Option<&'static str> {
        match kind {
            HandlerKind::Batch => Some("batch"),
            HandlerKind::Timer => Some("timer"),
            HandlerKind::Call
            | HandlerKind::Http { .. }
            | HandlerKind::Cron { .. }
            | HandlerKind::Message
            | HandlerKind::Open
            | HandlerKind::Close
            | HandlerKind::Event
            // #3517: `trace` is a contextual word too; its hover, token and completion are a later
            // slice, so for now the wire-contract and sequence hovers answer its header.
            | HandlerKind::Trace
            | HandlerKind::Rejected => None,
        }
    }
    assert_eq!(contextual_word(&HandlerKind::Batch), Some("batch"));
    assert_eq!(contextual_word(&HandlerKind::Timer), Some("timer"));

    let agent = "context shop\n\nagent Basket {\n  key id: String\n  on timer expire() -> Effect[()] { () }\n  on \n}\n";
    let word = agent.find("timer expire").unwrap() + 1;
    assert!(
        bynk_ide::agent_timers::describe_timer_at(agent, word).is_some(),
        "timer: no hover path"
    );
    assert_eq!(bynk_ide::agent_timers::timer_keyword_spans(agent).len(), 1);
    let fresh = agent.rfind("  on \n").unwrap() + "  on ".len();
    assert!(bynk_ide::agent_timers::offers_timer_handler(agent, fresh));

    let src = "context ops.jobs\n\nconsumes bynk.cloudflare { Queued, BatchResult }\n\nservice sweep from queue(\"jobs\") {\n  on batch(items: List[Queued[String]]) -> Effect[BatchResult] by Producer {\n    BatchResult {}\n  }\n}\n\nservice fresh from queue(\"fresh\") {\n  on \n}\n\nservice web from http {\n  on \n}\n";
    let word = src.find("batch(items").unwrap() + 1;
    assert!(
        bynk_ide::queue_batch::describe_batch_at(src, word, None).is_some(),
        "batch: no hover path"
    );
    assert_eq!(bynk_ide::queue_batch::batch_keyword_spans(src).len(), 1);
    let fresh = src.find("queue(\"fresh\") {\n  on ").unwrap() + "queue(\"fresh\") {\n  on ".len();
    assert!(bynk_ide::queue_batch::offers_batch_handler(src, fresh));
    let web = src.find("from http {\n  on ").unwrap() + "from http {\n  on ".len();
    assert!(!bynk_ide::queue_batch::offers_batch_handler(src, web));
}
