use crate::mesh::guard::IpAllowlist;
use crate::mesh::transport::validate_tls_ca_pem;
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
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

/// 单个远端服务的拨号拓扑模式。
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MeshDialMode {
    /// 维持 `connections` 条连接，将 `urls` 与解析地址视为单轮快切故障转移池。
    #[default]
    Failover,
    /// 对每个静态 IP 及 DNS 解析出的全部 A/AAAA 地址各自维持 `connections` 条连接并周期对账。
    All,
}

/// 应用层端到端 AEAD（ChaCha20-Poly1305）加密协商策略。
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MeshE2eMode {
    /// 关闭端到端加密（若对端为 `Required` 则握手期 fail-closed 拒绝）。
    Off,
    /// 默认：优先启用端到端加密；对端为 `Off` 时协商明文。
    #[default]
    Preferred,
    /// 强制要求端到端加密；对端不支持时握手期 fail-closed 拒绝。
    Required,
}

/// 独立私网 Mesh 监听器（`mesh.bind`）的原生服务端 TLS 配置。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct MeshTlsConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub cert_path: Option<PathBuf>,
    #[serde(default)]
    pub key_path: Option<PathBuf>,
}

/// 单个远端服务的拨号配置。
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct MeshPeerConfig {
    /// 目标服务实例的 WebSocket URL 列表。
    #[serde(default)]
    pub urls: Vec<String>,
    /// 并发维持的出站连接数（默认 `1`，范围 `1..=16`），用于跨云/高 RTT 消除队头阻塞。
    #[serde(default = "default_peer_connections")]
    pub connections: usize,
    /// 拨号拓扑模式（默认 `failover`）。
    #[serde(default)]
    pub dial_mode: MeshDialMode,
    /// 按对端覆盖的端到端加密协商策略；省略时继承全局 `mesh.e2e_mode`。
    #[serde(default)]
    pub e2e_mode: Option<MeshE2eMode>,
}

impl Default for MeshPeerConfig {
    fn default() -> Self {
        Self {
            urls: Vec::new(),
            connections: default_peer_connections(),
            dial_mode: MeshDialMode::default(),
            e2e_mode: None,
        }
    }
}

impl MeshPeerConfig {
    /// 使用目标 URL 列表构造对端配置（默认单连接、`failover` 模式）。
    pub fn new(urls: Vec<String>) -> Self {
        Self {
            urls,
            connections: default_peer_connections(),
            dial_mode: MeshDialMode::default(),
            e2e_mode: None,
        }
    }

    /// 设置对该远端服务维持的并发出站连接数（范围 `1..=16`）。
    #[must_use]
    pub fn with_connections(mut self, connections: usize) -> Self {
        self.connections = connections;
        self
    }

    /// 设置对该远端服务的拨号拓扑模式（`failover` 或 `all`）。
    #[must_use]
    pub fn with_dial_mode(mut self, dial_mode: MeshDialMode) -> Self {
        self.dial_mode = dial_mode;
        self
    }

    /// 覆盖对该远端服务的端到端加密协商策略。
    #[must_use]
    pub fn with_e2e_mode(mut self, e2e_mode: MeshE2eMode) -> Self {
        self.e2e_mode = Some(e2e_mode);
        self
    }
}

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

