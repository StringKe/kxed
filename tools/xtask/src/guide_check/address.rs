//! 教程写死 `127.0.0.1` 上的固定端口，guide-check 在 gate 里与其他步骤并发，本机也常有开发进程占着这些端口。
//! 每节验证前把教程出现的端口逐个换成本轮预留的空闲端口，命令、环境变量与 WebSocket 地址用同一张映射。

use super::script::Step;
use crate::support::ports::Ports;
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};

const HOST: &str = "127.0.0.1:";

/// 教程进程只有在本节有显式 `7900`/`7901` 端口互指时才补固定 cluster bind；自动发现场景保持内核空闲端口。
const DEFAULT_HTTP: (&str, &str) = ("KXED__SERVER__HTTP__BIND", "127.0.0.1:8080");
const DEFAULT_CLUSTER: (&str, &str) = ("KXED__FABRIC__CLUSTER__BIND", "127.0.0.1:7900");
const CLUSTER: &str = "KXED__FABRIC__CLUSTER__BIND";
const GOSSIP: &str = "KXED__FABRIC__GOSSIP__BIND";

fn uses_canonical_cluster_port(steps: &[Step]) -> bool {
    steps.iter().any(|step| match step {
        Step::Run { env, .. } => env
            .iter()
            .any(|(_, value)| ports_in(value).into_iter().any(|p| p == 7900 || p == 7901)),
        Step::Exec { script, .. } => ports_in(script).into_iter().any(|p| p == 7900 || p == 7901),
        Step::Stop { address, .. } => ports_in(address)
            .into_iter()
            .any(|p| p == 7900 || p == 7901),
    })
}

/// 教程省略 gossip bind 时框架默认取 cluster 端口加 1；映射空闲端口后两者未必相邻，指定固定 cluster 端口时显式补出 gossip 地址以走同一张映射。
pub(super) fn launch_env(
    env: &[(String, String)],
    pin_default_cluster: bool,
) -> Result<BTreeMap<String, String>> {
    let mut merged = BTreeMap::new();
    merged.insert(DEFAULT_HTTP.0.to_owned(), DEFAULT_HTTP.1.to_owned());
    if pin_default_cluster {
        merged.insert(DEFAULT_CLUSTER.0.to_owned(), DEFAULT_CLUSTER.1.to_owned());
    }
    merged.extend(env.iter().cloned());
    if !merged.contains_key(GOSSIP) {
        if let Some(cluster_bind) = merged.get(CLUSTER) {
            let cluster = port_of(cluster_bind)?;
            if cluster > 0 {
                merged.insert(GOSSIP.to_owned(), format!("{HOST}{}", cluster + 1));
            }
        }
    }
    Ok(merged)
}

pub(super) struct PortMap {
    map: BTreeMap<u16, u16>,
    pin_default_cluster: bool,
    multicast_port: u16,
}

impl PortMap {
    pub(super) fn reserve(steps: &[Step]) -> Result<Self> {
        let pin_default_cluster = uses_canonical_cluster_port(steps);
        let (mut tcp, mut udp) = (BTreeSet::new(), BTreeSet::new());
        let mut variables: Vec<(String, String)> = launch_env(&[], true)?.into_iter().collect();
        for step in steps {
            match step {
                Step::Run { env, .. } => {
                    variables.extend(launch_env(env, pin_default_cluster)?);
                }
                Step::Exec { script, .. } => tcp.extend(ports_in(script)),
                Step::Stop { address, .. } => tcp.extend(ports_in(address)),
            }
        }
        for (key, value) in variables {
            let gossip = key == GOSSIP || key.ends_with("SEEDS");
            let set = if gossip { &mut udp } else { &mut tcp };
            set.extend(ports_in(&value));
        }
        let mut ports = Ports::new()?;
        let mut map = BTreeMap::new();
        for port in &udp {
            map.insert(*port, ports.udp()?);
        }
        for port in tcp.difference(&udp) {
            map.insert(*port, ports.tcp()?);
        }
        let multicast_port = ports.udp()?;
        Ok(Self {
            map,
            pin_default_cluster,
            multicast_port,
        })
    }

