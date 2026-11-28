//! 请求层共用的允许来源。security 读 `security.cors.allow_origins` 后放进 `AppState`，取不到时只允许同源；`/_rpc` 与请求层的 CSRF 判定读同一份。

use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AllowedOrigins(Arc<[String]>);

impl AllowedOrigins {
    pub fn new(origins: impl IntoIterator<Item = String>) -> Self {
        Self(origins.into_iter().collect())
    }

    pub fn as_slice(&self) -> &[String] {
        &self.0
    }
}
