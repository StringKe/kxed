//! 失效检测面的配置期解析与校验。判死太快会把一次 GC 停顿当成成员离开并触发
//! 全量实体迁移，太慢会让接管晚于业务可接受的时延；这段只能由部署方按机房实
//! 际抖动定，硬编码常量在任何一端都不成立。

use super::FabricConfigError;
use std::time::Duration;

/// chitchat 失效检测与 gossip 节奏。默认值与曾经的硬编码常量逐位相同，
/// 不配置时行为不变。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FabricDetector {
    /// phi accrual 判死阈值，越大越迟钝。
    pub phi_threshold: f64,
    /// gossip 轮次间隔，同时决定 mesh 定向 gossip 的节奏。
    pub gossip_interval: Duration,
    /// 判死成员在 gossip 状态里保留多久后彻底删除。
    pub dead_node_grace: Duration,
}

impl Default for FabricDetector {
    fn default() -> Self {
        Self {
            phi_threshold: DEFAULT_PHI,
            gossip_interval: DEFAULT_GOSSIP,
            dead_node_grace: DEFAULT_GRACE,
        }
    }
}

impl FabricDetector {
    /// 采样窗口的初值与上界都由 gossip 间隔派生：单独开旋钮只会让部署方配出
    /// 一组互相矛盾的参数，而它们对判死的影响只有相对间隔才有意义。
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
const MAX_INTERVAL_ROUNDS: u32 = 10;
const PHI_MAX: f64 = 64.0;
const GOSSIP_MIN: Duration = Duration::from_millis(50);
const GOSSIP_MAX: Duration = Duration::from_secs(5);
const GRACE_MIN: Duration = Duration::from_secs(60);
const GRACE_MAX: Duration = Duration::from_secs(86_400);

const PHI_FIELD: &str = "fabric.detector.phi_threshold";
const GOSSIP_FIELD: &str = "fabric.detector.gossip_interval";
const GRACE_FIELD: &str = "fabric.detector.dead_node_grace";

/// 三个值一律 fail-closed：越界即拒绝启动，错误只报字段路径，不回显输入。
pub(super) fn detector(
    phi_threshold: Option<&str>,
    gossip_interval: Option<&str>,
    dead_node_grace: Option<&str>,
) -> Result<FabricDetector, FabricConfigError> {
    let parsed = FabricDetector {
        phi_threshold: scalar(phi_threshold, PHI_FIELD, DEFAULT_PHI, str::parse)?,
        gossip_interval: scalar(
            gossip_interval,
            GOSSIP_FIELD,
            DEFAULT_GOSSIP,
            humantime::parse_duration,
        )?,
        dead_node_grace: scalar(
            dead_node_grace,
            GRACE_FIELD,
            DEFAULT_GRACE,
            humantime::parse_duration,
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
