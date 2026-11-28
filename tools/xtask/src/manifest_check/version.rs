//! 公开包三段式版本体系（`0.0.x-alpha` -> `0.0.x-beta` -> `0.0.x` 正式版）与一致性守卫。
//! 代码模型完整支持 Alpha / Beta / Stable 三档演进，当前阶段门禁（Release Stage Gate）默认锁定仅放行 `0.0.x-alpha`。

use super::metadata::{check_package_readme_on_disk, check_published_package};
use anyhow::{bail, Context, Result};
use serde_json::Value as Json;
use std::path::Path;
use toml::{Table, Value};

pub const REPOSITORY: &str = "https://github.com/StringKe/kxed";
pub const HOMEPAGE: &str = "https://kxed.dev";
pub const LICENSE: &str = "MIT OR Apache-2.0";
/// 当前仓库阶段强门禁默认值：未显式切换阶段开关前，仅允许 `0.0.x-alpha` 版本。
pub const ACTIVE_RELEASE_STAGE: ReleaseStage = ReleaseStage::Alpha;
/// 显式切换阶段门禁的环境变量（默认锁定为 `alpha`，仅在正式决定推进到 `beta` 或 `stable` 时设置）。
pub const STAGE_GATE_ENV: &str = "KXED_RELEASE_STAGE_GATE";
pub const LAYER_ZERO_DIRS: &[(&str, &str)] = &[
    ("kxed-chitchat", "third_party/chitchat"),
    ("kxed-fred", "third_party/fred"),
    ("kxed-sea-orm", "third_party/sea-orm"),
    ("kxed-sea-orm-migration", "third_party/sea-orm-migration"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseStage {
    Alpha,
    Beta,
    Stable,
}

impl ReleaseStage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alpha => "alpha",
            Self::Beta => "beta",
            Self::Stable => "stable",
        }
    }

    pub const fn is_prerelease(self) -> bool {
        match self {
            Self::Alpha | Self::Beta => true,
            Self::Stable => false,
        }
    }

    pub fn from_name(name: &str) -> Result<Self> {
        match name {
            "alpha" => Ok(Self::Alpha),
            "beta" => Ok(Self::Beta),
            "stable" => Ok(Self::Stable),
            other => {
                bail!("unknown release stage `{other}`; expected `alpha`, `beta`, or `stable`")
            }
        }
    }
}

pub fn active_stage_gate() -> Result<ReleaseStage> {
    match std::env::var(STAGE_GATE_ENV) {
        Ok(raw) if !raw.trim().is_empty() => ReleaseStage::from_name(raw.trim()),
        _ => Ok(ACTIVE_RELEASE_STAGE),
    }
}

/// 解析 `0.0.<N>-alpha`、`0.0.<N>-beta` 与 `0.0.<N>` 三档语义版本（`<N>` 为无前导零正整数）。
pub fn parse_release_version(version: &str) -> Option<ReleaseStage> {
    let rest = version.strip_prefix("0.0.")?;
    let (patch, stage) = match rest.split_once('-') {
        Some((patch, "alpha")) => (patch, ReleaseStage::Alpha),
        Some((patch, "beta")) => (patch, ReleaseStage::Beta),
        Some(_) => return None,
        None => (rest, ReleaseStage::Stable),
    };
    let valid_patch = !patch.is_empty()
        && !patch.starts_with('0')
        && patch.bytes().all(|byte| byte.is_ascii_digit());
    valid_patch.then_some(stage)
}

pub fn check_version_against_gate(
    version: &str,
    allowed_stage: ReleaseStage,
) -> Result<ReleaseStage> {
    let Some(stage) = parse_release_version(version) else {
        bail!(
            "version `{version}` does not match the 0.0.x release model (`0.0.<N>-alpha`, `0.0.<N>-beta`, or `0.0.<N>` with N >= 1 and no leading zero)"
        );
    };
    if stage != allowed_stage {
        bail!(
            "Release Stage Gate is locked to `{}` (`0.0.<N>{}`): refusing `{}` version `{version}`",
            allowed_stage.as_str(),
            match allowed_stage {
                ReleaseStage::Alpha => "-alpha",
                ReleaseStage::Beta => "-beta",
                ReleaseStage::Stable => "",
            },
            stage.as_str()
        );
    }
    Ok(stage)
}

