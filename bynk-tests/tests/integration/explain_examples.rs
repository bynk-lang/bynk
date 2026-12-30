//! The `bynk explain` example gate (#3163).
//!
//! An [`Explain::example`] is a short before-and-after snippet, written to be
//! read: it elides bodies with `…` and shows statements without the unit around
//! them, so it cannot be compiled as it stands. Each explained code therefore
//! has a *bad* and a *good* whole program under
//! `tests/fixtures/explain/<code>/`: the bad one must fail to compile with that
//! code, and with no other; the good one must compile. A fixture takes one of
//! two forms, never a mixture:
//!
//! - **file form**, for a rule one file can show: `bad.bynk` and `good.bynk`.
//!   A program that starts `commons …` is compiled as a single file, and one
//!   that starts `context …` as a one-file project, as `doc_examples.rs` does.
//! - **directory form**, for a rule that needs a second unit or a manifest:
//!   `bad/` and `good/`, each a project tree laid out as the project-mode
//!   negative fixtures are (`src/…`, with an optional `bynk.toml`) and compiled
//!   as they are (`e2e.rs`'s `compile_fixture`).
//!
//! - **lone form** (#3853), for a rule that fires only when a file is built on
//!   its own: `bad.bynk`, built as a single file whatever its header (so a
//!   `context`, `suite` or `adapter` file, or a file that declares an asset or an
//!   embed, is refused as `bynk compile file.bynk` refuses it), and `good.bynk`
//!   or a `good/` project tree, built as above, which is the fix: the same file
//!   built in a project. A `lone.txt` at the fixture's root (its text is a reason
//!   for the reader) chooses it. It needs `bad.bynk`, so it is refused beside a
//!   `bad/`, and it takes no file labels, since the bad side has one file.
//!
//! **Companion diagnostics (#3853).** The bad program must fail with the code and no
//! other, unless the rule cannot be shown alone: a lexer error is followed by the error the
//! parser or checker reports of what is left, and a warning can come with an error. An
//! `also.txt` at the fixture's root, one code per line (`#` starts a comment, a blank line is
//! skipped), names the other codes the bad program reports. The set of codes it reports must
//! then be the example's code and exactly those, so a listed companion that is no longer
//! reported fails, as does one that is new. The example's code must still be on a `✗` line.
//! It is read in every form, applies to the bad side only, and a code listed in it must be a
//! real one, and not the example's own.
//!
//! **Errors with no source file (#3853).** A few errors are reported with no file to read a
//! line from (the schema registry's checks and the platform check, which are not attributed to
//! the file that causes them), so the gate cannot tell which line they are on. An `unplaced.txt`
//! at the fixture's root, in the format of `also.txt`, names the codes among the example's own
//! and its companions that arrive that way. For the example's own code the check that the error
//! is on a `✗` line is then waived, since there is no line to check, and the example still marks
//! its `✗` line. The waiver is only for an error that really has no file: a listed code the
//! compiler attributes to a file fails, whether or not the build snapshots that file, and so does
//! a listed companion that has one, so the entry is removed the day the attribution is fixed and
//! cannot hide a regression in it.
//!
//! The snippet is tied to the pair line by line. A line marked `✗` must appear
//! in the bad program, a line marked `✓` in the good one, and an unmarked line
//! in either, compared without the trailing comment and the indentation; a line
//! that elides with `…` is compared up to the `…`. In the directory form a line
//! may be in any file of its project. The compiler must also report the code on
//! a line marked `✗`, in the file it attributes the error to. So the line an
//! explanation calls wrong is the one the compiler refuses, for the reason
//! given, the line it calls right is in a program it accepts, and a syntax
//! change that breaks either fails here.
//!
//! **File labels.** An example that spans files says which one each snippet is
//! in with a comment-only line holding just a path, such as `// shop.bynk` or
//! `// shop/till.bynk`: the file's path under the project's `src/`,
//! `// bynk.toml` for the manifest, or (#3927) a template's file under
//! `embeds/`, such as `// embeds/page.html`. The label applies until the next one, and
//! the gate holds each line under it to that file: a line marked `✗` must be in
//! the labelled file of the bad project, a `✓` line in the labelled file of the
//! good one, and an unmarked line in either. A line before the first label may
//! be in any file. A label must name a file that exists in the bad or the good
//! project, and a label in the file form is refused, since it has no files to
//! name.
//!
//! **Layout.** The line comparison ignores indentation, so the example is also
//! checked as `bynk explain` prints it, that is, the string after Rust has
//! decoded it. Within a run of non-blank lines, a line inside a `{ … }` block
//! must be indented past the line that opens the block, by any width, and the
//! closing `}` must be back at that line's indentation. A blank line ends the
//! run, so an example may leave a block open. One shape is not a nesting: a
//! block opener marked `✗` directly followed, at the same indentation, by a
//! block opener marked `✓` is the line and its replacement. This catches a
//! body printed flush left, which happens when its indentation is written as
//! source whitespace after a `\` line continuation: the continuation swallows
//! it, so leading spaces are written `\x20`. For the same reason a source line
//! holding only `\` prints no blank line, and is refused anywhere in
//! `diagnostics.rs`; a blank line is `\n\`. The layout needs no fixture, so it
//! is reported even for a code whose fixture fails to load.
//!
//! **Target and schema history.** A project-form side is compiled for the
//! bundle target, with no recorded schema history. Two files at the side's own
//! root (`bad/`, `good/`; each side has its own) change that, as a negative
//! fixture's do: `target.txt` holding `workers` compiles it for the Workers
//! target, `platform.txt` (`node` or `browser`) for another platform, and a `bynk.schema.lock` is read as the project's
//! recorded schema history, so the schema-evolution rules can fire. A code whose
//! rule needs one of these gives both sides the same file, unless the fix is the default one
//! (`bynk.target.vendor_required`: only `bad/` names a platform and the good side builds for the
//! default). Its `✗` and `✓` lines are then the same text, so the gate shows that the good side
//! compiles, not what makes it differ.
//!
//! [`Explain::example`]: bynk_syntax::diagnostics::Explain::example

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use bynk_syntax::diagnostics::EXPLANATIONS;

