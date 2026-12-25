//! SCALING「进程内数据的判定」表逐项对应 `ProcessLocalSurface::name` 的取值，也就是 `fabric.allow_process_local` 接受的名字；
//! 运维照这张表找共享做法，少一行就查不到启动报错指向的那一项。

use super::markdown::outline;
use std::collections::BTreeSet;

pub const SCALING: &str = "docs/how-to/SCALING.md";
pub const TOPOLOGY: &str = "crates/core/src/topology.rs";
const SECTION: &str = "进程内数据的判定";
const NAME_FN: &str = "pub const fn name(self)";

/// `name` 函数体里 `=> "..."` 的字面量，到下一个 `fn` 为止。
pub fn surfaces(source: &str) -> Result<BTreeSet<String>, String> {
    let Some(start) = source.find(NAME_FN) else {
        return Err(format!(
            "{TOPOLOGY} has no `{NAME_FN}`; update docs_check/process_local.rs to read the process-local surface names"
        ));
    };
    let body = source[start + NAME_FN.len()..]
        .lines()
        .take_while(|line| !line.contains("fn "));
    let names = body
        .filter_map(|line| line.split_once("=> \""))
        .filter_map(|(_, rest)| rest.split('"').next());
    Ok(names.map(str::to_owned).collect())
}

pub fn check(scaling: &str, topology: &str) -> Vec<String> {
    let surfaces = match surfaces(topology) {
        Ok(surfaces) => surfaces,
        Err(problem) => return vec![problem],
    };
    let outline = outline(scaling);
    let Some(table) = outline
        .tables
        .iter()
        .find(|table| table.section.trim() == SECTION)
    else {
        return vec![format!(
            "{SCALING} has no table under a `{SECTION}` heading listing the process-local surfaces"
        )];
    };
    let line = table.rows.first().map_or(0, |row| row.line);
    let listed: BTreeSet<String> = table
        .rows
        .iter()
        .filter_map(|row| row.cells.first())
        .flat_map(|cell| cell.code.iter().cloned())
        .collect();
    let missing = surfaces.difference(&listed).map(|name| format!("{SCALING}:{line}: `{name}` is a ProcessLocalSurface name in {TOPOLOGY} but has no row in the {SECTION} table"));
    let extra = listed.difference(&surfaces).map(|name| format!("{SCALING}:{line}: `{name}` is in the {SECTION} table but is not a ProcessLocalSurface name in {TOPOLOGY}"));
    missing.chain(extra).collect()
}