pub fn violations(root: &Path, root_manifest: &str, metadata: &Json) -> Result<Vec<String>> {
    let allowed_stage = active_stage_gate()?;
    let mut found = check_root_licenses(root);
    let mut layer_zero = Vec::new();
    for (name, dir) in LAYER_ZERO_DIRS {
        let path = root.join(dir).join("Cargo.toml");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        layer_zero.push((*name, format!("{dir}/Cargo.toml"), text));
    }
    found.extend(check_manifests(
        root_manifest,
        metadata,
        &layer_zero,
        allowed_stage,
    )?);
    for (name, dir) in LAYER_ZERO_DIRS {
        let manifest_path = root.join(dir).join("Cargo.toml");
        let text = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("reading {}", manifest_path.display()))?;
        let table: Table = text
            .parse()
            .with_context(|| format!("{dir}/Cargo.toml is not valid TOML"))?;
        check_package_readme_on_disk(name, &manifest_path, &table, &mut found);
    }
    let members = metadata["workspace_members"]
        .as_array()
        .context("cargo metadata omitted workspace_members")?;
    for package in metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
    {
        if !members.contains(&package["id"]) || !package["publish"].is_null() {
            continue;
        }
        let name = package["name"].as_str().unwrap_or("<unnamed>");
        let manifest_path = Path::new(
            package["manifest_path"]
                .as_str()
                .context("cargo metadata omitted manifest_path")?,
        );
        let text = std::fs::read_to_string(manifest_path)
            .with_context(|| format!("reading {}", manifest_path.display()))?;
        let table: Table = text
            .parse()
            .with_context(|| format!("{} is not valid TOML", manifest_path.display()))?;
        check_package_readme_on_disk(name, manifest_path, &table, &mut found);
    }
    Ok(found)
}

fn check_root_licenses(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for file in ["LICENSE-MIT", "LICENSE-APACHE"] {
        match std::fs::metadata(root.join(file)) {
            Ok(meta) if meta.is_file() && meta.len() > 200 => {}
            _ => found.push(format!(
                "{file}: root dual-license file is missing or shorter than 200 bytes"
            )),
        }
    }
    found
}

pub(crate) fn check_manifests(
    root_manifest: &str,
    metadata: &Json,
    layer_zero: &[(&str, String, String)],
    allowed_stage: ReleaseStage,
) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let root_table: Table = root_manifest
        .parse()
        .context("root Cargo.toml is not valid TOML")?;
    let workspace_pkg = root_table
        .get("workspace")
        .and_then(|ws| ws.get("package"))
        .and_then(Value::as_table);
    let version = workspace_pkg
        .and_then(|pkg| pkg.get("version"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if let Err(error) = check_version_against_gate(version, allowed_stage) {
        found.push(format!("Cargo.toml: [workspace.package] {error}"));
    }
    let root_license = workspace_pkg
        .and_then(|pkg| pkg.get("license"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if root_license != LICENSE {
        found.push(format!(
            "Cargo.toml: [workspace.package] license `{root_license}` must be `{LICENSE}`"
        ));
    }
    if let Some(deps) = root_table
        .get("workspace")
        .and_then(|ws| ws.get("dependencies"))
        .and_then(Value::as_table)
    {
        for (dep_key, entry) in deps {
            let Some(table) = entry.as_table() else {
                continue;
            };
            if table.get("path").is_none() {
                continue;
            }
            let declared = table
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let normalized = declared.strip_prefix('=').unwrap_or(declared);
            if normalized != version {
                found.push(format!(
                    "Cargo.toml: [workspace.dependencies] `{dep_key}` version `{declared}` must match workspace version `{version}`"
                ));
            }
        }
    }
    for (expected_name, path, source) in layer_zero {
        let table: Table = source
            .parse()
            .with_context(|| format!("{path} is not valid TOML"))?;
        let pkg = table.get("package").and_then(Value::as_table);
        let name = pkg
            .and_then(|p| p.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name != *expected_name {
            found.push(format!(
                "{path}: package name `{name}` must be `{expected_name}`"
            ));
        }
        let pkg_ver = pkg
            .and_then(|p| p.get("version"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if pkg_ver != version {
            found.push(format!(
                "{path}: version `{pkg_ver}` must equal workspace version `{version}`"
            ));
        }
        if pkg
            .and_then(|p| p.get("repository"))
            .and_then(Value::as_str)
            != Some(REPOSITORY)
        {
            found.push(format!("{path}: repository must be `{REPOSITORY}`"));
        }
        if let Some(sea_orm) = table
            .get("dependencies")
            .and_then(|d| d.get("sea-orm"))
            .and_then(Value::as_table)
        {
            let dep_ver = sea_orm
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if dep_ver.strip_prefix('=').unwrap_or(dep_ver) != version {
                found.push(format!(
                    "{path}: [dependencies.sea-orm] version `{dep_ver}` must pin `={version}`"
                ));
            }
        }
    }
    let members = metadata["workspace_members"]
        .as_array()
        .context("cargo metadata omitted workspace_members")?;
    for package in metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
    {
        if !members.contains(&package["id"]) || !package["publish"].is_null() {
            continue;
        }
        check_published_package(package, version, allowed_stage, &mut found);
    }
    Ok(found)
}
