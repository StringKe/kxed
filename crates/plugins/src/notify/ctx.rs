use crate::notify::inbox::Notifications;
use crate::notify::send::Notify;
use crate::notify::send_many::NotifyMany;
use crate::notify::store::NotifyStore;
use crate::notify::{Notification, NotifyError, Recipient};
use kxed_core::AppCtx;

/// 从任何带 `AppCtx` 的上下文（handler、Task、durable 订阅、命令）发通知与读站内信。
/// 收件人收 `&Recipient`，登录用户也可以直接传它的 `Uid`（`identity.uid()`、`Uid::of(&guard, subject)`），与 Livecell 会话通知同一个值。
/// 没有注册 `NotifyPlugin` 时各操作返回 `NotifyError::NotRegistered`（500、code `state_not_registered`）。
pub trait AppCtxNotify {
    /// `ctx.notify(to, n).await?` 自行提交；`.within(&txn)` 随业务事务提交或回滚。
    /// 通知走哪些通道由 `n.via(&to)` 决定。
    fn notify<N: Notification>(&self, to: impl Into<Recipient>, notification: N)
    -> Notify<'static>;

    /// 向多个收件人批量原子发送同一通知；未实现原子批量的自定义存储后端会在写前拒绝（需逐条发送时可调用 `.send_individually()`）。
    fn notify_many<R, I, N>(&self, recipients: I, notification: N) -> NotifyMany<'static>
    where
        R: Into<Recipient>,
        I: IntoIterator<Item = R>,
        N: Notification;

    /// `of` 的站内信：分页、未读数、标记已读与删除。
    fn notifications(&self, of: impl Into<Recipient>) -> Notifications;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxNotify for C {
    fn notify<N: Notification>(
        &self,
        to: impl Into<Recipient>,
        notification: N,
    ) -> Notify<'static> {
        Notify::new(store(self.as_ref()), &to.into(), &notification)
    }

    fn notify_many<R, I, N>(&self, recipients: I, notification: N) -> NotifyMany<'static>
    where
        R: Into<Recipient>,
        I: IntoIterator<Item = R>,
        N: Notification,
    {
        NotifyMany::new(store(self.as_ref()), recipients, &notification)
    }

    fn notifications(&self, of: impl Into<Recipient>) -> Notifications {
        Notifications::new(store(self.as_ref()), &of.into())
    }
}

fn store(ctx: &AppCtx) -> Result<std::sync::Arc<NotifyStore>, NotifyError> {
    ctx.state::<NotifyStore>().ok_or(NotifyError::NotRegistered)
}
