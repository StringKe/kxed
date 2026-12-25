//! 计数查询：并发上限、单次期限与合并后的故障日志。

use super::PanelBadge;
use crate::sdui::{Viewer, WarnWindow};
use futures_util::{StreamExt, stream};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::time::timeout;

/// 同时进行的计数查询上限，与 Resource 可见性裁决同一个并发预算。
const CONCURRENCY: usize = crate::fly::AUTHORIZE_CONCURRENCY;

/// 计数来源故障时每次进入页面都会走到这里，逐条 warn 会让日志量随页面打开速率增长。
static FAILURES: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

/// `load_async` 的结果按条目顺序排好，未取的位置是 `None`。
pub(super) async fn count_all(
    jobs: Vec<(usize, Arc<PanelBadge>)>,
    viewer: Viewer,
    limit: Duration,
) -> Vec<Option<u64>> {
    let size = jobs.len();
    let mut values = vec![None; size];
    for (index, value) in count_jobs(jobs, viewer, limit).await {
        values[index] = value;
    }
    values
}

pub(super) async fn count_jobs(
    jobs: Vec<(usize, Arc<PanelBadge>)>,
    viewer: Viewer,
    limit: Duration,
) -> Vec<(usize, Option<u64>)> {
    stream::iter(jobs)
        .map(|(index, badge)| {
            let viewer = viewer.clone();
            async move { (index, bounded(&badge, viewer, limit).await) }
        })
        .buffer_unordered(CONCURRENCY)
        .collect()
        .await
}

/// 失败与超时都按读不到处理并记一条合并后的 warn；原文可能带连接信息，不进页面。
async fn bounded(badge: &PanelBadge, viewer: Viewer, limit: Duration) -> Option<u64> {
    let error = match timeout(limit, (badge.count)(viewer)).await {
        Ok(Ok(value)) => return Some(value),
        Ok(Err(error)) => error.to_string(),
        Err(_) => "timed out".to_string(),
    };
    if let Some(suppressed) = FAILURES.admit() {
        tracing::warn!(target: "kxed::livecell", %error, suppressed, "Fly panel badge count unavailable");
    }
    None
}
