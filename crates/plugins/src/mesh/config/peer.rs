use super::DEFAULT_PEER_CONNECTIONS;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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

fn default_peer_connections() -> usize {
    DEFAULT_PEER_CONNECTIONS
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
