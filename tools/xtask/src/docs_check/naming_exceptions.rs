//! 机械命名规则只从 `tools/xtask/src/code_shape/naming/exceptions.rs` 读例外，`docs/maintainers/NAMING.md` 的例外表负责说明理由；
//! 常量里登记的名字没写进例外表时失败，例外不会只存在于代码里。NAMING 列出的开关状态词与 `setters::STATES` 也逐词核对。

use super::markdown::outline;
use super::{Tracked, read};
use crate::code_shape::naming::{exceptions, setters};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub const NAMING: &str = "docs/maintainers/NAMING.md";
const HEADING: &str = "例外表";
/// NAMING「组件开关」里状态词清单的开头，括号里的行内代码就是 `setters::STATES`。
const STATES_LEAD: &str = "由闭包算出的状态值（";
const STATES_END: char = '）';

/// 没有 `docs/maintainers/NAMING.md` 的仓库（用例里的临时仓库）不检查。
pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(NAMING) {
        return Ok(Vec::new());
    }
    let source = read(root, NAMING)?;
    let mut failures = check(&source, &exceptions::names());
    failures.extend(states(&source, setters::STATES));
    Ok(failures)
}

/// 清单多写或漏写一个词都失败，读者照 NAMING 判断的结论与 code-shape 一致。
pub fn states(source: &str, words: &[&str]) -> Vec<String> {
    let Some((list, _)) = source
        .split_once(STATES_LEAD)
        .and_then(|(_, rest)| rest.split_once(STATES_END))
    else {
        return vec![format!(
            "{NAMING} has no `{STATES_LEAD}..{STATES_END}` list; it names every word in setters::STATES of tools/xtask/src/code_shape/naming/setters.rs"
        )];
    };
    let listed: BTreeSet<&str> = list.split('`').skip(1).step_by(2).collect();
    let expected: BTreeSet<&str> = words.iter().copied().collect();
    let missing = expected
        .difference(&listed)
        .map(|word| format!("{NAMING}: the state word `{word}` in setters::STATES is missing from the `{STATES_LEAD}..{STATES_END}` list"));
    let extra = listed
        .difference(&expected)
        .map(|word| format!("{NAMING}: `{word}` in the `{STATES_LEAD}..{STATES_END}` list is not in setters::STATES; add it there or drop it from the list"));
    missing.chain(extra).collect()
}

/// 例外表是标题含「例外表」的那一节里的表格，第一列的行内代码是例外名字。
pub fn check(source: &str, names: &[&str]) -> Vec<String> {
    let outline = outline(source);
    let tables: Vec<_> = outline
        .tables
        .iter()
        .filter(|table| table.section.contains(HEADING))
        .collect();
    if tables.is_empty() {
        return vec![format!(
            "{NAMING} has no table under a heading containing `{HEADING}`; it explains every exception the naming rules read from code_shape/naming/exceptions.rs"
        )];
    }
    let listed: BTreeSet<&str> = tables
        .iter()
        .flat_map(|table| table.rows.iter())
        .filter_map(|row| row.cells.first())
        .flat_map(|cell| cell.code.iter().map(String::as_str))
        .collect();
    names
        .iter()
        .filter(|name| !listed.contains(**name))
        .map(|name| format!("{NAMING}: the exception `{name}` in tools/xtask/src/code_shape/naming/exceptions.rs has no row in the {HEADING}; write why it is exempt"))
        .collect()
}
