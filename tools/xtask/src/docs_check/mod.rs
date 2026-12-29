mod alerts;
mod cli_catalog;
#[cfg(test)]
mod cli_catalog_tests;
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
mod escape_hatch;
#[cfg(test)]
mod escape_hatch_tests;
mod excerpts;
#[cfg(test)]
mod excerpts_tests;
mod features;
mod fixtures;
#[cfg(test)]
mod fixtures_tests;
mod glossary_coverage;
#[cfg(test)]
mod glossary_coverage_tests;
mod guide_names;
#[cfg(test)]
mod guide_names_tests;
mod guide_pages;
#[cfg(test)]
mod guide_pages_tests;
mod hidden_lines;
#[cfg(test)]
mod hidden_lines_tests;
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
mod published_docs;
#[cfg(test)]
mod published_docs_tests;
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
mod rule_globs;
mod rule_tables;
#[cfg(test)]
mod rule_tables_tests;
mod rust_text;
#[cfg(test)]
mod rust_text_tests;
mod section_refs;
#[cfg(test)]
mod section_refs_tests;
mod site_links;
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

use crate::support;
use anyhow::{Context, Result, bail};
use registry::RULES;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;
pub use tracked::{Tracked, join};

pub fn run(args: Vec<String>) -> Result<()> {
    let mut strict_prose = false;
    for arg in args {
        match arg.as_str() {
            "--strict-prose" => strict_prose = true,
            other => bail!("docs-check accepts only --strict-prose, got `{other}`"),
        }
    }
    let started = Instant::now();
    let root = support::workspace_root();
    let tracked = Tracked::from_git(&root)?;
    let known = features::known(&root)?;
    let failures = check_with_options(&root, &tracked, &known, strict_prose)?;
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

#[cfg(test)]
fn check(root: &Path, tracked: &Tracked, known: &BTreeSet<String>) -> Result<Vec<String>> {
    check_with_options(root, tracked, known, true)
}

fn check_with_options(
    root: &Path,
    tracked: &Tracked,
    known: &BTreeSet<String>,
    strict_prose: bool,
) -> Result<Vec<String>> {
    steps::run(root, tracked, known, strict_prose)
}

pub fn read(root: &Path, relative: &str) -> Result<String> {
    std::fs::read_to_string(root.join(relative))
        .with_context(|| format!("could not read {relative}"))
}
