//! Every `bynk-tests` integration test, in ONE test binary, grouped by tier.
//!
//! Each file in these directories used to be its own test crate, so `cargo`
//! built and linked ~130 binaries, each carrying the whole compiler. Linking
//! them dominated the Windows CI leg's build phase. This root includes each as
//! a module, and `autotests = false` in `Cargo.toml` stops cargo from also
//! building them one by one.
//!
//! # Tiers (C4b, #2940)
//!
//! A file lives in exactly one tier directory, and is included under the
//! matching module here, so the tier is the first segment of a test's name and
//! `.config/nextest.toml` selects it by prefix:
//!
//! - **`integration/`**: in-process pipeline tests and the fixture corpus. No
//!   external process.
//! - **`system/`**: anything that starts the `bynk` binary, `tsc`, `node`,
//!   `workerd` or `wrangler`.
//!
//! (The *unit* tier is the other crates' own tests and `xtask`'s file checks:
//! see the `ci-unit` filterset.) Put a new file in the tier its test needs; the
//! tier probe (`cargo xtask tier-probe`) fails if a test falls in none or in
//! two. A file that mixes both kinds goes in `system/` whole: do not split it
//! in a rename.
//!
//! A test's name is `<tier>::<file stem>::<test>`: `tsc_verify.rs`'s
//! `emitted_typescript_passes_tsc_strict` is
//! `system::tsc_verify::emitted_typescript_passes_tsc_strict`. Run one file's
//! tests with `cargo nextest run -p bynk-tests --test it -E 'test(/^system::tsc_verify::/)'`,
//! or `cargo test -p bynk-tests --test it tsc_verify::` (cargo matches a
//! substring, so the tier prefix is optional there).
//!
//! Adding a test file: add it to its tier's directory and its `mod` line below,
//! in order. `it_lists_every_file` fails if a file is missing from the list.

// Each file keeps declaring the helper modules it uses (`mod require;`,
// `mod wrangler;`, ...) with a `#[path]` to the shared directory, so a helper is
// compiled once per file that uses it, exactly as it was when each file was its
// own crate. Sharing one copy would mean editing every file's `mod`/`use`
// lines; the duplication is harmless.
#![allow(clippy::duplicate_mod)]

