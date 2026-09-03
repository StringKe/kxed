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
}

#[derive(Deserialize)]
pub(super) struct Placement {
    pub(super) quorum: u16,
}

impl Default for Placement {
    fn default() -> Self {
        Self { quorum: 1 }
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
            "placement": { "quorum": 1 }
        })
    }
}
