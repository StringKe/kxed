use crate::types::{NodeId, ProcessCapabilities};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;

mod boot;
mod consistent;
mod detector;
mod discovery;
mod endpoint;
mod placement;
mod process_local;
mod psk;
mod section;
mod seed;
mod session;

use boot::validate_advertise;
pub use consistent::{cluster_consistent_digest, cluster_consistent_fingerprints};
pub use detector::FabricDetector;
use detector::{detector, validate_detector};
use discovery::{parse_advertise_cidr, parse_discovery_mode, parse_multicast_addr};
pub use discovery::{FabricDiscoveryMode, DEFAULT_MULTICAST_ADDR};
use endpoint::{cluster_bind, gossip_bind, resolve_advertise, Endpoint};
use placement::placement_quorum;
pub use process_local::{allowed_process_local, configures_cluster};
use psk::{require_psk_off_loopback, standalone_default};
pub use psk::{FabricPsk, MIN_PSK_BYTES};
use section::FabricConfig;
use session::{retire_timeout, validate_retire_timeout};

use seed::parse_seed_list;

/// 与 `kxed_core::ConfigError` 区分：这里只覆盖 Fabric 自己的 PSK、seed 与 wire shape 校验。
#[derive(Debug, Error)]
pub enum FabricConfigError {
    #[error("{0}")]
    Invalid(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Repository(#[from] kxed_core::ConfigError),
}

#[derive(Clone, Debug)]
pub struct FabricSettings {
    pub node_id: NodeId,
    pub generation: u64,
    pub cluster_id: String,
    pub capabilities: ProcessCapabilities,
    pub cluster_bind: SocketAddr,
    pub gossip_bind: SocketAddr,
    pub cluster_advertise: SocketAddr,
    pub gossip_advertise: SocketAddr,
    pub seeds: Vec<String>,
    pub discovery_mode: FabricDiscoveryMode,
    pub multicast_addr: SocketAddr,
    pub psk: Option<FabricPsk>,
    /// 放置视图一致性 quorum：与本机发布相同视图指纹的成员数（含本机）低于它时，本机的 Resident/Cron 放置一律 degraded。配置了 seeds 或 discovery 时必须 >= 2，否则孤立进程会自认 owner。
    pub placement_quorum: u16,
    /// `fabric.node_id` 与 `fabric.generation` 是否由配置显式给定。为 false 时每次重启都会 `fresh_id()` 换一个 NodeId，HRW 放置随之整体重排。
    pub explicit_identity: bool,
    /// chitchat 失效检测与 gossip 同步节奏配置。
    pub detector: FabricDetector,
    /// 被替换的 session 允许排空多久后强制回收；须小于进程停机期限，防止闲置连接拖慢停机。
    pub retire_timeout: Duration,
}

impl FabricSettings {
    /// 配置了 seeds 或开启了自动发现的进程启动即按集群成员判定；其余进程要等运行期被别人加入。
    pub fn starts_clustered(&self) -> bool {
        !self.seeds.is_empty() || self.discovery_mode.is_enabled()
    }

    pub fn from_env() -> Result<Self, FabricConfigError> {
        let repository = kxed_core::ConfigLoader::new().load()?;
        Self::from_repository(&repository)
    }

    pub fn from_repository(
        repository: &kxed_core::ConfigRepository,
    ) -> Result<Self, FabricConfigError> {
        let settings = repository.config::<FabricConfig>()?;
        Self::from_settings(&settings)
    }

    pub(crate) fn from_vars<F: Fn(&str) -> Option<String>>(
        get: F,
    ) -> Result<Self, FabricConfigError> {
        Self::from_var_results(|key| Ok(get(key)))
    }

    fn from_var_results<F>(get: F) -> Result<Self, FabricConfigError>
    where
        F: Fn(&str) -> Result<Option<String>, FabricConfigError>,
    {
        let cluster_bind_value = get("CLUSTER_BIND")?;
        let gossip_bind_value = get("GOSSIP_BIND")?;
        let cluster_advertise_value = get("CLUSTER_ADVERTISE")?;
        let gossip_advertise_value = get("GOSSIP_ADVERTISE")?;
        let seeds = parse_seed_list(get("SEEDS")?)?;
        let discovery_mode = parse_discovery_mode(get("DISCOVERY_MODE")?.as_deref())?;
        let multicast_addr = parse_multicast_addr(get("DISCOVERY_MULTICAST_ADDR")?.as_deref())?;
        let clustered = !seeds.is_empty() || discovery_mode.is_enabled();
        let pod_ip = get("POD_IP")?;
        let advertise_cidr = parse_advertise_cidr(get("ADVERTISE_CIDR")?.as_deref())?;
        let cluster_bind = cluster_bind(cluster_bind_value.as_deref(), &seeds)?;
        let gossip_bind = gossip_bind(cluster_bind, gossip_bind_value.as_deref())?;
        let cluster_advertise = resolve_advertise(
            Endpoint::Cluster,
            cluster_advertise_value.as_deref(),
            cluster_bind,
            pod_ip.as_deref(),
            advertise_cidr,
        )?;
        let gossip_advertise = resolve_advertise(
            Endpoint::Gossip,
            gossip_advertise_value.as_deref(),
            gossip_bind,
            pod_ip.as_deref(),
            advertise_cidr,
        )?;
        validate_advertise(cluster_advertise, gossip_advertise)?;
        let expected_nodes = get("PLACEMENT_EXPECTED_NODES")?;
        let placement_quorum = placement_quorum(
            get("PLACEMENT_QUORUM")?.as_deref(),
            expected_nodes.as_deref(),
            clustered,
        )?;
        let node_id = get("NODE_ID")?;
        let generation = get("GENERATION")?;
        let explicit_identity = node_id.is_some() && generation.is_some();
        let (node_id, generation) = identity(node_id.as_deref(), generation.as_deref())?;
        let psk = psk::resolve(
            get("PSK")?.map(kxed_core::SecretString::from),
            get("PSK_ACCEPT")?.map(kxed_core::SecretString::from),
        )?;
        let detector = detector(
            get("DETECTOR_PHI_THRESHOLD")?.as_deref(),
            get("DETECTOR_GOSSIP_INTERVAL")?.as_deref(),
            get("DETECTOR_DEAD_NODE_GRACE")?.as_deref(),
            get("DETECTOR_DELETION_GRACE")?.as_deref(),
        )?;
        let retire_timeout = retire_timeout(get("SESSION_RETIRE_TIMEOUT")?.as_deref())?;
        require_psk_off_loopback(
            psk.as_ref(),
            [
                cluster_bind,
                gossip_bind,
                cluster_advertise,
                gossip_advertise,
            ],
        )?;
        let psk = standalone_default(
            psk,
            clustered,
            [cluster_bind_value.as_deref(), gossip_bind_value.as_deref()],
        );
        Ok(Self {
            node_id,
            generation,
            cluster_id: get("CLUSTER_ID")?.unwrap_or_else(|| "kxed".into()),
            capabilities: ProcessCapabilities::ALL,
            cluster_bind,
            gossip_bind,
            cluster_advertise,
            gossip_advertise,
            seeds,
            discovery_mode,
            multicast_addr,
            psk,
            placement_quorum,
            explicit_identity,
            detector,
            retire_timeout,
        })
    }

    fn from_settings(settings: &FabricConfig) -> Result<Self, FabricConfigError> {
        process_local::parse(&settings.allow_process_local)?;
        let seeds = parse_seed_list(settings.seeds.as_text())?;
        let discovery_mode = parse_discovery_mode(Some(&settings.discovery.mode))?;
        let multicast_addr = parse_multicast_addr(Some(&settings.discovery.multicast_addr))?;
        let clustered = !seeds.is_empty() || discovery_mode.is_enabled();
        let advertise_cidr = parse_advertise_cidr(settings.advertise_cidr.as_deref())?;
        let cluster_bind = cluster_bind(settings.cluster.bind.as_deref(), &seeds)?;
        let gossip_bind = gossip_bind(cluster_bind, settings.gossip.bind.as_deref())?;
        let cluster_advertise = resolve_advertise(
            Endpoint::Cluster,
            settings.cluster.advertise.as_deref(),
            cluster_bind,
            settings.pod_ip.as_deref(),
            advertise_cidr,
        )?;
        let gossip_advertise = resolve_advertise(
            Endpoint::Gossip,
            settings.gossip.advertise.as_deref(),
            gossip_bind,
            settings.pod_ip.as_deref(),
            advertise_cidr,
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
            placement_quorum(quorum.as_deref(), expected_nodes.as_deref(), clustered)?;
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
        let psk = standalone_default(
            psk,
            clustered,
            [
                settings.cluster.bind.as_deref(),
                settings.gossip.bind.as_deref(),
            ],
        );
        let detector = FabricDetector {
            phi_threshold: settings.detector.phi_threshold,
            gossip_interval: settings.detector.gossip_interval,
            dead_node_grace: settings.detector.dead_node_grace,
            deletion_grace: settings.detector.deletion_grace,
        };
        validate_detector(&detector)?;
        let retire_timeout = settings.session.retire_timeout;
        validate_retire_timeout(retire_timeout)?;
        Ok(Self {
            node_id,
            generation,
            cluster_id: settings.cluster.id.clone(),
            capabilities: ProcessCapabilities::ALL,
            cluster_bind,
            gossip_bind,
            cluster_advertise,
            gossip_advertise,
            seeds,
            discovery_mode,
            multicast_addr,
            psk,
            placement_quorum,
            explicit_identity,
            detector,
            retire_timeout,
        })
    }

    /// 显式写出回环 bind：进程按 seed 组网并用回环 key，与 harness 的多进程回环模式一致。
    pub fn with_ephemeral_ports() -> Result<Self, FabricConfigError> {
        Self::from_vars(|key| {
            matches!(key, "CLUSTER_BIND" | "GOSSIP_BIND").then(|| "127.0.0.1:0".to_owned())
        })
    }

    /// 同机并发的测试进程共用缺省集群名时会经复用的临时端口互相入网；集群名带进程号，每个 nextest 用例进程一个集群。
    pub fn with_isolated_ephemeral_ports() -> Result<Self, FabricConfigError> {
        let mut settings = Self::with_ephemeral_ports()?;
        settings.cluster_id = format!("kxed-test-{}", std::process::id());
        Ok(settings)
    }
}

fn identity(
    node_id: Option<&str>,
    generation: Option<&str>,
) -> Result<(NodeId, u64), FabricConfigError> {
    match (node_id, generation) {
        (None, None) => Ok((NodeId(fresh_id()), current_generation())),
        (Some(node_id), Some(generation)) => {
            let node_id = NodeId::from_hex(node_id)
                .or_else(|| node_id.parse::<u128>().ok().map(NodeId))
                .ok_or_else(|| {
                    FabricConfigError::Invalid(
                        "fabric.node_id must be 32 hexadecimal digits or a decimal u128".into(),
                    )
                })?;
            let generation = generation
                .parse::<u64>()
                .ok()
                .filter(|value| *value != 0)
                .ok_or_else(|| {
                    FabricConfigError::Invalid("fabric.generation must be an integer >= 1".into())
                })?;
            Ok((node_id, generation))
        }
        _ => Err(FabricConfigError::Invalid(
            "fabric.node_id and fabric.generation must be configured together".into(),
        )),
    }
}

pub fn parse_addr(s: &str) -> Result<SocketAddr, FabricConfigError> {
    s.parse()
        .map_err(|e| FabricConfigError::Invalid(format!("addr {s}: {e}")))
}

fn is_unspecified(ip: IpAddr) -> bool {
    ip.is_unspecified()
}

pub fn socket_addr(pod_ip: &str, port: u16) -> Result<SocketAddr, FabricConfigError> {
    let text = if pod_ip.contains(':') && !pod_ip.starts_with('[') {
        format!("[{pod_ip}]:{port}")
    } else {
        format!("{pod_ip}:{port}")
    };
    text.parse()
        .map_err(|e| FabricConfigError::Invalid(format!("fabric.pod_ip: {e}")))
}

fn fresh_id() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    nanos
        ^ ((std::process::id() as u128) << 96)
        ^ ((SEQ.fetch_add(1, Ordering::Relaxed) as u128) << 64)
}

fn current_generation() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests;
