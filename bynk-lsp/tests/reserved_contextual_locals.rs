//! #5092: a local named after a reserved-contextual keyword (`fn f(event: Int)`). These words
//! still lex as their own tokens, so the editor's local features, which find a name by looking for
//! an `Ident`, used to skip them: hover, go-to-definition, find-references and the semantic
//! `parameter`/`variable` colouring did nothing on such a local. Every test iterates
//! `RESERVED_CONTEXTUAL`, so a word added to the tier later is covered without a change here.

use bynk_lsp::{hover, index_queries};
use bynk_syntax::keywords::RESERVED_CONTEXTUAL;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tower_lsp::lsp_types::Url;

const PATH: &str = "demo/names.bynk";

/// The unit header, which no word is searched for in (`commons` is one of the words).
const HEADER: &str = "commons demo.names\n\n";

/// A function whose parameter is `word`, and a `let` whose binding is `word`, each used in the body.
fn source_for(word: &str) -> String {
    format!(
        "{HEADER}\
         fn f({word}: Int) -> Int {{\n  \
           let doubled = {word} * 2\n  \
           doubled + {word}\n}}\n\n\
         fn g(n: Int) -> Int {{\n  \
           let {word} = n + 1\n  \
           {word} * 2\n}}\n"
    )
}

struct Fixture {
    word: String,
    src: String,
    root: PathBuf,
    result: bynk_ide::ProjectDiagnostics,
}

fn analyse(word: &str) -> Fixture {
    let src = source_for(word);
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "bynk-lsp-reserved-contextual-{word}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    let path = root.join(PATH);
    fs::create_dir_all(path.parent().expect("parent")).expect("create dir");
    fs::write(&path, &src).expect("write file");
    let root = root.canonicalize().unwrap_or(root);
    let sources =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::SingleTree(root.clone()));
    let result = bynk_ide::diagnose_project(&root, &sources);
    let errors: Vec<String> = result
        .files
        .iter()
        .flat_map(|f| &f.diagnostics)
        .chain(&result.unattributed)
        .filter(|d| d.severity == bynk_syntax::Severity::Error)
        .map(|d| format!("{}: {}", d.error.category, d.error.message))
        .collect();
    assert!(
        errors.is_empty(),
        "`{word}` as a local should check cleanly: {errors:?}\n{src}"
    );
    Fixture {
        word: word.to_string(),
        src,
        root,
        result,
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    /// The byte offset of the `n`th occurrence of `word` as a whole word, after the header.
    fn nth(&self, n: usize) -> usize {
        let w = &self.word;
        let mut found = Vec::new();
        for (at, _) in self
            .src
            .match_indices(w.as_str())
            .filter(|(at, _)| *at >= HEADER.len())
        {
            let before = self.src[..at].chars().next_back();
            let after = self.src[at + w.len()..].chars().next();
            let edge = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            if edge(before) && edge(after) {
                found.push(at);
            }
        }
        found[n]
    }

    fn locals(&self) -> &[bynk_check::locals::LocalBinding] {
        self.result
            .locals
            .get(&PathBuf::from(PATH))
            .expect("the file has locals")
    }

    fn hover(&self, offset: usize) -> Option<String> {
        let rel = PathBuf::from(PATH);
        let snapshots: HashMap<PathBuf, String> = HashMap::from([(rel.clone(), self.src.clone())]);
        let uri = Url::parse("file:///names.bynk").unwrap();
        let r = &self.result;
        hover::hover_content(&hover::HoverInput {
            analysis: Some(hover::HoverAnalysis {
                index: &r.index,
                snapshots: &snapshots,
                locals: &r.locals,
                expr_types: &r.expr_types,
                tys: &r.ty_intern,
                rel: &rel,
                offset,
                capability_paths: &r.capability_paths,
                project_root: &self.root,
                doc_scope: &r.doc_scope,
                boundary_info: &r.boundary_info,
                context_count: bynk_ide::wire_contract::real_context_count(
                    &r.boundary_info,
                    &r.unit_sources,
                ),
                analytics: &r.analytics,
            }),
            doc: Some((&self.src, offset)),
            path: uri.to_file_path().ok().as_deref(),
            files: None,
        })
    }
}

/// The words, each checked in a fixture of its own.
fn each_word(check: impl Fn(&Fixture)) {
    assert!(!RESERVED_CONTEXTUAL.is_empty());
    for word in RESERVED_CONTEXTUAL {
        check(&analyse(word));
    }
}

#[test]
fn a_local_named_after_a_contextual_keyword_is_a_local() {
    each_word(|f| {
        let names: Vec<&str> = f.locals().iter().map(|l| l.name.as_str()).collect();
        assert!(
            names.iter().filter(|n| **n == f.word).count() >= 2,
            "`{}` should be recorded as a parameter and as a `let`: {names:?}",
            f.word
        );
    });
}