/// Explained codes that are **warnings**, which this gate cannot back: it compiles `bad/`
/// and requires the code among its *errors*. Each is held by a positive fixture
/// with an `expected_warnings.txt` instead (`fixtures/positive/`), named here.
const WARNING_ONLY: &[(&str, &str)] = &[
    (
        "bynk.tcp.cleartext",
        "a warning; `positive/3518_tcp_surface` holds it with `expected_warnings.txt`, beside the TLS and STARTTLS instances it leaves alone",
    ),
    (
        "bynk.option.error_discarded",
        "a warning; `positive/5178_option_error_discarded` holds every warned shape and the forms it leaves alone, with `expected_warnings.txt`",
    ),
    (
        "bynk.sql.tagged_statement",
        "a hint, which the positive-fixture gate leaves out; `tests/system/sql_tagged_statement_hint.rs` holds it and its `--fix`",
    ),
    (
        "bynk.locale.render_shadows_bundle",
        "a warning; `positive/911_message_codes_per_unit` holds it (`shop.mixed`) with `expected_warnings.txt`",
    ),
    (
        "bynk.container.unbounded_instances",
        "a warning; `positive/4112_container_unbounded_instances` holds it with `expected_warnings.txt`, and `positive/4112_container_bounded_instances` holds the good cases",
    ),
    (
        "bynk.html.unsafe_literal",
        "a hint, which the positive-fixture gate leaves out; `tests/system/unsafe_html_listing.rs` holds it, with its fix",
    ),
    (
        "bynk.parse.let_else_staircase",
        "a hint, which the positive-fixture gate leaves out; `tests/system/let_else_staircase.rs` holds it, with its fix",
    ),
    (
        "bynk.lex.prefix_form_tag",
        "a hint, which the positive-fixture gate leaves out; `tests/system/prefix_form_tag_hint.rs` holds it",
    ),
    (
        "bynk.http.body_cap_defaulted",
        "a hint, which the positive-fixture gate leaves out; `tests/system/body_cap_hint.rs` holds it",
    ),
    (
        "bynk.store.unique_implies_indexed",
        "a warning; `positive/4038_store_unique_behaviour` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.actor.api_key_unlimited",
        "a warning; `positive/3939_api_key_unlimited` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.types.wire_name_shadowed",
        "a warning; `positive/4560_enum_wire_name_user_method` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.actor.signed_cookie_issue_on_safe_method",
        "a warning; `positive/3825_issue_on_safe_method` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.actor.signed_cookie_ttl_long",
        "a warning; `positive/3386_signed_cookie_ttl_long` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.actor.signed_cookie_unprefixed",
        "a warning; `positive/3386_signed_cookie_unprefixed` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.http.cookie_question_not_found",
        "a warning; `positive/5179_request_input_question_lints` holds it with `expected_warnings.txt`, and the `let … else` / `match` forms beside it are clean",
    ),
    (
        "bynk.http.query_question_not_found",
        "a warning; `positive/5179_request_input_question_lints` holds it with `expected_warnings.txt`, and the `let … else` / `match` forms beside it are clean",
    ),
    (
        "bynk.http.result_ok_question_not_found",
        "a warning; `positive/5179_request_input_question_lints` holds it with `expected_warnings.txt`, and the `let … else` / `match` forms beside it are clean",
    ),
    (
        "bynk.http.cookie_cross_site_without_credentials",
        "a warning; `positive/3329_cookie_cross_site_without_credentials` holds it with `expected_warnings.txt`, and `positive/3329_cookie_cross_site_credentials` holds the credentialed good case",
    ),
    (
        "bynk.commons.capability_unused",
        "a warning; `positive/3959_commons_capability_unused` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.consumes.capability_not_selected",
        "a warning; `positive/3536_per_file_consumes` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.consumes.unit_not_consumed",
        "a warning; `positive/3536_per_file_consumes` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.consumes.type_not_selected",
        "a warning; `positive/3536_unselected_type_warns` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.event.unbounded_payload",
        "a warning; `positive/3898_event_unbounded_payload` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.http.cookie_untyped_has_field",
        "a warning; `positive/3446_cookie_untyped_has_field` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.cron.numeric_weekday",
        "a warning; `positive/4058_cron_schedule_warnings` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.cron.uneven_step",
        "a warning; `positive/4058_cron_schedule_warnings` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.d1.column_affinity",
        "a warning; `positive/4046_sql_column_types` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.d1.decimal_numeric_affinity",
        "a warning; `positive/4200_d1_decimal_row` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.queue.no_dead_letter",
        "a warning; `positive/3877_queue_no_dead_letter` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.queue.undecodable_unreachable",
        "a warning; `positive/4279_queue_undecodable_unreachable` holds it with `expected_warnings.txt`, and `positive/4279_queue_undecodable_system_silent` shows a `system` case without it",
    ),
    (
        "bynk.queue.untyped_send",
        "a warning; `positive/3644_queue_one_consumer_many_producers` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.http.headers_field_consumed_optional",
        "a warning; `positive/4266_headers_consumed_optional` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.http.cookie_domain_widens",
        "a warning; `positive/3329_cookie_domain_widens` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.postgres.sql_invalid",
        "a warning (the parser is not Postgres' own); `positive/3321_postgres_sql_invalid` and `_in_transaction` hold it with `expected_warnings.txt`",
    ),
    (
        "bynk.mysql.sql_invalid",
        "a warning (the parser is not MySQL's own); `positive/3322_mysql_sql_invalid` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.agent.write_after_erase",
        "a warning; `positive/3931_agent_erase_write_after` holds it with `expected_warnings.txt`",
    ),
    (
        "bynk.match.as_on_wildcard",
        "a warning; `positive/3971_as_on_wildcard` holds it with `expected_warnings.txt`, and `positive/3971_pattern_as` holds the good case",
    ),
    (
        "bynk.match.refined_pattern_is_range",
        "a warning; `positive/3972_refined_pattern_is_range` holds it with `expected_warnings.txt`, and `positive/3972_range_pattern_is_exhaustive` holds the good case",
    ),
    (
        "bynk.types.regex_needs_newer_node",
        "a warning; `positive/5735_regex_needs_newer_node` holds it with `expected_warnings.txt`, and runs the leading `(?i)` beside it",
    ),
];

/// Explained codes whose example is not Bynk source, with the reason. Their
/// examples show a lockfile, a manifest entry or a command line, which no compile can check.
const NOT_BYNK_SOURCE: &[(&str, &str)] = &[
    (
        "bynk.container.output_outside_project",
        "a build refusal that depends on where the build is written (`[build] out` or `--out`), shown as a manifest entry; there is no Bynk program to compile",
    ),
    (
        "bynk.deploy.agent_move_refused",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.deploy.agent_move_window",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.deploy.move_agent_unused",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.deploy.cancel_move_unused",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.deploy.move_commit_unconfirmed",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.deploy.move_interleaved",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.deploy.move_open",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.deploy.move_transfer_lost",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.facts_missing",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.database_schema_ahead",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.agent_schema_older",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.layout_older",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.class_changed",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.contract_skew",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.id_unrecorded",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.secret_changed",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.split_pinned",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.history_unplaceable",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.membership_changed",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.move_open",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.revert.move_version",
        "a deploy-time refusal of `bynk revert`, shown as a command line and its plan; there is no Bynk program to compile",
    ),
    (
        "bynk.package.alias_shadows_unit",
        "the example is a `[dependencies]` entry in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.package.dependency_not_found",
        "the example is a `[dependencies]` entry in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.package.name_mismatch",
        "the example is a `[dependencies]` entry in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.package.toolchain_too_old",
        "the example is a `[package] toolchain` entry in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check; the check depends on the running bynk's version, which a fixture cannot pin",
    ),
    (
        "bynk.project.export_context",
        "the example is a `[package] exports` entry in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.package.duplicate_source",
        "the example is a `[dependencies]` entry in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.dependency.path_outside_root",
        "the example is a `[dependencies]` entry in a dependency's `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.registry.withdrawn",
        "the example is the rendered diagnostic and a `bynk update` command",
    ),
    (
        "bynk.requires.unapproved",
        "the example is a `bynk.lock` table before and after `bynk approve`",
    ),
    (
        "bynk.d1.migration_name",
        "the example is the file names in `migrations/`, and the diagnostic is attributed to the migration file, which has no Bynk line to check",
    ),
    (
        "bynk.deploy.context_in_two_groups",
        "the example is a `[deploy.workers]` table in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.deploy.duplicate_hostname",
        "the example is a `[deploy.workers]` table in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.deploy.empty_group",
        "the example is a `[deploy.workers]` table in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.deploy.group_name_conflict",
        "the example is a `[deploy.workers]` table in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.deploy.not_a_context",
        "the example is a `[deploy.workers]` table in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.tail.cycle",
        "the example is a `[deploy]` or `[deploy.workers]` table in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.tail.no_handler",
        "the example is a `[deploy]` or `[deploy.workers]` table in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.tail.self_consumer",
        "the example is a `[deploy]` or `[deploy.workers]` table in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.tail.unknown_consumer",
        "the example is a `[deploy]` or `[deploy.workers]` table in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.deploy.tail_needs_paid_plan",
        "a deploy-time refusal of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.deploy.unknown_context",
        "the example is a `[deploy.workers]` table in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.package.dependency_cycle",
        "the example is the `[dependencies]` of two packages' `bynk.toml`, and the diagnostic is attributed to no file, so there is no line to check",
    ),
    (
        "bynk.project.export_unknown",
        "the example is a `[package] exports` entry in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.project.unstable_unknown_item",
        "the example is an `[unstable] allow` entry in `bynk.toml`, and the diagnostic is attributed to the manifest, which has no line to check",
    ),
    (
        "bynk.split.agent_schema",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.agent_surface_changed",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.agent_surface_unknown",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.classes_changed",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.contract_breaking",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.contract_callee_fixed",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.contract_not_accepted",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.contract_unknown",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.credentials_missing",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.cron_both_versions",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.facts_missing",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.ledger_stale",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.lock_unreadable",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.membership_changed",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.migrations_pending",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.move_open",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.no_stable",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.open",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.partial",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.pin_baked",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.pin_stale",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.pins_too_large",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.resource_changed",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.secrets",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.trigger_set_unknown",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.unrecorded",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.unsupported_surface",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.wrangler_old",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.accept_schema_ahead_unused",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.unconfirmed",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.split.none",
        "a deploy-time refusal or warning of `bynk deploy`, shown as a command line and its output; there is no Bynk program to compile",
    ),
    (
        "bynk.project.file_and_directory",
        "the example is a directory layout, and the diagnostic has no source position",
    ),
    (
        "bynk.project.no_sources",
        "the example is a project with no sources where it looks for them, and the diagnostic has no source file",
    ),
    (
        "bynk.target.browser_bundle_only",
        "a build-option refusal with no source position, shown as a command line; there is no Bynk program to compile",
    ),
    (
        "bynk.internal.missing_checker_fact",
        "a compiler fault no program provokes (the checker passed it): the example is the report the compiler prints, and there is no Bynk program to compile",
    ),
];

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/explain")
}

