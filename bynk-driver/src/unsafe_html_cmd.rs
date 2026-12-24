//! `bynk check --unsafe-html` (typed-HTML track, #3927): list every `Html.unsafe` call the build
//! compiles, grouped by package.

use std::path::Path;
use std::process::ExitCode;

use crate::project::unsafe_html::Form;
use crate::project::{self, ProjectCheck, unsafe_html};

/// Check `target` (a project directory) and print its `Html.unsafe` call sites to stdout: the
/// project's own first, then each dependency by name, with the file, line and reason. The check's
/// own diagnostics are reported as `bynk check` reports them, on stderr, and fail the run. A second
/// section lists what each `csp: computed` service's policy blocks in its pages (§12).
pub fn run(prog: &str, target: &Path, form: Form, environment: &str) -> ExitCode {
    list(prog, "--unsafe-html", target, form, environment, |check| {
        unsafe_html::render_listing(
            &check.unsafe_html_sites,
            &check.csp_blocked_sites,
            &check.display_root,
            form,
        )
    })
}

/// Check `target` for the listing `flag` asks for: report the check's diagnostics on stderr, then
/// print what `render` makes of the check on stdout. Only the diagnostics fail the run, and a run
/// they fail prints no listing (#5595): the check has not looked at every expression, so an empty or
/// short listing would read as a clean one.
pub(crate) fn list(
    prog: &str,
    flag: &str,
    target: &Path,
    form: Form,
    environment: &str,
    render: impl FnOnce(&ProjectCheck) -> String,
) -> ExitCode {
    if !target.is_dir() {
        crate::emsg!("{prog}: error: `{flag}` takes a project directory, not a single file");
        return ExitCode::FAILURE;
    }
    let options = match crate::try_project_options(target) {
        Ok(o) => o.environment(environment),
        Err(e) => {
            crate::emsg!("{prog}: error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let options = match crate::schema_lock::read_only(target) {
        Ok(lock) => options.schema_registry(lock),
        Err(e) => {
            crate::emsg!("{prog}: error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let check = project::check_project(&options);
    if form == Form::Short {
        crate::print_project_check_short(&check);
    } else {
        crate::print_project_check(&check);
    }
    if check.has_errors() {
        crate::emsg!(
            "{prog}: error: the check failed, so `{flag}` has no listing to print: fix the errors above and run it again"
        );
        return ExitCode::FAILURE;
    }
    print!("{}", render(&check));
    ExitCode::SUCCESS
}
