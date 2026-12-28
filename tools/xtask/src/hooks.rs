//! 安装与检查仓库自带的 `.githooks`。

use crate::support;
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

pub const USAGE: &str = "hooks install|status";

const HOOKS_DIR: &str = ".githooks";
const REQUIRED_HOOKS: &[&str] = &["pre-commit", "pre-push", "rustfmt.sh", "check-crates.sh"];

pub fn run(args: Vec<String>) -> Result<()> {
    match args.as_slice() {
        [cmd] if cmd == "install" => install(),
        [cmd] if cmd == "status" => status(),
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

fn install() -> Result<()> {
    let root = support::workspace_root();
    ensure_hook_files(&root)?;
    let mut cmd = Command::new("git");
    cmd.current_dir(&root)
        .args(["config", "core.hooksPath", HOOKS_DIR]);
    support::run(&mut cmd)?;
    println!("PASS git hooks installed (core.hooksPath = {HOOKS_DIR})");
    println!("  pre-commit: 分批检查暂存的 Rust 文件格式");
    println!("  pre-push:   纯文档运行 cargo xtask docs-check --strict-prose");
    println!(
        "              其他推送检查改动的 Rust 文件格式，用 cargo check --locked 检查直接改动的包"
    );
    println!("              改动 crates/livecell/web/ 时另在该目录运行 vp check");
    Ok(())
}

fn status() -> Result<()> {
    let root = support::workspace_root();
    let output = Command::new("git")
        .current_dir(&root)
        .args(["config", "--get", "core.hooksPath"])
        .output()
        .context("run git config --get core.hooksPath")?;
    let configured = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if configured == HOOKS_DIR {
        println!("PASS core.hooksPath = {HOOKS_DIR}");
        Ok(())
    } else {
        bail!(
            "core.hooksPath is {:?}, expected {HOOKS_DIR:?}; run `cargo xtask hooks install`",
            configured
        )
    }
}

fn ensure_hook_files(root: &Path) -> Result<()> {
    for name in REQUIRED_HOOKS {
        let path = root.join(HOOKS_DIR).join(name);
        if !path.is_file() {
            bail!("missing hook script: {}", path.display());
        }
        if name.ends_with(".sh") {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&path)?.permissions();
            if perms.mode() & 0o111 != 0o111 {
                perms.set_mode(perms.mode() | 0o755);
                std::fs::set_permissions(&path, perms)?;
            }
        }
    }
    Ok(())
}
