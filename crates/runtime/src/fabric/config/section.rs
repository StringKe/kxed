use kxed_core::ConfigSection;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

#[derive(Deserialize)]
pub(super) struct FabricConfig {
    pub(super) cluster: Cluster,
    pub(super) gossip: Endpoint,
    #[serde(default)]
    pub(super) seeds: Seeds,
    pub(super) pod_ip: Option<String>,
    #[serde(default)]
    pub(super) advertise_cidr: Option<String>,
    #[serde(default)]
    pub(super) discovery: Discovery,
    #[serde(default)]
    pub(super) membership: MembershipSection,
    pub(super) node_id: Option<Scalar>,
    pub(super) generation: Option<Scalar>,
    #[serde(default)]
    pub(super) psk: Option<kxed_core::SecretString>,
    #[serde(default)]
    pub(super) psk_accept: Option<kxed_core::SecretString>,
    #[serde(default)]
    pub(super) placement: Placement,
    #[serde(default)]
    pub(super) detector: Detector,
    #[serde(default)]
    pub(super) session: SessionLimits,
    #[serde(default)]
    pub(super) allow_process_local: Seeds,
}

#[derive(Deserialize)]
pub(super) struct Discovery {
    #[serde(default)]
    pub(super) mode: Option<String>,
    pub(super) multicast_addr: String,
}

impl Default for Discovery {
    fn default() -> Self {
        Self {
            mode: None,
            multicast_addr: super::discovery::DEFAULT_MULTICAST_ADDR.to_owned(),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct MembershipSection {
    pub(super) backend: String,
}

impl Default for MembershipSection {
    fn default() -> Self {
        Self {
            backend: "chitchat".to_owned(),
        }
    }
}

/// session 生命周期上界的原始取值；范围校验在 `config/session.rs`。
#[derive(Deserialize)]
pub(super) struct SessionLimits {
    #[serde(with = "kxed_duration")]
    pub(super) retire_timeout: Duration,
}

impl Default for SessionLimits {
    fn default() -> Self {
        Self {
            retire_timeout: Duration::from_secs(3),
        }
    }
}

/// 失效检测面的原始取值；范围校验在 `config/detector.rs`，这里只负责取到值。
#[derive(Deserialize)]
pub(super) struct Detector {
    pub(super) phi_threshold: f64,
    #[serde(with = "kxed_duration")]
    pub(super) gossip_interval: Duration,
    #[serde(with = "kxed_duration")]
    pub(super) dead_node_grace: Duration,
    #[serde(with = "kxed_duration")]
    pub(super) deletion_grace: Duration,
}

impl Default for Detector {
    fn default() -> Self {
        Self {
            phi_threshold: 8.0,
            gossip_interval: Duration::from_millis(500),
            dead_node_grace: Duration::from_secs(3600),
            deletion_grace: Duration::from_secs(900),
        }
    }
}

/// 两项都可缺省：quorum 缺省由 expected_nodes 推出，推导与校验在 `config/placement.rs`。
#[derive(Default, Deserialize)]
pub(super) struct Placement {
    #[serde(default)]
    pub(super) quorum: Option<u16>,
    #[serde(default)]
    pub(super) expected_nodes: Option<u16>,
}

/// bind 缺省按 seeds 与 cluster bind 推出，推导在 `config/endpoint.rs`。
#[derive(Deserialize)]
pub(super) struct Endpoint {
    pub(super) bind: Option<String>,
    pub(super) advertise: Option<String>,
}

/// cluster 段除端点外还带集群名 `id`：只有 id 相同的进程互相入网。
#[derive(Deserialize)]
pub(super) struct Cluster {
    pub(super) bind: Option<String>,
    pub(super) advertise: Option<String>,
    pub(super) id: String,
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

kxed_core::config_section!(
    FabricConfig,
    cluster_consistent = [
        "cluster.id",
        "discovery.mode",
        "discovery.multicast_addr",
        "membership.backend",
        "placement.quorum",
        "placement.expected_nodes"
    ],
    secret_keys = ["psk", "psk_accept"]
);

impl ConfigSection for FabricConfig {
    const NAMESPACE: &'static str = "fabric";

    fn defaults() -> serde_json::Value {
        json!({
            "cluster": { "bind": null, "advertise": null, "id": "kxed" },
            "gossip": { "bind": null, "advertise": null },
            "seeds": [],
            "pod_ip": null,
            "advertise_cidr": null,
            "discovery": {
                "mode": null,
                "multicast_addr": "239.255.77.88:7901"
            },
            "membership": {
                "backend": "chitchat"
            },
            "node_id": null,
            "generation": null,
            "psk": null,
            "psk_accept": null,
            "placement": { "quorum": null, "expected_nodes": null },
            "detector": {
                "phi_threshold": 8.0,
                "gossip_interval": "500ms",
                "dead_node_grace": "1h",
                "deletion_grace": "15m"
            },
            "session": { "retire_timeout": "3s" },
            "allow_process_local": []
        })
    }
}