/// One compile error: its code, the 1-indexed line it is reported on, and the
/// text of the file that line is in (so the line can be matched to the example).
/// `text` is `None` when the error names no source file, or one the build did
/// not snapshot, so there is no line to read. `attributed` is whether the
/// compiler named a source file for it at all, snapshotted or not: it is what
/// `unplaced.txt` is held to (#3853), since an error attributed to a file the
/// build does not snapshot (the schema lock, say) has no `text` but is placed.
struct Reported {
    code: String,
    line: usize,
    text: Option<String>,
    attributed: bool,
}

/// One side of a fixture, the bad program or the good one: its source files as
/// `(path under the side, text)`, what compiling them reports (nothing on
/// success), and how to name it in a failure message.
struct Side {
    name: String,
    files: Vec<(String, String)>,
    errors: Vec<Reported>,
}

/// Compile one single-file program. `alone` builds it as one file whatever its
/// header, as `bynk compile file.bynk` does (the lone form); otherwise a
/// `context` file is compiled as a one-file project.
fn errors_of(source: &str, tag: &str, alone: bool) -> Vec<Reported> {
    let located = |errors: &[bynk_syntax::error::CompileError]| {
        errors
            .iter()
            .filter(|e| bynk_syntax::Severity::for_error(e) != bynk_syntax::Severity::Hint)
            .map(|e| Reported {
                code: e.category.to_string(),
                line: bynk_syntax::span::line_col(source, e.span.start).0,
                text: Some(source.to_string()),
                attributed: true,
            })
            .collect()
    };
    let header = source
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("//"))
        .unwrap_or("");
    if let Some(name) = header.strip_prefix("context ").filter(|_| !alone) {
        let name = name.trim_end_matches('{').trim();
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("explain-{tag}"));
        let _ = fs::remove_dir_all(&root);
        let file = root.join(name.split('.').collect::<PathBuf>().with_extension("bynk"));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, source).unwrap();
        let result = bynk_driver::project::compile_project(&bynk_testkit::compile_options_single(
            root.clone(),
        ))
        .map_err(bynk_driver::project::ProjectFailure::flatten);
        let _ = fs::remove_dir_all(&root);
        match result {
            Ok(_) => Vec::new(),
            Err(errors) => located(&errors),
        }
    } else {
        match bynk_emit::compile(source, tag) {
            Ok(_) => Vec::new(),
            Err(errors) => located(&errors),
        }
    }
}

/// How a project-form side is compiled: its `target.txt` (`workers`; the
/// bundle target when absent), its `platform.txt` (read by the compile) and,
/// when it has a `bynk.schema.lock`, that recorded schema history. Each is
/// read from the side's own root (`bad/`, `good/`), as a negative fixture's
/// are, and a side with none compiles as before.
fn side_settings(
    root: &Path,
) -> (
    bynk_driver::project::BuildTarget,
    Option<bynk_driver::project::SchemaLock>,
) {
    let schema = root
        .join("bynk.schema.lock")
        .is_file()
        .then(|| bynk_driver::schema_lock::read_only(root).unwrap_or_else(|e| panic!("{e}")));
    (super::e2e::fixture_target(root), schema)
}

/// Compile a project tree as the project-mode negative fixtures are, reading
/// each error's line in the file it is attributed to. The tree is only read.
fn project_errors(root: &Path) -> Vec<Reported> {
    let (target, schema) = side_settings(root);
    let Err(failure) = super::e2e::compile_fixture_with(root, target, schema) else {
        return Vec::new();
    };
    reported_in(
        failure
            .errors
            .iter()
            .filter(|a| bynk_syntax::Severity::for_error(&a.error) != bynk_syntax::Severity::Hint),
        &failure.snapshots,
    )
}

/// Each error with the line it is attributed to, read from the snapshot of its file.
fn reported_in<'a>(
    errors: impl Iterator<Item = &'a bynk_driver::project::AttributedError>,
    snapshots: &[(PathBuf, String)],
) -> Vec<Reported> {
    errors
        .map(|attributed| {
            let text = attributed
                .source_path
                .as_deref()
                .and_then(|path| snapshots.iter().find(|(p, _)| p == path))
                .map(|(_, text)| text.clone());
            let start = attributed.error.span.start;
            Reported {
                code: attributed.error.category.to_string(),
                line: text
                    .as_deref()
                    .map_or(0, |t| bynk_syntax::span::line_col(t, start).0),
                text,
                attributed: attributed.source_path.is_some(),
            }
        })
        .collect()
}

