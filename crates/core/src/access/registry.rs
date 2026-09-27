use super::Grants;
use crate::{GuardName, Identity};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

pub type AccessFuture<'a> = Pin<Box<dyn Future<Output = Result<Grants, AccessError>> + Send + 'a>>;

/// 应用为一个 guard 提供角色与权限。每次授权检查都会调用，需要缓存时由实现自己缓存。
pub trait GuardAccess: Send + Sync + 'static {
    fn grants<'a>(&'a self, identity: &'a Identity) -> AccessFuture<'a>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessError {
    Unavailable,
}

/// 各 guard 的 `GuardAccess` 与单次调用期限，由认证 plugin 发布到 `AppState`。
#[derive(Default)]
pub struct GuardAccessRegistry {
    sources: BTreeMap<GuardName, RegisteredAccess>,
}

struct RegisteredAccess {
    source: Arc<dyn GuardAccess>,
    timeout: Duration,
}

impl GuardAccessRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 同一 guard 只能注册一次，返回 false 表示已存在。
    pub fn register(
        &mut self,
        guard: GuardName,
        source: Arc<dyn GuardAccess>,
        timeout: Duration,
    ) -> bool {
        match self.sources.entry(guard) {
            std::collections::btree_map::Entry::Occupied(_) => false,
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(RegisteredAccess { source, timeout });
                true
            }
        }
    }

    pub fn contains(&self, guard: &str) -> bool {
        self.sources.contains_key(guard)
    }

    /// 身份所属 guard 没有注册来源时没有任何角色与权限。
    /// 超过注册期限按 `Unavailable` 处理，所有授权入口因此共用同一个上限。
    pub async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let Some(access) = self.sources.get(identity.guard().as_str()) else {
            return Ok(Grants::default());
        };
        tokio::time::timeout(access.timeout, access.source.grants(identity))
            .await
            .unwrap_or(Err(AccessError::Unavailable))
    }
}

impl std::fmt::Display for AccessError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("authorization grants are unavailable")
    }
}

impl std::error::Error for AccessError {}
