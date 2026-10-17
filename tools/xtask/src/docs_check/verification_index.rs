//! 验收记录按批手工补进 `docs/verification/README.md` 的索引，故障矩阵的格子同样手工改；漏一行时读者从索引找不到记录，
//! 或从矩阵追证据时落到不存在的文件。每份记录都要被索引以同目录相对链接引用，矩阵链到的记录都要存在，
//! 只有一列「证据」的矩阵表里，格子链到的记录之后若有更新的记录给出同一步骤的 PASS，格子要改链那一份。

use super::fault_matrix::MATRIX;
use super::links::outline;
use super::verification_unknowns::DIRECTORY;
use super::{read, Tracked};
use anyhow::Result;
use percent_encoding::percent_decode_str;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

pub const INDEX: &str = "docs/verification/README.md";
const README: &str = "README.md";
/// 矩阵在 `docs/` 下，链到记录时写成这个前缀。
const FROM_DOCS: &str = "verification/";
/// 只有这一列证据的表按步骤给结论；按后端分列的表里同一步骤的 PASS 可能只覆盖其中一个后端，不比较新旧。
const EVIDENCE: &str = "证据";
const PASS: &str = "PASS";

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let records: BTreeSet<String> = tracked
        .files_in(DIRECTORY)
        .into_iter()
        .filter(|name| name.ends_with(".md") && name != README)
        .collect();
    let mut failures = Vec::new();
    let mut index = String::new();
    if tracked.is_file(INDEX) {
        index = read(root, INDEX)?;
        failures.extend(unindexed(&index, &records));
    }
    if tracked.is_file(MATRIX) {
        let matrix = read(root, MATRIX)?;
        failures.extend(missing(&matrix, &records));
        let texts = records
            .iter()
            .map(|name| Ok((name.clone(), read(root, &format!("{DIRECTORY}/{name}"))?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        failures.extend(stale(&matrix, &index, &texts));
    }
    Ok(failures)
}

/// 证据表格子链到的记录之后，有更新的记录在首列点名同一步骤、第二列以 PASS 开头。
pub fn stale(matrix: &str, index: &str, records: &BTreeMap<String, String>) -> Vec<String> {
    let order = positions(index);
    let rows: Vec<&str> = matrix.lines().collect();
    let evidence = evidence_rows(&rows);
    let mut failures = Vec::new();
    for link in outline(matrix).links {
        let file = file_of(&link.target);
        let Some(linked) = file.strip_prefix(FROM_DOCS) else {
            continue;
        };
        if !records.contains_key(linked) || !evidence.contains(&link.line) {
            continue;
        }
        for step in steps(rows[link.line - 1]) {
            let newest = records
                .iter()
                .filter(|(name, text)| is_newer(name, linked, &order) && passes(text, step))
                .map(|(name, _)| name)
                .reduce(|newest, name| match is_newer(name, newest, &order) {
                    true => name,
                    false => newest,
                });
            if let Some(newest) = newest {
                failures.push(format!("{MATRIX}:{}: links `{file}` for `{step}`, but {DIRECTORY}/{newest} is newer and passes `{step}`; link the newest record", link.line));
            }
        }
    }
    failures
}

/// 末列表头是「证据」的表里的数据行（从 1 起的行号）。
fn evidence_rows(rows: &[&str]) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let mut checked = false;
    let mut previous_row = false;
    for (index, row) in rows.iter().enumerate() {
        let is_row = row.trim_start().starts_with('|');
        if is_row && !previous_row {
            let header = row.trim().trim_end_matches('|');
            checked = header.rsplit('|').next().map(str::trim) == Some(EVIDENCE);
        } else if is_row && checked {
            found.insert(index + 1);
        }
        previous_row = is_row;
    }
    found
}

/// 行首列行内代码里带连字符的小写词，即 xtask 步骤、轮次与编排器名，如 `fly-cluster`、`browser-regression`。
fn steps(row: &str) -> Vec<&str> {
    let first = row.split('|').nth(1).unwrap_or_default();
    first
        .split('`')
        .skip(1)
        .step_by(2)
        .flat_map(str::split_whitespace)
        .filter(|word| is_step(word))
        .collect()
}

fn is_step(word: &str) -> bool {
    let lower = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let part = |part: &str| !part.is_empty() && part.bytes().all(lower);
    word.contains('-')
        && word.starts_with(|character: char| character.is_ascii_lowercase())
        && word.split('-').all(part)
}

/// 记录里有首列点名该步骤、第二列以 PASS 开头的表格行。
fn passes(record: &str, step: &str) -> bool {
    record.lines().any(|line| {
        let Some(cells) = line.trim_start().strip_prefix('|') else {
            return false;
        };
        let mut cells = cells.split('|');
        let first = cells.next().unwrap_or_default();
        let second = cells.next().unwrap_or_default();
        first.contains(step) && second.trim_start().starts_with(PASS)
    })
}

/// 文件名开头的日期在后，或同一天里在索引中排得更靠前（索引各节新的在上）。
fn is_newer(name: &str, than: &str, order: &HashMap<String, usize>) -> bool {
    let date = |name: &str| name.get(..10).unwrap_or_default().to_owned();
    let position = |name: &str| order.get(name).copied().unwrap_or(usize::MAX);
    date(name) > date(than) || (date(name) == date(than) && position(name) < position(than))
}

/// 每份记录在索引里第一次被链接的行号。
fn positions(index: &str) -> HashMap<String, usize> {
    let mut order = HashMap::new();
    for link in outline(index).links {
        order.entry(file_of(&link.target)).or_insert(link.line);
    }
    order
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