/// The `.bynk` files and `bynk.toml` under `root`, as `(path under root, text)`
/// in path order. The example's lines are held to these.
fn source_files(root: &Path) -> Vec<(String, String)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir).unwrap().map(Result::unwrap) {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else if path.extension().is_some_and(|x| x == "bynk")
                || path.ends_with("bynk.toml")
                || is_template_file(&path, root)
            {
                let rel = path.strip_prefix(root).unwrap();
                let rel = rel.to_string_lossy().replace('\\', "/");
                // An embed's file may be meant not to be text (`bynk.embed.invalid_encoding`).
                if let Ok(text) = fs::read_to_string(&path) {
                    out.push((rel, text));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// #3927: an HTML file under the project's `embeds/`, which a `template`
/// declaration reads and whose lines a template's diagnostics point at.
fn is_template_file(path: &Path, root: &Path) -> bool {
    path.extension().is_some_and(|x| x == "html")
        && path
            .strip_prefix(root)
            .is_ok_and(|rel| rel.starts_with("embeds"))
}

/// Which form a fixture directory takes, or why it is malformed.
fn fixture_form(dir: &Path) -> Result<bool, String> {
    let file = |n: &str| dir.join(n).is_file();
    let tree = |n: &str| dir.join(n).is_dir();
    match (
        file("bad.bynk"),
        file("good.bynk"),
        tree("bad"),
        tree("good"),
    ) {
        (true, true, false, false) => Ok(false),
        (false, false, true, true) => Ok(true),
        (false, false, false, false) => {
            Err("has no fixture: add `bad.bynk` and `good.bynk`, or `bad/` and `good/`".to_string())
        }
        (b, g, false, false) if b != g => {
            Err("has only one of `bad.bynk` and `good.bynk`: it needs both".to_string())
        }
        (false, false, b, g) if b != g => {
            Err("has only one of `bad/` and `good/`: it needs both".to_string())
        }
        _ => Err(
            "mixes the file form and the directory form: use `bad.bynk` and \
                  `good.bynk`, or `bad/` and `good/`, not both"
                .to_string(),
        ),
    }
}

/// The lone form (#3853), chosen by a `lone.txt` at the fixture's root: whether the good side
/// is a project tree (`good/`) rather than a file (`good.bynk`). The bad side is always the
/// file `bad.bynk`, built on its own, so a `bad/` beside the marker is refused, and so is a
/// good side that is neither or both.
fn lone_form(dir: &Path) -> Result<bool, String> {
    if !dir.join("bad.bynk").is_file() || dir.join("bad").is_dir() {
        return Err("has a `lone.txt`, which builds `bad.bynk` on its own: it needs `bad.bynk` and no `bad/`".to_string());
    }
    match (dir.join("good.bynk").is_file(), dir.join("good").is_dir()) {
        (true, false) => Ok(false),
        (false, true) => Ok(true),
        _ => Err(
            "has a `lone.txt`: its good side is `good.bynk` or `good/`, one of them".to_string(),
        ),
    }
}

/// Load and compile one side of a fixture: `which` is `bad` or `good`.
fn load_side(
    dir: &Path,
    project: bool,
    which: &str,
    tag: &str,
    alone: bool,
) -> Result<Side, String> {
    if !project {
        let name = format!("{which}.bynk");
        let source = fs::read_to_string(dir.join(&name)).map_err(|e| format!("{name}: {e}"))?;
        let errors = errors_of(&source, &format!("{tag}-{which}"), alone);
        return Ok(Side {
            name,
            files: vec![(format!("{which}.bynk"), source)],
            errors,
        });
    }
    let root = dir.join(which);
    if !root.join("src").is_dir() {
        return Err(format!("`{which}/` has no `src/` directory"));
    }
    Ok(Side {
        name: format!("{which}/"),
        files: source_files(&root),
        errors: project_errors(&root),
    })
}

/// A line's code, without its trailing `//` comment and its indentation.
///
/// This reads text, not tokens. It assumes no string literal in an example
/// holds a `//` after whitespace, or a `✗` or `✓`: none does today, and one
/// that did would fail the gate, not pass it, because its line would be cut
/// short or marked and then not found.
fn code_of(line: &str) -> &str {
    // A `//` inside a string literal (a URL, say) is not a comment: take the
    // last `//` that is preceded by whitespace or starts the line.
    let cut = line
        .match_indices("//")
        .filter(|(i, _)| *i == 0 || line[..*i].ends_with(char::is_whitespace))
        .map(|(i, _)| i)
        .last();
    match cut {
        Some(i) => line[..i].trim(),
        None => line.trim(),
    }
}

/// A line's mark: `Some(true)` if it carries `✗`, `Some(false)` for `✓`, and
/// `None` for neither or both.
fn mark_of(line: &str) -> Option<bool> {
    match (line.contains('✗'), line.contains('✓')) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// The code lines of an example, each with its mark (see [`mark_of`]).
fn example_lines(example: &str) -> Vec<(&str, Option<bool>)> {
    example
        .lines()
        .map(|line| (code_of(line), mark_of(line)))
        .filter(|(code, _)| !code.is_empty())
        .collect()
}

/// The 1-indexed lines of `program` that are the example line `code`. A `code`
/// that elides with `…` matches a line that starts with what precedes the `…`;
/// with nothing before the `…` there is nothing to compare, so it matches none.
fn lines_matching(program: &str, code: &str) -> Vec<usize> {
    let (want, elided) = match code.split_once('…') {
        Some((before, _)) => (before.trim(), true),
        None => (code, false),
    };
    if want.is_empty() {
        return Vec::new();
    }
    program
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let have = code_of(line);
            if elided {
                have.starts_with(want)
            } else {
                have == want
            }
        })
        .map(|(i, _)| i + 1)
        .collect()
}

fn has_line(program: &str, code: &str) -> bool {
    !lines_matching(program, code).is_empty()
}

/// Whether any file of `side` holds the example line `code`.
fn side_has(side: &Side, code: &str) -> bool {
    side.files.iter().any(|(_, text)| has_line(text, code))
}

/// Whether `side` holds the example line `code` in the file `label` names, or
/// in any file when the line has no label.
fn side_has_in(side: &Side, label: Option<&str>, code: &str) -> bool {
    let Some(label) = label else {
        return side_has(side, code);
    };
    let want = labelled_path(label);
    (side.files.iter()).any(|(path, text)| *path == want && has_line(text, code))
}

/// The file label in force at each code line of `example`, in step with
/// [`example_lines`]: `None` before the first label.
fn line_labels(example: &str) -> Vec<Option<&str>> {
    let mut current = None;
    let mut out = Vec::new();
    for line in example.lines() {
        if let Some(label) = file_label(line) {
            current = Some(label);
        } else if !code_of(line).is_empty() {
            out.push(current);
        }
    }
    out
}

/// A comment-only line that holds just a path is a file label (see the module
/// doc): the path of a `.bynk` file under `src/`, or `bynk.toml`.
fn file_label(line: &str) -> Option<&str> {
    let label = line.trim().strip_prefix("//")?.trim();
    let is_path = !label.contains(char::is_whitespace)
        && (label.ends_with(".bynk")
            || label == "bynk.toml"
            || (label.starts_with("embeds/") && label.ends_with(".html")));
    is_path.then_some(label)
}

/// Where a labelled file lives under a project side.
fn labelled_path(label: &str) -> String {
    if label == "bynk.toml" || label.starts_with("embeds/") {
        label.to_string()
    } else {
        format!("src/{label}")
    }
}

/// Failures of an example's file labels: one that names no file of the bad or
/// good project, or any label in a single-file fixture.
fn label_failures(example: &str, project: bool, bad: &Side, good: &Side) -> Vec<String> {
    let mut out = Vec::new();
    for label in example.lines().filter_map(file_label) {
        let want = labelled_path(label);
        let exists = |side: &Side| side.files.iter().any(|(path, _)| *path == want);
        if !project {
            out.push(format!(
                "the example labels a file `{label}`, but a single-file fixture has no files to label"
            ));
        } else if !exists(bad) && !exists(good) {
            out.push(format!(
                "the example labels a file `{label}`, but neither `bad/` nor `good/` has `{want}`"
            ));
        }
    }
    out
}

/// The failures of the compile side of a fixture: the bad program fails with
/// the code alone, and the good one compiles.
fn compile_failures(code: &str, also: &BTreeSet<String>, bad: &Side, good: &Side) -> Vec<String> {
    let mut out = Vec::new();
    let reported: BTreeSet<&str> = bad.errors.iter().map(|e| e.code.as_str()).collect();
    let expected: BTreeSet<&str> = std::iter::once(code)
        .chain(also.iter().map(String::as_str))
        .collect();
    if reported != expected {
        let got: Vec<(&str, usize)> = bad.errors.iter().map(|e| (&*e.code, e.line)).collect();
        let how = if also.is_empty() {
            "must fail with this code alone".to_string()
        } else {
            format!("must fail with this code and {also:?}, and no other")
        };
        out.push(format!(
            "{}: {} {how}, but its errors are {got:?}",
            code, bad.name
        ));
    }
    if !good.errors.is_empty() {
        let got: Vec<(&str, usize)> = good.errors.iter().map(|e| (&*e.code, e.line)).collect();
        out.push(format!(
            "{}: {} must compile, but its errors are {got:?}",
            code, good.name
        ));
    }
    out
}

/// The codes an `unplaced.txt` at the fixture's root names (none without one): each is the
/// example's own code or one of its companions, and a code is listed once.
fn unplaced_codes(
    dir: &Path,
    code: &str,
    also: &BTreeSet<String>,
) -> Result<BTreeSet<String>, String> {
    let text = match fs::read_to_string(dir.join("unplaced.txt")) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(e) => return Err(format!("`unplaced.txt` cannot be read: {e}")),
    };
    let mut out = BTreeSet::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        if line != code && !also.contains(line) {
            return Err(format!(
                "`unplaced.txt` lists `{line}`, which is neither the example's code nor one `also.txt` names"
            ));
        }
        if !out.insert(line.to_string()) {
            return Err(format!("`unplaced.txt` lists `{line}` twice"));
        }
    }
    Ok(out)
}

/// The companion codes an `also.txt` at the fixture's root names (none without one).
fn also_codes(dir: &Path, code: &str) -> Result<BTreeSet<String>, String> {
    let text = match fs::read_to_string(dir.join("also.txt")) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(e) => return Err(format!("`also.txt` cannot be read: {e}")),
    };
    let mut out = BTreeSet::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        if line == code {
            return Err(format!("`also.txt` lists `{line}`, the example's own code"));
        }
        if !bynk_syntax::diagnostics::REGISTRY
            .iter()
            .any(|d| d.code == line)
        {
            return Err(format!(
                "`also.txt` lists `{line}`, which is not a diagnostic code"
            ));
        }
        if !out.insert(line.to_string()) {
            return Err(format!("`also.txt` lists `{line}` twice"));
        }
    }
    Ok(out)
}

