//! 分区注入：在实例的网络命名空间里静默丢弃来自指定实例的 Fabric 入站包。只丢入站，
//! 发送方看到的是链路丢包而不是本机拒绝发送；双向分区由两侧各自丢弃对方的入站包组成。

use super::{ports, Launcher, Mode};
use std::net::IpAddr;

/// 被切断的 Fabric 平面：TCP session、UDP gossip 或两者。
#[derive(Clone, Copy, Debug)]
pub enum Plane {
    Session,
    Gossip,
    Both,
}

impl Plane {
    pub fn name(self) -> &'static str {
        match self {
            Plane::Session => "session",
            Plane::Gossip => "gossip",
            Plane::Both => "both",
        }
    }

    fn protocols(self) -> &'static [(&'static str, u16)] {
        match self {
            Plane::Session => &[("tcp", ports::CLUSTER)],
            Plane::Gossip => &[("udp", ports::GOSSIP)],
            Plane::Both => &[("tcp", ports::CLUSTER), ("udp", ports::GOSSIP)],
        }
    }
}

/// 实例 `index` 丢弃来自 `sources` 的入站包；`sources` 为空表示清除该实例的规则。
pub struct Cut {
    pub index: usize,
    pub sources: Vec<usize>,
}

impl Launcher {
    /// 不能注入分区时返回原因，编排据此把分区场景记为 SKIP。
    pub fn partition_unsupported(&self) -> Option<String> {
        match &self.mode {
            Mode::Docker(config, _) => config.netfilter_unsupported(),
            Mode::Local => Some("local instances share one network namespace".into()),
            Mode::Ssh(config) => config.netfilter_unsupported(),
        }
    }

    /// 替换每个 `Cut` 实例的全部分区规则。
    pub fn partition(&self, cuts: &[Cut], plane: Plane) -> Result<(), String> {
        if let Some(reason) = self.partition_unsupported() {
            return Err(reason);
        }
        let tables = cuts
            .iter()
            .map(|cut| {
                let sources = cut
                    .sources
                    .iter()
                    .map(|source| self.host(*source))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok((cut.index, filter_table(&sources, plane)))
            })
            .collect::<Result<Vec<_>, String>>()?;
        match &self.mode {
            Mode::Docker(config, _) => config.netfilter(&tables),
            Mode::Ssh(config) => config.netfilter(&tables),
            Mode::Local => unreachable!("local launcher reports partitions as unsupported"),
        }
    }
}

/// 同时匹配目的端口与源端口：本机主动建立与对端主动建立的 session 都要切断。
pub(super) fn filter_table(sources: &[IpAddr], plane: Plane) -> String {
    let mut table =
        String::from("*filter\n:INPUT ACCEPT [0:0]\n:FORWARD ACCEPT [0:0]\n:OUTPUT ACCEPT [0:0]\n");
    for source in sources {
        for (protocol, port) in plane.protocols() {
            for side in ["--dport", "--sport"] {
                table.push_str(&format!(
                    "-A INPUT -s {source}/32 -p {protocol} -m {protocol} {side} {port} -j DROP\n"
                ));
            }
        }
    }
    table.push_str("COMMIT\n");
    table
}
