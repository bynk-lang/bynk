//! #3959, capability parameters, track §11: a capability parameter is bound
//! explicitly at every call and never inferred or defaulted, by the compiler
//! or by a machine-applicable fix with more than one candidate. The fix for
//! `bynk.given.binding_missing` offers one binding per instance of the kind
//! the caller holds, and `bynk check --fix` (which shares its selection rule
//! with the editor's fix-all) takes it only when there is exactly one.

use std::path::{Path, PathBuf};

use bynk_driver::fix::plan_project;

const COMMONS: &str = "commons lib.cache

consumes bynk.cloudflare { Kv }

fn forget(key: String) -> Effect[()] given Store: Kv {
\tStore.delete(key)
}
";

const CONTEXT: &str = "context shop

consumes bynk.cloudflare { Kv }
uses lib.cache

capability Sessions = Kv
capability Archive = Kv

fn one(key: String) -> Effect[()] given Sessions {
\tforget(key)
}

fn two(key: String) -> Effect[()] given Sessions, Archive {
\tforget(key)
}
";

/// A scratch project holding the commons and `context`, named for this test
/// so parallel runs never share one.
fn project(name: &str, context: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "bynk-capability-binding-fix-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src/lib")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"binding-fix\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.given.parameters\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/lib/cache.bynk"), COMMONS).unwrap();
    std::fs::write(dir.join("src/shop.bynk"), context).unwrap();
    dir
}

fn fixed_context(dir: &Path) -> Option<String> {
    let plan = plan_project(dir)
        .expect("the project sets up")
        .expect("the fixes settle");
    plan.files
        .iter()
        .find(|f| f.path.ends_with("shop.bynk"))
        .map(|f| f.fixed.clone())
}

