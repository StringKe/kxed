//! `third_party/README.md` 列出引用 sqlx-core 编译期标记的 crate，删除补丁时按这份清单删引用；
//! 清单与生产代码里真正引用标记的 crate 不一致时，删除条件就会漏删或误删。

use super::{read, sources, Tracked};
use crate::readme_consumer::PATCH_MARKER;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(super) const README: &str = "third_party/README.md";
const LEAD: &str = "引用编译期标记的 crate：";

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut users = BTreeMap::new();
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        if !references(&read(root, path)?) {
            continue;
        }
        let Some(manifest) = manifest_of(path, tracked) else {
            continue;
        };
        let table: toml::Table = read(root, &manifest)?
            .parse()
            .with_context(|| format!("{manifest} is not valid TOML"))?;
        let name = table
            .get("package")
            .and_then(|package| package.get("name"))
            .and_then(toml::Value::as_str)
            .with_context(|| format!("{manifest} has no package name"))?;
        users
            .entry(name.to_owned())
            .or_insert_with(|| path.to_owned());
    }
    Ok(check(&read(root, README)?, &users))
}

/// 非注释行里经路径引用标记，例如 `const _: () = sqlx_core::<标记>;`。
pub(super) fn references(source: &str) -> bool {
    let reference = format!("::{PATCH_MARKER}");
    source
        .lines()
        .any(|line| !line.trim_start().starts_with("//") && line.contains(&reference))
}

/// 离源文件最近的上级 `Cargo.toml`。
pub(super) fn manifest_of(path: &str, tracked: &Tracked) -> Option<String> {
    let mut current = path;
    while let Some((parent, _)) = current.rsplit_once('/') {
        let manifest = format!("{parent}/Cargo.toml");
        if tracked.is_file(&manifest) {
            return Some(manifest);
        }
        current = parent;
    }
    None
}

/// `users` 是引用标记的 crate 到其中一个引用文件的映射。
pub(super) fn check(readme: &str, users: &BTreeMap<String, String>) -> Vec<String> {
    let Some(line) = readme.lines().find(|line| line.starts_with(LEAD)) else {
        return vec![format!("{README} has no paragraph starting with {LEAD}")];
    };
    let listed: BTreeSet<&str> = line
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|name| name.starts_with("kxed"))
        .collect();
    let mut failures: Vec<String> = users
        .iter()
        .filter(|(name, _)| !listed.contains(name.as_str()))
        .map(|(name, path)| format!("{README}: `{name}` references {PATCH_MARKER} in {path} but is missing after {LEAD}"))
        .collect();
    failures.extend(
        listed
            .iter()
            .filter(|name| !users.contains_key(**name))
            .map(|name| format!("{README}: lists `{name}` after {LEAD} but no production source of that crate references {PATCH_MARKER}")),
    );
    failures
}
