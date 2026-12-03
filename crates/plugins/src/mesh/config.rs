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

/// 单个远端服务的拨号配置。
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct MeshPeerConfig {
    /// 目标服务实例的 WebSocket URL 列表，断线时轮询重连。
    #[serde(default)]
    pub urls: Vec<String>,
}

impl MeshPeerConfig {
    /// 使用目标 URL 列表构造对端配置。
    pub fn new(urls: Vec<String>) -> Self {
        Self { urls }
    }
}

/// `[mesh]` 配置段：控制内网双向对等互联端点、PSK 鉴权与主动拨号列表。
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
    #[serde(default = "default_stream_initial_credits")]
    pub stream_initial_credits: u32,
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

fn default_stream_initial_credits() -> u32 {
    DEFAULT_STREAM_INITIAL_CREDITS
}

impl Default for MeshConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            path: default_path(),
            psk: None,
            previous_psks: Vec::new(),
            allow_peers: Vec::new(),
            heartbeat_interval: default_heartbeat_interval(),
            reconnect_backoff: default_reconnect_backoff(),
            default_call_timeout: default_call_timeout(),
            max_frame_bytes: default_max_frame_bytes(),
            max_in_flight: default_max_in_flight(),
            stream_initial_credits: default_stream_initial_credits(),
            instance_id: None,
            peers: BTreeMap::new(),
        }
    }
}

kxed_core::config_section!(MeshConfig, secret_keys = ["psk", "previous_psks"]);

impl ConfigSection for MeshConfig {
    const NAMESPACE: &'static str = "mesh";

    fn defaults() -> Value {
        json!({
            "enabled": false,
            "path": DEFAULT_MESH_PATH,
            "previous_psks": [],
            "allow_peers": [],
            "heartbeat_interval": "10s",
            "reconnect_backoff": "500ms",
            "default_call_timeout": "10s",
            "max_frame_bytes": DEFAULT_MAX_FRAME_BYTES,
            "max_in_flight": DEFAULT_MAX_IN_FLIGHT,
            "stream_initial_credits": DEFAULT_STREAM_INITIAL_CREDITS,
            "peers": {}
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if !self.enabled {
            return Ok(());
        }
        if !self.path.starts_with('/') {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "path must start with '/'",
            ));
        }
        let Some(psk) = &self.psk else {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "psk is required when mesh is enabled",
            ));
        };
        if psk.expose_secret().len() < MIN_PSK_BYTES {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                format!("psk must be at least {MIN_PSK_BYTES} bytes"),
            ));
        }
        for (idx, prev) in self.previous_psks.iter().enumerate() {
            if prev.expose_secret().len() < MIN_PSK_BYTES {
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    format!("previous_psks[{idx}] must be at least {MIN_PSK_BYTES} bytes"),
                ));
            }
        }
        if self.heartbeat_interval.is_zero() {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "heartbeat_interval must be greater than zero",
            ));
        }
        if self.reconnect_backoff.is_zero() {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "reconnect_backoff must be greater than zero",
            ));
        }
        if self.default_call_timeout.is_zero() {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "default_call_timeout must be greater than zero",
            ));
        }
        if self.max_frame_bytes < MIN_FRAME_BYTES || self.max_frame_bytes > DEFAULT_MAX_FRAME_BYTES
        {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                format!(
                    "max_frame_bytes must be between {MIN_FRAME_BYTES} and {DEFAULT_MAX_FRAME_BYTES}"
                ),
            ));
        }
        if self.max_in_flight == 0 {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "max_in_flight must be greater than zero",
            ));
        }
        if self.stream_initial_credits == 0 {
            return Err(ConfigError::section(
                Self::NAMESPACE,
                "stream_initial_credits must be greater than zero",
            ));
        }
        for (slug, peer) in &self.peers {
            if slug.trim().is_empty() {
                return Err(ConfigError::section(
                    Self::NAMESPACE,
                    "peers key must not be empty",
                ));
            }
            for url in &peer.urls {
                if !url.starts_with("ws://") && !url.starts_with("wss://") {
                    return Err(ConfigError::section(
                        Self::NAMESPACE,
                        format!("peers.{slug}.urls entry must start with ws:// or wss://"),
                    ));
                }
            }
        }
        Ok(())
    }
}

impl MeshConfig {
    /// 返回全部可用于验签的密钥切片：当前 `psk` 优先，其次 `previous_psks`。
    pub(crate) fn verify_keys(&self) -> Vec<&SecretString> {
        self.psk.iter().chain(&self.previous_psks).collect()
    }
}
