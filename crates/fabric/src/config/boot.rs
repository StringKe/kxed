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
        require_psk_off_loopback(self.psk.as_ref(), self.endpoints())?;
        validate_detector(&self.detector)?;
        validate_retire_deadline(self.retire_deadline)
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

/// PSK 是 Noise 握手与 gossip AEAD 的唯一密钥材料，32 字节才与派生出的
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

/// 回环默认 key 是公开常量，只能保护同一台主机内的进程；任一端点离开回环（含通配 bind）就必须有 PSK。
pub(super) fn require_psk_off_loopback(
    psk: Option<&kxed_core::SecretString>,
    endpoints: [SocketAddr; 4],
) -> Result<(), ConfigError> {
    if psk.is_some() || endpoints.iter().all(|addr| is_loopback(addr.ip())) {
        return Ok(());
    }
    Err(ConfigError::Invalid(
        "fabric.psk is required when Fabric binds or advertises a non-loopback address".into(),
    ))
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
