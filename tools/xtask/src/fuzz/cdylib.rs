//! `cargo fuzz` 给依赖也加 sancov 插桩，依赖的 lib 另产出 cdylib 时链接缺 libFuzzer 运行时符号，全部 target 编译失败；
//! `cargo check` 不链接，发现不了。这里按本机平台的依赖图核对：fuzz target 的普通依赖里不能有声明 cdylib 的 lib。

use super::{MANIFEST, PACKAGE};
use crate::support;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

pub(super) fn check(root: &Path) -> Result<()> {
    let host = host_triple(root)?;
    let mut command = Command::new("cargo");
    command.current_dir(root).args([
        "metadata",
        "--locked",
        "--format-version",
        "1",
        "--manifest-path",
        MANIFEST,
        "--filter-platform",
        host.as_str(),
    ]);
    let output = support::output(&mut command)?;
    let metadata: Value =
        serde_json::from_slice(&output.stdout).context("invalid cargo metadata")?;
    let offenders = cdylib_dependencies(&metadata)?;
    if !offenders.is_empty() {
        bail!(
            "{MANIFEST} depends on packages whose lib also builds a cdylib, which fails to link under cargo fuzz instrumentation; turn off the feature that pulls them in:\n  {}",
            offenders.join("\n  ")
        );
    }
    println!("no fuzz dependency on {host} builds a cdylib");
    Ok(())
}

fn host_triple(root: &Path) -> Result<String> {
    let output = support::output(Command::new("rustc").current_dir(root).arg("-vV"))?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .context("rustc -vV printed no host triple")
}

/// 从 `kxed-fuzz` 沿普通依赖边（`dep_kinds` 里 `kind` 为 null）走完 resolve 图；构建依赖跑在 host 上，不插桩。
pub(super) fn cdylib_dependencies(metadata: &Value) -> Result<Vec<String>> {
    let packages = metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?;
    let root = packages
        .iter()
        .find(|package| package["name"] == PACKAGE)
        .and_then(|package| package["id"].as_str())
        .with_context(|| format!("{MANIFEST} does not define package {PACKAGE}"))?;
    let mut edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for node in metadata["resolve"]["nodes"]
        .as_array()
        .context("cargo metadata omitted resolve nodes")?
    {
        let id = node["id"].as_str().context("resolve node without id")?;
        let normal = node["deps"].as_array().into_iter().flatten().filter(|dep| {
            dep["dep_kinds"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind["kind"].is_null()))
        });
        edges.insert(id, normal.filter_map(|dep| dep["pkg"].as_str()).collect());
    }
    let mut reached = BTreeSet::from([root]);
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        for &next in edges.get(id).into_iter().flatten() {
            if reached.insert(next) {
                pending.push(next);
            }
        }
    }
    let mut offenders: Vec<String> = packages
        .iter()
        .filter(|package| {
            package["id"]
                .as_str()
                .is_some_and(|id| id != root && reached.contains(id))
        })
        .filter(|package| {
            package["targets"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|target| {
                    target["kind"]
                        .as_array()
                        .is_some_and(|kinds| kinds.iter().any(|kind| kind == "cdylib"))
                })
        })
        .map(|package| {
            format!(
                "{} {}",
                package["name"].as_str().unwrap_or("?"),
                package["version"].as_str().unwrap_or("?")
            )
        })
        .collect();
    offenders.sort();
    Ok(offenders)
}
