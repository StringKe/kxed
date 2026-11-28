//! 示例在 macOS 上用 ad-hoc 签名加 hardened runtime 的副本运行：嵌入 kxed 与 WKWebView 要是需要 JIT 或关闭库校验之类的 entitlement，三种配置会在这里失败。

use anyhow::Result;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
pub fn prepare(bin: &Path) -> Result<PathBuf> {
    use crate::support;
    use anyhow::Context;
    use std::process::Command;
    let dir = bin.join("hardened");
    std::fs::create_dir_all(&dir)?;
    for name in ["kxed-tauri-example", "remote"] {
        std::fs::copy(bin.join(name), dir.join(name))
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
pub fn prepare(bin: &Path) -> Result<PathBuf> {
    Ok(bin.to_path_buf())
}
