mod patched;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::Result;
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

const FUZZ_MANIFEST: &str = "fuzz/Cargo.toml";
/// unmaintained、unsound 与 yanked 默认只告警；三份锁都按 `--deny warnings` 判定，任何一类都让步骤失败。
pub(crate) const AUDIT_ARGS: [&str; 3] = ["audit", "--deny", "warnings"];

/// 根锁、fuzz 锁与 third_party 补丁都不带 ignore 审计，任何 advisory 都让步骤失败。
pub fn run() -> Result<()> {
    let root = support::workspace_root();
    support::run(&mut audit_command(&root, "Cargo.lock"))?;
    support::run(&mut audit_command(&root, "fuzz/Cargo.lock"))?;
    patched::audit(&root)
}

pub(crate) fn audit_command(root: &Path, lock: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .args(AUDIT_ARGS)
        .arg("--file")
        .arg(lock);
    command
}
