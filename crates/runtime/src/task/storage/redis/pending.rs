use super::census::{PRIORITIES, STATUS_PAGE};
use super::claim::quarantined;
use super::{commit, record, retention, scripts, RedisTaskStore};
use crate::task::storage::{
    StoredTaskType, TaskStoreError, MAX_STORED_TASK_BYTES, MAX_STORE_CLAIM_BATCH,
};
use crate::task::{TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::Actor;
use serde_json::json;
use std::time::Duration;

impl RedisTaskStore {
    /// `pending` 为 true 时脚本只取消 Scheduled 与 Queued 且不是图 child 的记录，其余返回当前状态、不改记录。
    pub(super) async fn cancel_record(
        &self,
        id: TaskId,
        result: Bytes,
        retention: &str,
        by: &super::audit::ActorPair,
        pending: bool,
    ) -> Result<Option<TaskStatus>, TaskStoreError> {
        if result.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::InvalidRecord);
        }
        let request =
            json!({"id": id.to_string(), "retention": retention, "by": by, "pending": pending});
        let value = self
            .eval(&scripts::TASKS, "cancel", request, &[result])
            .await
            .map_err(|error| commit(error, id))?;
        if value.is_null() {
            return Ok(None);
        }
        let (code, woken): (u8, Vec<String>) = value.convert().map_err(record::corrupt)?;
        quarantined(&woken);
        record::status(code).map(Some)
    }

    /// 与状态普查一样按声明与优先级分页读 ready 集合凑出 `limit + 1` 个候选，再逐条带 `pending` 条件取消。
    pub(super) async fn cancel_pending_records(
        &self,
        targets: Vec<(StoredTaskType, Bytes)>,
        limit: usize,
        duration: Duration,
        actor: Actor,
    ) -> Result<(Vec<TaskId>, bool), TaskStoreError> {
        if !(1..=MAX_STORE_CLAIM_BATCH).contains(&limit) || targets.is_empty() {
            return Err(TaskStoreError::InvalidRecord);
        }
        let (by, retention) = (self.by(&actor)?, retention(duration)?);
        let mut candidates: Vec<(TaskId, Bytes)> = Vec::new();
        'declarations: for (declared, _, hash) in self.declarations().await? {
            let Some((_, result)) = targets.iter().find(|(target, _)| {
                (target.kind, target.name.as_str(), target.version)
                    == (declared.kind, declared.name.as_str(), declared.version)
            }) else {
                continue;
            };
            for priority in PRIORITIES {
                let mut start = 0;
                loop {
                    let request = json!({ "declaration": hash, "priority": priority, "start": start, "count": STATUS_PAGE });
                    let (page, read): (Vec<String>, u64) = self
                        .eval(&scripts::TASKS, "pending", request, &[])
                        .await?
                        .convert()
                        .map_err(record::corrupt)?;
                    for id in page {
                        candidates.push((id.parse().map_err(record::corrupt)?, result.clone()));
                        if candidates.len() > limit {
                            break 'declarations;
                        }
                    }
                    if read < STATUS_PAGE {
                        break;
                    }
                    start += STATUS_PAGE;
                }
            }
        }
        let more = candidates.len() > limit;
        let mut cancelled = Vec::new();
        for (id, result) in candidates.into_iter().take(limit) {
            let status = self
                .cancel_record(id, result, &retention, &by, true)
                .await?;
            if status == Some(TaskStatus::Cancelled) {
                cancelled.push(id);
            }
        }
        Ok((cancelled, more))
    }
}
