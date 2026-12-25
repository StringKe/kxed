use crate::session::SessionError;
use kxed_core::AppErr;
use kxed_core::http::Extensions;
use kxed_core::http::extract::FromRequestParts;
use kxed_core::http::request::Parts;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use tower_sessions_core::session::Id;
use tower_sessions_core::{Expiry, SessionStore};

/// HTTP 请求的会话句柄与原生提取器，提供键值存取、一次性闪存（参见 [`Session::flash`]）与会话 ID 轮换。
/// 所有可能失败的操作均返回 [`SessionError`]，支持用 `?` 直接转为 [`AppErr`]。
#[derive(Clone, Debug)]
pub struct Session(tower_sessions_core::Session);

impl Session {
    /// 基于给定的可选会话 `Id`、存储实现与过期策略构造独立会话句柄。
    pub fn new(id: Option<Id>, store: Arc<impl SessionStore>, expiry: Option<Expiry>) -> Self {
        Self(tower_sessions_core::Session::new(id, store, expiry))
    }

    /// 借用底层的 `tower_sessions_core::Session`。
    pub fn inner(&self) -> &tower_sessions_core::Session {
        &self.0
    }

    /// 读取并反序列化 `key` 对应的会话字段；键不存在时返回 `Ok(None)`。
    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, SessionError> {
        Ok(self.0.get(key).await?)
    }

    /// 读取 `key` 对应的原始 JSON [`Value`]。
    pub async fn get_value(&self, key: &str) -> Result<Option<Value>, SessionError> {
        Ok(self.0.get_value(key).await?)
    }

    /// 将可序列化的值写入会话字段 `key`。
    pub async fn insert(&self, key: &str, value: impl Serialize) -> Result<(), SessionError> {
        Ok(self.0.insert(key, value).await?)
    }

    /// 写入原始 JSON [`Value`] 并返回被替换的值。
    pub async fn insert_value(
        &self,
        key: &str,
        value: Value,
    ) -> Result<Option<Value>, SessionError> {
        Ok(self.0.insert_value(key, value).await?)
    }

    /// 移除并反序列化 `key` 对应的会话字段。
    pub async fn remove<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, SessionError> {
        Ok(self.0.remove(key).await?)
    }

    /// 移除 `key` 并返回原始 JSON [`Value`]。
    pub async fn remove_value(&self, key: &str) -> Result<Option<Value>, SessionError> {
        Ok(self.0.remove_value(key).await?)
    }

    /// 清空当前会话内的全部键值数据，保留会话 ID。
    pub async fn clear(&self) {
        self.0.clear().await;
    }

    /// 判断当前会话是否不含任何键值数据。
    pub async fn is_empty(&self) -> bool {
        self.0.is_empty().await
    }

    /// 返回当前已分配的会话 `Id`；尚未持久化且未携带有效 Cookie 的新会话返回 `None`。
    pub fn id(&self) -> Option<Id> {
        self.0.id()
    }

    /// 返回当前会话配置的过期策略。
    pub fn expiry(&self) -> Option<Expiry> {
        self.0.expiry()
    }

    /// 覆盖当前会话的过期策略；跨请求保持固定到期时间请使用 [`crate::session::persist_until`]。
    pub fn set_expiry(&self, expiry: Option<Expiry>) {
        self.0.set_expiry(expiry);
    }

    /// 计算当前会话的到期时间点。
    pub fn expiry_date(&self) -> OffsetDateTime {
        self.0.expiry_date()
    }

    /// 计算当前会话剩余的存活时长。
    pub fn expiry_age(&self) -> Duration {
        self.0.expiry_age()
    }

    /// 判断当前会话在本请求期间是否被修改过。
    pub fn is_modified(&self) -> bool {
        self.0.is_modified()
    }

    /// 立即将当前会话状态写回存储后端。
    pub async fn save(&self) -> Result<(), SessionError> {
        Ok(self.0.save().await?)
    }

    /// 强制从存储后端重新加载当前会话记录。
    pub async fn load(&self) -> Result<(), SessionError> {
        Ok(self.0.load().await?)
    }

    /// 从存储后端删除当前会话记录。
    pub async fn delete(&self) -> Result<(), SessionError> {
        Ok(self.0.delete().await?)
    }

    /// 清空内存状态并从存储后端删除当前会话记录（常用于退出登录）。
    pub async fn flush(&self) -> Result<(), SessionError> {
        Ok(self.0.flush().await?)
    }

    /// 轮换生成新会话 ID 并在存储后端删除原 ID（防止会话固定攻击）。
    pub async fn cycle_id(&self) -> Result<(), SessionError> {
        Ok(self.0.cycle_id().await?)
    }

    /// 从请求扩展中取出 [`crate::session::SessionPlugin`] 注入的会话；未安装插件时返回带修复提示的错误。
    #[track_caller]
    pub fn from_extensions(extensions: &Extensions) -> Result<Self, AppErr> {
        extensions.get::<tower_sessions_core::Session>().cloned().map(Self).ok_or_else(|| {
            AppErr::wiring("Session needs SessionPlugin; register it with App::new().plugin(SessionPlugin::new())").with_code("state_not_registered")
        })
    }
}

impl From<tower_sessions_core::Session> for Session {
    fn from(session: tower_sessions_core::Session) -> Self {
        Self(session)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Session {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        Self::from_extensions(&parts.extensions)
    }
}
