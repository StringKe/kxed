use super::claim::quarantined;
use super::{RedisTaskStore, lease, record, retention};
use crate::task::TaskStatus;
use crate::task::storage::{MAX_STORED_TASK_BYTES, TaskAdmission, TaskLease, TaskStoreError};
use bytes::Bytes;
use serde_json::json;
use std::time::Duration;

impl RedisTaskStore {
    /// 终态与后继由同一个 `finish` 脚本写入：租约失效时脚本在任何写入前返回，后继也不写。
    pub(super) async fn finish_following(
        &self,
        token: TaskLease,
        status: TaskStatus,
        result: Bytes,
        duration: Duration,
        followers: Vec<TaskAdmission>,
    ) -> Result<bool, TaskStoreError> {
        if !status.is_terminal() || result.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::InvalidRecord);
        }
        let mut records = Vec::with_capacity(followers.len());
        let mut bytes = Vec::with_capacity(followers.len() * 2 + 1);
        let mut cancelled = Vec::with_capacity(followers.len());
        bytes.push(result);
        for follower in followers {
            follower.validate()?;
            records.push(record::Record::new(&follower, self.inner.actor_id)?);
            cancelled.push(super::admission::replaced_result(&follower)?);
            bytes.push(follower.input);
        }
        bytes.extend(cancelled);
        let request = json!({
            "lease": lease(token), "state": record::code(status),
            "retention": retention(duration)?, "followers": records,
        });
        self.settle_flag("finish", token, request, &bytes).await
    }

    /// finish 与 release 额外带回唤醒时隔离的 parked child。
    pub(super) async fn settle_flag(
        &self,
        operation: &str,
        token: TaskLease,
        request: serde_json::Value,
        bytes: &[Bytes],
    ) -> Result<bool, TaskStoreError> {
        let Some(value) = self.leased_eval(operation, token, request, bytes).await? else {
            return Ok(false);
        };
        let (settled, woken): (bool, Vec<String>) = value.convert().map_err(record::corrupt)?;
        quarantined(&woken);
        Ok(settled)
    }
}
