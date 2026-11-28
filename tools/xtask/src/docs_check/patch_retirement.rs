//! 补丁与退场标记扫描：非历史文档不得出现退场的编译期标记常量或已删除的 `third_party/<名>` 目录；根 `Cargo.toml` 无补丁表时不得提及补丁表。

use super::{patches, read, Tracked};
use anyhow::Result;
use std::path::Path;

pub(super) const HISTORY: &[&str] = &["CHANGELOG.md"];
const RETIRED_MARKER: &str = "REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML";
pub(super) const PATCH_TERMS: &[&str] = &["[patch.crates-io]", "补丁表", "patch table"];
pub(super) const RENAMED_COPIES: &[&str] = &["chitchat", "fred", "sea-orm", "sea-orm-migration"];

pub(super) fn is_history(path: &str) -> bool {
    HISTORY.iter().any(|history| path.starts_with(history))
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let patched = patches::has_patch_table(&read(root, patches::MANIFEST)?);
    let documents = tracked
        .markdown()
        .filter(|document| !is_history(document))
        .map(|document| Ok((document.to_owned(), read(root, document)?)))
        .collect::<Result<Vec<_>>>()?;
    let removed: Vec<&str> = RENAMED_COPIES
        .iter()
        .copied()
        .filter(|name| !tracked.is_dir(&format!("third_party/{name}")))
        .collect();
    Ok(check(patched, &removed, &documents))
}

pub(super) fn check(
    patched: bool,
    removed: &[&str],
    documents: &[(String, String)],
) -> Vec<String> {
    let mut retired: Vec<(String, String, bool)> = vec![(
        RETIRED_MARKER.to_owned(),
        "the compile-time patch-guard constant has been retired".to_owned(),
        true,
    )];
    if !patched {
        retired.extend(PATCH_TERMS.iter().map(|term| {
            (
                (*term).to_owned(),
                "the root Cargo.toml has no [patch.crates-io]".to_owned(),
                false,
            )
        }));
    }
    for name in removed {
        let reason = format!("third_party/{name} no longer exists");
        retired.push((format!("kxed-{name}"), reason.clone(), false));
        retired.push((format!("third_party/{name}"), reason, false));
    }
    let mut failures = Vec::new();
    for (document, source) in documents {
        for (index, line) in source.lines().enumerate() {
            let lowered = line.to_ascii_lowercase();
            for (term, reason, check_notes_too) in &retired {
                if !*check_notes_too && document == patches::NOTES {
                    continue;
                }
                if lowered.contains(&term.to_ascii_lowercase()) {
                    failures.push(format!(
                        "{document}:{}: mentions `{term}` but {reason}",
                        index + 1
                    ));
                }
            }
        }
    }
    failures
}
