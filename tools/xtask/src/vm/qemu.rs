use super::layout::{self, Guest};
use super::qmp;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub const BINARY: &str = "qemu-system-aarch64";
const CPUS: u8 = 2;
const MEMORY_MIB: u32 = 2048;
const DISK_GIB: u32 = 12;

/// 固件在 qemu 安装目录的 `share/qemu`，brew 的 bin 是指向 Cellar 的符号链接，所以先解析再回退两级。
pub fn firmware_directory() -> Result<PathBuf> {
    let output = Command::new("which")
        .arg(BINARY)
        .output()
        .context("could not run which")?;
    let found = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || found.is_empty() {
        bail!("{BINARY} is not installed; run `brew install qemu`");
    }
    let real = std::fs::canonicalize(&found).with_context(|| format!("resolve {found}"))?;
    let root = real
        .parent()
        .and_then(Path::parent)
        .context("qemu install has no prefix")?;
    Ok(root.join("share").join("qemu"))
}

pub fn disk(guest: Guest) -> PathBuf {
    layout::guest_directory(guest).join("disk.qcow2")
}

fn variables(guest: Guest) -> PathBuf {
    layout::guest_directory(guest).join("vars.fd")
}

fn pidfile(guest: Guest) -> PathBuf {
    layout::guest_directory(guest).join("qemu.pid")
}

pub fn console(guest: Guest) -> PathBuf {
    layout::guest_directory(guest).join("console.log")
}

/// 命令行是纯函数：端口、MAC 与私网组播地址都来自 `layout`，测试直接核对。
pub fn arguments(guest: Guest, firmware: &Path, base_seed: &Path) -> Vec<String> {
    let pairs: Vec<(&str, String)> = vec![
        ("-name", guest.name.to_owned()),
        ("-machine", "virt,highmem=on".to_owned()),
        ("-accel", "hvf".to_owned()),
        ("-cpu", "host".to_owned()),
        ("-smp", CPUS.to_string()),
        ("-m", MEMORY_MIB.to_string()),
        (
            "-drive",
            format!(
                "if=pflash,format=raw,readonly=on,file={}",
                firmware.join("edk2-aarch64-code.fd").display()
            ),
        ),
        (
            "-drive",
            format!("if=pflash,format=raw,file={}", variables(guest).display()),
        ),
        (
            "-drive",
            format!("if=virtio,format=qcow2,file={}", disk(guest).display()),
        ),
        (
            "-drive",
            format!(
                "if=virtio,format=raw,readonly=on,file={}",
                base_seed.display()
            ),
        ),
        (
            "-netdev",
            format!(
                "user,id=uplink,hostfwd=tcp:127.0.0.1:{}-:22",
                guest.ssh_port()
            ),
        ),
        (
            "-device",
            format!("virtio-net-pci,netdev=uplink,mac={}", guest.mac(0)),
        ),
        (
            "-netdev",
            format!(
                "stream,id=lan,server=off,addr.type=unix,addr.path={}",
                layout::hub_socket().display()
            ),
        ),
        (
            "-device",
            format!("virtio-net-pci,netdev=lan,mac={}", guest.mac(1)),
        ),
        ("-device", "virtio-rng-pci".to_owned()),
        (
            "-qmp",
            format!("tcp:127.0.0.1:{},server=on,wait=off", guest.qmp_port()),
        ),
        ("-display", "none".to_owned()),
        ("-serial", format!("file:{}", console(guest).display())),
        ("-pidfile", pidfile(guest).display().to_string()),
        ("-daemonize", String::new()),
    ];
    pairs
        .into_iter()
        .flat_map(|(flag, value)| {
            let mut words = vec![flag.to_owned()];
            if !value.is_empty() {
                words.push(value);
            }
            words
        })
        .collect()
}

/// 第一次使用时从基础镜像建 qcow2 叠加盘并复制 UEFI 变量；已有磁盘原样保留，cloud-init 只在首次启动生效。
pub fn prepare(guest: Guest, base: &Path, firmware: &Path) -> Result<bool> {
    let directory = layout::guest_directory(guest);
    std::fs::create_dir_all(&directory)?;
    let fresh = !disk(guest).exists();
    if fresh {
        crate::support::run(
            Command::new("qemu-img")
                .args(["create", "-f", "qcow2", "-F", "qcow2", "-b"])
                .arg(base)
                .arg(disk(guest))
                .arg(format!("{DISK_GIB}G")),
        )?;
        std::fs::copy(firmware.join("edk2-arm-vars.fd"), variables(guest))?;
    }
    Ok(fresh)
}

pub fn is_running(guest: Guest) -> bool {
    qmp::connect(guest).is_ok()
}

pub fn start(guest: Guest, firmware: &Path, seed: &Path) -> Result<()> {
    if is_running(guest) {
        return Ok(());
    }
    crate::support::run(Command::new(BINARY).args(arguments(guest, firmware, seed)))
}

/// `quit` 之后 qemu 立刻退出，不给 guest 机会干净关机；叠加盘是可重建的测试资产，所以不需要 ACPI 关机往返。
pub fn stop(guest: Guest) -> Result<()> {
    if !is_running(guest) {
        return Ok(());
    }
    qmp::execute(guest, "quit")?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while is_running(guest) {
        if Instant::now() >= deadline {
            bail!("{} did not exit after quit", guest.name);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_wires_hvf_ssh_forwarding_qmp_and_the_private_segment() {
        let words = arguments(layout::NODES[1], Path::new("/fw"), Path::new("/seed.iso")).join(" ");
        assert!(words.contains("-accel hvf"));
        assert!(words.contains("hostfwd=tcp:127.0.0.1:22212-:22"));
        assert!(words.contains("tcp:127.0.0.1:44212,server=on,wait=off"));
        assert!(words.contains("stream,id=lan,server=off,addr.type=unix,addr.path="));
        assert!(words.contains("mac=52:54:00:77:01:0c"));
        assert!(words.ends_with("-daemonize"));
    }
}