/// The failures of the example's marks: some `✗` and some `✓` line, and the
/// bad program's error reported, in its own file, on a line marked `✗`, so the
/// marked line is the cause and not merely a line of a program that fails
/// somewhere else.
fn mark_failures(
    code: &str,
    unplaced: &BTreeSet<String>,
    lines: &[(&str, Option<bool>)],
    bad: &Side,
) -> Vec<String> {
    let mut out = Vec::new();
    for want_bad in [true, false] {
        if !lines.iter().any(|(_, mark)| *mark == Some(want_bad)) {
            let mark = if want_bad { '✗' } else { '✓' };
            out.push(format!("{code}: the example marks no line `{mark}`"));
        }
    }
    let marked = |e: &Reported| {
        let text = e.text.as_deref().unwrap_or_default();
        lines
            .iter()
            .filter(|(_, mark)| *mark == Some(true))
            .any(|(want, _)| lines_matching(text, want).contains(&e.line))
    };
    // Only the example's own code: a companion is reported where it is, and need not be marked.
    let own: Vec<&Reported> = bad.errors.iter().filter(|e| e.code == code).collect();
    // A code `unplaced.txt` names (the example's own or a companion) has no file: it must really
    // have none, whether or not the build snapshots the file it would be attributed to. Any
    // other code with no file is a failure, below.
    let waived = unplaced.contains(code);
    for e in bad
        .errors
        .iter()
        .filter(|e| unplaced.contains(&e.code) && e.attributed)
    {
        out.push(format!(
            "{code}: {} lists `{}` in `unplaced.txt`, but it is attributed to a source file (line {}): \
             remove the entry, and the example's `✗` line is checked as usual",
            bad.name, e.code, e.line
        ));
    }
    if waived {
        // Nothing more to check: the error has no line.
    } else if let Some(e) = own.iter().find(|e| e.text.is_none()) {
        // Nothing to read a line from: say so, rather than blame the marks.
        out.push(format!(
            "{code}: {} reports `{}` with no source file to read its line from (no path, or \
             one the build did not snapshot), so the gate cannot tell where it is",
            bad.name, e.code
        ));
    } else if !own.is_empty() && !own.iter().copied().any(marked) {
        let at: Vec<(&str, usize)> = own.iter().map(|e| (&*e.code, e.line)).collect();
        out.push(format!(
            "{code}: {} reports `{code}` at {at:?}, on no line the example marks `✗`",
            bad.name
        ));
    }
    out
}

/// The failures of the example's lines: each one is in the program its mark
/// names, in the file its label names if it has one, and none has nothing
/// before its `…` to compare.
fn line_failures(
    code: &str,
    lines: &[(&str, Option<bool>)],
    labels: &[Option<&str>],
    bad: &Side,
    good: &Side,
) -> Vec<String> {
    let mut out = Vec::new();
    for ((line, mark), label) in lines.iter().zip(labels) {
        if line
            .split_once('…')
            .is_some_and(|(before, _)| before.trim().is_empty())
        {
            out.push(format!(
                "{code}: the example's line `{line}` has nothing before its `…` to compare"
            ));
            continue;
        }
        let in_side = |side: &Side| side_has_in(side, *label, line);
        let (found, place) = match mark {
            Some(true) => (in_side(bad), bad.name.clone()),
            Some(false) => (in_side(good), good.name.clone()),
            None => (
                in_side(bad) || in_side(good),
                format!("{} or {}", bad.name, good.name),
            ),
        };
        if !found {
            let at = label.map_or(String::new(), |l| format!(" `{}` of", labelled_path(l)));
            out.push(format!(
                "{code}: the example's line `{line}` is not in{at} {place}"
            ));
        }
    }
    out
}

/// The width of a line's indentation, in columns.
fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// Whether `line` is the `✓` form of the `✗` block opener `opener`: the two
/// stand side by side at one indentation and both open a block, so the second
/// replaces the first instead of sitting inside it.
fn replaces_opener(opener: &str, line: &str) -> bool {
    indent_of(opener) == indent_of(line)
        && mark_of(opener) == Some(true)
        && mark_of(line) == Some(false)
        && code_of(line).ends_with('{')
}

/// The layout failures of an example as `bynk explain` prints it (see the
/// module doc): within a run of non-blank lines, a line inside a `{ … }` block
/// that is not indented past the line that opens the block, or a closing `}`
/// that is not back at that line's column.
///
/// Like [`code_of`], this reads text, not tokens: a block opens on a line whose
/// code ends in `{` and closes on one whose code starts with `}`.
fn layout_failures(example: &str) -> Vec<String> {
    let mut out = Vec::new();
    // The lines that open the blocks still open in the current run.
    let mut open: Vec<&str> = Vec::new();
    for line in example.lines() {
        if line.trim().is_empty() {
            open.clear();
            continue;
        }
        let (indent, code) = (indent_of(line), code_of(line));
        let opener = open.last().copied();
        if code.starts_with('}') {
            open.pop();
            if let Some(opener) = opener.filter(|o| indent_of(o) != indent) {
                out.push(format!(
                    "the example's line `{}` closes the block `{}` opens, but is not at its \
                     indentation",
                    line.trim(),
                    code_of(opener)
                ));
            }
        } else if let Some(opener) = opener.filter(|o| indent_of(o) >= indent) {
            if replaces_opener(opener, line) {
                open.pop();
            } else {
                out.push(format!(
                    "the example's line `{}` is inside the block `{}` opens, but is not \
                     indented past it: write the indentation as `\\x20`, since a `\\` line \
                     continuation swallows the spaces after it",
                    line.trim(),
                    code_of(opener)
                ));
            }
        }
        if code.ends_with('{') {
            open.push(line);
        }
    }
    out
}

/// Every failure of one explained code's fixture.
fn fixture_failures(code: &str, example: &str) -> Vec<String> {
    // The layout needs no fixture, so it is reported even when one fails to load.
    let mut out: Vec<String> = layout_failures(example)
        .iter()
        .map(|why| format!("{code}: {why}"))
        .collect();
    let dir = fixtures_root().join(code);
    let lone = dir.join("lone.txt").is_file();
    let forms = if lone {
        lone_form(&dir).map(|good| (false, good))
    } else {
        fixture_form(&dir).map(|project| (project, project))
    };
    let (bad_project, good_project) = match forms {
        Ok(forms) => forms,
        Err(why) => {
            out.push(format!("{code}: {} {why}", dir.display()));
            return out;
        }
    };
    // The lone form's bad side is one file: there is no project to label a file of.
    let project = bad_project && good_project;
    let load = |which| {
        let (project, alone) = if which == "bad" {
            (bad_project, lone)
        } else {
            (good_project, false)
        };
        load_side(&dir, project, which, code, alone)
    };
    let (bad, good) = match (load("bad"), load("good")) {
        (Ok(bad), Ok(good)) => (bad, good),
        (Err(why), _) | (_, Err(why)) => {
            out.push(format!("{code}: {why}"));
            return out;
        }
    };
    let also = match also_codes(&dir, code) {
        Ok(also) => also,
        Err(why) => {
            out.push(format!("{code}: {} {why}", dir.display()));
            return out;
        }
    };
    let unplaced = match unplaced_codes(&dir, code, &also) {
        Ok(unplaced) => unplaced,
        Err(why) => {
            out.push(format!("{code}: {} {why}", dir.display()));
            return out;
        }
    };
    let lines = example_lines(example);
    out.extend(compile_failures(code, &also, &bad, &good));
    out.extend(mark_failures(code, &unplaced, &lines, &bad));
    out.extend(line_failures(
        code,
        &lines,
        &line_labels(example),
        &bad,
        &good,
    ));
    for why in label_failures(example, project, &bad, &good) {
        out.push(format!("{code}: {why}"));
    }
    out
}

#[test]
fn every_explanation_example_is_backed_by_a_compiled_pair() {
    let exempt: BTreeSet<&str> = NOT_BYNK_SOURCE
        .iter()
        .chain(WARNING_ONLY)
        .map(|(code, _)| *code)
        .collect();
    let failures: Vec<String> = EXPLANATIONS
        .iter()
        .filter(|e| !exempt.contains(e.code))
        .flat_map(|e| fixture_failures(e.code, e.example))
        .collect();
    assert!(
        failures.is_empty(),
        "`bynk explain` examples are out of step with their compiled pairs \
         (bynk-tests/tests/fixtures/explain/):\n  {}",
        failures.join("\n  ")
    );
}

/// The exemption list and the fixture directory name only explained codes, so
/// neither outlives the explanation it belongs to.
#[test]
fn explain_fixtures_and_exemptions_name_explained_codes() {
    let explained: BTreeSet<&str> = EXPLANATIONS.iter().map(|e| e.code).collect();
    for (code, reason) in NOT_BYNK_SOURCE.iter().chain(WARNING_ONLY) {
        assert!(
            explained.contains(code),
            "an exemption lists `{code}`, which has no explanation"
        );
        assert!(!reason.is_empty(), "`{code}` is exempt without a reason");
        assert!(
            !fixtures_root().join(code).exists(),
            "`{code}` is exempt and has a fixture pair: drop one"
        );
    }
    for entry in fs::read_dir(fixtures_root()).expect("the explain fixtures exist") {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            explained.contains(name.as_str()),
            "tests/fixtures/explain/{name} matches no explained code"
        );
    }
}