/// §11: with one candidate the binding fix is machine-applicable, and it
/// writes the instance at the call; with two, the call is left alone. In
/// both, `bynk.given.unused_capability`'s machine-applicable removal would
/// apply to the unbound call's candidates too; it is suppressed, so every
/// instance survives the fix run in each `given` clause.
#[test]
fn binding_missing_fix_applies_only_with_exactly_one_candidate() {
    let dir = project("one-and-two", CONTEXT);
    let fixed = fixed_context(&dir).expect("the one-candidate call is fixed");
    assert!(
        fixed.contains("fn one(key: String) -> Effect[()] given Sessions {\n\tforget(key, given Store = Sessions)\n}"),
        "{fixed}"
    );
    assert!(
        fixed.contains(
            "fn two(key: String) -> Effect[()] given Sessions, Archive {\n\tforget(key)\n}"
        ),
        "a call with two candidates is never bound by a fix: {fixed}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// §11: a call with two candidates and nothing else to fix produces no edit
/// at all. The unbound call does not leave its candidates reported unused
/// either, whose machine-applicable removal would take an instance away.
#[test]
fn binding_missing_fix_leaves_a_two_candidate_call_alone() {
    let only_two = CONTEXT.replace(
        "fn one(key: String) -> Effect[()] given Sessions {\n\tforget(key)\n}\n\n",
        "",
    );
    let dir = project("two", &only_two);
    assert_eq!(fixed_context(&dir), None, "no file is changed");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- #5307: a fix that changes a `given` entry renames the body's uses ------------------------------

/// A scratch project whose commons is `commons` and whose `context` is empty.
fn commons_project(name: &str, commons: &str) -> PathBuf {
    let dir = project(name, CONTEXT);
    std::fs::write(dir.join("src/lib/cache.bynk"), commons).unwrap();
    std::fs::write(dir.join("src/shop.bynk"), "context shop\n").unwrap();
    dir
}

fn compile(dir: &Path) -> Result<(), Vec<bynk_syntax::error::CompileError>> {
    let paths = bynk_driver::project::try_read_project_paths(dir).expect("manifest");
    bynk_driver::project::compile_project(&bynk_testkit::compile_options_split(
        dir.to_path_buf(),
        paths,
    ))
    .map(|_| ())
    .map_err(|failure| failure.flatten())
}

/// The errors compiling the project reports, as `code message`; empty when it compiles.
fn remaining(dir: &Path) -> Vec<String> {
    compile(dir)
        .err()
        .unwrap_or_default()
        .iter()
        .map(|e| format!("{} {}", e.category, e.message))
        .collect()
}

/// The commons after applying the first suggestion of `code`'s diagnostic by hand.
fn commons_after_fix(dir: &Path, commons: &str, code: &str) -> String {
    let errors = compile(dir).expect_err("the commons is refused");
    let fix = errors
        .iter()
        .find(|e| e.category == code)
        .and_then(|e| e.suggestions.first())
        .unwrap_or_else(|| panic!("`{code}` carries a fix: {errors:?}"));
    bynk_syntax::fix::apply(commons, &fix.edits)
}

const SHARED: &str = "commons lib.cache

consumes bynk { Logger }
consumes bynk.cloudflare { Kv }

fn put(key: String) -> Effect[()] given S: Kv {
\tS.put(key, \"v\")
}

fn note(text: String) -> Effect[()] given L: Logger {
\tlet _ <- L.info(text)
\tlet _ <- match text {
\t\t\"\" => L.info(\"empty\")
\t\t_ => put(text, given S = L)
\t}
\tL.info(text)
}
";

/// `bynk.given.shared_as_parameter`'s fix drops the binding (`given L: Logger` to `given Logger`) and
/// names the capability at every use in the body: each operation's receiver, in a nested match too,
/// and the value side of a `given S = L` binding, while the callee's parameter on the left of the `=`
/// is unchanged.
#[test]
fn shared_as_parameter_fix_names_the_capability_at_every_use() {
    let dir = commons_project("shared", SHARED);
    let fixed = commons_after_fix(&dir, SHARED, "bynk.given.shared_as_parameter");
    assert_eq!(
        fixed,
        SHARED
            .replace("given L: Logger", "given Logger")
            .replace("L.info", "Logger.info")
            .replace("given S = L", "given S = Logger")
    );
    assert!(fixed.contains("given S = Logger"), "{fixed}");
    assert!(
        fixed.contains("given S: Kv"),
        "the callee's own parameter is untouched: {fixed}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same fix is machine-applicable, so `bynk check --fix` takes it. Without a call that binds a
/// parameter (which would not type-check against `Logger`), the batch leaves a commons that compiles.
#[test]
fn shared_as_parameter_fix_applied_by_check_fix_leaves_a_compiling_commons() {
    let commons = "commons lib.cache

consumes bynk { Logger }

fn note(text: String) -> Effect[()] given L: Logger {
\tlet _ <- match text {
\t\t\"\" => L.info(\"empty\")
\t\t_ => Effect.pure(())
\t}
\tL.info(text)
}
";
    let dir = commons_project("shared-batch", commons);
    let plan = plan_project(&dir)
        .expect("the project sets up")
        .expect("the fixes settle");
    let cache = plan
        .files
        .iter()
        .find(|f| f.path.ends_with("cache.bynk"))
        .expect("the commons is fixed");
    assert_eq!(
        cache.fixed,
        commons
            .replace("given L: Logger", "given Logger")
            .replace("L.info", "Logger.info")
    );
    assert_eq!(
        compile(&dir).err().map(|e| e.len()).unwrap_or(0),
        1,
        "only the original refusal"
    );
    std::fs::write(dir.join("src/lib/cache.bynk"), &cache.fixed).unwrap();
    assert_eq!(
        remaining(&dir),
        Vec::<String>::new(),
        "the fixed commons compiles"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

const KIND: &str = "commons lib.cache

consumes bynk.cloudflare { Kv }

fn put(key: String) -> Effect[()] given S: Kv {
\tS.put(key, \"v\")
}

fn forget(key: String) -> Effect[()] given Kv {
\tlet _ <- Kv.delete(key)
\tlet _ <- put(key, given S = Kv)
\tKv.delete(key)
}
";

/// `bynk.given.kind_needs_parameter`'s fix (a choice, so never taken by a batch) binds a parameter and
/// names it at every use in the body, the value side of a `given S = Kv` binding included, while the
/// callee's parameter on the left of the `=` is unchanged. Applied by hand, it leaves a commons that
/// compiles.
#[test]
fn kind_needs_parameter_fix_names_the_parameter_at_every_use() {
    let dir = commons_project("kind", KIND);
    let fixed = commons_after_fix(&dir, KIND, "bynk.given.kind_needs_parameter");
    assert_eq!(
        fixed,
        KIND.replace("given Kv {", "given Store: Kv {")
            .replace("Kv.delete", "Store.delete")
            .replace("given S = Kv", "given S = Store")
    );
    assert!(fixed.contains("given S = Store"), "{fixed}");
    assert!(
        fixed.contains("given S: Kv"),
        "the callee's own parameter is untouched: {fixed}"
    );
    std::fs::write(dir.join("src/lib/cache.bynk"), &fixed).unwrap();
    assert_eq!(
        remaining(&dir),
        Vec::<String>::new(),
        "the fixed commons compiles"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
