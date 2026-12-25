use super::layout::{self, CONTROLLER, CONTROLLER_BINARY_DIR, Guest, NODE_BINARY_DIR, NODES};
use super::ssh;
use crate::support;
use anyhow::{Context, Result, bail};
use std::process::Command;

/// 场景用到的全部 bench binary：控制机运行编排进程，节点上运行同名 worker 与 `kxed-resident-node`。
pub const BINARIES: [&str; 3] = [
    "kxed-resident-orchestrator",
    "kxed-resident-node",
    "kxed-task-orchestrator",
];
const IMAGE_VARIABLE: &str = "KXED_VM_BUILD_IMAGE";
const TARGET_VOLUME: &str = "kxed-vm-target-bookworm:/target";
const CARGO_VOLUME: &str = "kxed-vm-cargo:/cargo";

/// guest 是 Debian 12：用同一发行版的构建镜像才能保证链接的 glibc 不高于 guest；macOS 产物不能进 Linux guest，所以在容器里构建到独立 volume，不碰本机 `target/`。
fn image() -> Result<String> {
    if let Ok(image) = std::env::var(IMAGE_VARIABLE) {
        return Ok(image);
    }
    let toolchain = std::fs::read_to_string(support::workspace_root().join("rust-toolchain.toml"))?;
    let channel = toolchain
        .lines()
        .find_map(|line| line.trim().strip_prefix("channel = "))
        .map(|value| value.trim_matches('"'))
        .context("rust-toolchain.toml has no channel")?;
    Ok(support::registry::hub_image(&format!(
        "rust:{channel}-bookworm"
    )))
}

pub fn build() -> Result<()> {
    let image = image()?;
    support::require_images(&[(image.as_str(), "cargo xtask vm build")])?;
    let root = support::workspace_root();
    std::fs::create_dir_all(layout::binaries())?;
    let mut cargo = vec!["cargo build --locked --release -p kxed-bench".to_owned()];
    cargo.extend(BINARIES.iter().map(|name| format!("--bin {name}")));
    let copy: Vec<String> = BINARIES
        .iter()
        .map(|name| format!("/target/release/{name}"))
        .collect();
    let script = format!("{} && cp {} /out/", cargo.join(" "), copy.join(" "));
    support::run(
        Command::new("docker")
            .args(["run", "--rm", "-w", "/src"])
            .args(["-e", "CARGO_TARGET_DIR=/target", "-e", "CARGO_HOME=/cargo"])
            .args(["-v", &format!("{}:/src", root.display())])
            .args(["-v", &format!("{}:/out", layout::binaries().display())])
            .args(["-v", TARGET_VOLUME, "-v", CARGO_VOLUME])
            .args([image.as_str(), "sh", "-c", &script]),
    )
}

/// 节点目录与控制机目录各放一份同样的文件：ssh launcher 在首次启动某个 binary 前核对远端摘要等于控制机本地文件。
pub fn push() -> Result<()> {
    for name in BINARIES {
        if !layout::binaries().join(name).exists() {
            bail!("{name} is not built; run `cargo xtask vm build`");
        }
    }
    for guest in std::iter::once(CONTROLLER).chain(NODES) {
        let directory = directory_of(guest);
        for name in BINARIES {
            ssh::copy(
                guest,
                &layout::binaries().join(name),
                &format!("{directory}/{name}.new"),
            )?;
            ssh::run(
                guest,
                &format!(
                    "chmod +x {directory}/{name}.new && mv -f {directory}/{name}.new {directory}/{name}"
                ),
            )?;
        }
    }
    Ok(())
}

fn directory_of(guest: Guest) -> &'static str {
    if guest.is_controller() {
        CONTROLLER_BINARY_DIR
    } else {
        NODE_BINARY_DIR
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_and_nodes_use_their_own_binary_directories() {
        assert_eq!(directory_of(CONTROLLER), "/opt/kxed/ctl");
        assert_eq!(directory_of(NODES[0]), "/opt/kxed/bin");
    }
}
