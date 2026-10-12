//! 合同文档的单个散文段落有上限：一段里写进十几条规则时，读者找不到要的那一条，别的文档也没法只链接其中一条。
//! 口径与散文重复规则相同，只数字母、数字与汉字；行内代码与链接地址是对名字的引用，表格单元由细节归属约束，都不计。

use super::{patch_retirement, read, repetition, Tracked};
use anyhow::Result;
use std::path::Path;

/// 依据见 CONTRIBUTING「文档维护」。
pub(super) const LIMIT: usize = 700;
const DOCS: &str = "docs/";
/// 不在 `docs/` 下、同样承载合同的根文档。
const ROOT_CONTRACTS: &[&str] = &["SECURITY.md", "CONTRIBUTING.md"];

/// `docs/` 的直接子文档与根合同；教程分篇另有更严的上限，历史记录不改写。
pub(super) fn applies(document: &str) -> bool {
    if ROOT_CONTRACTS.contains(&document) {
        return true;
    }
    let direct = document
        .strip_prefix(DOCS)
        .is_some_and(|name| !name.contains('/'));
    direct
        && !patch_retirement::HISTORY
            .iter()
            .any(|history| document.starts_with(history))
}

pub(super) fn check(document: &str, source: &str) -> Vec<String> {
    repetition::paragraphs(source)
        .into_iter()
        .filter(|paragraph| paragraph.text.len() > LIMIT)
        .map(|paragraph| format!("{document}:{}: a prose paragraph of {} characters; keep contract paragraphs within {LIMIT} by splitting it into list items, a table or shorter paragraphs", paragraph.line, paragraph.text.len()))
        .collect()
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for document in tracked.markdown().filter(|document| applies(document)) {
        failures.extend(check(document, &read(root, document)?));
    }
    Ok(failures)
}
