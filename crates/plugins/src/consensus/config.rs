use crate::consensus::error::ConsensusError;
use crate::consensus::types::NodeId;
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

const MAX_BATCH_SIZE: usize = 65_536;
const MAX_SNAPSHOT_CHUNK_BYTES: usize = 8 * 1024 * 1024;
const MAX_DEDUP_CAPACITY: usize = 1_000_000;

/// 共识运行模式：`standalone`（单机直通，零配置默认）或 `cluster`（多节点 Raft 集群）。
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConsensusMode {
    #[default]
    Standalone,
    Cluster,
}

/// 集群对等节点配置。
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct PeerConfig {
    pub id: NodeId,
    pub addr: SocketAddr,
}

impl Default for PeerConfig {
    fn default() -> Self {
        Self {
            id: 0,
            addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        }
    }
}

impl PeerConfig {
    /// 使用节点 ID 与私网通信地址构造对等节点配置。
    pub const fn new(node_id: NodeId, addr: SocketAddr) -> Self {
        Self { id: node_id, addr }
    }

    /// 设置对等节点 ID。
    #[must_use]
    pub const fn with_id(mut self, node_id: NodeId) -> Self {
        self.id = node_id;
        self
    }

    /// 设置对等节点通信地址。
    #[must_use]
    pub const fn with_addr(mut self, addr: SocketAddr) -> Self {
        self.addr = addr;
        self
    }
}

/// `consensus` 配置段：支持单机默认零配置与多节点 Raft 集群完整参数。
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct ConsensusConfig {
    pub mode: ConsensusMode,
    pub node_id: NodeId,
    pub listen_addr: Option<SocketAddr>,
    #[serde(default)]
    pub peers: Vec<PeerConfig>,
    pub data_dir: Option<PathBuf>,
    pub psk: Option<SecretString>,
    #[serde(with = "kxed_duration")]
    pub heartbeat_interval: Duration,
    #[serde(with = "kxed_duration")]
    pub election_timeout_min: Duration,
    #[serde(with = "kxed_duration")]
    pub election_timeout_max: Duration,
    pub snapshot_threshold: u64,
    pub snapshot_chunk_bytes: usize,
    pub max_batch_size: usize,
    #[serde(with = "kxed_duration")]
    pub rpc_timeout: Duration,
    #[serde(with = "kxed_duration")]
    pub proposal_timeout: Duration,
    pub dedup_capacity: usize,
}

impl Default for ConsensusConfig {
    fn default() -> Self {
        Self {
            mode: ConsensusMode::Standalone,
            node_id: 1,
            listen_addr: None,
            peers: Vec::new(),
            data_dir: None,
            psk: None,
            heartbeat_interval: Duration::from_millis(100),
            election_timeout_min: Duration::from_millis(300),
            election_timeout_max: Duration::from_millis(600),
            snapshot_threshold: 1_000,
            snapshot_chunk_bytes: 256 * 1024,
            max_batch_size: 256,
            rpc_timeout: Duration::from_secs(1),
            proposal_timeout: Duration::from_secs(5),
            dedup_capacity: 10_000,
        }
    }
}

impl ConsensusConfig {
    /// 创建单机模式配置（可选指定持久化目录）。
    pub fn standalone(data_dir: Option<PathBuf>) -> Self {
        Self {
            mode: ConsensusMode::Standalone,
            data_dir,
            ..Self::default()
        }
    }

