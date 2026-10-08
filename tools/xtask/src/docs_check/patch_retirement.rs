//! 补丁退场时，散在教程、译文与部署文档里的补丁表和编译期标记说明要一并删掉；手写清单总会漏，
//! 所以按代码现状扫描全部 Markdown：根 manifest 没有 `[patch.crates-io]` 时不得再提补丁表，
//! 生产代码不再引用编译期标记时不得再出现标记名。

use super::{patch_markers, patches, read, sources, Tracked};
use crate::readme_consumer::PATCH_MARKER;
use anyhow::Result;
use std::path::Path;

/// 按时间记录当时事实的文档，补丁退场后照旧保留原文。
pub(super) const HISTORY: &[&str] = &["CHANGELOG.md", "docs/UPGRADING.md", "docs/verification/"];
pub(super) const PATCH_TERMS: &[&str] = &["[patch.crates-io]", "补丁表", "patch table"];

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let patched = patches::has_patch_table(&read(root, patches::MANIFEST)?);
    let mut marked = false;
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        if patch_markers::references(&read(root, path)?) {
            marked = true;
            break;
        }
    }
    let documents = tracked
        .markdown()
        .filter(|document| !HISTORY.iter().any(|history| document.starts_with(history)))
        .map(|document| Ok((document.to_owned(), read(root, document)?)))
        .collect::<Result<Vec<_>>>()?;
    Ok(check(patched, marked, &documents))
}

/// `patched`：根 manifest 有补丁表；`marked`：有生产源码引用编译期标记。
pub(super) fn check(patched: bool, marked: bool, documents: &[(String, String)]) -> Vec<String> {
    let mut retired: Vec<(&str, &str)> = Vec::new();
    if !patched {
        retired.extend(
            PATCH_TERMS
                .iter()
                .map(|term| (*term, "the root Cargo.toml has no [patch.crates-io]")),
        );
    }
    if !marked {
        retired.push((PATCH_MARKER, "no production source references it"));
    }
    let mut failures = Vec::new();
    for (document, source) in documents {
        for (index, line) in source.lines().enumerate() {
            let lowered = line.to_ascii_lowercase();
            for (term, reason) in &retired {
                if lowered.contains(&term.to_ascii_lowercase()) {
                    failures.push(format!(
                        "{document}:{}: mentions `{term}` but {reason}; follow the removal steps in third_party/README.md",
                        index + 1
                    ));
                }
            }
        }
    }
    failures
}