#[test]
fn marked_lines_are_compared_without_comment_or_indent() {
    assert_eq!(
        code_of("    count := count + 1   // ✗ reads"),
        "count := count + 1"
    );
    assert_eq!(
        code_of("let u = \"https://x\"  // ✓"),
        "let u = \"https://x\""
    );
    assert_eq!(
        example_lines("type T = Int\n\nf(1)  // ✗ no\nf(2)  // ✓ yes"),
        vec![
            ("type T = Int", None),
            ("f(1)", Some(true)),
            ("f(2)", Some(false))
        ]
    );
    assert!(has_line(
        "fn f(u: User) -> Text {\n  u.name\n}",
        "fn f(u: User) -> Text { … }"
    ));
    assert!(!has_line(
        "fn f(u: Usr) -> Text {",
        "fn f(u: User) -> Text { … }"
    ));
    assert!(has_line("  x.name  // why", "x.name"));
    assert!(!has_line("x.names", "x.name"));
    // Nothing before the `…`: no line to hold the program to.
    assert!(!has_line("fn f() {\n  1\n}", "…"));
    assert_eq!(lines_matching("a\n  b // c\nb", "b"), vec![2, 3]);
}

#[test]
fn a_block_body_is_indented_past_the_line_that_opens_it() {
    // Two spaces or four per level, nested blocks, and a blank line all pass.
    assert!(layout_failures("fn f() -> Int {\n  1\n}").is_empty());
    let nested = "service s {\n    on call() -> Int by Caller {   // ✗ why\n        1\n    }\n}";
    assert!(layout_failures(nested).is_empty());
    assert!(layout_failures("fn f() -> Int { … }\nf(1)  // ✗\nf(2)  // ✓").is_empty());
    // The regression (#3163): the body's indentation was written as source
    // whitespace after a `\` continuation, so it prints flush left.
    let flush = layout_failures("capability Clock {\nfn now() -> Int\n}");
    assert_eq!(flush.len(), 1, "{flush:?}");
    assert!(flush[0].contains("`fn now() -> Int`"), "{flush:?}");
    assert!(flush[0].contains("`capability Clock {`"), "{flush:?}");
    // Every line of the block is held, not only the first.
    assert_eq!(layout_failures("fn f() {\n    a\nb\n}").len(), 1);
    assert_eq!(layout_failures("a {\n  b {\n  c\n  }\n}").len(), 1);
    // A comment does not hide the `{`, and a comment-only line is held too.
    assert_eq!(layout_failures("fn f() {   // ✗ no\n1\n}").len(), 1);
    assert_eq!(layout_failures("fn f() {\n// why\n    1\n}").len(), 1);
    // The closer sits at the opener's column.
    assert_eq!(layout_failures("fn f() {\n    1\n    }").len(), 1);
    assert!(layout_failures("if a {\n  1\n} else {\n  2\n}").is_empty());
    assert_eq!(layout_failures("if a {\n  1\n} else {\n2\n}").len(), 1);
    // A blank line ends the run: an example may leave a block open.
    assert!(layout_failures("service s {\n    on call() {   // ✗\n\nf()").is_empty());
}

#[test]
fn the_layout_is_reported_when_the_fixture_fails_to_load() {
    let out = fixture_failures("bynk.no.such_code", "fn f() {\n1\n}");
    assert_eq!(out.len(), 2, "{out:?}");
    assert!(out[0].contains("not indented past it"), "{out:?}");
    assert!(out[1].contains("has no fixture"), "{out:?}");
}

#[test]
fn a_marked_opener_may_stand_beside_its_replacement() {
    // The `✗` header and the `✓` one, at one indentation: not a nesting.
    let pair = "service s {\n    on a(t: T) {   // ✗ no\n    on a(t: U) {   // ✓ yes";
    assert!(layout_failures(pair).is_empty());
    // What follows the pair is inside the `✓` block.
    assert_eq!(layout_failures(&format!("{pair}\n    f()")).len(), 1);
    assert!(layout_failures(&format!("{pair}\n        f()\n    }}\n}}")).is_empty());
    // Only that shape is let through: a flush-left body is not a replacement,
    // whatever it is marked, and nor is an unmarked or reversed pair.
    assert_eq!(layout_failures("fn f() {   // ✗\n1   // ✓").len(), 1);
    assert_eq!(layout_failures("on a() {\non b() {   // ✓").len(), 1);
    assert_eq!(layout_failures("on a() {   // ✓\non b() {   // ✗").len(), 1);
    assert_eq!(
        layout_failures("  on a() {   // ✗\non b() {   // ✓").len(),
        1
    );
}

/// A source line holding only `\` is a second continuation, swallowed with the
/// first: it prints no blank line, though it reads as one. That holds in any
/// string literal, so the whole of `diagnostics.rs` is scanned, not only
/// `EXPLANATIONS`. A separator is written `\n\` on its own line.
#[test]
fn no_diagnostics_string_separates_with_a_lone_continuation() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bynk-syntax/src/diagnostics.rs");
    let source = fs::read_to_string(&path).expect("the diagnostics source is readable");
    let lone: Vec<usize> = source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.trim() == "\\")
        .map(|(i, _)| i + 1)
        .collect();
    assert!(
        lone.is_empty(),
        "bynk-syntax/src/diagnostics.rs has a line holding only `\\` at {lone:?}: it prints \
         nothing, so write `\\n\\` for a blank line"
    );
}

fn side(name: &str, files: &[(&str, &str)], errors: &[(&str, usize, &str)]) -> Side {
    Side {
        name: name.to_string(),
        files: files
            .iter()
            .map(|(p, t)| (p.to_string(), t.to_string()))
            .collect(),
        errors: errors
            .iter()
            .map(|(code, line, text)| Reported {
                code: code.to_string(),
                line: *line,
                text: Some(text.to_string()),
                attributed: true,
            })
            .collect(),
    }
}

#[test]
fn a_file_label_is_a_comment_holding_only_a_path() {
    assert_eq!(file_label("// shop.bynk"), Some("shop.bynk"));
    assert_eq!(file_label("   // shop/till.bynk  "), Some("shop/till.bynk"));
    assert_eq!(file_label("// bynk.toml"), Some("bynk.toml"));
    // Prose, a marked line, and code are not labels.
    assert_eq!(file_label("// see shop.bynk"), None);
    assert_eq!(file_label("uses pricing  // shop.bynk"), None);
    assert_eq!(file_label("// ✗ shop.bynk"), None);
    assert_eq!(file_label("// a note"), None);
    // A label is not an example code line, so the line gate ignores it.
    assert!(
        example_lines("// shop.bynk\nuses pricing")
            .iter()
            .all(|(c, _)| *c == "uses pricing")
    );
}

#[test]
fn labels_must_name_a_file_of_the_project() {
    let bad = side("bad/", &[("src/shop.bynk", "")], &[]);
    let good = side("good/", &[("src/pricing.bynk", ""), ("bynk.toml", "")], &[]);
    let ok = "// shop.bynk\nx\n// pricing.bynk\ny\n// bynk.toml\nz";
    assert!(label_failures(ok, true, &bad, &good).is_empty());
    let missing = label_failures("// orders.bynk\nx", true, &bad, &good);
    assert_eq!(missing.len(), 1);
    assert!(missing[0].contains("`src/orders.bynk`"), "{missing:?}");
    // The label is the path under `src/`, so a bare file name misses a nested one.
    let nested = side("bad/", &[("src/shop/till.bynk", "")], &[]);
    assert!(label_failures("// till.bynk", true, &nested, &good).len() == 1);
    assert!(label_failures("// shop/till.bynk", true, &nested, &good).is_empty());
    // A single-file fixture has nothing to label.
    assert_eq!(
        label_failures("// bad.bynk\nx", false, &bad, &good).len(),
        1
    );
}

#[test]
fn the_error_line_is_read_in_the_file_it_is_reported_in() {
    let shop = "uses pricing\nfn cost() -> Int {\n  lineTotal(1)\n}";
    let pricing = "private fn lineTotal(i: Int) -> Int { i }\nfn other() -> Int { 1 }";
    let example = [("lineTotal(1)", Some(true)), ("x", Some(false))];
    let reported = |line, text| side("bad/", &[], &[("c", line, text)]);
    // Line 3 of `shop` is the marked line.
    assert!(mark_failures("c", &BTreeSet::new(), &example, &reported(3, shop)).is_empty());
    // The same line number in the other file is not: the marked text is not there.
    let wrong = mark_failures("c", &BTreeSet::new(), &example, &reported(3, pricing));
    assert_eq!(wrong.len(), 1);
    assert!(
        wrong[0].contains("on no line the example marks"),
        "{wrong:?}"
    );
    // Nor is another line of the right file.
    assert_eq!(
        mark_failures("c", &BTreeSet::new(), &example, &reported(1, shop)).len(),
        1
    );
}

