//! #5733: what a build refuses an agent's timers for.
//!
//! `bynk.schema.lock` records each timer's payload, and a build refuses a change that a timer pending in
//! deployed storage could not be read through. The scratch project is built several times over one lock,
//! as `agent_state_schema_lock.rs` does for an agent's fields. A deployable `bundle` build refuses a
//! timer outright, since nothing there would wake the instance.

use bynk_driver::project::{BuildTarget, SchemaLock};
use std::fs;
use std::path::PathBuf;

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "bynk-agent-timers-lock-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("bynk.toml"),
            "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.agent.timers\"]\n",
        )
        .unwrap();
        Project { root }
    }

    fn lock(&self) -> String {
        fs::read_to_string(self.root.join("bynk.schema.lock")).unwrap()
    }

    /// Build with `decls` beside an agent whose timers are `timers`: the rendered warnings, with the lock
    /// written, or the rendered errors, with the lock left alone.
    fn build(&self, decls: &str, timers: &str) -> Result<String, String> {
        let source = format!(
            "context shop\n\n{decls}\n\nagent Cart {{\n  key id: String\n\n  store open: Cell[Bool] = true\n\n  \
             on call close() -> Effect[()] {{\n    open := false\n  }}\n\n{timers}\n}}\n"
        );
        fs::write(self.root.join("shop.bynk"), source).unwrap();
        let existing = bynk_driver::schema_lock::read(&self.root).unwrap();
        let options = bynk_testkit::compile_options_single(&self.root)
            .target(BuildTarget::Workers)
            .schema_registry(SchemaLock::On { existing });
        let render = |errors: &[bynk_syntax::CompileError]| {
            bynk_driver::render::render_project_errors(errors)
        };
        match bynk_driver::project::compile_project(&options) {
            Ok(out) => {
                if let Some(content) = &out.schema_lock {
                    bynk_driver::schema_lock::write(&self.root, content).unwrap();
                }
                let warnings: Vec<_> = out.warnings.iter().map(|w| w.error.clone()).collect();
                Ok(render(&warnings))
            }
            Err(failure) => Err(render(&failure.flatten())),
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn timer(name: &str, params: &str) -> String {
    format!("  on timer {name}({params}) -> Effect[()] {{\n    open := false\n  }}\n")
}

const LINE: &str = "type Line = { sku: String, kind: Kind }\ntype Kind = enum { Gift, Food }";

#[test]
fn a_changed_payload_is_refused_and_the_lock_keeps_the_old_one() {
    let p = Project::new("changed");
    let before = timer("expire", "line: Line, count: Int");
    let quiet = p.build(LINE, &before).unwrap();
    assert!(!quiet.contains("bynk.timer"), "{quiet}");
    let lock = p.lock();
    assert!(lock.starts_with("version = 5"), "{lock}");
    for (decls, params, says) in [
        (LINE, "line: Line, count: String", "`count` changed"),
        (LINE, "line: Line", "parameter"),
        // A field added to the record would be in every new payload's text and in no pending one's.
        (
            "type Line = { sku: String, kind: Kind, note: Option[String] }\ntype Kind = enum { Gift, Food }",
            "line: Line, count: Int",
            "added",
        ),
        (
            "type Line = { sku: String, kind: Kind }\ntype Kind = enum { Food }",
            "line: Line, count: Int",
            "`line` changed",
        ),
    ] {
        let err = p.build(decls, &timer("expire", params)).unwrap_err();
        assert!(
            err.contains("bynk.timer.payload_changed"),
            "{params}: {err}"
        );
        assert!(err.contains(says), "{params}: {err}");
        assert_eq!(p.lock(), lock, "a refused build writes no lock");
    }
}

#[test]
fn a_change_no_pending_payload_can_see_is_accepted() {
    let p = Project::new("accepted");
    p.build(LINE, &timer("expire", "line: Line")).unwrap();
    // A parameter's name is not stored, and a new variant names no pending payload.
    let more = "type Line = { sku: String, kind: Kind }\ntype Kind = enum { Gift, Food, Book }";
    let out = p.build(more, &timer("expire", "item: Line")).unwrap();
    assert!(!out.contains("bynk.timer"), "{out}");
}

#[test]
fn a_removed_timer_warns_once_and_its_name_stays_taken() {
    let p = Project::new("removed");
    let both = timer("expire", "order: String") + &timer("tick", "");
    p.build("", &both).unwrap();
    let out = p.build("", &timer("tick", "")).unwrap();
    assert!(out.contains("bynk.timer.removed"), "{out}");
    let again = p.build("", &timer("tick", "")).unwrap();
    assert!(!again.contains("bynk.timer.removed"), "{again}");
    // One may still be pending under the old payload, so the name can come back only with it.
    let changed = timer("tick", "") + &timer("expire", "order: Int");
    let err = p.build("", &changed).unwrap_err();
    assert!(err.contains("bynk.timer.payload_changed"), "{err}");
    p.build("", &both).unwrap();
}

#[test]
fn a_changed_refinement_warns() {
    let p = Project::new("refined");
    let order = |max: u32| format!("type Order = String where MaxLength({max})");
    p.build(&order(40), &timer("expire", "order: Order"))
        .unwrap();
    let out = p
        .build(&order(20), &timer("expire", "order: Order"))
        .unwrap();
    assert!(out.contains("bynk.agent.refinement_changed"), "{out}");
    assert!(out.contains("Cart.expire"), "{out}");
}

#[test]
fn an_agent_without_timers_keeps_the_older_lock_version() {
    let p = Project::new("none");
    p.build("", "").unwrap();
    assert!(p.lock().starts_with("version = 2"), "{}", p.lock());
}

/// A `bundle` build that would be deployed has nothing to wake an agent, so it says so; `bynk test`, which
/// also builds a `bundle`, runs timers from the test clock (`positive/5733_agent_timers`).
#[test]
fn a_deployable_bundle_refuses_a_timer() {
    let p = Project::new("bundle");
    p.build("", &timer("expire", "")).unwrap();
    let compile = |target: &str| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_bynk-under-test"))
            .arg("compile")
            .arg(&p.root)
            .args(["--target", target, "--output"])
            .arg(p.root.join("out"))
            .output()
            .expect("run bynk");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (ok, said) = compile("bundle");
    assert!(!ok, "{said}");
    assert!(said.contains("bynk.timer.bundle_unsupported"), "{said}");
    let (ok, said) = compile("workers");
    assert!(ok, "{said}");
}
