//! 读者从 `docs/README.md` 找文档：`docs/` 下没登记的文档只能经别处的链接偶然找到，接手维护时会被漏读。

use super::markdown::options;
use super::{read, Tracked};
use anyhow::Result;
use pulldown_cmark::{Event, Parser, Tag};
use std::collections::BTreeSet;
use std::path::Path;

pub(super) const INDEX: &str = "docs/README.md";
const DOCS: &str = "docs";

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
            (!file.is_empty() && !file.contains('/')).then(|| file.to_owned())
        })
        .collect()
}

pub(super) fn check(documents: &[String], index: &str) -> Vec<String> {
    let linked = linked(index);
    documents
        .iter()
        .filter(|name| name.ends_with(".md") && name.as_str() != "README.md")
        .filter(|name| !linked.contains(name.as_str()))
        .map(|name| format!("{INDEX}: {DOCS}/{name} is not linked from the index; add a row for it to the table that matches its purpose"))
        .collect()
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(INDEX) {
        return Ok(Vec::new());
    }
    Ok(check(&tracked.files_in(DOCS), &read(root, INDEX)?))
}
