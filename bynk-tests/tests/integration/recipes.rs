//! The recipes under Bynk by Example (`site/src/content/docs/by-example/recipes/*.md`; the
//! agent-onboarding track, D4): what a page must carry, and what keeps two answers from claiming one
//! question.
//!
//! Each ```bynk block of a recipe is compiled by `doc_examples` like a Book block. This file holds the
//! rest of the contract:
//!
//! - the front matter has a `title`, a `description` and three to eight `tasks`, each a lower-case
//!   plain-word phrase, the way an agent asks the question (the Book bundle prints them under the
//!   title, so search finds the page by them);
//! - a test recipe names an `anchor`, an example suite `bynk test` already runs in CI, and its
//!   ```bynk,fragment blocks, the test code the page shows, appear in that suite verbatim (whitespace
//!   aside), so the code on the page is code that runs;
//! - no two recipes claim a task phrase, and no recipe's phrase is also an alias phrase
//!   (`site/src/data/book-aliases.json`), so one question has one answer.
//!
//! The alias table's own sections are held to the Book bundle in `bynk/tests/book_golden.rs`, which
//! builds it.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn recipes_dir() -> PathBuf {
    repo().join("site/src/content/docs/by-example/recipes")
}

/// A recipe page: its path under the recipes directory, its front matter and its body.
struct Recipe {
    name: String,
    front: String,
    body: String,
}

