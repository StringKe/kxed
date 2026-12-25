mod peer;
mod validate;

pub use peer::{MeshDialMode, MeshE2eMode, MeshPeerConfig, MeshTlsConfig};

use kxed_core::{ConfigError, ConfigSection, SecretString};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

/// 默认 Mesh WebSocket 挂载路径。
pub const DEFAULT_MESH_PATH: &str = "/_mesh/v1";
/// 默认单帧上限（与 kxed WebSocket 64 KiB 上限对齐）。
pub const DEFAULT_MAX_FRAME_BYTES: usize = 64 * 1024;
/// 最小单帧上限。
pub const MIN_FRAME_BYTES: usize = 1024;
/// 默认单连接最大在途请求数。
pub const DEFAULT_MAX_IN_FLIGHT: usize = 256;
/// 默认流初始信用窗口。
pub const DEFAULT_STREAM_INITIAL_CREDITS: u32 = 32;
/// 预共享密钥最短字节数。
pub const MIN_PSK_BYTES: usize = 32;
/// 默认最大并发入站连接数。
pub const DEFAULT_MAX_CONNECTIONS: usize = 256;
/// 默认自适应帧压缩阈值（字节，`0` 表示关闭）。
pub const DEFAULT_COMPRESSION_THRESHOLD_BYTES: usize = 1024;
/// 单个远端服务的默认并发拨号连接数。
pub const DEFAULT_PEER_CONNECTIONS: usize = 1;
/// 单个远端服务的最大并发拨号连接数。
pub const MAX_PEER_CONNECTIONS: usize = 16;
/// 单个远端服务在 `dial_mode = "all"` 下的总出站连接数上限。
pub const MAX_PEER_TOTAL_CONNECTIONS: usize = 64;
/// `dial_mode = "all"` 周期 DNS 对账默认间隔（秒）。
pub const DEFAULT_DNS_REFRESH_INTERVAL_SECS: u64 = 30;
/// `instance_id` 最大字节长度。
pub const MAX_INSTANCE_ID_BYTES: usize = 128;

/// `[mesh]` 配置段：控制独立私网监听端点、TLS/E2E 安全策略与主动拨号发现列表。
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct MeshConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub bind: Option<String>,
    #[serde(default)]
    pub listen_in_worker: bool,
    #[serde(default = "default_path")]
    pub path: String,
    #[serde(default)]
    pub psk: Option<SecretString>,
    #[serde(default)]
    pub previous_psks: Vec<SecretString>,
    #[serde(default)]
    pub allow_peers: Vec<String>,
    #[serde(default)]
    pub allow_ips: Vec<String>,
    #[serde(default)]
    pub require_tls: bool,
    #[serde(default)]
    pub tls: MeshTlsConfig,
    #[serde(default)]
    pub tls_ca_pem: Option<String>,
    #[serde(default)]
    pub e2e_mode: MeshE2eMode,
    #[serde(default = "default_dial_timeout", with = "kxed_duration")]
    pub dial_timeout: Duration,
    #[serde(default = "default_handshake_timeout", with = "kxed_duration")]
    pub handshake_timeout: Duration,
    #[serde(default = "default_heartbeat_interval", with = "kxed_duration")]
    pub heartbeat_interval: Duration,
    #[serde(default = "default_reconnect_backoff", with = "kxed_duration")]
    pub reconnect_backoff: Duration,
    #[serde(default = "default_call_timeout", with = "kxed_duration")]
    pub default_call_timeout: Duration,
    #[serde(default = "default_dns_refresh_interval", with = "kxed_duration")]
    pub dns_refresh_interval: Duration,
    #[serde(default = "default_max_frame_bytes")]
    pub max_frame_bytes: usize,
    #[serde(default = "default_max_in_flight")]
    pub max_in_flight: usize,
    #[serde(default = "default_max_connections")]
    pub max_connections: usize,
    #[serde(default = "default_stream_initial_credits")]
    pub stream_initial_credits: u32,
    #[serde(default = "default_compression_threshold_bytes")]
    pub compression_threshold_bytes: usize,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub peers: BTreeMap<String, MeshPeerConfig>,
}

fn default_enabled() -> bool {
    false
}

fn default_path() -> String {
    DEFAULT_MESH_PATH.to_owned()
}

fn default_dial_timeout() -> Duration {
    Duration::from_secs(5)
}

fn default_handshake_timeout() -> Duration {
    Duration::from_secs(5)
}

fn default_heartbeat_interval() -> Duration {
    Duration::from_secs(10)
}

fn default_reconnect_backoff() -> Duration {
    Duration::from_millis(500)
}

fn default_call_timeout() -> Duration {
    Duration::from_secs(10)
}

fn default_dns_refresh_interval() -> Duration {
    Duration::from_secs(DEFAULT_DNS_REFRESH_INTERVAL_SECS)
}

