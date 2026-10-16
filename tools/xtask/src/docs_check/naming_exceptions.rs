//! 机械命名规则只从 `tools/xtask/src/code_shape/naming/exceptions.rs` 读例外，`docs/NAMING.md` 的例外表负责说明理由；
//! 常量里登记的名字没写进例外表时失败，例外不会只存在于代码里。

use super::markdown::outline;
use super::{read, Tracked};
use crate::code_shape::naming::exceptions;
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub const NAMING: &str = "docs/NAMING.md";
const HEADING: &str = "例外表";

/// 没有 `docs/NAMING.md` 的仓库（用例里的临时仓库）不检查。
pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(NAMING) {
        return Ok(Vec::new());
    }
    Ok(check(&read(root, NAMING)?, &exceptions::names()))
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
        return vec![format!("{NAMING} has no table under a heading containing `{HEADING}`; it explains every exception the naming rules read from code_shape/naming/exceptions.rs")];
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
