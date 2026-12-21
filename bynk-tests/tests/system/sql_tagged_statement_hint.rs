//! A `"""sql` string that is the SQL text of a `D1` statement is hinted: `sql"""…"""` writes the same
//! statement with its values as holes. The hint is raised only in a project that already allows
//! `bynk.sql.typed`. `--fix=bynk.sql.tagged_statement` rewrites a statement written inline, with a
//! list written at the same call as its `params`, and leaves every other shape as a suggestion.

use std::path::{Path, PathBuf};

use bynk_driver::fix::{Scope, plan_project_in};
use bynk_syntax::Severity;
use bynk_syntax::error::Applicability;

const CODE: &str = "bynk.sql.tagged_statement";

const MIGRATION: &str = "CREATE TABLE entries (id TEXT PRIMARY KEY, qty INTEGER NOT NULL, \
     live INTEGER NOT NULL, note TEXT);\n";

/// A project whose one context holds `body` after its header, with or without the opt-in.
fn project(body: &str, allowed: bool) -> PathBuf {
    project_on("D1", body, allowed)
}

/// [`project`] on the backend `base` (`D1`, `Postgres` or `MySql`).
fn project_on(base: &str, body: &str, allowed: bool) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "bynk-sql-tagged-statement-{}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(dir.join("src/shop")).unwrap();
    std::fs::create_dir_all(dir.join("migrations/shop-ledger-ledger")).unwrap();
    let unstable = if allowed {
        let extra = match base {
            "D1" => String::new(),
            other => format!(", \"bynk.cloudflare.{other}\""),
        };
        format!("\n[unstable]\nallow = [\"bynk.sql.typed\"{extra}]\n")
    } else {
        String::new()
    };
    let imports = match base {
        "D1" => "D1, Sql, SqlStatement, SqlValue".to_string(),
        "Postgres" => "Postgres, Sql, PgStatement, PgValue".to_string(),
        _ => "MySql, Sql, MySqlStatement, MySqlValue".to_string(),
    };
    std::fs::write(
        dir.join("bynk.toml"),
        format!("[project]\nname = \"tagged\"\nversion = \"0.1.0\"\n\n[paths]\ninclude = [\"src\"]\n{unstable}"),
    )
    .unwrap();
    std::fs::write(
        dir.join("migrations/shop-ledger-ledger/0001_create.sql"),
        MIGRATION,
    )
    .unwrap();
    std::fs::write(
        dir.join("src/shop/ledger.bynk"),
        format!(
            "context shop.ledger\n\n\
             consumes bynk\n\
             consumes bynk.cloudflare {{ {imports} }}\n\n\
             capability Ledger = {base}\n\n{body}"
        ),
    )
    .unwrap();
    dir
}

/// A service whose handler runs `statements`, one per line.
fn handler(statements: &str) -> String {
    format!(
        "service api from http {{\n  on GET(\"/run\") () -> Effect[HttpResult[String]] by Visitor given Ledger {{\n\
         {statements}\n    Ok(\"done\")\n  }}\n}}\n"
    )
}

/// The hints the project raises, with the machine-applicable suggestions of each.
fn hints(dir: &Path) -> Vec<bynk_syntax::CompileError> {
    let overlay =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::Project(dir.to_path_buf()));
    let result = bynk_ide::diagnose_project_with(
        &bynk_ide::AnalysisRoots::Project(dir.to_path_buf()),
        &overlay,
        &bynk_ide::SchemaLock::Off,
    );
    result
        .files
        .into_iter()
        .flat_map(|f| f.diagnostics.into_iter().map(|d| d.error))
        .filter(|e| e.category == CODE)
        .collect()
}

/// Every diagnostic the project raises, as its code and message.
fn diagnostics(dir: &Path) -> Vec<String> {
    let overlay =
        bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::Project(dir.to_path_buf()));
    bynk_ide::diagnose_project_with(
        &bynk_ide::AnalysisRoots::Project(dir.to_path_buf()),
        &overlay,
        &bynk_ide::SchemaLock::Off,
    )
    .files
    .into_iter()
    .flat_map(|f| {
        f.diagnostics
            .into_iter()
            .map(|d| format!("{}: {}", d.error.category, d.error.message))
    })
    .collect()
}

fn machine(e: &bynk_syntax::CompileError) -> usize {
    e.suggestions
        .iter()
        .filter(|s| s.applicability == Applicability::MachineApplicable)
        .count()
}

