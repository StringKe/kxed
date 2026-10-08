//! 预检报告的 `cluster_consistent:` 行只覆盖 `config_section!` 登记过的键。CONFIGURATION 写明「集群内必须一致」
//! 的键必须已登记，「集群一致键」一节的表格必须与代码登记的集合逐项相同，运维才能照表核对指纹。

use super::markdown::outline;
use std::collections::BTreeSet;

pub const CONFIGURATION: &str = "docs/CONFIGURATION.md";
const SECTION: &str = "集群一致键";
const CONSISTENT: &[&str] = &["集群内必须一致", "集群内各进程必须一致"];
const MACRO: &str = "config_section!(";
const NAMESPACE: &str = "const NAMESPACE: &'static str = \"";

/// 一个源文件里登记的键，写成 `<namespace>.<key>`；namespace 取同文件唯一的 `const NAMESPACE`。
pub fn registered(path: &str, source: &str) -> Result<Vec<String>, String> {
    let code: String = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .map(|line| format!("{line}\n"))
        .collect();
    let mut keys = Vec::new();
    for (start, _) in code.match_indices(MACRO) {
        let arguments = &code[start + MACRO.len()..];
        let arguments = &arguments[..arguments.find(");").unwrap_or(arguments.len())];
        if let Some((_, list)) = arguments.split_once("cluster_consistent") {
            let list = &list[..list.find(']').unwrap_or(list.len())];
            keys.extend(list.split('"').skip(1).step_by(2).map(str::to_owned));
        }
    }
    if keys.is_empty() {
        return Ok(keys);
    }
    let namespaces: Vec<&str> = code
        .match_indices(NAMESPACE)
        .filter_map(|(at, _)| code[at + NAMESPACE.len()..].split('"').next())
        .collect();
    let [namespace] = namespaces.as_slice() else {
        return Err(format!("{path}: registers cluster_consistent keys {keys:?} but has {} `const NAMESPACE` definitions; keep the section and its config_section! in one file", namespaces.len()));
    };
    Ok(keys
        .into_iter()
        .map(|key| format!("{namespace}.{key}"))
        .collect())
}

pub fn check(source: &str, registered: &BTreeSet<String>) -> Vec<String> {
    let mut failures = Vec::new();
    let outline = outline(source);
    let section = outline
        .tables
        .iter()
        .find(|table| table.section.trim() == SECTION);
    match section.and_then(|table| Some((table.rows.first()?.line, table))) {
        None => failures.push(format!("{CONFIGURATION}: has no table under a `{SECTION}` heading listing the registered cluster_consistent keys")),
        Some((line, table)) => {
            let listed: BTreeSet<String> = table
                .rows
                .iter()
                .filter_map(|row| row.cells.first())
                .flat_map(|cell| cell.code.iter().cloned())
                .collect();
            for key in registered.difference(&listed) {
                failures.push(format!("{CONFIGURATION}:{line}: `{key}` is registered as cluster_consistent but missing from the {SECTION} table"));
            }
            for key in listed.difference(registered) {
                failures.push(format!("{CONFIGURATION}:{line}: `{key}` is in the {SECTION} table but no config_section! registers it as cluster_consistent"));
            }
        }
    }
    for table in outline.tables {
        for row in table.rows {
            let consistent = row
                .cells
                .iter()
                .any(|cell| CONSISTENT.iter().any(|phrase| cell.text.contains(phrase)));
            let Some(first) = row.cells.first().filter(|_| consistent) else {
                continue;
            };
            for key in first.code.iter().filter(|key| !registered.contains(*key)) {
                failures.push(format!("{CONFIGURATION}:{}: `{key}` is documented as cluster-wide consistent but no config_section! registers it, so the config check fingerprint misses drift", row.line));
            }
        }
    }
    failures
}
