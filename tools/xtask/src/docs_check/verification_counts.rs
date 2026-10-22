//! 索引每行只留 revision、主题与 PASS、FAIL、UNKNOWN 计数：计数由记录里各表第二列的状态词数出，写错或漏改都失败，明细留在记录里。
//! verify-all 运行一节只列含 gate 或 release 阶段的运行，其余局部运行各有小节。

use super::markdown::outline;
use super::verification_index::file_of;
use std::collections::BTreeMap;

/// 索引表末列的表头；表头是它的表按这一规则核对。
const COUNT_HEAD: &str = "结果计数";
const VERIFY_ALL: &str = "verify-all 运行";
const STAGES: &[&str] = &["gate", "release"];
const STATES: [&str; 3] = ["PASS", "FAIL", "UNKNOWN"];

/// 记录里各表第二列的结论：`A -> B` 取 B；只数 PASS、FAIL 与 UNKNOWN。
pub fn counts(record: &str) -> [usize; 3] {
    let mut found = [0; 3];
    for table in outline(record).tables {
        for row in &table.rows {
            let Some(cell) = row.cells.get(1) else {
                continue;
            };
            if let Some(index) =
                state(&cell.text).and_then(|word| STATES.iter().position(|known| *known == word))
            {
                found[index] += 1;
            }
        }
    }
    found
}

fn word(text: &str) -> &str {
    let text = text.trim_start();
    &text[..text
        .find(|c: char| !c.is_ascii_uppercase())
        .unwrap_or(text.len())]
}

fn state(text: &str) -> Option<&str> {
    let first = word(text);
    let rest = text.trim_start()[first.len()..].trim_start();
    let last = rest.strip_prefix("->").map_or(first, word);
    Some(last).filter(|last| !last.is_empty())
}

pub fn expected(record: &str) -> String {
    let [pass, fail, unknown] = counts(record);
    format!("PASS {pass}，FAIL {fail}，UNKNOWN {unknown}")
}

pub fn check(index: &str, records: &BTreeMap<String, String>) -> Vec<String> {
    let mut failures = Vec::new();
    for table in outline(index).tables {
        if table.head.last().map(|cell| cell.text.trim()) != Some(COUNT_HEAD) {
            continue;
        }
        for row in &table.rows {
            let linked = row.cells.first().and_then(|cell| cell.links.first());
            let Some((name, record)) = linked.and_then(|target| {
                let name = file_of(target);
                records.get(&name).map(|record| (name, record))
            }) else {
                continue;
            };
            let want = expected(record);
            let written = row
                .cells
                .last()
                .map(|cell| cell.text.trim())
                .unwrap_or_default();
            if written != want {
                failures.push(format!("docs/verification/README.md:{}: the {COUNT_HEAD} cell of `{name}` is `{written}`; write exactly `{want}`, counted from the status in the second column of the tables in that record", row.line));
            }
            let staged = outline(record)
                .headings
                .iter()
                .any(|heading| STAGES.contains(&heading.text.trim()));
            if table.section == VERIFY_ALL && !staged {
                failures.push(format!("docs/verification/README.md:{}: `{name}` has no gate or release stage, so it does not belong under `{VERIFY_ALL}`; list it in the section of its own kind", row.line));
            }
        }
    }
    failures
}