fn default_max_frame_bytes() -> usize {
    DEFAULT_MAX_FRAME_BYTES
}

fn default_max_in_flight() -> usize {
    DEFAULT_MAX_IN_FLIGHT
}

fn default_max_connections() -> usize {
    DEFAULT_MAX_CONNECTIONS
}

fn default_stream_initial_credits() -> u32 {
    DEFAULT_STREAM_INITIAL_CREDITS
}

fn default_compression_threshold_bytes() -> usize {
    DEFAULT_COMPRESSION_THRESHOLD_BYTES
}

impl Default for MeshConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            bind: None,
            listen_in_worker: false,
            path: default_path(),
            psk: None,
            previous_psks: Vec::new(),
            allow_peers: Vec::new(),
            allow_ips: Vec::new(),
            require_tls: false,
            tls: MeshTlsConfig::default(),
            tls_ca_pem: None,
            e2e_mode: MeshE2eMode::default(),
            dial_timeout: default_dial_timeout(),
            handshake_timeout: default_handshake_timeout(),
            heartbeat_interval: default_heartbeat_interval(),
            reconnect_backoff: default_reconnect_backoff(),
            default_call_timeout: default_call_timeout(),
            dns_refresh_interval: default_dns_refresh_interval(),
            max_frame_bytes: default_max_frame_bytes(),
            max_in_flight: default_max_in_flight(),
            max_connections: default_max_connections(),
            stream_initial_credits: default_stream_initial_credits(),
            compression_threshold_bytes: default_compression_threshold_bytes(),
            instance_id: None,
            peers: BTreeMap::new(),
        }
    }
}

kxed_core::config_section!(
    MeshConfig,
    owners = [crate::mesh::MeshPlugin],
    secret_keys = ["psk", "previous_psks"]
);

impl ConfigSection for MeshConfig {
    const NAMESPACE: &'static str = "mesh";

    fn defaults() -> Value {
        json!({
            "enabled": false,
            "listen_in_worker": false,
            "path": DEFAULT_MESH_PATH,
            "previous_psks": [],
            "allow_peers": [],
            "allow_ips": [],
            "require_tls": false,
            "tls": {
                "enabled": false
            },
            "e2e_mode": "preferred",
            "dial_timeout": "5s",
            "handshake_timeout": "5s",
            "heartbeat_interval": "10s",
            "reconnect_backoff": "500ms",
            "default_call_timeout": "10s",
            "dns_refresh_interval": "30s",
            "max_frame_bytes": DEFAULT_MAX_FRAME_BYTES,
            "max_in_flight": DEFAULT_MAX_IN_FLIGHT,
            "max_connections": DEFAULT_MAX_CONNECTIONS,
            "stream_initial_credits": DEFAULT_STREAM_INITIAL_CREDITS,
            "compression_threshold_bytes": DEFAULT_COMPRESSION_THRESHOLD_BYTES,
            "peers": {}
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.validate_section()
    }
}

impl MeshConfig {
    /// 解析 `mesh.bind` 独立私网监听地址；未配置或为空白时返回 `Ok(None)`。
    pub fn parsed_bind(&self) -> Result<Option<SocketAddr>, ConfigError> {
        let Some(raw) = self
            .bind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        raw.parse::<SocketAddr>().map(Some).map_err(|err| {
            validate::config_err(format!("bind (`{raw}`) must be a valid SocketAddr: {err}"))
        })
    }

    /// 返回指定进程角色下生效的 `mesh.bind` 监听地址。
    /// 当 `role == ProcessRole::Worker` 且 `listen_in_worker == false`（默认）时返回 `Ok(None)`，
    /// 使多角色共用同一份 `mesh.toml` 时 worker 跳过本地私网绑定而保留出站拨号能力。
    pub fn effective_bind_for_role(
        &self,
        role: kxed_core::ProcessRole,
    ) -> Result<Option<SocketAddr>, ConfigError> {
        let bind = self.parsed_bind()?;
        if role == kxed_core::ProcessRole::Worker && !self.listen_in_worker {
            return Ok(None);
        }
        Ok(bind)
    }

    /// 返回对指定对端生效的 E2E 加密协商策略（出站优先取对端覆盖，否则继承全局 `mesh.e2e_mode`）。
    pub fn effective_e2e_mode(&self, peer_cfg: Option<&MeshPeerConfig>) -> MeshE2eMode {
        peer_cfg
            .and_then(|cfg| cfg.e2e_mode)
            .unwrap_or(self.e2e_mode)
    }

    /// 返回全部可用于验签的密钥切片：当前 `psk` 优先，其次 `previous_psks`。
    pub(crate) fn verify_keys(&self) -> Vec<&SecretString> {
        self.psk.iter().chain(&self.previous_psks).collect()
    }
}
