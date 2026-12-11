//! S1 of the agent-onboarding track (#4995): the search golden set, run over the
//! Book bundle as `bynk` embeds it, so a change to a tier weight, the bundle or the
//! ranking cannot quietly lose a good answer.
//!
//! The queries are in `bynk-tests/agent-onboarding/golden-queries.toml` (the S0 set, #4994). The
//! bundle is built the way a release builds it: the diagnostic index, then
//! `site/scripts/build-llms-full.mjs`, written to a temporary file. A machine
//! without `node` skips; `BYNK_REQUIRE_BOOK=1` (set it wherever the Book should be
//! buildable) turns the skip into a failure.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use bynk::book::{Book, Detail, Tier, parse, search, section, tier};

const QUERIES: &str = include_str!("../../bynk-tests/agent-onboarding/golden-queries.toml");

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The Book as a release embeds it, built once per test process (nextest runs each
/// test in its own, so the build is atomic: the index script renames its page into
/// place), or `None` when `node` is not here to build it.
fn book() -> Option<&'static Book> {
    static BOOK: OnceLock<Option<Book>> = OnceLock::new();
    BOOK.get_or_init(build).as_ref()
}

fn build() -> Option<Book> {
    let site = repo().join("site/scripts");
    let ran = |args: &[&str]| {
        Command::new("node")
            .args(args)
            .current_dir(repo().join("site"))
            .status()
    };
    let out = std::env::temp_dir().join(format!("bynk-book-golden-{}.txt", std::process::id()));
    let built = ran(&[site.join("build-diagnostics-index.mjs").to_str().unwrap()])
        .is_ok_and(|s| s.success())
        && ran(&[
            site.join("build-llms-full.mjs").to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ])
        .is_ok_and(|s| s.success());
    if !built {
        assert!(
            std::env::var_os("BYNK_REQUIRE_BOOK").is_none(),
            "BYNK_REQUIRE_BOOK is set but the Book bundle could not be built (is `node` on PATH?)"
        );
        eprintln!("skipping: the Book bundle needs `node` to build");
        return None;
    }
    let text = std::fs::read_to_string(&out).expect("the bundle was written");
    let _ = std::fs::remove_file(&out);
    Some(parse(&text))
}

struct Golden {
    q: String,
    expect: String,
    baseline_rank: usize,
}

fn goldens() -> Vec<Golden> {
    let doc: toml::Table = QUERIES.parse().expect("the golden file is TOML");
    doc["query"]
        .as_array()
        .expect("[[query]] tables")
        .iter()
        .map(|t| Golden {
            q: t["q"].as_str().unwrap().to_string(),
            expect: t["expect"].as_str().unwrap().to_string(),
            baseline_rank: t["baseline_rank"].as_integer().unwrap() as usize,
        })
        .collect()
}

/// Where `expect` ranks in the top five for `q` (1-based), or 0.
fn rank(book: &Book, g: &Golden) -> usize {
    search(book, &g.q, 5, false)
        .iter()
        .position(|s| s.id == g.expect)
        .map_or(0, |i| i + 1)
}

/// Every section the golden file names exists in the bundle, under exactly the id
/// the file spells: the file's slugs were written by hand from D1's rule, and this
/// is where the rule and the file are held to each other.
#[test]
fn every_golden_id_is_a_section_of_the_bundle() {
    let Some(book) = book() else { return };
    let missing: Vec<String> = goldens()
        .into_iter()
        .filter(|g| section(book, &g.expect).is_none())
        .map(|g| format!("{:?} expects {}", g.q, g.expect))
        .collect();
    assert!(
        missing.is_empty(),
        "no such section id:\n{}",
        missing.join("\n")
    );
}

/// A query that ranked its answer on 0.884.8 still ranks it at least as high (the
/// baseline is a record, and one at 1 is a regression guard); one that ranked it
/// nowhere is a target, and is not held to anything here.
#[test]
fn golden_queries_keep_their_answers() {
    let Some(book) = book() else { return };
    let lost: Vec<String> = goldens()
        .iter()
        .filter(|g| g.baseline_rank > 0)
        .filter_map(|g| {
            let now = rank(book, g);
            (now == 0 || now > g.baseline_rank).then(|| {
                format!(
                    "{:?}: {} was rank {}, now {}",
                    g.q, g.expect, g.baseline_rank, now
                )
            })
        })
        .collect();
    assert!(
        lost.is_empty(),
        "a good answer slipped:\n{}",
        lost.join("\n")
    );
}

/// A recipe's own question puts the recipe first: that is what a recipe is for (S4). The golden file
/// names the recipe a query is meant to reach; one whose `expect` is a recipe must rank it first.
#[test]
fn a_recipe_query_leads_with_its_recipe() {
    let Some(book) = book() else { return };
    let slipped: Vec<String> = goldens()
        .iter()
        .filter(|g| g.expect.starts_with("by-example/recipes/"))
        .filter(|g| rank(book, g) != 1)
        .map(|g| format!("{:?}: {} ranks {}", g.q, g.expect, rank(book, g)))
        .collect();
    assert!(
        slipped.is_empty(),
        "a recipe's question should lead with it:\n{}",
        slipped.join("\n")
    );
}

