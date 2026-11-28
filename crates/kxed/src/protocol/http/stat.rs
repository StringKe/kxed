//! management `GET /stat` 的 JSON 快照。服务端用它序列化，`stat --remote` 用同一组类型解析，计数字段用对应指标的名词；`--cluster` 经 Fabric 收集的各成员快照也是这个形状。

use crate::runtime::metrics::build_info::KXED_VERSION;
use crate::runtime::Runtime;
use kxed_core::command::StatSections;
use kxed_core::ConfigRepository;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct NodeStat {
    /// Fabric NodeId 的 32 位十六进制，只用于区分进程，不是可寻址的地址。
    pub node: String,
    pub process: ProcessStat,
    pub http: HttpStat,
    pub connections: ConnectionsStat,
    pub presence: PresenceStat,
    /// 应用没有 `#[resident]` 声明时 ResidentPlugin 不发布 service，这里为 null。
    pub resident: Option<ResidentStat>,
    pub fabric: FabricStat,
    pub task: TaskStat,
    pub log: LogStat,
    /// plugin 经 `StatSections` 登记的段落，键是段名。
    pub plugins: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProcessStat {
    pub pid: u32,
    pub app_version: String,
    pub kxed_version: String,
    pub build_generation: u64,
    pub uptime_secs: u64,
    pub environment: String,
    pub capabilities: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HttpStat {
    pub in_flight: u64,
    /// 键是 `1xx` 到 `5xx`，进程启动以来的累计数。
    pub responses_by_class: BTreeMap<String, u64>,
}

/// WebSocket 与业务 TCP 共用一组连接槽，进程内只有总数，没有按协议的在役数。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ConnectionsStat {
    pub in_flight: u64,
    pub limit: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PresenceStat {
    pub online_local: u64,
    /// 本进程看到的集群视图，各进程之间最终一致。
    pub online_cluster: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ResidentStat {
    pub instances: u64,
    pub instance_limit: u64,
    pub mailbox_depth: u64,
    pub mailbox_bytes: u64,
    pub placement: PlacementStat,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PlacementStat {
    pub epoch: u64,
    pub candidates: u64,
    pub degraded: bool,
    pub quorum_agreeing_members: u64,
    pub quorum_size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FabricStat {
    pub cluster_id: String,
    pub live_nodes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TaskStat {
    /// 等待执行加正在执行，与 Fabric 负载选路用的是同一个数。
    pub queue_depth: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LogStat {
    /// 应用自装 subscriber 时框架看不到丢行，为 null 而不是 0。
    pub line_drop_total: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ClusterStat {
    pub collected_by: String,
    pub nodes: Vec<ClusterNode>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ClusterNode {
    pub node: String,
    pub stat: Option<NodeStat>,
    pub error: Option<String>,
}

/// `/stat` 路由与 Fabric 应答都在启动期调用它，uptime 因此从 runtime 启动算起。
pub(crate) fn process_started() -> Instant {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    *STARTED.get_or_init(Instant::now)
}

/// 不做 I/O，可在 HTTP handler 与 Fabric ask handler 里同步调用。
/// 成本不是常数：Resident 一项逐分片取读锁扫一遍活跃实例（上限 `residents.capacity.instances`）并刷新一次 fence 偏差，所以 `/stat` 走 scrape 通道、收集并发为 1。
pub(crate) fn node_stat(runtime: &Runtime, cluster_id: &str) -> NodeStat {
    let state = &runtime.plugin_state;
    let fabric = &runtime.fabric;
    NodeStat {
        node: fabric.local_id().hex(),
        process: ProcessStat {
            pid: std::process::id(),
            app_version: runtime.app_version.to_string(),
            kxed_version: KXED_VERSION.to_owned(),
            build_generation: crate::app::build_generation(),
            uptime_secs: process_started().elapsed().as_secs(),
            environment: state
                .get::<ConfigRepository>()
                .map(|repository| repository.environment().to_owned())
                .unwrap_or_default(),
            capabilities: runtime
                .capabilities
                .iter_names()
                .filter(|(_, flag)| !flag.is_empty())
                .map(|(name, _)| name.to_ascii_lowercase())
                .collect(),
        },
        http: HttpStat {
            in_flight: count(runtime.http_in_flight()),
            responses_by_class: runtime
                .http_responses_by_class()
                .into_iter()
                .enumerate()
                .map(|(index, value)| (format!("{}xx", index + 1), value))
                .collect(),
        },
        connections: ConnectionsStat {
            in_flight: count(runtime.connections_open()),
            limit: count(runtime.connection_capacity),
        },
        presence: PresenceStat {
            online_local: count(runtime.presence.online_count_local()),
            online_cluster: count(runtime.presence.online_count()),
        },
        resident: state
            .get::<kxed_runtime::resident::ResidentService>()
            .map(|service| resident_stat(&service)),
        fabric: FabricStat {
            cluster_id: cluster_id.to_owned(),
            live_nodes: count(fabric.live_nodes().len()),
        },
        task: TaskStat {
            queue_depth: state
                .get::<kxed_runtime::task::TaskService>()
                .map_or(0, |service| count(service.queue_depth())),
        },
        log: LogStat {
            line_drop_total: crate::logging::installed_drop_counter()
                .map(|counter| counter.line_drop_total()),
        },
        plugins: state
            .get::<StatSections>()
            .map(|sections| sections.snapshot())
            .unwrap_or_default(),
    }
}

fn resident_stat(service: &kxed_runtime::resident::ResidentService) -> ResidentStat {
    let metrics = service.metrics_snapshot();
    let placement = service.placement_metrics_snapshot();
    ResidentStat {
        instances: count(metrics.instances),
        instance_limit: count(metrics.instance_limit),
        mailbox_depth: count(metrics.mailbox_depth),
        mailbox_bytes: count(metrics.mailbox_bytes),
        placement: PlacementStat {
            epoch: placement.epoch,
            candidates: placement.candidates,
            degraded: placement.degraded,
            quorum_agreeing_members: placement.quorum_agreeing_members,
            quorum_size: placement.quorum_size,
        },
    }
}

fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}
