//! 一键升级全仓 0.0.x 版本号：同步根 Cargo.toml、第 0 层副本、测试消费者、前端包、文档与锁文件。

mod files;
#[cfg(test)]
mod tests;

use crate::desktop;
use crate::manifest_check;
use crate::manifest_check::version::{
    active_stage_gate, check_version_against_gate, parse_release_version, ReleaseStage,
};
use crate::support;
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::{Command, Stdio};
use toml::{Table, Value};

pub const USAGE: &str = "bump-version (<0.0.<N>-alpha> | --next-alpha) [--dry-run] [--no-lock]";

#[derive(Debug, PartialEq, Eq)]
pub struct BumpOptions {
    pub target: TargetVersion,
    pub dry_run: bool,
    pub sync_lock: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TargetVersion {
    Explicit(String),
    NextAlpha,
}

pub fn run(args: Vec<String>) -> Result<()> {
    let options = parse_args(&args)?;
    let root = support::workspace_root();
    let current = read_workspace_version(&root)?;
    let target = resolve_target_version(&current, &options.target, active_stage_gate()?)?;
    if current == target {
        bail!("target version `{target}` is already the current workspace version");
    }

    let report = files::apply_version_bump(&root, &current, &target, options.dry_run)?;
    if options.dry_run {
        println!(
            "DRY-RUN: would bump kxed version {current} -> {target} across {} files (changelog updated: {})",
            report.updated_files.len(),
            report.changelog_updated
        );
        for path in &report.updated_files {
            println!("  - {path}");
        }
        return Ok(());
    }

    if options.sync_lock {
        refresh_lockfiles(&root)?;
        manifest_check::run()?;
    }

    println!(
        "PASS: bumped kxed version {current} -> {target} across {} files (changelog updated: {})",
        report.updated_files.len(),
        report.changelog_updated
    );
    println!("Next release steps:");
    println!("  1. Review CHANGELOG.md and diff, then run: cargo xtask gate");
    println!(
        "  2. Commit and push: git commit -S -am \"chore(release): 升级版本至 {target}\" && git push origin main"
    );
    println!(
        "  3. Trigger automatic 4-batch publish: git tag -s v{target} -m \"kxed v{target}\" && git push origin v{target}"
    );
    Ok(())
}

pub(crate) fn parse_args(args: &[String]) -> Result<BumpOptions> {
    let mut target: Option<TargetVersion> = None;
    let mut dry_run = false;
    let mut sync_lock = true;

    for arg in args {
        match arg.as_str() {
            "--next-alpha" => {
                if target.is_some() {
                    bail!("specify either an explicit version or --next-alpha, not both");
                }
                target = Some(TargetVersion::NextAlpha);
            }
            "--dry-run" => dry_run = true,
            "--no-lock" => sync_lock = false,
            other if other.starts_with('-') => {
                bail!("unknown bump-version flag `{other}`; usage: cargo xtask {USAGE}")
            }
            version => {
                if target.is_some() {
                    bail!("unexpected extra argument `{version}`; usage: cargo xtask {USAGE}");
                }
                target = Some(TargetVersion::Explicit(version.to_owned()));
            }
        }
    }

    let Some(target) = target else {
        bail!("usage: cargo xtask {USAGE}");
    };
    Ok(BumpOptions {
        target,
        dry_run,
        sync_lock,
    })
}

pub(crate) fn read_workspace_version(root: &Path) -> Result<String> {
    let manifest_path = root.join("Cargo.toml");
    let raw = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("reading {}", manifest_path.display()))?;
    let table: Table = raw
        .parse()
        .with_context(|| format!("parsing {}", manifest_path.display()))?;
    let version = table
        .get("workspace")
        .and_then(|workspace| workspace.get("package"))
        .and_then(|package| package.get("version"))
        .and_then(Value::as_str)
        .context("missing [workspace.package] version in root Cargo.toml")?;
    Ok(version.to_owned())
}

pub(crate) fn resolve_target_version(
    current: &str,
    target: &TargetVersion,
    allowed_stage: ReleaseStage,
) -> Result<String> {
    let resolved = match target {
        TargetVersion::Explicit(version) => version.clone(),
        TargetVersion::NextAlpha => next_alpha_version(current)?,
    };
    check_version_against_gate(&resolved, allowed_stage)?;
    Ok(resolved)
}

fn next_alpha_version(current: &str) -> Result<String> {
    if parse_release_version(current) != Some(ReleaseStage::Alpha) {
        bail!("--next-alpha requires current workspace version to match `0.0.<N>-alpha`, found `{current}`");
    }
    let patch_text = current
        .strip_prefix("0.0.")
        .and_then(|rest| rest.strip_suffix("-alpha"))
        .context("invalid alpha version format")?;
    let patch: u64 = patch_text
        .parse()
        .with_context(|| format!("parsing patch number in `{current}`"))?;
    let next = patch
        .checked_add(1)
        .context("alpha version patch overflow")?;
    Ok(format!("0.0.{next}-alpha"))
}

fn refresh_lockfiles(root: &Path) -> Result<()> {
    support::run(
        Command::new("cargo")
            .current_dir(root)
            .stdout(Stdio::null())
            .args(["metadata", "--format-version", "1"]),
    )?;
    desktop::sync_lock()
}
