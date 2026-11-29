//! 启动期复核。`FabricSettings` 全部字段 pub，direct assembly 直接填字段就能绕过 `from_var_results` / `from_settings` 里的全部 fail-closed 判据，于是 quorum、PSK 与 advertise 这三条安全相关的规则必须在 `boot` 再跑一次。

use super::detector::{validate_detector, FabricDetector};
use super::discovery::{check_multicast_addr, FabricDiscoveryMode};
use super::endpoint::{check_advertise, Endpoint};
use super::membership::FabricMembershipBackend;
use super::placement::{reject_isolated_quorum, reject_unreachable_quorum};
use super::session::validate_retire_timeout;
use super::{psk, FabricConfigError, FabricSettings};
use crate::fabric::types::{NodeId, ProcessCapabilities};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

impl FabricSettings {
    /// 单机回环临时端口缺省配置，供直接组装 `FabricHandle` 的调用方与测试按结构体更新语法覆盖所需字段。
    pub fn standalone_default() -> Self {
        let ephemeral = SocketAddr::from(([127, 0, 0, 1], 0));
        Self {
            node_id: NodeId(1),
            generation: 1,
            cluster_id: "kxed".to_owned(),
            capabilities: ProcessCapabilities::empty(),
            cluster_bind: ephemeral,
            gossip_bind: ephemeral,
            cluster_advertise: ephemeral,
            gossip_advertise: ephemeral,
            seeds: Vec::new(),
            discovery_mode: FabricDiscoveryMode::None,
            multicast_addr: SocketAddr::from(([239, 255, 77, 88], 7901)),
            membership_backend: FabricMembershipBackend::Chitchat,
            static_peers: Vec::new(),
            psk: None,
            placement_quorum: 1,
            explicit_identity: false,
            detector: FabricDetector::default(),
            retire_timeout: Duration::from_secs(3),
        }
    }
    /// 刻意不复核「未组网时必须 quorum == 1」：`seeds` 为空的进程也可能被对端当作 seed 主动 gossip 进来，对它强制 quorum=1 会把合法的被动接入节点判错。那半条规则只在 config source 层成立。
    pub fn validate_for_boot(&self) -> Result<(), FabricConfigError> {
        reject_isolated_quorum(self.placement_quorum, self.starts_clustered())?;
        reject_unreachable_quorum(self.placement_quorum)?;
        if self.discovery_mode == FabricDiscoveryMode::Seeds && self.seeds.is_empty() {
            return Err(FabricConfigError::Invalid(
                "fabric.discovery.mode = \"seeds\" requires non-empty fabric.seeds".into(),
            ));
        }
        if self.discovery_mode == FabricDiscoveryMode::Multicast {
            check_multicast_addr(self.multicast_addr)?;
        }
        psk::validate(self.psk.as_ref())?;
        validate_advertise(self.cluster_advertise, self.gossip_advertise)?;
        psk::require_psk_off_loopback(self.psk.as_ref(), self.endpoints())?;
        validate_detector(&self.detector)?;
        validate_retire_timeout(self.retire_timeout)
    }

    pub(super) fn endpoints(&self) -> [SocketAddr; 4] {
        [
            self.cluster_bind,
            self.gossip_bind,
            self.cluster_advertise,
            self.gossip_advertise,
        ]
    }
}

pub(super) fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map_or(v6.is_loopback(), |v4| v4.is_loopback()),
    }
}

pub(super) fn validate_advertise(
    cluster: SocketAddr,
    gossip: SocketAddr,
) -> Result<(), FabricConfigError> {
    check_advertise(Endpoint::Cluster, cluster)?;
    check_advertise(Endpoint::Gossip, gossip)
}
