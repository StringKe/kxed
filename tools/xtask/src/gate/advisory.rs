use crate::support;
use anyhow::{bail, Context, Result};
use std::process::Command;

const LOCK_ONLY_PACKAGE: &str = "rkyv@0.7.46";
const LOCK_ONLY_ADVISORY: &str = "RUSTSEC-2026-0235";

/// ignore 只在 lock-only package 没有 active path 时成立，所以 reachability 必须先于 audit。
pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let mut tree = tree_command();
    tree.current_dir(&root);
    println!("+ {}", support::command_display(&tree));
    let output = tree
        .output()
        .with_context(|| format!("could not run {}", support::command_display(&tree)))?;
    require_unreachable(
        output.status.success(),
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    )?;
    support::run(Command::new("cargo").current_dir(&root).args([
        "audit",
        "--file",
        "Cargo.lock",
        "--ignore",
        LOCK_ONLY_ADVISORY,
    ]))
}

/// `--only advisory` 会跳过前面的 `--locked` 步骤；这里不锁定时 cargo tree 会改写过期的 Cargo.lock，随后审计的就是未经审阅的锁。
pub(super) fn tree_command() -> Command {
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
