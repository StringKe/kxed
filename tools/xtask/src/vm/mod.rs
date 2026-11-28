//! 多机放置的本机 QEMU 环境：一台控制机 guest 加三台节点 guest，独立内核、网卡与时钟，经 HVF 在 Apple Silicon 上运行。
//! 节点之间与控制机走私网二层段（用户态集线器），guest 经 slirp 的 10.0.2.2 访问宿主上的数据库与 QMP。

mod binaries;
mod hub;
mod image;
mod layout;
mod provision;
mod qemu;
mod qmp;
mod seed;
mod session;
mod ssh;

use anyhow::{bail, Context, Result};
use layout::Guest;
use std::time::Duration;

pub use provision::key_value_url;
pub use session::{guest_url, run as run_on_controller, unavailable};

pub const USAGE: &str = "vm <up|provision|down|destroy|status|clock|build|push|run <binary> [args]|ssh <guest> <command>|qmp <guest> <stop|cont|status>>";
const BOOT_LIMIT: Duration = Duration::from_secs(600);

pub fn run(args: Vec<String>) -> Result<()> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["up"] => up(),
        ["provision"] => provision(),
        ["down"] => down(),
        ["destroy"] => destroy(),
        ["status"] => status(),
        ["hub"] => hub::serve(),
        ["build"] => binaries::build(),
        ["push"] => binaries::push(),
        ["run", binary, rest @ ..] => {
            let environment: Vec<(String, String)> = std::env::vars()
                .filter(|(name, _)| name.starts_with("KXED_BENCH_"))
                .collect();
            let (success, _) = session::run(binary, rest, &environment)?;
            if success {
                Ok(())
            } else {
                bail!("{binary} failed on the controller")
            }
        }
        ["clock"] => clock(),
        ["ssh", name, command] => {
            print!("{}", ssh::run(guest(name)?, command)?);
            Ok(())
        }
        ["qmp", name, command] => {
            println!("{}", qmp::execute(guest(name)?, command)?);
            Ok(())
        }
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

fn guest(name: &str) -> Result<Guest> {
    layout::find(name).with_context(|| format!("unknown guest {name}; choose ctl, n1, n2 or n3"))
}

fn up() -> Result<()> {
    let base = image::ensure()?;
    let firmware = qemu::firmware_directory()?;
    let public = std::fs::read_to_string(layout::private_key().with_extension("pub")).context(
        "generate the guest key first: ssh-keygen -t ed25519 -N '' -f .local/vm/id_ed25519",
    )?;
    let private = std::fs::read_to_string(layout::private_key())?;
    hub::start()?;
    for guest in layout::all() {
        qemu::prepare(guest, &base, &firmware)?;
        let iso = seed::build_iso(guest, &public, &private)?;
        qemu::start(guest, &firmware, &iso)?;
    }
    for guest in layout::all() {
        ssh::wait_ready(guest, BOOT_LIMIT)?;
        println!("{} ready on {}", guest.name, guest.address());
    }
    provision()?;
    status()
}

/// 开机后的配置：NFS 挂载、控制机上的 Redis 与 Valkey、对时；都是幂等的，环境已在运行时可单独重做。
fn provision() -> Result<()> {
    for guest in layout::NODES {
        provision::mount_shared(guest)?;
    }
    provision::key_value_stores()?;
    provision::align_clocks()
}

fn down() -> Result<()> {
    for guest in layout::all() {
        qemu::stop(guest)?;
    }
    hub::stop()
}

/// 删除叠加盘与种子，下一次 `up` 从基础镜像重建；基础镜像本身保留。
fn destroy() -> Result<()> {
    down()?;
    for guest in layout::all() {
        let directory = layout::guest_directory(guest);
        if directory.exists() {
            std::fs::remove_dir_all(&directory)?;
        }
    }
    Ok(())
}

fn status() -> Result<()> {
    for guest in layout::all() {
        let state = qmp::status(guest).unwrap_or_else(|_| "stopped".to_owned());
        let offset = provision::offset_micros(guest)
            .map_or_else(|_| "unreachable".to_owned(), |micros| format!("{micros}us"));
        println!(
            "{} {} qemu={state} clock_offset={offset}",
            guest.name,
            guest.address()
        );
    }
    Ok(())
}

fn clock() -> Result<()> {
    provision::align_clocks()?;
    for (guest, offset) in provision::check_clocks(Duration::from_millis(100))? {
        println!("{} clock offset {offset}us", guest.name);
    }
    Ok(())
}
