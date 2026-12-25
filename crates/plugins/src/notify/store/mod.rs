//! 通知的存储层：站内信、待投递的 outbox 与死信。默认由 [`SqlNotifyStore`] 落库，也支持经 [`NotifyStoreBackend`] 替换自定义存储。

mod backend;
mod backlog;
mod comments;
pub(crate) mod dead_letter;
mod dead_prune;
pub(crate) mod notifications;
pub(crate) mod outbox;
#[cfg(not(test))]
mod schema;
#[cfg(test)]
pub(crate) mod schema;
pub(crate) mod sql;
mod tables;

pub use backend::{NewNotification, NotifyStoreBackend, NotifyStoreFuture, SqlNotifyStore};
pub use backlog::MAX_COUNTED_PENDING_ROWS;
pub use dead_letter::{DeadLetter, DeadLetterReplay, MAX_REPLAY_ROWS};
pub use dead_prune::MAX_PURGE_IDS;
pub use outbox::OutboxDelivery;
pub use tables::{DEAD_LETTER_TABLE, NOTIFICATIONS_TABLE, NotifyTables, OUTBOX_TABLE};

use crate::notify::channel::ChannelRegistry;
use crate::notify::inbox::Notifications;
use crate::notify::send::Notify;
use crate::notify::send_many::NotifyMany;
use crate::notify::{Notification, NotifyError, Recipient};
use crate::outbox::OutboxWakeup;
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_core::Uid;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::InstalledUserPush;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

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
    backend: Arc<dyn NotifyStoreBackend>,
    wakeup: OutboxWakeup,
    channels: Arc<ChannelRegistry>,
    inbox: Option<(InstalledUserPush, AppState)>,
}

