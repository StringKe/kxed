//! Fly 后台通知运维资源：`NotifyAdmin`、`NotifyChannelsResource` 与 `NotifyDeadLettersResource`。
//! 数据面直接复用 `NotifyStore` 现有方法；`kxed` facade 的 `FlyNotifyAdminPlugin` 自动将其注入 `AppState`。

mod channels;
mod dead_letters;
mod dead_letters_view;
#[cfg(test)]
mod tests;

pub use channels::NotifyChannelsResource;
pub use dead_letters::NotifyDeadLettersResource;

use crate::notify::{ChannelStatus, DeadLetter, NotifyError, NotifyStore};
use kxed_livecell::fly::i18n::builtin;
use kxed_livecell::fly::sdui::{Closure, PageLanguage};
use kxed_livecell::fly::{ResourceError, ResourceErrorKind};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// 默认通知运维动作 ID。
pub const DEFAULT_NOTIFY_OPS_ACTION: &str = "Ops::Action::\"ManageNotify\"";

/// 通知通道积压与死信统计视图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotifyChannelView {
    pub channel: String,
    pub pending: u64,
    pub oldest_pending_secs: Option<u64>,
    pub dead_letters: u64,
}

impl From<ChannelStatus> for NotifyChannelView {
    fn from(status: ChannelStatus) -> Self {
        Self {
            channel: status.channel,
            pending: status.pending,
            oldest_pending_secs: status.oldest_pending.map(|d| d.as_secs()),
            dead_letters: status.dead_letters,
        }
    }
}

/// 通知死信记录视图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotifyDeadLetterView {
    pub id: u64,
    pub outbox_id: u64,
    pub notification_id: String,
    pub channel: String,
    pub recipient_kind: String,
    pub recipient_id: String,
    pub name: String,
    pub body: String,
    pub reason: String,
    pub attempts: u32,
    pub failed_at: SystemTime,
}

impl From<DeadLetter> for NotifyDeadLetterView {
    fn from(letter: DeadLetter) -> Self {
        Self {
            id: letter.id,
            outbox_id: letter.outbox_id,
            notification_id: letter.notification_id,
            channel: letter.channel,
            recipient_kind: letter.recipient.kind().to_owned(),
            recipient_id: letter.recipient.id().to_owned(),
            name: letter.name,
            body: letter.body,
            reason: letter.reason,
            attempts: letter.attempts,
            failed_at: letter.failed_at,
        }
    }
}

/// 一页通知死信与游标。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotifyDeadLetterPageView {
    pub rows: Vec<NotifyDeadLetterView>,
    pub next: Option<u64>,
}

/// 通知运维数据面，默认由 [`StoreNotifyAdmin`] 基于 `NotifyStore` 实现。
pub trait NotifyAdmin: Send + Sync + 'static {
    fn channels(
        &self,
    ) -> kxed_livecell::ComponentFuture<'_, Result<Vec<NotifyChannelView>, ResourceError>>;

    fn dead_letters<'a>(
        &'a self,
        channel: Option<&'a str>,
        after: Option<u64>,
        limit: u64,
    ) -> kxed_livecell::ComponentFuture<'a, Result<NotifyDeadLetterPageView, ResourceError>>;

    fn replay_channel<'a>(
        &'a self,
        channel: &'a str,
        max_rows: u64,
    ) -> kxed_livecell::ComponentFuture<'a, Result<u64, ResourceError>>;

    fn replay_by_id<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> kxed_livecell::ComponentFuture<'a, Result<u64, ResourceError>>;

    fn purge_by_id<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> kxed_livecell::ComponentFuture<'a, Result<u64, ResourceError>>;
}

/// 基于 [`NotifyStore`] 的默认 [`NotifyAdmin`] 实现。
#[derive(Clone)]
pub struct StoreNotifyAdmin {
    store: Arc<NotifyStore>,
}

impl StoreNotifyAdmin {
    pub fn new(store: Arc<NotifyStore>) -> Self {
        Self { store }
    }
}

impl NotifyAdmin for StoreNotifyAdmin {
    fn channels(
        &self,
    ) -> kxed_livecell::ComponentFuture<'_, Result<Vec<NotifyChannelView>, ResourceError>> {
        Box::pin(async move {
            let status = self.store.status().await.map_err(map_notify_error)?;
            Ok(status.into_iter().map(NotifyChannelView::from).collect())
        })
    }

    fn dead_letters<'a>(
        &'a self,
        channel: Option<&'a str>,
        after: Option<u64>,
        limit: u64,
    ) -> kxed_livecell::ComponentFuture<'a, Result<NotifyDeadLetterPageView, ResourceError>> {
        Box::pin(async move {
            let page_limit = limit.clamp(1, 256);
            let mut rows = self
                .store
                .dead_letters(channel, after, page_limit.saturating_add(1))
                .await
                .map_err(map_notify_error)?;
            let has_more = rows.len() > page_limit as usize;
            rows.truncate(page_limit as usize);
            let next = if has_more {
                rows.last().map(|row| row.id)
            } else {
                None
            };
            Ok(NotifyDeadLetterPageView {
                rows: rows.into_iter().map(NotifyDeadLetterView::from).collect(),
                next,
            })
        })
    }

    fn replay_channel<'a>(
        &'a self,
        channel: &'a str,
        max_rows: u64,
    ) -> kxed_livecell::ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move {
            let replay = self
                .store
                .replay_dead_letters(Some(channel), None, max_rows)
                .await;
            if let Some(error) = replay.interrupted {
                return Err(map_notify_error(error));
            }
            Ok(replay.replayed)
        })
    }

    fn replay_by_id<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> kxed_livecell::ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move {
            let replay = self.store.replay_dead_letters_by_id(ids).await;
            if let Some(error) = replay.interrupted {
                return Err(map_notify_error(error));
            }
            Ok(replay.replayed)
        })
    }

    fn purge_by_id<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> kxed_livecell::ComponentFuture<'a, Result<u64, ResourceError>> {
        Box::pin(async move {
            self.store
                .purge_dead_letters(ids)
                .await
                .map_err(map_notify_error)
        })
    }
}

pub(super) fn map_notify_error(error: NotifyError) -> ResourceError {
    match error {
        NotifyError::InvalidRequest(_) => ResourceError::operation(ResourceErrorKind::Invalid),
        _ => ResourceError::operation(ResourceErrorKind::Failed),
    }
}

pub(super) fn text(page: &impl PageLanguage, key: &str) -> String {
    builtin().text(page, key)
}

pub(super) fn msg(key: &'static str) -> Closure<String> {
    Closure::new(move |ctx| builtin().text(ctx, key))
}

pub(super) fn system_time_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}
