//! UPGRADING 按轮次追加，同一条迁移容易被后一轮再写一行；读者会对同一处代码照两行各改一次，或者以为是两处改动。
//! 同一个 `##` 小节里，两行的改动列写到同一个已删名字、迁移列又一字不差时，就是重复的一行。
//! 同一个旧名在不同表面上的改动（Rust 字段与 `/stat` 键、配置键与运行期字段）迁移写法不同，各占一行是对的。

use super::markdown::outline;
use super::removed_names::Matcher;
use super::upgrading::UPGRADING;
use std::collections::BTreeMap;

const MIGRATION: &str = "迁移";

/// 表头末列是「迁移」的表格，它前一列是改动；同一小节的这些表格合在一起比较。
pub(super) fn check(source: &str, matcher: &Matcher) -> Vec<String> {
    let outline = outline(source);
    let mut seen: BTreeMap<(usize, &str, String), usize> = BTreeMap::new();
    let mut failures = Vec::new();
    for table in &outline.tables {
        let Some(last) = table.head.last() else {
            continue;
        };
        if table.head.len() < 2 || last.text.trim() != MIGRATION {
            continue;
        }
        let column = table.head.len() - 2;
        for row in &table.rows {
            let Some((section, title)) = outline
                .headings
                .iter()
                .enumerate()
                .rev()
                .find(|(_, heading)| heading.level == 2 && heading.line < row.line)
                .map(|(index, heading)| (index, heading.text.trim()))
            else {
                continue;
            };
            let (Some(change), Some(migration)) = (row.cells.get(column), row.cells.last()) else {
                continue;
            };
            let migration = migration.text.trim().to_owned();
            for (name, _) in matcher.found(&change.text) {
                match seen.get(&(section, name, migration.clone())) {
                    Some(first) => failures.push(format!("{UPGRADING}:{}: section `{title}` repeats the migration of `{name}` from line {first} with the same {MIGRATION} cell; keep one row", row.line)),
                    None => {
                        seen.insert((section, name, migration.clone()), row.line);
                    }
                }
            }
        }
    }
    failures
}
