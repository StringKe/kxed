//! `windows-check`：Windows 只保证编译；ring、libsqlite3-sys 等依赖的构建脚本要 MSVC 头文件与库，macOS 与 Linux 上没有，所以经 `cargo xwin` 下载 Windows SDK 后交叉 `check`，不链接、不运行。

use crate::support;
use anyhow::{bail, Result};
use std::process::Command;

const TARGET: &str = "x86_64-pc-windows-msvc";

/// benchmark crate 不在范围内；`kxed` 两组 feature 都要过，desktop 是独立 workspace。
pub(super) fn runs() -> [&'static [&'static str]; 4] {
    [
        &[
            "-p",
            "kxed-core",
            "-p",
            "kxed-runtime",
            "--features",
            "kxed-runtime/procedure-client",
        ],
        &["-p", "kxed"],
        &["-p", "kxed", "--features", "livecell-fly,object-store"],
        &[
            "--manifest-path",
            "desktop/Cargo.toml",
            "--workspace",
            "--all-targets",
        ],
    ]
}

/// 仓库自己的代码有 warning 也判 FAIL（Windows 分支没有 clippy 覆盖，未用的 cfg 分支只在这里暴露）；`third_party/` 的上游副本不算，它们的 warning 与本机构建相同。
pub fn run() -> Result<()> {
    let root = support::workspace_root();
    for packages in runs() {
        let output = support::output(
            Command::new("cargo")
                .current_dir(&root)
                .env("XWIN_ACCEPT_LICENSE", "1")
                .env("CARGO_INCREMENTAL", "0")
                .args(["xwin", "check", "--locked", "--target", TARGET])
                .args(packages),
        )?;
        let text = String::from_utf8_lossy(&output.stderr);
        eprint!("{text}");
        if !output.status.success() {
            bail!("cargo xwin check {} failed", packages.join(" "));
        }
        let own = warnings(&text);
        if !own.is_empty() {
            bail!(
                "the Windows build of {} warns:\n{}",
                packages.join(" "),
                own.join("\n")
            );
        }
    }
    Ok(())
}

/// cargo-xwin 不转发 `--message-format`，输出是 human 格式：`warning:` 标题行之后第一条 `-->` 行是位置。
fn warnings(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut pending = false;
    for line in text.lines() {
        if line.starts_with("warning: ") {
            pending = true;
        } else if let Some(at) = line.trim_start().strip_prefix("--> ") {
            if pending && !at.contains("third_party/") {
                found.push(at);
            }
            pending = false;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_check_covers_the_promised_packages_only() {
        let joined: Vec<String> = super::runs().iter().map(|args| args.join(" ")).collect();
        assert!(joined.iter().any(|run| run.contains("-p kxed-core")));
        assert!(joined.iter().any(|run| run == "-p kxed"));
        assert!(joined
            .iter()
            .any(|run| run.contains("livecell-fly,object-store")));
        assert!(joined.iter().any(|run| run.contains("desktop/Cargo.toml")));
        assert!(joined.iter().all(|run| !run.contains("bench")));
    }

    #[test]
    fn only_warnings_in_this_repository_fail_the_step() {
        let text = "warning: unused import\n --> third_party/sea-orm/src/value.rs:29:14\n  |\nwarning: variant `Terminate` is never constructed\n  --> crates/kxed/src/runtime/config/mod.rs:83:5\nerror: mismatched types\n --> crates/kxed/src/lib.rs:1:1\nwarning: `kxed` (lib) generated 1 warning";
        assert_eq!(
            super::warnings(text),
            ["crates/kxed/src/runtime/config/mod.rs:83:5"]
        );
    }
}
