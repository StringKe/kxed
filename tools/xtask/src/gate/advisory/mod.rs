mod patched;
#[cfg(test)]
mod tests;

use crate::support;
use anyhow::Result;
use std::path::Path;
use std::process::Command;

const FUZZ_MANIFEST: &str = "fuzz/Cargo.toml";

/// 根锁、fuzz 锁与 third_party 补丁都不带 ignore 审计，任何 advisory 都让步骤失败。
pub fn run() -> Result<()> {
    let root = support::workspace_root();
    audit(&root, "Cargo.lock")?;
    audit(&root, "fuzz/Cargo.lock")?;
    patched::audit(&root)
}

fn audit(root: &Path, lock: &str) -> Result<()> {
    support::run(
        Command::new("cargo")
            .current_dir(root)
            .args(["audit", "--file", lock]),
    )
}
