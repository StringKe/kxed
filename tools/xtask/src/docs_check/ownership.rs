//! `docs/maintainers/WRITING.md` 的「细节登记」表把容易被抄走的细节句与常量登记到唯一的主参考：
//! 识别文本只能在主参考里出现，别处的散文与表格要改成链接。代码块里的出现不算。

use super::links::Anchors;
use super::markdown::outline;
use super::{Tracked, join, read, repetition};
use anyhow::Result;
use std::path::Path;

pub(super) const README: &str = "docs/maintainers/WRITING.md";
const HEAD: [&str; 3] = ["细节", "识别文本", "主参考"];

pub(super) struct Entry {
    pub line: usize,
    pub texts: Vec<String>,
    /// 表格里写的主参考，例如 `SPEC.md#71-封闭类型和声明`。
    pub reference: String,
    pub owner: String,
    pub anchor: Option<String>,
}

/// 解析登记表；表缺失或某行写法不对时返回失败说明。
pub(super) fn entries(readme: &str) -> (Vec<Entry>, Vec<String>) {
    let mut failures = Vec::new();
    let Some(table) = outline(readme).tables.into_iter().find(|table| {
        table.head.len() == HEAD.len()
            && table
                .head
                .iter()
                .zip(HEAD)
                .all(|(cell, name)| cell.text.trim() == name)
    }) else {
        failures.push(format!("{README} has no `| 细节 | 识别文本 | 主参考 |` table; add it under `## 细节归属` to register which document owns each detail"));
        return (Vec::new(), failures);
    };
    let mut found = Vec::new();
    for row in table.rows {
        let [_, texts, owner] = &row.cells[..] else {
            failures.push(format!(
                "{README}:{}: a registry row needs exactly three cells",
                row.line
            ));
            continue;
        };
        let Some(reference) = owner.code.first() else {
            failures.push(format!(
                "{README}:{}: write the 主参考 cell as inline code such as `SPEC.md#锚点`",
                row.line
            ));
            continue;
        };
        if texts.code.is_empty() {
            failures.push(format!(
                "{README}:{}: write each 识别文本 as inline code separated by 、",
                row.line
            ));
            continue;
        }
        let (path, anchor) = match reference.split_once('#') {
            Some((path, anchor)) => (path, Some(anchor.to_owned())),
            None => (reference.as_str(), None),
        };
        let Some(owner) = join("docs/maintainers", path) else {
            failures.push(format!(
                "{README}:{}: `{reference}` leaves the repository",
                row.line
            ));
            continue;
        };
        found.push(Entry {
            line: row.line,
            texts: texts.code.clone(),
            reference: reference.clone(),
            owner,
            anchor,
        });
    }
    (found, failures)
}

/// 主参考存在、锚点可解析且仍写着识别文本，否则登记已过期。
fn stale(
    root: &Path,
    tracked: &Tracked,
    entry: &Entry,
    anchors: &mut Anchors,
) -> Result<Vec<String>> {
    let at = format!("{README}:{}", entry.line);
    if !tracked.is_file(&entry.owner) {
        return Ok(vec![format!(
            "{at}: owner `{}` does not exist",
            entry.reference
        )]);
    }
    let mut failures = Vec::new();
    if let Some(anchor) = &entry.anchor {
        if !anchors.contains(root, &entry.owner, anchor)? {
            failures.push(format!("{at}: {} has no heading `{anchor}`", entry.owner));
        }
    }
    let source = read(root, &entry.owner)?;
    for text in entry
        .texts
        .iter()
        .filter(|text| !source.contains(text.as_str()))
    {
        failures.push(format!(
            "{at}: `{text}` no longer appears in its owner {}; update or remove the registration",
            entry.owner
        ));
    }
    Ok(failures)
}

/// 主参考与登记表之外，代码块以外的每一行都不能出现识别文本。
pub(super) fn outside(entries: &[Entry], documents: &[(String, String)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (document, source) in documents {
        if document == README {
            continue;
        }
        let mut fenced = false;
        for (index, line) in source.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                fenced = !fenced;
                continue;
            }
            if fenced {
                continue;
            }
            for entry in entries.iter().filter(|entry| entry.owner != *document) {
                for text in entry
                    .texts
                    .iter()
                    .filter(|text| line.contains(text.as_str()))
                {
                    let mut reference = entry.owner.clone();
                    if let Some(anchor) = &entry.anchor {
                        reference.push('#');
                        reference.push_str(anchor);
                    }
                    failures.push(format!("{document}:{}: `{text}` is owned by {reference}; replace the detail with a link to {reference}", index + 1));
                }
            }
        }
    }
    failures
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let (entries, mut failures) = entries(&read(root, README)?);
    let mut anchors = Anchors::default();
    for entry in &entries {
        failures.extend(stale(root, tracked, entry, &mut anchors)?);
    }
    let documents = tracked
        .markdown()
        .filter(|document| repetition::scanned(document))
        .map(|document| Ok((document.to_owned(), read(root, document)?)))
        .collect::<Result<Vec<_>>>()?;
    failures.extend(outside(&entries, &documents));
    Ok(failures)
}
