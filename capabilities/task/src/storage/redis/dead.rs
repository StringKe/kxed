use super::{commit, record, scripts, RedisTaskStore};
use crate::storage::{
    DeadLetterScan, DeadLetterStore, StoredDeadLetter, StoredTaskType, TaskAdmission,
    TaskStoreError, MAX_DEAD_LETTER_PAGE,
};
use crate::{TaskFuture, TaskId};
use kxed_core::audit::Actor;
use serde_json::json;

impl DeadLetterStore for RedisTaskStore {
    fn list_dead(
        &self,
        scan: DeadLetterScan,
    ) -> TaskFuture<'_, Result<Vec<StoredDeadLetter>, TaskStoreError>> {
        Box::pin(async move {
            scan.validate()?;
            let after = scan
                .after
                .map(|after| json!({"score": after.dead_unix_millis, "id": after.id.to_string()}));
            // cjson 把 null 解成真值 `cjson.null`，可选字段没有值时不写进请求。
            let mut request = json!({"limit": scan.limit});
            if let Some(identity) = scan.identity {
                request["identity"] = identity.into();
            }
            if let Some(after) = after {
                request["after"] = after;
            }
            let rows: Vec<(String, String, String, u32, i64)> = self
                .eval(&scripts::DEAD, "list", request, &[])
                .await?
                .convert()
                .map_err(record::corrupt)?;
            rows.into_iter()
                .map(|(id, kind, identity, version, dead_unix_millis)| {
                    Ok(StoredDeadLetter {
                        id: id.parse().map_err(record::corrupt)?,
                        task_type: StoredTaskType {
                            kind: kind.parse().map_err(record::corrupt)?,
                            identity,
                            version,
                        },
                        dead_unix_millis,
                    })
                })
                .collect()
        })
    }

    fn requeue_dead(
        &self,
        id: TaskId,
        replacement: TaskAdmission,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            replacement.validate()?;
            let metadata = record::Record::new(&replacement, self.inner.actor_id)?;
            let request = json!({"id": id.to_string(), "record": metadata});
            let value = self
                .eval(&scripts::DEAD, "requeue", request, &[replacement.input])
                .await
                .map_err(|error| commit(error, replacement.id))?;
            if value.is_null() {
                return Ok(false);
            }
            value.convert().map_err(record::corrupt)
        })
    }

    fn purge_dead(
        &self,
        ids: Vec<TaskId>,
        actor: Actor,
    ) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        Box::pin(async move {
            if ids.len() > MAX_DEAD_LETTER_PAGE {
                return Err(TaskStoreError::InvalidRecord);
            }
            if ids.is_empty() {
                return Ok(0);
            }
            let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
            let request = json!({"ids": ids, "by": self.by(&actor)?});
            self.eval(&scripts::DEAD, "purge", request, &[])
                .await?
                .convert()
                .map_err(record::corrupt)
        })
    }
}
