use crate::session::{SessionKey, SessionRecords};
use serde_json::Value;
use time::OffsetDateTime;
use tower_sessions_core::session::Id;

/// 直接访问底层会话存储的运维与长连接复核句柄，由 [`crate::session::SessionPlugin`] 发布到 `AppState`。
/// 长连接可在不持有原始 Cookie 的情况下按 [`SessionKey`] 核验会话是否仍然有效。
#[derive(Clone)]
pub struct SessionReader(SessionRecords);

impl SessionReader {
    pub(crate) fn new(store: SessionRecords) -> Self {
        Self(store)
    }

    /// 按摘要键 [`SessionKey`] 读取未过期会话记录中的指定字段。
    ///
    /// 当 [`Self::supports_server_lookup`] 为 `false`（如客户端加密 Cookie 后端）时无服务端记录可读，恒返回 `Ok(None)`。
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

    /// 统计当前未过期的会话记录数；后端不支持统计时返回 `None`。
    pub async fn count(&self) -> Result<Option<u64>, String> {
        self.0.count().await.map_err(|error| error.to_string())
    }

    /// 返回当前生效存储后端的类型短名（如 `MemorySessionStore`、`RedisSessionStore`、`SqlSessionStore`、`CookieSessionStore`）。
    pub fn backend(&self) -> &'static str {
        self.0.backend_kind()
    }

    /// 返回当前后端是否支持服务端按 [`SessionKey`] 回读与单点吊销。
    /// 客户端加密 Cookie 后端无服务端存储，返回 `false`（此时 `read` 恒返 `Ok(None)`、`delete` 为空操作返 `Ok(())` 且无法单点吊销已签发 Cookie）。
    pub fn supports_server_lookup(&self) -> bool {
        self.0.supports_server_lookup()
    }

    /// 按会话 `Id` 删除存储中的记录，供 [`crate::session::cycle_id_keep_old`] 调用方清理轮换前记录。
    /// 当 [`Self::supports_server_lookup`] 为 `false`（如 Cookie 后端）时为空操作返 `Ok(())`，不会撤销客户端已持有的加密 Cookie。
    pub async fn delete(&self, session: Id) -> Result<(), String> {
        self.0
            .remove(&session)
            .await
            .map_err(|error| error.to_string())
    }
}
