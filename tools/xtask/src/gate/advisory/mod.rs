mod patched;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

const LOCK_ONLY_PACKAGE: &str = "rkyv@0.7.46";
const LOCK_ONLY_ADVISORY: &str = "RUSTSEC-2026-0235";
const FUZZ_MANIFEST: &str = "fuzz/Cargo.toml";

/// ignore 只在 lock-only package 没有 active path 时成立，所以 reachability 必须先于 audit。
pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let (success, stdout, stderr) = probe(&root, tree_command(None))?;
    require_unreachable(success, &stdout, &stderr)?;
    audit(&root, "Cargo.lock", true)?;
    let (success, stdout, stderr) = probe(&root, tree_command(Some(FUZZ_MANIFEST)))?;
    let ignore = fuzz_lock_needs_ignore(success, &stdout, &stderr)?;
    audit(&root, "fuzz/Cargo.lock", ignore)?;
    patched::audit(&root)
}

fn probe(root: &Path, mut tree: Command) -> Result<(bool, String, String)> {
    tree.current_dir(root);
    println!("+ {}", support::command_display(&tree));
    let output = tree
        .output()
        .with_context(|| format!("could not run {}", support::command_display(&tree)))?;
    Ok((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

fn audit(root: &Path, lock: &str, ignore_lock_only: bool) -> Result<()> {
    let mut audit = Command::new("cargo");
    audit.current_dir(root).args(["audit", "--file", lock]);
    if ignore_lock_only {
        audit.args(["--ignore", LOCK_ONLY_ADVISORY]);
    }
    support::run(&mut audit)
}

/// `--only advisory` 会跳过前面的 `--locked` 步骤；这里不锁定时 cargo tree 会改写过期的 Cargo.lock，随后审计的就是未经审阅的锁。
pub(super) fn tree_command(manifest: Option<&str>) -> Command {
    let mut tree = Command::new("cargo");
    tree.args([
        "tree",
        "--locked",
        "--workspace",
        "--all-features",
        "--target",
        "all",
        "-i",
        LOCK_ONLY_PACKAGE,
    ]);
    if let Some(manifest) = manifest {
        tree.args(["--manifest-path", manifest]);
    }
    tree
}

/// 只有 cargo tree 成功且 stdout 为空才证明 lock-only；spec 不再匹配说明 package 已离开 lockfile，ignore 必须删除而不是继续生效。
pub(super) fn require_unreachable(
    success: bool,
    tree_stdout: &str,
    tree_stderr: &str,
) -> Result<()> {
    if !success && tree_stderr.contains("did not match any packages") {
        bail!("{LOCK_ONLY_PACKAGE} is no longer in Cargo.lock, so the {LOCK_ONLY_ADVISORY} ignore must be removed (see SECURITY.md):\n{tree_stderr}");
    }
    if !success {
        bail!("cargo tree could not prove {LOCK_ONLY_PACKAGE} is unreachable:\n{tree_stderr}");
    }
    if !tree_stdout.trim().is_empty() {
        bail!("{LOCK_ONLY_PACKAGE} has an active dependency path, so the {LOCK_ONLY_ADVISORY} ignore no longer holds; remove the ignore and fix the dependency (see SECURITY.md):\n{tree_stdout}");
    }
    Ok(())
}

/// fuzz 锁只含 fuzz target 用到的包，lock-only package 不在其中时不带 ignore 审计；在其中时与根锁同样要求没有 active path。
pub(super) fn fuzz_lock_needs_ignore(
    success: bool,
    tree_stdout: &str,
    tree_stderr: &str,
) -> Result<bool> {
    if !success && tree_stderr.contains("did not match any packages") {
        return Ok(false);
    }
    require_unreachable(success, tree_stdout, tree_stderr).map(|()| true)
}
