//! 放置 quorum 的配置期校验。quorum 只有在超过集群实际规模的一半时才能保证
//! 唯一 owner，而进程启动时唯一能拿到的规模信息就是运维声明的 expected_nodes。

use super::ConfigError;
use crate::types::MAX_NODES;

/// quorum 只能在「有对端」时保护任何东西：`seeds` 为空是单进程部署，固定 1；
/// `seeds` 非空却允许 1 会让被隔离的进程继续自认 owner，所以 fail-closed 拒绝启动。
pub(super) fn placement_quorum(
    value: Option<&str>,
    expected_nodes: Option<&str>,
    seeds: &[String],
) -> Result<u16, ConfigError> {
    let quorum = match value.map(str::trim).filter(|value| !value.is_empty()) {
        None => 1,
        Some(value) => value
            .parse::<u16>()
            .ok()
            .filter(|quorum| *quorum >= 1)
            .ok_or_else(|| ConfigError::Invalid("fabric.placement.quorum".into()))?,
    };
    reject_isolated_quorum(quorum, seeds)?;
    reject_unreachable_quorum(quorum)?;
    if seeds.is_empty() && quorum > 1 {
        return Err(ConfigError::Invalid(
            "fabric.placement.quorum > 1 requires fabric.seeds; a seedless process can never reach it".into(),
        ));
    }
    reject_minority_quorum(quorum, expected_nodes)?;
    Ok(quorum)
}

/// `boot` 对 direct 构造的配置复核同一条判据，所以判据与文案只有这一份。
pub(super) fn reject_isolated_quorum(quorum: u16, seeds: &[String]) -> Result<(), ConfigError> {
    if !seeds.is_empty() && quorum < 2 {
        return Err(ConfigError::Invalid(
            "fabric.placement.quorum must be >= 2 when fabric.seeds is configured".into(),
        ));
    }
    Ok(())
}

/// 成员表最多 `MAX_NODES` 项，更大的 quorum 永远凑不齐，放置面会一直 degraded 而进程照常启动。
pub(super) fn reject_unreachable_quorum(quorum: u16) -> Result<(), ConfigError> {
    if usize::from(quorum) > MAX_NODES {
        return Err(ConfigError::Invalid(format!(
            "fabric.placement.quorum must not exceed the {MAX_NODES}-member cluster limit"
        )));
    }
    Ok(())
}

/// 声明了目标规模就把「quorum 必须是严格多数派」从部署 manifest 下沉到框架，
/// compose、EC2、k8s 与自定义部署一并覆盖；不声明时保持既有行为。
/// 错误只报字段路径，不回显输入值。
fn reject_minority_quorum(quorum: u16, expected_nodes: Option<&str>) -> Result<(), ConfigError> {
    let Some(expected) = expected_nodes
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(());
    };
    let expected = expected
        .parse::<u16>()
        .ok()
        .filter(|expected| *expected >= 1)
        .ok_or_else(|| ConfigError::Invalid("fabric.placement.expected_nodes".into()))?;
    if u32::from(quorum) * 2 <= u32::from(expected) {
        return Err(ConfigError::Invalid(
            "fabric.placement.quorum must be a strict majority of fabric.placement.expected_nodes"
                .into(),
        ));
    }
    if quorum > expected {
        return Err(ConfigError::Invalid(
            "fabric.placement.quorum must not exceed fabric.placement.expected_nodes".into(),
        ));
    }
    Ok(())
}