/// What `--fix=bynk.sql.tagged_statement` makes of the context file; `None` when it changes nothing.
fn fixed(dir: &Path) -> Option<String> {
    let scope = Scope::codes(&[CODE.to_string()]).unwrap();
    let plan = plan_project_in(dir, &scope)
        .expect("the project reads")
        .expect("the fix is not refused");
    plan.files.into_iter().next().map(|f| f.fixed)
}

fn ledger(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("src/shop/ledger.bynk")).unwrap()
}

#[test]
fn an_inline_statement_is_hinted_and_fixed() {
    let body = handler(
        "    let low = 1\n    let high = 9\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ?1 AND qty < ?2\n      \"\"\", [Integer(low), Integer(high)])",
    );
    let dir = project(&body, true);
    let found = hints(&dir);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(Severity::for_error(&found[0]), Severity::Hint);
    assert_eq!(machine(&found[0]), 1);
    let text = fixed(&dir).expect("the statement is rewritten");
    assert!(
        text.contains(
            "Ledger.all(sql\"\"\"\n      SELECT id FROM entries WHERE qty > \\(low) AND qty < \\(high)\n      \"\"\")"
        ),
        "{text}"
    );
    assert!(!text.contains("\"\"\"sql"), "{text}");
    // The result is a program the checker takes, and it draws no further hint.
    std::fs::write(dir.join("src/shop/ledger.bynk"), &text).unwrap();
    assert!(hints(&dir).is_empty(), "{:?}", hints(&dir));
    assert_eq!(diagnostics(&dir), Vec::<String>::new());
}

#[test]
fn a_hint_without_the_opt_in_is_silent() {
    let body = handler(
        "    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries\n      \"\"\", [])",
    );
    let dir = project(&body, false);
    assert!(hints(&dir).is_empty());
}

#[test]
fn an_untagged_string_is_not_hinted() {
    let body = handler(
        "    let rows <- Ledger.all(\"\"\"\n      SELECT id FROM entries\n      \"\"\", [])",
    );
    let dir = project(&body, true);
    assert!(hints(&dir).is_empty());
}

#[test]
fn a_reused_bare_name_is_repeated_and_other_variants_keep_their_constructor() {
    let body = handler(
        "    let id = \"a\"\n    let when = 5\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE id = ?1 OR note = ?1 AND qty > ?2 -- why?\n      \"\"\", [Text(id), SqlValue.Null])",
    );
    let dir = project(&body, true);
    let _ = body;
    let found = hints(&dir);
    assert_eq!(found.len(), 1, "{found:?}");
    // `SqlValue.Null` is not a wrapping variant, so it stays; the program is otherwise unchanged.
    assert_eq!(machine(&found[0]), 1, "{found:?}");
    let text = fixed(&dir).unwrap();
    assert!(
        text.contains("id = \\(id) OR note = \\(id) AND qty > \\(SqlValue.Null) -- why?"),
        "{text}"
    );
}

#[test]
fn a_question_mark_in_a_string_or_comment_is_not_a_placeholder() {
    let body = handler(
        "    let low = 1\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE note = 'why?' AND qty > ?1 /* ?2 */\n      \"\"\", [Integer(low)])",
    );
    let dir = project(&body, true);
    let text = fixed(&dir).unwrap();
    assert!(
        text.contains("note = 'why?' AND qty > \\(low) /* ?2 */"),
        "{text}"
    );
}

#[test]
fn a_statement_without_parameters_loses_its_empty_list() {
    let body = handler(
        "    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries\n      \"\"\", [])",
    );
    let dir = project(&body, true);
    let text = fixed(&dir).unwrap();
    assert!(
        text.contains("Ledger.all(sql\"\"\"\n      SELECT id FROM entries\n      \"\"\")"),
        "{text}"
    );
}

/// Each of these is hinted, and offers no machine-applicable fix: the file is left as it was.
#[test]
fn an_unsafe_shape_is_a_suggestion_only() {
    let cases: &[(&str, &str)] = &[
        // A shared list, not written at the call.
        (
            "    let day = [Integer(1)]\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ?1\n      \"\"\", day)",
            "a shared parameter list",
        ),
        // A reused `?N` whose value is not a bare name.
        (
            "    let n = 1\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ?1 OR qty < ?1\n      \"\"\", [Integer(n + 1)])",
            "a reused computed value",
        ),
        // The counts disagree (already `sql_param_count`).
        (
            "    let n = 1\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ?1 AND qty < ?2\n      \"\"\", [Integer(n)])",
            "a count mismatch",
        ),
        // A positional `?`.
        (
            "    let n = 1\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ?\n      \"\"\", [Integer(n)])",
            "a bare `?`",
        ),
        // A backslash in the text, which a `sql` literal would read as an escape.
        (
            "    let n = 1\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE note = 'a\\\\b' AND qty > ?1\n      \"\"\", [Integer(n)])",
            "a backslash",
        ),
    ];
    for (statement, why) in cases {
        let dir = project(&handler(statement), true);
        let before = ledger(&dir);
        let found = hints(&dir);
        assert_eq!(found.len(), 1, "{why}: {found:?}");
        assert_eq!(machine(&found[0]), 0, "{why}: {found:?}");
        assert!(
            found[0].notes.iter().any(|n| n.contains("`--fix` leaves")),
            "{why}: {found:?}"
        );
        assert_eq!(fixed(&dir), None, "{why}");
        assert_eq!(ledger(&dir), before, "{why}");
    }
}

