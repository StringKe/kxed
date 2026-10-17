//! 逐篇 Markdown 运行的规则共用一次读取：每篇只读一遍，再交给各规则的 `check`。

use super::{
    code_paths, commits, curl, diagnostics, features, links, metrics, patch_retirement, read,
    round_commands, section_refs, sources, translations, Tracked,
};
use crate::guide_check::catalog;
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub(super) fn run(root: &Path, tracked: &Tracked, known: &BTreeSet<String>) -> Result<Vec<String>> {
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
    let mut sections = section_refs::Sections::new(root, tracked);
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
            failures.extend(section_refs::check(document, &source, &mut sections)?);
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
