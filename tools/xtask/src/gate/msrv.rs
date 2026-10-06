use crate::support::{self, toolchain};
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

/// 后续各步都用当前 PATH 上的工具链编译；版本对不上时它们的结论不能证明 `rust-version`。
pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let toolchain = std::fs::read_to_string(root.join("rust-toolchain.toml"))
        .context("could not read rust-toolchain.toml")?;
    let metadata = support::cargo_metadata(&root)?;
    let declared: Vec<(String, String)> = metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?
        .iter()
        .map(|package| {
            let name = package["name"].as_str().unwrap_or_default().to_owned();
            let version = package["rust_version"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            (name, version)
        })
        .collect();
    let rustc = support::output(Command::new("rustc").current_dir(&root).arg("--version"))?;
    let proxy_dir = toolchain::pinned().map(|pinned| pinned.proxy_dir.as_path());
    let channel = check(
        &toolchain,
        &declared,
        &String::from_utf8_lossy(&rustc.stdout),
        proxy_dir,
    )?;
    println!("rust-version, rust-toolchain.toml and rustc agree on {channel}");
    Ok(())
}

pub(super) fn check(
    toolchain: &str,
    declared: &[(String, String)],
    rustc: &str,
    proxy_dir: Option<&Path>,
) -> Result<String> {
    let channel = toolchain::parse_channel(toolchain, "rust-toolchain.toml")?;
    let mismatched: Vec<String> = declared
        .iter()
        .filter(|(_, version)| *version != channel)
        .map(|(name, version)| {
            format!(
                "{name} ({})",
                if version.is_empty() { "unset" } else { version }
            )
        })
        .collect();
    if !mismatched.is_empty() {
        bail!(
            "rust-version must equal the rust-toolchain.toml channel {channel}: {}",
            mismatched.join(", ")
        );
    }
    let active = rustc.split_whitespace().nth(1).unwrap_or_default();
    if active != channel {
        let proxy = proxy_dir.map_or_else(
            || "the rustup proxy directory".to_owned(),
            |directory| directory.display().to_string(),
        );
        bail!("rustc resolved to {active}, not the rust-toolchain.toml channel {channel}; xtask pins RUSTUP_TOOLCHAIN={channel} and puts {proxy} first on PATH, so run `rustup toolchain install {channel}` and check that {proxy} holds the rustup proxies");
    }
    Ok(channel)
}

#[cfg(test)]
mod tests {
    use super::check;

    const TOOLCHAIN: &str = "[toolchain]\nchannel = \"1.98.1\"\nprofile = \"minimal\"\n";
    const RUSTC: &str = "rustc 1.98.1 (0f5e2a3b4 2026-09-10)\n";

    fn declared(versions: &[&str]) -> Vec<(String, String)> {
        versions
            .iter()
            .enumerate()
            .map(|(index, version)| (format!("crate-{index}"), (*version).to_owned()))
            .collect()
    }

    #[test]
    fn agreeing_versions_pass() {
        assert_eq!(
            check(TOOLCHAIN, &declared(&["1.98.1", "1.98.1"]), RUSTC, None).unwrap(),
            "1.98.1"
        );
    }

    #[test]
    fn a_package_with_another_or_no_rust_version_fails_by_name() {
        let error = check(TOOLCHAIN, &declared(&["1.98.1", "1.98", ""]), RUSTC, None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("crate-1 (1.98)") && error.contains("crate-2 (unset)"),
            "{error}"
        );
        assert!(!error.contains("crate-0"), "{error}");
    }

    #[test]
    fn an_unpinned_rustc_names_the_proxy_directory_and_the_channel() {
        let proxy = std::path::Path::new("/home/dev/.cargo/bin");
        let error = check(
            TOOLCHAIN,
            &declared(&["1.98.1"]),
            "rustc 1.98.0 (abc 2026-08-01)",
            Some(proxy),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("rustc resolved to 1.98.0"), "{error}");
        assert!(
            error.contains("RUSTUP_TOOLCHAIN=1.98.1")
                && error.contains("/home/dev/.cargo/bin first on PATH"),
            "{error}"
        );
        assert!(check("[toolchain]\n", &[], RUSTC, None).is_err());
    }
}
