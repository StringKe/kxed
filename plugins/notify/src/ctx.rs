use crate::inbox::Notifications;
use crate::send::Notify;
use crate::store::NotifyStore;
use crate::{Notification, NotifyError, Recipient};
use kxed_core::AppCtx;

/// 从任何带 `AppCtx` 的上下文（handler、Task、durable 订阅、命令）发通知与读站内信。
/// 没有注册 `NotifyPlugin` 时各操作返回 `NotifyError::NotRegistered`（500、code `state_not_registered`）。
pub trait AppCtxNotify {
    /// `ctx.notify(&to, n).await?` 自行提交；`.within(&txn)` 随业务事务提交或回滚。
    /// 通知走哪些通道由 `n.via(&to)` 决定。
    fn notify<N: Notification>(&self, to: &Recipient, notification: N) -> Notify<'static>;

    /// `to` 的站内信：分页、未读数、标记已读与删除。
    fn notifications(&self, of: &Recipient) -> Notifications;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxNotify for C {
    fn notify<N: Notification>(&self, to: &Recipient, notification: N) -> Notify<'static> {
        Notify::new(store(self.as_ref()), to, &notification)
    }

    fn notifications(&self, of: &Recipient) -> Notifications {
        Notifications::new(store(self.as_ref()), of)
    }
}

fn store(ctx: &AppCtx) -> Result<std::sync::Arc<NotifyStore>, NotifyError> {
    ctx.state::<NotifyStore>().ok_or(NotifyError::NotRegistered)
}
