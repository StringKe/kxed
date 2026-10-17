//! 验收记录按批手工补进 `docs/verification/README.md` 的索引，故障矩阵的格子同样手工改；漏一行时读者从索引找不到记录，
//! 或从矩阵追证据时落到不存在的文件。每份记录都要被索引以同目录相对链接引用，矩阵链到的记录都要存在。

use super::fault_matrix::MATRIX;
use super::links::outline;
use super::verification_unknowns::DIRECTORY;
use super::{read, Tracked};
use anyhow::Result;
use percent_encoding::percent_decode_str;
use std::collections::BTreeSet;
use std::path::Path;

pub const INDEX: &str = "docs/verification/README.md";
const README: &str = "README.md";
/// 矩阵在 `docs/` 下，链到记录时写成这个前缀。
const FROM_DOCS: &str = "verification/";

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let records: BTreeSet<String> = tracked
        .files_in(DIRECTORY)
        .into_iter()
        .filter(|name| name.ends_with(".md") && name != README)
        .collect();
    let mut failures = Vec::new();
    if tracked.is_file(INDEX) {
        failures.extend(unindexed(&read(root, INDEX)?, &records));
    }
    if tracked.is_file(MATRIX) {
        failures.extend(missing(&read(root, MATRIX)?, &records));
    }
    Ok(failures)
}

/// 没有被索引链接的记录。
pub fn unindexed(index: &str, records: &BTreeSet<String>) -> Vec<String> {
    let linked: BTreeSet<String> = outline(index)
        .links
        .iter()
        .map(|link| file_of(&link.target))
        .filter(|file| !file.contains('/'))
        .collect();
    records
        .iter()
        .filter(|name| !linked.contains(name.as_str()))
        .map(|name| format!("{INDEX}: {DIRECTORY}/{name} is not linked from the index; add a row for it under the section of its kind"))
        .collect()
}

/// 故障矩阵链到的、不在 `docs/verification/` 下的记录。
pub fn missing(matrix: &str, records: &BTreeSet<String>) -> Vec<String> {
    outline(matrix)
        .links
        .iter()
        .filter_map(|link| {
            let file = file_of(&link.target);
            let name = file.strip_prefix(FROM_DOCS)?;
            (!records.contains(name)).then(|| {
                format!(
                    "{MATRIX}:{}: links `{file}`, which is not a record under {DIRECTORY}",
                    link.line
                )
            })
        })
        .collect()
}

/// 链接目标去掉锚点、`./` 与百分号编码后的路径。
fn file_of(target: &str) -> String {
    let path = target.trim().split('#').next().unwrap_or_default();
    let path = path.strip_prefix("./").unwrap_or(path);
    percent_decode_str(path).decode_utf8_lossy().into_owned()
}
