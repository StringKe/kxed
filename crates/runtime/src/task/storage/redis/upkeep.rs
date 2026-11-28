use super::{lease, record, RedisTaskStore};
use crate::task::storage::{TaskLease, TaskStoreError};
use serde_json::json;

impl RedisTaskStore {
    pub(super) async fn hold_unexplained_record(
        &self,
        token: TaskLease,
    ) -> Result<Option<u32>, TaskStoreError> {
        let request = json!({"lease": lease(token)});
        let Some(value) = self.leased_eval("unexplained", token, request, &[]).await? else {
            return Ok(None);
        };
        let count: u64 = value.convert().map_err(record::corrupt)?;
        u32::try_from(count)
            .map(Some)
            .map_err(|_| TaskStoreError::CorruptRecord)
    }
}