    /// 创建多节点集群配置。
    pub fn cluster(
        node_id: NodeId,
        listen_addr: SocketAddr,
        peers: Vec<PeerConfig>,
        data_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            mode: ConsensusMode::Cluster,
            node_id,
            listen_addr: Some(listen_addr),
            peers,
            data_dir,
            ..Self::default()
        }
    }

    /// 校验集群与存储语义；`has_custom_store` 为 true 时允许不配 `data_dir`。
    pub fn validate_runtime(&self, has_custom_store: bool) -> Result<(), ConsensusError> {
        if self.node_id == 0 {
            return Err(ConsensusError::config("consensus.node_id must be >= 1"));
        }
        if self.heartbeat_interval.is_zero() {
            return Err(ConsensusError::config(
                "consensus.heartbeat_interval must be > 0",
            ));
        }
        if self.election_timeout_min <= self.heartbeat_interval {
            return Err(ConsensusError::config(
                "consensus.election_timeout_min must be greater than heartbeat_interval",
            ));
        }
        if self.election_timeout_max < self.election_timeout_min {
            return Err(ConsensusError::config(
                "consensus.election_timeout_max must be >= election_timeout_min",
            ));
        }
        if self.snapshot_chunk_bytes == 0 || self.snapshot_chunk_bytes > MAX_SNAPSHOT_CHUNK_BYTES {
            return Err(ConsensusError::config(format!(
                "consensus.snapshot_chunk_bytes must be within 1..={MAX_SNAPSHOT_CHUNK_BYTES}"
            )));
        }
        if self.max_batch_size == 0 || self.max_batch_size > MAX_BATCH_SIZE {
            return Err(ConsensusError::config(format!(
                "consensus.max_batch_size must be within 1..={MAX_BATCH_SIZE}"
            )));
        }
        if self.rpc_timeout.is_zero() || self.proposal_timeout.is_zero() {
            return Err(ConsensusError::config(
                "consensus.rpc_timeout and proposal_timeout must be > 0",
            ));
        }
        if self.dedup_capacity > MAX_DEDUP_CAPACITY {
            return Err(ConsensusError::config(format!(
                "consensus.dedup_capacity must be <= {MAX_DEDUP_CAPACITY}"
            )));
        }
        if let Some(ref psk) = self.psk {
            if psk.expose_secret().is_empty() {
                return Err(ConsensusError::config(
                    "consensus.psk must not be empty when set",
                ));
            }
        }

        if self.mode == ConsensusMode::Cluster {
            if self.listen_addr.is_none() {
                return Err(ConsensusError::config(
                    "consensus.listen_addr is required in cluster mode",
                ));
            }
            if !has_custom_store && self.data_dir.is_none() {
                return Err(ConsensusError::config(
                    "consensus.data_dir (or a custom persistent LogStore) is required in cluster mode",
                ));
            }
            if self
                .psk
                .as_ref()
                .is_none_or(|psk| psk.expose_secret().is_empty())
            {
                return Err(ConsensusError::config(
                    "consensus.psk is required and must not be empty in cluster mode",
                ));
            }
            let mut seen_ids = BTreeSet::new();
            seen_ids.insert(self.node_id);
            for peer in &self.peers {
                if peer.id == 0 {
                    return Err(ConsensusError::config(
                        "consensus.peers contains invalid peer id 0",
                    ));
                }
                if !seen_ids.insert(peer.id) {
                    return Err(ConsensusError::config(format!(
                        "consensus.peers contains duplicate or self node_id {}",
                        peer.id
                    )));
                }
            }
        }
        Ok(())
    }

    /// 返回集群全部成员 ID（含本节点与所有 peer，已去重排序）。
    pub fn cluster_node_ids(&self) -> Vec<NodeId> {
        let mut ids: Vec<NodeId> = self.peers.iter().map(|p| p.id).collect();
        if !ids.contains(&self.node_id) {
            ids.push(self.node_id);
        }
        ids.sort_unstable();
        ids
    }
}

kxed_core::config_section!(
    ConsensusConfig,
    owners = [crate::consensus::ConsensusCapability],
    secret_keys = ["psk"]
);

impl ConfigSection for ConsensusConfig {
    const NAMESPACE: &'static str = "consensus";

    fn defaults() -> Value {
        json!({
            "mode": "standalone",
            "node_id": 1,
            "listen_addr": null,
            "peers": [],
            "data_dir": null,
            "psk": null,
            "heartbeat_interval": "100ms",
            "election_timeout_min": "300ms",
            "election_timeout_max": "600ms",
            "snapshot_threshold": 1000,
            "snapshot_chunk_bytes": 262_144,
            "max_batch_size": 256,
            "rpc_timeout": "1s",
            "proposal_timeout": "5s",
            "dedup_capacity": 10_000
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        // 基础语法与范围校验；多节点持久存储检查在 Plugin::check_config 中结合自定义 LogStore 状态完成。
        self.validate_runtime(true)
            .map_err(|err| ConfigError::section(Self::NAMESPACE, err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::{ConsensusConfig, PeerConfig};
    use std::net::SocketAddr;

    #[test]
    fn peer_config_builders_and_cluster_member_ids_work() {
        let addr2 = SocketAddr::from(([127, 0, 0, 1], 19002));
        let addr3 = SocketAddr::from(([127, 0, 0, 1], 19003));
        let peer2 = PeerConfig::new(2, addr2);
        let peer3 = PeerConfig::default().with_id(3).with_addr(addr3);

        assert_eq!(peer2.id, 2);
        assert_eq!(peer2.addr, addr2);
        assert_eq!(peer3.id, 3);
        assert_eq!(peer3.addr, addr3);

        let cfg = ConsensusConfig::cluster(
            1,
            SocketAddr::from(([127, 0, 0, 1], 19001)),
            vec![peer3, peer2],
            None,
        );
        assert_eq!(cfg.cluster_node_ids(), vec![1, 2, 3]);
    }

    #[test]
    fn cluster_mode_rejects_missing_or_empty_psk() {
        let mut missing_psk = ConsensusConfig::cluster(
            1,
            SocketAddr::from(([127, 0, 0, 1], 19001)),
            vec![],
            Some(std::path::PathBuf::from("/tmp/consensus-test")),
        );
        let err = missing_psk.validate_runtime(false).unwrap_err();
        assert!(err.to_string().contains("consensus.psk"), "{err}");

        missing_psk.psk = Some(kxed_core::SecretString::from(""));
        let err = missing_psk.validate_runtime(false).unwrap_err();
        assert!(err.to_string().contains("consensus.psk"), "{err}");

        missing_psk.psk = Some(kxed_core::SecretString::from("cluster-secret-psk"));
        assert!(missing_psk.validate_runtime(false).is_ok());
    }
}
