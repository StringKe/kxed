//! `docs/LAYOUT.md` 第 1 节的 Cargo 依赖方向。只看 normal 与 build 依赖：dev 依赖不进下游依赖图，
//! 测试可以借用 `kxed-core` 的 harness；外部生态库不在规则内。

use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// 列出的 crate 只能依赖右侧的 workspace 成员。
const LAYERS: &[(&str, &[&str])] = &[
    ("kxed-duration", &[]),
    ("kxed-core", &["kxed-macros", "kxed-duration"]),
    ("kxed-macros", &["kxed-duration"]),
    ("kxed-fabric", &["kxed-core", "kxed-duration"]),
    ("kxed-task", &["kxed-core", "kxed-macros", "kxed-duration"]),
    (
        "kxed-event",
        &["kxed-core", "kxed-fabric", "kxed-macros", "kxed-duration"],
    ),
    ("kxed-presence", &["kxed-core", "kxed-fabric"]),
    (
        "kxed-procedure",
        &["kxed-core", "kxed-macros", "kxed-duration"],
    ),
    (
        "kxed-resident",
        &["kxed-core", "kxed-fabric", "kxed-macros"],
    ),
    ("kxed-i18n", &[]),
    ("kxed-livecell", &["kxed-i18n"]),
    ("kxed-livecell-sdui", &["kxed-livecell"]),
    (
        "kxed-livecell-fly",
        &["kxed-livecell", "kxed-livecell-sdui"],
    ),
];
/// `plugins/` 下其余 crate 是官方 plugin：只依赖 `kxed-core`、`kxed-procedure`、`kxed-duration` 与其他官方 plugin。
const PLUGINS: &str = "plugins/";
const PLUGIN_CORE: &str = "kxed-core";
const PLUGIN_PROCEDURE: &str = "kxed-procedure";
/// 时长文本与时间戳的叶子 crate：配置与命令输出共用，任何 crate 都可以依赖它。
const DURATION: &str = "kxed-duration";
const FACADE: &str = "kxed";
/// plugin 自带的 proc-macro crate 只被该 plugin 依赖。
const PRIVATE: &[(&str, &str)] = &[
    ("kxed-plugin-seaorm-macros", "kxed-plugin-seaorm"),
    ("kxed-plugin-settings-macros", "kxed-plugin-settings"),
];

pub(crate) struct Package {
    pub name: String,
    pub dir: String,
    pub dependencies: Vec<Dependency>,
}

pub(crate) struct Dependency {
    pub name: String,
    pub optional: bool,
}

/// `cargo metadata --no-deps` 的 workspace 成员与它们的 normal、build 依赖。
pub(crate) fn packages(metadata: &Value, root: &Path) -> Result<Vec<Package>> {
    let mut packages = Vec::new();
    for package in metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
    {
        let name = package["name"]
            .as_str()
            .context("cargo metadata omitted a package name")?;
        let manifest = Path::new(
            package["manifest_path"]
                .as_str()
                .context("cargo metadata omitted manifest_path")?,
        );
        let dir = manifest
            .parent()
            .and_then(|dir| dir.strip_prefix(root).ok())
            .map(|dir| format!("{}/", dir.display()))
            .unwrap_or_default();
        let dependencies = package["dependencies"]
            .as_array()
            .context("cargo metadata omitted dependencies")?
            .iter()
            .filter(|dependency| dependency["kind"].as_str() != Some("dev"))
            .filter_map(|dependency| {
                Some(Dependency {
                    name: dependency["name"].as_str()?.to_owned(),
                    optional: dependency["optional"].as_bool() == Some(true),
                })
            })
            .collect();
        packages.push(Package {
            name: name.to_owned(),
            dir,
            dependencies,
        });
    }
    Ok(packages)
}

pub(crate) fn violations(packages: &[Package]) -> Vec<String> {
    let members: BTreeSet<&str> = packages
        .iter()
        .map(|package| package.name.as_str())
        .collect();
    let plugins: BTreeSet<&str> = packages
        .iter()
        .filter(|package| package.dir.starts_with(PLUGINS))
        .map(|package| package.name.as_str())
        .collect();
    let mut found = BTreeSet::new();
    for (name, _) in LAYERS {
        if !members.contains(name) {
            found.insert(format!(
                "the dependency direction table names {name}, which is not a workspace package"
            ));
        }
    }
    for package in packages {
        let from = package.name.as_str();
        let layer = LAYERS.iter().find(|(name, _)| *name == from);
        for dependency in &package.dependencies {
            let to = dependency.name.as_str();
            if !members.contains(to) {
                continue;
            }
            if let Some((_, allowed)) = layer {
                if !allowed.contains(&to) {
                    found.insert(format!(
                        "{from} -> {to}: {from} may depend only on [{}]",
                        allowed.join(", ")
                    ));
                }
            } else if plugins.contains(from)
                && to != PLUGIN_CORE
                && to != PLUGIN_PROCEDURE
                && to != DURATION
                && !plugins.contains(to)
            {
                found.insert(format!("{from} -> {to}: official plugins depend only on {PLUGIN_CORE}, {PLUGIN_PROCEDURE} and other official plugins"));
            }
            if from == FACADE && plugins.contains(to) && !dependency.optional {
                found.insert(format!("{from} -> {to}: the facade selects official plugins only through optional dependencies behind features"));
            }
            if let Some((_, owner)) = PRIVATE.iter().find(|(private, _)| *private == to) {
                if from != *owner {
                    found.insert(format!(
                        "{from} -> {to}: only {owner} may depend on its proc-macro crate"
                    ));
                }
            }
        }
    }
    found.into_iter().collect()
}
