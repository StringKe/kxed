//! 补丁退场时，散在教程、译文与部署文档里的补丁说明要一并删掉；手写清单总会漏，所以按代码现状扫描
//! 全部 Markdown：没有 `[patch.crates-io]` 时不得再提补丁表，不再引用编译期标记时不得再出现标记名，
//! 改名副本目录删掉后不得再出现 `kxed-<名>` 或 `third_party/<名>`。

use super::{patch_markers, patches, read, sources, Tracked};
use crate::readme_consumer::PATCH_MARKER;
use anyhow::Result;
use std::path::Path;

/// 按时间记录当时事实的文档，补丁退场后照旧保留原文。
pub(super) const HISTORY: &[&str] = &["CHANGELOG.md", "docs/UPGRADING.md", "docs/verification/"];
pub(super) const PATCH_TERMS: &[&str] = &["[patch.crates-io]", "补丁表", "patch table"];
/// 改名 path 依赖的副本；名字写死是因为目录删掉后已无处可推导。
pub(super) const RENAMED_COPIES: &[&str] = &["chitchat", "fred"];

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let patched = patches::has_patch_table(&read(root, patches::MANIFEST)?);
    let mut marked = false;
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        if patch_markers::references(&read(root, path)?) {
            marked = true;
            break;
        }
    }
    // 补丁说明本身写着退场步骤，最后一个补丁退场前一直要提到补丁表与标记名。
    let documents = tracked
        .markdown()
        .filter(|document| *document != patch_markers::README)
        .filter(|document| !HISTORY.iter().any(|history| document.starts_with(history)))
        .map(|document| Ok((document.to_owned(), read(root, document)?)))
        .collect::<Result<Vec<_>>>()?;
    let removed: Vec<&str> = RENAMED_COPIES
        .iter()
        .copied()
        .filter(|name| !tracked.is_dir(&format!("third_party/{name}")))
        .collect();
    Ok(check(patched, marked, &removed, &documents))
}

/// `patched`：根 manifest 有补丁表；`marked`：有生产源码引用编译期标记；`removed`：目录已删的改名副本。
pub(super) fn check(
    patched: bool,
    marked: bool,
    removed: &[&str],
    documents: &[(String, String)],
) -> Vec<String> {
    let mut retired: Vec<(String, String)> = Vec::new();
    if !patched {
        retired.extend(PATCH_TERMS.iter().map(|term| {
            (
                (*term).to_owned(),
                "the root Cargo.toml has no [patch.crates-io]".to_owned(),
            )
        }));
    }
    if !marked {
        retired.push((
            PATCH_MARKER.to_owned(),
            "no production source references it".to_owned(),
        ));
    }
    for name in removed {
        let reason = format!("third_party/{name} no longer exists");
        retired.push((format!("kxed-{name}"), reason.clone()));
        retired.push((format!("third_party/{name}"), reason));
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