#[test]
fn example_lines_are_found_in_any_file_of_a_project() {
    let bad = side(
        "bad/",
        &[
            ("src/a.bynk", "type A = Int"),
            ("src/b.bynk", "uses a  // c"),
        ],
        &[],
    );
    assert!(side_has(&bad, "uses a"));
    assert!(side_has(&bad, "type A = Int"));
    assert!(!side_has(&bad, "uses b"));
    let good = side("good/", &[("src/a.bynk", "uses b")], &[]);
    let lines = [
        ("uses a", Some(true)),
        ("uses b", Some(false)),
        ("type A = Int", None),
    ];
    let unlabelled = [None, None, None];
    assert!(line_failures("c", &lines, &unlabelled, &bad, &good).is_empty());
    // A `✓` line only in the bad project is not found.
    let swapped = [("uses a", Some(false))];
    assert_eq!(line_failures("c", &swapped, &[None], &bad, &good).len(), 1);
}

#[test]
fn a_fixture_is_one_form_or_the_other() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("explain-form-test");
    let _ = fs::remove_dir_all(&root);
    let make = |name: &str, entries: &[&str]| {
        let dir = root.join(name);
        for entry in entries {
            match entry.strip_suffix('/') {
                Some(d) => fs::create_dir_all(dir.join(d)).unwrap(),
                None => {
                    fs::create_dir_all(&dir).unwrap();
                    fs::write(dir.join(entry), "").unwrap();
                }
            }
        }
        fs::create_dir_all(&dir).unwrap();
        dir
    };
    let form = |name: &str, entries: &[&str]| fixture_form(&make(name, entries));
    assert_eq!(form("files", &["bad.bynk", "good.bynk"]), Ok(false));
    assert_eq!(form("dirs", &["bad/", "good/"]), Ok(true));
    let empty = form("empty", &[]).unwrap_err();
    assert!(empty.contains("has no fixture"), "{empty}");
    let half_file = form("half-file", &["bad.bynk"]).unwrap_err();
    assert!(half_file.contains("only one of `bad.bynk`"), "{half_file}");
    let half_dir = form("half-dir", &["good/"]).unwrap_err();
    assert!(half_dir.contains("only one of `bad/`"), "{half_dir}");
    for (name, entries) in [
        ("mixed-a", &["bad.bynk", "good/"][..]),
        ("mixed-b", &["bad/", "good.bynk"][..]),
        ("both", &["bad.bynk", "good.bynk", "bad/", "good/"][..]),
    ] {
        let why = form(name, entries).unwrap_err();
        assert!(why.contains("mixes the file form"), "{name}: {why}");
    }
    let _ = fs::remove_dir_all(&root);
}

/// The failures of one example against a bad and a good project.
fn placed(example: &str, bad: &Side, good: &Side) -> Vec<String> {
    let (lines, labels) = (example_lines(example), line_labels(example));
    line_failures("c", &lines, &labels, bad, good)
}

#[test]
fn a_labelled_line_must_be_in_the_file_its_label_names() {
    let bad = side(
        "bad/",
        &[("src/a.bynk", "type A = Int"), ("src/b.bynk", "uses a")],
        &[],
    );
    let good = side(
        "good/",
        &[("src/a.bynk", "uses a"), ("src/b.bynk", "type B = Int")],
        &[],
    );
    let ok = "type A = Int\n// b.bynk\nuses a  // ✗\n// a.bynk\nuses a  // ✓";
    assert_eq!(line_labels(ok), vec![None, Some("b.bynk"), Some("a.bynk")]);
    assert!(placed(ok, &bad, &good).is_empty());
    // `type A = Int` is in the bad project, but in `a.bynk`, not the labelled `b.bynk`.
    let wrong_file = placed("// b.bynk\ntype A = Int  // ✗", &bad, &good);
    assert_eq!(wrong_file.len(), 1, "{wrong_file:?}");
    assert!(
        wrong_file[0].contains("`src/b.bynk` of bad/"),
        "{wrong_file:?}"
    );
    // `uses a` is in `b.bynk` of the bad project, not of the good one.
    let wrong_side = placed("// b.bynk\nuses a  // ✓", &bad, &good);
    assert_eq!(wrong_side.len(), 1, "{wrong_side:?}");
    // Unmarked: either project's labelled file will do.
    assert!(placed("// b.bynk\ntype B = Int", &bad, &good).is_empty());
    assert_eq!(placed("// b.bynk\ntype A = Int", &bad, &good).len(), 1);
    // A label on a file neither project has finds no line at all.
    assert_eq!(placed("// c.bynk\nuses a", &bad, &good).len(), 1);
}

#[test]
fn an_error_with_no_source_file_is_reported_as_such() {
    let mut bad = side("bad/", &[], &[("c", 1, "x")]);
    bad.errors[0].text = None;
    let lines = [("x", Some(true)), ("y", Some(false))];
    let out = mark_failures("c", &BTreeSet::new(), &lines, &bad);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("no source file to read"), "{out:?}");
    assert!(!out[0].contains("marks `✗`"), "{out:?}");
}

#[test]
fn a_side_is_compiled_as_its_own_files_say() {
    use bynk_driver::project::{BuildTarget, SchemaLock};
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("explain-side-settings");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    // Neither file: the bundle target, no recorded schema history.
    let (target, schema) = side_settings(&root);
    assert!(matches!(target, BuildTarget::Bundle));
    assert!(schema.is_none());
    // `target.txt` and a `bynk.schema.lock` change both.
    fs::write(root.join("target.txt"), "workers\n").unwrap();
    fs::write(root.join("bynk.schema.lock"), "").unwrap();
    let (target, schema) = side_settings(&root);
    assert!(matches!(target, BuildTarget::Workers));
    assert!(matches!(schema, Some(SchemaLock::On { .. })));
    let _ = fs::remove_dir_all(&root);
}

/// #3853: the lone form builds `bad.bynk` as one file whatever its header, so a `context` is
/// refused as `bynk compile file.bynk` refuses it, where the plain file form would compile it
/// as a one-file project; and the marker is refused on the shapes it does not fit.
#[test]
fn the_lone_form_builds_the_bad_file_on_its_own() {
    let source = "context shop\n\nfn double(n: Int) -> Int {\n  n * 2\n}\n";
    let codes =
        |errors: Vec<Reported>| -> Vec<String> { errors.into_iter().map(|e| e.code).collect() };
    assert!(errors_of(source, "lone-test-project", false).is_empty());
    assert_eq!(
        codes(errors_of(source, "lone-test-alone", true)),
        vec!["bynk.parse.unexpected_context".to_string()]
    );

    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("explain-lone-test");
    let _ = fs::remove_dir_all(&root);
    let make = |name: &str, entries: &[&str]| {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        for entry in entries {
            match entry.strip_suffix('/') {
                Some(d) => fs::create_dir_all(dir.join(d)).unwrap(),
                None => fs::write(dir.join(entry), "").unwrap(),
            }
        }
        dir
    };
    assert_eq!(
        lone_form(&make("file", &["bad.bynk", "good.bynk"])),
        Ok(false)
    );
    assert_eq!(lone_form(&make("tree", &["bad.bynk", "good/"])), Ok(true));
    for (name, entries) in [
        ("bad-tree", &["bad/", "good.bynk"][..]),
        ("both-bad", &["bad.bynk", "bad/", "good.bynk"][..]),
        ("no-bad", &["good.bynk"][..]),
    ] {
        let why = lone_form(&make(name, entries)).unwrap_err();
        assert!(
            why.contains("needs `bad.bynk` and no `bad/`"),
            "{name}: {why}"
        );
    }
    for (name, entries) in [
        ("no-good", &["bad.bynk"][..]),
        ("both-good", &["bad.bynk", "good.bynk", "good/"][..]),
    ] {
        let why = lone_form(&make(name, entries)).unwrap_err();
        assert!(why.contains("`good.bynk` or `good/`"), "{name}: {why}");
    }
    let _ = fs::remove_dir_all(&root);
}

