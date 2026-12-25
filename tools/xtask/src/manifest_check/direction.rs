//! `docs/maintainers/LAYOUT.md` 第 1 节的 Cargo 依赖方向。只看 normal 与 build 依赖：dev 依赖不进下游依赖图，
//! 测试可以借用 `kxed-core` 的 harness；外部生态库不在规则内。

use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// 有向无环分层规则（Layer 0->5）：列出的 workspace crate 只能依赖右侧的 workspace 成员。
const LAYERS: &[(&str, &[&str])] = &[
    ("kxed-duration", &[]),
    ("kxed-i18n", &[]),
    ("kxed-view-core", &[]),
    ("kxed-view-macros", &[]),
    ("kxed-view", &["kxed-view-core", "kxed-view-macros"]),
    ("kxed-utils", &["kxed-duration", "kxed-view-core"]),
    ("kxed-macros", &["kxed-duration", "kxed-utils"]),
    (
        "kxed-core",
        &[
            "kxed-macros",
            "kxed-duration",
            "kxed-utils",
            "kxed-view-core",
        ],
    ),
    ("kxed-web-site", &["kxed-core", "kxed-utils"]),
    ("kxed-cli-ops", &["kxed-core", "kxed-utils"]),
    (
        "kxed-livecell",
        &["kxed-core", "kxed-i18n", "kxed-utils", "kxed-view"],
    ),
    (
        "kxed-runtime",
        &["kxed-core", "kxed-macros", "kxed-duration", "kxed-utils"],
    ),
    (
        "kxed-plugins",
        &[
            "kxed-core",
            "kxed-web-site",
            "kxed-macros",
            "kxed-duration",
            "kxed-i18n",
            "kxed-utils",
            "kxed-view",
            "kxed-livecell",
            "kxed-runtime",
        ],
    ),
    (
        "kxed-ledger",
        &["kxed-core", "kxed-duration", "kxed-utils", "kxed-plugins"],
    ),
    (
        "kxed-spreadsheet",
        &[
            "kxed-core",
            "kxed-duration",
            "kxed-utils",
            "kxed-livecell",
            "kxed-runtime",
            "kxed-plugins",
        ],
    ),
];
const FACADE: &str = "kxed";
/// facade 只能经可选 feature 引入聚合插件包、垂直生态包与 Livecell UI 包，绝不可强制带入默认依赖树。
const OPTIONAL_IN_FACADE: &[&str] = &[
    "kxed-plugins",
    "kxed-livecell",
    "kxed-view",
    "kxed-ledger",
    "kxed-spreadsheet",
];

pub(crate) struct Package {
    pub name: String,
    pub dependencies: Vec<Dependency>,
}

pub(crate) struct Dependency {
    pub name: String,
    pub optional: bool,
}

/// `cargo metadata --no-deps` 的 workspace 成员与它们的 normal、build 依赖。
pub(crate) fn packages(metadata: &Value, _root: &Path) -> Result<Vec<Package>> {
    let mut packages = Vec::new();
    for package in metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
    {
        let name = package["name"]
            .as_str()
            .context("cargo metadata omitted a package name")?;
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
            if let Some((_, allowed)) = layer
                && !allowed.contains(&to)
            {
                found.insert(format!(
                    "{from} -> {to}: {from} may depend only on [{}]",
                    allowed.join(", ")
                ));
            }
            if from == FACADE && OPTIONAL_IN_FACADE.contains(&to) && !dependency.optional {
                found.insert(format!(
                    "{from} -> {to}: the facade selects {to} only through optional dependencies behind features"
                ));
            }
        }
    }
    found.into_iter().collect()
}