#[test]
fn a_constant_statement_suggests_the_function_form_and_is_not_rewritten() {
    let body = format!(
        "const Recent: String = \"\"\"sql\n  SELECT id FROM entries WHERE qty > ?1 AND qty < ?2\n  \"\"\"\n\n{}",
        handler(
            "    let rows <- Ledger.all(Recent, [Integer(1), Integer(2)])\n    let again <- Ledger.all(Recent, [Integer(3), Integer(4)])"
        )
    );
    let dir = project(&body, true);
    let found = hints(&dir);
    // One hint for the constant, however many statements use it.
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(machine(&found[0]), 0);
    let note = found[0].notes.join(" ");
    assert!(
        note.contains("fn recentSql(a: A, b: B) -> Sql"),
        "the function form is named: {note}"
    );
    assert_eq!(fixed(&dir), None);
}

#[test]
fn a_sql_statement_record_is_hinted_and_not_rewritten() {
    let body = format!(
        "fn pair() -> SqlStatement {{\n  SqlStatement {{ sql: \"\"\"sql\n    SELECT id FROM entries WHERE qty > ?1\n    \"\"\", params: [Integer(1)] }}\n}}\n\n{}",
        handler("    Ok(\"x\")")
    );
    let body = body.replace("    Ok(\"x\")\n    Ok(\"done\")", "    Ok(\"done\")");
    let dir = project(&body, true);
    let found = hints(&dir);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(machine(&found[0]), 0);
    assert_eq!(fixed(&dir), None);
}

#[test]
fn a_constant_of_another_file_is_hinted_at_its_use() {
    let body = handler("    let rows <- Ledger.all(Recent, [Integer(1)])");
    let dir = project(&body, true);
    let text = ledger(&dir).replace("consumes bynk\n", "uses shop.queries\nconsumes bynk\n");
    std::fs::write(dir.join("src/shop/ledger.bynk"), text).unwrap();
    std::fs::write(
        dir.join("src/shop/queries.bynk"),
        "commons shop.queries\n\nconst Recent: String = \"\"\"sql\n  SELECT id FROM entries WHERE qty > ?1\n  \"\"\"\n",
    )
    .unwrap();
    let found = hints(&dir);
    assert_eq!(found.len(), 1, "{found:?} {:?}", diagnostics(&dir));
    assert_eq!(machine(&found[0]), 0);
    assert!(found[0].notes.join(" ").contains("fn recentSql("));
    assert_eq!(fixed(&dir), None);
}

#[test]
fn another_language_tag_is_not_hinted() {
    let body = handler(
        "    let rows <- Ledger.all(\"\"\"regex\n      SELECT id FROM entries\n      \"\"\", [])",
    );
    let dir = project(&body, true);
    assert!(hints(&dir).is_empty());
}

/// The statement the fix turns the one at `Ledger.all` into, on a backend that is not D1.
fn fixed_on(base: &str, statement: &str) -> (PathBuf, String) {
    let dir = project_on(base, &handler(statement), true);
    let text = fixed(&dir).expect("the statement is rewritten");
    (dir, text)
}

#[test]
fn a_postgres_statement_is_hinted_and_fixed() {
    let (dir, text) = fixed_on(
        "Postgres",
        "    let low = 1\n    let js = \"{}\"\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > $1 AND qty < $1 + 10 AND note = $2 AND '$3' = '?'\n      \"\"\", [PgInteger(low), PgJson(js)])",
    );
    assert!(
        text.contains(
            "Ledger.all(sql\"\"\"\n      SELECT id FROM entries WHERE qty > \\(low) AND qty < \\(low) + 10 AND note = \\(PgJson(js)) AND '$3' = '?'\n      \"\"\")"
        ),
        "{text}"
    );
    std::fs::write(dir.join("src/shop/ledger.bynk"), &text).unwrap();
    assert!(hints(&dir).is_empty(), "{:?}", hints(&dir));
    assert_eq!(diagnostics(&dir), Vec::<String>::new());
}

