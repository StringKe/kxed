//! `docs/RELEASING.md` 的可发布 crate 数与补传顺序表按 manifest 重算：每个可发布 crate 排在它全部 workspace 依赖
//! （normal、optional、dev 与 build，含 target 专属段）所在行的下一行，没有 workspace 依赖的排第 1 行。
//! 第 0 行是 `third_party/` 的补丁副本，不在 workspace 里，不参与比对；副本删掉后的残留由 `patch_retirement` 报出。

use super::{read, Tracked};
use crate::manifest_check::version::LAYER_ZERO_DIRS;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use toml::{Table, Value};

pub(super) const RELEASING: &str = "docs/RELEASING.md";
const CRATE_ROOTS: &[&str] = &["crates/", "capabilities/", "plugins/"];
const SECTIONS: &[&str] = &["dependencies", "dev-dependencies", "build-dependencies"];
const COUNT_PREFIX: &str = "没有 `publish = false` 的 ";
const COUNT_SUFFIX: &str = " 个 crate";

type Graph = BTreeMap<String, BTreeSet<String>>;

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(RELEASING) {
        return Ok(Vec::new());
    }
    let mut manifests = Vec::new();
    for path in tracked.files().filter(|path| is_crate_manifest(path)) {
        manifests.push((path.to_owned(), read(root, path)?));
    }
    Ok(check(&read(root, RELEASING)?, &manifests))
}

fn is_crate_manifest(path: &str) -> bool {
    path.ends_with("/Cargo.toml") && CRATE_ROOTS.iter().any(|prefix| path.starts_with(prefix))
}

pub(super) fn check(releasing: &str, manifests: &[(String, String)]) -> Vec<String> {
    let graph = match graph(manifests) {
        Ok(graph) => graph,
        Err(failures) => return failures,
    };
    let mut expected = BTreeMap::new();
    for name in graph.keys() {
        if let Err(cycle) = layer(name, &graph, &mut expected, &mut Vec::new()) {
            return vec![format!("{RELEASING}: workspace dependency cycle {cycle}")];
        }
    }
    let listed = rows(releasing);
    let mut failures = Vec::new();
    match stated_count(releasing) {
        Some((line, count)) if count != expected.len() => failures.push(format!(
            "{RELEASING}:{line}: states {count} publishable crates but the workspace has {}",
            expected.len()
        )),
        Some(_) => {}
        None => failures.push(format!(
            "{RELEASING}: missing the publishable crate count sentence `{COUNT_PREFIX}N{COUNT_SUFFIX}`"
        )),
    }
    for (name, row) in &expected {
        match listed.get(name.as_str()) {
            Some((line, found)) if found != row => failures.push(format!(
                "{RELEASING}:{line}: `{name}` is in row {found} but its workspace dependencies put it in row {row}"
            )),
            Some(_) => {}
            None => failures.push(format!(
                "{RELEASING}: the publish order table omits `{name}` (row {row})"
            )),
        }
    }
    let expected_layer_zero: BTreeSet<&str> =
        LAYER_ZERO_DIRS.iter().map(|(name, _)| *name).collect();
    for name in &expected_layer_zero {
        match listed.get(name) {
            Some((line, found)) if *found != 0 => failures.push(format!(
                "{RELEASING}:{line}: `{name}` is in row {found} but belongs in layer 0"
            )),
            Some(_) => {}
            None => failures.push(format!(
                "{RELEASING}: the publish order table omits layer-0 crate `{name}` (row 0)"
            )),
        }
    }
    for (name, (line, row)) in &listed {
        if *row == 0 && !expected_layer_zero.contains(name) {
            failures.push(format!(
                "{RELEASING}:{line}: `{name}` is not a layer-0 third_party crate"
            ));
        } else if *row != 0 && !expected.contains_key(*name) {
            failures.push(format!(
                "{RELEASING}:{line}: `{name}` is not a publishable workspace crate"
            ));
        }
    }
    failures
}

