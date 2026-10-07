use crate::types::{NodeCapabilities, NodeId};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;

mod boot;
mod detector;
mod endpoint;
mod placement;
mod process_local;
mod psk;
mod section;
mod seed;
mod session;

use boot::validate_advertise;
pub use detector::FabricDetector;
use detector::{detector, validate_detector};
use endpoint::{cluster_bind, gossip_bind};
use placement::placement_quorum;
pub use process_local::allowed_process_local;
use psk::require_psk_off_loopback;
pub use psk::{FabricPsk, MIN_PSK_BYTES};
use section::FabricSection;
use session::{retire_deadline, validate_retire_deadline};

use seed::parse_seed_list;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("{0}")]
    Invalid(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Repository(#[from] kxed_core::ConfigError),
}

#[derive(Clone, Debug)]
pub struct FabricConfig {
    pub node_id: NodeId,
    pub generation: u64,
    pub cluster_id: String,
    pub capabilities: NodeCapabilities,
    pub cluster_bind: SocketAddr,
    pub gossip_bind: SocketAddr,
    pub cluster_advertise: SocketAddr,
    pub gossip_advertise: SocketAddr,
    pub seeds: Vec<String>,
    pub psk: Option<FabricPsk>,
    /// 放置视图一致性 quorum：与本机发布相同视图指纹的成员数（含本机）低于它时，
    /// 本机的 Resident/Cron 放置一律 degraded。`seeds` 非空时必须 >= 2，否则孤立进程会自认 owner。
    pub placement_quorum: u16,
    /// `fabric.node_id` 与 `fabric.generation` 是否由配置显式给定。为 false 时
    /// 每次重启都会 `fresh_id()` 换一个 NodeId，HRW 放置随之整体重排。
    pub explicit_identity: bool,
    /// chitchat 失效检测与 gossip 节奏。`Default` 与曾经的硬编码常量逐位相同。
    pub detector: FabricDetector,
    /// 被替换的 session 允许 drain 多久后强制回收。必须小于进程 shutdown
    /// deadline，否则关停会被一条已经无人等待的 session 拖到超时。
    pub retire_deadline: Duration,
}

impl FabricConfig {
    /// 配置了 seeds 的进程启动即按集群成员判定；seeds 为空的进程要等运行期被别人加入。
    pub fn starts_clustered(&self) -> bool {
        !self.seeds.is_empty()
    }

    pub fn from_env() -> Result<Self, ConfigError> {
        let repository = kxed_core::ConfigLoader::new().load()?;
        Self::from_repository(&repository)
    }

    pub fn from_repository(repository: &kxed_core::ConfigRepository) -> Result<Self, ConfigError> {
        let settings = repository.section::<FabricSection>()?;
        Self::from_settings(&settings)
    }

    pub(crate) fn from_vars<F: Fn(&str) -> Option<String>>(get: F) -> Result<Self, ConfigError> {
        Self::from_var_results(|key| Ok(get(key)))
    }

    fn from_var_results<F>(get: F) -> Result<Self, ConfigError>
    where
        F: Fn(&str) -> Result<Option<String>, ConfigError>,
    {
        let cluster_bind_value = get("CLUSTER_BIND")?;
        let gossip_bind_value = get("GOSSIP_BIND")?;
        let cluster_advertise_value = get("CLUSTER_ADVERTISE")?;
        let gossip_advertise_value = get("GOSSIP_ADVERTISE")?;
        let seeds = parse_seed_list(get("CLUSTER_SEEDS")?)?;
        let pod_ip = get("POD_IP")?;
        let cluster_bind = cluster_bind(cluster_bind_value.as_deref(), &seeds)?;
        let gossip_bind = gossip_bind(cluster_bind, gossip_bind_value.as_deref())?;
        let cluster_advertise = resolve_advertise(
            cluster_advertise_value.as_deref(),
            cluster_bind,
            pod_ip.as_deref(),
        )?;
        let gossip_advertise = resolve_advertise(
            gossip_advertise_value.as_deref(),
            gossip_bind,
            pod_ip.as_deref(),
        )?;
        if is_unspecified(cluster_advertise.ip())
            || is_unspecified(gossip_advertise.ip())
            || cluster_advertise.ip().is_multicast()
            || gossip_advertise.ip().is_multicast()
        {
            return Err(ConfigError::Invalid(
                "advertise 不得是未指定地址或组播地址".into(),
            ));
        }
        let expected_nodes = get("PLACEMENT_EXPECTED_NODES")?;
        let placement_quorum = placement_quorum(
            get("PLACEMENT_QUORUM")?.as_deref(),
            expected_nodes.as_deref(),
            &seeds,
        )?;
        let node_id = get("NODE_ID")?;
        let generation = get("GENERATION")?;
        let explicit_identity = node_id.is_some() && generation.is_some();
        let (node_id, generation) = match (node_id, generation) {
            (None, None) => (NodeId(fresh_id()), current_generation()),
            (Some(node_id), Some(generation)) => {
                let node_id = NodeId::from_hex(&node_id)
                    .or_else(|| node_id.parse::<u128>().ok().map(NodeId))
                    .ok_or_else(|| ConfigError::Invalid("NODE_ID".into()))?;
                let generation = generation
                    .parse::<u64>()
                    .ok()
                    .filter(|generation| *generation != 0)
                    .ok_or_else(|| ConfigError::Invalid("GENERATION".into()))?;
                (node_id, generation)
            }
            _ => {
                return Err(ConfigError::Invalid(
                    "NODE_ID and GENERATION must be configured together".into(),
                ))
            }
        };
        let psk = psk::resolve(
            get("PSK")?
                .or(get("FABRIC_PSK")?)
                .map(kxed_core::SecretString::from),
            get("PSK_ACCEPT")?
                .or(get("FABRIC_PSK_ACCEPT")?)
                .map(kxed_core::SecretString::from),
        )?;
        let detector = detector(
            get("DETECTOR_PHI_THRESHOLD")?.as_deref(),
            get("DETECTOR_GOSSIP_INTERVAL")?.as_deref(),
            get("DETECTOR_DEAD_NODE_GRACE")?.as_deref(),
        )?;
        let retire_deadline = retire_deadline(get("SESSION_RETIRE_DEADLINE")?.as_deref())?;
        require_psk_off_loopback(
            psk.as_ref(),
            [
                cluster_bind,
                gossip_bind,
                cluster_advertise,
                gossip_advertise,
            ],
        )?;
        Ok(Self {
            node_id,
            generation,
            cluster_id: get("CLUSTER_ID")?.unwrap_or_else(|| "kxed".into()),
            capabilities: NodeCapabilities::ALL,
            cluster_bind,
            gossip_bind,
            cluster_advertise,
            gossip_advertise,
            seeds,
            psk,
            placement_quorum,
            explicit_identity,
            detector,
            retire_deadline,
        })
    }

    fn from_settings(settings: &FabricSection) -> Result<Self, ConfigError> {
        process_local::parse(&settings.allow_process_local)?;
        let seeds = parse_seed_list(settings.seeds.as_text())?;
        let cluster_bind = cluster_bind(settings.cluster.bind.as_deref(), &seeds)?;
        let gossip_bind = gossip_bind(cluster_bind, settings.gossip.bind.as_deref())?;
        let cluster_advertise = resolve_advertise(
            settings.cluster.advertise.as_deref(),
            cluster_bind,
            settings.pod_ip.as_deref(),
        )?;
        let gossip_advertise = resolve_advertise(
            settings.gossip.advertise.as_deref(),
            gossip_bind,
            settings.pod_ip.as_deref(),
        )?;
        validate_advertise(cluster_advertise, gossip_advertise)?;
        let node_id = settings.node_id.as_ref().map(|value| value.as_str());
        let generation = settings.generation.as_ref().map(|value| value.as_str());
        let explicit_identity = node_id.is_some() && generation.is_some();
        let (node_id, generation) = identity(node_id.as_deref(), generation.as_deref())?;
        let expected_nodes = settings
            .placement
            .expected_nodes
            .map(|expected| expected.to_string());
        let quorum = settings.placement.quorum.map(|quorum| quorum.to_string());
        let placement_quorum =
            placement_quorum(quorum.as_deref(), expected_nodes.as_deref(), &seeds)?;
        let psk = psk::resolve(settings.psk.clone(), settings.psk_accept.clone())?;
        require_psk_off_loopback(
            psk.as_ref(),
            [
                cluster_bind,
                gossip_bind,
                cluster_advertise,
                gossip_advertise,
            ],
        )?;
        let detector = FabricDetector {
            phi_threshold: settings.detector.phi_threshold,
            gossip_interval: settings.detector.gossip_interval,
            dead_node_grace: settings.detector.dead_node_grace,
        };
        validate_detector(&detector)?;
        let retire_deadline = settings.session.retire_deadline;
        validate_retire_deadline(retire_deadline)?;
        Ok(Self {
            node_id,
            generation,
            cluster_id: settings.cluster_id.clone(),
            capabilities: NodeCapabilities::ALL,
            cluster_bind,
            gossip_bind,
            cluster_advertise,
            gossip_advertise,
            seeds,
            psk,
            placement_quorum,
            explicit_identity,
            detector,
            retire_deadline,
        })
    }

    pub fn with_ephemeral_ports() -> Result<Self, ConfigError> {
        let mut c = Self::from_vars(|_| None)?;
        c.cluster_bind = "127.0.0.1:0".parse().unwrap();
        c.gossip_bind = "127.0.0.1:0".parse().unwrap();
        c.cluster_advertise = c.cluster_bind;
        c.gossip_advertise = c.gossip_bind;
        Ok(c)
    }
}

fn identity(node_id: Option<&str>, generation: Option<&str>) -> Result<(NodeId, u64), ConfigError> {
    match (node_id, generation) {
        (None, None) => Ok((NodeId(fresh_id()), current_generation())),
        (Some(node_id), Some(generation)) => {
            let node_id = NodeId::from_hex(node_id)
                .or_else(|| node_id.parse::<u128>().ok().map(NodeId))
                .ok_or_else(|| ConfigError::Invalid("fabric.node_id".into()))?;
            let generation = generation
                .parse::<u64>()
                .ok()
                .filter(|value| *value != 0)
                .ok_or_else(|| ConfigError::Invalid("fabric.generation".into()))?;
            Ok((node_id, generation))
        }
        _ => Err(ConfigError::Invalid(
            "fabric.node_id and fabric.generation must be configured together".into(),
        )),
    }
}

pub fn parse_addr(s: &str) -> Result<SocketAddr, ConfigError> {
    s.parse()
        .map_err(|e| ConfigError::Invalid(format!("addr {s}: {e}")))
}

fn is_unspecified(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_unspecified(),
        IpAddr::V6(v) => v.is_unspecified(),
    }
}

