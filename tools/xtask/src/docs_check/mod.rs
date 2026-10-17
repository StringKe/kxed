mod alerts;
mod changelog;
mod changelog_names;
#[cfg(test)]
mod changelog_names_tests;
mod cluster_keys;
#[cfg(test)]
mod cluster_keys_tests;
mod code_names;
mod code_paths;
mod codes;
mod command_names;
#[cfg(test)]
mod command_names_tests;
mod command_verbs;
mod commits;
#[cfg(test)]
mod commits_tests;
mod config_defaults;
#[cfg(test)]
mod config_defaults_tests;
mod config_keys;
#[cfg(test)]
mod config_keys_tests;
mod config_names;
mod curl;
mod diagnostics;
mod doc_index;
mod doc_names;
mod enum_tables;
#[cfg(test)]
mod enum_tables_tests;
pub(crate) mod env_names;
mod fault_matrix;
#[cfg(test)]
mod fault_matrix_tests;
mod features;
mod fixtures;
#[cfg(test)]
mod fixtures_tests;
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
mod upgrading_links;
#[cfg(test)]
mod upgrading_links_tests;
mod verification_unknowns;
#[cfg(test)]
mod verification_unknowns_tests;

use crate::guide_check::catalog;
use crate::support;
use anyhow::{bail, Context, Result};
use registry::RULES;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;
pub use tracked::{join, Tracked};

const LAYOUT: &str = "docs/LAYOUT.md";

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
    let mut failures = Vec::new();
    if tracked.is_file(LAYOUT) {
        let source = read(root, LAYOUT)?;
        failures.extend(layout::check(LAYOUT, &source, tracked));
    }
    if tracked.is_file(patches::MANIFEST) && tracked.is_file(patches::README) {
        failures.extend(patches::check(
            &read(root, patches::MANIFEST)?,
            &read(root, patches::README)?,
        ));
        failures.extend(patch_retirement::run(root, tracked)?);
    }
    if tracked.is_file(patch_markers::README) {
        failures.extend(patch_markers::run(root, tracked)?);
    }
    let scan = Instant::now();
    failures.extend(removed_names::run(root, tracked)?);
    eprintln!(
        "docs check: removed-name scan {:.1}s",
        scan.elapsed().as_secs_f64()
    );
    failures.extend(command_names::run(root, tracked)?);
    failures.extend(licenses::run(root, tracked)?);
    failures.extend(snippets::run(root, tracked)?);
    failures.extend(documents(root, tracked, known)?);
    failures.extend(translations::check(root, tracked)?);
    if tracked.is_file(alerts::README) {
        failures.extend(alerts::check(root, tracked)?);
    }
    let mut unreleased = BTreeSet::new();
    if tracked.is_file(changelog::CHANGELOG) {
        let source = read(root, changelog::CHANGELOG)?;
        failures.extend(changelog::check(&source));
        unreleased = changelog::unreleased_anchors(&source);
    }
    if tracked.is_file(upgrading::UPGRADING) {
        failures.extend(upgrading::check(
            &read(root, upgrading::UPGRADING)?,
            &unreleased,
        ));
    }
    failures.extend(releasing::run(root, tracked)?);
    if tracked.is_file(tools::CONTRIBUTING) {
        let names: Vec<&str> = crate::doctor::TOOLS.iter().map(|tool| tool.name).collect();
        failures.extend(tools::check(&read(root, tools::CONTRIBUTING)?, &names));
    }
    failures.extend(codes::run(root, tracked)?);
    if tracked.is_file(metrics::DESIGN) {
        failures.extend(metrics::labels(root, tracked)?);
    }
    if tracked.is_file(cluster_keys::CONFIGURATION) {
        failures.extend(cluster_keys::run(root, tracked)?);
    }
    if tracked.is_file(process_local::SCALING) && tracked.is_file(process_local::TOPOLOGY) {
        let scaling = read(root, process_local::SCALING)?;
        failures.extend(process_local::check(
            &scaling,
            &read(root, process_local::TOPOLOGY)?,
        ));
    }
    if tracked.is_file(prelude::SPEC) && tracked.is_file(prelude::PRELUDE) {
        failures.extend(prelude::check(
            &read(root, prelude::SPEC)?,
            &read(root, prelude::PRELUDE)?,
        ));
    }
    if tracked.is_file(spec_modules::SPEC)
        && tracked.is_file(spec_modules::LIB)
        && tracked.is_file(spec_modules::PLUGINS)
    {
        failures.extend(spec_modules::check(
            &read(root, spec_modules::SPEC)?,
            &read(root, spec_modules::LIB)?,
            &read(root, spec_modules::PLUGINS)?,
        ));
    }
    failures.extend(changelog_names::run(root, tracked)?);
    failures.extend(config_keys::run(root, tracked)?);
    failures.extend(config_defaults::run(root, tracked)?);
    failures.extend(non_exhaustive::run(root, tracked)?);
    failures.extend(enum_tables::run(root, tracked)?);
    if tracked.is_file(fixtures::README) {
        let present = tracked.child_dirs(fixtures::FIXTURES);
        failures.extend(fixtures::check(&read(root, fixtures::README)?, &present));
    }
    if tracked.is_file(plugin_index::README) {
        failures.extend(plugin_index::run(root, tracked)?);
    }
    failures.extend(repetition::run(root, tracked)?);
    if tracked.is_file(ownership::README) {
        failures.extend(ownership::run(root, tracked)?);
    }
    failures.extend(paragraph_length::run(root, tracked)?);
    if tracked.is_dir(catalog::GUIDE_DIR) {
        failures.extend(guide_pages::run(root, tracked)?);
    }
    failures.extend(rule_tables::run(root, tracked)?);
    failures.extend(fault_matrix::run(root, tracked)?);
    failures.extend(known_issues::run(root, tracked)?);
    failures.extend(verification_unknowns::run(root, tracked)?);
    failures.extend(naming_exceptions::run(root, tracked)?);
    failures.extend(doc_names::run(tracked));
    failures.extend(doc_index::run(root, tracked)?);
    failures.extend(table_columns::run(root, tracked)?);
    failures.extend(env_names::run(root, tracked)?);
    failures.extend(config_names::run(root, tracked)?);
    failures.extend(code_names::run(root, tracked)?);
    failures.extend(metric_names::run(root, tracked)?);
    Ok(failures)
}

