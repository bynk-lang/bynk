// `bynk` — the Bynk driver binary. See the crate docs in `lib.rs`.

use bynk_driver::emsg;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bynk::check;
use bynk::cli::{CheckFormatArg, Cli, Command};
use bynk::compile;
use bynk::deploy::{self, DeployOptions};
use bynk::dev::{self, DevOptions};
use bynk::doctor::{self, Context, DoctorOptions};
use bynk::fmt;
use bynk::new::{self, NewOptions};
use bynk::probe::SystemToolbox;
use bynk::registry::account;
use bynk::report::{self, Format};
use bynk::test;
use clap::FromArgMatches;

/// The stack the driver runs on. clap builds the whole command tree while
/// parsing, which in a debug build takes most of a 1 MiB main-thread stack (the
/// Windows default); every subcommand added pushes it nearer the edge, so the
/// real `main` runs on a thread with room to spare.
const STACK_BYTES: usize = 16 * 1024 * 1024;

fn main() -> ExitCode {
    match std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(run)
        .map(std::thread::JoinHandle::join)
    {
        Ok(Ok(code)) => code,
        // A panic has already printed its message.
        Ok(Err(_)) => ExitCode::FAILURE,
        Err(e) => {
            emsg!("bynk: error: could not start: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Parse the arguments, and set the process-wide `--quiet` and `--color`.
/// clap renders its help and errors while it parses, so it is told the
/// `--color` choice ahead of the parse.
fn parse_cli() -> Cli {
    let mut command = bynk::cli::command();
    if let Some(choice) = bynk_driver::colour::ColourChoice::from_args(std::env::args_os()) {
        command = command.color(choice.clap());
    }
    let cli = Cli::from_arg_matches(&command.get_matches()).unwrap_or_else(|e| e.exit());
    bynk_driver::progress::set_quiet(cli.quiet);
    bynk_driver::colour::set_choice(cli.color);
    cli
}

/// `bynk book`: bare words are a search (#5036), else `--search`, `--section` or the whole Book.
fn run_book(
    topic: Vec<String>,
    search: Option<String>,
    section: Option<String>,
    detail: bynk::cli::BookDetail,
    releases: bool,
    format: bynk::cli::BookFormat,
) -> ExitCode {
    let search = search.or_else(|| (!topic.is_empty()).then(|| topic.join(" ")));
    let ask = match (&search, &section) {
        (Some(query), _) => bynk::book::Ask::Search {
            query,
            detail: match detail {
                bynk::cli::BookDetail::Full => bynk::book::Detail::Full,
                bynk::cli::BookDetail::Titles => bynk::book::Detail::Titles,
            },
            releases,
        },
        (None, Some(id)) => bynk::book::Ask::Section(id),
        (None, None) => bynk::book::Ask::Everything,
    };
    bynk::book::run(
        ask,
        match format {
            bynk::cli::BookFormat::Text => bynk::book::Format::Text,
            bynk::cli::BookFormat::Json => bynk::book::Format::Json,
        },
    )
}

fn run() -> ExitCode {
    let cli = parse_cli();
    match cli.command {
        Command::Doctor {
            input,
            only,
            strict,
            format,
        } => run_doctor(
            input,
            bynk::cli::doctor_options(only, strict),
            format.into(),
        ),
        Command::Dev { sub: Some(sub), .. } => run_dev_sub(sub),
        Command::Dev {
            sub: None,
            path,
            lock,
            contexts,
            base_port,
            inspect,
            inspect_port,
            env,
            local_workers,
            no_install,
            format,
            ready_json,
            stream,
            wrangler_args,
        } => {
            if !prepare(&path, lock.options()) {
                return ExitCode::FAILURE;
            }
            run_dev(
                path,
                DevOptions {
                    contexts,
                    base_port,
                    inspect,
                    inspect_port,
                    environment: env,
                    local_workers,
                    no_install,
                    wrangler_args,
                    format: dev_format(format, stream.trace_events),
                    ready_json,
                    log_events: stream.log_events,
                    trace_events: stream.trace_events,
                    rewrite_frames: stream.rewrite_frames,
                },
            )
        }
        Command::Tail {
            path,
            lock,
            format,
            context,
            all,
            env,
            events,
            omit_text,
            wrangler_args,
        } => run_tail_command(
            path,
            lock,
            tail_options(format, context, all, env, events, omit_text, wrangler_args),
        ),
        command @ Command::Deploy { .. } => run_deploy_command(command),
        Command::New { path, name } => new::run(&NewOptions { path, name }),
        Command::Check {
            input,
            format,
            fix,
            emit,
            each,
            env,
            listing,
            lock,
        } => run_check_command(input, format, fix, emit, each, env, listing, lock),
        Command::Client {
            input,
            out,
            service,
            layout,
            check,
            lock,
        } => match project_root(&input, lock.options()) {
            Some(root) => bynk::http_client::run(
                &root,
                bynk::http_client::Request {
                    services: &service,
                    out: out.as_deref(),
                    layout: layout.map(Into::into),
                    check,
                },
            ),
            None => ExitCode::FAILURE,
        },
        Command::Openapi {
            input,
            service,
            out,
            format,
            lock,
        } => match project_root(&input, lock.options()) {
            Some(root) => bynk::openapi::run(&root, service.as_deref(), out.as_deref(), format),
            None => ExitCode::FAILURE,
        },
        Command::Faults(args) => run_faults(&args),
        Command::Forecast(args) => run_forecast(&args),
        Command::Token {
            actor,
            sub,
            lifetime,
            expired,
            not_before,
            claims,
            input,
            lock,
        } => {
            if !prepare(&input, lock.options()) {
                return ExitCode::FAILURE;
            }
            let Some(root) = find_project_root(&input) else {
                emsg!(
                    "bynk: error: no `bynk.toml` found in `{}` or above; run from a project",
                    input.display()
                );
                return ExitCode::FAILURE;
            };
            bynk::token::run(
                &root,
                &bynk::token::Request {
                    actor: actor.as_deref(),
                    sub: sub.as_deref(),
                    lifetime: lifetime.as_deref(),
                    expired,
                    not_before: not_before.as_deref(),
                    claims: &claims,
                },
            )
        }
        Command::Build {
            input,
            out,
            target,
            platform,
            emit,
            profile,
            env,
            lock,
            format,
        } => run_build_command(
            bynk_driver::BuildArgs {
                input,
                out,
                target,
                platform,
                emit,
                profile,
                environment: env,
                format_json: matches!(format, Some(bynk::cli::DeployFormatArg::Json)),
            },
            lock.options(),
        ),
        Command::Compile {
            input,
            output,
            target,
            platform,
            emit,
            sources_stdin,
            env,
            lock,
        } => {
            if !prepare(&input, lock.options()) {
                return ExitCode::FAILURE;
            }
            compile::run(bynk_driver::CompileArgs {
                input,
                output,
                target,
                platform,
                emit,
                sources_stdin,
                contracts: false,
                environment: env,
            })
        }
        Command::Fmt { args } => run_fmt(args),
        Command::Test { args, lock } => {
            let prepared = prepare_each(&args.input, args.each, lock.options());
            if matches!(prepared, Prepared::Stop) {
                return ExitCode::FAILURE;
            }
            prepared.finish(run_test(*args))
        }
        Command::Eval { args, lock } => run_eval(args, lock),
        Command::Fetch { path, lock, format } => run_fetch(&path, lock, format),
        Command::Update { names, path } => run_update(names, &path),
        Command::Revert {
            path,
            context,
            worker,
            all,
            env,
            to,
            dry_run,
            format,
            yes,
            accept_schema_ahead,
            accept_secret_changes,
        } => bynk::deploy::revert(
            &path,
            &bynk::deploy::RevertOptions {
                environment: env,
                by_worker: worker.is_some(),
                context: context.or(worker),
                to,
                dry_run,
                json: matches!(format, bynk::cli::DeployFormatArg::Json),
                yes,
                accept_schema_ahead,
                accept_secret_changes,
                all,
            },
        ),
        Command::Lock { command } => run_lock_command(command),
        Command::Migrate { command } => run_migrate_command(command),
        Command::Add {
            package,
            alias,
            path,
            format,
        } => {
            let Some(root) = find_project_root(&path) else {
                emsg!(
                    "bynk: error: not inside a Bynk project (no bynk.toml found from `{}`)",
                    path.display()
                );
                return ExitCode::FAILURE;
            };
            match bynk::registry::commands::add_dependency(&root, &package, alias.as_deref()) {
                Ok(line) => {
                    emsg!("bynk: added {line}");
                    let ready =
                        prepare_offering_approval(&root, bynk::fetch::FetchOptions::default());
                    let gates = bynk::registry::gates::needed_by_dependency(&root, &line.alias);
                    if !gates.is_empty() {
                        emsg!(
                            "bynk: `{}` lists experimental features: {}. If your build needs one, add it to `[unstable] allow` in `bynk.toml`",
                            line.package,
                            bynk::registry::gates::quoted(&gates)
                        );
                    }
                    if matches!(format, bynk::cli::DeployFormatArg::Json) {
                        println!(
                            "{}",
                            bynk::registry::query::added_json(
                                &line.alias,
                                &line.package,
                                &line.version,
                                &gates
                            )
                        );
                    }
                    if ready {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                Err(e) => {
                    emsg!("bynk: error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Search {
            package,
            path,
            format,
        } => match bynk::registry::query::search(&path, &package) {
            Ok(found) => {
                if matches!(format, bynk::cli::DeployFormatArg::Json) {
                    println!("{}", found.to_json());
                } else {
                    println!(
                        "{} on `{}`: {}",
                        found.package,
                        found.registry,
                        found.latest().unwrap_or("no usable version")
                    );
                    for v in &found.versions {
                        let note = match (&v.withdrawn, v.yanked) {
                            (Some(why), _) => format!(" (withdrawn: {why})"),
                            (None, true) => " (yanked)".to_string(),
                            _ => String::new(),
                        };
                        println!("  {}{note}", v.version);
                    }
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                emsg!("bynk: error: {e}");
                ExitCode::FAILURE
            }
        },
        Command::Deps { path, format } => {
            let root = find_project_root(&path).unwrap_or(path);
            match bynk::registry::query::dependencies(&root) {
                Ok(deps) => {
                    if matches!(format, bynk::cli::DeployFormatArg::Json) {
                        println!("{}", bynk::registry::query::dependencies_json(&deps));
                    } else {
                        for d in &deps {
                            println!(
                                "{} = {} {} ({}){}",
                                d.alias,
                                d.package,
                                d.locked.as_deref().unwrap_or(&d.requested),
                                d.source,
                                if d.dev { " [dev]" } else { "" }
                            );
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    emsg!("bynk: error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Registry { command } => run_registry(command),
        Command::Publish {
            path,
            dry_run,
            expect_checksum,
            format,
        } => {
            let Some(root) = find_project_root(&path) else {
                emsg!(
                    "bynk: error: not inside a Bynk project (no bynk.toml found from `{}`)",
                    path.display()
                );
                return ExitCode::FAILURE;
            };
            // Publishing never ships code that doesn't check.
            if !prepare(&root, bynk::fetch::FetchOptions::default()) {
                return ExitCode::FAILURE;
            }
            if check_default(root.clone()) != ExitCode::SUCCESS {
                emsg!("bynk: error: not published: the package doesn't check");
                return ExitCode::FAILURE;
            }
            let json = matches!(format, bynk::cli::DeployFormatArg::Json);
            match bynk::registry::publish::publish(&root, dry_run, expect_checksum.as_deref()) {
                Ok(p) if json => {
                    println!("{}", bynk::registry::query::published_json(&p));
                    ExitCode::SUCCESS
                }
                Ok(p) if p.dry_run => {
                    eprintln!(
                        "bynk: would publish {} {} ({}) to `{}`",
                        p.name, p.version, p.checksum, p.registry
                    );
                    print_published_gates(&p);
                    ExitCode::SUCCESS
                }
                Ok(p) => {
                    eprintln!(
                        "bynk: published {} {} ({}) to `{}`",
                        p.name, p.version, p.checksum, p.registry
                    );
                    print_published_gates(&p);
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    emsg!("bynk: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Yank {
            package,
            version,
            undo,
            path,
        } => {
            let root = find_project_root(&path).unwrap_or(path);
            match bynk::registry::publish::yank(&root, &package, &version, undo) {
                Ok(registry) => {
                    emsg!(
                        "bynk: {} {package} {version} on `{registry}`",
                        if undo { "un-yanked" } else { "yanked" }
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    emsg!("bynk: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Login { target } => account_result(account::login(&account_target(target))),
        Command::Logout { target } => account_result(account::logout(&account_target(target))),
        Command::Org { command } => run_org(command),
        Command::Approve {
            package,
            all,
            list,
            format,
            path,
        } => {
            let root = find_project_root(&path).unwrap_or(path);
            let mode = match (package, all, list) {
                (_, _, true) if format == bynk::cli::DeployFormatArg::Json => {
                    bynk::approve::Mode::ListJson
                }
                (_, _, true) => bynk::approve::Mode::List,
                (_, true, _) => bynk::approve::Mode::All,
                (Some(p), _, _) => bynk::approve::Mode::Package(p),
                (None, false, false) => bynk::approve::Mode::Ask,
            };
            match bynk::approve::run(&root, &mode) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    emsg!("bynk: error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Explain { code } => bynk::explain::run(&code),
        Command::Mcp { path } => bynk::mcp::run(&path),
        Command::UpgradeNotes { from } => bynk::upgrade_notes::run(&from),
        Command::Book {
            topic,
            search,
            section,
            detail,
            releases,
            format,
        } => run_book(topic, search, section, detail, releases, format),
    }
}

/// #2296: [`prepare`] for the commands that exist to change the lock (`add`,
/// `fetch`, `update`): afterwards, offer to approve what now awaits approval.
fn prepare_offering_approval(input: &Path, opts: bynk::fetch::FetchOptions) -> bool {
    let Some(project_root) = find_project_root(input) else {
        return true;
    };
    match bynk::fetch::prepare(&project_root, &opts) {
        Ok(done) => {
            report_prepared(&done);
            if let Some(why) = &done.invalid_manifest {
                emsg!("bynk: error: {why}");
                return false;
            }
            bynk::approve::after_write(&project_root, &done.pending);
            true
        }
        Err(e) => {
            emsg!("bynk: {e}");
            false
        }
    }
}

/// `bynk fetch --format json` (#2472): as `fetch`, with the outcome as one
/// JSON document on stdout. The human notices stay on stderr.
fn fetch_json(input: &Path, opts: bynk::fetch::FetchOptions) -> ExitCode {
    let Some(project_root) = find_project_root(input) else {
        println!(
            "{}",
            bynk::registry::query::fetched_json(&Default::default())
        );
        return ExitCode::SUCCESS;
    };
    match bynk::fetch::prepare(&project_root, &opts) {
        Ok(done) => {
            report_prepared(&done);
            if let Some(why) = &done.invalid_manifest {
                emsg!("bynk: error: {why}");
                return ExitCode::FAILURE;
            }
            bynk::approve::after_write(&project_root, &done.pending);
            println!("{}", bynk::registry::query::fetched_json(&done));
            ExitCode::SUCCESS
        }
        Err(e) => {
            emsg!("bynk: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `bynk build`, then the client when `[build.client]` asks for one (#3508).
fn run_build_command(args: bynk_driver::BuildArgs, lock: bynk::fetch::FetchOptions) -> ExitCode {
    if !prepare(&args.input, lock) {
        return ExitCode::FAILURE;
    }
    let input = args.input.clone();
    let format_json = args.format_json;
    let (code, built) = bynk_driver::run_build_resolved("bynk", args);
    let Some(built) = built else {
        return code;
    };
    let root = find_project_root(&input).unwrap_or(input);
    bynk::http_client::write_configured(&root);
    if format_json {
        let report = bynk::bundle_size::build_report(
            &bynk::probe::SystemToolbox,
            &root,
            &built.out,
            built.workers,
        );
        println!(
            "{}",
            serde_json::to_string_pretty(&report).expect("bundle report serialises")
        );
    }
    code
}

/// Prepare the project's dependencies and find its root, or say why not: the
/// start of every command that reads a project's checked model (`openapi`,
/// `client`).
fn project_root(input: &Path, lock: bynk::fetch::FetchOptions) -> Option<PathBuf> {
    if !prepare(input, lock) {
        return None;
    }
    let root = find_project_root(input);
    if root.is_none() {
        emsg!(
            "bynk: error: no `bynk.toml` found in `{}` or above; run from a project",
            input.display()
        );
    }
    root
}

/// `bynk faults`: it compiles nothing, so the dependencies are left alone, and `--url` works
/// outside a project.
fn run_faults(args: &bynk::faults::FaultsArgs) -> ExitCode {
    bynk::faults::run(find_project_root(&args.project).as_deref(), args)
}

fn run_forecast(args: &bynk::forecast::ForecastArgs) -> ExitCode {
    match project_root(&args.input, args.lock.options()) {
        Some(root) => bynk::forecast::run(&root, args),
        None => ExitCode::FAILURE,
    }
}

/// `bynk update`: re-resolve the named dependencies (all when none are named).
fn run_update(names: Vec<String>, path: &Path) -> ExitCode {
    let opts = bynk::fetch::FetchOptions {
        locked: false,
        offline: false,
        update: Some(names),
    };
    if prepare_offering_approval(path, opts) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `bynk migrate status|sweep`.
fn run_migrate_command(command: bynk::cli::MigrateCommand) -> ExitCode {
    match command {
        bynk::cli::MigrateCommand::Status { path, lock, format } => {
            if !prepare(&path, lock.options()) {
                return ExitCode::FAILURE;
            }
            bynk::migrate::status(&path, format.into())
        }
        bynk::cli::MigrateCommand::Sweep {
            path,
            context,
            environments,
            batch,
            urls,
            accounts,
            yes,
        } => bynk::migrate::sweep(
            &path,
            &bynk::migrate::SweepOptions {
                context,
                environments,
                batch: usize::from(batch),
                yes,
                urls,
                accounts,
            },
        ),
    }
}

/// `bynk lock` (#3956).
fn run_lock_command(command: bynk::cli::LockCommand) -> ExitCode {
    match command {
        bynk::cli::LockCommand::AcceptOrder {
            type_name,
            all,
            path,
        } => bynk::lock::accept_order(&path, if all { None } else { type_name.as_deref() }),
        bynk::cli::LockCommand::AcceptAnalytics {
            instance,
            all,
            path,
        } => bynk::lock::accept_analytics(&path, if all { None } else { instance.as_deref() }),
        bynk::cli::LockCommand::ForgetSplit {
            context,
            worker,
            env,
            path,
            dry_run,
            format,
            yes,
        } => bynk::deploy::forget_split(
            &path,
            &bynk::deploy::ForgetSplitOptions {
                environment: env,
                by_worker: worker.is_some(),
                context: context.or(worker),
                dry_run,
                json: matches!(format, bynk::cli::DeployFormatArg::Json),
                yes,
            },
        ),
    }
}

/// `bynk fetch`: the lock file, as JSON when asked.
fn run_fetch(
    path: &Path,
    lock: bynk::cli::LockArgs,
    format: bynk::cli::DeployFormatArg,
) -> ExitCode {
    if matches!(format, bynk::cli::DeployFormatArg::Json) {
        return fetch_json(path, lock.options());
    }
    if prepare_offering_approval(path, lock.options()) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `bynk eval`: bring the project's dependencies up to date, then evaluate.
fn run_eval(args: bynk::cli::EvalCommand, lock: bynk::cli::LockArgs) -> ExitCode {
    // `prepare` says why on stderr; the document says that it failed, so a
    // client reading stdout always gets one.
    if !prepare(&args.input, lock.options()) {
        return bynk::eval::refuse("the project's dependencies could not be prepared (see stderr)");
    }
    bynk::eval::run(args)
}

/// #2240: resolve, fetch and lock the dependencies of the project holding
/// `input` before a command compiles it. Prints the failure and returns
/// `false` when it can't; a single file outside any project needs nothing.
/// `bynk dev`'s output format: `--trace-events` writes events, so it implies
/// `--format json` (#3580).
fn dev_format(format: bynk::cli::DevFormatArg, trace_events: bool) -> bynk::dev::DevFormat {
    if trace_events {
        bynk::dev::DevFormat::Json
    } else {
        format.into()
    }
}

fn prepare(input: &Path, opts: bynk::fetch::FetchOptions) -> bool {
    let Some(project_root) = find_project_root(input) else {
        return true;
    };
    match bynk::fetch::prepare(&project_root, &opts) {
        Ok(done) => {
            report_prepared(&done);
            true
        }
        Err(e) => {
            emsg!("bynk: {e}");
            false
        }
    }
}

/// How a command goes on after preparing its dependencies (#3274).
enum Prepared {
    /// Run the command.
    Run,
    /// Preparing failed and the command must not run (the error is printed).
    Stop,
    /// Some `--each` project failed to prepare, and each said so by name; the
    /// command still runs over every project, then fails.
    RunThenFail,
}

impl Prepared {
    /// The command's exit code, given what it returned.
    fn finish(self, code: ExitCode) -> ExitCode {
        match self {
            Self::RunThenFail => ExitCode::FAILURE,
            Self::Run | Self::Stop => code,
        }
    }
}

/// #3274: [`prepare`], or, for `--each` over a manifest-less directory of
/// projects, each of its projects in turn: every one is its own lock root, as
/// when it is run alone. One that fails to prepare is named and does not stop
/// the others, so every project still runs and the run fails at the end. An
/// `--each` that is not an implicit workspace (a project, a workspace root, a
/// file, a directory that is refused) prepares nothing of its own: the command
/// reports what is wrong with the flag, with no fetching or lock writes first.
fn prepare_each(input: &Path, each: bool, opts: bynk::fetch::FetchOptions) -> Prepared {
    let one = |dir: &Path| {
        if prepare(dir, opts.clone()) {
            Prepared::Run
        } else {
            Prepared::Stop
        }
    };
    if !each {
        return one(input);
    }
    match bynk_driver::workspace_at_each(input, true) {
        Err(_) => Prepared::Run,
        Ok(Some(Ok(workspace))) if !bynk_driver::project::is_workspace_root(input) => {
            let mut failed = false;
            for member in &workspace.members {
                let dir = bynk_driver::member_dir(input, member);
                let ok = match bynk::fetch::prepare(
                    &find_project_root(&dir).unwrap_or_else(|| dir.clone()),
                    &opts,
                ) {
                    Ok(done) => {
                        report_prepared(&done);
                        true
                    }
                    Err(e) => {
                        emsg!("bynk: {}: {e}", dir.display());
                        false
                    }
                };
                failed |= !ok;
            }
            if failed {
                Prepared::RunThenFail
            } else {
                Prepared::Run
            }
        }
        Ok(_) => one(input),
    }
}

/// #2378: `bynk org`.
fn run_org(command: bynk::cli::OrgCommand) -> ExitCode {
    use bynk::cli::{MemberCommand, OrgCommand, OrgTokenCommand};
    account_result(match command {
        OrgCommand::Claim {
            org,
            block,
            owner,
            target,
        } => account::claim(&account_target(target), &org, block, owner.as_deref()),
        OrgCommand::Show {
            org,
            format,
            target,
        } => account::show(
            &account_target(target),
            &org,
            matches!(format, bynk::cli::DeployFormatArg::Json),
        ),
        OrgCommand::Block { org, target } => {
            account::set_blocked(&account_target(target), &org, true)
        }
        OrgCommand::Unblock { org, target } => {
            account::set_blocked(&account_target(target), &org, false)
        }
        OrgCommand::Member { command } => match command {
            MemberCommand::Add { org, login, target } => {
                account::member_add(&account_target(target), &org, &login)
            }
            MemberCommand::Remove {
                org,
                member,
                target,
            } => account::member_remove(&account_target(target), &org, &member),
        },
        OrgCommand::Token { command } => match command {
            OrgTokenCommand::Mint {
                org,
                can,
                days,
                note,
                save,
                force,
                target,
            } => account::token_mint(
                &account_target(target),
                &org,
                &account::Mint {
                    can,
                    days,
                    note,
                    save,
                    force,
                },
            ),
            OrgTokenCommand::Revoke { org, id, target } => {
                account::token_revoke(&account_target(target), &org, &id)
            }
        },
    })
}

/// #2378: an account command's registry, from `--registry` and `--path`.
fn account_target(target: bynk::cli::AccountTarget) -> account::Target {
    account::Target {
        project: find_project_root(&target.path).unwrap_or(target.path),
        registry: target.registry,
    }
}

fn account_result(result: Result<(), bynk::fetch::FetchError>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            emsg!("bynk: {e}");
            ExitCode::FAILURE
        }
    }
}

/// #2274: `bynk registry init|add|yank`.
fn run_registry(command: bynk::cli::RegistryCommand) -> ExitCode {
    use bynk::cli::RegistryCommand;
    use bynk::registry::commands;
    let result = match command {
        RegistryCommand::Conformance {
            index,
            org,
            name,
            key,
            read_only,
            package,
            narrow_token_env,
            max_upload,
            format,
        } => {
            return run_conformance(
                bynk::registry::conformance::Options {
                    index,
                    org: org.unwrap_or_default(),
                    name,
                    key,
                    read_only,
                    package,
                    narrow_token: narrow_token_env.map(|v| std::env::var(&v).map_err(|_| v)),
                    max_upload,
                },
                matches!(format, bynk::cli::DeployFormatArg::Json),
            );
        }
        RegistryCommand::Rotate { dir, key, key_out } => commands::rotate(&dir, &key, &key_out)
            .map(|k| {
                emsg!(
                    "bynk: appended {k} to the key chain; its private key is `{}` — publish `config.json`",
                    key_out.display()
                )
            }),
        RegistryCommand::Delegate {
            dir,
            key,
            delegate_out,
        } => commands::delegate(&dir, &key, &delegate_out).map(|k| {
            emsg!(
                "bynk: delegated signing to {k}; its private key is `{}` — publish `config.json`, then sign with it",
                delegate_out.display()
            )
        }),
        RegistryCommand::Revoke {
            dir,
            target,
            key,
            force,
        } => commands::revoke(&dir, &key, &target, force).map(|n| {
            emsg!(
                "bynk: revoked {target} ({n} line(s) still signed by it) — publish `config.json`"
            )
        }),
        RegistryCommand::Resign { dir, key } => commands::resign(&dir, &key)
            .map(|n| emsg!("bynk: re-signed {n} index line(s) — publish the index files")),
        RegistryCommand::Init { dir, id, key_out } => {
            let key_out = key_out.unwrap_or_else(|| commands::default_key_path(&id));
            commands::init(&dir, &id, &key_out).map(|pin| {
                eprintln!(
                    "bynk: created registry `{id}` at `{}`; its signing key is `{}` — keep it secret, and out of the registry directory",
                    dir.display(),
                    key_out.display()
                );
                println!("{pin}");
            })
        }
        RegistryCommand::Add { dir, package, key } => {
            commands::add(&dir, &package, &key).map(|what| emsg!("bynk: added {what}"))
        }
        RegistryCommand::Serve {
            dir,
            key,
            tokens,
            listen,
        } => bynk::registry::serve::serve(&dir, &key, &tokens, &listen, |addr| {
            emsg!(
                "bynk: serving registry `{}` on {addr} (publish API at {addr}/api)",
                dir.display()
            );
        }),
        RegistryCommand::Token {
            tokens,
            organisations,
            can,
        } => bynk::registry::serve::mint(&tokens, &organisations, &can).map(|token| {
            eprintln!(
                "bynk: minted a token for {} — shown once; only its hash is in `{}`",
                organisations.join(", "),
                tokens.display()
            );
            println!("{token}");
        }),
        RegistryCommand::Yank {
            dir,
            package,
            version,
            undo,
        } => commands::yank(&dir, &package, &version, undo).map(|()| {
            emsg!(
                "bynk: {} {package} {version}",
                if undo { "un-yanked" } else { "yanked" }
            )
        }),
        RegistryCommand::Withdraw {
            dir,
            package,
            version,
            reason,
        } => commands::withdraw(&dir, &package, &version, &reason).map(|archive| {
            if archive != commands::ArchiveOutcome::Finished {
                emsg!("bynk: withdrew {package} {version}");
            }
            match archive {
                commands::ArchiveOutcome::Deleted => {
                    emsg!("bynk: deleted its archive");
                }
                commands::ArchiveOutcome::Shared(other) => emsg!(
                    "bynk: warning: kept its archive, which {other} names too (the same tree)"
                ),
                commands::ArchiveOutcome::Missing => {
                    emsg!("bynk: its archive was already gone");
                }
                commands::ArchiveOutcome::Finished => {
                    emsg!("bynk: it was already withdrawn; deleted the archive left behind");
                }
            }
        }),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            emsg!("bynk: error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// #2311: `bynk registry conformance` — the report, and a failure when any
/// check failed (`bynk.registry.nonconformant`).
fn run_conformance(opts: bynk::registry::conformance::Options, json: bool) -> ExitCode {
    use bynk::registry::conformance::Outcome;
    emsg!("bynk: registry conformance against {}", opts.index);
    let report = bynk::registry::conformance::run(&opts);
    if json {
        print!("{}", report.render_json());
    } else {
        for c in &report.checks {
            println!("  {:<5} {:<26} {}", c.outcome.as_str(), c.id, c.detail);
        }
    }
    if let Some(p) = &report.published {
        emsg!("bynk: published (and left yanked) the throwaway package `{p}`");
    }
    let summary = format!(
        "{} passed, {} failed, {} skipped",
        report.count(Outcome::Pass),
        report.count(Outcome::Fail),
        report.count(Outcome::Skip)
    );
    if report.failed() > 0 {
        for c in report.checks.iter().filter(|c| c.outcome == Outcome::Fail) {
            eprintln!(
                "bynk: error[{}]: `{}` failed — see {}",
                bynk::registry::conformance::NONCONFORMANT,
                c.id,
                c.spec
            );
        }
        emsg!("bynk: error: {summary}");
        ExitCode::FAILURE
    } else {
        emsg!("bynk: {summary}");
        ExitCode::SUCCESS
    }
}

fn run_doctor(input: PathBuf, opts: DoctorOptions, format: Format) -> ExitCode {
    let tb = SystemToolbox;

    let project_root = find_project_root(&input);
    let ctx = Context {
        in_repo: in_bynk_repo(&input),
        project_root,
        node_floor: bynk_emit::NODE_FLOOR,
    };

    let report = doctor::diagnose(&tb, &ctx, &opts);
    print!(
        "{}",
        report::render_coloured(&report, format, bynk_driver::colour::stdout())
    );

    if report.exit_nonzero(&opts) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// `bynk dev inspect …` (#3581): read a running session's agents.
fn run_dev_sub(sub: bynk::cli::DevSub) -> ExitCode {
    use bynk::cli::{DevSub, InspectSub};
    use bynk::dev_inspect::{Inspect, Page};
    let DevSub::Inspect { what } = sub;
    let (path, inspect) = match what {
        InspectSub::Agents {
            path,
            context,
            class,
        } => (path, Inspect::Agents { context, class }),
        InspectSub::Agent {
            class,
            key,
            path,
            context,
            field,
            after,
            limit,
        } => (
            path,
            Inspect::Agent {
                context,
                class,
                key,
                page: Page {
                    field,
                    after,
                    limit,
                },
            },
        ),
    };
    let Some(project_root) = find_project_root(&path) else {
        emsg!(
            "bynk: error: not inside a Bynk project (no bynk.toml found from `{}`)",
            path.display()
        );
        return ExitCode::FAILURE;
    };
    bynk::dev_inspect::command(&project_root, &inspect)
}

fn run_dev(path: PathBuf, opts: DevOptions) -> ExitCode {
    let tb = SystemToolbox;

    let Some(project_root) = find_project_root(&path) else {
        emsg!(
            "bynk: error: not inside a Bynk project (no bynk.toml found from `{}`)",
            path.display()
        );
        return ExitCode::FAILURE;
    };
    if refuse_workspace_root("dev", &project_root) {
        return ExitCode::FAILURE;
    }
    // #524: `dev` compiles and watches the whole `[paths]` layout from the
    // project root — the same shape as `bynk compile` — so no per-include
    // root is selected here any more.
    dev::run(&tb, &project_root, bynk_emit::NODE_FLOOR, &opts)
}

/// The parsed `bynk tail` flags as the options the driver runs with.
fn tail_options(
    format: bynk::cli::TailFormatArg,
    context: Vec<String>,
    all: bool,
    env: String,
    events: Vec<bynk::cli::TailEventArg>,
    omit_text: bool,
    wrangler_args: Vec<String>,
) -> bynk::tail::TailOptions {
    bynk::tail::TailOptions {
        context,
        all,
        environment: env,
        format: match format {
            bynk::cli::TailFormatArg::Human => bynk::tail::TailFormat::Human,
            bynk::cli::TailFormatArg::Json => bynk::tail::TailFormat::Json,
        },
        shape: bynk::tail::TailShape {
            events: events
                .into_iter()
                .map(|kind| match kind {
                    bynk::cli::TailEventArg::Log => bynk::tail::TailEventKind::Log,
                    bynk::cli::TailEventArg::Exception => bynk::tail::TailEventKind::Exception,
                    bynk::cli::TailEventArg::Request => bynk::tail::TailEventKind::Request,
                    bynk::cli::TailEventArg::TailInfo => bynk::tail::TailEventKind::TailInfo,
                    bynk::cli::TailEventArg::Invocation => bynk::tail::TailEventKind::Invocation,
                })
                .collect(),
            omit_text,
        },
        wrangler_args,
    }
}

/// `bynk tail`: prepare the project, then stream the deployed Worker's logs.
fn run_tail_command(
    path: PathBuf,
    lock: bynk::cli::LockArgs,
    opts: bynk::tail::TailOptions,
) -> ExitCode {
    if let Err(why) = opts.shape.check(opts.format) {
        emsg!("bynk: error: {why}");
        return ExitCode::FAILURE;
    }
    if !prepare(&path, lock.options()) {
        return ExitCode::FAILURE;
    }
    run_tail(path, opts)
}

fn run_tail(path: PathBuf, opts: bynk::tail::TailOptions) -> ExitCode {
    let tb = SystemToolbox;
    let Some(project_root) = find_project_root(&path) else {
        emsg!(
            "bynk: error: not inside a Bynk project (no bynk.toml found from `{}`)",
            path.display()
        );
        return ExitCode::FAILURE;
    };
    if refuse_workspace_root("tail", &project_root) {
        return ExitCode::FAILURE;
    }
    bynk::tail::run(&tb, &project_root, &opts)
}

/// `bynk deploy`: the `Command::Deploy` arm of [`run`], kept out of it so that function stays
/// under its length ceiling.
fn run_deploy_command(command: Command) -> ExitCode {
    let Command::Deploy {
        path,
        lock,
        context,
        worker,
        env,
        dry_run,
        no_install,
        strict_environments,
        format,
        yes,
        secrets_file,
        secrets,
        force,
        revoke_previous_edge_key,
        prune,
        prune_backlog,
        confirm_delete,
        confirm_jurisdiction,
        accept_fresh_agent,
        move_agent,
        cancel_move,
        percentage,
        promote,
        accept_schema_ahead,
        accept_compatible_skew,
        wrangler_args,
    } = command
    else {
        unreachable!("`run` passes only `Command::Deploy` here");
    };
    if !prepare(&path, lock.options()) {
        return ExitCode::FAILURE;
    }
    run_deploy(
        path,
        DeployOptions {
            by_worker: worker.is_some(),
            context: context.or(worker),
            environment: env,
            dry_run,
            no_install,
            strict_environments,
            format: format.into(),
            yes,
            secrets_file,
            secrets,
            force,
            revoke_edge_keys: revoke_previous_edge_key,
            prune,
            prune_backlog,
            confirm_delete,
            confirm_jurisdiction,
            accept_fresh_agent,
            move_agent,
            cancel_move,
            percentage,
            promote,
            accept_schema_ahead,
            accept_compatible_skew,
            wrangler_args,
        },
    )
}

fn run_deploy(path: PathBuf, opts: DeployOptions) -> ExitCode {
    let tb = SystemToolbox;
    let Some(project_root) = find_project_root(&path) else {
        emsg!(
            "bynk: error: not inside a Bynk project (no bynk.toml found from `{}`)",
            path.display()
        );
        return ExitCode::FAILURE;
    };
    if refuse_workspace_root("deploy", &project_root) {
        return ExitCode::FAILURE;
    }
    deploy::run(&tb, &project_root, bynk_emit::NODE_FLOOR, &opts)
}

/// `bynk check`'s arm: fetch what a lockfile needs, then check (or, with `--unsafe-html`, list
/// the `Html.unsafe` calls of the build).
#[allow(clippy::too_many_arguments)]
fn run_check_command(
    input: PathBuf,
    format: CheckFormatArg,
    fix: Option<Vec<String>>,
    emit: bool,
    each: bool,
    env: String,
    listing: bynk::cli::ListingArgs,
    lock: bynk::cli::LockArgs,
) -> ExitCode {
    let prepared = prepare_each(&input, each, lock.options());
    if matches!(prepared, Prepared::Stop) {
        return ExitCode::FAILURE;
    }
    if let Some(flag) = listing.flag()
        && matches!(format, CheckFormatArg::Ndjson)
    {
        emsg!(
            "bynk: error: `--format ndjson` is not available with `{flag}`; use `--format json`, which prints one document"
        );
        return ExitCode::FAILURE;
    }
    if listing.flag().is_some() {
        let target = bynk_driver::check_target(&input, each);
        let form = match format {
            CheckFormatArg::Rich => bynk_driver::project::unsafe_html::Form::Text,
            CheckFormatArg::Short => bynk_driver::project::unsafe_html::Form::Short,
            CheckFormatArg::Json | CheckFormatArg::Ndjson => {
                bynk_driver::project::unsafe_html::Form::Json
            }
        };
        let listed = if listing.unsafe_html {
            bynk_driver::unsafe_html_cmd::run("bynk", &target, form, &env)
        } else {
            bynk_driver::int_overflow_cmd::run("bynk", &target, form, &env)
        };
        return prepared.finish(listed);
    }
    prepared.finish(run_check(input, format, fix, emit, each, env))
}

/// `bynk check` (#487): type-check in-process via the linked pipeline.
fn run_check(
    input: PathBuf,
    format: CheckFormatArg,
    fix: Option<Vec<String>>,
    emit: bool,
    each: bool,
    environment: String,
) -> ExitCode {
    check::run(input, format, fix, emit, each, &environment)
}

/// #5632: what the projects that depend on a published package may need to allow.
fn print_published_gates(published: &bynk::registry::publish::Published) {
    if !published.gates.is_empty() {
        emsg!(
            "bynk: projects that use it may need to allow: {}",
            bynk::registry::gates::quoted(&published.gates)
        );
    }
}

/// The short `bynk check` of the `default` environment: what publishing runs first.
fn check_default(root: PathBuf) -> ExitCode {
    run_check(
        root,
        CheckFormatArg::Short,
        None,
        false,
        false,
        bynk_driver::DEFAULT_ENVIRONMENT.to_string(),
    )
}

/// `bynk fmt` (#487): format in-process via `bynk-fmt`.
fn run_fmt(args: bynk_driver::FmtArgs) -> ExitCode {
    fmt::run(args)
}

/// `bynk test` (#487, #2998): run the project's tests in-process.
fn run_test(args: bynk_driver::test_runner::TestArgs) -> ExitCode {
    test::run(args)
}

/// #2207 (decision C): `dev` and `deploy` run one project, and a workspace
/// root isn't one. Says so and returns `true` when `root` is a workspace root.
fn refuse_workspace_root(command: &str, root: &Path) -> bool {
    if !bynk_driver::project::is_workspace_root(root) {
        return false;
    }
    emsg!(
        "bynk {command}: error: `{}` is a workspace root, not a project — run `bynk {command}` inside a member",
        root.display()
    );
    true
}

/// Walk up from `start` for the nearest `bynk.toml` (the project root).
fn find_project_root(start: &Path) -> Option<PathBuf> {
    let mut dir = start.canonicalize().ok()?;
    loop {
        if dir.join("bynk.toml").is_file() {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// Are we inside the Bynk source repo? Gates the contributor `build`
/// capability. Identified by the workspace markers `bynk-driver/Cargo.toml` and
/// `design/decisions` in some ancestor.
fn in_bynk_repo(start: &Path) -> bool {
    let Ok(mut dir) = start.canonicalize() else {
        return false;
    };
    loop {
        if dir.join("bynk-driver").join("Cargo.toml").is_file()
            && dir.join("design").join("decisions").is_dir()
        {
            return true;
        }
        if !dir.pop() {
            return false;
        }
    }
}

fn report_prepared(done: &bynk::fetch::Prepared) {
    for f in &done.fetched {
        emsg!("bynk: fetched {f}");
    }
    for w in &done.warnings {
        emsg!("bynk: warning: {w}");
    }
    if done.wrote_lock {
        emsg!("bynk: wrote bynk.lock");
    }
}
