use super::{RedisTaskStore, commit, record, scripts};
use crate::task::TaskId;
use crate::task::storage::{TaskAdmission, TaskStoreError, cancelled_result};
use bytes::Bytes;
use serde_json::json;

/// `UniqueConflict::Replace` 取消原持有者时写入的编码结果；非替换接纳传空串。
pub(super) fn replaced_result(task: &TaskAdmission) -> Result<Bytes, TaskStoreError> {
    match task.unique {
        Some(unique) if unique.replace.is_some() => cancelled_result(&task.task_type),
        _ => Ok(Bytes::new()),
    }
}

impl RedisTaskStore {
    pub(super) async fn admit_record(&self, task: TaskAdmission) -> Result<TaskId, TaskStoreError> {
        task.validate()?;
        let metadata = record::Record::new(&task, self.inner.actor_id)?;
        let cancelled = replaced_result(&task)?;
        let value = self
            .eval(
                &scripts::TASKS,
                "admit",
                json!({"record": metadata}),
                &[task.input, cancelled],
            )
            .await
            .map_err(|error| commit(error, task.id))?;
        let id: String = value.convert().map_err(record::corrupt)?;
        id.parse().map_err(record::corrupt)
    }

    /// 整批在一次脚本里接纳：脚本先只读核对全部会失败的情形再写入，失败时一条都不写；期限到了结论未知。
    pub(super) async fn admit_records(
        &self,
        tasks: Vec<TaskAdmission>,
        deadline: tokio::time::Instant,
    ) -> Result<Vec<TaskId>, TaskStoreError> {
        let Some(first) = crate::task::storage::batch_witness(&tasks) else {
            return Ok(Vec::new());
        };
        let mut records = Vec::with_capacity(tasks.len());
        let mut inputs = Vec::with_capacity(tasks.len() * 2);
        let mut cancelled = Vec::with_capacity(tasks.len());
        for task in tasks {
            task.validate()?;
            records.push(record::Record::new(&task, self.inner.actor_id)?);
            cancelled.push(replaced_result(&task)?);
            inputs.push(task.input);
        }
        inputs.extend(cancelled);
        let admitted = self.eval(
            &scripts::TASKS,
            "admit_all",
            json!({"records": records}),
            &inputs,
        );
        let value = tokio::time::timeout_at(deadline, admitted)
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(first)))
            .map_err(|error| commit(error, first))?;
        let ids: Vec<String> = value.convert().map_err(record::corrupt)?;
        if ids.len() != records.len() {
            return Err(TaskStoreError::CorruptRecord);
        }
        ids.iter()
            .map(|id| id.parse().map_err(record::corrupt))
            .collect()
    }
}