/// 逐篇 Markdown 运行的规则。
fn documents(root: &Path, tracked: &Tracked, known: &BTreeSet<String>) -> Result<Vec<String>> {
    let readers_projects = readers_projects(tracked);
    let produced = sources::words(root, tracked, &[metrics::PREFIX])?;
    let table = match tracked.is_file(metrics::DESIGN) {
        true => metrics::design_table(&read(root, metrics::DESIGN)?),
        false => BTreeSet::new(),
    };
    let mut failures = Vec::new();
    let public = match tracked.is_file(curl::FULL_BACKEND) {
        true => curl::public_paths(&read(root, curl::FULL_BACKEND)?).unwrap_or_else(|problem| {
            failures.push(problem);
            Vec::new()
        }),
        false => Vec::new(),
    };
    let mut anchors = links::Anchors::default();
    let mut hashes = Vec::new();
    let errors = diagnostics::haystack(root, tracked)?;
    let rounds = crate::services::documented_commands();
    for document in tracked.markdown() {
        let source = read(root, document)?;
        if !patch_retirement::HISTORY
            .iter()
            .any(|history| document.starts_with(history))
        {
            failures.extend(round_commands::check(document, &source, &rounds));
        }
        if !commits::skipped(document) {
            let found = commits::candidates(&source).into_iter();
            hashes.extend(found.map(|(line, hash)| (document.to_owned(), line, hash)));
            failures.extend(diagnostics::check(document, &source, &errors));
        }
        failures.extend(links::check(
            root,
            document,
            &source,
            tracked,
            &mut anchors,
        )?);
        failures.extend(features::check(document, &source, known));
        if !code_paths::skipped(document, &readers_projects) {
            failures.extend(code_paths::check(document, &source, tracked));
            failures.extend(code_paths::check_lines(root, document, &source, tracked)?);
        }
        if !metrics::skipped(document) {
            failures.extend(metrics::check(document, &source, &produced, &table));
        }
        if curl::applies(document, &source) {
            failures.extend(curl::check(document, &source, &public));
        }
    }
    let unique = hashes.iter().map(|(_, _, hash)| hash.clone()).collect();
    failures.extend(commits::check(&hashes, &commits::resolve(root, &unique)?));
    Ok(failures)
}

/// 教程里的文件路径属于读者自己的工程，由 guide-check 重建验证，不按仓库树解析；
/// 编号断档时 guide_pages 报错，这里仍按文件名认出分篇，避免同一问题再派生一串路径误报。
fn readers_projects(tracked: &Tracked) -> Vec<String> {
    let pages = tracked
        .files_in(catalog::GUIDE_DIR)
        .into_iter()
        .filter(|name| catalog::number(name).is_some());
    let single = catalog::SINGLE
        .iter()
        .map(|(_, document)| (*document).to_owned());
    pages
        .flat_map(|name| {
            [
                format!("{}/{name}", catalog::GUIDE_DIR),
                format!("{}/{name}", translations::ENGLISH_GUIDE_DIR),
            ]
        })
        .chain(single)
        .collect()
}

pub fn read(root: &Path, relative: &str) -> Result<String> {
    std::fs::read_to_string(root.join(relative))
        .with_context(|| format!("could not read {relative}"))
}
