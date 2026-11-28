//! notify plugin 的在线推送接线。plugin 只认识 kxed-core 的 `UserPush` SPI，按 uid 找连接并跨进程路由由 facade 在这里用连接 runtime 实现并反向注入。

use super::RuntimeViewState;
use crate::context::operational;
use crate::events::push_with_runtime;
use crate::runtime::Runtime;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
use kxed_core::{Reject, Uid};
use std::sync::Arc;

#[cfg(test)]
mod tests;

/// 客户端收到的通知帧，信封 `kind` 固定为 `kxed.notification`，通知类型在 `name` 里：
/// 事件 codec 按名字静态登记，plugin 的通知类型进不了这张表。
#[crate::event(name = "kxed.notification")]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NotificationPushed {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) body: serde_json::Value,
}

struct RuntimeUserPush;

impl UserPush for RuntimeUserPush {
    fn push(&self, state: &AppState, uid: Uid, notice: UserNotice) -> UserPushFuture {
        #[cfg(feature = "livecell-fly")]
        let refreshed = super::fly_notifications::refresh(state, &uid, &notice.id);
        let event = NotificationPushed {
            id: notice.id,
            name: notice.name,
            body: notice.body,
        };
        let delivered = push_with_runtime(delivering_runtime(state), uid, &event);
        #[cfg(feature = "livecell-fly")]
        {
            Box::pin(async move {
                refreshed.await;
                delivered.await
            })
        }
        #[cfg(not(feature = "livecell-fly"))]
        {
            Box::pin(delivered)
        }
    }

    fn refresh_inbox(&self, state: &AppState, uid: Uid, id: &str) -> InboxRefreshFuture {
        #[cfg(feature = "livecell-fly")]
        {
            let refreshed = super::fly_notifications::refresh(state, &uid, id);
            Box::pin(async move {
                refreshed.await;
            })
        }
        #[cfg(not(feature = "livecell-fly"))]
        {
            let _ = (state, uid, id);
            Box::pin(std::future::ready(()))
        }
    }
}

/// 与 `AppCtxPush::push` 同一判定：命令进程没有连接也不在集群里，按投递面已关闭拒绝；
/// runtime 视图在 plugin 启动后才有，所以每次调用现取。
fn delivering_runtime(state: &AppState) -> Result<Arc<Runtime>, Reject> {
    let view = state.get::<RuntimeViewState>().ok_or(Reject::Closed)?;
    if view.command_process {
        return Err(Reject::Closed);
    }
    operational(&view)
}

/// 注入位的构造入口：在 plugin 注册之前放进 framework state，`NotifyPlugin::start` 读不到它就启动失败。
pub(crate) fn installed_user_push() -> InstalledUserPush {
    InstalledUserPush::new(Arc::new(RuntimeUserPush))
}
