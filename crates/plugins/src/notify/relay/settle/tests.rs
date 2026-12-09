use super::{RelayReport, MAX_RETRY_AFTER};
use crate::notify::channel::ChannelRegistry;
use crate::notify::relay::NotifyRelay;
use crate::notify::store::schema::create_statements;
use crate::notify::store::sql::now_ms;
use crate::notify::store::{NotifyStore, NotifyTables, OUTBOX_TABLE};
use crate::notify::{
    ChannelDelivery, ChannelOutcome, Channels, Notification, NotifyChannel, NotifyConfig, Recipient,
};
use crate::seaorm::sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Statement,
};
use crate::seaorm::SqlDialect;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
use kxed_core::{AppCtx, AppErr, GuardName, Uid};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct NoopPush;

impl UserPush for NoopPush {
    fn push(&self, _state: &AppState, _uid: Uid, _notice: UserNotice) -> UserPushFuture {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn refresh_inbox(&self, _state: &AppState, _uid: Uid, _id: &str) -> InboxRefreshFuture {
        Box::pin(std::future::ready(()))
    }
}

#[derive(Clone, Default)]
struct ScriptedChannel {
    outcomes: Arc<Mutex<VecDeque<Result<ChannelOutcome, AppErr>>>>,
}

impl ScriptedChannel {
    fn push(&self, outcome: Result<ChannelOutcome, AppErr>) -> &Self {
        self.outcomes.lock().unwrap().push_back(outcome);
        self
    }
}

impl NotifyChannel for ScriptedChannel {
    type Error = AppErr;

    async fn deliver(&self, _ctx: &AppCtx, _delivery: &ChannelDelivery) -> Result<(), AppErr> {
        Ok(())
    }

    async fn deliver_outcome(
        &self,
        _ctx: &AppCtx,
        _delivery: &ChannelDelivery,
    ) -> Result<ChannelOutcome, AppErr> {
        self.outcomes
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(ChannelOutcome::Delivered))
    }
}

struct Alert {
    channel: &'static str,
}

impl Notification for Alert {
    const NAME: &'static str = "alert";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().custom(self.channel)
    }

    fn to_database(&self) -> Value {
        json!({})
    }

    fn to_channel(&self, _channel: &str) -> Value {
        json!({ "ok": true })
    }
}

async fn setup(
    channel: ScriptedChannel,
    max_attempts: u32,
) -> (Arc<DatabaseConnection>, Arc<NotifyStore>, NotifyRelay) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Arc::new(Database::connect(options).await.unwrap());
    let tables = NotifyTables::default();
    for sql in create_statements(SqlDialect::Sqlite, &tables) {
        db.execute_unprepared(&sql).await.unwrap();
    }
    let mut registry = ChannelRegistry::default();
    registry.register("push_ext".to_owned(), channel);
    let store = Arc::new(NotifyStore::new(db.clone()).with_channels(Arc::new(registry)));
    let settings = NotifyConfig {
        max_attempts,
        ..NotifyConfig::default()
    };
    let relay = NotifyRelay::new(
        store.clone(),
        Arc::new(InstalledUserPush::new(Arc::new(NoopPush))),
        Arc::new(settings),
    );
    (db, store, relay)
}

fn recipient() -> Recipient {
    Recipient::user_of(GuardName::new("user").unwrap(), "7")
}

async fn outbox_lease_until(db: &DatabaseConnection) -> Vec<(i64, i32)> {
    let sql = format!("SELECT lease_until, attempts FROM {OUTBOX_TABLE} ORDER BY id");
    let rows = db
        .query_all_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .unwrap();
    rows.iter()
        .map(|row| {
            (
                row.try_get_by_index::<i64>(0).unwrap(),
                row.try_get_by_index::<i32>(1).unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn dropped_outcome_deletes_outbox_without_dead_letter() {
    let channel = ScriptedChannel::default();
    channel.push(Ok(ChannelOutcome::dropped("subscription gone")));
    let (db, store, relay) = setup(channel, 3).await;
    store
        .notify(
            &recipient(),
            Alert {
                channel: "push_ext",
            },
        )
        .await
        .unwrap();

    let report = relay.run_once(&AppState::default()).await.unwrap();
    assert_eq!(
        report,
        RelayReport {
            claimed: 1,
            dropped: 1,
            ..RelayReport::default()
        }
    );
    assert!(outbox_lease_until(&db).await.is_empty());
    assert!(store.dead_letters(None, None, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn retry_after_outcome_schedules_explicit_delay_and_caps_extremes() {
    let channel = ScriptedChannel::default();
    channel.push(Ok(ChannelOutcome::retry_after(
        Duration::from_secs(120),
        "rate limited 120s",
    )));
    channel.push(Ok(ChannelOutcome::retry_after(
        Duration::from_secs(86_400),
        "absurd retry after",
    )));
    let (db, store, relay) = setup(channel, 3).await;
    let first_user = Recipient::user_of(GuardName::new("user").unwrap(), "1");
    let second_user = Recipient::user_of(GuardName::new("user").unwrap(), "2");
    store
        .notify(
            &first_user,
            Alert {
                channel: "push_ext",
            },
        )
        .await
        .unwrap();
    store
        .notify(
            &second_user,
            Alert {
                channel: "push_ext",
            },
        )
        .await
        .unwrap();

    let before = now_ms();
    let report = relay.run_once(&AppState::default()).await.unwrap();
    let after = now_ms();
    assert_eq!(
        (report.claimed, report.retried, report.dead_lettered),
        (2, 2, 0)
    );

    let rows = outbox_lease_until(&db).await;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].1, 1);
    assert_eq!(rows[1].1, 1);

    let first_wait_ms = rows[0].0 - before;
    assert!(
        (119_000..=125_000).contains(&first_wait_ms),
        "expected ~120s delay, got {first_wait_ms}ms"
    );
    let max_ms = MAX_RETRY_AFTER.as_millis() as i64;
    let second_wait_ms = rows[1].0 - before;
    assert!(
        second_wait_ms >= max_ms - 1_000 && rows[1].0 <= after + max_ms + 1_000,
        "expected capped {max_ms}ms delay, got {second_wait_ms}ms"
    );
    assert!(store.dead_letters(None, None, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn retry_after_outcome_dead_letters_when_attempts_exhausted() {
    let channel = ScriptedChannel::default();
    channel.push(Ok(ChannelOutcome::retry_after(
        Duration::from_secs(60),
        "still throttled",
    )));
    let (db, store, relay) = setup(channel, 1).await;
    store
        .notify(
            &recipient(),
            Alert {
                channel: "push_ext",
            },
        )
        .await
        .unwrap();

    let report = relay.run_once(&AppState::default()).await.unwrap();
    assert_eq!(
        (report.claimed, report.retried, report.dead_lettered),
        (1, 0, 1)
    );
    assert!(outbox_lease_until(&db).await.is_empty());
    let letters = store
        .dead_letters(Some("push_ext"), None, 10)
        .await
        .unwrap();
    assert_eq!(letters.len(), 1);
    assert!(
        letters[0]
            .reason
            .contains("gave up after 1 attempts: still throttled"),
        "{}",
        letters[0].reason
    );
}
