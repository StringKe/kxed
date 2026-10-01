//! 本轮专用的 loop ext4 卷：`fsfreeze -f` 后写入阻塞在 D 状态，与 C5b 的 ENOSPC 立即报错互补。
//! 只冻结这里新挂的挂载点；日志、backing 文件与 xtask 自身都不在卷上。

use crate::support;
use anyhow::{Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

const SIZE_MIB: u64 = 256;

pub struct Volume {
    mount: PathBuf,
    _root: tempfile::TempDir,
}

impl Volume {
    pub fn create() -> Result<Self> {
        let root = tempfile::Builder::new()
            .prefix("kxed-slow-disk-")
            .tempdir()?;
        let image = root.path().join("volume.ext4");
        File::create(&image)?.set_len(SIZE_MIB << 20)?;
        support::run(Command::new("mkfs.ext4").args(["-q", "-F"]).arg(&image))?;
        let mount = root.path().join("mnt");
        std::fs::create_dir(&mount)?;
        support::run(
            Command::new("mount")
                .args(["-o", "loop"])
                .arg(&image)
                .arg(&mount),
        )
        .context("loop-mounting the ext4 image")?;
        let volume = Self { mount, _root: root };
        support::run(Command::new("mountpoint").arg("-q").arg(&volume.mount))
            .context("the loop volume is not a mount point; refusing to freeze it")?;
        Ok(volume)
    }

    pub fn dir(&self) -> &Path {
        &self.mount
    }

    pub fn freeze(&self) -> Result<Freeze<'_>> {
        support::run(Command::new("fsfreeze").arg("-f").arg(&self.mount))?;
        Ok(Freeze {
            mount: &self.mount,
            active: true,
        })
    }
}

/// 冻结期间失败或 panic 时由 Drop 解冻：阻塞在冻结卷上的进程连 SIGKILL 都要等解冻才退出。
pub struct Freeze<'a> {
    mount: &'a Path,
    active: bool,
}

impl Freeze<'_> {
    /// 解冻失败时保留标记，由 Drop 再试一次。
    pub fn thaw(mut self) -> Result<()> {
        support::run(Command::new("fsfreeze").arg("-u").arg(self.mount))?;
        self.active = false;
        Ok(())
    }
}

impl Drop for Freeze<'_> {
    fn drop(&mut self) {
        if self.active {
            if let Err(error) = support::run(Command::new("fsfreeze").arg("-u").arg(self.mount)) {
                eprintln!("could not thaw {}: {error:#}", self.mount.display());
            }
        }
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        if let Err(error) = support::run(Command::new("umount").arg(&self.mount)) {
            eprintln!("could not unmount {}: {error:#}", self.mount.display());
        }
    }
}
