//! 首页链接各类手册，每本手册的索引覆盖同目录文档。教程顺序由 guide_pages 另查。

use super::markdown::options;
use super::{Tracked, read};
use anyhow::Result;
use pulldown_cmark::{Event, Parser, Tag};
use std::collections::BTreeSet;
use std::path::Path;

pub(super) const INDEX: &str = "docs/README.md";
const DOCS: &str = "docs";
pub(super) const SECTIONS: &[&str] = &["reference", "concepts", "how-to", "maintainers", "design"];

pub(super) fn is_manual(path: &str) -> bool {
    path.strip_prefix("docs/").is_some_and(|name| {
        name.split_once('/')
            .is_none_or(|(folder, _)| SECTIONS.contains(&folder))
    })
}

/// `index` 链接到的同目录文档文件名，去掉锚点。
fn linked(index: &str) -> BTreeSet<String> {
    Parser::new_ext(index, options())
        .filter_map(|event| match event {
            Event::Start(Tag::Link { dest_url, .. }) => Some(dest_url.to_string()),
            _ => None,
        })
        .filter_map(|target| {
            let file = target.split('#').next().unwrap_or_default();
            let file = file.strip_prefix("./").unwrap_or(file);
            (!file.is_empty()).then(|| file.to_owned())
        })
        .collect()
}

pub(super) fn check(documents: &[String], index: &str) -> Vec<String> {
    check_in(DOCS, documents, index)
}

fn check_in(directory: &str, documents: &[String], index: &str) -> Vec<String> {
    let linked = linked(index);
    documents
        .iter()
        .filter(|name| name.ends_with(".md") && name.as_str() != "README.md")
        .filter(|name| !linked.contains(name.as_str()))
        .map(|name| format!("{directory}/README.md: {directory}/{name} is not linked from the index; add a row for it to the table that matches its purpose"))
        .collect()
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(INDEX) {
        return Ok(Vec::new());
    }
    let mut pages = tracked.files_in(DOCS);
    let mut failures = Vec::new();
    for section in SECTIONS.iter().copied().chain(["guide"]) {
        let directory = format!("{DOCS}/{section}");
        if !tracked.is_dir(&directory) {
            continue;
        }
        pages.push(format!("{section}/README.md"));
        let index = format!("{directory}/README.md");
        if !tracked.is_file(&index) {
            failures.push(format!("{index} is missing"));
        } else {
            failures.extend(check_in(
                &directory,
                &tracked.files_in(&directory),
                &read(root, &index)?,
            ));
        }
    }
    failures.extend(check(&pages, &read(root, INDEX)?));
    Ok(failures)
}
