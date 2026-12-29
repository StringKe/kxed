//! `docs-check` 的运行顺序表：新增规则在这里加一行，入口 `mod.rs` 只多一行模块声明。
//! 只在某个文件或目录存在时运行的规则写成 `Present`，用例里的临时仓库因此不必铺齐全部文档。

use super::{
    Tracked, alerts, cli_catalog, cluster_keys, code_identifiers, code_names, codes, command_names,
    config_defaults, config_keys, config_names, doc_index, doc_names, documents, enum_tables,
    env_names, escape_hatch, excerpts, fixtures, glossary_coverage, guide_names, guide_pages,
    hidden_lines, layout, licenses, metric_names, metrics, naming_exceptions, non_exhaustive,
    ownership, paragraph_length, patch_retirement, patches, plugin_index, prelude, process_local,
    published_docs, read, releasing, removed_names, repetition, rule_globs, rule_tables,
    site_links, snippets, spec_modules, table_columns, tools,
};
use crate::guide_check::catalog;
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

type Rule = fn(&Path, &Tracked) -> Result<Vec<String>>;

enum Step {
    Always(Rule),
    StrictProse(Rule),
    Present(&'static str, Rule),
    /// 逐篇规则另要读 facade 的 feature 名。
    Features(fn(&Path, &Tracked, &BTreeSet<String>) -> Result<Vec<String>>),
}

const STEPS: &[Step] = &[
    Step::Present(LAYOUT, layout_tree),
    Step::Always(patch_tables),
    Step::Always(site_links::run),
    Step::Always(renamed_names),
    Step::Always(command_names::run),
    Step::Always(licenses::run),
    Step::Always(snippets::run),
    Step::Always(hidden_lines::run),
    Step::Always(excerpts::run),
    Step::Features(documents::run),
    Step::Present(alerts::README, alerts::check),
    Step::Always(releasing::run),
    Step::Present(tools::CONTRIBUTING, prerequisites),
    Step::Always(codes::run),
    Step::Present(metrics::DESIGN, metrics::labels),
    Step::Present(cluster_keys::CONFIGURATION, cluster_keys::run),
    Step::Always(process_local_table),
    Step::Always(prelude_table),
    Step::Always(spec_module_tables),
    Step::Present(glossary_coverage::GLOSSARY, glossary_coverage::run),
    Step::Always(config_keys::run),
    Step::Always(config_defaults::run),
    Step::Always(non_exhaustive::run),
    Step::Always(enum_tables::run),
    Step::Present(fixtures::README, fixture_consumers),
    Step::Present(plugin_index::README, plugin_index::run),
    Step::StrictProse(repetition::run),
    Step::Present(ownership::README, ownership::run),
    Step::StrictProse(paragraph_length::run),
    Step::Present(catalog::GUIDE_DIR, guide_pages::run),
    Step::Always(rule_globs::run),
    Step::Always(rule_tables::run),
    Step::Always(naming_exceptions::run),
    Step::Always(markdown_file_names),
    Step::Always(doc_index::run),
    Step::Always(table_columns::run),
    Step::Always(env_names::run),
    Step::Always(config_names::run),
    Step::Always(code_names::run),
    Step::Always(metric_names::run),
    Step::Always(escape_hatch::run),
    Step::Always(published_docs::run),
    Step::Present(guide_names::GATE, guide_names::run),
    Step::Present(cli_catalog::CATALOG, cli_catalog::run),
];

const LAYOUT: &str = "docs/maintainers/LAYOUT.md";

pub(super) fn run(
    root: &Path,
    tracked: &Tracked,
    known: &BTreeSet<String>,
    strict_prose: bool,
) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for step in STEPS {
        failures.extend(match step {
            Step::Always(rule) => rule(root, tracked)?,
            Step::StrictProse(rule) if strict_prose => rule(root, tracked)?,
            Step::StrictProse(_) => Vec::new(),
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
    let documents = [patches::MANIFEST, patches::README, patches::NOTES];
    if !documents.iter().all(|path| tracked.is_file(path)) {
        return Ok(Vec::new());
    }
    let mut failures = patches::check(
        &read(root, patches::MANIFEST)?,
        &read(root, patches::README)?,
        &read(root, patches::NOTES)?,
    );
    failures.extend(patch_retirement::run(root, tracked)?);
    Ok(failures)
}

/// `removed_names` 与 `code_identifiers` 扫同一批 Rust 文件，读取与拆分只做一次。
fn renamed_names(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let scan = Instant::now();
    let sources = removed_names::sources(root, tracked)?;
    let mut failures = removed_names::run(&sources)?;
    failures.extend(code_identifiers::run(&sources)?);
    eprintln!(
        "docs check: renamed-name scan {:.1}s",
        scan.elapsed().as_secs_f64()
    );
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
