//! 失效检测参数的配置解析与范围校验。判死过快会把短暂 GC 停顿误判为节点离线并触发迁移，过慢则会拉长故障接管时延，须允许部署方按网络抖动调整。

use super::FabricConfigError;
use std::time::Duration;

/// chitchat 失效检测阈值、gossip 周期与成员清理保留期参数。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FabricDetector {
    /// phi accrual 判死阈值，越大对抖动越宽容。
    pub phi_threshold: f64,
    /// gossip 同步轮次间隔，同时决定 mesh 定向 gossip 的节奏。
    pub gossip_interval: Duration,
    /// 已判死成员在 gossip 状态中的保留时长。
    pub dead_node_grace: Duration,
    /// KV 删除标记在 gossip 中传播的保留期，不超过重放窗口保留期。
    pub deletion_grace: Duration,
}

impl Default for FabricDetector {
    fn default() -> Self {
        Self {
            phi_threshold: DEFAULT_PHI,
            gossip_interval: DEFAULT_GOSSIP,
            dead_node_grace: DEFAULT_GRACE,
            deletion_grace: DEFAULT_DELETION_GRACE,
        }
    }
}

impl FabricDetector {
    /// 采样窗口的初值与上界均按 gossip 间隔比例派生，避免出现互相矛盾的独立参数。
    pub(crate) fn initial_interval(&self) -> Duration {
        self.gossip_interval
    }

    pub(crate) fn max_interval(&self) -> Duration {
        self.gossip_interval * MAX_INTERVAL_ROUNDS
    }
}

const DEFAULT_PHI: f64 = 8.0;
const DEFAULT_GOSSIP: Duration = Duration::from_millis(500);
const DEFAULT_GRACE: Duration = Duration::from_secs(3600);
const DEFAULT_DELETION_GRACE: Duration = Duration::from_secs(900);
const MAX_INTERVAL_ROUNDS: u32 = 10;
const PHI_MAX: f64 = 64.0;
const GOSSIP_MIN: Duration = Duration::from_millis(50);
const GOSSIP_MAX: Duration = Duration::from_secs(5);
const GRACE_MIN: Duration = Duration::from_secs(60);
const GRACE_MAX: Duration = Duration::from_secs(86_400);

const PHI_FIELD: &str = "fabric.detector.phi_threshold";
const GOSSIP_FIELD: &str = "fabric.detector.gossip_interval";
const GRACE_FIELD: &str = "fabric.detector.dead_node_grace";
const DELETION_FIELD: &str = "fabric.detector.deletion_grace";

/// 越界即拒绝启动，错误只报字段路径，不回显输入。
pub(super) fn detector(
    phi_threshold: Option<&str>,
    gossip_interval: Option<&str>,
    dead_node_grace: Option<&str>,
    deletion_grace: Option<&str>,
) -> Result<FabricDetector, FabricConfigError> {
    let parsed = FabricDetector {
        phi_threshold: scalar(phi_threshold, PHI_FIELD, DEFAULT_PHI, str::parse)?,
        gossip_interval: scalar(
            gossip_interval,
            GOSSIP_FIELD,
            DEFAULT_GOSSIP,
            kxed_duration::parse_duration,
        )?,
        dead_node_grace: scalar(
            dead_node_grace,
            GRACE_FIELD,
            DEFAULT_GRACE,
            kxed_duration::parse_duration,
        )?,
        deletion_grace: scalar(
            deletion_grace,
            DELETION_FIELD,
            DEFAULT_DELETION_GRACE,
            kxed_duration::parse_duration,
        )?,
    };
    validate_detector(&parsed)?;
    Ok(parsed)
}

/// direct 构造的 `FabricSettings` 没经过任何解析器，`boot` 用同一段判据复核。
pub(super) fn validate_detector(detector: &FabricDetector) -> Result<(), FabricConfigError> {
    if !(detector.phi_threshold > 0.0 && detector.phi_threshold <= PHI_MAX) {
        return Err(FabricConfigError::Invalid(PHI_FIELD.into()));
    }
    if !(GOSSIP_MIN..=GOSSIP_MAX).contains(&detector.gossip_interval) {
        return Err(FabricConfigError::Invalid(GOSSIP_FIELD.into()));
    }
    if !(GRACE_MIN..=GRACE_MAX).contains(&detector.dead_node_grace) {
        return Err(FabricConfigError::Invalid(GRACE_FIELD.into()));
    }
    let replay_retention =
        detector.dead_node_grace + crate::fabric::membership::REPLAY_RETENTION_MARGIN;
    if !(GRACE_MIN..=replay_retention).contains(&detector.deletion_grace) {
        return Err(FabricConfigError::Invalid(DELETION_FIELD.into()));
    }
    Ok(())
}

pub(super) fn scalar<T, E>(
    value: Option<&str>,
    field: &'static str,
    fallback: T,
    parse: impl FnOnce(&str) -> Result<T, E>,
) -> Result<T, FabricConfigError> {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        None => Ok(fallback),
        Some(value) => parse(value).map_err(|_| FabricConfigError::Invalid(field.into())),
    }
}
