mod alerts;
mod changelog;
mod changelog_names;
#[cfg(test)]
mod changelog_names_tests;
mod cluster_keys;
#[cfg(test)]
mod cluster_keys_tests;
mod code_identifiers;
#[cfg(test)]
mod code_identifiers_tests;
mod code_names;
#[cfg(test)]
mod code_names_tests;
mod code_paths;
mod codes;
mod command_names;
#[cfg(test)]
mod command_names_tests;
mod command_reserved;
mod command_verbs;
mod commits;
#[cfg(test)]
mod commits_tests;
mod config_defaults;
#[cfg(test)]
mod config_defaults_tests;
mod config_fields;
#[cfg(test)]
mod config_fields_tests;
mod config_keys;
#[cfg(test)]
mod config_keys_tests;
mod config_names;
mod curl;
mod diagnostics;
mod doc_index;
pub(crate) mod doc_names;
mod documents;
mod enum_tables;
#[cfg(test)]
mod enum_tables_tests;
pub(crate) mod env_names;
mod excerpts;
#[cfg(test)]
mod excerpts_tests;
pub(crate) mod fault_matrix;
#[cfg(test)]
mod fault_matrix_tests;
mod features;
mod fixtures;
#[cfg(test)]
mod fixtures_tests;
mod glossary_coverage;
#[cfg(test)]
mod glossary_coverage_tests;
mod guide_pages;
#[cfg(test)]
mod guide_pages_tests;
mod known_issues;
#[cfg(test)]
mod known_issues_tests;
mod layout;
mod licenses;
mod links;
mod markdown;
mod metric_names;
mod metrics;
#[cfg(test)]
mod metrics_tests;
mod naming_exceptions;
#[cfg(test)]
mod naming_exceptions_tests;
mod non_exhaustive;
#[cfg(test)]
mod non_exhaustive_tests;
mod ownership;
#[cfg(test)]
mod ownership_tests;
mod paragraph_length;
#[cfg(test)]
mod paragraph_length_tests;
mod patch_markers;
#[cfg(test)]
mod patch_markers_tests;
mod patch_retirement;
mod patches;
mod plugin_index;
#[cfg(test)]
mod plugin_index_tests;
mod prelude;
#[cfg(test)]
mod prelude_tests;
mod process_local;
#[cfg(test)]
mod process_local_tests;
mod registry;
mod releasing;
#[cfg(test)]
mod releasing_tests;
mod removed_names;
#[cfg(test)]
mod removed_names_tests;
mod renames;
mod repetition;
#[cfg(test)]
mod repetition_tests;
mod round_commands;
#[cfg(test)]
mod round_commands_tests;
mod rule_tables;
#[cfg(test)]
mod rule_tables_tests;
mod rust_text;
#[cfg(test)]
mod rust_text_tests;
mod section_refs;
#[cfg(test)]
mod section_refs_tests;
mod slug;
mod snippets;
#[cfg(test)]
mod snippets_tests;
mod sources;
#[cfg(test)]
mod sources_tests;
mod spec_modules;
#[cfg(test)]
mod spec_modules_tests;
mod steps;
mod table_columns;
#[cfg(test)]
mod tests;
mod tools;
mod tracked;
#[cfg(test)]
mod tracked_tests;
mod translations;
#[cfg(test)]
mod translations_tests;
mod upgrading;
mod upgrading_duplicates;
#[cfg(test)]
mod upgrading_duplicates_tests;
mod upgrading_history;
#[cfg(test)]
mod upgrading_history_tests;
mod upgrading_links;
#[cfg(test)]
mod upgrading_links_tests;
mod upgrading_trace;
pub(crate) mod verification_claims;
#[cfg(test)]
mod verification_claims_tests;
pub(crate) mod verification_counts;
pub(crate) mod verification_index;
#[cfg(test)]
mod verification_index_tests;
pub(crate) mod verification_unknowns;
#[cfg(test)]
mod verification_unknowns_tests;

use crate::support;
use anyhow::{bail, Context, Result};
use registry::RULES;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;
pub use tracked::{join, Tracked};

pub fn run() -> Result<()> {
    let started = Instant::now();
    let root = support::workspace_root();
    let tracked = Tracked::from_git(&root)?;
    let known = features::known(&root)?;
    let failures = check(&root, &tracked, &known)?;
    if failures.is_empty() {
        let seconds = started.elapsed().as_secs_f64();
        println!("PASS: docs check ({} rules, {seconds:.1}s)", RULES.len());
        for rule in RULES {
            println!("  - {} ({})", rule.text, rule.modules.join(", "));
        }
        return Ok(());
    }
    for failure in &failures {
        eprintln!("FAIL: {failure}");
    }
    bail!("docs check found {} problems", failures.len())
}

fn check(root: &Path, tracked: &Tracked, known: &BTreeSet<String>) -> Result<Vec<String>> {
    steps::run(root, tracked, known)
}

pub fn read(root: &Path, relative: &str) -> Result<String> {
    std::fs::read_to_string(root.join(relative))
        .with_context(|| format!("could not read {relative}"))
}
