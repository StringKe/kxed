//! `docs-check` 的运行顺序表：新增规则在这里加一行，入口 `mod.rs` 只多一行模块声明。
//! 只在某个文件或目录存在时运行的规则写成 `Present`，用例里的临时仓库因此不必铺齐全部文档。

use super::{
    alerts, changelog, changelog_names, cluster_keys, code_identifiers, code_names, codes,
    command_names, config_defaults, config_keys, config_names, doc_index, doc_names, documents,
    enum_tables, env_names, excerpts, fault_matrix, fixtures, glossary_coverage, guide_pages,
    known_issues, layout, licenses, metric_names, metrics, naming_exceptions, non_exhaustive,
    ownership, paragraph_length, patch_markers, patch_retirement, patches, plugin_index, prelude,
    process_local, read, releasing, removed_names, repetition, rule_tables, snippets, spec_modules,
    table_columns, tools, translations, upgrading, upgrading_history, verification_claims,
    verification_index, verification_unknowns, Tracked,
};
use crate::guide_check::catalog;
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

type Rule = fn(&Path, &Tracked) -> Result<Vec<String>>;

enum Step {
    Always(Rule),
    Present(&'static str, Rule),
    /// 逐篇规则另要读 facade 的 feature 名。
    Features(fn(&Path, &Tracked, &BTreeSet<String>) -> Result<Vec<String>>),
}

const STEPS: &[Step] = &[
    Step::Present(LAYOUT, layout_tree),
    Step::Always(patch_tables),
    Step::Present(patch_markers::README, patch_markers::run),
    Step::Always(renamed_names),
    Step::Always(command_names::run),
    Step::Always(licenses::run),
    Step::Always(snippets::run),
    Step::Always(excerpts::run),
    Step::Features(documents::run),
    Step::Always(translations::check),
    Step::Present(alerts::README, alerts::check),
    Step::Always(changelog_and_upgrading),
    Step::Always(releasing::run),
    Step::Present(tools::CONTRIBUTING, prerequisites),
    Step::Always(codes::run),
    Step::Present(metrics::DESIGN, metrics::labels),
    Step::Present(cluster_keys::CONFIGURATION, cluster_keys::run),
    Step::Always(process_local_table),
    Step::Always(prelude_table),
    Step::Always(spec_module_tables),
    Step::Always(changelog_names::run),
    Step::Present(changelog_names::GLOSSARY, glossary_coverage::run),
    Step::Always(config_keys::run),
    Step::Always(config_defaults::run),
    Step::Always(non_exhaustive::run),
    Step::Always(enum_tables::run),
    Step::Present(fixtures::README, fixture_consumers),
    Step::Present(plugin_index::README, plugin_index::run),
    Step::Always(repetition::run),
    Step::Present(ownership::README, ownership::run),
    Step::Always(paragraph_length::run),
    Step::Present(catalog::GUIDE_DIR, guide_pages::run),
    Step::Always(rule_tables::run),
    Step::Always(fault_matrix::run),
    Step::Always(known_issues::run),
    Step::Always(verification_unknowns::run),
    Step::Always(verification_index::run),
    Step::Present(verification_unknowns::DIRECTORY, verification_claims::run),
    Step::Always(naming_exceptions::run),
    Step::Always(markdown_file_names),
    Step::Always(doc_index::run),
    Step::Always(table_columns::run),
    Step::Always(env_names::run),
    Step::Always(config_names::run),
    Step::Always(code_names::run),
    Step::Always(metric_names::run),
];

const LAYOUT: &str = "docs/LAYOUT.md";

pub(super) fn run(root: &Path, tracked: &Tracked, known: &BTreeSet<String>) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for step in STEPS {
        failures.extend(match step {
            Step::Always(rule) => rule(root, tracked)?,
            Step::Present(path, rule) if tracked.is_file(path) || tracked.is_dir(path) => {
                rule(root, tracked)?
            }
            Step::Present(..) => Vec::new(),
            Step::Features(rule) => rule(root, tracked, known)?,
        });
    }
    Ok(failures)
}

fn layout_tree(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    Ok(layout::check(LAYOUT, &read(root, LAYOUT)?, tracked))
}

fn patch_tables(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(patches::MANIFEST) || !tracked.is_file(patches::README) {
        return Ok(Vec::new());
    }
    let mut failures = patches::check(
        &read(root, patches::MANIFEST)?,
        &read(root, patches::README)?,
    );
    failures.extend(patch_retirement::run(root, tracked)?);
    Ok(failures)
}

/// `removed_names` 与 `code_identifiers` 扫同一批 Rust 文件，读取与拆分只做一次。
fn renamed_names(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let scan = Instant::now();
    let sources = removed_names::sources(root, tracked)?;
    let mut failures = removed_names::run(root, tracked, &sources)?;
    failures.extend(code_identifiers::run(&sources)?);
    eprintln!(
        "docs check: renamed-name scan {:.1}s",
        scan.elapsed().as_secs_f64()
    );
    Ok(failures)
}

/// UPGRADING 的 `Unreleased` 放行取决于 CHANGELOG 里链到它的条目，两者一起读；用例里的临时仓库没有 git 历史，不核对引入提交是否追加。
fn changelog_and_upgrading(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    let mut unreleased = BTreeSet::new();
    if tracked.is_file(changelog::CHANGELOG) {
        let source = read(root, changelog::CHANGELOG)?;
        failures.extend(changelog::check(&source));
        unreleased = changelog::unreleased_anchors(&source);
    }
    if tracked.is_file(upgrading::UPGRADING) {
        let source = read(root, upgrading::UPGRADING)?;
        failures.extend(upgrading::check(&source, &unreleased));
        if root.join(".git").exists() {
            failures.extend(upgrading_history::history(root, &source)?);
        }
    }
    Ok(failures)
}

fn prerequisites(root: &Path, _tracked: &Tracked) -> Result<Vec<String>> {
    let names: Vec<&str> = crate::doctor::TOOLS.iter().map(|tool| tool.name).collect();
    Ok(tools::check(&read(root, tools::CONTRIBUTING)?, &names))
}

fn process_local_table(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(process_local::SCALING) || !tracked.is_file(process_local::TOPOLOGY) {
        return Ok(Vec::new());
    }
    Ok(process_local::check(
        &read(root, process_local::SCALING)?,
        &read(root, process_local::TOPOLOGY)?,
    ))
}

fn prelude_table(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(prelude::SPEC) || !tracked.is_file(prelude::PRELUDE) {
        return Ok(Vec::new());
    }
    Ok(prelude::check(
        &read(root, prelude::SPEC)?,
        &read(root, prelude::PRELUDE)?,
    ))
}

fn spec_module_tables(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let files = [spec_modules::SPEC, spec_modules::LIB, spec_modules::PLUGINS];
    if !files.iter().all(|file| tracked.is_file(file)) {
        return Ok(Vec::new());
    }
    Ok(spec_modules::check(
        &read(root, spec_modules::SPEC)?,
        &read(root, spec_modules::LIB)?,
        &spec_modules::facade_plugins(root, tracked)?,
    ))
}

fn fixture_consumers(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let present = tracked.child_dirs(fixtures::FIXTURES);
    Ok(fixtures::check(&read(root, fixtures::README)?, &present))
}

fn markdown_file_names(_root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    Ok(doc_names::run(tracked))
}