#[test]
fn a_mysql_statement_reads_its_question_marks_in_order() {
    let (dir, text) = fixed_on(
        "MySql",
        "    let a = 1\n    let b = \"x\"\n    let u = \"7\"\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ? AND note = ? -- ?\n        AND big = ?\n      \"\"\", [MySqlInteger(a), MySqlText(b), MySqlUnsigned(u)])",
    );
    assert!(
        text.contains("qty > \\(a) AND note = \\(b) -- ?\n        AND big = \\(MySqlUnsigned(u))"),
        "{text}"
    );
    std::fs::write(dir.join("src/shop/ledger.bynk"), &text).unwrap();
    assert!(hints(&dir).is_empty(), "{:?}", hints(&dir));
    assert_eq!(diagnostics(&dir), Vec::<String>::new());
}

#[test]
fn a_backend_statement_in_a_shape_the_fix_does_not_read_is_a_suggestion_only() {
    let cases: &[(&str, &str, &str)] = &[
        // A `?` is a Postgres operator, never a parameter.
        (
            "Postgres",
            "    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE note ? 'k' AND qty > $1\n      \"\"\", [PgInteger(1)])",
            "a Postgres `?`",
        ),
        // A dollar-quoted string.
        (
            "Postgres",
            "    let rows <- Ledger.all(\"\"\"sql\n      SELECT $q$a$q$ FROM entries WHERE qty > $1\n      \"\"\", [PgInteger(1)])",
            "a dollar-quoted string",
        ),
        // A `?1` is not MySQL's form.
        (
            "MySql",
            "    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ?1\n      \"\"\", [MySqlInteger(1)])",
            "a numbered MySQL placeholder",
        ),
        // A `#` comment, which the literal's own check does not read as one.
        (
            "MySql",
            "    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ? # why?\n      \"\"\", [MySqlInteger(1)])",
            "a MySQL `#` comment",
        ),
        // Two `?` and one parameter.
        (
            "MySql",
            "    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ? AND qty < ?\n      \"\"\", [MySqlInteger(1)])",
            "a count mismatch",
        ),
    ];
    for (base, statement, why) in cases {
        let dir = project_on(base, &handler(statement), true);
        let before = ledger(&dir);
        let found = hints(&dir);
        assert_eq!(found.len(), 1, "{why}: {found:?} {:?}", diagnostics(&dir));
        assert_eq!(machine(&found[0]), 0, "{why}: {found:?}");
        assert_eq!(fixed(&dir), None, "{why}");
        assert_eq!(ledger(&dir), before, "{why}");
    }
}

#[test]
fn a_transaction_statement_record_is_hinted_on_each_backend() {
    for (base, record, variant, mark) in [
        ("Postgres", "PgStatement", "PgInteger", "$1"),
        ("MySql", "MySqlStatement", "MySqlInteger", "?"),
    ] {
        let body = handler(&format!(
            "    let done <- Ledger.transaction([{record} {{ sql: \"\"\"sql\n      SELECT id FROM entries WHERE qty > {mark}\n      \"\"\", params: [{variant}(1)] }}])"
        ));
        let dir = project_on(base, &body, true);
        let found = hints(&dir);
        assert_eq!(found.len(), 1, "{base}: {found:?} {:?}", diagnostics(&dir));
        assert_eq!(machine(&found[0]), 0);
        assert!(
            found[0]
                .message
                .contains(if base == "MySql" { "MySQL" } else { base })
        );
        assert_eq!(fixed(&dir), None);
    }
}

#[test]
fn a_backend_statement_without_the_opt_in_is_silent() {
    for base in ["Postgres", "MySql"] {
        let body = handler(
            "    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries\n      \"\"\", [])",
        );
        let dir = project_on(base, &body, false);
        assert!(hints(&dir).is_empty(), "{base}");
    }
}