mod integration {
    #[path = "agent_state_corpus.rs"]
    mod agent_state_corpus;
    #[path = "agents_nodes.rs"]
    mod agents_nodes;
    #[path = "binding_model_corpus.rs"]
    mod binding_model_corpus;
    #[path = "by_on_agent.rs"]
    mod by_on_agent;
    #[path = "call_hierarchy_index.rs"]
    mod call_hierarchy_index;
    #[path = "call_record_alias_secret.rs"]
    mod call_record_alias_secret;
    #[path = "capability_binding_fix.rs"]
    mod capability_binding_fix;
    #[path = "capability_paths.rs"]
    mod capability_paths;
    #[path = "carrier_source_map.rs"]
    mod carrier_source_map;
    #[path = "check_format_short.rs"]
    mod check_format_short;
    #[path = "codec_statics_nodes.rs"]
    mod codec_statics_nodes;
    #[path = "comment_syntax_fixes.rs"]
    mod comment_syntax_fixes;
    #[path = "consumes_per_file.rs"]
    mod consumes_per_file;
    #[path = "contract_hash.rs"]
    mod contract_hash;
    #[path = "contracts_lock.rs"]
    mod contracts_lock;
    #[path = "cors_origin_shapes.rs"]
    mod cors_origin_shapes;
    #[path = "cross_context_nodes.rs"]
    mod cross_context_nodes;
    #[path = "debug_metadata.rs"]
    mod debug_metadata;
    #[path = "declaration_pipeline.rs"]
    mod declaration_pipeline;
    #[path = "diagnose_project.rs"]
    mod diagnose_project;
    #[path = "diagnostic_hints.rs"]
    mod diagnostic_hints;
    #[path = "doc_diagnostics.rs"]
    mod doc_diagnostics;
    #[path = "doc_examples.rs"]
    mod doc_examples;
    #[path = "duration.rs"]
    mod duration;
    #[path = "e2e.rs"]
    mod e2e;
    #[path = "emit_pipeline_helpers.rs"]
    mod emit_pipeline_helpers;
    #[path = "emit_readme_example.rs"]
    mod emit_readme_example;
    #[path = "eq_bound_migration.rs"]
    mod eq_bound_migration;
    #[path = "events_schema_registry_behaviour.rs"]
    mod events_schema_registry_behaviour;
    #[path = "explain_coverage.rs"]
    mod explain_coverage;
    #[path = "explain_examples.rs"]
    mod explain_examples;
    #[path = "expr_types_capture.rs"]
    mod expr_types_capture;
    #[path = "expression_depth_limit.rs"]
    mod expression_depth_limit;
    #[path = "field_op_index.rs"]
    mod field_op_index;
    #[path = "firstparty_sources.rs"]
    mod firstparty_sources;
    #[path = "fix_gate.rs"]
    mod fix_gate;
    #[path = "fix_warning_gate.rs"]
    mod fix_warning_gate;
    #[path = "fixture_fmt_gate.rs"]
    mod fixture_fmt_gate;
    #[path = "fuzz_smoke.rs"]
    mod fuzz_smoke;
    #[path = "host_globals_qualified.rs"]
    mod host_globals_qualified;
    #[path = "ident_audit.rs"]
    mod ident_audit;
    #[path = "identity_verify_guard.rs"]
    mod identity_verify_guard;
    #[path = "implementation_index.rs"]
    mod implementation_index;
    #[path = "import_closure.rs"]
    mod import_closure;
    #[path = "import_shadow.rs"]
    mod import_shadow;
    #[path = "inlay_hints.rs"]
    mod inlay_hints;
    #[path = "inspect_agents.rs"]
    mod inspect_agents;
    #[path = "interpolation.rs"]
    mod interpolation;
    #[path = "issue_csrf_reach.rs"]
    mod issue_csrf_reach;
    #[path = "kernel_container_nodes.rs"]
    mod kernel_container_nodes;
    #[path = "kernel_nodes.rs"]
    mod kernel_nodes;
    #[path = "kernel_registry.rs"]
    mod kernel_registry;
    #[path = "kernel_scalar_nodes.rs"]
    mod kernel_scalar_nodes;
    #[path = "key_bound_fixes.rs"]
    mod key_bound_fixes;
    #[path = "lenient_option_decode.rs"]
    mod lenient_option_decode;
    #[path = "locals_capture.rs"]
    mod locals_capture;
    #[path = "method_index.rs"]
    mod method_index;
    #[path = "mixed_system_suite_note.rs"]
    mod mixed_system_suite_note;
    #[path = "multi_file_commons_barrel.rs"]
    mod multi_file_commons_barrel;
    #[path = "observe_generic_note.rs"]
    mod observe_generic_note;
    #[path = "observe_param_hint.rs"]
    mod observe_param_hint;
    #[path = "ord_bound_fixes.rs"]
    mod ord_bound_fixes;
    #[path = "par_pool_lowering.rs"]
    mod par_pool_lowering;
    #[path = "platform_nodes.rs"]
    mod platform_nodes;
    #[path = "platform_pipeline.rs"]
    mod platform_pipeline;
    #[path = "provider_agent_cross_context_target.rs"]
    mod provider_agent_cross_context_target;
    #[path = "public_surface.rs"]
    mod public_surface;
    #[path = "query_kernel_registry.rs"]
    mod query_kernel_registry;
    #[path = "query_pipeline.rs"]
    mod query_pipeline;
    #[path = "queue_batch_group.rs"]
    mod queue_batch_group;
    #[path = "recipes.rs"]
    mod recipes;
    #[path = "record_default_nodes.rs"]
    mod record_default_nodes;
    #[path = "recursive_codec_depth_agreement.rs"]
    mod recursive_codec_depth_agreement;
    #[path = "reference_index.rs"]
    mod reference_index;
    #[path = "refinement_index.rs"]
    mod refinement_index;
    #[path = "removed_send_arrow.rs"]
    mod removed_send_arrow;
    #[path = "requirements_ledger.rs"]
    mod requirements_ledger;
    #[path = "reserved_builtin_type_name.rs"]
    mod reserved_builtin_type_name;
    #[path = "reserved_route_syntax.rs"]
    mod reserved_route_syntax;
    #[path = "runtime_import_pipeline.rs"]
    mod runtime_import_pipeline;
    #[path = "secret_of_let.rs"]
    mod secret_of_let;
    #[path = "security_refusals.rs"]
    mod security_refusals;
    #[path = "seed_structural_no_lock.rs"]
    mod seed_structural_no_lock;
    #[path = "seed_typed_lock.rs"]
    mod seed_typed_lock;
    #[path = "semantic_tokens_index.rs"]
    mod semantic_tokens_index;
    #[path = "snippets.rs"]
    mod snippets;
    #[path = "source_map.rs"]
    mod source_map;
    #[path = "source_map_bodies.rs"]
    mod source_map_bodies;
    #[path = "stability_page.rs"]
    mod stability_page;
    #[path = "stdlib_pages.rs"]
    mod stdlib_pages;
    #[path = "storage_layout_marker.rs"]
    mod storage_layout_marker;
    #[path = "store_checker.rs"]
    mod store_checker;
    #[path = "store_nodes.rs"]
    mod store_nodes;
    #[path = "store_op_registry.rs"]
    mod store_op_registry;
    #[path = "struct_ty_round_trip.rs"]
    mod struct_ty_round_trip;
    #[path = "suggestions.rs"]
    mod suggestions;
    #[path = "suite_diagnostics_attributed.rs"]
    mod suite_diagnostics_attributed;
    #[path = "suite_lowering_pipeline.rs"]
    mod suite_lowering_pipeline;
    #[path = "test_calls_nodes.rs"]
    mod test_calls_nodes;
    #[path = "test_domain_nodes.rs"]
    mod test_domain_nodes;
    #[path = "tier_refused_follow_on.rs"]
    mod tier_refused_follow_on;
    #[path = "trace_requests.rs"]
    mod trace_requests;
    #[path = "types_reference_methods.rs"]
    mod types_reference_methods;
    #[path = "unit_context_facts.rs"]
    mod unit_context_facts;
    #[path = "wire_shape_drift.rs"]
    mod wire_shape_drift;
    #[path = "workers_compose.rs"]
    mod workers_compose;
    #[path = "workers_entry_pipeline.rs"]
    mod workers_entry_pipeline;
    #[path = "write_output_reconciliation_behaviour.rs"]
    mod write_output_reconciliation_behaviour;
    #[path = "ws_open_key_target.rs"]
    mod ws_open_key_target;
    #[path = "ws_open_split_target.rs"]
    mod ws_open_split_target;

