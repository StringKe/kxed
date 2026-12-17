mod patched;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::Result;
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

const FUZZ_MANIFEST: &str = "fuzz/Cargo.toml";
/// 漏洞始终失败；unsound 与 yanked 也拦。unmaintained 只打印：上游没有替代版本时拦住它只能靠 ignore，而 ignore 会连同日后的漏洞一起放过。
pub(crate) const AUDIT_ARGS: [&str; 5] = ["audit", "--deny", "unsound", "--deny", "yanked"];

/// 根锁、fuzz 锁与 third_party 补丁都不带 ignore 审计，漏洞、unsound 与 yanked 都让步骤失败。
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
