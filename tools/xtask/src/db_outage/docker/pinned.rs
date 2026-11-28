//! 发布端口模式下每个容器也固定自己的 IP：默认 bridge 会把刚释放的地址分给下一个 `docker start` 的容器，宿主端口转发仍指向停机前地址，已停掉的数据源的连接就落到别的格子刚重启的数据源上，故障期间出现假的写入成功。

use anyhow::{bail, Context, Result};
use ipnet::Ipv4Net;
use std::net::Ipv4Addr;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const NETWORK: &str = "kxed-c4-pinned";
const SUBNET: &str = "172.29.64.0/20";
/// 低位留给 docker 动态分配；进程内按计数递增，进程之间从时间决定的不同起点开始，并发或残留容器的地址不会被复用。
const FIRST_HOST: usize = 63;
const SPREAD: usize = 3000;

static READY: OnceLock<std::result::Result<(), String>> = OnceLock::new();
static NEXT: OnceLock<AtomicUsize> = OnceLock::new();

pub fn next_address() -> Result<Ipv4Addr> {
    let ready = READY.get_or_init(|| match cfg!(test) {
        true => Ok(()),
        false => ensure_network().map_err(|error| format!("{error:#}")),
    });
    if let Err(error) = ready {
        bail!("{error}");
    }
    let next = NEXT.get_or_init(|| AtomicUsize::new(start()));
    address(SUBNET.parse()?, next.fetch_add(1, Ordering::Relaxed))
}

fn start() -> usize {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos() as usize);
    FIRST_HOST + nanos % SPREAD
}

fn address(subnet: Ipv4Net, index: usize) -> Result<Ipv4Addr> {
    subnet
        .hosts()
        .nth(index)
        .with_context(|| format!("{SUBNET} has no host address at index {index}"))
}

fn ensure_network() -> Result<()> {
    let exists = Command::new("docker")
        .args(["network", "inspect", NETWORK])
        .output()
        .context("could not run docker")?
        .status
        .success();
    if exists {
        return Ok(());
    }
    let created = Command::new("docker")
        .args(["network", "create", "--subnet", SUBNET, NETWORK])
        .output()
        .context("could not run docker")?;
    // 另一个并发的 xtask 进程刚建好同名网络时 create 失败，再查一次即可。
    if !created.status.success() && !network_exists() {
        bail!(
            "docker network create {NETWORK} failed: {}",
            String::from_utf8_lossy(&created.stderr).trim()
        );
    }
    Ok(())
}

fn network_exists() -> bool {
    Command::new("docker")
        .args(["network", "inspect", NETWORK])
        .output()
        .is_ok_and(|output| output.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_stay_inside_the_subnet_and_run_out_with_an_error() {
        let subnet: Ipv4Net = SUBNET.parse().unwrap();
        assert_eq!(address(subnet, 63).unwrap().to_string(), "172.29.64.64");
        assert!(address(subnet, 10_000).is_err());
        const { assert!(FIRST_HOST + SPREAD + 1000 < 4094) };
    }
}
