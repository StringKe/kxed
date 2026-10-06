//! xtask 启动时把子进程的 rustc 与 cargo 固定到 `rust-toolchain.toml` 的 channel：
//! mise 等工具会把自己的 shim 放在 PATH 前面并导出 `RUSTUP_TOOLCHAIN`，门禁结论因此随调用 shell 漂移。

use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, PartialEq)]
pub struct Pinned {
    pub channel: String,
    pub proxy_dir: PathBuf,
}

static PINNED: OnceLock<Pinned> = OnceLock::new();

/// 在创建任何线程与子进程之前调用，env 修改不会与读取并发。
pub fn pin() -> Result<()> {
    let root = super::workspace_root();
    let toolchain = std::fs::read_to_string(root.join("rust-toolchain.toml"))
        .context("could not read rust-toolchain.toml")?;
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cargo")))
        .context("neither CARGO_HOME nor HOME is set; cannot locate the rustup proxies")?;
    let pinned = plan(&toolchain, &cargo_home)?;
    std::env::set_var("RUSTUP_TOOLCHAIN", &pinned.channel);
    std::env::set_var(
        "PATH",
        prepend(
            &pinned.proxy_dir,
            std::env::var_os("PATH").unwrap_or_default(),
        )?,
    );
    std::env::remove_var("RUSTC");
    std::env::remove_var("RUSTDOC");
    let _ = PINNED.set(pinned);
    Ok(())
}

/// `pin` 生效后的 channel 与 proxy 目录；单测与未调用 `pin` 的路径返回 `None`。
pub fn pinned() -> Option<&'static Pinned> {
    PINNED.get()
}

pub(crate) fn plan(toolchain: &str, cargo_home: &Path) -> Result<Pinned> {
    let channel = parse_channel(toolchain, "rust-toolchain.toml")?;
    let proxy_dir = cargo_home.join("bin");
    if !proxy_dir.join("rustup").is_file() {
        bail!(
            "rustup proxy not found in {}; install rustup so cargo xtask can pin {channel}",
            proxy_dir.display()
        );
    }
    Ok(Pinned { channel, proxy_dir })
}

pub(crate) fn prepend(directory: &Path, path: OsString) -> Result<OsString> {
    let rest = std::env::split_paths(&path).filter(|entry| entry != directory);
    std::env::join_paths(std::iter::once(directory.to_path_buf()).chain(rest))
        .context("PATH contains an entry that cannot be joined")
}

/// toolchain 文件只需要 `channel` 一项，按行读取即可，不为此引入 toml 解析依赖。
pub fn parse_channel(toolchain: &str, label: &str) -> Result<String> {
    toolchain
        .lines()
        .filter_map(|line| line.trim().strip_prefix("channel"))
        .filter_map(|rest| rest.trim_start().strip_prefix('='))
        .map(|value| value.trim().trim_matches('"').to_string())
        .find(|channel| !channel.is_empty())
        .with_context(|| format!("{label} has no channel"))
}

#[cfg(test)]
mod tests {
    use super::{parse_channel, plan, prepend};
    use std::ffi::OsString;
    use std::path::Path;

    const TOOLCHAIN: &str = "[toolchain]\nchannel = \"1.98.1\"\nprofile = \"minimal\"\n";

    #[test]
    fn the_channel_is_read_from_either_toolchain_file() {
        assert_eq!(parse_channel(TOOLCHAIN, "root").unwrap(), "1.98.1");
        assert_eq!(
            parse_channel("[toolchain]\nchannel=\"nightly-2026-10-01\"\n", "fuzz").unwrap(),
            "nightly-2026-10-01"
        );
        let error =
            parse_channel("[toolchain]\nchannel = \"\"\n", "fuzz/rust-toolchain.toml").unwrap_err();
        assert!(
            error
                .to_string()
                .contains("fuzz/rust-toolchain.toml has no channel"),
            "{error}"
        );
    }

    #[test]
    fn the_rustup_proxy_must_exist_under_cargo_home() {
        let home = tempfile::tempdir().unwrap();
        let error = plan(TOOLCHAIN, home.path()).unwrap_err().to_string();
        assert!(
            error.contains(&home.path().join("bin").display().to_string()),
            "{error}"
        );
        assert!(error.contains("1.98.1"), "{error}");
        std::fs::create_dir(home.path().join("bin")).unwrap();
        std::fs::write(home.path().join("bin/rustup"), "").unwrap();
        let pinned = plan(TOOLCHAIN, home.path()).unwrap();
        assert_eq!(pinned.channel, "1.98.1");
        assert_eq!(pinned.proxy_dir, home.path().join("bin"));
    }

    #[test]
    fn the_proxy_directory_moves_to_the_front_of_path_once() {
        let proxy = Path::new("/home/dev/.cargo/bin");
        let path = OsString::from("/mise/shims:/home/dev/.cargo/bin:/usr/bin");
        assert_eq!(
            prepend(proxy, path).unwrap(),
            OsString::from("/home/dev/.cargo/bin:/mise/shims:/usr/bin")
        );
    }
}
