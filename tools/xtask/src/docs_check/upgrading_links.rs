//! UPGRADING 按时间追加，旧小节的散文与表格会照当时的写法提到后来删掉的名字；读者从旧 rev 逐节迁移时，
//! 要能从这样的小节直接跳到给出现行写法的小节，否则会按过期写法改一遍再改回来。
//! 「迁移」列与「改后」代码块一样会被照抄，只有名字的现行小节可以在这一列写旧名（`X 改为 Y`），链接不算。

use super::removed_names::Matcher;
use super::upgrading::UPGRADING;
use std::collections::{BTreeSet, HashSet};

const MIGRATION: &str = "迁移";

/// 散文或表格（代码块以外）提到名单里的名字时，所在小节要么就是登记的现行小节，要么链接到它；
/// 「迁移」列提到时，所在小节必须就是现行小节。
pub(super) fn check(source: &str, matcher: &Matcher, current: &[(&str, &str)]) -> Vec<String> {
    let sections = sections(source);
    let titles: BTreeSet<&str> = sections.iter().map(|section| section.title).collect();
    let mut failures = Vec::new();
    let mut reported = HashSet::new();
    for section in &sections {
        for (line, text, migration) in &section.prose {
            for (name, written) in migration
                .map(|cell| matcher.found(cell))
                .unwrap_or_default()
            {
                let owner = current.iter().find(|(listed, _)| *listed == name);
                if owner.is_some_and(|(_, slug)| *slug != section.title) {
                    failures.push(format!("{UPGRADING}:{line}: section `{}` writes the removed API `{name}` in its {MIGRATION} column, which readers copy; write `{written}`", section.title));
                }
            }
            for (name, _) in matcher.found(text) {
                if !reported.insert((section.title, name)) {
                    continue;
                }
                let at = format!("{UPGRADING}:{line}: section `{}`", section.title);
                match current.iter().find(|(listed, _)| *listed == name) {
                    None => failures.push(format!("{at} mentions the removed API `{name}`, which has no current section; register it in docs_check/renames")),
                    Some((_, slug)) if !titles.contains(slug) => failures.push(format!("{at} mentions the removed API `{name}`, whose registered current section `{slug}` does not exist")),
                    Some((_, slug)) if *slug != section.title && !section.text.contains(&format!("](#{slug})")) => failures.push(format!("{at} mentions the removed API `{name}` without linking its current section; add [{slug}](#{slug})")),
                    Some(_) => {}
                }
            }
        }
    }
    failures
}

struct Section<'a> {
    title: &'a str,
    text: String,
    /// （行号, 行, 表头末列是「迁移」时这一行的末列）。
    prose: Vec<(usize, &'a str, Option<&'a str>)>,
}

fn sections(source: &str) -> Vec<Section<'_>> {
    let mut sections: Vec<Section> = Vec::new();
    let mut fenced = false;
    let mut migration_table = false;
    let mut previous_row = false;
    for (index, line) in source.lines().enumerate() {
        let fence = line.trim_start().starts_with("```");
        if !fenced {
            if let Some(title) = line.strip_prefix("## ") {
                sections.push(Section {
                    title: title.trim(),
                    text: String::new(),
                    prose: Vec::new(),
                });
                continue;
            }
        }
        let row = !fenced && line.trim_start().starts_with('|');
        let header = row && !previous_row;
        if header {
            migration_table = last_cell(line).trim() == MIGRATION;
        }
        previous_row = row;
        let separator = row
            && line
                .trim()
                .trim_matches('|')
                .trim_start()
                .starts_with("---");
        let migration = (row && !header && !separator && migration_table).then(|| last_cell(line));
        if let Some(section) = sections.last_mut() {
            section.text.push_str(line);
            section.text.push('\n');
            if !fenced && !fence {
                section.prose.push((index + 1, line, migration));
            }
        }
        if fence {
            fenced = !fenced;
        }
    }
    sections
}

/// 表格行最后一格的原文；`\|` 是格内的竖线，不算分隔。
fn last_cell(row: &str) -> &str {
    let row = row.trim_end();
    let row = row.strip_suffix('|').unwrap_or(row);
    let bytes = row.as_bytes();
    let start = (0..bytes.len())
        .rev()
        .find(|&at| bytes[at] == b'|' && (at == 0 || bytes[at - 1] != b'\\'))
        .map_or(0, |at| at + 1);
    &row[start..]
}
