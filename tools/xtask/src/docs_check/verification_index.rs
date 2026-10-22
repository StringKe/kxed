//! 验收记录按批手工补进 `docs/verification/README.md` 的索引，故障矩阵的格子同样手工改；漏一行时读者从索引找不到记录，
//! 或从矩阵追证据时落到不存在的文件。每份记录都要被索引以同目录相对链接引用，矩阵链到的记录都要存在，
//! 格子链到的记录之后若有更新的记录给出同一步骤的 PASS，证据表改链那一份，按后端分列的格子改链或写明 revision 与没重跑的原因。

use super::commits::is_hash;
use super::fault_matrix::{LABELS, MATRIX};
use super::links::outline;
use super::markdown::{self, Cell};
use super::verification_counts;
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
/// 只有这一列证据的表按步骤给结论，格子必须链最新记录。
const EVIDENCE: &str = "证据";
const PASS: &str = "PASS";
/// 后来的轮次常只跑第一个后端，其余后端的格子可以留在旧记录，但要写出那次的 revision 并链到说明原因的已知问题行。
const KNOWN_ISSUES: &str = "KNOWN-ISSUES.md#";
/// 首列写 LEAK 的行是对个别用例的复跑，不是整个步骤的运行。
const LEAK: &str = "LEAK";
/// 索引一行各单元的文字（含行内代码，不含链接地址）合计的上限；计数写法由 verification_counts 核对。
pub const ROW_LIMIT: usize = 400;
/// readme-consumer 局部运行的记录文件名后缀，及其所在小节标题里的词。
const CONSUMER_SUFFIX: &str = "-readme-consumer.md";
const CONSUMER_SECTION: &str = "readme-consumer";

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let records: BTreeSet<String> = tracked
        .files_in(DIRECTORY)
        .into_iter()
        .filter(|name| name.ends_with(".md") && name != README)
        .collect();
    let texts = records
        .iter()
        .map(|name| Ok((name.clone(), read(root, &format!("{DIRECTORY}/{name}"))?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let mut failures = Vec::new();
    let mut index = String::new();
    if tracked.is_file(INDEX) {
        index = read(root, INDEX)?;
        failures.extend(unindexed(&index, &records));
        failures.extend(long_rows(&index));
        failures.extend(misplaced_consumer_runs(&index));
        failures.extend(verification_counts::check(&index, &texts));
    }
    if tracked.is_file(MATRIX) {
        let matrix = read(root, MATRIX)?;
        failures.extend(missing(&matrix, &records));
        failures.extend(stale(&matrix, &index, &texts));
    }
    Ok(failures)
}

/// 格子链到的记录之后，有更新的记录在首列点名同一步骤、第二列以 PASS 开头。
pub fn stale(matrix: &str, index: &str, records: &BTreeMap<String, String>) -> Vec<String> {
    let order = positions(index);
    let mut failures = Vec::new();
    for table in markdown::outline(matrix).tables {
        let heads: Vec<&str> = table.head.iter().map(|cell| cell.text.trim()).collect();
        let evidence = heads.last() == Some(&EVIDENCE);
        for row in &table.rows {
            let named = row.cells.first().map(steps).unwrap_or_default();
            for (column, cell) in row.cells.iter().enumerate() {
                let head = heads.get(column).copied().unwrap_or_default();
                if !evidence && LABELS.iter().any(|label| head.starts_with(label)) {
                    continue;
                }
                for target in &cell.links {
                    let file = file_of(target);
                    let Some(linked) = file.strip_prefix(FROM_DOCS) else {
                        continue;
                    };
                    if !records.contains_key(linked) {
                        continue;
                    }
                    let newer = named
                        .iter()
                        .find_map(|step| Some((step, newest(records, linked, step, &order)?)));
                    let Some((step, record)) = newer else {
                        continue;
                    };
                    if evidence {
                        failures.push(format!("{MATRIX}:{}: links `{file}` for `{step}`, but {DIRECTORY}/{record} is newer and passes `{step}`; link the newest record", row.line));
                    } else if !pinned(cell) {
                        failures.push(format!("{MATRIX}:{}: the {head} cell links `{file}` for `{step}`, but {DIRECTORY}/{record} is newer and passes `{step}`; link it if it ran on {head}, otherwise write the linked run's revision in backticks and link the docs/KNOWN-ISSUES.md row that says why {head} was not rerun", row.line));
                    }
                }
            }
        }
    }
    failures
}

/// 在 `linked` 之后给出该步骤 PASS 的记录里最新的一份。
fn newest<'a>(
    records: &'a BTreeMap<String, String>,
    linked: &str,
    step: &str,
    order: &HashMap<String, usize>,
) -> Option<&'a String> {
    records
        .iter()
        .filter(|(name, text)| is_newer(name, linked, order) && passes(text, step))
        .map(|(name, _)| name)
        .reduce(|newest, name| match is_newer(name, newest, order) {
            true => name,
            false => newest,
        })
}

/// 同一格写出了提交哈希，并链到已知问题里的一行。
fn pinned(cell: &Cell) -> bool {
    cell.code.iter().any(|code| is_hash(code))
        && cell
            .links
            .iter()
            .any(|target| target.trim().starts_with(KNOWN_ISSUES))
}

/// 首列行内代码里带连字符的小写词，即 xtask 步骤、轮次与编排器名，如 `fly-cluster`、`browser-regression`。
fn steps(first: &Cell) -> Vec<&str> {
    first
        .code
        .iter()
        .flat_map(|code| code.split_whitespace())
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

/// 记录里有首列点名该步骤且不写 LEAK、第二列以 PASS 开头的表格行。
fn passes(record: &str, step: &str) -> bool {
    record.lines().any(|line| {
        let Some(cells) = line.trim_start().strip_prefix('|') else {
            return false;
        };
        let mut cells = cells.split('|');
        let first = cells.next().unwrap_or_default();
        let second = cells.next().unwrap_or_default();
        first.contains(step) && !first.contains(LEAK) && second.trim_start().starts_with(PASS)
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

/// 文字超过 [`ROW_LIMIT`] 的索引行。
pub fn long_rows(index: &str) -> Vec<String> {
    markdown::outline(index)
        .tables
        .iter()
        .flat_map(|table| &table.rows)
        .filter_map(|row| {
            let length: usize = row.cells.iter().map(|cell| cell.text.chars().count()).sum();
            (length > ROW_LIMIT).then(|| format!("{INDEX}:{}: an index row of {length} characters; keep rows within {ROW_LIMIT} to the revision, the topic and the PASS, FAIL and UNKNOWN counts, and leave the detail to the record", row.line))
        })
        .collect()
}

/// 不在 readme-consumer 小节里的 readme-consumer 局部运行记录。
pub fn misplaced_consumer_runs(index: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for table in markdown::outline(index).tables {
        if table.section.contains(CONSUMER_SECTION) {
            continue;
        }
        for row in &table.rows {
            let linked = row.cells.iter().flat_map(|cell| &cell.links);
            for target in linked
                .map(|target| file_of(target))
                .filter(|file| file.ends_with(CONSUMER_SUFFIX))
            {
                failures.push(format!("{INDEX}:{}: lists the readme-consumer run `{target}` under `{}`; move it to the section whose title names {CONSUMER_SECTION}", row.line, table.section));
            }
        }
    }
    failures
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
pub fn file_of(target: &str) -> String {
    let path = target.trim().split('#').next().unwrap_or_default();
    let path = path.strip_prefix("./").unwrap_or(path);
    percent_decode_str(path).decode_utf8_lossy().into_owned()
}
