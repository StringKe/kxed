//! URL 查询参数提取器 `Query<T>`。

use super::FromRequestParts;
use crate::handler::AppErr;
use http::request::Parts;
use http::{StatusCode, Uri};
use serde::de::DeserializeOwned;
use std::ops::{Deref, DerefMut};

/// URL 查询参数；解析失败返回 400 `invalid_query`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Query<T>(pub T);

impl<T> Deref for Query<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Query<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<T> From<T> for Query<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

impl<T: DeserializeOwned> Query<T> {
    /// 直接从 [`Uri`] 查询串反序列化参数；失败返回 400 `invalid_query`。
    pub fn try_from_uri(uri: &Uri) -> Result<Self, AppErr> {
        let query = uri.query().unwrap_or_default();
        let value = serde_urlencoded::from_str(query).map_err(|err| {
            AppErr::new(StatusCode::BAD_REQUEST, err.to_string()).with_code("invalid_query")
        })?;
        Ok(Self(value))
    }
}

impl<T, S> FromRequestParts<S> for Query<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Self::try_from_uri(&parts.uri)
    }
}