impl NotifyStore {
    /// 不带应用通道的默认 SQL 句柄；`NotifyPlugin` 发布的句柄认识 `with_channel` 登记的通道。
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self::from_backend(Arc::new(SqlNotifyStore::new(db)))
    }

    /// 使用自定义 [`NotifyTables`] 构造 SQL 存储句柄。
    pub fn with_tables(
        db: Arc<DatabaseConnection>,
        tables: NotifyTables,
    ) -> Result<Self, NotifyError> {
        Ok(Self::from_backend(Arc::new(SqlNotifyStore::with_tables(
            db, tables,
        )?)))
    }

    /// 使用任意自定义 [`NotifyStoreBackend`] 构造存储句柄。
    pub fn from_backend(backend: Arc<dyn NotifyStoreBackend>) -> Self {
        Self {
            backend,
            wakeup: OutboxWakeup::local(),
            channels: Arc::default(),
            inbox: None,
        }
    }

    pub(crate) fn with_wakeup(mut self, wakeup: OutboxWakeup) -> Self {
        self.wakeup = wakeup;
        self
    }

    pub(crate) fn wakeup(&self) -> &OutboxWakeup {
        &self.wakeup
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

    pub fn backend(&self) -> &Arc<dyn NotifyStoreBackend> {
        &self.backend
    }

    pub fn database(&self) -> Option<&Arc<DatabaseConnection>> {
        self.backend.database()
    }

    /// 与 [`AppCtxNotify::notify`](crate::notify::AppCtxNotify::notify) 相同。
    pub fn notify<N: Notification>(
        self: &Arc<Self>,
        to: &Recipient,
        notification: N,
    ) -> Notify<'static> {
        Notify::new(Ok(self.clone()), to, &notification)
    }

    /// 与 [`AppCtxNotify::notify_many`](crate::notify::AppCtxNotify::notify_many) 相同。
    pub fn notify_many<R, I, N>(
        self: &Arc<Self>,
        recipients: I,
        notification: N,
    ) -> NotifyMany<'static>
    where
        R: Into<Recipient>,
        I: IntoIterator<Item = R>,
        N: Notification,
    {
        NotifyMany::new(Ok(self.clone()), recipients, &notification)
    }

    /// 与 [`AppCtxNotify::notifications`](crate::notify::AppCtxNotify::notifications) 相同。
    pub fn notifications(self: &Arc<Self>, of: &Recipient) -> Notifications {
        Notifications::new(Ok(self.clone()), of)
    }

    /// 各通道的积压与死信数，按通道名排序；没有积压的 `push` 与本进程登记的应用通道也列出。
    pub async fn status(&self) -> Result<Vec<ChannelStatus>, NotifyError> {
        let registered: Vec<String> = self.channels.names().map(str::to_owned).collect();
        self.backend.channel_status(&registered).await
    }

    /// relay 刷新积压 gauge 用它：`dead_letters` 为 0，每个通道至多数到 [`MAX_COUNTED_PENDING_ROWS`] 行。
    pub(crate) async fn backlog(&self) -> Result<Vec<ChannelStatus>, NotifyError> {
        let known: Vec<String> = std::iter::once(crate::notify::channel::PUSH)
            .chain(self.channels.names())
            .map(str::to_owned)
            .collect();
        self.backend
            .channel_backlog(&known, MAX_COUNTED_PENDING_ROWS)
            .await
    }

    /// 按 id 删除死信，不存在的 id 不报错，返回删除的条数；一次至多 [`MAX_PURGE_IDS`] 个，多出的不处理。
    pub async fn purge_dead_letters(&self, ids: &[u64]) -> Result<u64, NotifyError> {
        self.backend.purge_dead_letters(ids).await
    }

    /// 删除移入死信的时刻早于 `before` 的行，一次至多 [`MAX_PURGE_IDS`] 条，返回删除的条数。
    /// relay 按 `notify.dead_letter_retention` 定期调用它，应用不必自己清理。
    pub async fn prune_dead_letters(
        &self,
        before: SystemTime,
        limit: usize,
    ) -> Result<u64, NotifyError> {
        self.backend.prune_dead_letters(before, limit).await
    }

    /// 按 id 升序列出死信，`channel` 为空时不分通道；`after` 是上一页最后一条的 id。
    pub async fn dead_letters(
        &self,
        channel: Option<&str>,
        after: Option<u64>,
        limit: u64,
    ) -> Result<Vec<DeadLetter>, NotifyError> {
        self.backend.list_dead_letters(channel, after, limit).await
    }

    /// 把死信放回 outbox，尝试次数从零开始；`channel` 为空时不分通道，一次至多 `max_rows` 条，结果见 [`DeadLetterReplay`]。
    pub async fn replay_dead_letters(
        &self,
        channel: Option<&str>,
        after: Option<u64>,
        max_rows: u64,
    ) -> DeadLetterReplay {
        let replay = self
            .backend
            .replay_dead_letters(channel, after, max_rows)
            .await;
        self.wake_after(replay)
    }

    /// 按 id 把死信放回 outbox，不存在的 id 跳过；结果的 `next` 总是空。
    pub async fn replay_dead_letters_by_id(&self, ids: &[u64]) -> DeadLetterReplay {
        let replay = self.backend.replay_dead_letters_by_id(ids).await;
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
        self.backend.check_ready().await
    }

    /// 手动唤醒后台 Outbox Relay（通常在外部 `.within(&tx)` 事务提交后调用以消除跨进程轮询延迟）。
    pub fn notify_relay(&self) {
        self.wake();
    }

    /// 本进程刚提交了待投递的行：叫醒空闲的 relay，并在接入 Redis 时异步广播跨进程唤醒。
    pub(crate) fn wake(&self) {
        self.wakeup.trigger();
    }

    pub(crate) async fn woken(&self) {
        self.wakeup.notified().await;
    }
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod index_tests {
    use super::{NotifyStore, NotifyTables};
    use crate::seaorm::index_exists;
    use sea_orm::{ConnectionTrait, Database, DbBackend, DbErr};
    use sea_orm_migration::SchemaManager;
    use std::time::UNIX_EPOCH;

    #[tokio::test]
    async fn sqlite_notify_index_ownership() {
        verify("sqlite::memory:").await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires KXED_TEST_AUTH_DATABASE_URL for PostgreSQL, MySQL or TiDB"]
    async fn shared_database_notify_index_ownership() {
        verify(&std::env::var("KXED_TEST_AUTH_DATABASE_URL").unwrap())
            .await
            .unwrap();
    }

    async fn verify(url: &str) -> Result<(), DbErr> {
        let db = Database::connect(url).await?;
        let manager = SchemaManager::new(&db);
        let seed = UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let other = format!("n{seed:x}");
        let tables = NotifyTables::with_prefix(&format!("{other}_")).unwrap();
        let name = format!("{}_unread", tables.notifications);
        let plan = NotifyStore::migrations_for(tables.clone()).unwrap();
        db.execute_unprepared(&format!("CREATE TABLE {other} (id BIGINT)"))
            .await?;
        db.execute_unprepared(&format!("CREATE UNIQUE INDEX {name} ON {other} (id)"))
            .await?;
        let local = db.get_database_backend() == DbBackend::MySql;
        let outcomes = [
            plan[0].up(&manager).await.is_ok(),
            plan[1].up(&manager).await.is_ok(),
            plan[1].down(&manager).await.is_ok(),
        ];
        assert!(index_exists(&db, &other, &name).await?, "{outcomes:?}");
        assert_eq!(outcomes, [local; 3]);
        assert_eq!(
            index_exists(&db, &tables.notifications, &name).await?,
            local
        );
        db.execute_unprepared(&format!("DROP TABLE {other}"))
            .await?;
        plan[0].up(&manager).await?;
        plan[1].up(&manager).await?;
        plan[1].down(&manager).await?;
        plan[1].up(&manager).await?;
        assert!(index_exists(&db, &tables.notifications, &name).await?);
        plan[0].down(&manager).await?;
        let long = NotifyTables::new(
            format!("N{other:_<61}"),
            format!("O{other:_<62}"),
            format!("D{other:_<60}"),
        )
        .unwrap();
        let plan = NotifyStore::migrations_for(long).unwrap();
        plan[0].up(&manager).await?;
        plan[1].down(&manager).await?;
        plan[1].up(&manager).await?;
        plan[0].down(&manager).await
    }

    #[tokio::test]
    async fn failed_unread_upgrade_keeps_the_legacy_index() -> Result<(), DbErr> {
        let db = Database::connect("sqlite::memory:").await?;
        db.execute_unprepared(
            "CREATE TABLE kxed_notifications (recipient_kind TEXT, recipient_id TEXT, read_at BIGINT)",
        ).await?;
        db.execute_unprepared(
            "CREATE INDEX kxed_notifications_unread ON kxed_notifications \
             (recipient_kind, recipient_id, read_at)",
        )
        .await?;
        let plan = NotifyStore::migrations();
        let manager = SchemaManager::new(&db);
        assert!(plan[1].up(&manager).await.is_err());
        assert!(index_exists(&db, "kxed_notifications", "kxed_notifications_unread").await?);
        db.execute_unprepared("ALTER TABLE kxed_notifications ADD COLUMN id TEXT")
            .await?;
        plan[1].up(&manager).await?;
        db.execute_unprepared("DROP INDEX kxed_notifications_unread")
            .await?;
        db.execute_unprepared(
            "CREATE UNIQUE INDEX kxed_notifications_unread ON kxed_notifications (id)",
        )
        .await?;
        assert!(plan[1].up(&manager).await.is_err());
        let insert = "INSERT INTO kxed_notifications(id) VALUES ('u')";
        db.execute_unprepared(insert).await?;
        assert!(db.execute_unprepared(insert).await.is_err());
        Ok(())
    }
}
