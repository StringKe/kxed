use super::super::partition::docker;
use crate::support;
use anyhow::{ensure, Context, Result};
use std::process::Command;

pub(super) const CURRENT: &str = "/target/livecell-notify-current";
pub(super) const OLD: &str = "/target/livecell-notify-old";
const WIRE: &str = "crates/plugins/src/livecell/forward/wire/mod.rs";
const LC_LINE: &str = "pub(crate) const LC_VERSION: u16 = ";

pub(super) fn images() -> Result<String> {
    let image = docker::rust_image();
    docker::build_linux(&image)?;
    save(&image, CURRENT)?;
    let temporary = tempfile::Builder::new()
        .prefix("kxed-notify-version-")
        .tempdir()?;
    let source = std::fs::read_to_string(support::workspace_root().join(WIRE))?;
    let old = temporary.path().join("wire.rs");
    std::fs::write(&old, previous_lc(&source)?)?;
    let root = format!("{}:/src", support::workspace_root().display());
    let overlay = format!("{}:/src/{WIRE}:ro", old.display());
    // 单文件挂载只改变基线节点的版本判定，不修改共用工作区，也不伪造接收计数。
    let outcome = compile(&image, &root, &overlay).and_then(|()| save(&image, OLD));
    // 写入新时间戳强制重编当前版本，避免源文件 mtime 早于基线产物时 Cargo 跳过重编。
    std::fs::write(&old, source)?;
    let restored = compile(&image, &root, &overlay);
    outcome?;
    restored?;
    Ok(image)
}

/// 把 `LC_VERSION` 减一，代表上一个与 HEAD 同 `HELLO_VERSION` 的 Livecell 转发版本。
fn previous_lc(source: &str) -> Result<String> {
    ensure!(
        source
            .lines()
            .filter(|line| line.starts_with(LC_LINE))
            .count()
            == 1,
        "{WIRE} must hold exactly one `{LC_LINE}N;` line"
    );
    let line = source
        .lines()
        .find(|line| line.starts_with(LC_LINE))
        .context("LC_VERSION line")?;
    let current: u16 = line[LC_LINE.len()..].trim_end_matches(';').parse()?;
    ensure!(current > 1, "LC_VERSION {current} has no previous version");
    Ok(source.replacen(line, &format!("{LC_LINE}{};", current - 1), 1))
}

fn compile(image: &str, root: &str, overlay: &str) -> Result<()> {
    support::run(Command::new("docker").args([
        "run",
        "--rm",
        "-v",
        root,
        "-v",
        "kxed-fly-cluster-target:/target",
        "-v",
        "kxed-fly-cluster-cargo:/cargo",
        "-v",
        overlay,
        "-w",
        "/src",
        "-e",
        "CARGO_TARGET_DIR=/target",
        "-e",
        "CARGO_HOME=/cargo",
        image,
        "cargo",
        "build",
        "--locked",
        "-p",
        "kxed-example-fly-tenant",
    ]))
}

fn save(image: &str, destination: &str) -> Result<()> {
    support::run(Command::new("docker").args([
        "run",
        "--rm",
        "-v",
        "kxed-fly-cluster-target:/target",
        image,
        "cp",
        "/target/debug/kxed-example-fly-tenant",
        destination,
    ]))
}

pub(super) fn cleanup(image: &str) -> Result<()> {
    support::run(Command::new("docker").args([
        "run",
        "--rm",
        "-v",
        "kxed-fly-cluster-target:/target",
        image,
        "rm",
        "-f",
        CURRENT,
        OLD,
    ]))
}

#[cfg(test)]
mod tests {
    use super::previous_lc;

    #[test]
    fn the_old_node_gets_the_version_below_the_current_one() {
        let source = "//! wire\npub(crate) const LC_VERSION: u16 = 6;\nconst OTHER: u16 = 6;\n";
        assert_eq!(
            previous_lc(source).unwrap(),
            "//! wire\npub(crate) const LC_VERSION: u16 = 5;\nconst OTHER: u16 = 6;\n"
        );
        assert!(previous_lc("const LC_VERSION: u16 = 6;").is_err());
        assert!(previous_lc("pub(crate) const LC_VERSION: u16 = 1;").is_err());
        let live =
            std::fs::read_to_string(crate::support::workspace_root().join(super::WIRE)).unwrap();
        assert!(previous_lc(&live).is_ok());
    }
}