/// 可发布 crate 名 -> 它依赖的其他可发布 workspace crate。
fn graph(manifests: &[(String, String)]) -> Result<Graph, Vec<String>> {
    let mut packages = Vec::new();
    let mut failures = Vec::new();
    for (path, source) in manifests {
        let table = match source.parse::<Table>() {
            Ok(table) => table,
            Err(error) => {
                failures.push(format!("{path} does not parse: {error}"));
                continue;
            }
        };
        let package = table.get("package");
        let publish = package.and_then(|package| package.get("publish"));
        let name = package
            .and_then(|package| package.get("name"))
            .and_then(Value::as_str);
        if let (Some(name), false) = (name, publish == Some(&Value::Boolean(false))) {
            packages.push((name.to_owned(), dependencies(&table)));
        }
    }
    if !failures.is_empty() {
        return Err(failures);
    }
    let names: BTreeSet<String> = packages.iter().map(|(name, _)| name.clone()).collect();
    let mut graph = Graph::new();
    for (name, dependencies) in packages {
        let internal: BTreeSet<String> = dependencies
            .into_iter()
            .filter(|dependency| names.contains(dependency) && *dependency != name)
            .collect();
        graph.insert(name, internal);
    }
    Ok(graph)
}

/// 依赖表里的 package 名：改名依赖取 `package` 键。
fn dependencies(table: &Table) -> BTreeSet<String> {
    let mut scopes = vec![table];
    if let Some(targets) = table.get("target").and_then(Value::as_table) {
        scopes.extend(targets.values().filter_map(Value::as_table));
    }
    let mut names = BTreeSet::new();
    for scope in scopes {
        for section in SECTIONS {
            let Some(entries) = scope.get(*section).and_then(Value::as_table) else {
                continue;
            };
            for (key, value) in entries {
                let renamed = value.get("package").and_then(Value::as_str);
                names.insert(renamed.unwrap_or(key.as_str()).to_owned());
            }
        }
    }
    names
}

fn layer(
    name: &str,
    graph: &Graph,
    memo: &mut BTreeMap<String, usize>,
    path: &mut Vec<String>,
) -> Result<usize, String> {
    if let Some(row) = memo.get(name) {
        return Ok(*row);
    }
    if path.iter().any(|visiting| visiting == name) {
        return Err(format!("{} -> {name}", path.join(" -> ")));
    }
    path.push(name.to_owned());
    let mut row = 1;
    for dependency in graph.get(name).into_iter().flatten() {
        row = row.max(layer(dependency, graph, memo, path)? + 1);
    }
    path.pop();
    memo.insert(name.to_owned(), row);
    Ok(row)
}

/// 「没有 `publish = false` 的 N 个 crate」里的 （行号, N）。
fn stated_count(releasing: &str) -> Option<(usize, usize)> {
    releasing.lines().enumerate().find_map(|(index, line)| {
        let rest = line.split_once(COUNT_PREFIX)?.1;
        let count = rest.split_once(COUNT_SUFFIX)?.0.trim().parse().ok()?;
        Some((index + 1, count))
    })
}

/// 「| 顺序 | crate |」表里每个反引号 crate 名 -> （行号, 顺序）。
fn rows(releasing: &str) -> BTreeMap<&str, (usize, usize)> {
    let mut listed = BTreeMap::new();
    for (index, line) in releasing.lines().enumerate() {
        let Some(cells) = line.trim().strip_prefix('|') else {
            continue;
        };
        let mut cells = cells.split('|');
        let Some(row) = cells.next().and_then(|cell| cell.trim().parse().ok()) else {
            continue;
        };
        let names = cells
            .next()
            .unwrap_or_default()
            .split('`')
            .skip(1)
            .step_by(2);
        for name in names.filter(|name| name.starts_with("kxed")) {
            listed.insert(name, (index + 1, row));
        }
    }
    listed
}
