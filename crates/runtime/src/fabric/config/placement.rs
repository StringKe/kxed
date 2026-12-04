//! 放置 quorum 的配置期推导与校验。quorum 只有在超过集群实际规模的一半时才能保证唯一 owner，而进程启动时唯一能拿到的规模信息就是运维声明的 expected_nodes。

use super::FabricConfigError;
use crate::fabric::types::MAX_NODES;

/// quorum 只能在「有对端」时保护任何东西：既无 `seeds` 也未开启自动发现时是单进程部署，缺省 1；
/// 组网配置下缺省取 `expected_nodes / 2 + 1`，运维只声明规模，两个值不会配得互相矛盾。
/// 两者都没给时无从推出多数派，fail-closed 拒绝启动。
pub(super) fn placement_quorum(
    value: Option<&str>,
    expected_nodes: Option<&str>,
    clustered: bool,
) -> Result<u16, FabricConfigError> {
    let expected = parse_expected_nodes(expected_nodes)?;
    let quorum = match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => value
            .parse::<u16>()
            .ok()
            .filter(|quorum| *quorum >= 1)
            .ok_or_else(|| {
                FabricConfigError::Invalid("fabric.placement.quorum must be an integer >= 1".into())
            })?,
        None if !clustered => 1,
        None => match expected {
            Some(expected) => expected / 2 + 1,
            None => {
                return Err(FabricConfigError::Invalid(
                    "fabric.placement.expected_nodes is required when fabric.seeds or fabric.discovery.mode is configured and fabric.placement.quorum is not".into(),
                ))
            }
        },
    };
    reject_isolated_quorum(quorum, clustered)?;
    reject_unreachable_quorum(quorum)?;
    if !clustered && quorum > 1 {
        return Err(FabricConfigError::Invalid(
            "fabric.placement.quorum > 1 requires fabric.seeds or fabric.discovery.mode; a standalone process can never reach it".into(),
        ));
    }
    reject_minority_quorum(quorum, expected)?;
    Ok(quorum)
}

/// 错误只报字段路径，不回显输入值。
fn parse_expected_nodes(value: Option<&str>) -> Result<Option<u16>, FabricConfigError> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let expected = value
        .parse::<u16>()
        .ok()
        .filter(|expected| *expected >= 1)
        .ok_or_else(|| {
            FabricConfigError::Invalid(
                "fabric.placement.expected_nodes must be an integer >= 1".into(),
            )
        })?;
    if usize::from(expected) > MAX_NODES {
        return Err(FabricConfigError::Invalid(format!(
            "fabric.placement.expected_nodes must not exceed the {MAX_NODES}-member cluster limit"
        )));
    }
    Ok(Some(expected))
}

/// `boot` 对 direct 构造的配置复核同一条判据，所以判据与文案只有这一份。
pub(super) fn reject_isolated_quorum(
    quorum: u16,
    clustered: bool,
) -> Result<(), FabricConfigError> {
    if clustered && quorum < 2 {
        return Err(FabricConfigError::Invalid(
            "fabric.placement.quorum must be >= 2 when fabric.seeds or fabric.discovery.mode is configured".into(),
        ));
    }
    Ok(())
}

/// 成员表最多 `MAX_NODES` 项，更大的 quorum 永远凑不齐，放置面会一直 degraded 而进程照常启动。
pub(super) fn reject_unreachable_quorum(quorum: u16) -> Result<(), FabricConfigError> {
    if usize::from(quorum) > MAX_NODES {
        return Err(FabricConfigError::Invalid(format!(
            "fabric.placement.quorum must not exceed the {MAX_NODES}-member cluster limit"
        )));
    }
    Ok(())
}

/// 声明了目标规模就把「quorum 必须是严格多数派」从部署 manifest 下沉到框架，compose、EC2、k8s 与自定义部署一并覆盖；只给显式 quorum 时不做这条校验。
fn reject_minority_quorum(quorum: u16, expected: Option<u16>) -> Result<(), FabricConfigError> {
    let Some(expected) = expected else {
        return Ok(());
    };
    if u32::from(quorum) * 2 <= u32::from(expected) {
        return Err(FabricConfigError::Invalid(
            "fabric.placement.quorum must be a strict majority of fabric.placement.expected_nodes"
                .into(),
        ));
    }
    if quorum > expected {
        return Err(FabricConfigError::Invalid(
            "fabric.placement.quorum must not exceed fabric.placement.expected_nodes".into(),
        ));
    }
    Ok(())
}
