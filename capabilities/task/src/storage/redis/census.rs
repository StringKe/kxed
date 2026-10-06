use super::record::{corrupt, key_text};
use super::{scripts, RedisTaskStore};
use crate::storage::{IdentityCount, TaskStoreError};
use serde::Deserialize;

#[derive(Deserialize)]
struct Declared {
    #[serde(with = "key_text")]
    kind: u64,
    identity: String,
    version: u32,
}

impl RedisTaskStore {
    /// 每个记录过的声明各数一次 ready 集合，不扫描键空间。
    pub(super) async fn census(&self) -> Result<Vec<IdentityCount>, TaskStoreError> {
        let rows: Vec<(String, u64)> = self
            .eval(&scripts::TASKS, "census", serde_json::json!({}), &[])
            .await?
            .convert()
            .map_err(corrupt)?;
        rows.into_iter()
            .map(|(declared, pending)| {
                let declared: Declared = serde_json::from_str(&declared).map_err(corrupt)?;
                Ok(IdentityCount {
                    key: declared.kind,
                    identity: declared.identity,
                    version: declared.version,
                    pending,
                })
            })
            .collect()
    }
}
