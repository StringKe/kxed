use super::SyncRelay;
use crate::search::sync::sql::now_ms;
use crate::search::sync::status;
use crate::search::{IndexWriter, SearchError};
use kxed_utils::log_gate::LogWindow;
use std::sync::PoisonError;
use std::time::{Duration, Instant};

/// 慢盘大积压时全表统计可能持续超时，独立的短期限让它不拖住下一轮领取。
const STATUS_TIMEOUT: Duration = Duration::from_secs(2);

/// 一轮 `run_once` 的计数。`claimed` 是领取的 outbox 行数，`keys` 是合并后的 key 数。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RelayReport {
    pub claimed: u64,
    pub keys: u64,
    pub applied: u64,
    pub ignored: u64,
    pub retried: u64,
    pub dead_lettered: u64,
    /// 序号不高于导入版本、被换发新序号重新入队的 key。
    pub reissued: u64,
    /// 租约将尽或引擎写入超过本轮截止时间而放弃、留待租约过期后重领的 key。
    pub abandoned: u64,
    /// 引擎接受的批次，不含全部条目都回 `Unavailable` 的批次。
    pub written: u64,
    /// 按不可达退避、不计 attempts 的 key。
    pub unavailable: u64,
}

impl RelayReport {
    /// 没有任何批写成功且出现过不可达或放弃：托管循环与追平据此退避，不因批满而立即继续。
    pub(in crate::search::sync) fn stalled(&self) -> bool {
        self.written == 0 && (self.unavailable > 0 || self.abandoned > 0)
    }
}

pub(super) fn accumulate(total: &mut RelayReport, report: &RelayReport) {
    total.claimed += report.claimed;
    total.keys += report.keys;
    total.applied += report.applied;
    total.ignored += report.ignored;
    total.retried += report.retried;
    total.dead_lettered += report.dead_lettered;
    total.reissued += report.reissued;
    total.abandoned += report.abandoned;
    total.written += report.written;
    total.unavailable += report.unavailable;
}

impl<E: IndexWriter> SyncRelay<E> {
    /// 积压统计要扫描整个 outbox（GROUP BY），空闲轮询与批满连续领取都按 `status_interval` 节流；失败同样计入节流，否则统计持续超时时每个成功轮次都重跑全表扫描。失败只记录，不改变已结算的本轮结果。
    pub(super) async fn publish_status(&self) {
        let last = *self
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.is_some_and(|at| at.elapsed() < self.status_interval) {
            return;
        }
        let budget = STATUS_TIMEOUT.min(self.settings().lease / 4);
        let previous = self
            .backlogged
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let refresh = async {
            let seen = self.store.outbox_backlogs().await?;
            Ok::<_, SearchError>(status::publish_metrics(seen, &self.registry, previous))
        };
        let refreshed = tokio::time::timeout(budget, refresh)
            .await
            .unwrap_or(Err(SearchError::Unavailable));
        *self
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        match refreshed {
            Ok(backlogged) => {
                *self
                    .backlogged
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = backlogged;
                metrics::gauge!("kxed_search_sync_status_last_success_timestamp_seconds")
                    .set(now_ms() as f64 / 1_000.0);
            }
            Err(error) => {
                static GATE: LogWindow = LogWindow::default_window();
                if let Some(suppressed) = GATE.admit_now() {
                    tracing::warn!(error = %error, suppressed, "search sync status refresh failed");
                }
                metrics::counter!("kxed_search_sync_status_failure_total").increment(1);
            }
        }
    }
}
