use crate::support;
use anyhow::{bail, Context, Result};
use std::process::Command;

const LOCK_ONLY_PACKAGE: &str = "rkyv@0.7.46";
const LOCK_ONLY_ADVISORY: &str = "RUSTSEC-2026-0235";

/// ignore 只在 lock-only package 没有 active path 时成立，所以 reachability 必须先于 audit。
pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let mut tree = Command::new("cargo");
    tree.current_dir(&root).args([
        "tree",
        "--workspace",
        "--all-features",
        "--target",
        "all",
        "-i",
        LOCK_ONLY_PACKAGE,
    ]);
    println!("+ {}", support::command_display(&tree));
    let output = tree
        .output()
        .with_context(|| format!("could not run {}", support::command_display(&tree)))?;
    require_unreachable(&String::from_utf8_lossy(&output.stdout))?;
    support::run(Command::new("cargo").current_dir(&root).args([
        "audit",
        "--file",
        "Cargo.lock",
        "--ignore",
        LOCK_ONLY_ADVISORY,
    ]))
}

/// 与 `test -z "$(cargo tree ...)"` 同义：只看 stdout；package 已从 lockfile 消失时 cargo tree 报错但无输出，同样可达性为空。
pub(super) fn require_unreachable(tree_stdout: &str) -> Result<()> {
    if !tree_stdout.trim().is_empty() {
        bail!("{LOCK_ONLY_PACKAGE} has an active dependency path, so the {LOCK_ONLY_ADVISORY} ignore no longer holds; remove the ignore and fix the dependency (see SECURITY.md):\n{tree_stdout}");
    }
    Ok(())
}