/// D1's two pinned answers, by name rather than by the file.
#[test]
fn the_vocabulary_queries_the_track_pins_still_win() {
    let Some(book) = book() else { return };
    let top = |q: &str| search(book, q, 5, false)[0].id.clone();
    assert_eq!(top("Instant now"), "reference/types#instant");
    // `Type system > Refined types` stays in the top three: a guide boost above
    // 1.0 would push a tutorial section past it.
    let ids: Vec<String> = search(book, "refined types", 3, false)
        .iter()
        .map(|s| s.id.clone())
        .collect();
    assert!(
        ids.contains(&"reference/types#refined-types".to_string()),
        "{ids:?}"
    );
}

/// "Done when": plain words no longer return a release note, and `releases` brings
/// them back.
#[test]
fn plain_words_return_no_release_note_unless_asked() {
    let Some(book) = book() else { return };
    for q in ["current time", "Kv list keys", "import Clock"] {
        for s in search(book, q, 10, false) {
            assert!(!s.url.contains("/releases/"), "{q:?} returned {}", s.id);
        }
    }
    let with = search(book, "import Clock", 5, true);
    assert!(with.iter().any(|s| s.url.contains("/releases/")));
}

/// Bynk by Example is in the bundle, multi-file `<Example>` tags included.
#[test]
fn by_example_is_bundled_with_its_code() {
    let Some(book) = book() else { return };
    let snippet = section(book, "by-example/snippets/refined-type#refined-types")
        .expect("the refined-type snippet page");
    assert!(snippet[0].text.contains("refined type"));
    let sessions = book
        .sections
        .iter()
        .filter(|s| s.url.ends_with("/by-example/projects/sessions/"))
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        sessions.contains("commons tokens"),
        "the first file of a multi-line <Example>"
    );
    assert!(sessions.contains("Cache[Token, UserId]"), "{sessions}");
    assert!(book.sections.iter().all(|s| !s.text.contains("<Example")));
}

/// A titles search, then a fetch of each id it printed, round-trips on the real bundle.
#[test]
fn a_title_s_id_fetches_its_section() {
    let Some(book) = book() else { return };
    let titles = bynk::book::render_markdown(book, "refined types", Detail::Titles, false);
    for hit in search(book, "refined types", 10, false) {
        assert!(titles.contains(&hit.id), "{titles}");
        assert_eq!(section(book, &hit.id).unwrap()[0].text, hit.text);
    }
    assert!(tier("https://bynk-lang.org/reference/releases/v0-1-0/") == Tier::Excluded);
}

/// The committed alias table (`site/src/data/book-aliases.json`, track D2).
fn alias_table() -> Vec<bynk::book::Alias> {
    let text = std::fs::read_to_string(repo().join("site/src/data/book-aliases.json"))
        .expect("the alias table");
    bynk::book::parse_aliases(&text).expect("the alias table is a JSON array of entries")
}

/// Every alias pins a section the bundle has, under the id the table spells (an alias that rots when a
/// heading is renamed fails here, not silently in a search).
#[test]
fn every_alias_pins_a_section_of_the_bundle() {
    let Some(book) = book() else { return };
    let missing: Vec<String> = alias_table()
        .iter()
        .filter(|a| section(book, &a.section).is_none())
        .map(|a| format!("{:?} pins {}", a.phrases, a.section))
        .collect();
    assert!(
        missing.is_empty(),
        "no such section id:\n{}",
        missing.join("\n")
    );
}

/// The phrases are lower-case words, and none is claimed by two entries (one question, one answer).
#[test]
fn the_alias_table_is_plain_lower_case_words_with_no_phrase_twice() {
    let mut seen = std::collections::BTreeSet::new();
    for a in alias_table() {
        assert!(!a.phrases.is_empty(), "{} has no phrase", a.section);
        for p in &a.phrases {
            assert!(
                !p.is_empty()
                    && p.chars().all(|c| c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || c == ' '
                        || c == '-'),
                "{p:?} is not lower-case plain words"
            );
            assert!(seen.insert(p.clone()), "the phrase {p:?} is claimed twice");
        }
    }
}

/// An alias phrase, searched for, leads with the section it pins.
#[test]
fn an_alias_phrase_finds_its_section_first() {
    let Some(book) = book() else { return };
    for a in alias_table() {
        for p in &a.phrases {
            let first = &search(book, p, 5, false)[0];
            assert_eq!(first.id, a.section, "{p:?} should lead with {}", a.section);
        }
    }
}

/// Each recipe's task phrases, asked as a plain-word query, find that recipe in the top three: the
/// point of a recipe is that a question in an agent's words reaches it.
#[test]
fn a_recipes_task_phrases_find_the_recipe() {
    let Some(book) = book() else { return };
    let dir = repo().join("site/src/content/docs/by-example/recipes");
    for entry in std::fs::read_dir(dir).expect("the recipes directory") {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "md") {
            continue;
        }
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        let tasks: Vec<String> = text
            .lines()
            .skip_while(|l| l.trim_end() != "tasks:")
            .skip(1)
            .map_while(|l| l.strip_prefix("  - "))
            .map(|t| t.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
            .collect();
        let recipe_page = format!("by-example/recipes/{stem}#");
        for task in tasks {
            let top: Vec<String> = search(book, &task, 3, false)
                .iter()
                .map(|s| s.id.clone())
                .collect();
            assert!(
                top.iter().any(|id| id.starts_with(&recipe_page)),
                "{task:?} should reach the recipe {stem} in the top three, got {top:?}"
            );
        }
    }
}
