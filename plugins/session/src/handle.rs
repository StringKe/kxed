use crate::SessionError;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use kxed_core::AppErr;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use tower_sessions::session::Id;
use tower_sessions::{Expiry, SessionStore};

/// handler 里的会话：方法直接返回 [`SessionError`]，`?` 即转成 `AppErr`。
/// 包住 `tower_sessions::Session`，因为孤儿规则不允许给上游错误实现 `From<_> for AppErr`。
#[derive(Clone, Debug)]
pub struct Session(tower_sessions::Session);

impl Session {
    pub fn new(id: Option<Id>, store: Arc<impl SessionStore>, expiry: Option<Expiry>) -> Self {
        Self(tower_sessions::Session::new(id, store, expiry))
    }

    pub fn inner(&self) -> &tower_sessions::Session {
        &self.0
    }

    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, SessionError> {
        Ok(self.0.get(key).await?)
    }

    pub async fn get_value(&self, key: &str) -> Result<Option<Value>, SessionError> {
        Ok(self.0.get_value(key).await?)
    }

    pub async fn insert(&self, key: &str, value: impl Serialize) -> Result<(), SessionError> {
        Ok(self.0.insert(key, value).await?)
    }

    pub async fn insert_value(
        &self,
        key: &str,
        value: Value,
    ) -> Result<Option<Value>, SessionError> {
        Ok(self.0.insert_value(key, value).await?)
    }

    pub async fn remove<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, SessionError> {
        Ok(self.0.remove(key).await?)
    }

    pub async fn remove_value(&self, key: &str) -> Result<Option<Value>, SessionError> {
        Ok(self.0.remove_value(key).await?)
    }

    pub async fn clear(&self) {
        self.0.clear().await;
    }

    pub async fn is_empty(&self) -> bool {
        self.0.is_empty().await
    }

    pub fn id(&self) -> Option<Id> {
        self.0.id()
    }

    pub fn expiry(&self) -> Option<Expiry> {
        self.0.expiry()
    }

    pub fn set_expiry(&self, expiry: Option<Expiry>) {
        self.0.set_expiry(expiry);
    }

    pub fn expiry_date(&self) -> OffsetDateTime {
        self.0.expiry_date()
    }

    pub fn expiry_age(&self) -> Duration {
        self.0.expiry_age()
    }

    pub fn is_modified(&self) -> bool {
        self.0.is_modified()
    }

    pub async fn save(&self) -> Result<(), SessionError> {
        Ok(self.0.save().await?)
    }

    pub async fn load(&self) -> Result<(), SessionError> {
        Ok(self.0.load().await?)
    }

    pub async fn delete(&self) -> Result<(), SessionError> {
        Ok(self.0.delete().await?)
    }

    pub async fn flush(&self) -> Result<(), SessionError> {
        Ok(self.0.flush().await?)
    }

    pub async fn cycle_id(&self) -> Result<(), SessionError> {
        Ok(self.0.cycle_id().await?)
    }

    /// 读 session 层放进 request extensions 的会话；所有取会话的入口都经过这里，缺插件时报同一条改法。
    #[track_caller]
    pub fn from_extensions(extensions: &axum::http::Extensions) -> Result<Self, AppErr> {
        extensions.get::<tower_sessions::Session>().cloned().map(Self).ok_or_else(|| {
            AppErr::internal("Session needs SessionPlugin; register it with App::new().plugin(SessionPlugin::new())").with_code("state_not_registered")
        })
    }
}

impl From<tower_sessions::Session> for Session {
    fn from(session: tower_sessions::Session) -> Self {
        Self(session)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Session {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        Self::from_extensions(&parts.extensions)
    }
}
