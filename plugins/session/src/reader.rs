use serde_json::Value;
use std::sync::Arc;
use time::OffsetDateTime;
use tower_sessions::{session::Id, SessionStore};

/// 长连接不能依赖握手时的缓存身份，必须从当前存储确认会话仍然有效。
#[derive(Clone)]
pub struct SessionStoreHandle(Arc<dyn SessionStore>);

impl SessionStoreHandle {
    pub(crate) fn new(store: impl SessionStore) -> Self {
        Self(Arc::new(store))
    }

    pub async fn read(&self, session: &str, key: &str) -> Result<Option<Value>, String> {
        let Ok(id) = session.parse::<Id>() else {
            return Ok(None);
        };
        let record = self.0.load(&id).await.map_err(|error| error.to_string())?;
        Ok(record
            .filter(|record| record.expiry_date > OffsetDateTime::now_utc())
            .and_then(|record| record.data.get(key).cloned()))
    }
}