/// #3853: an `also.txt` names the codes the bad program reports beside the example's own. The
/// set reported must be exactly the code and those, a listed companion that is not reported or a
/// reported code that is not listed fails, and the example's code must still be on a `✗` line.
#[test]
fn companion_codes_are_declared_and_exact() {
    let codes =
        |names: &[&str]| -> BTreeSet<String> { names.iter().map(|n| n.to_string()).collect() };
    let bad = side(
        "bad.bynk",
        &[("bad.bynk", "x\ny\n")],
        &[("bynk.a.one", 1, "x"), ("bynk.a.two", 2, "y")],
    );
    let good = side("good.bynk", &[("good.bynk", "x\n")], &[]);
    // Alone, a second code is an error; declared, it is allowed.
    assert!(!compile_failures("bynk.a.one", &codes(&[]), &bad, &good).is_empty());
    assert!(compile_failures("bynk.a.one", &codes(&["bynk.a.two"]), &bad, &good).is_empty());
    // A listed companion the program does not report fails, and so does one it reports unlisted.
    let stale = compile_failures(
        "bynk.a.one",
        &codes(&["bynk.a.two", "bynk.a.three"]),
        &bad,
        &good,
    );
    assert!(
        stale.iter().any(|f| f.contains("bynk.a.three")),
        "{stale:?}"
    );
    let new = compile_failures("bynk.a.three", &codes(&["bynk.a.two"]), &bad, &good);
    assert!(!new.is_empty(), "{new:?}");
    // The example's own code must be reported even if the companions are.
    let only = side(
        "bad.bynk",
        &[("bad.bynk", "y\n")],
        &[("bynk.a.two", 1, "y")],
    );
    assert!(!compile_failures("bynk.a.one", &codes(&["bynk.a.two"]), &only, &good).is_empty());

    // The ✗ mark is about the example's own code, not a companion's.
    let lines = [("x", Some(true)), ("x", Some(false))];
    assert!(mark_failures("bynk.a.one", &codes(&[]), &lines, &bad).is_empty());
    let elsewhere = side(
        "bad.bynk",
        &[("bad.bynk", "x\ny\n")],
        &[("bynk.a.one", 2, "y"), ("bynk.a.two", 1, "x")],
    );
    let marked = mark_failures("bynk.a.one", &codes(&[]), &lines, &elsewhere);
    assert!(
        marked
            .iter()
            .any(|f| f.contains("on no line the example marks")),
        "{marked:?}"
    );

    // The file: comments and blanks skipped, a real code each, not the example's own, no repeats.
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("explain-also-test");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    assert_eq!(also_codes(&root, "bynk.index.unknown_key"), Ok(codes(&[])));
    let write = |text: &str| fs::write(root.join("also.txt"), text).unwrap();
    write("# why\n\nbynk.index.unused\n");
    assert_eq!(
        also_codes(&root, "bynk.index.unknown_key"),
        Ok(codes(&["bynk.index.unused"]))
    );
    write("bynk.index.unknown_key\n");
    assert!(
        also_codes(&root, "bynk.index.unknown_key")
            .unwrap_err()
            .contains("own code")
    );
    write("bynk.no.such_code\n");
    assert!(
        also_codes(&root, "bynk.index.unknown_key")
            .unwrap_err()
            .contains("not a diagnostic code")
    );
    write("bynk.index.unused\nbynk.index.unused\n");
    assert!(
        also_codes(&root, "bynk.index.unknown_key")
            .unwrap_err()
            .contains("twice")
    );
    let _ = fs::remove_dir_all(&root);
}

/// #3853: an `unplaced.txt` waives the check that the example's code is on a `✗` line, for a code
/// that really has no source file; a listed code that is attributed to a file fails, and so does
/// an unlisted one with no file.
#[test]
fn an_unplaced_code_is_waived_only_while_it_has_no_file() {
    let codes =
        |names: &[&str]| -> BTreeSet<String> { names.iter().map(|n| n.to_string()).collect() };
    let lines = [("x", Some(true)), ("x", Some(false))];
    let no_file = |code: &str| Reported {
        code: code.to_string(),
        line: 0,
        text: None,
        attributed: false,
    };
    let unplaced = Side {
        name: "bad/".into(),
        files: vec![("src/a.bynk".into(), "x\n".into())],
        errors: vec![no_file("bynk.a.one")],
    };
    // Without the entry, an error with no file is the failure it always was.
    let refused = mark_failures("bynk.a.one", &codes(&[]), &lines, &unplaced);
    assert!(
        refused.iter().any(|f| f.contains("no source file")),
        "{refused:?}"
    );
    // With it, there is nothing to check.
    assert!(mark_failures("bynk.a.one", &codes(&["bynk.a.one"]), &lines, &unplaced).is_empty());
    // The waiver does not excuse a missing mark.
    let unmarked = [("x", Some(true))];
    assert!(!mark_failures("bynk.a.one", &codes(&["bynk.a.one"]), &unmarked, &unplaced).is_empty());
    // So is one attributed to a file the build did not snapshot (the schema lock, say): it has
    // no text but is placed, which is the change the entry is there to flag.
    let unsnapshotted = Side {
        name: "bad/".into(),
        files: vec![("src/a.bynk".into(), "x\n".into())],
        errors: vec![Reported {
            code: "bynk.a.one".into(),
            line: 0,
            text: None,
            attributed: true,
        }],
    };
    let moved = mark_failures(
        "bynk.a.one",
        &codes(&["bynk.a.one"]),
        &lines,
        &unsnapshotted,
    );
    assert!(
        moved
            .iter()
            .any(|f| f.contains("attributed to a source file")),
        "{moved:?}"
    );
    // A listed companion is held to the same: it must have no file, or the entry is refused.
    let companion = Side {
        name: "bad/".into(),
        files: vec![("src/a.bynk".into(), "x\n".into())],
        errors: vec![
            Reported {
                code: "bynk.a.one".into(),
                line: 1,
                text: Some("x\n".into()),
                attributed: true,
            },
            no_file("bynk.a.two"),
        ],
    };
    assert!(mark_failures("bynk.a.one", &codes(&["bynk.a.two"]), &lines, &companion).is_empty());
    let placed_companion = side(
        "bad/",
        &[("src/a.bynk", "x\n")],
        &[("bynk.a.one", 1, "x"), ("bynk.a.two", 1, "x")],
    );
    let refused = mark_failures(
        "bynk.a.one",
        &codes(&["bynk.a.two"]),
        &lines,
        &placed_companion,
    );
    assert!(
        refused
            .iter()
            .any(|f| f.contains("bynk.a.two") && f.contains("remove the entry")),
        "{refused:?}"
    );
    // A listed code that is attributed to a file is refused, so the entry cannot hide that.
    let placed = side("bad/", &[("src/a.bynk", "x\n")], &[("bynk.a.one", 1, "x")]);
    let stale = mark_failures("bynk.a.one", &codes(&["bynk.a.one"]), &lines, &placed);
    assert!(
        stale.iter().any(|f| f.contains("remove the entry")),
        "{stale:?}"
    );

    // The file: the example's code or a companion, once each.
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("explain-unplaced-test");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let also = codes(&["bynk.index.unused"]);
    assert_eq!(
        unplaced_codes(&root, "bynk.index.unknown_key", &also),
        Ok(codes(&[]))
    );
    let write = |text: &str| fs::write(root.join("unplaced.txt"), text).unwrap();
    write("# why\nbynk.index.unknown_key\nbynk.index.unused\n");
    assert_eq!(
        unplaced_codes(&root, "bynk.index.unknown_key", &also),
        Ok(codes(&["bynk.index.unknown_key", "bynk.index.unused"]))
    );
    write("bynk.lex.multiline_open\n");
    assert!(
        unplaced_codes(&root, "bynk.index.unknown_key", &also)
            .unwrap_err()
            .contains("neither the example's code")
    );
    write("bynk.index.unknown_key\nbynk.index.unknown_key\n");
    assert!(
        unplaced_codes(&root, "bynk.index.unknown_key", &also)
            .unwrap_err()
            .contains("twice")
    );
    // A file that exists but cannot be read is named, not taken for a missing one.
    fs::write(root.join("unplaced.txt"), [0xff, 0xfe, 0xfd]).unwrap();
    assert!(
        unplaced_codes(&root, "bynk.index.unknown_key", &also)
            .unwrap_err()
            .contains("cannot be read")
    );
    let _ = fs::remove_dir_all(&root);
}
