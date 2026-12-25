//! 预检报告的 `cluster_consistent:` 行只覆盖 `config_section!` 或 `#[config(cluster_consistent)]` 登记过的键。CONFIGURATION 写明「集群内必须一致」
//! 的键必须已登记，「集群一致键」一节的表格必须与代码登记的集合逐项相同，运维才能照表核对指纹。

use super::markdown::outline;
use super::{Tracked, read, sources};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

pub const CONFIGURATION: &str = "docs/reference/CONFIGURATION.md";
const SECTION: &str = "集群一致键";
const CONSISTENT: &[&str] = &[
    "集群内必须一致",
    "集群内各进程必须一致",
    "集群内各实例必须一致",
];
const MACRO: &str = "config_section!(";
const DERIVE: &str = "#[config(";
const NAMESPACE: &str = "const NAMESPACE: &'static str = \"";
const NAMESPACE_ARGUMENT: &str = "namespace = \"";
const STRUCT: &str = "struct ";

/// 一个源文件里登记的键，写成 `<namespace>.<key>`。`config_section!` 的 namespace 取同文件唯一的
/// `const NAMESPACE`；`#[derive(ConfigSection)]` 的取 struct 上的 `#[config(namespace)]`，缺省按类型名派生。
pub fn registered(path: &str, source: &str) -> Result<Vec<String>, String> {
    let code: String = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .map(|line| format!("{line}\n"))
        .collect();
    let mut registered = Vec::new();
    let keys = listed(&code, MACRO, ");");
    if !keys.is_empty() {
        let namespaces: Vec<&str> = code
            .match_indices(NAMESPACE)
            .filter_map(|(at, _)| code[at + NAMESPACE.len()..].split('"').next())
            .collect();
        let [namespace] = namespaces.as_slice() else {
            return Err(format!(
                "{path}: registers cluster_consistent keys {keys:?} but has {} `const NAMESPACE` definitions; keep the section and its config_section! in one file",
                namespaces.len()
            ));
        };
        registered.extend(qualified(namespace, keys));
    }
    let segments: Vec<&str> = code.split(STRUCT).collect();
    for pair in segments.windows(2) {
        let (attributes, declaration) = (pair[0], pair[1]);
        let keys = listed(attributes, DERIVE, ")]");
        if keys.is_empty() {
            continue;
        }
        let explicit = attributes
            .rmatch_indices(NAMESPACE_ARGUMENT)
            .next()
            .and_then(|(at, _)| {
                attributes[at + NAMESPACE_ARGUMENT.len()..]
                    .split('"')
                    .next()
            });
        let namespace = match explicit {
            Some(namespace) => namespace.to_owned(),
            None => default_namespace(declaration),
        };
        registered.extend(qualified(&namespace, keys));
    }
    Ok(registered)
}

fn listed(code: &str, opening: &str, closing: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for (start, _) in code.match_indices(opening) {
        let arguments = &code[start + opening.len()..];
        let arguments = &arguments[..arguments.find(closing).unwrap_or(arguments.len())];
        if let Some((_, list)) = arguments.split_once("cluster_consistent") {
            let list = &list[..list.find(']').unwrap_or(list.len())];
            keys.extend(list.split('"').skip(1).step_by(2).map(str::to_owned));
        }
    }
    keys
}

fn qualified(namespace: &str, keys: Vec<String>) -> impl Iterator<Item = String> + '_ {
    keys.into_iter()
        .map(move |key| format!("{namespace}.{key}"))
}

/// 与 `#[derive(ConfigSection)]` 的缺省 namespace 同一规则：去掉 `Config` 后缀后转 snake_case。
fn default_namespace(declaration: &str) -> String {
    let name: String = declaration
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let chars: Vec<char> = name
        .strip_suffix("Config")
        .unwrap_or(&name)
        .chars()
        .collect();
    let mut namespace = String::new();
    for (index, &current) in chars.iter().enumerate() {
        if current.is_ascii_uppercase() && index > 0 {
            let previous = chars[index - 1];
            let next_lower = chars.get(index + 1).is_some_and(char::is_ascii_lowercase);
            if previous.is_ascii_lowercase()
                || previous.is_ascii_digit()
                || (previous.is_ascii_uppercase() && next_lower)
            {
                namespace.push('_');
            }
        }
        namespace.push(current.to_ascii_lowercase());
    }
    namespace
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

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    let mut keys = BTreeSet::new();
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        match registered(path, &read(root, path)?) {
            Ok(found) => keys.extend(found),
            Err(problem) => failures.push(problem),
        }
    }
    failures.extend(check(&read(root, CONFIGURATION)?, &keys));
    Ok(failures)
}
