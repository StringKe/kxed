//! 通知的三张表：站内信、待投递的 outbox 与死信。全部在 `SeaOrmPlugin` 的库里，多进程共享。

mod backlog;
pub(crate) mod dead_letter;
mod dead_prune;
pub(crate) mod notifications;
pub(crate) mod outbox;
mod recipients;
#[cfg(not(test))]
mod schema;
#[cfg(test)]
pub(crate) mod schema;
pub(crate) mod sql;

pub use backlog::MAX_COUNTED_PENDING_ROWS;
pub use dead_letter::{DeadLetter, DeadLetterReplay, MAX_REPLAY_ROWS};
pub use dead_prune::MAX_PURGE_IDS;
pub use recipients::RecipientUpdate;

use crate::notify::channel::ChannelRegistry;
use crate::notify::inbox::Notifications;
use crate::notify::send::Notify;
use crate::notify::{Notification, NotifyError, Recipient};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use kxed_core::plugin::AppState;
use kxed_core::push_spi::InstalledUserPush;
use kxed_core::{GuardName, Uid};
use sql::{failed, int, statement, text};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::Notify as Wake;

pub const NOTIFICATIONS_TABLE: &str = "kxed_notifications";
pub const OUTBOX_TABLE: &str = "kxed_notify_outbox";
pub const DEAD_LETTER_TABLE: &str = "kxed_notify_dead_letter";

/// 一个通道的投递积压。`oldest_pending` 是最早一条待投递行的等待时长，含退避中的行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelStatus {
    pub channel: String,
    pub pending: u64,
    pub oldest_pending: Option<Duration>,
    pub dead_letters: u64,
}

/// 通知的存储句柄。handler 里通常经 `ctx.notify(..)` 与 `ctx.notifications(..)` 使用；拿不到 `AppCtx` 的地方从 state 取它，写法相同。
pub struct NotifyStore {
    db: Arc<DatabaseConnection>,
    wake: Wake,
    channels: Arc<ChannelRegistry>,
    inbox: Option<(InstalledUserPush, AppState)>,
}

