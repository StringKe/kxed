mod drain_wakeup;
mod individual_isolation;

use super::*;
use crate::notify::store::{
    ChannelStatus, DeadLetter, DeadLetterReplay, NewNotification, NotifyStoreBackend,
    NotifyStoreFuture, NotifyTables, OutboxDelivery,
};
use crate::notify::{
    ChannelDelivery, Channels, DatabaseNotification, Notification, NotifyChannel, Recipient,
};
use jiff::Timestamp;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, CursorQuery, GuardName, Uid};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::SystemTime;

pub(super) struct NoopPush;

impl UserPush for NoopPush {
    fn push(&self, _state: &AppState, _uid: Uid, _notice: UserNotice) -> UserPushFuture {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn refresh_inbox(&self, _state: &AppState, _uid: Uid, _id: &str) -> InboxRefreshFuture {
        Box::pin(std::future::ready(()))
    }
}

#[derive(Clone, Default)]
pub(super) struct CaptureChannel {
    pub(super) delivered: Arc<Mutex<Vec<String>>>,
}

impl NotifyChannel for CaptureChannel {
    type Error = AppErr;

    async fn deliver(&self, _ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), AppErr> {
        self.delivered
            .lock()
            .unwrap()
            .push(delivery.notification_id.clone());
        Ok(())
    }
}

pub(super) struct Ping;

impl Notification for Ping {
    const NAME: &'static str = "ping";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database().custom("webhook")
    }

    fn to_database(&self) -> Value {
        json!({ "ok": true })
    }

    fn to_channel(&self, _channel: &str) -> Value {
        json!({ "ok": true })
    }
}

#[derive(Default)]
pub(super) struct MemoryNotifyStore {
    inbox: Mutex<Vec<(Recipient, DatabaseNotification)>>,
    outbox: Mutex<Vec<(Option<String>, OutboxDelivery)>>,
    dead: Mutex<Vec<DeadLetter>>,
    next_outbox_id: Mutex<i64>,
}

