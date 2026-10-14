mod alerts;
mod changelog;
mod cluster_keys;
#[cfg(test)]
mod cluster_keys_tests;
mod code_paths;
mod codes;
mod command_names;
#[cfg(test)]
mod command_names_tests;
mod commits;
#[cfg(test)]
mod commits_tests;
mod config_defaults;
#[cfg(test)]
mod config_defaults_tests;
mod config_keys;
#[cfg(test)]
mod config_keys_tests;
mod curl;
mod diagnostics;
mod enum_tables;
#[cfg(test)]
mod enum_tables_tests;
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
mod metrics;
#[cfg(test)]
mod metrics_tests;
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
#[cfg(test)]
mod references_tests;
mod releasing;
#[cfg(test)]
mod releasing_tests;
mod removed_names;
#[cfg(test)]
mod removed_names_tests;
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
use std::collections::BTreeSet;
use std::path::Path;
pub use tracked::{join, Tracked};

const LAYOUT: &str = "docs/LAYOUT.md";

const RULES: &[&str] = &[
    "docs/LAYOUT.md matches the tree",
    "Markdown links, anchors, repository paths and feature names resolve, and a cited line number falls on a non-blank line of the file",
    "the README patch table covers the root manifest",
    "no document outside the history files mentions a retired patch table, patch marker or removed renamed copy",
    "outside the history files, no document, alert rule or production rustdoc line mentions a removed API name",
    "an UPGRADING section whose prose mentions a removed API name links the section with its current form",
    "third_party/README.md lists exactly the crates that reference the patch marker",
    "every third_party copy carries a license text",
    "Rust blocks in docs/*.md (except FLY-GUIDE and UPGRADING) and in crate-directory Markdown are doctest-wired or ignored with a reason",
    "the English README, MODEL and guide pages match their originals, with no orphan translation",
    "full-backend curl examples carry authorization",
    "alert counts and tests, breaking-change upgrade links, upgrade-section commits, the publish order table, the prerequisite table, metric names, DESIGN metric labels and error codes match the code",
    "cited commit hashes are in HEAD's history",
    "the cluster_consistent keys in docs/CONFIGURATION.md match the config_section! and #[derive(ConfigSection)] registrations",
    "config keys quoted in prose are listed in a key table or are a ConfigSection namespace",
    "a config key states the same default in every key table that lists it",
    "the docs/SCALING.md process-local table matches ProcessLocalSurface",
    "the docs/SPEC.md prelude table matches crates/kxed/src/prelude.rs",
    "copies of the task-sql and task-kv round commands match tools/xtask/src/services/commands.rs",
    "quoted error texts are produced by a tests/ui snapshot or a Rust source line",
    "tests/repo/README.md lists exactly the fixture consumers under tests/repo/fixtures",
    "the package tables in plugins/README.md link exactly the packages under plugins",
    "the non_exhaustive list in docs/DESIGN.md matches the public #[non_exhaustive] types",
    "the docs/SPEC.md error table and the DESIGN session backend values match the enum variants",
    "no two prose paragraphs share 50 or more consecutive characters",
    "details registered in docs/README.md appear only in their owner document",
    "paragraphs in docs/*.md, SECURITY.md, CONTRIBUTING.md, third_party/README.md, every Markdown file under capabilities and plugins and the READMEs under deploy, examples, crates and fuzz stay within 600 characters, table cells within 350 characters of prose",
    "docs/guide pages are numbered without gaps, listed in order by the index and follow the page structure",
    "command paths after ./app and cargo run --, the guide command tables and the SPEC destructive list match the command declarations",
    "the rule tables in docs/README.md and CONTRIBUTING.md each list exactly the rule modules under tools/xtask/src/docs_check",
    "docs/FAULT-MATRIX.md cells are a PASS linking a docs/verification record, an UNKNOWN linking a docs/KNOWN-ISSUES.md row anchor, or 不适用",
    "UNKNOWN rows in the 未运行 table of verification records since round 50 link a docs/KNOWN-ISSUES.md row anchor",
];

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let tracked = Tracked::from_git(&root)?;
    let known = features::known(&root)?;
    let failures = check(&root, &tracked, &known)?;
    if failures.is_empty() {
        println!("PASS: docs check ({} rules)", RULES.len());
        for rule in RULES {
            println!("  - {rule}");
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
    failures.extend(removed_names::run(root, tracked)?);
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
