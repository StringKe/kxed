use anyhow::{Context, Result};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

pub fn parse_channel(toolchain: &str, label: &str) -> Result<String> {
    let table = toml::from_str::<toml::Table>(toolchain)
        .with_context(|| format!("{label} is not valid TOML"))?;
    table
        .get("toolchain")
        .and_then(|toolchain| toolchain.get("channel"))
        .and_then(toml::Value::as_str)
        .filter(|channel| !channel.is_empty())
        .map(str::to_owned)
        .with_context(|| format!("{label} has no channel"))
}

fn active_toolchain_bin() -> Option<&'static Path> {
    static BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    BIN.get_or_init(|| {
        let output = Command::new("rustup")
            .current_dir(super::workspace_root())
            .args(["which", "cargo"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8(output.stdout).ok()?;
        Path::new(path.trim()).parent().map(Path::to_path_buf)
    })
    .as_deref()
}

pub(crate) fn path_with_bin_first(bin: &Path, existing: Option<&OsStr>) -> Option<OsString> {
    let mut entries: Vec<PathBuf> = vec![bin.to_path_buf()];
    if let Some(current) = existing {
        for entry in std::env::split_paths(current) {
            if entry != bin {
                entries.push(entry);
            }
        }
    }
    std::env::join_paths(entries).ok()
}

/// 保证派生 `cargo`/`rustc`/`rustfmt` 子进程优先命中 `rust-toolchain.toml` 对应的真实 toolchain bin，
/// 避免 `mise` shim 排在 `PATH` 前面时在第三方依赖源码目录触发未信任 `mise.toml` 报错。
pub(crate) fn prepend_toolchain_bin(command: &mut Command) {
    let is_cargo = match Path::new(command.get_program())
        .file_name()
        .and_then(OsStr::to_str)
    {
        Some("cargo") => true,
        Some("rustc" | "rustfmt") => false,
        _ => return,
    };
    let Some(bin) = active_toolchain_bin() else {
        return;
    };
    let existing = command
        .get_envs()
        .find(|(key, _)| *key == OsStr::new("PATH"))
        .and_then(|(_, val)| val.map(OsStr::to_os_string))
        .or_else(|| std::env::var_os("PATH"));
    if let Some(joined) = path_with_bin_first(bin, existing.as_deref()) {
        command.env("PATH", joined);
    }
    if is_cargo {
        let rustc = bin.join(if cfg!(windows) { "rustc.exe" } else { "rustc" });
        if rustc.is_file() {
            command.env("RUSTC", rustc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_channel, path_with_bin_first};
    use std::path::Path;

    #[test]
    fn path_with_bin_first_prepends_toolchain_and_deduplicates() {
        let bin = Path::new("/rustup/toolchains/1.98.1/bin");
        let existing =
            std::env::join_paths([Path::new("/mise/shims"), bin, Path::new("/usr/bin")]).unwrap();
        let joined = path_with_bin_first(bin, Some(existing.as_os_str())).unwrap();
        let parts: Vec<_> = std::env::split_paths(&joined).collect();
        assert_eq!(
            parts,
            vec![
                bin.to_path_buf(),
                Path::new("/mise/shims").to_path_buf(),
                Path::new("/usr/bin").to_path_buf(),
            ]
        );
    }

    #[test]
    fn the_channel_is_read_from_either_toolchain_file() {
        assert_eq!(
            parse_channel(
                "[toolchain]\nchannel = \"1.98.1\"\nprofile = \"minimal\"\n",
                "root"
            )
            .unwrap(),
            "1.98.1"
        );
        assert_eq!(
            parse_channel("[toolchain]\nchannel=\"nightly-2026-10-01\"\n", "fuzz").unwrap(),
            "nightly-2026-10-01"
        );
        assert_eq!(
            parse_channel(
                "[toolchain]\nchannel = \"1.98.1\" # pinned\ncomponents = [\"rustfmt\"]\n",
                "root"
            )
            .unwrap(),
            "1.98.1"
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
}
