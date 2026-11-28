use super::layout;
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha512};
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;

const BASE_URL: &str = "https://cloud.debian.org/images/cloud/bookworm/latest";
/// 带完整内核模块的 generic 镜像：genericcloud 的精简内核没有 nfsd 与 netfilter 全套模块，放置测试用不了。
const IMAGE: &str = "debian-12-generic-arm64.qcow2";

pub fn base() -> PathBuf {
    layout::directory().join(IMAGE)
}

/// 镜像按 Debian 发布的 SHA512SUMS 校验；校验失败的文件不保留，避免下次当作可用镜像。
pub fn ensure() -> Result<PathBuf> {
    let path = base();
    if path.exists() {
        return Ok(path);
    }
    std::fs::create_dir_all(layout::directory())?;
    let partial = path.with_extension("partial");
    crate::support::run(
        Command::new("curl")
            .args(["--fail", "--location", "--silent", "--show-error", "-o"])
            .arg(&partial)
            .arg(format!("{BASE_URL}/{IMAGE}")),
    )?;
    let sums = crate::support::output(Command::new("curl").args([
        "--fail",
        "--location",
        "--silent",
        &format!("{BASE_URL}/SHA512SUMS"),
    ]))?;
    let expected = expected_digest(&String::from_utf8_lossy(&sums.stdout))?;
    let actual = digest(&partial)?;
    if actual != expected {
        std::fs::remove_file(&partial)?;
        bail!("{IMAGE} sha512 {actual} does not match the published {expected}");
    }
    std::fs::rename(&partial, &path)?;
    Ok(path)
}

fn expected_digest(sums: &str) -> Result<String> {
    sums.lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .find(|(_, name)| name.trim() == IMAGE)
        .map(|(sum, _)| sum.to_owned())
        .with_context(|| format!("SHA512SUMS has no entry for {IMAGE}"))
}

fn digest(path: &std::path::Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha512::new();
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_published_digest_is_picked_by_exact_file_name() {
        let sums = format!(
            "aaa  debian-12-generic-arm64.tar.xz\nbbb  {IMAGE}\nccc  debian-12-genericcloud-arm64.qcow2\n"
        );
        assert_eq!(expected_digest(&sums).unwrap(), "bbb");
        assert!(expected_digest("ccc  other.qcow2\n").is_err());
    }
}
