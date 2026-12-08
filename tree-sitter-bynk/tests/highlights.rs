//! `queries/highlights.scm` against the grammar it colours (#5157).
//!
//! The query file is what tree-sitter editors (Zed, Neovim, Helix) and the playground read, and
//! nothing else loads it: a capture naming a node the grammar no longer has, or a contextual keyword
//! nobody captured, fails silently, as plain text. So the query is compiled against the grammar, and
//! the contextual keywords of `seed_stmt` (`seed`, `raw`, `at`) are checked to be coloured as
//! keywords inside the statement and left as identifiers everywhere else.

use std::fs;
use std::path::PathBuf;

use tree_sitter::{Parser, Query, QueryCursor, StreamingIterator};

fn highlights() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("queries/highlights.scm");
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn language() -> tree_sitter::Language {
    tree_sitter_bynk::LANGUAGE.into()
}

/// The text of every node `highlights.scm` captures as `@keyword` in `src`, in source order.
fn keywords(src: &str) -> Vec<String> {
    let mut parser = Parser::new();
    parser.set_language(&language()).expect("language");
    let tree = parser.parse(src, None).expect("parse");
    assert!(
        !tree.root_node().has_error(),
        "the sample parses cleanly: {}",
        tree.root_node().to_sexp()
    );
    let query = Query::new(&language(), &highlights()).expect("highlights.scm compiles");
    let names = query.capture_names();
    let mut cursor = QueryCursor::new();
    let mut found: Vec<(usize, String)> = Vec::new();
    let keyword = names
        .iter()
        .position(|n| *n == "keyword")
        .expect("highlights.scm captures @keyword") as u32;
    let mut matches = cursor.matches(&query, tree.root_node(), src.as_bytes());
    while let Some(m) = matches.next() {
        for node in m.nodes_for_capture_index(keyword) {
            found.push((node.start_byte(), src[node.byte_range()].to_string()));
        }
    }
    found.sort();
    found.dedup();
    found.into_iter().map(|(_, text)| text).collect()
}

#[test]
fn highlights_compile_against_the_grammar() {
    Query::new(&language(), &highlights()).expect("highlights.scm compiles");
}

#[test]
fn the_contextual_words_of_a_seed_statement_are_keywords_inside_it() {
    let src = r#"suite shop

case "c" {
  seed Cart("a") raw "{}"
  seed Cart("b") at 1 { owner: "ann" }
  expect true
}
"#;
    let words = keywords(src);
    for (word, times) in [("seed", 2), ("raw", 1), ("at", 1)] {
        assert_eq!(
            words.iter().filter(|w| *w == word).count(),
            times,
            "`{word}` is a keyword in a `seed` statement; captured keywords: {words:?}"
        );
    }
}

#[test]
fn the_same_words_stay_identifiers_elsewhere() {
    let src = r#"context shop

fn f(seed: Int, raw: Int, at: Int) -> Int {
  let total = seed + raw + at
  total
}
"#;
    let words = keywords(src);
    for word in ["seed", "raw", "at"] {
        assert!(
            !words.iter().any(|w| w == word),
            "`{word}` is an ordinary name outside a `seed` statement; captured keywords: {words:?}"
        );
    }
}
