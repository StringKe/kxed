//! `clients/` 独立 workspace 管理：锁从根锁派生、防呆预检、格式/clippy/测试/advisory 检查与 tauri/webview 打包签名脚手架。

pub mod hardened;
pub mod package;
pub mod preflight;

use crate::support::{self, derived_lock};
use anyhow::{Context, Result, bail};
use std::process::Command;

pub const USAGE: &str = "clients lock | check | preflight <config-or-dist> | tauri <package|sign> [--dry-run] | webview <package|sign> [--dry-run]";
const MANIFEST: &str = "clients/Cargo.toml";
const LOCK_SPEC: derived_lock::Spec = derived_lock::Spec {
    manifest: MANIFEST,
    lock_path: "clients/Cargo.lock",
    refresh_command: "cargo xtask clients lock",
};

pub fn run(args: Vec<String>) -> Result<()> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match refs.as_slice() {
        ["lock"] => lock(),
        ["check"] => check(),
        ["preflight", path] => preflight::run_path(std::path::Path::new(path)),
        ["tauri", sub @ ..] => package::run_tauri(sub),
        ["webview", sub @ ..] => package::run_webview(sub),
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

fn clients_metadata(root: &std::path::Path) -> Result<serde_json::Value> {
    support::metadata(root, Some(MANIFEST))
        .context("clients/Cargo.lock is missing or stale; run `cargo xtask clients lock`")
}

pub fn lock() -> Result<()> {
    derived_lock::derive(&LOCK_SPEC, clients_metadata)
}

pub fn lock_current() -> Result<()> {
    derived_lock::check(&LOCK_SPEC, clients_metadata)
}

pub fn check() -> Result<()> {
    lock_current()?;
    let root = support::workspace_root();
    for args in commands() {
        support::run(
            Command::new("cargo")
                .current_dir(root.join("clients"))
                .env("CARGO_INCREMENTAL", "0")
                .args(args),
        )?;
    }
    Ok(())
}

pub fn commands() -> [&'static [&'static str]; 4] {
    [
        &["fmt", "--all", "--", "--check"],
        &[
            "clippy",
            "--locked",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        &["test", "--locked", "--workspace"],
        &["deny", "--locked", "check", "licenses"],
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn clients_check_covers_format_clippy_tests_and_deny() {
        let cmds = super::commands();
        assert_eq!(cmds.map(|args| args[0]), ["fmt", "clippy", "test", "deny"]);
        assert!(cmds.iter().all(|args| !args.contains(&"--ignore")));
    }
}