    pub(super) fn pin_default_cluster(&self) -> bool {
        self.pin_default_cluster
    }

    pub(super) fn multicast_port(&self) -> u16 {
        self.multicast_port
    }

    pub(super) fn apply(&self, text: &str) -> String {
        let mut output = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(index) = rest.find(HOST) {
            let after = &rest[index + HOST.len()..];
            let digits = after
                .find(|character: char| !character.is_ascii_digit())
                .unwrap_or(after.len());
            output.push_str(&rest[..index + HOST.len()]);
            match after[..digits]
                .parse::<u16>()
                .ok()
                .and_then(|port| self.map.get(&port))
            {
                Some(mapped) => output.push_str(&mapped.to_string()),
                None => output.push_str(&after[..digits]),
            }
            rest = &after[digits..];
        }
        output.push_str(rest);
        output
    }

    pub(super) fn port(&self, canonical: u16) -> Result<u16> {
        self.map
            .get(&canonical)
            .copied()
            .with_context(|| format!("port {canonical} was not reserved"))
    }
}

fn ports_in(text: &str) -> Vec<u16> {
    text.match_indices(HOST)
        .filter_map(|(index, _)| {
            let after = &text[index + HOST.len()..];
            let digits = after
                .find(|character: char| !character.is_ascii_digit())
                .unwrap_or(after.len());
            after[..digits].parse().ok()
        })
        .collect()
}

/// `127.0.0.1:<port>` 形式的监听地址里的端口。
pub(super) fn port_of(address: &str) -> Result<u16> {
    match ports_in(address).as_slice() {
        [port] if address.trim() == format!("{HOST}{port}") => Ok(*port),
        _ => bail!("`{address}` is not a 127.0.0.1:<port> address"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_guide_port_is_replaced_and_other_text_is_kept() {
        let steps = [
            Step::Run {
                line: 1,
                env: vec![("KXED__FABRIC__SEEDS".into(), "127.0.0.1:7911".into())],
            },
            Step::Exec {
                line: 2,
                script: "curl http://127.0.0.1:8081/x".into(),
                input: Vec::new(),
                expected: None,
            },
        ];
        let map = PortMap::reserve(&steps).unwrap();
        let text = "a 127.0.0.1:8080/b 127.0.0.1:8081 127.0.0.1:7911,127.0.0.1:12 10.0.0.1:8080";
        let rewritten = map.apply(text);
        let expected = format!(
            "a 127.0.0.1:{}/b 127.0.0.1:{} 127.0.0.1:{},127.0.0.1:12 10.0.0.1:8080",
            map.port(8080).unwrap(),
            map.port(8081).unwrap(),
            map.port(7911).unwrap()
        );
        assert_eq!(rewritten, expected);
        assert!(map.port(7900).is_ok() && map.port(7901).is_ok());
        assert_eq!(port_of("127.0.0.1:8081").unwrap(), 8081);
        assert!(port_of("localhost:8081").is_err());
    }

    #[test]
    fn an_omitted_gossip_bind_follows_the_cluster_port_and_is_mapped_like_seeds() {
        let env = vec![(
            "KXED__FABRIC__CLUSTER__BIND".to_owned(),
            "127.0.0.1:7910".to_owned(),
        )];
        let launched = launch_env(&env, true).unwrap();
        assert_eq!(launched["KXED__FABRIC__GOSSIP__BIND"], "127.0.0.1:7911");
        let steps = [
            Step::Run { line: 1, env },
            Step::Run {
                line: 2,
                env: vec![("KXED__FABRIC__SEEDS".into(), "127.0.0.1:7911".into())],
            },
        ];
        let map = PortMap::reserve(&steps).unwrap();
        assert_eq!(
            map.apply(&launched["KXED__FABRIC__GOSSIP__BIND"]),
            format!("127.0.0.1:{}", map.port(7911).unwrap())
        );
        assert_ne!(map.port(7910).unwrap(), map.port(7911).unwrap());
    }
}