fn recipes() -> Vec<Recipe> {
    let mut out = Vec::new();
    for entry in fs::read_dir(recipes_dir()).expect("the recipes directory") {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "md") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        let rest = text
            .strip_prefix("---\n")
            .unwrap_or_else(|| panic!("{} has no front matter", path.display()));
        let (front, body) = rest
            .split_once("\n---\n")
            .unwrap_or_else(|| panic!("{} has an unclosed front matter", path.display()));
        out.push(Recipe {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            front: front.to_string(),
            body: body.to_string(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The front-matter keys a recipe may use. The site's schema validates the shape of `tasks` and
/// `anchor`, but it does not refuse a key it does not know: a misspelt `anchor:` or `task:` is silently
/// dropped, so this is where it is caught.
const ALLOWED_KEYS: [&str; 5] = ["title", "description", "tasks", "anchor", "sidebar"];

/// The top-level keys of a front matter that a recipe may not use.
fn unknown_keys(front: &str) -> Vec<String> {
    front
        .lines()
        .filter(|l| !l.starts_with(' ') && !l.starts_with('#'))
        .filter_map(|l| l.split_once(':').map(|(k, _)| k.trim().to_string()))
        .filter(|k| !k.is_empty() && !ALLOWED_KEYS.contains(&k.as_str()))
        .collect()
}

/// A scalar front-matter field (`title: …`), unquoted.
fn field(front: &str, key: &str) -> Option<String> {
    front.lines().find_map(|l| {
        let v = l.strip_prefix(&format!("{key}:"))?.trim();
        (!v.is_empty()).then(|| v.trim_matches(|c| c == '"' || c == '\'').to_string())
    })
}

/// The `tasks:` list.
fn tasks(front: &str) -> Vec<String> {
    let mut lines = front.lines().skip_while(|l| l.trim_end() != "tasks:");
    lines.next();
    lines
        .map_while(|l| l.strip_prefix("  - "))
        .map(|t| t.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
        .collect()
}

/// Every ```bynk,fragment block of a page, whitespace-collapsed.
fn fragments(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut open: Option<Vec<&str>> = None;
    for line in body.lines() {
        let t = line.trim();
        match (&mut open, t) {
            (None, t) if t.starts_with("```bynk,fragment") => open = Some(Vec::new()),
            (Some(block), "```") => {
                out.push(squash(&block.join("\n")));
                open = None;
            }
            (Some(block), _) => block.push(line),
            _ => {}
        }
    }
    out
}

/// The text with every run of whitespace one space, so a block is compared by its tokens.
fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn every_recipe_carries_its_front_matter() {
    for r in recipes() {
        assert!(
            unknown_keys(&r.front).is_empty(),
            "{} uses front-matter key(s) {:?}; a recipe may use only {ALLOWED_KEYS:?}",
            r.name,
            unknown_keys(&r.front)
        );
        let title = field(&r.front, "title");
        assert!(
            title.as_deref().is_some_and(|t| !t.is_empty()),
            "{} has no title",
            r.name
        );
        assert!(
            field(&r.front, "description").is_some(),
            "{} has no description",
            r.name
        );
        let tasks = tasks(&r.front);
        assert!(
            (3..=8).contains(&tasks.len()),
            "{} needs three to eight `tasks`, has {}",
            r.name,
            tasks.len()
        );
        for t in &tasks {
            assert!(
                !t.is_empty()
                    && t.chars().all(|c| c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || c == ' '
                        || c == '-'),
                "{}: task {t:?} is not lower-case plain words",
                r.name
            );
        }
        assert!(
            r.body.contains("```bynk"),
            "{} shows no ```bynk block, and a recipe is compiled code",
            r.name
        );
    }
}

#[test]
fn a_test_recipes_code_is_in_the_suite_it_is_anchored_to() {
    for r in recipes() {
        let Some(anchor) = field(&r.front, "anchor") else {
            continue;
        };
        let path = repo().join(&anchor);
        let suite = fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("{}: anchor {anchor} is not a file", r.name));
        assert!(
            Path::new(&anchor).starts_with("examples") && anchor.ends_with(".bynk"),
            "{}: an anchor is a suite under examples/, not {anchor}",
            r.name
        );
        let suite = squash(&suite);
        let shown = fragments(&r.body);
        assert!(
            !shown.is_empty(),
            "{} names an anchor but shows no ```bynk,fragment test code",
            r.name
        );
        for code in shown {
            // `contains("")` is always true, so an empty fragment would match any suite.
            assert!(
                !code.is_empty(),
                "{} shows an empty ```bynk,fragment block",
                r.name
            );
            assert!(
                suite.contains(&code),
                "{}: this test code is not in {anchor}, so it is not code that runs:\n{code}",
                r.name
            );
        }
    }
}

#[test]
fn no_two_answers_claim_one_question() {
    let mut claimed: BTreeMap<String, String> = BTreeMap::new();
    let aliases: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(repo().join("site/src/data/book-aliases.json"))
            .expect("the alias table"),
    )
    .expect("the alias table is JSON");
    for entry in aliases.as_array().expect("an array of entries") {
        for p in entry["phrases"].as_array().expect("phrases") {
            let p = p.as_str().expect("a phrase").to_string();
            let who = format!("an alias for {}", entry["section"].as_str().unwrap_or("?"));
            if let Some(other) = claimed.insert(p.clone(), who.clone()) {
                panic!("the phrase {p:?} is claimed twice: {other} and {who}");
            }
        }
    }
    for r in recipes() {
        for t in tasks(&r.front) {
            let who = format!("the recipe {}", r.name);
            if let Some(other) = claimed.insert(t.clone(), who.clone()) {
                panic!("the phrase {t:?} is claimed twice: {other} and {who}");
            }
        }
    }
}

#[test]
fn a_misspelt_front_matter_key_is_refused() {
    assert!(
        unknown_keys("title: T\ndescription: D\ntasks:\n  - a b\nsidebar:\n  order: 1").is_empty()
    );
    assert_eq!(
        unknown_keys("title: T\nanchors: examples/x/tests/x.bynk"),
        ["anchors"]
    );
    assert_eq!(unknown_keys("title: T\ntask:\n  - a b"), ["task"]);
    // A nested key is its parent's, not a top-level one.
    assert!(unknown_keys("sidebar:\n  order: 1\n  badge: x").is_empty());
}

#[test]
fn fragments_finds_an_indented_fence_and_keeps_an_empty_one() {
    // A fence inside a list item is indented; its body is found, and whitespace is squashed.
    let page =
        "- an item\n\n  ```bynk,fragment\n  case \"a\" {\n    expect 1 == 1\n  }\n  ```\n\ntext\n";
    assert_eq!(fragments(page), ["case \"a\" { expect 1 == 1 }"]);
    // An empty fragment is found as `""`, which the anchor test refuses.
    assert_eq!(fragments("```bynk,fragment\n```\n"), [""]);
    // Other fences are not fragments.
    assert!(fragments("```bynk\nfn f() -> Int { 1 }\n```\n").is_empty());
    assert_eq!(squash("a \n\t b   c"), "a b c");
}
