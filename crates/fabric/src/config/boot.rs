//! 启动期复核。`FabricConfig` 全部字段 pub，direct assembly 直接填字段就能
//! 绕过 `from_var_results` / `from_settings` 里的全部 fail-closed 判据，
//! 于是 quorum、PSK 与 advertise 这三条安全相关的规则必须在 `boot` 再跑一次。

use super::detector::validate_detector;
use super::placement::{reject_isolated_quorum, reject_unreachable_quorum};
use super::session::validate_retire_deadline;
use super::{is_unspecified, ConfigError, FabricConfig};
use std::net::{IpAddr, SocketAddr};

impl FabricConfig {
    /// 刻意不复核「`seeds` 为空必须 quorum == 1」：`seeds` 为空的进程也可能被
    /// 对端当作 seed 主动 gossip 进来，对它强制 quorum=1 会把合法的被动接入
    /// 节点判错。那半条规则只在 config source 层成立。
    pub fn validate_for_boot(&self) -> Result<(), ConfigError> {
        reject_isolated_quorum(self.placement_quorum, &self.seeds)?;
        reject_unreachable_quorum(self.placement_quorum)?;
        validate_psk(self.psk.clone())?;
        validate_advertise(self.cluster_advertise, self.gossip_advertise)?;
        validate_detector(&self.detector)?;
        validate_retire_deadline(self.retire_deadline)
    }

    /// 绑定或通告在公网地址上的端点。通配 bind 不算：k8s 与容器里 `0.0.0.0` 是常态，
    /// 对端实际连接的是 advertise。
    pub(crate) fn public_endpoints(&self) -> Vec<(&'static str, SocketAddr)> {
        [
            ("cluster bind", self.cluster_bind),
            ("gossip bind", self.gossip_bind),
            ("cluster advertise", self.cluster_advertise),
            ("gossip advertise", self.gossip_advertise),
        ]
        .into_iter()
        .filter(|(_, addr)| is_public(addr.ip()))
        .collect()
    }
}

/// 不是回环、私有、链路本地、CGNAT 共享段、IPv6 ULA 或未指定地址的单播地址。
pub(super) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let shared = v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64;
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || shared)
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public(IpAddr::V4(v4)),
            None => {
                !(v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || v6.is_unique_local()
                    || v6.is_unicast_link_local())
            }
        },
    }
}

/// PSK 是 HELLO MAC 与 gossip 封包的唯一密钥材料，32 字节才与 blake3 派生的
/// 256 位密钥强度相当；按 UTF-8 字节计，多字节字符不能凑短口令。
pub const MIN_PSK_BYTES: usize = 32;

pub(super) fn validate_psk(
    psk: Option<kxed_core::SecretString>,
) -> Result<Option<kxed_core::SecretString>, ConfigError> {
    if let Some(ref secret) = psk {
        use kxed_core::ExposeSecret;
        let secret = secret.expose_secret();
        if secret.trim().is_empty() {
            return Err(ConfigError::Invalid("fabric.psk cannot be empty".into()));
        }
        if secret.len() < MIN_PSK_BYTES {
            return Err(ConfigError::Invalid(format!(
                "fabric.psk must be at least {MIN_PSK_BYTES} bytes"
            )));
        }
    }
    Ok(psk)
}

pub(super) fn validate_advertise(
    cluster: SocketAddr,
    gossip: SocketAddr,
) -> Result<(), ConfigError> {
    if is_unspecified(cluster.ip())
        || is_unspecified(gossip.ip())
        || cluster.ip().is_multicast()
        || gossip.ip().is_multicast()
    {
        Err(ConfigError::Invalid(
            "advertise 不得是未指定地址或组播地址".into(),
        ))
    } else {
        Ok(())
    }
}
