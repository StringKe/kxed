//! 按 uid 在线推送的 SPI。连接与路由在 host runtime 里，官方 plugin 不依赖 facade 与 Fabric：
//! host 把实现放进 framework state，plugin 只认识 [`InstalledUserPush`]。

use crate::plugin::AppState;
use crate::{PushError, Uid};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

#[cfg(test)]
mod tests;

/// 推给在线用户的一条通知。`id` 在重发时不变，客户端据此去重。
#[derive(Clone, Debug, PartialEq)]
pub struct UserNotice {
    pub id: String,
    /// 通知类型的稳定名字，客户端据此选择展示方式。
    pub name: String,
    pub body: serde_json::Value,
}

/// `Ok(false)` 表示该 uid 此刻没有在线连接；错误的含义与 [`PushError`] 相同。
pub type UserPushFuture = Pin<Box<dyn Future<Output = Result<bool, PushError>> + Send + 'static>>;

/// host runtime 的实现面。`state` 是调用方所在 App 的状态：实现按它现取运行中的连接 runtime，
/// 所以安装时 runtime 不必已经启动。
pub trait UserPush: Send + Sync + 'static {
    fn push(&self, state: &AppState, uid: Uid, notice: UserNotice) -> UserPushFuture;

    /// 站内信已提交、这次没有在线推送时调用，让收件人打开着的页面重取未读数；缺省什么也不做。
    fn refresh_inbox(&self, _state: &AppState, _uid: Uid, _id: &str) -> InboxRefreshFuture {
        Box::pin(std::future::ready(()))
    }
}

/// [`UserPush::refresh_inbox`] 的结果；刷新是尽力而为的提示，没有失败结局。
pub type InboxRefreshFuture = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// framework state 里的注入位。host 在注册 plugin 之前提供它，plugin 在 `start` 里读取。
#[derive(Clone)]
pub struct InstalledUserPush {
    inner: Arc<dyn UserPush>,
}

impl InstalledUserPush {
    pub fn new(push: Arc<dyn UserPush>) -> Self {
        Self { inner: push }
    }

    pub fn push(&self, state: &AppState, uid: Uid, notice: UserNotice) -> UserPushFuture {
        self.inner.push(state, uid, notice)
    }

    pub fn refresh_inbox(&self, state: &AppState, uid: Uid, id: &str) -> InboxRefreshFuture {
        self.inner.refresh_inbox(state, uid, id)
    }
}