#[test]
fn a_sql_in_a_statement_record_draws_one_error_that_names_the_batch() {
    for (base, record, call) in [
        ("D1", "SqlStatement", "batch"),
        ("Postgres", "PgStatement", "transaction"),
        ("MySql", "MySqlStatement", "transaction"),
    ] {
        let body = handler(&format!(
            "    let q = sql\"\"\"\n      SELECT id FROM entries\n      \"\"\"\n    let done <- Ledger.{call}([{record} {{ sql: q, params: [] }}])"
        ));
        let dir = project_on(base, &body, true);
        let all = diagnostics(&dir);
        assert_eq!(all.len(), 1, "{base}: {all:?}");
        assert!(
            all[0].starts_with("bynk.types.sql_not_literal"),
            "{base}: {all:?}"
        );
        assert!(
            all[0].contains(&format!("a `Sql` cannot be a `{record}`'s `sql`")),
            "{base}: {all:?}"
        );
        let overlay =
            bynk_testkit::read_project_sources(&bynk_ide::AnalysisRoots::Project(dir.clone()));
        let note = bynk_ide::diagnose_project_with(
            &bynk_ide::AnalysisRoots::Project(dir.clone()),
            &overlay,
            &bynk_ide::SchemaLock::Off,
        )
        .files
        .into_iter()
        .flat_map(|f| f.diagnostics)
        .flat_map(|d| d.error.notes)
        .collect::<Vec<_>>()
        .join("\n");
        assert!(
            note.contains(&format!("`{call}` directly, as a `List[Sql]`")),
            "{base}: {note}"
        );
    }
}

#[test]
fn the_hint_on_a_statement_record_names_the_batch_only_where_the_literal_is_allowed() {
    for (base, record, call) in [
        ("D1", "SqlStatement", "batch"),
        ("Postgres", "PgStatement", "transaction"),
        ("MySql", "MySqlStatement", "transaction"),
    ] {
        let body = handler(&format!(
            "    let done <- Ledger.{call}([{record} {{ sql: \"\"\"sql\n      SELECT id FROM entries\n      \"\"\", params: [] }}])"
        ));
        let dir = project_on(base, &body, true);
        let found = hints(&dir);
        assert_eq!(found.len(), 1, "{base}: {found:?}");
        let notes = found[0].notes.join("\n");
        assert!(
            notes.contains(&format!(
                "a list of them goes to `{call}` directly, as a `List[Sql]`"
            )),
            "{base}: {notes}"
        );
        // Without the opt-in the hint is silent, so nothing points at the `sql` literal.
        let closed = project_on(base, &body, false);
        assert!(hints(&closed).is_empty(), "{base}");
    }
}

/// The context file after `bynk fmt`, written back to the project.
fn formatted(dir: &Path) -> String {
    let text = bynk_fmt::format_source(&ledger(dir), &bynk_fmt::FormatOptions::default())
        .expect("the source formats");
    std::fs::write(dir.join("src/shop/ledger.bynk"), &text).unwrap();
    text
}

#[test]
fn a_statement_laid_out_by_the_formatter_is_fixed() {
    for (base, statement, rewritten) in [
        (
            "D1",
            "    let low = 1\n    let note = \"a note that is long enough to push the call over the line\"\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ?1 AND note = ?2\n      \"\"\", [Integer(low), Text(note)])",
            "SELECT id FROM entries WHERE qty > \\(low) AND note = \\(note)",
        ),
        (
            "Postgres",
            "    let low = 1\n    let note = \"a note that is long enough to push the call over the line\"\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > $1 AND note = $2\n      \"\"\", [PgInteger(low), PgText(note)])",
            "SELECT id FROM entries WHERE qty > \\(low) AND note = \\(note)",
        ),
        (
            "MySql",
            "    let low = 1\n    let note = \"a note that is long enough to push the call over the line\"\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ? AND note = ?\n      \"\"\", [MySqlInteger(low), MySqlText(note)])",
            "SELECT id FROM entries WHERE qty > \\(low) AND note = \\(note)",
        ),
    ] {
        let dir = project_on(base, &handler(statement), true);
        let laid_out = formatted(&dir);
        assert!(
            laid_out.contains("\"\"\",\n"),
            "{base}: the formatter puts the params on their own line\n{laid_out}"
        );
        let text = fixed(&dir).unwrap_or_else(|| panic!("{base}: the formatted call is rewritten"));
        assert!(text.contains(rewritten), "{base}: {text}");
        assert!(
            !text.contains("[Pg") && !text.contains("[My") && !text.contains("[Integer"),
            "{base}: {text}"
        );
        std::fs::write(dir.join("src/shop/ledger.bynk"), &text).unwrap();
        assert!(hints(&dir).is_empty(), "{base}: {:?}", hints(&dir));
        assert_eq!(diagnostics(&dir), Vec::<String>::new(), "{base}");
    }
}

#[test]
fn a_comment_between_the_text_and_the_params_is_not_rewritten() {
    let dir = project(
        &handler(
            "    let low = 1\n    let rows <- Ledger.all(\"\"\"sql\n      SELECT id FROM entries WHERE qty > ?1\n      \"\"\", // the bound\n      [Integer(low)])",
        ),
        true,
    );
    assert_eq!(fixed(&dir), None);
    assert_eq!(hints(&dir).len(), 1);
}
