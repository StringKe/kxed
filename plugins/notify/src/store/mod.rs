//! 通知的三张表：站内信、待投递的 outbox 与死信。全部在 `SeaOrmPlugin` 的库里，多进程共享。

pub(crate) mod dead_letter;
pub(crate) mod notifications;
pub(crate) mod outbox;
mod schema;
pub(crate) mod sql;

pub use dead_letter::{DeadLetter, DeadLetterReplay, MAX_REPLAY_ROWS};

use crate::inbox::Notifications;
use crate::send::Notify;
use crate::{Notification, NotifyError, Recipient};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use sql::{failed, int, now_ms, statement, text};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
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

/// 通知的存储句柄。handler 里通常经 `ctx.notify(..)` 与 `ctx.notifications(..)` 使用；
/// 拿不到 `AppCtx` 的地方从 state 取它，写法相同。
pub struct NotifyStore {
    db: Arc<DatabaseConnection>,
    wake: Wake,
}

impl NotifyStore {
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self {
            db,
            wake: Wake::new(),
        }
    }

    pub fn database(&self) -> &Arc<DatabaseConnection> {
        &self.db
    }

    /// 与 [`AppCtxNotify::notify`](crate::AppCtxNotify::notify) 相同。
    pub fn notify<N: Notification>(
        self: &Arc<Self>,
        to: &Recipient,
        notification: N,
    ) -> Notify<'static> {
        Notify::new(Ok(self.clone()), to, &notification)
    }

    /// 与 [`AppCtxNotify::notifications`](crate::AppCtxNotify::notifications) 相同。
    pub fn notifications(self: &Arc<Self>, of: &Recipient) -> Notifications {
        Notifications::new(Ok(self.clone()), of)
    }

    /// 各通道的积压与死信数，按通道名排序；没有积压的 `push` 通道也列出。
    pub async fn status(&self) -> Result<Vec<ChannelStatus>, NotifyError> {
        let backend = self.db.get_database_backend();
        let now = now_ms();
        let mut channels: BTreeMap<String, (u64, Option<Duration>, u64)> = BTreeMap::new();
        channels.insert(crate::channel::PUSH.to_owned(), (0, None, 0));
        let pending = format!(
            "SELECT channel, COUNT(*), MIN(created_at) FROM {OUTBOX_TABLE} GROUP BY channel"
        );
        let rows = self
            .db
            .query_all_raw(statement(backend, &pending, Vec::new()));
        for row in rows.await.map_err(failed("notify status"))? {
            let waited = u64::try_from(now.saturating_sub(int(&row, 2)?)).unwrap_or_default();
            let entry = channels.entry(text(&row, 0)?).or_insert((0, None, 0));
            entry.0 = u64::try_from(int(&row, 1)?).unwrap_or_default();
            entry.1 = Some(Duration::from_millis(waited));
        }
        let dead = format!("SELECT channel, COUNT(*) FROM {DEAD_LETTER_TABLE} GROUP BY channel");
        let rows = self.db.query_all_raw(statement(backend, &dead, Vec::new()));
        for row in rows.await.map_err(failed("notify status"))? {
            let entry = channels.entry(text(&row, 0)?).or_insert((0, None, 0));
            entry.2 = u64::try_from(int(&row, 1)?).unwrap_or_default();
        }
        Ok(channels
            .into_iter()
            .map(
                |(channel, (pending, oldest_pending, dead_letters))| ChannelStatus {
                    channel,
                    pending,
                    oldest_pending,
                    dead_letters,
                },
            )
            .collect())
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

    /// 把死信放回 outbox，尝试次数从零开始；一次至多 `max_rows` 条，结果见 [`DeadLetterReplay`]。
    pub async fn replay_dead_letters(&self, after: Option<u64>, max_rows: u64) -> DeadLetterReplay {
        let replay = dead_letter::replay(&self.db, after, max_rows).await;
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
