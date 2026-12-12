//! #3519 (slice 1b): `bynk test` runs a rewriter. Node has no `HTMLRewriter`, so a project that
//! `uses bynk.html.rewriter` tests on the pinned `html-rewriter-wasm`, which the build installs and the
//! test runner registers. Driven through the binary: what is installed and run is the behaviour.
//!
//! Needs `npm` and the registry (as the project's other npm-backed tests do); without `npm` it says so
//! and returns.

use std::path::PathBuf;
use std::process::Command;

const PAGE: &str = "\
commons shop.page {
	uses bynk.html
	uses bynk.html.rewriter

	fn external_links() -> HtmlRewriter {
		HtmlRewriter.empty().handle(\"a[href]\", (el) => {
			if el.attr(\"href\").map((h) => h.startsWith(\"http://\")).getOrElse(false) {
				[Edit.SetAttr(\"rel\", \"noopener\")]
			} else {
				[]
			}
		})
	}

	fn describe(el: Element) -> String {
		el.tag().concat(if el.hasAttr(\"id\") { \"#\" } else { \"\" })
	}

	fn run(page: Bytes) -> Effect[Result[Bytes, RewriteError]] {
		external_links()
			.on(\"head\", [Edit.Append(html\"<meta charset=utf-8>\")])
			.onEnd([Edit.AppendText(\"<end>\")])
			.transform(page)
	}
}
";

const SUITE: &str = "\
suite shop.page {
	uses bynk.html.rewriter

	case \"a callback marks external links, and a constant step and the end run with it\" {
		let out <- run(Bytes.fromUtf8(\"<head></head><a href=\\\"http://a\\\">x</a><a href=\\\"/b\\\">y</a>\"))
		match out {
			Ok(bytes) => expect bytes.decodeUtf8() == Some(\"<head><meta charset=utf-8></head><a href=\\\"http://a\\\" rel=\\\"noopener\\\">x</a><a href=\\\"/b\\\">y</a>&lt;end&gt;\")
			Err(_) => expect false
		}
	}

	case \"a callback is tested with no engine, on an element built by hand\" {
		let el = Element { tagName: \"a\", attributes: [Attr { name: \"id\", value: \"k\" }, Attr { name: \"href\", value: \"/x\" }] }
		expect describe(el) == \"a#\"
		expect el.attr(\"HREF\") == Some(\"/x\")
		expect el.attr(\"title\") == None
		expect el.attrs().length() == 2
	}
}
";

fn project() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rewriter-test-run");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src/shop")).unwrap();
    std::fs::create_dir_all(dir.join("src/tests")).unwrap();
    std::fs::write(
        dir.join("bynk.toml"),
        "[project]\nname = \"rewriter-test-run\"\nversion = \"0.1.0\"\n\n[unstable]\nallow = [\"bynk.html.rewriter\", \"bynk.html.typed\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/shop/page.bynk"), PAGE).unwrap();
    std::fs::write(dir.join("src/tests/page.test.bynk"), SUITE).unwrap();
    dir
}

#[test]
fn a_project_that_uses_the_rewriter_tests_it_on_the_pinned_engine() {
    if Command::new("npm").arg("--version").output().is_err() {
        eprintln!("\n!!! REWRITER TEST RUN SKIPPED: `npm` is not on PATH\n");
        return;
    }
    let dir = project();
    let out = Command::new(env!("CARGO_BIN_EXE_bynk"))
        .args(["test", "."])
        .current_dir(&dir)
        .output()
        .expect("spawn bynk");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{said}");
    assert!(said.contains("2 passed, 0 failed"), "{said}");
    // The pin the build installed is the one the toolchain locks.
    let manifest = std::fs::read_to_string(dir.join("out/package.json")).unwrap();
    assert!(
        manifest.contains("\"html-rewriter-wasm\": \"0.4.1\""),
        "{manifest}"
    );
}
