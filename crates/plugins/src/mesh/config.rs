use crate::mesh::guard::IpAllowlist;
pub use crate::mesh::iam_config::MeshIamConfig;
use crate::mesh::transport::validate_tls_ca_pem;
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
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

/// 单个远端服务的拨号配置。
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct MeshPeerConfig {
    /// 目标服务实例的 WebSocket URL 列表，断线时轮询重连。
    #[serde(default)]
    pub urls: Vec<String>,
    /// 并发维持的出站连接数（默认 `1`，范围 `1..=16`），用于跨云/高 RTT 消除队头阻塞。
    #[serde(default = "default_peer_connections")]
    pub connections: usize,
}

impl Default for MeshPeerConfig {
    fn default() -> Self {
        Self {
            urls: Vec::new(),
            connections: default_peer_connections(),
        }
    }
}

impl MeshPeerConfig {
    /// 使用目标 URL 列表构造对端配置（默认单连接）。
    pub fn new(urls: Vec<String>) -> Self {
        Self {
            urls,
            connections: default_peer_connections(),
        }
    }

    /// 设置对该远端服务维持的并发出站连接数（范围 `1..=16`）。
    #[must_use]
    pub fn with_connections(mut self, connections: usize) -> Self {
        self.connections = connections;
        self
    }
}

/// `[mesh]` 配置段：控制内外网双向对等互联端点、TLS/E2E 安全策略与主动拨号列表。
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct MeshConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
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
    pub tls_ca_pem: Option<String>,
    #[serde(default)]
    pub e2e_encryption: bool,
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
    #[serde(default)]
    pub iam: MeshIamConfig,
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
            path: default_path(),
            psk: None,
            previous_psks: Vec::new(),
            allow_peers: Vec::new(),
            allow_ips: Vec::new(),
            require_tls: false,
            tls_ca_pem: None,
            e2e_encryption: false,
            dial_timeout: default_dial_timeout(),
            handshake_timeout: default_handshake_timeout(),
            heartbeat_interval: default_heartbeat_interval(),
            reconnect_backoff: default_reconnect_backoff(),
            default_call_timeout: default_call_timeout(),
            max_frame_bytes: default_max_frame_bytes(),
            max_in_flight: default_max_in_flight(),
            max_connections: default_max_connections(),
            stream_initial_credits: default_stream_initial_credits(),
            compression_threshold_bytes: default_compression_threshold_bytes(),
            instance_id: None,
            peers: BTreeMap::new(),
            iam: MeshIamConfig::default(),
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
            "path": DEFAULT_MESH_PATH,
            "previous_psks": [],
            "allow_peers": [],
            "allow_ips": [],
            "require_tls": false,
            "e2e_encryption": false,
            "dial_timeout": "5s",
            "handshake_timeout": "5s",
            "heartbeat_interval": "10s",
            "reconnect_backoff": "500ms",
            "default_call_timeout": "10s",
            "max_frame_bytes": DEFAULT_MAX_FRAME_BYTES,
            "max_in_flight": DEFAULT_MAX_IN_FLIGHT,
            "max_connections": DEFAULT_MAX_CONNECTIONS,
            "stream_initial_credits": DEFAULT_STREAM_INITIAL_CREDITS,
            "compression_threshold_bytes": DEFAULT_COMPRESSION_THRESHOLD_BYTES,
            "peers": {},
            "iam": {}
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.iam.validate()?;
        if !self.enabled {
            return Ok(());
        }
        if !kxed_core::is_path_rule(&self.path) || self.path == "/" {
            return Err(config_err(
                "path must be a non-root canonical path starting with '/' without trailing slash, dot segments, or percent escapes",
            ));
        }
        self.validate_keys()?;
        self.validate_timeouts_and_limits()?;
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
    /// 返回全部可用于验签的密钥切片：当前 `psk` 优先，其次 `previous_psks`。
    pub(crate) fn verify_keys(&self) -> Vec<&SecretString> {
        self.psk.iter().chain(&self.previous_psks).collect()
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