pub fn socket_addr(pod_ip: &str, port: u16) -> Result<SocketAddr, ConfigError> {
    if pod_ip.contains(':') && !pod_ip.starts_with('[') {
        format!("[{pod_ip}]:{port}")
            .parse()
            .map_err(|e| ConfigError::Invalid(format!("fabric.pod_ip: {e}")))
    } else {
        format!("{pod_ip}:{port}")
            .parse()
            .map_err(|e| ConfigError::Invalid(format!("fabric.pod_ip: {e}")))
    }
}

fn resolve_advertise(
    explicit: Option<&str>,
    bind: SocketAddr,
    pod_ip: Option<&str>,
) -> Result<SocketAddr, ConfigError> {
    if let Some(s) = explicit {
        let a: SocketAddr = parse_addr(s)?;
        if is_unspecified(a.ip()) || a.ip().is_multicast() {
            return Err(ConfigError::Invalid("advertise 未指定或组播".into()));
        }
        return Ok(a);
    }
    if !is_unspecified(bind.ip()) {
        return Ok(bind);
    }
    if let Some(ip) = pod_ip.filter(|s| !s.is_empty()) {
        return socket_addr(ip, bind.port());
    }
    Err(ConfigError::Invalid(
        "通配 listen 必须 CLUSTER_ADVERTISE / GOSSIP_ADVERTISE 或 POD_IP".into(),
    ))
}

fn fresh_id() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let p = std::process::id() as u128;
    let s = SEQ.fetch_add(1, Ordering::Relaxed) as u128;
    t ^ (p << 96) ^ (s << 64)
}

fn current_generation() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests;
