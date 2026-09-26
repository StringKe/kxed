//! 指标与进程探针的共用读取器。R6-R9 的断言全部按「相对本阶段基线的增量」
//! 判定：R0-R5 已经把同一批计数器推到非零，绝对阈值证明不了本阶段发生过什么。

use super::http;
use super::process::Node;
use std::time::{Duration, Instant};

pub(super) const DEGRADED: &str = "kxed_placement_degraded";
pub(super) const DEGRADED_QUORUM: &str = r#"kxed_placement_degraded_reason{reason="quorum"}"#;
pub(super) const SILENT_PEERS: &str = "kxed_fabric_placement_silent_peers";
pub(super) const EXCLUDED_PEERS: &str = "kxed_fabric_placement_excluded_peers";
pub(super) const UNSTABLE_IDENTITY: &str = "kxed_placement_unstable_identity";
pub(super) const LEASE_TEARDOWN: &str = "kxed_placement_lease_teardown_total";
pub(super) const CLAIM_RELEASED: &str = r#"kxed_placement_claim_total{outcome="released"}"#;
pub(super) const CLAIM_ABSENT: &str = r#"kxed_placement_claim_total{outcome="absent"}"#;
pub(super) const CLAIM_LEASE_WAIT: &str = r#"kxed_placement_claim_total{outcome="lease_wait"}"#;
pub(super) const CLAIM_SKIPPED: &str = r#"kxed_placement_claim_total{outcome="skipped"}"#;
pub(super) const RELOCATED: &str = r#"kxed_resident_deactivate_total{reason="relocated"}"#;
pub(super) const SUPERSEDED: &str = r#"kxed_resident_deactivate_total{reason="superseded"}"#;
pub(super) const ACTIVE: &str = "kxed_resident_active";

/// 接管握手的结局组合。`released` 与 `absent` 是前任给出的确定结论，
/// `lease_wait` 只是等租约自然过期，交接干净与否靠这三个数一起判断。
pub(super) const CLAIM_SERIES: [&str; 3] = [CLAIM_RELEASED, CLAIM_ABSENT, CLAIM_LEASE_WAIT];

/// 租约失效后的整体回收留下的两条痕迹：发起回收与实体真的被停用。
pub(super) const TEARDOWN_SERIES: [&str; 2] = [LEASE_TEARDOWN, RELOCATED];

pub(super) async fn value(node: &Node, series: &str) -> Result<f64, String> {
    let text = http::metrics(node.http)
        .await
        .ok_or_else(|| format!("node {} did not serve /metrics", node.index))?;
    http::metric(&text, series)
        .ok_or_else(|| format!("node {} does not expose {series}", node.index))
}

/// 阶段基线：一次抓取里同时取多条 series，避免逐条 scrape 之间被后台推进。
pub(super) async fn baseline(node: &Node, series: &[&str]) -> Result<Vec<f64>, String> {
    let text = http::metrics(node.http)
        .await
        .ok_or_else(|| format!("node {} did not serve /metrics", node.index))?;
    series
        .iter()
        .map(|name| {
            http::metric(&text, name)
                .ok_or_else(|| format!("node {} does not expose {name}", node.index))
        })
        .collect()
}

pub(super) async fn wait_at_least(
    node: &Node,
    series: &str,
    at_least: f64,
    timeout: Duration,
) -> Result<f64, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(observed) = value(node, series).await {
            if observed >= at_least {
                return Ok(observed);
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "node {} never reported {series} >= {at_least}",
                node.index
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub(super) async fn wait_value(
    node: &Node,
    series: &str,
    expected: f64,
    timeout: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    loop {
        if value(node, series).await == Ok(expected) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "node {} never reported {series} = {expected}",
                node.index
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub(super) async fn snapshot(node: &Node) -> Result<http::Probe, String> {
    http::probe(node.http)
        .await
        .ok_or_else(|| format!("node {} did not serve /probe", node.index))
}

pub(super) async fn stored(node: &Node, id: &str) -> Result<http::Stored, String> {
    http::stored(node.http, id)
        .await
        .ok_or_else(|| format!("node {} did not serve /stored/{id}", node.index))
}

/// harness 只激活过 `ROOM` 一个实体，全集群 `kxed_resident_active` 求和为 1 才算
/// 单 owner。迁移窗口内可能短暂为 0 或 2，因此在 `timeout` 内等它收敛。
pub(super) async fn wait_single_active(nodes: &[Node], timeout: Duration) -> Result<usize, String> {
    let deadline = Instant::now() + timeout;
    loop {
        let mut samples = Vec::with_capacity(nodes.len());
        for node in nodes.iter().filter(|node| node.is_running()) {
            samples.push((node.index, value(node, ACTIVE).await.ok()));
        }
        if let Some(index) = single_holder(&samples) {
            return Ok(index);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "cluster never settled on exactly one active resident (last samples {samples:?})"
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// `(进程下标, kxed_resident_active)`，`None` 表示这次抓取失败。
fn single_holder(samples: &[(usize, Option<f64>)]) -> Option<usize> {
    let mut total = 0f64;
    let mut holder = None;
    for (index, active) in samples {
        // 读不到的进程可能仍持有陈旧实例，按 0 计入会让双 active 蒙混过关。
        let active = (*active)?;
        total += active;
        if active >= 1.0 {
            holder = Some(*index);
        }
    }
    (total == 1.0).then_some(holder).flatten()
}

#[cfg(test)]
mod tests {
    use super::single_holder;

    #[test]
    fn exactly_one_active_process_is_the_holder() {
        let samples = [(0, Some(0.0)), (1, Some(1.0)), (2, Some(0.0))];
        assert_eq!(single_holder(&samples), Some(1));
    }

    #[test]
    fn two_active_processes_are_not_a_single_holder() {
        let samples = [(0, Some(1.0)), (1, Some(1.0)), (2, Some(0.0))];
        assert_eq!(single_holder(&samples), None);
    }

    #[test]
    fn a_process_whose_metrics_could_not_be_read_blocks_convergence() {
        let samples = [(0, Some(1.0)), (1, None), (2, Some(0.0))];
        assert_eq!(single_holder(&samples), None);
    }
}
