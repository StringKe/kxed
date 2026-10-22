//! 按声明名或队列批量取消还没开始执行的 Task。名字与队列在这里解析成存储里的声明，存储只按声明取候选，
//! 取消时重新核对状态：已被领取、正在执行的记录不受影响。

use super::super::TaskService;
use super::stored::cancelled_result;
use crate::storage::{StoredTaskType, TaskStoreError, MAX_STORE_CLAIM_BATCH};
use crate::TaskControlError;

pub(crate) const MAX_PENDING_CANCEL: usize = 10_000;

/// [`TaskService::cancel_pending`] 的结论：`more` 为 true 表示停在上界时还有可取消的记录，重跑接着取消。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct PendingCancelReport {
    pub cancelled: u64,
    pub more: bool,
}

impl TaskService {
    /// 取消共享存储里状态为 `Scheduled` 或 `Queued` 的 Task，至多 `limit` 条，上限 10000；`limit` 为 0 返回 `InvalidLimit`。
    /// `name` 是声明名、别名（取整个声明）或存储里的遗留名，`queue` 取该队列的 Normal 声明，两者同给取交集，都不给取全部；
    /// 图的 child 随 root 处理，不单独取消。显式内存模式没有共享存储，返回 `Storage(UnsupportedBackend)`。
    pub async fn cancel_pending(
        &self,
        name: Option<&str>,
        queue: Option<&str>,
        limit: usize,
    ) -> Result<PendingCancelReport, TaskControlError> {
        if limit == 0 {
            return Err(TaskControlError::InvalidLimit);
        }
        let Some(durable) = self.inner.durable.get() else {
            return Err(TaskControlError::Storage(
                TaskStoreError::UnsupportedBackend,
            ));
        };
        let timeout = self.inner.settings.storage_startup_timeout;
        let census = tokio::time::timeout(timeout, durable.store.name_census())
            .await
            .map_err(|_| TaskControlError::Timeout)?
            .map_err(TaskControlError::Storage)?;
        let names = name.map(|name| self.names_of(name));
        let queued: Option<Vec<String>> = queue.map(|queue| {
            let declarations = self.inner.registry.queue_declarations(queue);
            declarations
                .into_iter()
                .map(|declared| declared.name)
                .collect()
        });
        let selected = |name: &str| {
            names
                .as_ref()
                .is_none_or(|names| names.iter().any(|known| known == name))
                && queued
                    .as_ref()
                    .is_none_or(|names| names.iter().any(|known| known == name))
        };
        let mut targets = Vec::new();
        for row in census.into_iter().filter(|row| selected(&row.name)) {
            let task_type = StoredTaskType {
                kind: row.key,
                name: row.name,
                version: row.version,
            };
            let result = cancelled_result(&task_type)?;
            targets.push((task_type, result));
        }
        let limit = limit.min(MAX_PENDING_CANCEL);
        let mut report = PendingCancelReport::default();
        let chunks: Vec<_> = targets
            .chunks(crate::storage::MAX_STORE_DECLARATIONS)
            .collect();
        for (index, chunk) in chunks.iter().enumerate() {
            loop {
                let done = usize::try_from(report.cancelled).unwrap_or(usize::MAX);
                let page = (limit - done).min(MAX_STORE_CLAIM_BATCH);
                let actor = kxed_core::audit::current_actor();
                let ttl = self.inner.settings.result_ttl;
                let cancel = durable
                    .store
                    .cancel_pending(chunk.to_vec(), page, ttl, actor);
                let (ids, more) = tokio::time::timeout(timeout, cancel)
                    .await
                    .map_err(|_| TaskControlError::Timeout)?
                    .map_err(TaskControlError::Storage)?;
                for id in &ids {
                    if let Some(entry) = self.inner.runtime.get(*id) {
                        self.inner.runtime.cancel(&entry);
                    }
                    durable.signals.settled(*id);
                    self.inner.runtime.metrics.record_cancel(false);
                }
                report.cancelled += ids.len() as u64;
                let reached = usize::try_from(report.cancelled).unwrap_or(usize::MAX) >= limit;
                if reached {
                    report.more = more || index + 1 < chunks.len();
                    return Ok(report);
                }
                if !more {
                    break;
                }
            }
        }
        Ok(report)
    }

    /// 声明名或别名取整个声明的全部名字；不属于任何声明的名字按存储里的遗留名原样匹配。
    fn names_of(&self, name: &str) -> Vec<String> {
        let declared = self.inner.registry.declared_types(name);
        if declared.is_empty() {
            return vec![name.to_owned()];
        }
        declared.into_iter().map(|declared| declared.name).collect()
    }
}
