//! 数据源容器的接入方式：默认经宿主 127.0.0.1 的发布端口；设置 `KXED_DB_OUTAGE_DOCKER_NETWORK` 时容器接入该 docker 网络，客户端直连容器地址，Linux 宿主上不经端口代理与 DNAT。

use super::pinned;
use crate::support::ports::Ports;
use anyhow::{bail, Context, Result};
use ipnet::Ipv4Net;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const NETWORK: &str = "KXED_DB_OUTAGE_DOCKER_NETWORK";
/// 网段低位是 docker 动态分配给同网络其他容器的地址，本轮从第 64 个主机地址起分配。
const FIRST_HOST: usize = 63;

pub enum Placement {
    Published,
    /// `docker start` 会给未指定地址的容器重新分配 IP，连接串里的地址就失效了，所以每个容器固定 `--ip`，地址只增不复用。
    Network {
        name: String,
        subnet: Ipv4Net,
        next: AtomicUsize,
    },
}

pub struct Placed {
    pub args: Vec<String>,
    pub endpoint: SocketAddrV4,
    pub published: bool,
}

impl Placement {
    pub fn from_env() -> Result<Self> {
        Self::select(std::env::var(NETWORK).ok(), inspect_subnets)
    }

    fn select(name: Option<String>, inspect: impl FnOnce(&str) -> Result<String>) -> Result<Self> {
        match name.filter(|name| !name.is_empty()) {
            None => Ok(Self::Published),
            Some(name) => {
                let subnets = inspect(&name)?;
                Self::network(name, &subnets)
            }
        }
    }

    /// `subnets` 是 `docker network inspect` 列出的全部网段，取第一个 IPv4 网段。
    fn network(name: String, subnets: &str) -> Result<Self> {
        let Some(subnet) = subnets
            .split_whitespace()
            .find_map(|text| text.parse::<Ipv4Net>().ok())
        else {
            bail!("docker network {name} has no IPv4 subnet: {subnets:?}");
        };
        Ok(Self::Network {
            name,
            subnet,
            next: AtomicUsize::new(0),
        })
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Published => "published ports on 127.0.0.1".to_owned(),
            Self::Network { name, subnet, .. } => format!("docker network {name} ({subnet})"),
        }
    }

    /// 宿主端口由本进程选定：`docker start` 会重新分配未指定的宿主端口，导致应用连接串里的初始端口失效。
    pub fn place(&self, container_port: u16) -> Result<Placed> {
        match self {
            Self::Published => {
                let port = Ports::new()?.tcp()?;
                let ip = pinned::next_address()?;
                Ok(Placed {
                    args: vec![
                        "-p".to_owned(),
                        format!("127.0.0.1:{port}:{container_port}"),
                        "--network".to_owned(),
                        pinned::NETWORK.to_owned(),
                        "--ip".to_owned(),
                        ip.to_string(),
                    ],
                    endpoint: SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
                    published: true,
                })
            }
            Self::Network { name, subnet, next } => {
                let index = FIRST_HOST + next.fetch_add(1, Ordering::Relaxed);
                let Some(ip) = subnet.hosts().nth(index) else {
                    bail!("docker network {name} ({subnet}) has no host address at index {index}");
                };
                Ok(Placed {
                    args: vec![
                        "--network".to_owned(),
                        name.clone(),
                        "--ip".to_owned(),
                        ip.to_string(),
                    ],
                    endpoint: SocketAddrV4::new(ip, container_port),
                    published: false,
                })
            }
        }
    }
}

fn inspect_subnets(name: &str) -> Result<String> {
    let output = Command::new("docker")
        .args(["network", "inspect", "-f"])
        .arg("{{range .IPAM.Config}}{{.Subnet}} {{end}}")
        .arg(name)
        .output()
        .context("could not run docker")?;
    if !output.status.success() {
        bail!(
            "{NETWORK}={name}: docker network inspect failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_network_placement_pins_increasing_addresses_on_the_container_port() {
        let placement = Placement::network("kxed-c4-lan".to_owned(), "172.29.88.0/24").unwrap();
        let first = placement.place(6379).unwrap();
        assert_eq!(
            first.args,
            ["--network", "kxed-c4-lan", "--ip", "172.29.88.64"]
        );
        assert_eq!(first.endpoint.to_string(), "172.29.88.64:6379");
        assert!(!first.published);
        let second = placement.place(5432).unwrap();
        assert_eq!(second.endpoint.to_string(), "172.29.88.65:5432");
    }

    #[test]
    fn the_first_ipv4_subnet_is_used_when_the_network_is_dual_stack() {
        let placement = Placement::network("dual".to_owned(), "fd00:1::/64 10.9.0.0/16 ").unwrap();
        assert_eq!(placement.describe(), "docker network dual (10.9.0.0/16)");
        assert_eq!(
            placement.place(4000).unwrap().endpoint.to_string(),
            "10.9.0.64:4000"
        );
    }

    #[test]
    fn a_network_without_ipv4_or_with_no_addresses_left_is_rejected() {
        let error = Placement::network("v6".to_owned(), "fd00:1::/64")
            .err()
            .unwrap();
        assert!(error.to_string().contains("no IPv4 subnet"), "{error}");
        let small = Placement::network("small".to_owned(), "10.0.0.0/26").unwrap();
        let error = small.place(6379).err().unwrap();
        assert!(error.to_string().contains("no host address"), "{error}");
    }

    #[test]
    fn an_unset_or_empty_network_keeps_published_ports_without_inspecting_docker() {
        for name in [None, Some(String::new())] {
            let placement = Placement::select(name, |_| panic!("inspected")).unwrap();
            assert!(matches!(placement, Placement::Published));
        }
        let placement = Placement::select(Some("lan".to_owned()), |name| {
            assert_eq!(name, "lan");
            Ok("192.168.5.0/24\n".to_owned())
        })
        .unwrap();
        assert_eq!(placement.describe(), "docker network lan (192.168.5.0/24)");
    }

    #[test]
    fn the_default_placement_publishes_a_loopback_port() {
        let placed = Placement::Published.place(6379).unwrap();
        let port = placed.endpoint.port();
        assert_eq!(
            placed.args[..2],
            ["-p".to_owned(), format!("127.0.0.1:{port}:6379")]
        );
        assert_eq!(placed.args[2..4], ["--network", pinned::NETWORK]);
        assert_eq!(placed.args[4], "--ip");
        let second = Placement::Published.place(6379).unwrap();
        assert_ne!(second.args[5], placed.args[5]);
        assert_eq!(*placed.endpoint.ip(), Ipv4Addr::LOCALHOST);
        assert!(placed.published);
    }
}