impl NotifyStoreBackend for MemoryNotifyStore {
    fn insert_notification_batch(
        &self,
        batch: NewNotification,
    ) -> NotifyStoreFuture<'_, Result<(), NotifyError>> {
        Box::pin(async move {
            if let Some(body) = batch.database_body {
                let parsed: Value = serde_json::from_str(&body)
                    .map_err(|_| NotifyError::Storage("invalid json".into()))?;
                self.inbox.lock().unwrap().push((
                    batch.recipient.clone(),
                    DatabaseNotification {
                        id: batch.id.clone(),
                        name: batch.name.clone(),
                        body: parsed,
                        read_at: None,
                        created_at: Timestamp::from_millisecond(batch.created_at_ms)
                            .unwrap_or(Timestamp::UNIX_EPOCH),
                    },
                ));
            }
            let mut next = self.next_outbox_id.lock().unwrap();
            let mut outbox = self.outbox.lock().unwrap();
            for mut row in batch.deliveries {
                *next += 1;
                row.id = *next;
                outbox.push((None, row));
            }
            Ok(())
        })
    }

    fn page_notifications<'a>(
        &'a self,
        of: &'a Recipient,
        unread_only: bool,
        before: Option<&'a str>,
        limit: u64,
    ) -> NotifyStoreFuture<'a, Result<Vec<DatabaseNotification>, NotifyError>> {
        Box::pin(async move {
            let mut rows: Vec<_> = self
                .inbox
                .lock()
                .unwrap()
                .iter()
                .filter(|(recipient, notif)| {
                    recipient == of
                        && (!unread_only || notif.read_at.is_none())
                        && before.is_none_or(|cursor| notif.id.as_str() < cursor)
                })
                .map(|(_, notif)| notif.clone())
                .collect();
            rows.sort_by(|a, b| b.id.cmp(&a.id));
            rows.truncate(limit as usize);
            Ok(rows)
        })
    }

    fn unread_count<'a>(
        &'a self,
        of: &'a Recipient,
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(async move {
            let count = self
                .inbox
                .lock()
                .unwrap()
                .iter()
                .filter(|(recipient, notif)| recipient == of && notif.read_at.is_none())
                .count() as u64;
            Ok(count)
        })
    }

    fn mark_read<'a>(
        &'a self,
        of: &'a Recipient,
        id: Option<&'a str>,
        now_ms: i64,
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(async move {
            let ts = Timestamp::from_millisecond(now_ms).unwrap_or(Timestamp::UNIX_EPOCH);
            let mut updated = 0;
            for (recipient, notif) in self.inbox.lock().unwrap().iter_mut() {
                if recipient == of
                    && notif.read_at.is_none()
                    && id.is_none_or(|target| notif.id == target)
                {
                    notif.read_at = Some(ts);
                    updated += 1;
                }
            }
            Ok(updated)
        })
    }

    fn delete_notification<'a>(
        &'a self,
        of: &'a Recipient,
        id: &'a str,
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(async move {
            let mut inbox = self.inbox.lock().unwrap();
            let before = inbox.len();
            inbox.retain(|(recipient, notif)| !(recipient == of && notif.id == id));
            Ok((before - inbox.len()) as u64)
        })
    }

    fn claim_outbox<'a>(
        &'a self,
        token: &'a str,
        _now_ms: i64,
        _lease_until_ms: i64,
        limit: u32,
    ) -> NotifyStoreFuture<'a, Result<Vec<OutboxDelivery>, NotifyError>> {
        Box::pin(async move {
            let mut claimed = Vec::new();
            for (owner, row) in self.outbox.lock().unwrap().iter_mut() {
                if claimed.len() >= limit as usize {
                    break;
                }
                if owner.is_none() {
                    *owner = Some(token.to_owned());
                    row.attempts += 1;
                    claimed.push(row.clone());
                }
            }
            Ok(claimed)
        })
    }

    fn delete_claimed_outbox<'a>(
        &'a self,
        token: &'a str,
        ids: &'a [i64],
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(async move {
            let mut outbox = self.outbox.lock().unwrap();
            let before = outbox.len();
            outbox
                .retain(|(owner, row)| !(owner.as_deref() == Some(token) && ids.contains(&row.id)));
            Ok((before - outbox.len()) as u64)
        })
    }

    fn release_claimed_outbox<'a>(
        &'a self,
        token: &'a str,
        ids: &'a [i64],
        _retry_at_ms: i64,
        _error: &'a str,
        refund: bool,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
        Box::pin(async move {
            for (owner, row) in self.outbox.lock().unwrap().iter_mut() {
                if owner.as_deref() == Some(token) && ids.contains(&row.id) {
                    *owner = None;
                    if refund && row.attempts > 0 {
                        row.attempts -= 1;
                    }
                }
            }
            Ok(())
        })
    }

    fn surrender_outbox<'a>(
        &'a self,
        tokens: &'a [String],
        _now_ms: i64,
    ) -> NotifyStoreFuture<'a, Result<(), NotifyError>> {
        Box::pin(async move {
            for (owner, row) in self.outbox.lock().unwrap().iter_mut() {
                if owner.as_ref().is_some_and(|o| tokens.contains(o)) {
                    *owner = None;
                    if row.attempts > 0 {
                        row.attempts -= 1;
                    }
                }
            }
            Ok(())
        })
    }

    fn move_claimed_to_dead_letter<'a>(
        &'a self,
        token: &'a str,
        dead: &'a [(OutboxDelivery, String)],
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(async move {
            let mut outbox = self.outbox.lock().unwrap();
            let mut letters = self.dead.lock().unwrap();
            let mut moved = 0;
            for (row, reason) in dead {
                let before = outbox.len();
                outbox.retain(|(owner, item)| {
                    !(owner.as_deref() == Some(token) && item.id == row.id)
                });
                if outbox.len() < before {
                    let id = (letters.len() as u64) + 1;
                    letters.push(DeadLetter {
                        id,
                        outbox_id: row.id as u64,
                        notification_id: row.notification_id.clone(),
                        channel: row.channel.clone(),
                        recipient: row.recipient.clone(),
                        name: row.name.clone(),
                        body: row.body.clone(),
                        reason: reason.clone(),
                        attempts: row.attempts as u32,
                        failed_at: SystemTime::now(),
                    });
                    moved += 1;
                }
            }
            Ok(moved)
        })
    }

    fn list_dead_letters<'a>(
        &'a self,
        channel: Option<&'a str>,
        after: Option<u64>,
        limit: u64,
    ) -> NotifyStoreFuture<'a, Result<Vec<DeadLetter>, NotifyError>> {
        Box::pin(async move {
            let rows = self
                .dead
                .lock()
                .unwrap()
                .iter()
                .filter(|l| {
                    channel.is_none_or(|c| l.channel == c)
                        && after.is_none_or(|cursor| l.id > cursor)
                })
                .take(limit as usize)
                .cloned()
                .collect();
            Ok(rows)
        })
    }

    fn replay_dead_letters<'a>(
        &'a self,
        _channel: Option<&'a str>,
        _after: Option<u64>,
        _max_rows: u64,
    ) -> NotifyStoreFuture<'a, DeadLetterReplay> {
        Box::pin(std::future::ready(DeadLetterReplay::default()))
    }

    fn replay_dead_letters_by_id<'a>(
        &'a self,
        _ids: &'a [u64],
    ) -> NotifyStoreFuture<'a, DeadLetterReplay> {
        Box::pin(std::future::ready(DeadLetterReplay::default()))
    }

    fn purge_dead_letters<'a>(
        &'a self,
        ids: &'a [u64],
    ) -> NotifyStoreFuture<'a, Result<u64, NotifyError>> {
        Box::pin(async move {
            let mut dead = self.dead.lock().unwrap();
            let before = dead.len();
            dead.retain(|l| !ids.contains(&l.id));
            Ok((before - dead.len()) as u64)
        })
    }

    fn prune_dead_letters(
        &self,
        _before: SystemTime,
        _limit: usize,
    ) -> NotifyStoreFuture<'_, Result<u64, NotifyError>> {
        Box::pin(std::future::ready(Ok(0)))
    }

    fn channel_status<'a>(
        &'a self,
        registered_channels: &'a [String],
    ) -> NotifyStoreFuture<'a, Result<Vec<ChannelStatus>, NotifyError>> {
        Box::pin(async move {
            let outbox = self.outbox.lock().unwrap();
            let mut result: Vec<ChannelStatus> = registered_channels
                .iter()
                .map(|ch| ChannelStatus {
                    channel: ch.clone(),
                    pending: outbox.iter().filter(|(_, r)| r.channel == *ch).count() as u64,
                    oldest_pending: None,
                    dead_letters: 0,
                })
                .collect();
            result.sort_by(|a, b| a.channel.cmp(&b.channel));
            Ok(result)
        })
    }

    fn channel_backlog<'a>(
        &'a self,
        known_channels: &'a [String],
        _cap: u64,
    ) -> NotifyStoreFuture<'a, Result<Vec<ChannelStatus>, NotifyError>> {
        self.channel_status(known_channels)
    }
}