    /// Every `*.rs` file in a tier directory is listed below that tier, once.
    /// With `autotests = false` cargo no longer discovers test files, so a file
    /// added without its `mod` line would compile into nothing and its tests
    /// would silently never run. A `.rs` file left directly in `tests/`, outside
    /// every tier, is the same mistake and fails too.
    ///
    /// A file counts as listed only by a live `#[path = "x.rs"]` line (not one
    /// commented out) followed directly by `mod x;`, inside its tier's `mod`.
    #[test]
    fn it_lists_every_file() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        let root = std::fs::read_to_string(dir.join("it.rs")).expect("read it.rs");
        let lines: Vec<&str> = root.lines().map(str::trim).collect();

        // The tier each listing sits under: the nearest preceding `mod <tier> {`.
        let mut tier = "";
        let mut listed: Vec<(String, String)> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            if let Some(name) = line.strip_prefix("mod ").and_then(|r| r.strip_suffix(" {")) {
                tier = name;
            }
            let Some(file) = line
                .strip_prefix("#[path = \"")
                .and_then(|r| r.strip_suffix("\"]"))
            else {
                continue;
            };
            let Some(stem) = file.strip_suffix(".rs") else {
                continue;
            };
            if lines.get(i + 1) == Some(&format!("mod {stem};").as_str()) {
                listed.push((tier.to_string(), file.to_string()));
            }
        }
        assert!(
            !listed.is_empty(),
            "no `#[path]`/`mod` listings parsed from tests/it.rs: the parse is broken, not the tree"
        );

        let mut problems: Vec<String> = Vec::new();
        for tier in ["integration", "system"] {
            let mut on_disk: Vec<String> = std::fs::read_dir(dir.join(tier))
                .unwrap_or_else(|e| panic!("read tests/{tier}/: {e}"))
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".rs"))
                .collect();
            on_disk.sort();
            assert!(!on_disk.is_empty(), "tests/{tier}/ holds no test files");
            for file in &on_disk {
                let n = listed
                    .iter()
                    .filter(|(t, f)| t == tier && f == file)
                    .count();
                if n != 1 {
                    problems.push(format!(
                        "{tier}/{file}: listed {n} times under `mod {tier}`"
                    ));
                }
            }
            for (t, f) in &listed {
                if t == tier && !on_disk.contains(f) {
                    problems.push(format!("{tier}/{f}: listed but not on disk"));
                }
            }
        }
        let known = ["integration", "system"];
        for (t, f) in &listed {
            if !known.contains(&t.as_str()) {
                problems.push(format!("{f}: listed under `mod {t}`, which is not a tier"));
            }
        }
        for entry in std::fs::read_dir(&dir).expect("read tests/").flatten() {
            let n = entry.file_name().to_string_lossy().into_owned();
            if n.ends_with(".rs") && n != "it.rs" {
                problems.push(format!("{n}: a test file outside every tier directory"));
            }
        }
        problems.sort();
        assert!(
            problems.is_empty(),
            "tests/ files not placed and listed in exactly one tier, so their tests \
             would run twice or never:\n  {}",
            problems.join("\n  ")
        );
    }
}

