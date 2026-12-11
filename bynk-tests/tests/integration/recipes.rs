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
//! - a recipe that shows a suite (a ```bynk,fragment block that opens `suite <unit>`) is **run**: its
//!   ```bynk units and its suites are written out as a project and `bynk test` runs it, so the test code
//!   on the page is code that passes (`doc_examples` compiles the units and parses the suites);
//! - no two recipes claim a task phrase, and no recipe's phrase is also an alias phrase
//!   (`site/src/data/book-aliases.json`), so one question has one answer.
//!
//! The alias table's own sections are held to the Book bundle in `bynk/tests/book_golden.rs`, which
//! builds it.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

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

/// The front-matter keys a recipe may use. The site's schema validates the shape of `tasks`, but it
/// does not refuse a key it does not know: a misspelt `tasks:` or `task:` is silently dropped, so this
/// is where it is caught.
const ALLOWED_KEYS: [&str; 4] = ["title", "description", "tasks", "sidebar"];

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

/// One fenced block of a page: its info string (`bynk,fragment`) and its body.
struct Fence {
    info: String,
    body: String,
}

fn fences(body: &str) -> Vec<Fence> {
    let mut out = Vec::new();
    let mut open: Option<(String, Vec<&str>)> = None;
    for line in body.lines() {
        let t = line.trim();
        match &mut open {
            None => {
                if let Some(info) = t.strip_prefix("```")
                    && !info.is_empty()
                {
                    open = Some((info.to_string(), Vec::new()));
                }
            }
            Some((info, block)) => {
                if t == "```" {
                    out.push(Fence {
                        info: info.clone(),
                        body: block.join("\n"),
                    });
                    open = None;
                } else {
                    block.push(line);
                }
            }
        }
    }
    out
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

fn tool_exists(name: &str) -> bool {
    let finder = if cfg!(windows) { "where" } else { "which" };
    Command::new(finder)
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// The unit a block declares: its header line (`context a.b`, `commons a.b`, `suite a.b`) split into the
/// keyword and the dotted name.
fn header(body: &str) -> Option<(&str, &str)> {
    let first = body.lines().map(str::trim).find(|l| !l.is_empty())?;
    let (keyword, rest) = first.split_once(' ')?;
    let name = rest.split(|c: char| c.is_whitespace() || c == '{').next()?;
    matches!(keyword, "context" | "commons" | "suite").then_some((keyword, name))
}

/// A recipe that shows a suite is run: the page's units (plain ```bynk and ```bynk,project=… blocks that
/// open `context` or `commons`) and its suites (```bynk,fragment blocks that open `suite`) are written
/// out as a project, and `bynk test` must pass every case. A page that shows no suite is left to
/// `doc_examples`, which compiles its blocks.
#[test]
fn a_recipes_suites_run_and_pass() {
    if cfg!(windows) {
        eprintln!("skipping on Windows: `bynk test` runner detection is Unix-only");
        return;
    }
    let runnable = tool_exists("tsx") || (tool_exists("tsc") && tool_exists("node"));
    let mut ran = 0;
    for r in recipes() {
        let blocks = fences(&r.body);
        let suites: Vec<&Fence> = blocks
            .iter()
            .filter(|f| {
                f.info == "bynk,fragment" && header(&f.body).is_some_and(|(k, _)| k == "suite")
            })
            .collect();
        if suites.is_empty() {
            continue;
        }
        if !runnable {
            assert!(
                std::env::var("BYNK_REQUIRE_TSC").is_err(),
                "no TypeScript runner on PATH, but BYNK_REQUIRE_TSC is set"
            );
            eprintln!("skipping: no TypeScript runner (tsx or tsc+node) on PATH");
            return;
        }
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("recipes")
            .join(r.name.trim_end_matches(".md"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/tests")).unwrap();
        fs::write(
            root.join("bynk.toml"),
            "[project]\nname = \"recipe\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let mut cases = 0;
        let mut units: BTreeMap<String, Option<String>> = BTreeMap::new();
        let groups: std::collections::BTreeSet<&str> = blocks
            .iter()
            .filter(|f| f.info.starts_with("bynk,project="))
            .map(|f| f.info.as_str())
            .collect();
        assert!(
            groups.len() <= 1,
            "{}: a recipe with suites mixes project groups {groups:?}; its suites run against one project",
            r.name
        );
        for f in &blocks {
            let plain = f.info == "bynk" || f.info.starts_with("bynk,project=");
            match header(&f.body) {
                Some((kind, name)) if plain && kind != "suite" => {
                    let group = f.info.strip_prefix("bynk,project=").map(str::to_string);
                    if let Some(prev) = units.insert(name.to_string(), group.clone()) {
                        panic!(
                            "{}: the unit {name} is shown twice (project groups {prev:?} and {group:?}); a recipe with suites shows each unit once, so the suites test the version the page means",
                            r.name
                        );
                    }
                    let path = root
                        .join("src")
                        .join(name.replace('.', "/"))
                        .with_extension("bynk");
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, &f.body).unwrap();
                }
                Some(("suite", name)) if f.info == "bynk,fragment" => {
                    cases += f
                        .body
                        .lines()
                        .filter(|l| l.trim_start().starts_with("case \""))
                        .count();
                    fs::write(
                        root.join("src/tests").join(format!("{name}.test.bynk")),
                        &f.body,
                    )
                    .unwrap();
                }
                _ => {}
            }
        }
        let out = Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
            .arg("test")
            .arg(&root)
            .arg("--output")
            .arg(root.join("out"))
            .env("NO_COLOR", "1")
            .output()
            .expect("run bynk test");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let tally = format!("{cases} passed, 0 failed");
        let counted = text.match_indices(&tally).any(|(i, _)| {
            !text[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_digit())
        });
        assert!(
            out.status.success() && counted,
            "{}: the suites on the page should pass all {cases} cases:\n{text}",
            r.name
        );
        ran += 1;
    }
    eprintln!("ran the suites of {ran} recipe(s)");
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
    assert_eq!(unknown_keys("title: T\ntask:\n  - a b"), ["task"]);
    // `anchor` was a field before recipes' suites were run; it is not one now.
    assert_eq!(
        unknown_keys("title: T\nanchor: examples/x/tests/x.bynk"),
        ["anchor"]
    );
    // A nested key is its parent's, not a top-level one.
    assert!(unknown_keys("sidebar:\n  order: 1\n  badge: x").is_empty());
}

#[test]
fn fences_finds_an_indented_fence_and_header_reads_a_unit() {
    // A fence inside a list item is indented; its body is found.
    let page = "- an item\n\n  ```bynk,fragment\n  suite a.b\n  ```\n\n```bynk\ncontext a.b\n```\n";
    let found = fences(page);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].info, "bynk,fragment");
    assert_eq!(header(&found[0].body), Some(("suite", "a.b")));
    assert_eq!(header(&found[1].body), Some(("context", "a.b")));
    // Not a unit.
    assert_eq!(header("fn f() -> Int { 1 }"), None);
}
