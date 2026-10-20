//! 故障矩阵是可靠性证据的索引：格子写成 PASS 却没有记录，或写 UNKNOWN 却找不到登记的缺口，读者会按错的结论上线。
//! UNKNOWN 必须链到已知问题表格里用 `<a id>` 标出的具体行。PASS 写出实际运行的 revision，它之后首列点名的用例文件
//! 又有提交改动时，那次运行跑的是旧用例体，证明不了当前用例，格子必须重跑改链或改成 UNKNOWN。

use super::commits::is_hash;
use super::markdown::{outline, Cell, Row};
use super::{read, Tracked};
use anyhow::Result;
use percent_encoding::percent_decode_str;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

pub const MATRIX: &str = "docs/FAULT-MATRIX.md";
pub const KNOWN_ISSUES: &str = "docs/KNOWN-ISSUES.md";
const NOT_APPLICABLE: &str = "不适用";
/// 表头以这些词开头的列描述场景，其余列是证据格。
pub const LABELS: &[&str] = &["能力", "故障", "放置"];
/// 表头含这一列的表说明故障怎么做，不是证据表。
const METHOD: &str = "做法";

/// KNOWN-ISSUES 表格单元里 `<a id>` 声明的行锚点。
pub fn row_anchors(source: &str) -> BTreeSet<String> {
    let outline = outline(source);
    let cells = outline.tables.iter().flat_map(|table| &table.rows);
    cells
        .flat_map(|row| &row.cells)
        .flat_map(|cell| cell.ids.iter().cloned())
        .collect()
}

/// `target` 是从 `docs/` 下文档写出的链接，指向 KNOWN-ISSUES 的某个行锚点时返回真。
pub fn links_a_row(target: &str, prefix: &str, rows: &BTreeSet<String>) -> bool {
    let decoded = percent_decode_str(target.trim()).decode_utf8_lossy();
    let Some((path, fragment)) = decoded.split_once('#') else {
        return false;
    };
    path == format!("{prefix}KNOWN-ISSUES.md") && rows.contains(fragment)
}

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(MATRIX) || !tracked.is_file(KNOWN_ISSUES) {
        return Ok(Vec::new());
    }
    let rows = row_anchors(&read(root, KNOWN_ISSUES)?);
    let records = |path: &str| read(root, path).ok();
    let changed = |revision: &str, paths: &[String]| changed_since(root, revision, paths);
    let cases = |name: &str| defining_files(root, name);
    let evidence = Evidence {
        records: &records,
        changed: &changed,
        cases: &cases,
    };
    Ok(check(&read(root, MATRIX)?, tracked, &rows, &evidence))
}

/// 读取 `docs/verification/` 下记录正文的函数，缺失时返回 `None`。
pub type Records<'a> = &'a dyn Fn(&str) -> Option<String>;
/// 给定 revision 与用例文件，返回其中在该 revision 之后有提交改动的文件；revision 不是提交时返回错误。
pub type Changed<'a> = &'a dyn Fn(&str, &[String]) -> Result<Vec<String>, String>;
/// 返回定义了这个用例函数的已跟踪 Rust 文件。
pub type Cases<'a> = &'a dyn Fn(&str) -> Result<Vec<String>, String>;

pub struct Evidence<'a> {
    pub records: Records<'a>,
    pub changed: Changed<'a>,
    pub cases: Cases<'a>,
}

pub fn check(
    source: &str,
    tracked: &Tracked,
    rows: &BTreeSet<String>,
    evidence: &Evidence,
) -> Vec<String> {
    let mut failures = Vec::new();
    for table in outline(source).tables {
        let heads = table.head.iter().map(|cell| cell.text.trim());
        if heads.clone().any(|head| head == METHOD) {
            continue;
        }
        let columns: Vec<usize> = heads
            .enumerate()
            .filter(|(_, head)| !LABELS.iter().any(|label| head.starts_with(label)))
            .map(|(index, _)| index)
            .collect();
        for row in &table.rows {
            for index in &columns {
                let Some(cell) = row.cells.get(*index) else {
                    continue;
                };
                let problem = verdict(cell, tracked, rows, evidence.records)
                    .or_else(|| stale(row, cell, tracked, evidence));
                if let Some(problem) = problem {
                    failures.push(format!("{MATRIX}:{}: {problem}", row.line));
                }
            }
        }
    }
    failures
}