#[test]
fn hover_describes_the_local() {
    each_word(|f| {
        // The parameter's declaration and a use of it, then the `let` binding and its use.
        for (at, kind) in [(0, "param"), (1, "param"), (3, "let"), (4, "let")] {
            let hover = f
                .hover(f.nth(at) + 1)
                .unwrap_or_else(|| panic!("hover on `{}` (occurrence {at}) gave nothing", f.word));
            assert!(
                hover.contains(&format!("{kind} {}: Int", f.word)),
                "hover on `{}` (occurrence {at}): {hover}",
                f.word
            );
        }
    });
}

#[test]
fn definition_goes_to_the_binding() {
    each_word(|f| {
        let locals = f.locals();
        // `f`'s parameter: occurrences 0 (declaration), 1 and 2 (uses).
        for at in [0, 1, 2] {
            let def = bynk_ide::locals_nav::local_definition_at(locals, &f.src, f.nth(at) + 1)
                .unwrap_or_else(|| panic!("no definition for `{}` (occurrence {at})", f.word));
            assert_eq!(def.start, f.nth(0), "`{}` (occurrence {at})", f.word);
        }
        // `g`'s `let`: occurrences 3 (declaration) and 4 (use); not `f`'s parameter.
        for at in [3, 4] {
            let def = bynk_ide::locals_nav::local_definition_at(locals, &f.src, f.nth(at) + 1)
                .unwrap_or_else(|| panic!("no definition for `{}` (occurrence {at})", f.word));
            assert_eq!(def.start, f.nth(3), "`{}` (occurrence {at})", f.word);
        }
    });
}

#[test]
fn references_find_every_use_in_scope_and_only_those() {
    each_word(|f| {
        let sites = |at: usize| -> Vec<usize> {
            bynk_ide::locals_nav::local_sites_at(f.locals(), &f.src, f.nth(at) + 1)
                .unwrap_or_else(|| panic!("no sites for `{}` (occurrence {at})", f.word))
                .iter()
                .map(|s| s.start)
                .collect()
        };
        // The declaration first, then its uses; `g`'s binding does not leak into `f`.
        assert_eq!(sites(1), vec![f.nth(0), f.nth(1), f.nth(2)], "{}", f.word);
        assert_eq!(sites(4), vec![f.nth(3), f.nth(4)], "{}", f.word);
    });
}

/// `(line, column, length, type)` of each semantic token, decoded from the delta encoding.
fn decoded(tokens: &[tower_lsp::lsp_types::SemanticToken]) -> Vec<(u32, u32, u32, u32)> {
    let (mut line, mut col) = (0u32, 0u32);
    tokens
        .iter()
        .map(|t| {
            if t.delta_line > 0 {
                line += t.delta_line;
                col = t.delta_start;
            } else {
                col += t.delta_start;
            }
            (line, col, t.length, t.token_type)
        })
        .collect()
}

#[test]
fn semantic_tokens_colour_the_local_not_a_keyword() {
    each_word(|f| {
        let path = PathBuf::from(PATH);
        let local_tokens = bynk_ide::locals_nav::local_token_sites(f.locals(), &f.src);
        for at in 0..=4 {
            assert!(
                local_tokens
                    .iter()
                    .any(|(s, decl)| s.start == f.nth(at) && *decl == matches!(at, 0 | 3)),
                "`{}` (occurrence {at}) should be a local token: {local_tokens:?}",
                f.word
            );
        }
        let tokens = index_queries::semantic_tokens(
            &f.result.index,
            &local_tokens,
            &[],
            &path,
            &f.src,
            None,
        );
        let legend = index_queries::semantic_tokens_legend();
        let variable = legend
            .token_types
            .iter()
            .position(|t| t.as_str() == "variable")
            .expect("`variable` is in the legend") as u32;
        let decoded = decoded(&tokens);
        for at in 0..=4 {
            let off = f.nth(at);
            let line = f.src[..off].matches('\n').count() as u32;
            let col = (off - f.src[..off].rfind('\n').map_or(0, |n| n + 1)) as u32;
            let here: Vec<u32> = decoded
                .iter()
                .filter(|(l, c, _, _)| (*l, *c) == (line, col))
                .map(|(_, _, _, ty)| *ty)
                .collect();
            assert_eq!(
                here.len(),
                1,
                "exactly one token on `{}` (occurrence {at}): {decoded:?}",
                f.word
            );
            assert_eq!(
                here[0], variable,
                "`{}` (occurrence {at}) should be a variable token, not a keyword: {decoded:?}",
                f.word
            );
        }
    });
}

/// Rename: a local is not renameable from the editor (the index does not cover it), and a local
/// named after a contextual keyword is refused as any other local is, not planned partially.
#[test]
fn rename_treats_the_local_as_any_other_local() {
    each_word(|f| {
        let path = Path::new(PATH);
        for at in [0, 1, 3] {
            assert!(
                index_queries::prepare_rename(&f.result.index, path, f.nth(at) + 1).is_none(),
                "`{}` (occurrence {at}) is a local, which the index does not rename",
                f.word
            );
        }
    });
}
