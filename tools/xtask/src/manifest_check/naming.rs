//! package、二进制与 feature 的名字按 `docs/NAMING.md` 第 1、5 节从目录与内层 feature 推出：看路径就能写出 `cargo -p`，
//! 看 facade feature 名就能推出它打开的内层 feature。不符合推导的 package 只能登记在 code_shape 的命名例外表里。

use crate::code_shape::naming::exceptions::PACKAGES;
use anyhow::{Context, Result};
use toml::{Table, Value};

const FACADE: &str = "crates/kxed/Cargo.toml";
const FIXTURES: &str = "fixtures";
const FUZZ: &str = "fuzz";
/// crate 内以这些后端名结尾的 feature 选的是存储后端，名字写 `storage-<db>`，facade 转发时再去掉 `storage-`。
const BACKENDS: &[&str] = &[
    "redis", "valkey", "sql", "sqlite", "postgres", "mysql", "tidb",
];
/// 数据库与 Redis 驱动 crate 的 feature 选的是驱动本身，不是某个 plugin 的存储后端。
const DRIVERS: &[&str] = &["plugins/seaorm", "plugins/redis"];

/// `manifests` 是（相对仓库根的 `Cargo.toml` 路径, 内容）；没有 `[package]` 的 workspace 根不检查。
pub(crate) fn violations(manifests: &[(String, String)]) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let has_manifest = |dir: &str| {
        manifests
            .iter()
            .any(|(path, _)| *path == format!("{dir}/Cargo.toml"))
    };
    for (path, text) in manifests {
        let manifest: Table = text
            .parse()
            .with_context(|| format!("{path} is not valid TOML"))?;
        let Some(name) = manifest
            .get("package")
            .and_then(|package| package.get("name"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let dir = path.strip_suffix("/Cargo.toml").unwrap_or_default();
        match expected_package(dir, &has_manifest) {
            Some(expected) if expected != name => found.push(format!("{path}: package `{name}` should be `{expected}`, the name its directory gives; register a deliberate exception in code_shape/naming/exceptions.rs and docs/NAMING.md")),
            None => found.push(format!("{path}: no naming rule covers the directory {dir}; register the package in code_shape/naming/exceptions.rs and docs/NAMING.md")),
            Some(_) => {}
        }
        found.extend(binaries(path, dir, &manifest));
        let features = manifest.get("features").and_then(Value::as_table);
        for (feature, forwards) in features.into_iter().flatten() {
            if !is_kebab(feature) {
                found.push(format!("{path}: feature `{feature}` is not kebab-case"));
            }
            if path == FACADE || DRIVERS.contains(&dir) {
                continue;
            }
            if let Some(expected) = storage_name(feature, forwards) {
                found.push(format!(
                    "{path}: feature `{feature}` selects a storage backend; name it `{expected}`"
                ));
            }
        }
        if path == FACADE {
            found.extend(features.map(facade_features).unwrap_or_default());
        }
    }
    Ok(found)
}

/// 目录推出的 package 名；推不出时返回 None。
pub(crate) fn expected_package(dir: &str, has_manifest: &dyn Fn(&str) -> bool) -> Option<String> {
    if let Some((_, name)) = PACKAGES.iter().find(|(listed, _)| *listed == dir) {
        return Some((*name).to_owned());
    }
    let segments: Vec<&str> = dir.split('/').collect();
    if segments.len() >= 2 && segments[segments.len() - 2] == FIXTURES {
        return Some(format!("kxed-{}", segments[segments.len() - 1]));
    }
    match segments.as_slice() {
        ["crates" | "capabilities", leaf] => Some(format!("kxed-{leaf}")),
        ["plugins", leaf] => Some(format!("kxed-plugin-{leaf}")),
        ["plugins", family, "plugin"] if !has_manifest(&format!("plugins/{family}")) => {
            Some(format!("kxed-plugin-{family}"))
        }
        ["plugins", family, layer] if has_manifest(&format!("plugins/{family}")) => {
            Some(format!("kxed-plugin-{family}-{layer}"))
        }
        ["plugins", family, layer] => Some(format!("kxed-{family}-{layer}")),
        ["examples", leaf] => Some(format!("kxed-example-{leaf}")),
        _ => None,
    }
}

/// 示例不写改名的 `[[bin]]`；fuzz target 按 cargo-fuzz 惯例放在 `fuzz_targets/<名字>.rs`；
/// 其余 package 的二进制源码放在 `src/bin/<名字去掉 kxed- 后的 snake_case>/main.rs`。
fn binaries(path: &str, dir: &str, manifest: &Table) -> Vec<String> {
    let mut found = Vec::new();
    let bins = manifest
        .get("bin")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for bin in bins {
        let name = bin.get("name").and_then(Value::as_str).unwrap_or_default();
        if dir.starts_with("examples/") {
            found.push(format!("{path}: example declares [[bin]] `{name}`; an example binary is named after its package"));
            continue;
        }
        let expected = if dir == FUZZ {
            format!("fuzz_targets/{name}.rs")
        } else {
            format!(
                "src/bin/{}/main.rs",
                name.strip_prefix("kxed-").unwrap_or(name).replace('-', "_")
            )
        };
        let declared = bin.get("path").and_then(Value::as_str).unwrap_or_default();
        if declared != expected {
            found.push(format!(
                "{path}: [[bin]] `{name}` lives at `{declared}`; put it at `{expected}`"
            ));
        }
    }
    found
}

/// facade feature `<短名>-<内层>` 转发到 `kxed-<..短名>/<内层>`，内层的 `storage-` 前缀在 facade 里去掉。
pub(crate) fn facade_features(features: &Table) -> Vec<String> {
    let mut found = Vec::new();
    for (feature, forwards) in features {
        let entries = forwards
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        for entry in entries.filter(|entry| !entry.starts_with("dep:")) {
            let Some((dependency, inner)) = entry.split_once('/') else {
                continue;
            };
            let dependency = dependency.trim_end_matches('?');
            let Some(short) = dependency
                .strip_prefix("kxed-plugin-")
                .or_else(|| dependency.strip_prefix("kxed-"))
            else {
                continue;
            };
            let Some(rest) = feature
                .strip_prefix(short)
                .and_then(|rest| rest.strip_prefix('-'))
            else {
                continue;
            };
            let inner = inner.strip_prefix("storage-").unwrap_or(inner);
            if rest != inner {
                found.push(format!(
                    "{FACADE}: feature `{feature}` forwards `{entry}`; name it `{short}-{inner}`"
                ));
            }
        }
    }
    found
}

/// 以后端名结尾、却不写 `storage-<db>` 的 feature 应有的名字；每一项都转发依赖的同名 feature 时
/// 是 facade feature 的镜像（smoke 的 `task-postgres = ["kxed/task-postgres"]`），名字跟随 facade。
fn storage_name(feature: &str, forwards: &Value) -> Option<String> {
    let backend = feature.rsplit('-').next().unwrap_or_default();
    if !BACKENDS.contains(&backend) || feature.starts_with("storage-") {
        return None;
    }
    let entries: Vec<&str> = forwards
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mirrors = !entries.is_empty()
        && entries.iter().all(|entry| {
            entry
                .split_once('/')
                .is_some_and(|(_, inner)| inner == feature)
        });
    (!mirrors).then(|| format!("storage-{backend}"))
}

fn is_kebab(name: &str) -> bool {
    !name.is_empty()
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}