fn verdict(
    cell: &Cell,
    tracked: &Tracked,
    rows: &BTreeSet<String>,
    records: Records,
) -> Option<String> {
    let text = cell.text.trim();
    if text == NOT_APPLICABLE {
        return None;
    }
    let target = cell.links.first().map(String::as_str).unwrap_or_default();
    if text.starts_with("PASS") {
        let path = target.split('#').next().unwrap_or_default();
        let record = path
            .strip_prefix("verification/")
            .filter(|name| *name != "README.md" && name.ends_with(".md"));
        let Some(name) =
            record.filter(|name| tracked.is_file(&format!("docs/verification/{name}")))
        else {
            return Some(format!(
                "a PASS cell must link a record under docs/verification, found `{target}`"
            ));
        };
        let revisions: Vec<&String> = cell.code.iter().filter(|code| is_hash(code)).collect();
        if revisions.is_empty() {
            return Some(format!("a PASS cell must name the revision its run used in inline code after the link, for example （`f9848c3a`）; `{target}` alone does not say which commit was tested"));
        }
        let body = records(&format!("docs/verification/{name}")).unwrap_or_default();
        if let Some(missing) = revisions.iter().find(|code| !body.contains(code.as_str())) {
            return Some(format!("a PASS cell names revision `{missing}`, which `{target}` never mentions; write the revision or code identity the record reports"));
        }
        return None;
    }
    if text.starts_with("UNKNOWN") {
        return match links_a_row(target, "", rows) {
            true => None,
            false => Some(format!("an UNKNOWN cell must link a row anchor (`<a id>` in a table cell) of {KNOWN_ISSUES}, found `{target}`")),
        };
    }
    Some(format!(
        "a cell holds `{text}`; write a linked PASS, a linked UNKNOWN or {NOT_APPLICABLE}"
    ))
}

/// 已通过格式核对的 PASS 格：首列与本格点名的用例文件在括号里第一个 revision 之后有提交改动时报告。
fn stale(row: &Row, cell: &Cell, tracked: &Tracked, evidence: &Evidence) -> Option<String> {
    if !cell.text.trim().starts_with("PASS") {
        return None;
    }
    let revision = cell.code.iter().find(|code| is_hash(code))?;
    let mut files = BTreeSet::new();
    let named = row.cells.first().into_iter().chain([cell]);
    for code in named.flat_map(|named| &named.code) {
        if tracked.is_file(code) {
            files.insert(code.clone());
        } else if code.ends_with(".rs") {
            return Some(format!("a PASS row names `{code}`, which is not a tracked file; write the case file as a path from the repository root"));
        } else if is_case_name(code) {
            match (evidence.cases)(code) {
                Ok(found) if found.is_empty() => {
                    return Some(format!("a PASS row names case `{code}`, but no tracked Rust file defines `fn {code}`; rename it in the row or write a linked UNKNOWN"));
                }
                Ok(found) => files.extend(found),
                Err(error) => {
                    return Some(format!(
                        "could not find the file that defines `{code}`: {error}"
                    ))
                }
            }
        }
    }
    if files.is_empty() {
        return None;
    }
    let files: Vec<String> = files.into_iter().collect();
    match (evidence.changed)(revision, &files) {
        Ok(changed) if changed.is_empty() => None,
        Ok(changed) => Some(format!("a PASS cell names revision `{revision}`, but `{}` changed in a later commit, so that run tested an older case body; rerun the case and link the new record, or write a linked UNKNOWN until it is rerun", changed.join("`, `"))),
        Err(error) => Some(format!("a PASS cell names revision `{revision}`, which cannot be compared with HEAD for the cases this row names: {error}")),
    }
}

/// 至少含两个下划线的蛇形标识符才当作用例函数名；轮次名、步骤名与单个词不解析。
fn is_case_name(code: &str) -> bool {
    code.matches('_').count() >= 2
        && !code.starts_with('_')
        && !code.ends_with('_')
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn changed_since(root: &Path, revision: &str, paths: &[String]) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(["diff", "--name-only", revision, "HEAD", "--"])
        .args(paths)
        .output()
        .map_err(|error| format!("could not run git diff: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let listed = String::from_utf8_lossy(&output.stdout);
    Ok(listed.lines().map(str::to_owned).collect())
}

/// `git grep` 没有匹配时以 1 退出，返回空清单，由调用方判定点名的用例不存在。
fn defining_files(root: &Path, name: &str) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "grep",
            "-l",
            "-w",
            "-e",
            &format!("fn {name}"),
            "--",
            "*.rs",
        ])
        .output()
        .map_err(|error| format!("could not run git grep: {error}"))?;
    match output.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect()),
        Some(1) => Ok(Vec::new()),
        _ => Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
    }
}