impl NotifyStore {
    /// 不带应用通道的句柄；`NotifyPlugin` 发布的句柄认识 `with_channel` 登记的通道。
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self {
            db,
            wake: Wake::new(),
            channels: Arc::default(),
            inbox: None,
        }
    }

    pub(crate) fn with_channels(mut self, channels: Arc<ChannelRegistry>) -> Self {
        self.channels = channels;
        self
    }

    pub(crate) fn with_inbox_refresh(mut self, push: InstalledUserPush, state: AppState) -> Self {
        self.inbox = Some((push, state));
        self
    }

    /// 只写了站内信、没有在线推送的通知提交后，让收件人打开着的页面重取未读数；带 guard 的用户收件人才有页面。
    pub(crate) async fn refresh_inbox(&self, to: &Recipient, id: &str) {
        let Some((push, state)) = &self.inbox else {
            return;
        };
        if to.is_user() && !to.is_bare_user() {
            push.refresh_inbox(state, Uid::from(to.id().to_owned()), id)
                .await;
        }
    }

    pub(crate) fn channels(&self) -> &ChannelRegistry {
        &self.channels
    }

    pub fn database(&self) -> &Arc<DatabaseConnection> {
        &self.db
    }

    /// 与 [`AppCtxNotify::notify`](crate::notify::AppCtxNotify::notify) 相同。
    pub fn notify<N: Notification>(
        self: &Arc<Self>,
        to: &Recipient,
        notification: N,
    ) -> Notify<'static> {
        Notify::new(Ok(self.clone()), to, &notification)
    }

    /// 与 [`AppCtxNotify::notifications`](crate::notify::AppCtxNotify::notifications) 相同。
    pub fn notifications(self: &Arc<Self>, of: &Recipient) -> Notifications {
        Notifications::new(Ok(self.clone()), of)
    }

    /// 各通道的积压与死信数，按通道名排序；没有积压的 `push` 与本进程登记的应用通道也列出。
    pub async fn status(&self) -> Result<Vec<ChannelStatus>, NotifyError> {
        let mut channels = backlog::exact(&*self.db, self.channels.names()).await?;
        let dead = format!("SELECT channel, COUNT(*) FROM {DEAD_LETTER_TABLE} GROUP BY channel");
        let backend = self.db.get_database_backend();
        let rows = self.db.query_all_raw(statement(backend, &dead, Vec::new()));
        for row in rows.await.map_err(failed("notify status"))? {
            let channel = text(&row, 0)?;
            let count = u64::try_from(int(&row, 1)?).unwrap_or_default();
            match channels.iter_mut().find(|status| status.channel == channel) {
                Some(status) => status.dead_letters = count,
                None => channels.push(ChannelStatus {
                    channel,
                    pending: 0,
                    oldest_pending: None,
                    dead_letters: count,
                }),
            }
        }
        channels.sort_by(|left, right| left.channel.cmp(&right.channel));
        Ok(channels)
    }

    /// relay 刷新积压 gauge 用它：`dead_letters` 为 0，每个通道至多数到 [`MAX_COUNTED_PENDING_ROWS`] 行。
    pub(crate) async fn backlog(&self) -> Result<Vec<ChannelStatus>, NotifyError> {
        let known = std::iter::once(crate::notify::channel::PUSH).chain(self.channels.names());
        backlog::bounded(&*self.db, MAX_COUNTED_PENDING_ROWS, known).await
    }

    /// 将种类为 `user` 的无 guard 前缀收件人记录规整为 `Recipient::user_of(guard, subject)`，覆盖站内信、outbox 与死信，一次至多 `max_rows` 行，结果见 [`RecipientUpdate`]。已规整的记录种类为 `identity`，重跑只处理剩余的 `user` 记录。
    pub async fn update_legacy_recipients(
        &self,
        guard: &GuardName,
        max_rows: u64,
    ) -> RecipientUpdate {
        recipients::update(&self.db, guard, max_rows).await
    }

    /// 按 id 删除死信，不存在的 id 不报错，返回删除的条数；一次至多 [`MAX_PURGE_IDS`] 个，多出的不处理。
    pub async fn purge_dead_letters(&self, ids: &[u64]) -> Result<u64, NotifyError> {
        dead_prune::purge(&*self.db, ids).await
    }

    /// 删除移入死信的时刻早于 `before` 的行，一次至多 [`MAX_PURGE_IDS`] 条，返回删除的条数。
    /// relay 按 `notify.dead_letter_retention` 定期调用它，应用不必自己清理。
    pub async fn prune_dead_letters(
        &self,
        before: SystemTime,
        limit: usize,
    ) -> Result<u64, NotifyError> {
        dead_prune::prune(&*self.db, before, limit).await
    }

    /// 按 id 升序列出死信，`channel` 为空时不分通道；`after` 是上一页最后一条的 id。
    pub async fn dead_letters(
        &self,
        channel: Option<&str>,
        after: Option<u64>,
        limit: u64,
    ) -> Result<Vec<DeadLetter>, NotifyError> {
        dead_letter::list(&*self.db, channel, after, limit).await
    }

    /// 把死信放回 outbox，尝试次数从零开始；`channel` 为空时不分通道，一次至多 `max_rows` 条，结果见 [`DeadLetterReplay`]。
    pub async fn replay_dead_letters(
        &self,
        channel: Option<&str>,
        after: Option<u64>,
        max_rows: u64,
    ) -> DeadLetterReplay {
        let replay = dead_letter::replay(&self.db, channel, after, max_rows).await;
        self.wake_after(replay)
    }

    /// 按 id 把死信放回 outbox，不存在的 id 跳过；结果的 `next` 总是空。
    pub async fn replay_dead_letters_by_id(&self, ids: &[u64]) -> DeadLetterReplay {
        let replay = dead_letter::replay_ids(&self.db, ids).await;
        self.wake_after(replay)
    }

    fn wake_after(&self, replay: DeadLetterReplay) -> DeadLetterReplay {
        if replay.replayed > 0 {
            self.wake();
        }
        replay
    }

    /// 三张表都在且列齐全才返回 `Ok`；缺表说明应用的 Migrator 没有并入 [`NotifyStore::migrations`]。
    pub(crate) async fn check_tables(&self) -> Result<(), NotifyError> {
        for probe in schema::probes() {
            self.db
                .execute_unprepared(&probe)
                .await
                .map_err(failed("notify table check"))?;
        }
        Ok(())
    }

    /// 本进程刚提交了待投递的行：叫醒空闲的 relay，不等下一次轮询。
    pub(crate) fn wake(&self) {
        self.wake.notify_one();
    }

    pub(crate) async fn woken(&self) {
        self.wake.notified().await;
    }
}
