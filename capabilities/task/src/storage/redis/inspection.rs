use super::{record, scripts, RedisTaskStore};
use crate::storage::{Inspection, StoredTask, TaskStoreError};
use crate::TaskId;
use fred::types::Value;
use serde_json::json;

/// get 与 inspect 的回复带标签：`found` 后跟记录，`expired` 后跟过期时刻，`absent` 单独一项。
enum Tagged {
    Found(Value),
    Expired(i64),
    Absent,
}

impl RedisTaskStore {
    pub(super) async fn stored(&self, id: TaskId) -> Result<Option<StoredTask>, TaskStoreError> {
        match self.lookup("get", id).await? {
            Tagged::Found(value) => record::decode(value).map(Some),
            Tagged::Expired(_) | Tagged::Absent => Ok(None),
        }
    }

    pub(super) async fn inspection(&self, id: TaskId) -> Result<Inspection, TaskStoreError> {
        Ok(match self.lookup("inspect", id).await? {
            Tagged::Found(value) => Inspection::Found(record::snapshot(value)?),
            Tagged::Expired(expired_at_unix_millis) => Inspection::Expired {
                expired_at_unix_millis,
            },
            Tagged::Absent => Inspection::Absent,
        })
    }

    async fn lookup(&self, operation: &str, id: TaskId) -> Result<Tagged, TaskStoreError> {
        let request = json!({"id": id.to_string()});
        let value = self.eval(&scripts::TASKS, operation, request, &[]).await?;
        tagged(value)
    }
}

fn tagged(value: Value) -> Result<Tagged, TaskStoreError> {
    let Value::Array(mut items) = value else {
        return Err(TaskStoreError::CorruptRecord);
    };
    let tag = items.first().and_then(Value::as_string);
    match (tag.as_deref(), items.len()) {
        (Some("found"), 2) => Ok(Tagged::Found(items.pop().unwrap_or(Value::Null))),
        (Some("expired"), 2) => {
            let expires = items.pop().and_then(|value| value.as_string());
            let expires = expires.ok_or(TaskStoreError::CorruptRecord)?;
            let millis = record::decimal(&expires)?;
            Ok(Tagged::Expired(
                i64::try_from(millis).map_err(record::corrupt)?,
            ))
        }
        (Some("absent"), 1) => Ok(Tagged::Absent),
        _ => Err(TaskStoreError::CorruptRecord),
    }
}
