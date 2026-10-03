//! 容量受限的本轮专用文件系统：写满后 `write` 立即返回 ENOSPC，与 C5 的 fsfreeze 阻塞写入互补。
//! Linux 挂 16 MiB tmpfs（非 root 时用 `sudo -n`），macOS 建 16 MiB RAM disk（无需 root）。

use crate::support;
use anyhow::{ensure, Context, Result};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const SIZE_MIB: usize = 16;

pub struct Volume {
    dir: PathBuf,
    linux_root: Option<tempfile::TempDir>,
    device: Option<String>,
    filler: PathBuf,
}

impl Volume {
    pub fn create() -> Result<Self> {
        let name = format!("kxed-enospc-{}", support::random_hex(4)?);
        if cfg!(target_os = "macos") {
            Self::create_macos(&name)
        } else {
            Self::create_linux(&name)
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 以 1 MiB、4 KiB、1 字节递减写入，直到最后一字节也返回 ENOSPC，卷上没有可分配空间。
    pub fn fill(&self) -> Result<()> {
        let mut file = File::create(&self.filler)?;
        for chunk in [1 << 20, 4096, 1] {
            let buffer = vec![0_u8; chunk];
            loop {
                match file.write_all(&buffer) {
                    Ok(()) => {}
                    Err(error) if error.raw_os_error() == Some(libc::ENOSPC) => break,
                    Err(error) => return Err(error).context("filling the volume"),
                }
            }
        }
        let _ = file.sync_all();
        Ok(())
    }

    pub fn free(&self) -> Result<()> {
        std::fs::remove_file(&self.filler).context("removing the filler file")
    }

    fn create_linux(name: &str) -> Result<Self> {
        let root = tempfile::Builder::new().prefix(name).tempdir()?;
        let dir = root.path().to_path_buf();
        let options = format!("size={SIZE_MIB}m,mode=0777");
        let target = path_str(&dir)?;
        privileged(&["mount", "-t", "tmpfs", "-o", &options, name, target])
            .context("mounting tmpfs needs root or passwordless sudo")?;
        Ok(Self {
            filler: dir.join("filler.bin"),
            dir,
            linux_root: Some(root),
            device: None,
        })
    }

    fn create_macos(name: &str) -> Result<Self> {
        let sectors = format!("ram://{}", SIZE_MIB * 2048);
        let mut attach = Command::new("hdiutil");
        attach.args(["attach", "-nomount", &sectors]);
        let output = support::output(&mut attach)?;
        let device = String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .next()
            .map(str::to_owned)
            .context("hdiutil printed no device")?;
        let mut volume = Self {
            dir: PathBuf::from("/Volumes").join(name),
            linux_root: None,
            device: Some(device.clone()),
            filler: PathBuf::from("/Volumes").join(name).join("filler.bin"),
        };
        let mut erase = Command::new("diskutil");
        erase.args(["erasevolume", "HFS+", name, &device]);
        if let Err(error) = support::run(&mut erase) {
            volume.release();
            return Err(error);
        }
        ensure!(
            volume.dir.is_dir(),
            "{} was not mounted",
            volume.dir.display()
        );
        Ok(volume)
    }

    fn release(&mut self) {
        let result = match (&self.device, &self.linux_root) {
            (Some(device), _) => {
                let mut detach = Command::new("hdiutil");
                detach.args(["detach", "-force", device]);
                support::run(&mut detach)
            }
            (None, Some(_)) => path_str(&self.dir).and_then(|dir| privileged(&["umount", dir])),
            (None, None) => Ok(()),
        };
        self.device = None;
        self.linux_root = None;
        if let Err(error) = result {
            eprintln!("could not release {}: {error:#}", self.dir.display());
        }
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        self.release();
    }
}

fn path_str(path: &Path) -> Result<&str> {
    path.to_str().context("volume path is not UTF-8")
}

#[allow(unsafe_code)]
fn privileged(args: &[&str]) -> Result<()> {
    // SAFETY: geteuid 没有前置条件，只读取进程凭据；std 没有对应的安全封装。
    let root = unsafe { libc::geteuid() } == 0;
    let mut command = if root {
        Command::new(args[0])
    } else {
        Command::new("sudo")
    };
    if root {
        command.args(&args[1..]);
    } else {
        command.arg("-n").args(args);
    }
    support::run(&mut command)
}