mod system {
    #[path = "accepted_contracts_behaviour.rs"]
    mod accepted_contracts_behaviour;
    #[path = "adapter_flattened_capability_stub_behaviour.rs"]
    mod adapter_flattened_capability_stub_behaviour;
    #[path = "adapter_observation_behaviour.rs"]
    mod adapter_observation_behaviour;
    #[path = "admission_predicate_auth.rs"]
    mod admission_predicate_auth;
    #[path = "agent_move_forward_workerd.rs"]
    mod agent_move_forward_workerd;
    #[path = "agent_outbox_behaviour.rs"]
    mod agent_outbox_behaviour;
    #[path = "agent_state_schema_lock.rs"]
    mod agent_state_schema_lock;
    #[path = "agent_timers_build.rs"]
    mod agent_timers_build;
    #[path = "agent_timers_workerd.rs"]
    mod agent_timers_workerd;
    #[path = "alias_service_workerd.rs"]
    mod alias_service_workerd;
    #[path = "analyse_mode_corpus.rs"]
    mod analyse_mode_corpus;
    #[path = "analytics_mapping_lock.rs"]
    mod analytics_mapping_lock;
    #[path = "any_route_actors.rs"]
    mod any_route_actors;
    #[path = "api_key_seam.rs"]
    mod api_key_seam;
    #[path = "asset_check_behaviour.rs"]
    mod asset_check_behaviour;
    #[path = "authorization_matches_behaviour.rs"]
    mod authorization_matches_behaviour;
    #[path = "bearer_auth.rs"]
    mod bearer_auth;
    #[path = "bearer_claims_seam.rs"]
    mod bearer_claims_seam;
    #[path = "behaviour_fixtures.rs"]
    mod behaviour_fixtures;
    #[path = "binding_behaviour.rs"]
    mod binding_behaviour;
    #[path = "binding_scaffold.rs"]
    mod binding_scaffold;
    #[path = "binding_workerd.rs"]
    mod binding_workerd;
    #[path = "body_cap_hint.rs"]
    mod body_cap_hint;
    #[path = "callee_faulted_workerd.rs"]
    mod callee_faulted_workerd;
    #[path = "case_filter.rs"]
    mod case_filter;
    #[path = "case_logs.rs"]
    mod case_logs;
    #[path = "check_paths_behaviour.rs"]
    mod check_paths_behaviour;
    #[path = "check_reports_past_structural_error_behaviour.rs"]
    mod check_reports_past_structural_error_behaviour;
    #[path = "check_warning_reporting_behaviour.rs"]
    mod check_warning_reporting_behaviour;
    #[path = "claim_catalogue_retired.rs"]
    mod claim_catalogue_retired;
    #[path = "cli_rooting.rs"]
    mod cli_rooting;
    #[path = "collection_refinements_behaviour.rs"]
    mod collection_refinements_behaviour;
    #[path = "collection_refinements_http.rs"]
    mod collection_refinements_http;
    #[path = "collection_refinements_state.rs"]
    mod collection_refinements_state;
    #[path = "collection_rename_workerd.rs"]
    mod collection_rename_workerd;
    #[path = "commons_type_in_capability_behaviour.rs"]
    mod commons_type_in_capability_behaviour;
    #[path = "compat_corpus.rs"]
    mod compat_corpus;
    #[path = "compatibility_flags_cli.rs"]
    mod compatibility_flags_cli;
    #[path = "compile_esm.rs"]
    mod compile_esm;
    #[path = "compile_sources_stdin.rs"]
    mod compile_sources_stdin;
    #[path = "compile_strips_suites.rs"]
    mod compile_strips_suites;
    #[path = "composite_contract_attack.rs"]
    mod composite_contract_attack;
    #[path = "computed_csp.rs"]
    mod computed_csp;
    #[path = "computed_csp_browser.rs"]
    mod computed_csp_browser;
    #[path = "consumed_construction_workers.rs"]
    mod consumed_construction_workers;
    #[path = "container_workerd.rs"]
    mod container_workerd;
    #[path = "contract_behaviour.rs"]
    mod contract_behaviour;
    #[path = "contract_compound_behaviour.rs"]
    mod contract_compound_behaviour;
    #[path = "contract_message_readable.rs"]
    mod contract_message_readable;
    #[path = "coverage_behaviour.rs"]
    mod coverage_behaviour;
    #[path = "cron_failed_workerd.rs"]
    mod cron_failed_workerd;
    #[path = "cron_instant_fix.rs"]
    mod cron_instant_fix;
    #[path = "cross_context_caller.rs"]
    mod cross_context_caller;
    #[path = "cross_context_conformance.rs"]
    mod cross_context_conformance;
    #[path = "cross_file_label_behaviour.rs"]
    mod cross_file_label_behaviour;
    #[path = "debug_inspect.rs"]
    mod debug_inspect;
    #[path = "deploy_email_environment.rs"]
    mod deploy_email_environment;
    #[path = "deploy_worker_groups.rs"]
    mod deploy_worker_groups;
    #[path = "detach_workerd.rs"]
    mod detach_workerd;
    #[path = "deterministic_diagnostic_order_behaviour.rs"]
    mod deterministic_diagnostic_order_behaviour;
    #[path = "do_valued_fault_behaviour.rs"]
    mod do_valued_fault_behaviour;
    #[path = "doc_examples_check_behaviour.rs"]
    mod doc_examples_check_behaviour;
    #[path = "embed_check_behaviour.rs"]
    mod embed_check_behaviour;
    #[path = "enum_default_wire_name_behaviour.rs"]
    mod enum_default_wire_name_behaviour;
    #[path = "eval_behaviour.rs"]
    mod eval_behaviour;
    #[path = "event_seq_per_case_behaviour.rs"]
    mod event_seq_per_case_behaviour;
    #[path = "events_behaviour.rs"]
    mod events_behaviour;
    #[path = "events_emit_payload_behaviour.rs"]
    mod events_emit_payload_behaviour;
    #[path = "events_envelope_behaviour.rs"]
    mod events_envelope_behaviour;
    #[path = "events_pattern_behaviour.rs"]
    mod events_pattern_behaviour;
    #[path = "events_payload_decoder_behaviour.rs"]
    mod events_payload_decoder_behaviour;
    #[path = "events_schema_dispatch_behaviour.rs"]
    mod events_schema_dispatch_behaviour;
    #[path = "events_schema_version_behaviour.rs"]
    mod events_schema_version_behaviour;
    #[path = "events_workers_wiring.rs"]
    mod events_workers_wiring;
    #[path = "example_tests_behaviour.rs"]
    mod example_tests_behaviour;
    #[path = "examples.rs"]
    mod examples;
    #[path = "expect_compound_behaviour.rs"]
    mod expect_compound_behaviour;
    #[path = "expect_is_narrowing_behaviour.rs"]
    mod expect_is_narrowing_behaviour;
    #[path = "expect_literal_narrowing_behaviour.rs"]
    mod expect_literal_narrowing_behaviour;
    #[path = "expect_was_behaviour.rs"]
    mod expect_was_behaviour;
    #[path = "failure_explanation_behaviour.rs"]
    mod failure_explanation_behaviour;
    #[path = "fetch_headers.rs"]
    mod fetch_headers;
    #[path = "field_rename_behaviour.rs"]
    mod field_rename_behaviour;
    #[path = "field_rename_lock.rs"]
    mod field_rename_lock;
    #[path = "field_rename_workerd.rs"]
    mod field_rename_workerd;
    #[path = "float_codec_behaviour.rs"]
    mod float_codec_behaviour;
    #[path = "fn_agent_cycle_workerd.rs"]
    mod fn_agent_cycle_workerd;
    #[path = "generic_call_type_args_behaviour.rs"]
    mod generic_call_type_args_behaviour;
    #[path = "grouped_d1_behaviour.rs"]
    mod grouped_d1_behaviour;
    #[path = "guard_only_contracts.rs"]
    mod guard_only_contracts;
    #[path = "header_question_lint.rs"]
    mod header_question_lint;
    #[path = "history_behaviour.rs"]
    mod history_behaviour;
    #[path = "history_keyed_behaviour.rs"]
    mod history_keyed_behaviour;
    #[path = "href_whatwg.rs"]
    mod href_whatwg;
    #[path = "html_rewriter_workerd.rs"]
    mod html_rewriter_workerd;
    #[path = "http_authenticated_cache.rs"]
    mod http_authenticated_cache;
    #[path = "http_caching_behaviour.rs"]
    mod http_caching_behaviour;
    #[path = "http_client.rs"]
    mod http_client;
    #[path = "http_edge_cache_behaviour.rs"]
    mod http_edge_cache_behaviour;
    #[path = "http_html_security.rs"]
    mod http_html_security;
    #[path = "http_limits_behaviour.rs"]
    mod http_limits_behaviour;
    #[path = "http_method_behaviour.rs"]
    mod http_method_behaviour;
    #[path = "http_option_body_behaviour.rs"]
    mod http_option_body_behaviour;
    #[path = "http_plain_json_behaviour.rs"]
    mod http_plain_json_behaviour;
    #[path = "http_problem_details.rs"]
    mod http_problem_details;
    #[path = "http_raw_body_behaviour.rs"]
    mod http_raw_body_behaviour;
    #[path = "http_raw_caching_behaviour.rs"]
    mod http_raw_caching_behaviour;
    #[path = "http_recursive_body_behaviour.rs"]
    mod http_recursive_body_behaviour;
    #[path = "http_response_headers.rs"]
    mod http_response_headers;
    #[path = "http_rest_segment_behaviour.rs"]
    mod http_rest_segment_behaviour;
    #[path = "http_security_behaviour.rs"]
    mod http_security_behaviour;
    #[path = "idempotency_workerd.rs"]
    mod idempotency_workerd;
    #[path = "if_match_narrowing_behaviour.rs"]
    mod if_match_narrowing_behaviour;
    #[path = "inline_value_names.rs"]
    mod inline_value_names;
    #[path = "int_binding_arithmetic_behaviour.rs"]
    mod int_binding_arithmetic_behaviour;
    #[path = "int_overflow_listing.rs"]
    mod int_overflow_listing;
    #[path = "integration_contracts_behaviour.rs"]
    mod integration_contracts_behaviour;
    #[path = "json_codec_behaviour.rs"]
    mod json_codec_behaviour;
    #[path = "kv_behaviour.rs"]
    mod kv_behaviour;
    #[path = "large_suite_behaviour.rs"]
    mod large_suite_behaviour;
    #[path = "let_else_staircase.rs"]
    mod let_else_staircase;
    #[path = "login_csrf_seam.rs"]
    mod login_csrf_seam;
    #[path = "malformed_project_config_behaviour.rs"]
    mod malformed_project_config_behaviour;
    #[path = "method_contracts_behaviour.rs"]
    mod method_contracts_behaviour;
    #[path = "multi_actor_sum.rs"]
    mod multi_actor_sum;
    #[path = "mutate_behaviour.rs"]
    mod mutate_behaviour;
    #[path = "mutate_clauses_behaviour.rs"]
    mod mutate_clauses_behaviour;
    #[path = "mutate_requires_claim_behaviour.rs"]
    mod mutate_requires_claim_behaviour;
    #[path = "negated_negation_behaviour.rs"]
    mod negated_negation_behaviour;
    #[path = "observation_behaviour.rs"]
    mod observation_behaviour;
    #[path = "observation_report_behaviour.rs"]
    mod observation_report_behaviour;
    #[path = "oidc_auth.rs"]
    mod oidc_auth;
    #[path = "oidc_refinement_auth.rs"]
    mod oidc_refinement_auth;
    #[path = "option_error_discarded.rs"]
    mod option_error_discarded;
    #[path = "ord_order_lock.rs"]
    mod ord_order_lock;
    #[path = "package_dependencies.rs"]
    mod package_dependencies;
    #[path = "package_exports.rs"]
    mod package_exports;
    #[path = "par_behaviour.rs"]
    mod par_behaviour;
    #[path = "par_gate_workerd.rs"]
    mod par_gate_workerd;
    #[path = "par_traverse_behaviour.rs"]
    mod par_traverse_behaviour;
    #[path = "pass_through_check_behaviour.rs"]
    mod pass_through_check_behaviour;
    #[path = "pass_through_workerd.rs"]
    mod pass_through_workerd;
    #[path = "prefix_form_tag_hint.rs"]
    mod prefix_form_tag_hint;
    #[path = "production_literal_lets_behaviour.rs"]
    mod production_literal_lets_behaviour;
    #[path = "property_behaviour.rs"]
    mod property_behaviour;
    #[path = "question_in_case_behaviour.rs"]
    mod question_in_case_behaviour;
    #[path = "queue_batch_settle_behaviour.rs"]
    mod queue_batch_settle_behaviour;
    #[path = "queue_delivery_workerd.rs"]
    mod queue_delivery_workerd;
    #[path = "queue_undecodable_workerd.rs"]
    mod queue_undecodable_workerd;
    #[path = "record_bounds_behaviour.rs"]
    mod record_bounds_behaviour;
    #[path = "recovery_never_emits.rs"]
    mod recovery_never_emits;
    #[path = "recursive_boundary_behaviour.rs"]
    mod recursive_boundary_behaviour;
    #[path = "refinement_auth.rs"]
    mod refinement_auth;
    #[path = "regex_refinement_behaviour.rs"]
    mod regex_refinement_behaviour;
    #[path = "remote_build_with_send_behaviour.rs"]
    mod remote_build_with_send_behaviour;
    #[path = "remote_target_behaviour.rs"]
    mod remote_target_behaviour;
    #[path = "render_long_lines.rs"]
    mod render_long_lines;
    #[path = "report_indent.rs"]
    mod report_indent;
    #[path = "requires_range_fold_behaviour.rs"]
    mod requires_range_fold_behaviour;
    #[path = "restated_by_test.rs"]
    mod restated_by_test;
    #[path = "runtime_helpers.rs"]
    mod runtime_helpers;
    #[path = "schema_lock_check_and_test_cli.rs"]
    mod schema_lock_check_and_test_cli;
    #[path = "schema_lock_paths_note_behaviour.rs"]
    mod schema_lock_paths_note_behaviour;
    #[path = "secret_decode_behaviour.rs"]
    mod secret_decode_behaviour;
    #[path = "security_attacks.rs"]
    mod security_attacks;
    #[path = "set_native_form_behaviour.rs"]
    mod set_native_form_behaviour;
    #[path = "signature_auth.rs"]
    mod signature_auth;
    #[path = "signed_cookie_loop_workerd.rs"]
    mod signed_cookie_loop_workerd;
    #[path = "snapshot_behaviour.rs"]
    mod snapshot_behaviour;
    #[path = "sql_holes_behaviour.rs"]
    mod sql_holes_behaviour;
    #[path = "sql_tagged_statement_hint.rs"]
    mod sql_tagged_statement_hint;
    #[path = "sse_browser.rs"]
    mod sse_browser;
    #[path = "stale_workers_output_behaviour.rs"]
    mod stale_workers_output_behaviour;
    #[path = "store_behaviour.rs"]
    mod store_behaviour;
    #[path = "storefront_example.rs"]
    mod storefront_example;
    #[path = "stream_behaviour.rs"]
    mod stream_behaviour;
    #[path = "stream_request_body_workerd.rs"]
    mod stream_request_body_workerd;
    #[path = "stub_rhs_message.rs"]
    mod stub_rhs_message;
    #[path = "stub_seams_behaviour.rs"]
    mod stub_seams_behaviour;
    #[path = "suite_filter.rs"]
    mod suite_filter;
    #[path = "system_expect_is_binding_behaviour.rs"]
    mod system_expect_is_binding_behaviour;
    #[path = "system_suite_heading_behaviour.rs"]
    mod system_suite_heading_behaviour;
    #[path = "tail_workerd.rs"]
    mod tail_workerd;
    #[path = "tcp_connects_behaviour.rs"]
    mod tcp_connects_behaviour;
    #[path = "template_workerd.rs"]
    mod template_workerd;
    #[path = "test_json.rs"]
    mod test_json;
    #[path = "test_let_literals_and_printers_behaviour.rs"]
    mod test_let_literals_and_printers_behaviour;
    #[path = "test_runner_resolution.rs"]
    mod test_runner_resolution;
    #[path = "trace_propagation_workerd.rs"]
    mod trace_propagation_workerd;
    #[path = "trace_requests_workerd.rs"]
    mod trace_requests_workerd;
    #[path = "tsc_failure_diagnostic.rs"]
    mod tsc_failure_diagnostic;
    #[path = "tsc_verify.rs"]
    mod tsc_verify;
    #[path = "typescript_client.rs"]
    mod typescript_client;
    #[path = "typescript_client_workerd.rs"]
    mod typescript_client_workerd;
    #[path = "unsafe_html_listing.rs"]
    mod unsafe_html_listing;
    #[path = "unstable_opt_in.rs"]
    mod unstable_opt_in;
    #[path = "wire_reference.rs"]
    mod wire_reference;
    #[path = "within_behaviour.rs"]
    mod within_behaviour;
    #[path = "worker_group_dispatch.rs"]
    mod worker_group_dispatch;
    #[path = "worker_group_events.rs"]
    mod worker_group_events;
    #[path = "workers_fault_log.rs"]
    mod workers_fault_log;
    #[path = "workers_runtime_smoke.rs"]
    mod workers_runtime_smoke;
    #[path = "wrangler_prewarm.rs"]
    mod wrangler_prewarm;
    #[path = "ws_bearer_handshake.rs"]
    mod ws_bearer_handshake;
    #[path = "ws_behaviour.rs"]
    mod ws_behaviour;
    #[path = "ws_system_actors_workerd.rs"]
    mod ws_system_actors_workerd;
}
