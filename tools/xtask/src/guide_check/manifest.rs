//! 教程的 `Cargo.toml` 写的是指向 GitHub 的 git 依赖与补丁表，这里改成指向本仓库源码的 path 依赖与本地补丁。
//! 改写按行进行以保留原文排版，只认教程实际使用的单行写法，其余形状报错。

use anyhow::{Result, bail};
use std::path::Path;

const PATCH_TABLE: &str = "[patch.crates-io]";

/// `[dependencies]` 与 `[dev-dependencies]` 里的 `kxed` 改为 path 依赖并保留 features，去掉教程自带的补丁表，再补空 `[workspace]` 与根 manifest 的 patch、profile 段。
pub(super) fn rewrite(
    manifest: &str,
    kxed: &Path,
    root_manifest: &str,
    root: &Path,
) -> Result<String> {
    let kxed = slash(kxed);
    let mut section = String::new();
    let mut replaced = 0;
    let mut dev_replaced = 0;
    let mut output = String::new();
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed.to_owned();
            if section == "[workspace]"
                || section.starts_with("[patch") && section != PATCH_TABLE
                || section.starts_with("[profile")
            {
                bail!("the guide manifest already declares {section}; guide-check cannot merge it");
            }
        }
        if section == PATCH_TABLE {
            continue;
        }
        let counter = match section.as_str() {
            "[dependencies]" => Some(&mut replaced),
            "[dev-dependencies]" => Some(&mut dev_replaced),
            _ => None,
        };
        match counter {
            Some(count) if is_kxed(trimmed) => {
                output.push_str(&path_dependency(trimmed, &kxed)?);
                *count += 1;
            }
            _ => output.push_str(line),
        }
        output.push('\n');
    }
    if replaced != 1 {
        bail!(
            "the guide manifest must declare `kxed` exactly once under [dependencies], found {replaced}"
        );
    }
    if dev_replaced > 1 {
        bail!("the guide manifest declares `kxed` {dev_replaced} times under [dev-dependencies]");
    }
    output.push_str("\n[workspace]\n");
    output.push_str(&inherited(root_manifest, root));
    Ok(output)
}

fn is_kxed(line: &str) -> bool {
    line.strip_prefix("kxed")
        .is_some_and(|rest| rest.trim_start().starts_with('='))
}

fn path_dependency(line: &str, kxed: &str) -> Result<String> {
    let value = line.split_once('=').map_or("", |(_, value)| value.trim());
    if value.starts_with('"') {
        return Ok(format!("kxed = {{ path = \"{kxed}\" }}"));
    }
    if !(value.starts_with('{') && value.ends_with('}')) {
        bail!("unsupported kxed dependency shape: {line}");
    }
    let Some(start) = value.find("git").or_else(|| value.find("version")) else {
        bail!("kxed dependency has no git or version to replace: {line}");
    };
    let Some(end) = value[start..]
        .match_indices('"')
        .nth(1)
        .map(|(offset, _)| start + offset + 1)
    else {
        bail!("kxed dependency source is not a quoted string: {line}");
    };
    Ok(format!(
        "kxed = {}path = \"{kxed}\"{}",
        &value[..start],
        &value[end..]
    ))
}

/// patch 与 profile 只从构建的根 manifest 生效，独立工程不带上它们，依赖图和产物会与 workspace 不一致。
fn inherited(root_manifest: &str, root: &Path) -> String {
    let prefix = format!("path = \"{}/", slash(root));
    let mut output = String::new();
    let mut keep = false;
    for line in root_manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            keep = trimmed.starts_with("[patch") || trimmed.starts_with("[profile");
            if keep {
                output.push('\n');
            }
        }
        if keep && !trimmed.starts_with('#') {
            output.push_str(&line.replace("path = \"", &prefix));
            output.push('\n');
        }
    }
    output
}

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
