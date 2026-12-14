//! macOS Hardened Runtime 签名辅助（与零高危 entitlement 校验）。

use anyhow::Result;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
pub fn prepare(bin_dir: &Path, binaries: &[&str]) -> Result<PathBuf> {
    use crate::support;
    use anyhow::Context;
    use std::process::Command;
    let dir = bin_dir.join("hardened");
    std::fs::create_dir_all(&dir)?;
    for name in binaries {
        std::fs::copy(bin_dir.join(name), dir.join(name))
            .with_context(|| format!("could not copy {name}"))?;
        for args in [
            &["--force", "--options", "runtime", "-s", "-"][..],
            &["--verify", "--strict", "--deep"][..],
        ] {
            support::run(
                Command::new("codesign")
                    .current_dir(&dir)
                    .args(args)
                    .arg(name),
            )?;
        }
    }
    Ok(dir)
}

#[cfg(not(target_os = "macos"))]
pub fn prepare(bin_dir: &Path, _binaries: &[&str]) -> Result<PathBuf> {
    Ok(bin_dir.to_path_buf())
}