#[tokio::test]
async fn custom_store_runs_without_seaorm_plugin() {
    let memory = Arc::new(MemoryNotifyStore::default());
    let channel = CaptureChannel::default();
    let harness = PluginHarness::new()
        .state(InstalledUserPush::new(Arc::new(NoopPush)))
        .plugin(
            NotifyPlugin::new()
                .with_store(memory.clone())
                .with_channel("webhook", channel.clone()),
        );
    let mut running = harness.boot().await.expect("start without SeaOrmPlugin");
    let store = running.require_state::<NotifyStore>().unwrap();
    assert!(store.database().is_none());

    let to = Recipient::user_of(GuardName::new("user").unwrap(), "42");
    let sent = store.notify(&to, Ping).await.unwrap();
    assert_eq!(store.notifications(&to).unread_count().await.unwrap(), 1);
    let query = CursorQuery::from_uri(&"/".parse().unwrap()).unwrap();
    let page = store.notifications(&to).page(&query).await.unwrap();
    assert_eq!(page.data.len(), 1);
    assert_eq!(page.data[0].id, sent.id);

    let relay = running.require_state::<NotifyRelay>().unwrap();
    let report = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!((report.claimed, report.delivered), (1, 1));
    assert_eq!(*channel.delivered.lock().unwrap(), vec![sent.id]);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn sql_store_with_custom_table_prefix_isolates_tables() {
    use crate::notify::store::schema::create_statements;
    use crate::seaorm::SqlDialect;
    use crate::seaorm::sea_orm::{ConnectOptions, ConnectionTrait, Database, Statement};

    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Arc::new(Database::connect(options).await.unwrap());
    let tables = NotifyTables::with_prefix("tenant_a_").unwrap();
    for sql in create_statements(SqlDialect::Sqlite, &tables) {
        db.execute_unprepared(&sql).await.unwrap();
    }

    let channel = CaptureChannel::default();
    let mut registry = ChannelRegistry::default();
    registry.register("webhook".to_owned(), channel.clone());
    let store = Arc::new(
        NotifyStore::with_tables(db.clone(), tables.clone())
            .unwrap()
            .with_channels(Arc::new(registry)),
    );
    store.check_tables().await.unwrap();

    let to = Recipient::user_of(GuardName::new("user").unwrap(), "9");
    let sent = store.notify(&to, Ping).await.unwrap();
    assert_eq!(store.notifications(&to).unread_count().await.unwrap(), 1);

    let count_row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!("SELECT COUNT(*) FROM {}", tables.notifications),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(count_row.try_get_by_index::<i64>(0).unwrap(), 1);

    let relay = NotifyRelay::new(
        store.clone(),
        Arc::new(InstalledUserPush::new(Arc::new(NoopPush))),
        Arc::new(NotifyConfig::default()),
    );
    let report = relay.run_once(&AppState::default()).await.unwrap();
    assert_eq!((report.claimed, report.delivered), (1, 1));
    assert_eq!(*channel.delivered.lock().unwrap(), vec![sent.id]);
}

#[tokio::test]
async fn plugin_rejects_invalid_table_prefix_in_config_check() {
    let plugin = NotifyPlugin::new().with_table_prefix("bad;drop_");
    let err = PluginHarness::new()
        .plugin(crate::seaorm::SeaOrmPlugin::new())
        .plugin(plugin)
        .config_override("database.url", "sqlite::memory:")
        .boot()
        .await
        .err()
        .expect("invalid table prefix must fail");
    assert!(err.to_string().contains("notify"), "{err}");
}

mod batch_atomicity;
