use kxed_core::ConfigSection;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

#[derive(Deserialize)]
pub(super) struct FabricSection {
    pub(super) cluster: Endpoint,
    pub(super) gossip: GossipEndpoint,
    #[serde(default)]
    pub(super) seeds: Seeds,
    pub(super) cluster_id: String,
    pub(super) pod_ip: Option<String>,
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

/// session 生命周期上界的原始取值；范围校验在 `config/session.rs`。
#[derive(Deserialize)]
pub(super) struct SessionLimits {
    #[serde(with = "humantime_serde")]
    pub(super) retire_deadline: Duration,
}

impl Default for SessionLimits {
    fn default() -> Self {
        Self {
            retire_deadline: Duration::from_secs(3),
        }
    }
}

/// 失效检测面的原始取值；范围校验在 `config/detector.rs`，这里只负责取到值。
#[derive(Deserialize)]
pub(super) struct Detector {
    pub(super) phi_threshold: f64,
    #[serde(with = "humantime_serde")]
    pub(super) gossip_interval: Duration,
    #[serde(with = "humantime_serde")]
    pub(super) dead_node_grace: Duration,
}

impl Default for Detector {
    fn default() -> Self {
        Self {
            phi_threshold: 8.0,
            gossip_interval: Duration::from_millis(500),
            dead_node_grace: Duration::from_secs(3600),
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

#[derive(Deserialize)]
pub(super) struct Endpoint {
    pub(super) bind: String,
    pub(super) advertise: Option<String>,
}

/// bind 缺省由 cluster bind 推出，推导在 `config/endpoint.rs`。
#[derive(Deserialize)]
pub(super) struct GossipEndpoint {
    pub(super) bind: Option<String>,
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

kxed_core::config_section!(FabricSection, cluster_consistent = ["cluster_id"]);

impl ConfigSection for FabricSection {
    const NAMESPACE: &'static str = "fabric";

    fn defaults() -> serde_json::Value {
        json!({
            "cluster": { "bind": "127.0.0.1:7900", "advertise": null },
            "gossip": { "bind": null, "advertise": null },
            "seeds": [],
            "cluster_id": "kxed",
            "pod_ip": null,
            "node_id": null,
            "generation": null,
            "psk": null,
            "psk_accept": null,
            "placement": { "quorum": null, "expected_nodes": null },
            "detector": {
                "phi_threshold": 8.0,
                "gossip_interval": "500ms",
                "dead_node_grace": "1h"
            },
            "session": { "retire_deadline": "3s" },
            "allow_process_local": []
        })
    }
}