fn default_peer_connections() -> usize {
    DEFAULT_PEER_CONNECTIONS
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
        if !self.enabled {
            return Ok(());
        }
        if !kxed_core::is_path_rule(&self.path) || self.path == "/" {
            return Err(config_err(
                "path must be a non-root canonical path starting with '/' without trailing slash, dot segments, or percent escapes",
            ));
        }
        let bound_addr = self.parsed_bind()?;
        if bound_addr.is_none() && self.peers.is_empty() {
            return Err(config_err(
                "bind or at least one peer in peers is required when mesh is enabled",
            ));
        }
        self.validate_tls(bound_addr.is_some())?;
        self.validate_keys()?;
        self.validate_timeouts_and_limits()?;
        self.validate_instance_id()?;
        if let Err(msg) = IpAllowlist::parse(&self.allow_ips) {
            return Err(config_err(msg));
        }
        if let Some(ca_pem) = &self.tls_ca_pem {
            validate_tls_ca_pem(ca_pem).map_err(config_err)?;
        }
        self.validate_peers()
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
        raw.parse::<SocketAddr>()
            .map(Some)
            .map_err(|err| config_err(format!("bind (`{raw}`) must be a valid SocketAddr: {err}")))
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

    fn validate_tls(&self, has_bind: bool) -> Result<(), ConfigError> {
        if self.tls.enabled {
            let cert_ok = self.tls.cert_path.as_deref().is_some_and(|p| {
                !p.as_os_str().is_empty() && !p.to_string_lossy().trim().is_empty()
            });
            if !cert_ok {
                return Err(config_err(
                    "tls.cert_path must be non-empty when tls.enabled is true",
                ));
            }
            let key_ok = self.tls.key_path.as_deref().is_some_and(|p| {
                !p.as_os_str().is_empty() && !p.to_string_lossy().trim().is_empty()
            });
            if !key_ok {
                return Err(config_err(
                    "tls.key_path must be non-empty when tls.enabled is true",
                ));
            }
        }
        if self.require_tls && has_bind && !self.tls.enabled {
            return Err(config_err(
                "tls.enabled must be true when require_tls is enabled and bind is configured",
            ));
        }
        Ok(())
    }

    fn validate_keys(&self) -> Result<(), ConfigError> {
        let Some(psk) = &self.psk else {
            return Err(config_err("psk is required when mesh is enabled"));
        };
        if psk.expose_secret().len() < MIN_PSK_BYTES {
            return Err(config_err(format!(
                "psk must be at least {MIN_PSK_BYTES} bytes"
            )));
        }
        for (idx, prev) in self.previous_psks.iter().enumerate() {
            if prev.expose_secret().len() < MIN_PSK_BYTES {
                return Err(config_err(format!(
                    "previous_psks[{idx}] must be at least {MIN_PSK_BYTES} bytes"
                )));
            }
        }
        Ok(())
    }

    fn validate_timeouts_and_limits(&self) -> Result<(), ConfigError> {
        for (name, value) in [
            ("dial_timeout", self.dial_timeout),
            ("handshake_timeout", self.handshake_timeout),
            ("heartbeat_interval", self.heartbeat_interval),
            ("reconnect_backoff", self.reconnect_backoff),
            ("default_call_timeout", self.default_call_timeout),
            ("dns_refresh_interval", self.dns_refresh_interval),
        ] {
            if value.is_zero() {
                return Err(config_err(format!("{name} must be greater than zero")));
            }
        }
        if !(MIN_FRAME_BYTES..=DEFAULT_MAX_FRAME_BYTES).contains(&self.max_frame_bytes) {
            return Err(config_err(format!(
                "max_frame_bytes must be between {MIN_FRAME_BYTES} and {DEFAULT_MAX_FRAME_BYTES}"
            )));
        }
        if self.max_in_flight == 0 || self.max_connections == 0 || self.stream_initial_credits == 0
        {
            return Err(config_err(
                "max_in_flight, max_connections and stream_initial_credits must be greater than zero",
            ));
        }
        Ok(())
    }

    fn validate_instance_id(&self) -> Result<(), ConfigError> {
        let Some(trimmed) = self
            .instance_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(());
        };
        if trimmed.len() > MAX_INSTANCE_ID_BYTES {
            return Err(config_err(format!(
                "instance_id length must be between 1 and {MAX_INSTANCE_ID_BYTES} bytes"
            )));
        }
        if !trimmed
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\'' | b'$'))
        {
            return Err(config_err(
                "instance_id must contain only printable non-whitespace ASCII characters excluding '\"', '\\'', and '$'",
            ));
        }
        Ok(())
    }

    fn validate_peers(&self) -> Result<(), ConfigError> {
        for (slug, peer) in &self.peers {
            if slug.trim().is_empty() {
                return Err(config_err("peers key must not be empty"));
            }
            if peer.connections == 0 || peer.connections > MAX_PEER_CONNECTIONS {
                return Err(config_err(format!(
                    "peers.{slug}.connections must be between 1 and {MAX_PEER_CONNECTIONS}"
                )));
            }
            if peer.dial_mode == MeshDialMode::All
                && peer.urls.len().saturating_mul(peer.connections) > MAX_PEER_TOTAL_CONNECTIONS
            {
                return Err(config_err(format!(
                    "peers.{slug} static urls ({}) * connections ({}) exceeds MAX_PEER_TOTAL_CONNECTIONS ({MAX_PEER_TOTAL_CONNECTIONS})",
                    peer.urls.len(),
                    peer.connections
                )));
            }
            for url in &peer.urls {
                if !url.starts_with("ws://") && !url.starts_with("wss://") {
                    return Err(config_err(format!(
                        "peers.{slug}.urls entry must start with ws:// or wss://"
                    )));
                }
                if self.require_tls && url.starts_with("ws://") {
                    return Err(config_err(format!(
                        "peers.{slug}.urls entry must use wss:// when require_tls is enabled"
                    )));
                }
            }
        }
        Ok(())
    }
}

fn config_err(message: impl Into<String>) -> ConfigError {
    ConfigError::section(MeshConfig::NAMESPACE, message)
}
