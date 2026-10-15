//! 启动期复核。`FabricSettings` 全部字段 pub，direct assembly 直接填字段就能
//! 绕过 `from_var_results` / `from_settings` 里的全部 fail-closed 判据，
//! 于是 quorum、PSK 与 advertise 这三条安全相关的规则必须在 `boot` 再跑一次。

use super::detector::validate_detector;
use super::endpoint::{check_advertise, Endpoint};
use super::placement::{reject_isolated_quorum, reject_unreachable_quorum};
use super::session::validate_retire_timeout;
use super::{psk, FabricConfigError, FabricSettings};
use std::net::{IpAddr, SocketAddr};

impl FabricSettings {
    /// 刻意不复核「`seeds` 为空必须 quorum == 1」：`seeds` 为空的进程也可能被
    /// 对端当作 seed 主动 gossip 进来，对它强制 quorum=1 会把合法的被动接入
    /// 节点判错。那半条规则只在 config source 层成立。
    pub fn validate_for_boot(&self) -> Result<(), FabricConfigError> {
        reject_isolated_quorum(self.placement_quorum, &self.seeds)?;
        reject_unreachable_quorum(self.placement_quorum)?;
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
