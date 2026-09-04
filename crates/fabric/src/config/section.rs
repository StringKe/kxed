use kxed_core::ConfigSection;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
pub(super) struct FabricSection {
    pub(super) cluster: Endpoint,
    pub(super) gossip: Endpoint,
    #[serde(default)]
    pub(super) seeds: Seeds,
    pub(super) cluster_id: String,
    pub(super) pod_ip: Option<String>,
    pub(super) node_id: Option<Scalar>,
    pub(super) generation: Option<Scalar>,
    #[serde(default)]
    pub(super) psk: Option<kxed_core::SecretString>,
    #[serde(default)]
    pub(super) placement: Placement,
    #[serde(default)]
    pub(super) detector: Detector,
    #[serde(default)]
    pub(super) session: SessionLimits,
}

/// session 生命周期上界的原始取值；范围校验在 `config/session.rs`。
#[derive(Deserialize)]
pub(super) struct SessionLimits {
    pub(super) retire_deadline_ms: u64,
}

impl Default for SessionLimits {
    fn default() -> Self {
        Self {
            retire_deadline_ms: 3_000,
        }
    }
}

/// 失效检测面的原始取值；范围校验在 `config/detector.rs`，这里只负责取到值。
#[derive(Deserialize)]
pub(super) struct Detector {
    pub(super) phi_threshold: f64,
    pub(super) gossip_interval_ms: u64,
    pub(super) dead_node_grace_secs: u64,
}

impl Default for Detector {
    fn default() -> Self {
        Self {
            phi_threshold: 8.0,
            gossip_interval_ms: 500,
            dead_node_grace_secs: 3600,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Placement {
    pub(super) quorum: u16,
    /// 运维声明的集群目标进程数。给了就要求 quorum 是它的严格多数派，
    /// 把「配错 quorum 会选出两个 owner」从部署 manifest 下沉到框架启动校验。
    #[serde(default)]
    pub(super) expected_nodes: Option<u16>,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            quorum: 1,
            expected_nodes: None,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Endpoint {
    pub(super) bind: String,
    pub(super) advertise: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Seeds {
    Text(String),
    List(Vec<String>),
}

impl Default for Seeds {
    fn default() -> Self {
        Self::List(Vec::new())
    }
}

impl Seeds {
    pub(super) fn as_text(&self) -> Option<String> {
        match self {
            Self::Text(value) if value.trim().is_empty() => None,
            Self::Text(value) => Some(value.clone()),
            Self::List(values) if values.is_empty() => None,
            Self::List(values) => Some(values.join(",")),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Scalar {
    String(String),
    Unsigned(u64),
}

impl Scalar {
    pub(super) fn as_str(&self) -> String {
        match self {
            Self::String(value) => value.clone(),
            Self::Unsigned(value) => value.to_string(),
        }
    }
}

impl ConfigSection for FabricSection {
    const NAMESPACE: &'static str = "fabric";

    fn defaults() -> serde_json::Value {
        json!({
            "cluster": { "bind": "127.0.0.1:7900", "advertise": null },
            "gossip": { "bind": "127.0.0.1:7901", "advertise": null },
            "seeds": [],
            "cluster_id": "kxed",
            "pod_ip": null,
            "node_id": null,
            "generation": null,
            "psk": null,
            "placement": { "quorum": 1, "expected_nodes": null },
            "detector": {
                "phi_threshold": 8.0,
                "gossip_interval_ms": 500,
                "dead_node_grace_secs": 3600
            },
            "session": { "retire_deadline_ms": 3000 }
        })
    }
}
