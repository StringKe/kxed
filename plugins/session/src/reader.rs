use crate::{SessionKey, SessionRecords};
use serde_json::Value;
use time::OffsetDateTime;
use tower_sessions::session::Id;

/// 长连接不能依赖握手时的缓存身份，必须从当前存储确认会话仍然有效。
#[derive(Clone)]
pub struct SessionStoreHandle(SessionRecords);

impl SessionStoreHandle {
    pub(crate) fn new(store: SessionRecords) -> Self {
        Self(store)
    }

    /// 按存储键读 record 里的一项：长连接只持有认证记录里的 [`SessionKey`]，没有 cookie 原值。
    pub async fn read(&self, session: SessionKey, key: &str) -> Result<Option<Value>, String> {
        let record = self
            .0
            .load_key(session)
            .await
            .map_err(|error| error.to_string())?;
        Ok(record
            .filter(|record| record.expiry_date > OffsetDateTime::now_utc())
            .and_then(|record| record.data.get(key).cloned()))
    }

    /// 未过期的 session 数；`None` 表示后端不支持计数。代价见所用后端的 `SessionBackend::count`。
    pub async fn count(&self) -> Result<Option<u64>, String> {
        self.0.count().await.map_err(|error| error.to_string())
    }

    /// 后端实现类型的短名，例如 `RedisStore`、`SqlSessionStore`。
    pub fn backend(&self) -> &'static str {
        self.0.backend_kind()
    }

    /// 删除 `cycle_id_keep_old` 保留下来的旧 id；backend 错误已计入 metrics 与限频日志。
    pub async fn delete(&self, session: Id) -> Result<(), String> {
        self.0
            .remove(&session)
            .await
            .map_err(|error| error.to_string())
    }
}
